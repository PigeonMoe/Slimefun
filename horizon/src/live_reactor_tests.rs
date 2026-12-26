// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::network_runtime::{EnergyHost, Networks};
use mod_api::{Identifier, LegacyRandom, testing::FakeHost};

fn running(spec: &'static Reactor, pos: Position, progress: u32) -> FakeHost {
    let mut host = FakeHost::new();
    host.registries
        .resolve_items(
            ["minecraft:player_head", "minecraft:nether_star"]
                .map(|item| Identifier::parse(item).unwrap()),
        )
        .unwrap();
    install(&mut host, spec, pos, progress);
    host
}

fn install(host: &mut FakeHost, spec: &'static Reactor, pos: Position, progress: u32) {
    let level = host.level.level();
    host.level.set_block(pos, "minecraft:player_head");
    host.level.block_entity(pos);
    Networks::default().bind_fixture_node(
        host,
        level,
        pos,
        spec.item.id(),
        &toml::Table::new(),
        true,
    );
    let mut menu = Compound::new();
    Operation {
        fuel_index: 0,
        progress,
        missing_water: false,
        pending_water: false,
        last_cold_round: None,
    }
    .store(&mut menu);
    assert!(save(host, storage(level, pos, spec), menu));
}

fn poll(
    host: &mut FakeHost,
    round: &ReactorRound,
    pos: Position,
    spec: &'static Reactor,
    charge: u32,
) -> round::Step {
    let level = host.level.level();
    host.transaction(|host, tx| {
        round.poll(&mut EnergyHost(host), tx, level, pos, spec, charge, true)
    })
    .unwrap()
    .unwrap()
}

fn queued(pos: Position) -> Deferred {
    let mut effects = DEFERRED
        .lock()
        .unwrap()
        .remove("minecraft:overworld")
        .unwrap()
        .effects;
    assert_eq!(effects.len(), 1);
    effects.remove(&pos).unwrap()
}

#[test]
fn only_the_owning_region_can_spend_a_live_reactors_wither_pulses() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [-17, 64, 15];
    let mut host = running(&NETHER, pos, 0);
    let level = host.level.level();
    let rolls = Rolls::default();
    let mut round = ReactorRound::default();
    for charge in [0, 512] {
        let step = poll(&mut host, &round, pos, &NETHER, charge);
        assert_eq!(step.outcome.energy, 512);
        round.commit(&mut EnergyHost(&mut host), level, step);
    }
    let mut effect = queued(pos);
    // A different region ticks first. It can see the server attachment, but
    // neither the core's live column nor the entities next to it.
    let local = std::mem::take(&mut host.level);
    EnergyHost::set_foreign_column(Some(pos));
    let mut pulses = Vec::new();
    let mut reads = 0;
    let mut run = |host: &mut FakeHost, now, effect: &mut Deferred| {
        retry_deferred(
            &mut EnergyHost(host),
            level,
            pos,
            now,
            &rolls,
            effect,
            |host, level, at| pulses.push((at, level.is_loaded(host, at))),
            |_, _, _| {
                reads += 1;
                Ok(ExistingFullBlock::Present("minecraft:water".into()))
            },
        )
    };
    let waiting = run(&mut host, 151, &mut effect);
    EnergyHost::set_foreign_column(None);
    host.level = local;
    assert!(waiting);
    assert!(!run(&mut host, 151, &mut effect));
    assert_eq!(pulses, [(pos, true), (pos, true)]);
    assert_eq!(reads, 2);
}

