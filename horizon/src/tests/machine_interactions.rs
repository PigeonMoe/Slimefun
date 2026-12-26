// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Slimefun,
    click_fixture::{Fixture, POS, WORKBENCH},
    click_world,
};
use crate::{energy_gadgets::MULTIMETER, tape_measure::TAPE_MEASURE};
use mod_api::{
    Flow, GameMode, Hand, Identifier, InteractionResult, ItemStack, Tag,
    TriState::{Default, False},
    prelude::*,
};

fn scenario(mode: GameMode) -> (Slimefun, Fixture) {
    let mut host = click_world();
    host.mode = Some(mode);
    host.crouching = false;
    host.game.players.acting = Some(1);
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .insert(
            "PlayerPersisted".into(),
            Tag::compound([
                ("slimefun:trash_can", Tag::Byte(1)),
                ("slimefun:tape_measure", Tag::Byte(1)),
                ("slimefun:multimeter", Tag::Byte(1)),
            ]),
        );
    (Slimefun::default(), host)
}

#[test]
fn inventory_handlers_use_the_active_hand_and_secondary_action_in_all_play_modes() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for mode in [GameMode::Adventure, GameMode::Survival, GameMode::Creative] {
        let (plugin, mut host) = scenario(mode);
        host.mark_crafter("TRASH_CAN_BLOCK");
        let stack = ItemStack::of(
            host.item_key(&Identifier::parse("minecraft:stick").unwrap())
                .unwrap(),
        );
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .slots
            .insert(0, stack.clone());
        host.next_window = Some(56);
        host.shift_key = Some(true);
        for (hand, block, cancelled) in [
            (Hand::Main, Default, false),
            (Hand::Off, Default, false),
            (Hand::Main, False, false),
            (Hand::Main, Default, true),
        ] {
            assert_eq!(
                host.block_click(&plugin, hand, block, Default, cancelled, Some(&stack))
                    .0
                    .0,
                Flow::Continue
            );
            assert_eq!(host.menu_attempts, 0);
        }
        host.crouching = true;
        host.shift_key = Some(false);
        assert_eq!(
            host.block_click(&plugin, Hand::Main, Default, False, false, Some(&stack))
                .0,
            (Flow::Cancel, InteractionResult::Consume)
        );
        assert_eq!(host.gps.title, "Trash Can");
        assert_eq!(host.active_window, Some(56));
        assert_eq!(host.menu_attempts, 1);
        host.shift_key = Some(true);
        host.game.players.get_mut(1).unwrap().slots.remove(&0);
        host.next_window = Some(57);
        assert_eq!(
            host.block_click(&plugin, Hand::Main, Default, Default, false, None)
                .0,
            (Flow::Cancel, InteractionResult::Consume)
        );
        assert_eq!(host.active_window, Some(57));
        assert_eq!(host.menu_attempts, 2);
    }
}

#[test]
fn device_checks_follow_click_and_research_and_precede_inventory_open_or_scan() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (id, research) in [
        ("TRASH_CAN_BLOCK", "trash_can"),
        ("GPS_CONTROL_PANEL", "gps_setup"),
        ("GPS_GEO_SCANNER", "geo_scanner"),
        ("ELECTRIC_FURNACE", "electric_furnaces"),
        ("COMPOSTER", "composter"),
        ("CRUCIBLE", "crucible"),
    ] {
        let (plugin, mut host) = scenario(GameMode::Survival);
        if matches!(id, "COMPOSTER" | "CRUCIBLE") {
            host.blocks = &[(POS, "minecraft:cauldron")];
            let level = host.level;
            plugin.networks.lock().unwrap().bind_fixture_node(
                &mut host,
                level,
                POS,
                id,
                &toml::Table::new(),
                true,
            );
        } else {
            host.mark_crafter(id);
            if id == "ELECTRIC_FURNACE" {
                host.blocks = &[(POS, "minecraft:furnace")];
            }
        }
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .persistent_data
            .insert(
                "PlayerPersisted".into(),
                Tag::compound([(format!("slimefun:{research}").as_str(), Tag::Byte(1))]),
            );
        host.next_window = Some(19);
        host.device_veto = true;
        let click = |host: &mut Fixture, block, cancelled| {
            host.block_click(&plugin, Hand::Main, block, Default, cancelled, None)
                .0
        };
        for (block, cancelled) in [(False, false), (Default, true)] {
            assert_eq!(click(&mut host, block, cancelled).0, Flow::Continue);
        }
        assert!(host.block_events.is_empty());
        assert_eq!(
            click(&mut host, Default, false),
            (Flow::Cancel, InteractionResult::Consume),
            "{id}"
        );
        assert_eq!(host.block_events.len(), 1, "{id}");
        assert_eq!(host.block_events[0].1["slimefun_block"], id);
        assert_eq!(host.menu_attempts, 0);
        assert_eq!(host.tasks, 0);
        assert_eq!(
            host.handler_messages.is_empty(),
            matches!(id, "COMPOSTER" | "CRUCIBLE")
        );
        host.device_grant = Some(if id.starts_with("GPS_") {
            "slimefun.gps.bypass"
        } else {
            "slimefun.inventory.bypass"
        });
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .persistent_data
            .clear();
        assert_eq!(click(&mut host, Default, false).0, Flow::Cancel, "{id}");
        assert_eq!(host.menu_attempts, 0);
        assert_eq!(host.block_events.len(), 1);
    }
}

