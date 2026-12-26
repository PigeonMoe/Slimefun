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
    let level = host.level.level();
    host.level.set_block(pos, "minecraft:player_head");
    host.level.block_entity(pos);
    Networks::default().bind_fixture_node(
        &mut host,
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
    assert!(save(&mut host, storage(level, pos, spec), menu));
    host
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
        .unwrap();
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
        round.commit(&mut EnergyHost(&mut host), level, &rolls, step);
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
    round.commit(&mut EnergyHost(&mut host), level, &rolls, step);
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
        round.commit(&mut EnergyHost(&mut host), level, &rolls, step);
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
    next.commit(&mut EnergyHost(&mut host), level, &rolls, step);
    next.finish(&mut EnergyHost(&mut host), level, &rolls);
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
    let rolls = Rolls::default();
    let step = poll(&mut host, &round, pos, &NUCLEAR, 0);
    assert!(step.outcome.melt && step.outcome.finished.is_none());
    assert_eq!(step.outcome.energy, 0);
    round.commit(&mut EnergyHost(&mut host), level, &rolls, step);
    round.finish(&mut EnergyHost(&mut host), level, &rolls);
    let meltdown = queued(pos);
    assert!(matches!(meltdown.action, DeferredAction::Melt));
    assert_eq!(meltdown.finished_fuel, Some(0));
    let data = data_at(&mut host, storage(level, pos, &NUCLEAR)).unwrap();
    assert_eq!(progress(&data, &NUCLEAR), Some((2400, 2400)));
    assert!(stack_in(&host, &data, OUTPUT).is_none());
}