#[test]
fn a_live_reactor_keeps_its_cross_chunk_sample_and_wither_after_commit_only() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [63, 64, 40];
    let mut host = running(&NETHER, pos, 0);
    let level = host.level.level();
    let core = storage(level, pos, &NETHER);
    let mut round = ReactorRound::default();
    let rolls = Rolls::default();
    // Seed 2 gives south-west, then east. Consume the first roll so that
    // the next committed sample crosses the eastern chunk boundary.
    assert_eq!(rolls.next_from(8, || Some(LegacyRandom::new(2))), Some(5));
    let failed: Result<(), ()> = host.transaction(|host, _| {
        let _step = poll(host, &round, pos, &NETHER, 0);
        Err(())
    });
    assert!(failed.is_err());
    assert!(DEFERRED.lock().unwrap().is_empty());
    assert_eq!(
        progress(&data_at(&mut host, core).unwrap(), &NETHER),
        Some((0, 3600))
    );

    let step = poll(&mut host, &round, pos, &NETHER, 0);
    assert_eq!(step.outcome.energy, 512);
    assert!(!step.outcome.melt);
    round.commit(&mut EnergyHost(&mut host), level, step);
    let mut effect = queued(pos);
    let mut pulses = Vec::new();
    let mut reads = Vec::new();
    for (at, answer) in [
        (
            150,
            Ok(ExistingFullBlock::Present("minecraft:stone".into())),
        ),
        (151, Err(SavedBlockReadError::Busy)),
        (152, Ok(ExistingFullBlock::Waiting)),
        (
            153,
            Ok(ExistingFullBlock::Present("minecraft:water".into())),
        ),
    ] {
        let stalled = poll(&mut host, &ReactorRound::default(), pos, &NETHER, 0);
        assert_eq!(stalled.outcome.energy, 0);
        assert!(stalled.outcome.deferred.is_none());
        assert_eq!(
            retry_deferred(
                &mut EnergyHost(&mut host),
                level,
                pos,
                at,
                &rolls,
                &mut effect,
                |_, _, pos| pulses.push(pos),
                |_, _, block| {
                    reads.push(block);
                    answer.clone()
                },
            ),
            at != 153
        );
        assert_eq!(pulses.len(), usize::from(at > 150));
        assert_eq!(reads.len(), (at - 150) as usize);
        let op = Operation::load(&data_at(&mut host, core).unwrap(), &NETHER)
            .unwrap()
            .unwrap();
        assert_eq!(op.progress, 1);
        assert_eq!(op.pending_water, at != 153);
        assert!(!op.missing_water);
    }
    assert_eq!(pulses, [pos]);
    assert_eq!(reads, [[64, 64, 40]; 3]);
    assert_eq!(
        poll(&mut host, &ReactorRound::default(), pos, &NETHER, 0)
            .outcome
            .energy,
        512
    );
}

#[test]
fn live_regulators_commit_distinct_samples_and_keep_wither_when_the_buffer_fills() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [40, 317, 40];
    let mut host = running(&NETHER, pos, 0);
    let level = host.level.level();
    let core = storage(level, pos, &NETHER);
    let mut round = ReactorRound::default();
    let rolls = Rolls::default();
    for (charge, energy) in [(0, 512), (512, 512), (32_768, 0)] {
        let step = poll(&mut host, &round, pos, &NETHER, charge);
        assert_eq!(step.outcome.energy, energy);
        round.commit(&mut EnergyHost(&mut host), level, step);
    }
    let mut effect = queued(pos);
    let mut pulses = Vec::new();
    let mut reads = Vec::new();
    assert!(!retry_deferred(
        &mut EnergyHost(&mut host),
        level,
        pos,
        151,
        &rolls,
        &mut effect,
        |_, _, pos| pulses.push(pos),
        |_, _, block| {
            reads.push(block);
            Ok(ExistingFullBlock::Present(if reads.len() == 1 {
                "minecraft:water".into()
            } else {
                "minecraft:stone".into()
            }))
        },
    ));
    // EnergyHost seeds its random source with 17, selecting SW then W.
    assert_eq!(reads, [[39, 317, 41], [39, 317, 40]]);
    assert_eq!(pulses, [pos; 3]);
    let op = Operation::load(&data_at(&mut host, core).unwrap(), &NETHER)
        .unwrap()
        .unwrap();
    assert_eq!(op.progress, 2);
    assert!(!op.pending_water && op.missing_water);

    let mut next = ReactorRound::default();
    let step = poll(&mut host, &next, pos, &NETHER, 0);
    assert_eq!(step.outcome.energy, 0);
    assert!(step.outcome.melt);
    next.commit(&mut EnergyHost(&mut host), level, step);
    next.finish(&mut EnergyHost(&mut host), level);
    let mut melt = queued(pos);
    // The test host rejects the lava write. Only that write can retry.
    for tick in [152, 153] {
        assert!(retry_deferred(
            &mut EnergyHost(&mut host),
            level,
            pos,
            tick,
            &rolls,
            &mut melt,
            |_, _, pos| pulses.push(pos),
            |_, _, _| panic!("melting must not request a new sample"),
        ));
        assert_eq!(pulses, [pos; 4]);
        assert_eq!(
            progress(&data_at(&mut host, core).unwrap(), &NETHER),
            Some((3, 3600))
        );
    }
}

