// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Slimefun,
    click_fixture::{Fixture, POS},
    click_world,
};
use crate::{energy_gadgets, guide::ChatInput};
use mod_api::{
    Flow, GameMode, Hand, Hooks, InteractionResult, MenuClickedEvent, TriState,
    prelude::PlayersHost,
};

fn activate(
    slimefun: &Slimefun,
    host: &mut Fixture,
    window: i32,
    slot: i32,
    mode: i32,
    button: i32,
) {
    slimefun.menu_clicked(
        host,
        &mut MenuClickedEvent {
            uuid: 1,
            window,
            slot,
            mode,
            button,
        },
    );
}

#[test]
fn guide_search_accepts_paper_buttons_without_dropping_or_swapping_the_hotbar() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let slimefun = Slimefun::default();
    let mut host = click_world();
    let player = host.player(1).unwrap();
    let meter = energy_gadgets::MULTIMETER.stack(&host, 1).unwrap();
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .slots
        .extend([(1, meter.clone()), (-106, meter)]);
    let original = host.game.players.get(1).unwrap().slots.clone();
    for (i, (mode, button)) in [(2, 1), (2, 40), (3, 2), (4, 0), (4, 1), (6, 0), (6, 1)]
        .into_iter()
        .enumerate()
    {
        let window = 20 + i as i32;
        host.next_window = Some(window);
        slimefun.guide.open(&mut host, player);
        assert_eq!(host.active_window, Some(window));
        for (w, slot, mode, button) in [
            (window - 1, 7, 2, 0),
            (window, 7, 5, 1),
            (window, 7, 2, 9),
            (window, 7, 3, 1),
            (window, -999, 4, 1),
            (window, 61, 2, 40),
        ] {
            activate(&slimefun, &mut host, w, slot, mode, button);
            assert!(slimefun.guide.take_prompt(1).is_none());
            assert_eq!(host.active_window, Some(window));
        }
        activate(&slimefun, &mut host, window, 7, mode, button);
        assert!(
            matches!(slimefun.guide.take_prompt(1), Some(ChatInput::Search(_))),
            "{mode}/{button}"
        );
        assert_eq!(host.active_window, None);
        assert_eq!(host.game.players.get(1).unwrap().slots, original);
        slimefun.menu_closed(&mut host, &mut mod_api::MenuClosedEvent { uuid: 1, window });
    }
}

#[test]
fn guide_search_opens_a_compact_recipe_and_back_restores_the_search_window() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let slimefun = Slimefun::default();
    let mut host = click_world();
    let player = host.player(1).unwrap();
    host.next_window = Some(20);
    slimefun.guide.search(&mut host, player, "COPPER_WIRE");
    assert_eq!(host.gps.items.len(), 54);
    let results = host.gps.items.clone();
    assert_eq!(
        crate::items::item_id(results[9].as_ref().unwrap()).as_deref(),
        Some("COPPER_WIRE")
    );

    host.next_window = Some(21);
    activate(&slimefun, &mut host, 20, 9, 0, 0);
    assert_eq!(host.active_window, Some(21));
    assert_eq!(host.gps.items.len(), 27);
    let output = host.gps.items[16].as_ref().unwrap();
    assert_eq!(
        crate::items::item_id(output).as_deref(),
        Some("COPPER_WIRE")
    );
    assert_eq!(output.count(), 8);

    host.next_window = Some(22);
    // Slot 27 now belongs to the player. An old window's back button is stale.
    activate(&slimefun, &mut host, 21, 27, 0, 0);
    activate(&slimefun, &mut host, 20, 1, 0, 0);
    assert_eq!(host.active_window, Some(21));
    activate(&slimefun, &mut host, 21, 0, 0, 0);
    assert_eq!(host.active_window, Some(22));
    assert_eq!(host.gps.items, results);
}

#[test]
fn guide_processing_pages_reset_on_back_and_reopen() {
    use mod_api::prelude::MenusServerHost;

    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let slimefun = Slimefun::default();
    let mut host = click_world();
    let player = host.player(1).unwrap();
    let click = |host: &mut Fixture, slot| {
        let window = host.active_window.unwrap();
        host.next_window = Some(window + 1);
        activate(&slimefun, host, window, slot, 0, 0);
        assert_eq!(host.active_window, Some(window + 1));
    };
    host.next_window = Some(20);
    slimefun.guide.search(&mut host, player, "AUTO_DRIER");
    let results = host.gps.items.clone();
    click(&mut host, 9);
    let first = host.gps.items.clone();
    assert_eq!(first.len(), 54);
    assert_eq!(
        first[45].as_ref().unwrap().item().id(&host),
        "minecraft:leather"
    );
    click(&mut host, 34);
    let second = host.gps.items.clone();
    assert_eq!(second.len(), 54);
    let jerky = second[45].as_ref().unwrap();
    assert_eq!(
        crate::items::item_id(jerky).as_deref(),
        Some("CHICKEN_JERKY")
    );
    click(&mut host, 28);
    assert_eq!(host.gps.items, first);
    click(&mut host, 34);
    assert_eq!(host.gps.items, second);
    click(&mut host, 45);
    assert_eq!(host.gps.items.len(), 27);
    let output = host.gps.items[16].as_ref().unwrap();
    assert_eq!(
        crate::items::item_id(output).as_deref(),
        Some("CHICKEN_JERKY")
    );
    click(&mut host, 0);
    assert_eq!(host.gps.items, first);

    click(&mut host, 34);
    assert_eq!(host.gps.items, second);
    let window = host.active_window.unwrap();
    host.close_menu(1);
    slimefun.menu_closed(&mut host, &mut mod_api::MenuClosedEvent { uuid: 1, window });
    host.next_window = Some(window + 1);
    slimefun.guide.open(&mut host, player);
    assert_eq!(host.gps.items, first);
    click(&mut host, 0);
    assert_eq!(host.gps.items, results);
}