#[test]
fn blocked_and_unresearched_machines_never_open_an_inventory_in_adventure() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = scenario(GameMode::Adventure);
    host.next_window = Some(8);
    host.mark_crafter("TRASH_CAN_BLOCK");
    assert_eq!(
        host.block_click(&plugin, Hand::Main, False, Default, false, None)
            .0,
        (Flow::Continue, InteractionResult::Pass)
    );
    assert_eq!(
        host.block_click(&plugin, Hand::Off, Default, Default, false, None)
            .0,
        (Flow::Continue, InteractionResult::Pass)
    );
    assert_eq!(host.menu_attempts, 0);
    assert!(host.handler_messages.is_empty());
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .clear();
    for id in [
        "TRASH_CAN_BLOCK",
        "ELECTRIC_FURNACE",
        "PROGRAMMABLE_ANDROID",
        "CARGO_NODE_INPUT",
    ] {
        host.mark_crafter(id);
        if id == "ELECTRIC_FURNACE" {
            host.blocks = &[(POS, "minecraft:furnace")];
        }
        if id == "CARGO_NODE_INPUT" {
            host.blocks = &[(POS, "minecraft:player_wall_head")];
        }
        assert_eq!(
            host.block_click(&plugin, Hand::Main, Default, Default, false, None)
                .0,
            (Flow::Cancel, InteractionResult::Fail),
            "{id}"
        );
        assert_eq!(host.menu_attempts, 0);
        assert_eq!(host.handler_messages.len(), 1, "{id}");
        host.handler_messages.clear();
    }
}

#[test]
fn adventure_hand_tools_run_once_and_leave_denied_items_alone() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = scenario(GameMode::Adventure);
    host.mark_crafter("SMALL_CAPACITOR");
    for (kind, count) in [(MULTIMETER, 3), (TAPE_MEASURE, 1)] {
        let stack = kind.stack(&host, 1).unwrap();
        for (hand, slot) in [(Hand::Main, 0), (Hand::Off, -106)] {
            host.game
                .players
                .get_mut(1)
                .unwrap()
                .slots
                .insert(slot, stack.clone());
            host.handler_messages.clear();
            host.block_click(&plugin, hand, False, False, false, Some(&stack));
            assert!(host.handler_messages.is_empty());
            assert_eq!(
                host.block_click(&plugin, hand, False, Default, false, Some(&stack))
                    .0,
                (Flow::Cancel, InteractionResult::Consume)
            );
            assert_eq!(host.handler_messages.len(), count);
            if kind == MULTIMETER {
                let line = host.handler_messages[1].plain();
                assert!(line.contains("12 J") && line.contains("128 J"), "{line}");
            }
            assert!(
                plugin
                    .item_clicks
                    .consume_fallthrough(&host, 1, hand, &stack)
            );
            assert!(
                !plugin
                    .item_clicks
                    .consume_fallthrough(&host, 1, hand, &stack)
            );
            assert_eq!(
                host.game.players.get(1).unwrap().slots.get(&slot),
                Some(&stack)
            );
        }
    }
}

#[test]
fn adventure_workbench_checks_the_multiblock_event_even_when_sneaking() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = scenario(GameMode::Adventure);
    host.blocks = WORKBENCH;
    host.shift_key = Some(true);
    assert_eq!(
        host.block_click(&plugin, Hand::Main, False, Default, false, None)
            .0
            .0,
        Flow::Continue
    );
    assert!(host.events.is_empty());
    assert_eq!(
        host.block_click(&plugin, Hand::Main, Default, Default, false, None)
            .0,
        (Flow::Cancel, InteractionResult::Consume)
    );
    assert_eq!(host.events.len(), 1);
    assert_eq!(host.events[0]["multiblock"], "ENHANCED_CRAFTING_TABLE");
    assert!(host.handler_messages.is_empty());
}