#[test]
fn a_busy_neighbor_cannot_save_a_live_uranium_core_without_its_last_coolant() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [63, 64, 40];
    let mut host = running(&NUCLEAR, pos, 2399);
    let level = host.level.level();
    let mut round = ReactorRound::default();
    let step = poll(&mut host, &round, pos, &NUCLEAR, 0);
    assert!(step.outcome.melt && step.outcome.finished.is_none());
    assert_eq!(step.outcome.energy, 0);
    round.commit(&mut EnergyHost(&mut host), level, step);
    round.finish(&mut EnergyHost(&mut host), level);
    let meltdown = queued(pos);
    assert!(matches!(meltdown.action, DeferredAction::Melt));
    assert_eq!(meltdown.finished_fuel, Some(0));
    let data = data_at(&mut host, storage(level, pos, &NUCLEAR)).unwrap();
    assert_eq!(progress(&data, &NUCLEAR), Some((2400, 2400)));
    assert!(stack_in(&host, &data, OUTPUT).is_none());
}

#[test]
fn paper_selects_a_live_water_neighbor_in_the_scheduled_task_after_extra_tick() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [40, 317, 40];
    let mut host = running(&NETHER, pos, 0);
    let level = host.level.level();
    let core = storage(level, pos, &NETHER);
    let mut round = ReactorRound::default();
    let rolls = Rolls::default();
    let step = poll(&mut host, &round, pos, &NETHER, 0);
    assert_eq!(step.outcome.energy, 512);
    round.commit(&mut EnergyHost(&mut host), level, step);
    let mut effect = queued(pos);
    // On Paper the synchronous effect runs before checkForWaterBlocks.
    // One intervening random action takes SW. W, the next draw, is water.
    let mut other = None;
    let mut reads = Vec::new();
    for now in [150, 151, 152] {
        assert_eq!(
            retry_deferred(
                &mut EnergyHost(&mut host),
                level,
                pos,
                now,
                &rolls,
                &mut effect,
                |_, _, _| {
                    assert_eq!(now, 151);
                    assert!(other.is_none());
                    other = rolls.next_from(8, || Some(LegacyRandom::new(17)));
                },
                |_, _, at| {
                    reads.push(at);
                    if now == 151 {
                        Err(SavedBlockReadError::Busy)
                    } else {
                        let id = if at == [39, 317, 40] {
                            "minecraft:water"
                        } else {
                            "minecraft:stone"
                        };
                        Ok(ExistingFullBlock::Present(id.into()))
                    }
                },
            ),
            now != 152
        );
    }
    assert_eq!((other, reads), (Some(5), vec![[39, 317, 40]; 2]));
    let menu = data_at(&mut host, core).unwrap();
    let operation = Operation::load(&menu, &NETHER).unwrap().unwrap();
    assert!(!operation.pending_water && !operation.missing_water);
    assert_eq!(operation.progress, 1);
}

#[test]
fn a_foreign_region_must_not_pick_the_uranium_water_sample() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [-17, 64, 15];
    let mut host = running(&NUCLEAR, pos, 0);
    let level = host.level.level();
    let rolls = Rolls::default();
    let mut round = ReactorRound::default();
    let step = poll(&mut host, &round, pos, &NUCLEAR, 0);
    assert_eq!(step.outcome.energy, 250);
    round.commit(&mut EnergyHost(&mut host), level, step);
    let mut effect = queued(pos);
    let local = std::mem::take(&mut host.level);
    EnergyHost::set_foreign_column(Some(pos));
    let mut reads = Vec::new();
    let mut check = |host: &mut FakeHost, effect: &mut Deferred| {
        retry_deferred(
            &mut EnergyHost(host),
            level,
            pos,
            151,
            &rolls,
            effect,
            |_, _, _| panic!("nuclear reactor must not pulse"),
            |_, _, at| {
                reads.push(at);
                Ok(ExistingFullBlock::Present("minecraft:water".into()))
            },
        )
    };
    let pending = check(&mut host, &mut effect);
    EnergyHost::set_foreign_column(None);
    host.level = local;
    assert!(pending);
    assert_eq!(rolls.next_from(8, || Some(LegacyRandom::new(17))), Some(5));
    assert!(!check(&mut host, &mut effect));
    assert_eq!(reads, [[-18, 64, 15]]);
}

