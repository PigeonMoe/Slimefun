// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn panel_hotkeys_navigate_and_delete_only_the_displayed_waypoint() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    host.mark_crafter("GPS_CONTROL_PANEL");
    point(&host, 1, WORLD);
    host.next_window = Some(31);
    host.block_click(
        &plugin,
        Hand::Main,
        TriState::Default,
        TriState::Default,
        false,
        None,
    );
    assert_eq!(host.active_window, Some(31));
    host.next_window = Some(32);
    plugin.menu_clicked(&mut host, &mut click(31, 6, 2, 1));
    assert_eq!(host.active_window, Some(32));
    assert_eq!(button(&host, 19), "§aHome");

    point(&host, 1, NETHER);
    host.next_window = Some(33);
    plugin.menu_clicked(&mut host, &mut click(32, 19, 4, 1));
    assert_eq!(host.active_window, Some(33));
    assert_eq!(
        gps_waypoints::load(&host, 1).unwrap().entries["HOME"]
            .location
            .dimension,
        NETHER
    );
    host.next_window = Some(34);
    for (window, slot, mode, key) in [
        (32, 19, 2, 40),
        (33, 54, 2, 40),
        (33, 19, 2, 39),
        (33, 19, 3, 0),
        (33, 19, 4, 2),
        (33, 19, 5, 1),
        (33, 19, 6, 2),
    ] {
        plugin.menu_clicked(&mut host, &mut click(window, slot, mode, key));
        assert_eq!(host.active_window, Some(33));
        assert_eq!(gps_waypoints::load(&host, 1).unwrap().entries.len(), 1);
    }
    plugin.menu_clicked(&mut host, &mut click(33, 19, 2, 40));
    assert_eq!(host.active_window, Some(34));
    assert!(gps_waypoints::load(&host, 1).unwrap().entries.is_empty());
    point(&host, 1, WORLD);
    plugin.menu_clicked(&mut host, &mut click(33, 19, 2, 40));
    assert_eq!(gps_waypoints::load(&host, 1).unwrap().entries.len(), 1);
}

#[test]
fn teleporter_hotkeys_start_one_journey_and_bad_packets_leave_selection_open() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (mode, key) in [(2, 0), (2, 40), (3, 2), (4, 1), (6, 0)] {
        let (plugin, mut host) = setup();
        point(&host, 9, WORLD);
        open(&plugin, &mut host, 9, 41);
        for (window, slot, bad_mode, bad_key) in [
            (40, 19, mode, key),
            (41, 18, mode, key),
            (41, 19, 5, 0),
            (41, 19, 2, 9),
            (41, 19, 7, 0),
        ] {
            plugin.menu_clicked(&mut host, &mut click(window, slot, bad_mode, bad_key));
            assert_eq!(host.active_window, Some(41));
            assert!(host.gps.titles.is_empty());
        }
        plugin.menu_clicked(&mut host, &mut click(41, 19, mode, key));
        plugin.menu_clicked(&mut host, &mut click(41, 19, 4, 0));
        assert_eq!(host.closes, 1);
        assert_eq!(host.gps.titles, ["Teleporting..."]);
        host.gps.result = Some(Ok(PlayerTeleportStatus::Moved));
        tick(&plugin, &mut host, 10);
        assert_eq!(
            host.gps.moves,
            [(WORLD.into(), [7.25, 65.0, 29.5], [73.0, -10.0])]
        );
    }
}

#[test]
fn projector_hotkeys_raise_only_the_current_owners_projection_and_open_the_text_editor() {
    use crate::hologram_projector::{CARRIER, STATES};
    use mod_api::{Compound, Holder};

    fn record(owner: u128, generation: i64, offset: i64) -> Compound {
        Compound::from([(
            "0,64,0".into(),
            Tag::compound([
                (
                    "owner",
                    Tag::String(format!("{owner:032x}").as_str().into()),
                ),
                ("generation", Tag::Long(generation)),
                ("text", Tag::String("Test".into())),
                ("offset", Tag::Long(offset)),
            ]),
        )])
    }

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .insert(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:hologram_projector", Tag::Byte(1))]),
        );
    host.blocks = &[(POS, CARRIER)];
    let chunk = Holder::Chunk([0, 0]);
    STATES
        .set(&mut host.game.attachments, chunk, record(1, 7, 50))
        .unwrap();
    host.next_window = Some(61);
    let player = host.player(1).unwrap();
    let level = host.level;
    assert!(
        plugin
            .holograms
            .use_at(&plugin.guide, &mut host, player, level, POS)
    );
    assert_eq!(host.active_window, Some(61));
    for (window, mode, key, offset) in [
        (61, 2, 1, 60),
        (62, 4, 1, 70),
        (63, 6, 1, 80),
        (64, 3, 2, 90),
        (65, 0, 1, 80),
        (66, 1, 1, 70),
    ] {
        host.next_window = Some(window + 1);
        plugin.menu_clicked(&mut host, &mut click(window, 1, mode, key));
        assert_eq!(host.active_window, Some(window + 1));
        assert_eq!(
            STATES
                .get_existing(&mut host.game.attachments, chunk)
                .unwrap(),
            Some(record(1, 7, offset))
        );
    }

    for (window, slot, mode, key) in [
        (66, 1, 2, 1),
        (67, 2, 2, 1),
        (67, 1, 2, 9),
        (67, 1, 5, 0),
        (67, 0, 5, 1),
    ] {
        plugin.menu_clicked(&mut host, &mut click(window, slot, mode, key));
        assert_eq!(host.active_window, Some(67));
        assert_eq!(
            STATES
                .get_existing(&mut host.game.attachments, chunk)
                .unwrap(),
            Some(record(1, 7, 70))
        );
    }
    for (owner, generation) in [(2, 7), (1, 8)] {
        let replacement = record(owner, generation, 50);
        STATES
            .set(&mut host.game.attachments, chunk, replacement.clone())
            .unwrap();
        plugin.menu_clicked(&mut host, &mut click(67, 1, 4, 0));
        plugin.menu_clicked(&mut host, &mut click(67, 0, 2, 40));
        assert_eq!(
            STATES
                .get_existing(&mut host.game.attachments, chunk)
                .unwrap(),
            Some(replacement)
        );
        assert!(plugin.guide.take_prompt(1).is_none());
    }
    STATES
        .set(&mut host.game.attachments, chunk, record(1, 7, 70))
        .unwrap();
    plugin.menu_clicked(&mut host, &mut click(67, 0, 2, 40));
    assert_eq!(host.closes, 1);
    assert!(matches!(
        plugin.guide.take_prompt(1),
        Some(ChatInput::Projector(_))
    ));
}