fn preview(slimefun: &Slimefun) -> Fixture {
    const BELOW: [i32; 3] = [0, 63, 0];
    let mut host = click_world();
    host.mode = Some(GameMode::Adventure);
    host.mark_crafter("ENHANCED_AUTO_CRAFTER");
    host.blocks = &[(POS, "minecraft:player_head"), (BELOW, "minecraft:chest")];
    host.game.level.block_entity(BELOW).with_items(27);
    let meter = energy_gadgets::MULTIMETER.stack(&host, 1).unwrap();
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .slots
        .insert(0, meter.clone());
    host.next_window = Some(10);
    let (answer, _) = host.block_click(
        slimefun,
        Hand::Main,
        TriState::Default,
        TriState::Default,
        false,
        Some(&meter),
    );
    assert_eq!(answer, (Flow::Cancel, InteractionResult::Consume));
    assert_eq!(host.active_window, Some(10));
    host.next_window = Some(11);
    host
}

#[test]
fn auto_crafter_hotkey_confirmation_requires_a_real_preview_and_rechecks_permission() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let slimefun = Slimefun::default();
    let mut host = preview(&slimefun);
    let before = host.game.attachments.to_nbt();
    let slots = host.game.players.get(1).unwrap().slots.clone();
    for (window, slot, mode, button) in [
        (9, 49, 2, 0),
        (10, 49, 5, 5),
        (10, 49, 2, 9),
        (10, 49, 4, 2),
        (10, 48, 2, 1),
        (10, 58, 2, 40),
    ] {
        activate(&slimefun, &mut host, window, slot, mode, button);
        assert_eq!(host.next_window, Some(11));
        assert_eq!(host.game.attachments.to_nbt(), before);
    }
    host.mode_on_open = Some(GameMode::Spectator);
    activate(&slimefun, &mut host, 10, 49, 2, 1);
    assert_eq!(host.active_window, None);
    assert_eq!(host.game.attachments.to_nbt(), before);
    host = preview(&slimefun);
    activate(&slimefun, &mut host, 10, 49, 2, 40);
    assert_eq!(host.active_window, Some(11));
    assert_ne!(host.game.attachments.to_nbt(), before);
    assert_eq!(host.game.players.get(1).unwrap().slots, slots);
    assert!(
        host.handler_messages
            .pop()
            .unwrap()
            .plain()
            .contains("successfully set the recipe")
    );
}

#[test]
fn auto_crafter_toggles_on_number_two_and_control_drop_but_removes_only_on_right_click() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let slimefun = Slimefun::default();
    let mut host = preview(&slimefun);
    activate(&slimefun, &mut host, 10, 49, 0, 0);
    let enabled = host.game.attachments.to_nbt();
    host.crouching = false;
    host.game.players.get_mut(1).unwrap().slots.remove(&0);
    slimefun.guide.configure_languages(Some(
        &toml::from_str("language = 'zh-CN'\nauto-detect-language = false").unwrap(),
    ));
    for (i, (mode, button)) in [(2, 1), (4, 1), (3, 2), (6, 1), (2, 40), (4, 0), (0, 1)]
        .into_iter()
        .enumerate()
    {
        let w = 20 + (i as i32) * 2;
        host.next_window = Some(w);
        let (answer, _) = host.block_click(
            &slimefun,
            Hand::Main,
            TriState::Default,
            TriState::Default,
            false,
            None,
        );
        assert_eq!(answer, (Flow::Cancel, InteractionResult::Consume));
        host.next_window = Some(w + 1);
        activate(&slimefun, &mut host, w, 49, mode, button);
        assert_eq!(host.active_window, None, "{mode}/{button}");
        let message = host.handler_messages.pop().unwrap().plain();
        let expected = if mode == 0 {
            "删除了先前的合成配方"
        } else if i % 2 == 0 {
            "成功关闭了自动合成机"
        } else {
            "成功重启了自动合成机"
        };
        assert!(message.contains(expected), "{message}");
        assert_eq!(host.game.attachments.to_nbt() == enabled, i % 2 == 1);
    }
}