#[test]
fn interleaved_regulators_draw_in_poll_order_even_if_the_first_sample_is_dry() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let a = [40, 317, 40];
    let b = [20, 317, 20];
    let mut host = running(&NETHER, a, 0);
    // FakeHost shares its marker between all live holders. Retain A's
    // verified saved account and leave only B resident.
    host.level = Default::default();
    install(&mut host, &NETHER, b, 0);
    let level = host.level.level();
    let rolls = Rolls::default();
    let mut round = ReactorRound::default();
    for pos in [a, b, a] {
        let step = host
            .transaction(|host, tx| {
                round.poll(&mut EnergyHost(host), tx, level, pos, &NETHER, 0, pos == b)
            })
            .unwrap()
            .unwrap();
        assert_eq!(step.outcome.energy, 512);
        round.commit(&mut EnergyHost(&mut host), level, step);
    }
    let mut pending = DEFERRED
        .lock()
        .unwrap()
        .remove("minecraft:overworld")
        .unwrap();
    let mut pulses = Vec::new();
    let mut reads = Vec::new();
    for now in [150, 151, 152] {
        run_pending(
            &mut EnergyHost(&mut host),
            level,
            now,
            1,
            &rolls,
            &mut pending,
            |_, _, pos| {
                assert_eq!(now, 151);
                pulses.push(pos);
            },
            |_, _, at| {
                reads.push(at);
                if at[0] < 30 && now == 151 {
                    return Err(SavedBlockReadError::Busy);
                }
                let id = if at[0] < 30 {
                    "minecraft:water"
                } else {
                    "minecraft:stone"
                };
                Ok(ExistingFullBlock::Present(id.into()))
            },
        );
    }
    assert!(pending.order.is_empty() && pending.effects.is_empty());
    assert_eq!(pulses, [a, b, a]);
    // Draws SW, W, then the third draw consumed even though A is dry.
    assert_eq!(reads, [[19, 317, 20], [39, 317, 41], [19, 317, 20]]);
    let reference = Rolls::default();
    for _ in 0..3 {
        reference
            .next_from(8, || Some(LegacyRandom::new(17)))
            .unwrap();
    }
    assert_eq!(
        rolls.next_from(65536, || None),
        reference.next_from(65536, || None)
    );
    for (pos, dry, progress) in [(a, true, 2), (b, false, 1)] {
        let data = data_at(&mut host, storage(level, pos, &NETHER)).unwrap();
        let op = Operation::load(&data, &NETHER).unwrap().unwrap();
        assert_eq!(
            (op.missing_water, op.pending_water, op.progress),
            (dry, false, progress)
        );
    }
}

#[test]
fn a_busy_foreign_column_cannot_starve_the_fifth_cold_reactor() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    // A foreign column may also be encountered exactly when the four
    // readable columns have used the entire budget.
    for foreign in 0..5 {
        check_fifth_core(foreign);
    }
}

