// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{CommandArgumentValue, CommandInvocation, CommandSource, LevelRef, ServerHost};

use crate::{command_permissions as permissions, guide};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Order {
    #[default]
    Highest,
    Average,
    Lowest,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    order: Order,
    verbose: bool,
}

impl Options {
    fn parse(flags: &str, console: bool) -> Result<Self, Vec<String>> {
        let mut options = Self::default();
        let mut errors = Vec::new();
        for flag in flags.split_whitespace().map(str::to_ascii_lowercase) {
            match flag.as_str() {
                "--verbose" => options.verbose = true,
                "--avg" => options.order = Order::Average,
                "--low" if options.order == Order::Highest => options.order = Order::Lowest,
                "--low" => {}
                other if other.starts_with("--") => errors.push(format!("未知标记：{other}")),
                _ => {}
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        if options.verbose && !console {
            return Err(vec!["只有控制台可以使用 --verbose。".into()]);
        }
        Ok(options)
    }
}

type Position = [i32; 3];

pub(crate) struct Cycle {
    pub(crate) dimension: String,
    pub(crate) round: i64,
    locations: BTreeMap<Position, (String, u64)>,
}

impl Cycle {
    fn for_level(host: &dyn ServerHost, level: LevelRef, round: i64) -> Option<Self> {
        if !level.in_place(host) {
            return None;
        }
        let dimension = level.dimension().id(host)?;
        Some(Self::new(dimension, round))
    }

    pub(crate) fn new(dimension: String, round: i64) -> Self {
        Self {
            dimension,
            round,
            locations: BTreeMap::new(),
        }
    }

    pub(crate) fn measure<R>(
        &mut self,
        host: &mut dyn ServerHost,
        id: &str,
        pos: Position,
        operation: impl FnOnce(&mut dyn ServerHost) -> R,
    ) -> (R, u64) {
        let start = host.server_monotonic_nanos();
        let result = operation(host);
        let elapsed = host.server_monotonic_nanos().saturating_sub(start);
        self.record(id, pos, elapsed);
        (result, elapsed)
    }

    pub(crate) fn record(&mut self, id: &str, pos: Position, elapsed: u64) {
        let (_, total) = self
            .locations
            .entry(pos)
            .or_insert_with(|| (id.to_owned(), 0));
        *total = total.saturating_add(elapsed);
    }

    pub(crate) fn record_parent(
        &mut self,
        host: &dyn ServerHost,
        id: &str,
        pos: Position,
        start: u64,
        children: u64,
    ) {
        let elapsed = host.server_monotonic_nanos().saturating_sub(start);
        self.record(id, pos, elapsed.saturating_sub(children));
    }
}

// TickerTask.start schedules one repeating task for all worlds. Its first
// run is delayed by 100 ticks, independent of the saved world's game time.
const START_DELAY: u64 = 100;

fn round_due(active_ticks: u64, interval: u32) -> bool {
    active_ticks
        .checked_sub(START_DELAY)
        .is_some_and(|elapsed| elapsed.is_multiple_of(u64::from(interval.max(1))))
}

#[derive(Default)]
struct State {
    active_ticks: u64,
    upcoming_tick: Option<i64>,
    running: Vec<Cycle>,
    completed: Vec<Cycle>,
}

#[derive(Default)]
pub(crate) struct Profiler(Mutex<State>);

impl Profiler {
    pub(crate) fn begin_tick(&self, time: Option<i64>, interval: u32) {
        let mut state = self.0.lock().unwrap();
        state.running.clear();
        // Frozen worlds still receive level hooks. Do not advance the
        // scheduler or replay the last active cycle while paused.
        state.upcoming_tick = time.and_then(|time| {
            state.active_ticks = state.active_ticks.saturating_add(1);
            if round_due(state.active_ticks, interval) {
                time.checked_add(1)
            } else {
                None
            }
        });
    }

    pub(crate) fn before_level(&self, host: &dyn ServerHost, level: LevelRef) -> Option<Cycle> {
        let round = self.0.lock().unwrap().upcoming_tick?;
        Cycle::for_level(host, level, round)
    }

    pub(crate) fn after_level(&self, host: &dyn ServerHost, level: LevelRef) -> Option<Cycle> {
        let fresh = self.before_level(host, level)?;
        // The level may advance to a different time than predicted at the
        // server hook. Preserve pre-hook samples and label deferred work
        // (including cargo) with the actual game time.
        let actual = level.game_time(host)?;
        let mut state = self.0.lock().unwrap();
        let earlier = state
            .running
            .iter()
            .position(|cycle| cycle.dimension == fresh.dimension && cycle.round == fresh.round);
        let mut cycle = earlier.map_or(fresh, |index| state.running.swap_remove(index));
        cycle.round = actual;
        Some(cycle)
    }

    pub(crate) fn collect(&self, cycle: Cycle) {
        self.0.lock().unwrap().running.push(cycle);
    }

    pub(crate) fn record_deferred(&self, deferred: Cycle) {
        // Cargo takes its timing in the tick after its device cycle ran.
        let mut state = self.0.lock().unwrap();
        if let Some(cycle) = state
            .completed
            .iter_mut()
            .find(|cycle| cycle.dimension == deferred.dimension && cycle.round == deferred.round)
        {
            for (pos, (id, elapsed)) in deferred.locations {
                cycle.record(&id, pos, elapsed);
            }
        }
    }

    pub(crate) fn finish_tick(&self) {
        let mut state = self.0.lock().unwrap();
        if !state.running.is_empty() {
            state.completed = std::mem::take(&mut state.running);
        }
    }

    pub(crate) fn block_timings(&self, dimension: &str, id: &str, pos: Position) -> Option<(u64, u64, u64)> {
        let state = self.0.lock().unwrap();
        let cycle = state.completed.iter().find(|cycle| cycle.dimension == dimension)?;
        let (recorded, time) = cycle.locations.get(&pos)?;
        if recorded != id {
            return None;
        }
        let chunk = |[x, _, z]: Position| (x.div_euclid(16), z.div_euclid(16));
        let chunk_pos = chunk(pos);
        let item_total = state.completed.iter().flat_map(|cycle| cycle.locations.values()).filter(|(item, _)| item == id).map(|(_, time)| time).sum();
        let chunk_total = cycle.locations.iter().filter(|(address, _)| chunk(**address) == chunk_pos).map(|(_, (_, time))| time).sum();
        Some((*time, item_total, chunk_total))
    }

    pub(crate) fn clear(&self) {
        *self.0.lock().unwrap() = State::default();
    }

    pub(crate) fn report(
        &self,
        host: &dyn ServerHost,
        source: &CommandSource,
        command: &CommandInvocation,
        interval: u32,
    ) -> Vec<String> {
        let authorized = match *source {
            CommandSource::Player { player, .. } => {
                permissions::allowed(host, player, permissions::TIMINGS)
            }
            _ => source.permission().level() > 0,
        };
        if !authorized {
            return vec!["你没有权限使用此命令。".into()];
        }
        let flags = match command.argument("flags") {
            Some(CommandArgumentValue::String(flags)) => flags,
            _ => "",
        };
        let options = match Options::parse(flags, matches!(source, CommandSource::Console { .. })) {
            Ok(options) => options,
            Err(errors) => return errors,
        };
        summarize(&self.0.lock().unwrap().completed, options, interval)
    }
}

#[derive(Default)]
struct Group {
    blocks: usize,
    elapsed: u128,
}

impl Group {
    fn add(&mut self, elapsed: u64) {
        self.blocks += 1;
        self.elapsed += u128::from(elapsed);
    }

    fn average(&self) -> u128 {
        self.elapsed / self.blocks.max(1) as u128
    }
}

fn summarize(cycles: &[Cycle], options: Options, interval: u32) -> Vec<String> {
    if cycles.is_empty() {
        return vec!["尚无已完成的远古工艺计时采样。".into()];
    }

    let (mut items, mut chunks) = (BTreeMap::new(), BTreeMap::new());
    let mut total = Group::default();
    for cycle in cycles {
        for (&[x, _, z], (id, elapsed)) in &cycle.locations {
            items
                .entry(id.clone())
                .or_insert_with(Group::default)
                .add(*elapsed);
            chunks
                .entry(format!(
                    "{} ({}, {})",
                    cycle.dimension,
                    x.div_euclid(16),
                    z.div_euclid(16)
                ))
                .or_insert_with(Group::default)
                .add(*elapsed);
            total.add(*elapsed);
        }
    }

    let mut lines = vec![
        "远古工艺性能报告 · 最近一轮已完成的采样".into(),
        "采样范围包括网络设备、发电与货运节点、强化熔炉，以及彩虹方块换色。".into(),
        format!(
            "设备周期 {interval} 刻 · {} 个已采样方块 · 总耗时 {}",
            total.blocks,
            millis(total.elapsed)
        ),
    ];
    if total.blocks > 0 {
        section(&mut lines, "物品", items, &options, true);
        section(&mut lines, "区块", chunks, &options, false);
        section(
            &mut lines,
            "插件",
            BTreeMap::from([("远古工艺".into(), total)]),
            &options,
            false,
        );
    }
    lines
}

fn section(
    lines: &mut Vec<String>,
    label: &str,
    groups: BTreeMap<String, Group>,
    options: &Options,
    items: bool,
) {
    lines.push(format!("{} 个{label}", groups.len()));
    let mut rows: Vec<_> = groups.into_iter().collect();
    let weight = |entry: &(String, Group)| {
        if items && options.order == Order::Average {
            entry.1.average()
        } else {
            entry.1.elapsed
        }
    };
    rows.sort_by(|left, right| {
        let ordering = weight(left).cmp(&weight(right));
        let ordering = if options.order == Order::Lowest {
            ordering
        } else {
            ordering.reverse()
        };
        ordering.then_with(|| left.0.cmp(&right.0))
    });
    let mut shown = 0;
    let mut hidden = 0;
    for (id, group) in rows {
        if !options.verbose && (shown >= 20 || (shown >= 6 && group.elapsed <= 260_000)) {
            hidden += 1;
            continue;
        }
        shown += 1;
        let timing = match (items, group.blocks > 1, options.order) {
            (true, true, Order::Average) => {
                format!(
                    "平均 {} · 共 {}",
                    millis(group.average()),
                    millis(group.elapsed)
                )
            }
            (true, true, _) => {
                format!(
                    "{} · 平均 {}",
                    millis(group.elapsed),
                    millis(group.average())
                )
            }
            _ => millis(group.elapsed),
        };
        let name = items
            .then(|| guide::localized_plain_item_name(&id))
            .flatten();
        let label = match name {
            Some(name) if name != id => format!("{name}（{id}）"),
            _ => id,
        };
        lines.push(format!("  {label} · {} 个方块 · {timing}", group.blocks));
    }
    if hidden > 0 {
        lines.push(format!("  另有 {hidden} 项"));
    }
}

fn millis(nanos: u128) -> String {
    format!("{:.3} ms", nanos as f64 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        __private::game::BackendRefOf, Backend, BackendRef, DimensionKey, Host,
        prelude::LevelsBackend, testing::FakeLevel,
    };

    struct ClockHost {
        level: FakeLevel,
        dimension: &'static str,
        time: i64,
    }

    impl Host for ClockHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for ClockHost {}
    impl Backend for ClockHost {}
    mod_api::impl_host_areas!(ClockHost);
    mod_api::impl_server_host_areas!(ClockHost);
    mod_api::impl_backend_areas!(ClockHost, except(levels));

    impl mod_api::prelude::LevelsClientBackend for ClockHost {}

    impl LevelsBackend for ClockHost {
        fn dimension_key_id(&self, key: DimensionKey) -> Option<String> {
            (key == self.level.level().dimension()).then(|| self.dimension.into())
        }
        fn level_in_place(&self, level: LevelRef) -> bool {
            level == self.level.level()
        }
        fn level_game_time(&self, level: LevelRef) -> Option<i64> {
            self.level_in_place(level).then_some(self.time)
        }
    }

    #[test]
    fn flags_match_papers_precedence_and_report_all_unknown_flags() {
        for flags in ["--AVG --Low", "--Low --AVG"] {
            assert_eq!(Options::parse(flags, true).unwrap().order, Order::Average);
        }
        assert_eq!(
            Options::parse("--low words", true).unwrap().order,
            Order::Lowest
        );
        assert!(Options::parse("--verbose", true).unwrap().verbose);
        assert!(Options::parse("--verbose", false).is_err());
        assert_eq!(
            Options::parse("--Verbose --ZZ --x", false).unwrap_err(),
            ["未知标记：--zz", "未知标记：--x"],
        );
    }

    #[test]
    fn machine_rounds_start_after_one_hundred_active_ticks_regardless_of_saved_time() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let profiler = Profiler::default();
        for start in [2307, -250, 0] {
            profiler.clear();
            let mut host = ClockHost {
                level: FakeLevel::new("minecraft:overworld"),
                dimension: "minecraft:overworld",
                time: start,
            };
            let mut observed = Vec::new();
            for tick in 1..=135 {
                if tick == 50 || tick == 101 {
                    for _ in 0..5 {
                        profiler.begin_tick(None, 17);
                        assert!(profiler.before_level(&host, host.level.level()).is_none());
                        assert!(profiler.after_level(&host, host.level.level()).is_none());
                        profiler.finish_tick();
                    }
                }
                profiler.begin_tick(Some(host.time), 17);
                let before = profiler.before_level(&host, host.level.level());
                host.time += 1;
                let after = profiler.after_level(&host, host.level.level());
                assert_eq!(before.is_some(), after.is_some());
                if let Some(cycle) = after {
                    observed.push((tick, cycle.round));
                    profiler.collect(cycle);
                }
                profiler.finish_tick();
            }
            assert_eq!(
                observed,
                [(100, start + 100), (117, start + 117), (134, start + 134)]
            );
        }
    }

    #[test]
    fn the_shared_cycle_uses_the_configured_interval_after_startup() {
        assert!(!round_due(99, 1));
        assert!(round_due(100, u32::MAX));
        assert!(round_due(101, 1));
        assert!(!round_due(110, 25));
        assert!(round_due(125, 25));
        assert!(round_due(150, 25));
    }

    #[test]
    fn the_next_shared_round_is_available_before_any_level_ticks() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let profiler = Profiler::default();
        let mut host = ClockHost {
            level: FakeLevel::new("minecraft:overworld"),
            dimension: "minecraft:overworld",
            time: 24,
        };
        for time in -75..=23 {
            profiler.begin_tick(Some(time), 25);
        }
        assert!(profiler.before_level(&host, host.level.level()).is_none());

        profiler.begin_tick(Some(24), 25);
        let mut overworld = profiler.before_level(&host, host.level.level()).unwrap();
        overworld.record("ENHANCED_FURNACE_2", [1, 64, 1], 100);
        profiler.collect(overworld);
        host.time = 25;
        let overworld = profiler.after_level(&host, host.level.level()).unwrap();
        assert_eq!(overworld.locations[&[1, 64, 1]].1, 100);

        host.level = FakeLevel::new("minecraft:the_nether");
        host.dimension = "minecraft:the_nether";
        let nether = profiler.before_level(&host, host.level.level()).unwrap();
        assert_eq!(overworld.round, 25);
        assert_eq!(nether.round, 25);
        assert_ne!(overworld.dimension, nether.dimension);

        profiler.begin_tick(None, 25);
        assert!(profiler.before_level(&host, host.level.level()).is_none());
    }