#[test]
fn android_interfaces_allow_vanilla_dispensing_only_over_a_hopper_and_leave_pedestals_protected() {
    use mod_api::{BlockDispensePreEvent, Compound, Hooks};

    const BELOW: [i32; 3] = [0, 63, 0];
    const FRONT: [i32; 3] = [0, 64, -1];
    const OVER_HOPPER: &[([i32; 3], &str)] =
        &[(POS, "minecraft:dispenser"), (BELOW, "minecraft:hopper")];
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = Slimefun::default();
    let mut host = click_world();
    host.game.level.block_entity(POS);
    let dispense = |host: &Fixture| {
        plugin.block_dispense_pre(
            host,
            &mut BlockDispensePreEvent {
                dimension: "minecraft:overworld",
                pos: POS,
                target: FRONT,
                item: "minecraft:iron_ingot",
                cancelled: false,
            },
        )
    };

    host.blocks = &[(POS, "minecraft:dispenser")];
    assert_eq!(dispense(&host), Flow::Continue);
    for id in ["ANDROID_INTERFACE_ITEMS", "ANDROID_INTERFACE_FUEL"] {
        host.saved_network = Some(Compound::from([("id".into(), Tag::String(id.into()))]));
        host.blocks = &[(POS, "minecraft:dispenser")];
        assert_eq!(dispense(&host), Flow::Cancel, "{id}");
        host.blocks = &[(POS, "minecraft:dispenser"), (FRONT, "minecraft:hopper")];
        assert_eq!(dispense(&host), Flow::Cancel, "{id}");
        host.blocks = OVER_HOPPER;
        assert_eq!(dispense(&host), Flow::Continue, "{id}");
        host.blocks = &[(POS, "minecraft:dropper")];
        assert_eq!(dispense(&host), Flow::Continue, "{id}");
    }
    host.saved_network = None;
    host.marked_pedestal = true;
    host.blocks = OVER_HOPPER;
    assert_eq!(dispense(&host), Flow::Cancel);
}

#[test]
fn restored_android_pauses_on_edit_and_rejects_a_stale_or_revoked_edit() {
    use crate::{android_machine, android_program::Script};
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = scenario(GameMode::Adventure);
    plugin.guide.configure_languages(Some(
        &toml::from_str("language='zh-CN'\nauto-detect-language=false").unwrap(),
    ));
    host.mark_crafter("PROGRAMMABLE_ANDROID");
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .insert(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:programmable_androids", Tag::Byte(1))]),
        );
    let level = host.level;
    let saved =
        "owner='00000000-0000-0000-0000-000000000001'\npaused='false'\nscript='START-WAIT-REPEAT'"
            .parse::<toml::Table>()
            .unwrap();
    android_machine::restore_paper(&mut host, POS, &saved, None).unwrap();
    host.next_window = Some(75);
    assert_eq!(
        host.block_click(&plugin, Hand::Main, Default, Default, false, None)
            .0,
        (Flow::Cancel, InteractionResult::Consume)
    );
    assert_eq!(host.gps.title, "Programmable Android");
    assert_eq!(host.active_window, Some(75));
    let click = |host: &mut Fixture, window, slot, button| {
        host.next_window = Some(window + 1);
        plugin.androids.clicked(
            &plugin.guide,
            host,
            &mod_api::MenuClickedEvent {
                uuid: 1,
                window,
                slot,
                mode: 0,
                button,
            },
        );
    };
    click(&mut host, 75, 16, 0);
    assert!(
        host.handler_messages
            .pop()
            .unwrap()
            .plain()
            .contains("机器人停止了运行")
    );
    assert_eq!(host.gps.title, "脚本编辑器");
    assert_eq!(host.gps.items.len(), 9);
    assert!(android_machine::data(&mut host, level, POS).unwrap().paused);
    click(&mut host, 76, 1, 0);
    assert_eq!(host.active_window, Some(77));
    assert_eq!(host.gps.items.len(), 9);
    let mut current = android_machine::data(&mut host, level, POS).unwrap();
    current.script = Script::parse("START-GO_FORWARD-REPEAT").unwrap();
    assert!(android_machine::save(&mut host, POS, current));
    click(&mut host, 77, 1, 0);
    assert_eq!(host.active_window, Some(77));
    assert!(
        host.handler_messages
            .pop()
            .unwrap()
            .plain()
            .contains("script changed")
    );
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .clear();
    click(&mut host, 77, 1, 1);
    assert_eq!(host.active_window, None);
    assert_eq!(
        android_machine::data(&mut host, level, POS)
            .unwrap()
            .script
            .source(),
        "START-GO_FORWARD-REPEAT"
    );
}