fn check_fifth_core(foreign: usize) {
    let sites = [8, 24, 40, 56, 72, 88].map(|x| [x, 64, 8]);
    let foreign = sites[foreign];
    let last = sites[5];
    let mut host = running(&NUCLEAR, sites[0], 0);
    let level = host.level.level();
    for pos in sites {
        if pos != sites[0] {
            install(&mut host, &NUCLEAR, pos, 0);
        }
        // The first four accessible cores have empty menus. The foreign
        // core has a spare too, so consuming it would expose a bad retry.
        seed_nuclear_reactor(&mut host, level, pos, None, pos == last || pos == foreign);
        host.level = Default::default();
    }

    EnergyHost::set_foreign_column(Some(foreign));
    let mut cursor = None;
    let mut ignited = false;
    for tick in 0..=sites.len() {
        EnergyHost::set_saved_column_tick(Some(150 + tick as i64));
        let mut round = ReactorRound::resume(cursor);
        // Keep the same regulator order on every tick. Starting from
        // scratch would exhaust the four-column budget before reaching last.
        for pos in sites {
            let step = host
                .transaction(|host, tx| {
                    round.poll(&mut EnergyHost(host), tx, level, pos, &NUCLEAR, 0, false)
                })
                .unwrap();
            if let Some(step) = step {
                assert!(!step.outcome.melt && step.outcome.energy == 0);
                round.commit(&mut EnergyHost(&mut host), level, step);
            }
        }
        cursor = round.next_cold();
        round.finish(&mut EnergyHost(&mut host), level);

        let menu = data_at(&mut host, storage(level, last, &NUCLEAR)).unwrap();
        if let Some(operation) = Operation::load(&menu, &NUCLEAR).unwrap() {
            assert!(tick > 0, "the first tick must exhaust its four columns");
            assert_eq!((operation.fuel_index, operation.progress), (0, 0));
            assert!(stack_in(&host, &menu, 0).is_none());
            ignited = true;
            break;
        }
        assert_eq!(stack_in(&host, &menu, 0).unwrap().count(), 1);
    }
    EnergyHost::set_saved_column_tick(None);
    EnergyHost::set_foreign_column(None);
    assert!(
        ignited,
        "the fifth accessible core never received a port read"
    );
    let untouched = data_at(&mut host, storage(level, foreign, &NUCLEAR)).unwrap();
    assert!(Operation::load(&untouched, &NUCLEAR).unwrap().is_none());
    assert_eq!(stack_in(&host, &untouched, 0).unwrap().count(), 1);
}

#[test]
fn a_busy_foreign_column_leaves_both_readable_cold_reactors_active_every_round() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let [a, foreign, c] = [8, 24, 40].map(|x| [x, 64, 8]);
    let mut host = running(&NUCLEAR, a, 0);
    let level = host.level.level();
    for pos in [a, foreign, c] {
        if pos != a {
            install(&mut host, &NUCLEAR, pos, 0);
        }
        seed_nuclear_reactor(&mut host, level, pos, None, false);
        host.level = Default::default();
    }

    EnergyHost::set_foreign_column(Some(foreign));
    let mut cursor = None;
    for tick in 150..=152 {
        EnergyHost::set_saved_column_tick(Some(tick));
        let mut round = ReactorRound::resume(cursor);
        let mut visited = Vec::new();
        for pos in [a, foreign, c] {
            let step = host
                .transaction(|host, tx| {
                    round.poll(&mut EnergyHost(host), tx, level, pos, &NUCLEAR, 0, false)
                })
                .unwrap();
            if let Some(step) = step {
                visited.push(pos);
                round.commit(&mut EnergyHost(&mut host), level, step);
            }
        }
        cursor = round.next_cold();
        round.finish(&mut EnergyHost(&mut host), level);
        // A foreign owner never consumes a slot in the four-column budget.
        assert_eq!(visited, [a, c], "cold reactor visits on tick {tick}");
    }
    EnergyHost::set_saved_column_tick(None);
    EnergyHost::set_foreign_column(None);
}

#[test]
fn a_later_melt_does_not_steal_another_cores_draw() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let a = [40, 317, 40];
    let b = [20, 317, 20];
    let mut host = running(&NUCLEAR, a, COOLANT_DURATION - 2);
    host.level = Default::default();
    install(&mut host, &NUCLEAR, b, 0);
    let level = host.level.level();
    let rolls = Rolls::default();
    let mut round = ReactorRound::default();
    for (pos, melt) in [(a, false), (b, false), (a, true)] {
        let step = host
            .transaction(|host, tx| {
                round.poll(&mut EnergyHost(host), tx, level, pos, &NUCLEAR, 0, pos == b)
            })
            .unwrap()
            .unwrap();
        assert_eq!(step.outcome.melt, melt);
        round.commit(&mut EnergyHost(&mut host), level, step);
    }
    round.finish(&mut EnergyHost(&mut host), level);
    let mut pending = DEFERRED
        .lock()
        .unwrap()
        .remove("minecraft:overworld")
        .unwrap();
    let mut reads = Vec::new();
    for now in [151, 152] {
        run_pending(
            &mut EnergyHost(&mut host),
            level,
            now,
            1,
            &rolls,
            &mut pending,
            |_, _, _| panic!("no Wither pulse"),
            |_, _, at| {
                reads.push(at);
                Ok(ExistingFullBlock::Present("minecraft:water".into()))
            },
        );
    }
    // A's first poll selected SW. No terrain access is needed after its melt.
    assert_eq!(reads, [[19, 317, 20]]);
}
