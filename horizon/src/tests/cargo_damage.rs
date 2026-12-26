// SPDX-License-Identifier: GPL-3.0-only

use super::{Slimefun, click_fixture::POS, click_world};
use mod_api::{Compound, Flow, Hooks, Tag, prelude::*};

const DIM: &str = "minecraft:overworld";
const BESIDE: [i32; 3] = [1, 64, 0];

fn marker(node: &str, sample: &str) -> Compound {
    let item = |id: &str| Tag::compound([("id", Tag::String(id.into())), ("count", Tag::Int(2))]);
    Compound::from([
        ("id".into(), Tag::String(node.into())),
        (
            "cargo".into(),
            Tag::compound([
                ("channel", Tag::Int(0)),
                (
                    "filters",
                    Tag::compound([("19", item("minecraft:stick")), ("20", item(sample))]),
                ),
            ]),
        ),
    ])
}

#[test]
fn unreadable_cargo_survives_player_mob_explosion_and_wind_damage() {
    let mut host = click_world();
    let plugin = Slimefun::default();
    host.game.level.block_entity(POS);
    host.blocks = &[
        (POS, "minecraft:player_wall_head"),
        (BESIDE, "minecraft:player_wall_head"),
    ];
    host.game.players.acting = Some(1);
    let state = host.level.block_state(&host, POS).unwrap();
    for node in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
        let original = marker(node, "addon:missing");
        host.saved_network = Some(original.clone());
        assert!(
            crate::network_runtime::cargo_filter_items(&original, |name| {
                host.item_key(&mod_api::Identifier::parse(name).ok()?)
            })
            .is_none()
        );
        let mut experience = None;
        let mut event = mod_api::BreakBlockEvent {
            pos: POS,
            state,
            exp_to_drop: &mut experience,
            cancelled: false,
        };
        assert_eq!(plugin.break_block(&mut host, &mut event), Flow::Cancel);
        assert!(host.block_events.is_empty());
        for kind in ["minecraft:wither", "minecraft:ender_dragon"] {
            let mut damage = mod_api::LivingDestroyBlockEvent {
                entity: 2,
                kind,
                pos: POS,
                state,
                cancelled: false,
            };
            assert_eq!(
                plugin.living_destroy_block(&mut host, &mut damage),
                Flow::Cancel
            );
        }
        let mut blocks = vec![POS, BESIDE];
        let mut explosion = mod_api::ExplosionBlocksEvent {
            dimension: DIM,
            source_id: "minecraft:tnt",
            entity_source: true,
            origin: POS,
            local_second: 0,
            blocks: &mut blocks,
            cancelled: false,
        };
        assert_eq!(
            plugin.explosion_blocks(&mut host, &mut explosion),
            Flow::Continue
        );
        assert_eq!(blocks, [BESIDE]);
        let mut blocks = vec![POS];
        plugin.wind_burst(
            &mut host,
            &mut mod_api::WindBurstEvent {
                dimension: DIM,
                center: [0.0; 3],
                blocks: &mut blocks,
            },
        );
        assert!(blocks.is_empty());
        assert_eq!(host.saved_network.as_ref(), Some(&original));
    }
}

#[test]
fn ordinary_heads_and_readable_filters_remain_breakable() {
    let mut host = click_world();
    host.game.level.block_entity(POS);
    let level = host.level;
    let check = |host: &mut super::click_fixture::Fixture| {
        crate::network_runtime::protect_cargo_at(
            host,
            level,
            POS,
            crate::inventory_destruction::Drops::BlockLoot,
        )
    };
    host.blocks = &[(POS, "minecraft:player_wall_head")];
    assert!(!check(&mut host));
    for node in ["CARGO_NODE_OUTPUT", "OTHER_NODE"] {
        host.saved_network = Some(marker(node, "addon:missing"));
        assert!(!check(&mut host));
    }
    let id = "CARGO_NODE_INPUT";
    host.saved_network = Some(Compound::from([("id".into(), Tag::String(id.into()))]));
    assert!(!check(&mut host));
    host.saved_network
        .as_mut()
        .unwrap()
        .insert("cargo".into(), Tag::Int(2));
    assert!(check(&mut host));
    host.blocks = &[(POS, "minecraft:player_head")];
    assert!(!check(&mut host));
    host.blocks = &[(POS, "minecraft:player_wall_head")];
    host.saved_network = Some(marker(id, "minecraft:stick"));
    assert!(!check(&mut host));
    let drops =
        crate::network_runtime::cargo_filter_items(host.saved_network.as_ref().unwrap(), |name| {
            host.item_key(&mod_api::Identifier::parse(name).ok()?)
        });
    let drops = drops.unwrap();
    assert_eq!(drops.len(), 2);
    assert_eq!(drops.iter().map(|item| item.count()).sum::<u32>(), 4);
}
