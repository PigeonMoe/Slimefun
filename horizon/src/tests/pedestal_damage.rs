// SPDX-License-Identifier: GPL-3.0-only

use super::{Slimefun, click_fixture::POS, click_world};
use mod_api::{Attachments, Compound, Flow, GameMode, Hooks, Tag};

const DIM: &str = "minecraft:overworld";
const OTHER: [i32; 3] = [1, 64, 0];

fn pedestal(item: Option<Tag>) -> Attachments {
    let mut marker = Compound::from([("id".into(), Tag::String("ANCIENT_PEDESTAL".into()))]);
    if let Some(item) = item {
        marker.insert("item".into(), item);
    }
    Attachments::from_nbt(Compound::from([(
        "slimefun".into(),
        Tag::compound([(
            "ancient_altar_device",
            Tag::compound([("value", Tag::Compound(marker))]),
        )]),
    )]))
}

fn stack(id: &str, count: i32) -> Tag {
    Tag::compound([("id", Tag::String(id.into())), ("count", Tag::Int(count))])
}

#[test]
fn breaking_a_pedestal_must_be_able_to_return_its_original_offering() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = click_world();
    let plugin = Slimefun::default();
    host.blocks = &[(POS, "minecraft:dispenser")];
    host.game.level.block_entity(POS);
    host.veto = false;
    let state = host.level.block_state(&host, POS).unwrap();
    let mut event = mod_api::BreakBlockEvent {
        pos: POS,
        state,
        exp_to_drop: &mut None,
        cancelled: false,
    };
    // The break hook also runs without an acting player, e.g. for devices.
    host.game.attachments = pedestal(Some(stack("addon:missing", 1)));
    assert_eq!(plugin.break_block(&mut host, &mut event), Flow::Cancel);
    host.game.players.acting = Some(1);
    for mode in [GameMode::Survival, GameMode::Creative] {
        host.mode = Some(mode);
        for item in [
            stack("addon:missing", 1),
            stack("minecraft:stick", 0),
            stack("minecraft:stick", 100),
            Tag::String("bad".into()),
            Tag::compound([("id", Tag::String("minecraft:stick".into()))]),
            Tag::compound([
                ("id", Tag::String("minecraft:stick".into())),
                ("count", Tag::Int(1)),
                ("components", Tag::Int(5)),
            ]),
        ] {
            host.game.attachments = pedestal(Some(item));
            let before = host.game.attachments.to_nbt();
            assert_eq!(plugin.break_block(&mut host, &mut event), Flow::Cancel);
            assert_eq!(host.game.attachments.to_nbt(), before);
            assert!(host.block_events.is_empty());
        }
    }
    // Once the data is readable again no protection remains cached.
    host.game.players.acting = None;
    for item in [Some(stack("minecraft:stick", 3)), None] {
        host.game.attachments = pedestal(item);
        assert_eq!(plugin.break_block(&mut host, &mut event), Flow::Continue);
    }
    host.game.attachments = Attachments::default();
    assert_eq!(plugin.break_block(&mut host, &mut event), Flow::Continue);
}

#[test]
fn an_unreadable_offering_protects_only_its_own_pedestal_from_world_damage() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = click_world();
    let plugin = Slimefun::default();
    host.blocks = &[(POS, "minecraft:dispenser"), (OTHER, "minecraft:dispenser")];
    host.game.level.block_entity(POS);
    let state = host.level.block_state(&host, POS).unwrap();
    host.game.attachments = pedestal(Some(stack("addon:missing", 1)));
    let before = host.game.attachments.to_nbt();
    let mut blocks = vec![POS, OTHER];
    plugin.explosion_blocks(
        &mut host,
        &mut mod_api::ExplosionBlocksEvent {
            dimension: DIM,
            source_id: "minecraft:tnt",
            entity_source: true,
            origin: POS,
            local_second: 0,
            blocks: &mut blocks,
            cancelled: false,
        },
    );
    assert_eq!(blocks, [OTHER]);
    for kind in ["minecraft:wither", "minecraft:ender_dragon"] {
        let mut event = mod_api::LivingDestroyBlockEvent {
            entity: 2,
            kind,
            pos: POS,
            state,
            cancelled: false,
        };
        assert_eq!(
            plugin.living_destroy_block(&mut host, &mut event),
            Flow::Cancel
        );
        event.pos = OTHER;
        assert_eq!(
            plugin.living_destroy_block(&mut host, &mut event),
            Flow::Continue
        );
    }
    let mut blocks = vec![POS, OTHER];
    plugin.wind_burst(
        &mut host,
        &mut mod_api::WindBurstEvent {
            dimension: DIM,
            center: [0.0; 3],
            blocks: &mut blocks,
        },
    );
    assert_eq!(blocks, [OTHER]);
    assert_eq!(host.game.attachments.to_nbt(), before);
}