    #[test]
    fn a_frozen_world_does_not_repeat_a_round_at_an_interval_boundary() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let profiler = Profiler::default();
        let mut host = ClockHost {
            level: FakeLevel::new("minecraft:the_nether"),
            dimension: "minecraft:the_nether",
            time: 1420,
        };

        for time in 1320..=1419 {
            profiler.begin_tick(Some(time), 10);
        }
        let stepped = profiler.after_level(&host, host.level.level()).unwrap();
        assert_eq!(stepped.round, 1420);
        profiler.collect(stepped);
        profiler.finish_tick();

        for _ in 0..3 {
            profiler.begin_tick(None, 10);
            let repeated = profiler.after_level(&host, host.level.level());
            assert!(repeated.is_none());
            profiler.finish_tick();
        }

        // The active level's time can differ from the time seen at server tick start.
        for time in 1420..1429 {
            profiler.begin_tick(Some(time), 10);
            assert!(profiler.after_level(&host, host.level.level()).is_none());
            profiler.finish_tick();
        }
        profiler.begin_tick(Some(1429), 10);
        let mut pending = profiler.before_level(&host, host.level.level()).unwrap();
        pending.record("ENHANCED_FURNACE_2", [1, 64, 1], 100);
        profiler.collect(pending);
        host.time = 1431;
        let resumed = profiler.after_level(&host, host.level.level()).unwrap();
        assert_eq!(resumed.round, 1431);
        assert_eq!(resumed.locations[&[1, 64, 1]].1, 100);
    }

    #[test]
    fn the_verbose_report_prints_plain_localized_item_names_alongside_ids() {
        let profiler = Profiler::default();
        let mut cycle = Cycle::new("minecraft:overworld".into(), 1);
        cycle.record("CARGO_NODE_INPUT", [0, 64, 0], 1_000_000);
        profiler.collect(cycle);
        profiler.finish_tick();
        let report = summarize(
            &profiler.0.lock().unwrap().completed,
            Options::parse("--verbose", true).unwrap(),
            10,
        );
        assert!(report.iter().any(|line| {
            line == "  货运节点 (输入)（CARGO_NODE_INPUT） · 1 个方块 · 1.000 ms"
        }));
    }

    #[test]
    fn reports_order_genuine_aggregates_and_never_publish_a_running_cycle() {
        let profiler = Profiler::default();
        let mut cycle = Cycle::new("minecraft:the_nether".into(), 1);
        cycle.record("ENERGY_REGULATOR", [-1, 63, -16], 2_000_000);
        cycle.record("ENERGY_REGULATOR", [-1, 63, -16], 1_000_000);
        cycle.record("ENERGY_REGULATOR", [-2, 63, -16], 3_000_000);
        cycle.record("CARGO_MANAGER", [0, 64, 0], 4_000_000);
        profiler.collect(cycle);
        assert!(profiler.0.lock().unwrap().completed.is_empty());
        profiler.finish_tick();
        let state = profiler.0.lock().unwrap();
        let report = |order| {
            summarize(
                &state.completed,
                Options {
                    order,
                    verbose: false,
                },
                10,
            )
        };
        let highest = report(Order::Highest).join("\n");
        let highest_chunks = &highest[highest.find("2 个区块").unwrap()..];
        assert!(highest.find("ENERGY_REGULATOR").unwrap() < highest.find("CARGO_MANAGER").unwrap());
        assert!(highest_chunks.contains("minecraft:the_nether (-1, -1) · 2 个方块 · 6.000 ms"));
        assert!(highest.contains("3 个已采样方块 · 总耗时 10.000 ms"));
        let average = report(Order::Average).join("\n");
        assert!(average.find("CARGO_MANAGER").unwrap() < average.find("ENERGY_REGULATOR").unwrap());
        assert!(average.contains("平均 3.000 ms · 共 6.000 ms"));
        let lowest = report(Order::Lowest).join("\n");
        assert!(lowest.find("CARGO_MANAGER").unwrap() < lowest.find("ENERGY_REGULATOR").unwrap());
    }
}
