// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Slimefun,
    click_fixture::{Fixture, POS},
    click_world,
};
use crate::{
    geology::GPS_MARKER_TOOL,
    gps_waypoints::{self, Location, Waypoint},
    guide::ChatInput,
    network_runtime::paper_text,
};
use mod_api::{
    ConfigEntry, ConfigFileError, ConfigFiles, ConfigPath, ConfigStat, EntityRef, Flow, GameMode,
    Hand, Hooks, InteractionResult, ItemStack, LivingRef, MenuClickedEvent, PlayerTeleportError,
    PlayerTeleportStatus, Tag, Text, TriState, prelude::*,
};
use std::{collections::BTreeMap, sync::Mutex};

#[path = "gps_buttons.rs"]
mod gps_buttons;

const WORLD: &str = "minecraft:overworld";
const NETHER: &str = "minecraft:the_nether";

#[derive(Default)]
pub(super) struct State {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    pub title: String,
    pub items: Vec<Option<ItemStack>>,
    pub position: Option<[f64; 3]>,
    pub now: i64,
    pub subtitles: Vec<Text>,
    pub titles: Vec<String>,
    pub times: Vec<[i32; 3]>,
    pub moves: Vec<(String, [f64; 3], [f32; 2])>,
    pub result: Option<Result<PlayerTeleportStatus, PlayerTeleportError>>,
}

impl ConfigFiles for State {
    fn read(&self, path: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
        self.files
            .lock()
            .unwrap()
            .get(path.as_str())
            .cloned()
            .ok_or(ConfigFileError::NotFound)
    }
    fn write(&self, path: &ConfigPath, data: &[u8]) -> Result<(), ConfigFileError> {
        self.files
            .lock()
            .unwrap()
            .insert(path.as_str().to_owned(), data.to_vec());
        Ok(())
    }
    fn delete(&self, _: &ConfigPath) -> Result<(), ConfigFileError> {
        panic!("waypoints use a single owner file")
    }
    fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
        unreachable!()
    }
    fn list(
        &self,
        _: &ConfigPath,
        _: Option<&str>,
        _: u32,
    ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
        unreachable!()
    }
}

impl LivingHost for Fixture {
    fn living(&self, entity: EntityRef) -> Option<LivingRef> {
        Some(LivingRef::new(entity))
    }
}
impl LivingClientBackend for Fixture {}
impl LivingBackend for Fixture {
    fn living_health(&self, _: LivingRef) -> Option<f32> {
        Some(20.0)
    }
}

fn setup() -> (Slimefun, Fixture) {
    let mut host = click_world();
    host.game.players.acting = Some(1);
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .insert(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:gps_setup", Tag::Byte(1))]),
        );
    host.gps.position = Some([0.5, 64.0, 0.5]);
    host.mode = Some(GameMode::Adventure);
    (Slimefun::default(), host)
}

fn point(host: &Fixture, owner: u128, dimension: &str) {
    let mut points = gps_waypoints::Waypoints::default();
    points.entries.insert(
        "HOME".into(),
        Waypoint {
            name: "&aHome".into(),
            location: Location {
                dimension: dimension.into(),
                position: [7.25, 65.0, 29.5],
                rotation: [73.0, -10.0],
            },
        },
    );
    gps_waypoints::save(host, owner, &points).unwrap();
}

fn merge_twenty_into_two(host: &Fixture, owner: u128) {
    let points = |range: std::ops::Range<u8>| {
        let mut points = gps_waypoints::Waypoints::default();
        for i in range {
            points.entries.insert(
                format!("P{i:02}"),
                Waypoint {
                    name: format!("&aP{i:02}"),
                    location: Location {
                        dimension: WORLD.into(),
                        position: [f64::from(i), 65.0, 3.0],
                        rotation: [45.0, 0.0],
                    },
                },
            );
        }
        points
    };
    gps_waypoints::save(host, owner, &points(2..22)).unwrap();
    {
        let mut files = host.gps.files.lock().unwrap();
        let archive = files
            .remove(&format!("waypoints/{owner:032x}.toml"))
            .unwrap();
        files.insert(format!("waypoints-import/{owner:032x}.toml"), archive);
    }
    gps_waypoints::save(host, owner, &points(0..2)).unwrap();
    gps_waypoints::import(host, owner).unwrap();
    assert_eq!(gps_waypoints::load(host, owner).unwrap().entries.len(), 22);
}

fn click(window: i32, slot: i32, mode: i32, button: i32) -> MenuClickedEvent {
    MenuClickedEvent {
        uuid: 1,
        window,
        slot,
        mode,
        button,
    }
}

fn open(plugin: &Slimefun, host: &mut Fixture, owner: u128, window: i32) {
    let player = host.player(1).unwrap();
    host.next_window = Some(window);
    plugin
        .transport
        .open_admin(&plugin.guide, host, player, owner)
        .unwrap();
    assert_eq!(host.active_window, Some(window));
}

fn button(host: &Fixture, slot: usize) -> String {
    let key = "minecraft:custom_name".into();
    let raw = host.gps.items[slot]
        .as_ref()
        .unwrap()
        .components()
        .unwrap()
        .as_nbt();
    paper_text(raw.get(&key).unwrap()).unwrap()
}

fn tick(plugin: &Slimefun, host: &mut Fixture, now: i64) {
    host.gps.now = now;
    let level = host.level;
    plugin
        .transport
        .tick(&plugin.networks, host, level, &plugin.guide);
}

#[test]
fn adventure_gps_marker_preserves_clicked_face_and_yaw_but_not_a_denied_action() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    host.blocks = &[(POS, "minecraft:chest")];
    let stack = GPS_MARKER_TOOL.stack(&host, 1).unwrap();
    for (hand, slot) in [(Hand::Main, 0), (Hand::Off, -106)] {
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .slots
            .insert(slot, stack.clone());
        for item in [TriState::False, TriState::Default] {
            let result =
                host.block_click(&plugin, hand, TriState::False, item, false, Some(&stack));
            if item == TriState::False {
                assert!(plugin.guide.take_prompt(1).is_none());
            } else {
                assert_eq!(result.0, (Flow::Cancel, InteractionResult::Consume));
                let Some(ChatInput::Waypoint(location)) = plugin.guide.take_prompt(1) else {
                    panic!("missing GPS prompt")
                };
                assert_eq!(location.dimension, WORLD);
                assert_eq!(location.position, [0.0, 64.0, -1.0]);
                assert_eq!(location.rotation, [73.0, 0.0]);
                assert!(plugin.guide.take_prompt(1).is_none());
            }
            assert_eq!(
                host.game.players.get(1).unwrap().slots.get(&slot),
                Some(&stack)
            );
        }
    }
}

#[test]
fn shift_panel_navigation_and_deletion_preserve_replaced_waypoints() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    plugin.guide.configure_languages(Some(
        &toml::from_str("language='zh-CN'\nauto-detect-language=false").unwrap(),
    ));
    host.mark_crafter("GPS_CONTROL_PANEL");
    point(&host, 1, WORLD);
    host.next_window = Some(11);
    assert_eq!(
        host.block_click(
            &plugin,
            Hand::Main,
            TriState::Default,
            TriState::Default,
            false,
            None
        )
        .0,
        (Flow::Cancel, InteractionResult::Consume)
    );
    assert_eq!(host.gps.title, "GPS - 控制面板");
    assert!(button(&host, 6).contains("传送点列表"));
    host.next_window = Some(12);
    plugin.menu_clicked(&mut host, &mut click(11, 6, 1, 0));
    assert_eq!(host.active_window, Some(12));
    assert_eq!(button(&host, 19), "§aHome");
    point(&host, 1, NETHER);
    host.next_window = Some(13);
    plugin.menu_clicked(&mut host, &mut click(12, 19, 1, 1));
    assert_eq!(
        gps_waypoints::load(&host, 1).unwrap().entries["HOME"]
            .location
            .dimension,
        NETHER
    );
    for (window, mode, button) in [(12, 0, 0), (13, 2, 9), (13, 0, 2), (13, 5, 0)] {
        plugin.menu_clicked(&mut host, &mut click(window, 19, mode, button));
        assert_eq!(gps_waypoints::load(&host, 1).unwrap().entries.len(), 1);
    }
    host.next_window = Some(14);
    plugin.menu_clicked(&mut host, &mut click(13, 19, 1, 0));
    assert!(gps_waypoints::load(&host, 1).unwrap().entries.is_empty());
}

#[test]
fn merged_waypoints_show_a_localized_last_page_and_return_after_deletion() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    plugin.guide.configure_languages(Some(
        &toml::from_str("language='zh-CN'\nauto-detect-language=false").unwrap(),
    ));
    host.mark_crafter("GPS_CONTROL_PANEL");
    merge_twenty_into_two(&host, 1);
    host.next_window = Some(11);
    host.block_click(
        &plugin,
        Hand::Main,
        TriState::Default,
        TriState::Default,
        false,
        None,
    );
    host.next_window = Some(12);
    plugin.menu_clicked(&mut host, &mut click(11, 6, 0, 0));
    assert_eq!(button(&host, 19), "§aP00");
    assert_eq!(button(&host, 43), "§aP20");
    assert_eq!(button(&host, 47), "§8⇦ 上一页");
    assert_eq!(button(&host, 51), "§f下一页 ⇨");
    host.next_window = Some(13);
    plugin.menu_clicked(&mut host, &mut click(12, 47, 0, 0));
    assert_eq!(host.active_window, Some(12));
    plugin.menu_clicked(&mut host, &mut click(12, 51, 1, 0));
    assert_eq!(button(&host, 19), "§aP21");
    assert!(host.gps.items[20].is_none());
    assert_eq!(button(&host, 47), "§f⇦ 上一页");
    assert_eq!(button(&host, 51), "§8下一页 ⇨");
    host.next_window = Some(14);
    plugin.menu_clicked(&mut host, &mut click(12, 19, 0, 0));
    plugin.menu_clicked(&mut host, &mut click(13, 19, 0, 0));
    assert_eq!(host.active_window, Some(14));
    assert_eq!(button(&host, 19), "§aP00");
    assert_eq!(button(&host, 43), "§aP20");
    for slot in [47, 51] {
        assert_eq!(host.gps.items[slot], host.gps.items[0]);
        plugin.menu_clicked(&mut host, &mut click(14, slot as i32, 0, 0));
    }
    assert_eq!(host.active_window, Some(14));
    gps_waypoints::import(&host, 1).unwrap();
    let remaining = gps_waypoints::load(&host, 1).unwrap();
    assert_eq!(remaining.entries.len(), 21);
    assert!(!remaining.entries.contains_key("P21"));
}

#[test]
fn teleporter_pages_keep_the_target_owner_and_reject_old_windows_or_movement() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    merge_twenty_into_two(&host, 9);
    point(&host, 1, NETHER);
    open(&plugin, &mut host, 9, 41);
    for (window, slot, expected) in [(41, 51, "§aP21"), (42, 47, "§aP00"), (43, 51, "§aP21")] {
        host.next_window = Some(window + 1);
        plugin.menu_clicked(&mut host, &mut click(window, slot, 0, 0));
        plugin.menu_closed(&mut host, &mut mod_api::MenuClosedEvent { uuid: 1, window });
        plugin.menu_clicked(&mut host, &mut click(window, 19, 0, 0));
        assert_eq!(host.active_window, Some(window + 1));
        assert_eq!(button(&host, 19), expected);
        assert!(host.gps.titles.is_empty());
    }
    plugin.menu_clicked(&mut host, &mut click(44, 51, 0, 0));
    assert_eq!(host.active_window, Some(44));
    plugin.menu_clicked(&mut host, &mut click(44, 19, 0, 0));
    host.gps.result = Some(Ok(PlayerTeleportStatus::Moved));
    tick(&plugin, &mut host, 10);
    assert_eq!(
        host.gps.moves,
        [(WORLD.into(), [21.0, 65.0, 3.0], [45.0, 0.0])]
    );

    open(&plugin, &mut host, 9, 45);
    host.next_window = Some(46);
    host.gps.position = Some([2.5, 64.0, 0.5]);
    plugin.menu_clicked(&mut host, &mut click(45, 51, 0, 0));
    assert_eq!(host.active_window, None);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleportation cancelled!");
    assert_eq!(host.gps.moves.len(), 1);
}

fn admit(host: &mut Fixture, owner: u128, generation: u128) {
    use crate::{player_sync, pm_profile};

    host.game.join(owner, owner as u32);
    let data = pm_profile::Profile::default().encode(owner).unwrap();
    host.game
        .transfer_profiles
        .insert((owner, (*pm_profile::SECTION).clone()), (generation, data));
    player_sync::ready(host.player(owner).unwrap(), generation);
    assert!(!player_sync::blocked(host, owner));
}

#[test]
fn strict_teleporter_leaves_the_owners_archive_for_their_login() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    let owner = 9;
    point(&host, owner, WORLD);
    let path = format!("waypoints/{owner:032x}.toml");
    let archive = format!("waypoints-import/{owner:032x}.toml");
    {
        let mut files = host.gps.files.lock().unwrap();
        let bytes = files.remove(&path).unwrap();
        files.insert(archive, bytes);
    }
    crate::player_sync::configure(Some(&toml::Value::Table("enabled = true".parse().unwrap())));
    admit(&mut host, 1, 5);
    let player = host.player(1).unwrap();
    for online in [false, true] {
        if online {
            host.game.join(owner, 9);
        }
        host.next_window = Some(61);
        let _ = plugin
            .transport
            .open_admin(&plugin.guide, &mut host, player, owner);
        assert!(!host.gps.files.lock().unwrap().contains_key(&path));
        assert!(host.active_window.is_none());
    }
    // The owner's own login imports the local file before signalling readiness.
    gps_waypoints::import(&host, owner).unwrap();
    admit(&mut host, owner, 7);
    open(&plugin, &mut host, owner, 62);
    assert_eq!(button(&host, 19), "§aHome");
}

#[test]
fn strict_teleporter_rechecks_the_target_on_page_changes_and_destination_clicks() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    let owner = 9;
    merge_twenty_into_two(&host, owner);
    crate::player_sync::configure(Some(&toml::Value::Table("enabled = true".parse().unwrap())));
    admit(&mut host, 1, 5);
    admit(&mut host, owner, 7);

    open(&plugin, &mut host, owner, 71);
    host.game.frozen_player_handovers.insert(owner, 11);
    host.next_window = Some(72);
    plugin.menu_clicked(&mut host, &mut click(71, 51, 0, 0));
    assert_eq!(host.active_window, None);
    host.game.frozen_player_handovers.remove(&owner);
    open(&plugin, &mut host, owner, 73);
    // A replacement can have identical waypoint IDs, names and coordinates.
    admit(&mut host, owner, 8);
    plugin.menu_clicked(&mut host, &mut click(73, 19, 0, 0));
    host.gps.result = Some(Ok(PlayerTeleportStatus::Moved));
    tick(&plugin, &mut host, 10);
    assert!(host.gps.moves.is_empty());

    open(&plugin, &mut host, owner, 74);
    host.next_window = Some(75);
    plugin.menu_clicked(&mut host, &mut click(74, 51, 0, 0));
    assert_eq!(host.active_window, Some(75));
    plugin.menu_clicked(&mut host, &mut click(75, 19, 0, 0));
    tick(&plugin, &mut host, 20);
    assert_eq!(
        host.gps.moves,
        [(WORLD.into(), [21.0, 65.0, 3.0], [45.0, 0.0])]
    );
}

#[test]
fn stacked_portable_teleporters_pay_once_on_open_even_when_travel_is_interrupted() {
    use crate::{factory::charging_bench, gps_transport::PORTABLE_TELEPORTER};

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (mode, count) in [
        (GameMode::Survival, 3),
        (GameMode::Adventure, 3),
        (GameMode::Creative, 1),
        (GameMode::Creative, 3),
    ] {
        for (hand, slot, other) in [(Hand::Main, 0, -106), (Hand::Off, -106, 0)] {
            let (plugin, mut host) = setup();
            host.mode = Some(mode);
            host.blocks = &[(POS, "minecraft:chest")];
            if count > 1 {
                merge_twenty_into_two(&host, 1);
            } else {
                point(&host, 1, NETHER);
            }
            plugin.transport.configure(
                &"[portable-teleporter]\nteleportation-cost = 17"
                    .parse()
                    .unwrap(),
            );
            let single = PORTABLE_TELEPORTER.stack(&host, 1).unwrap();
            let full = charging_bench::fully_charge(&host, &single).unwrap();
            let mut paid = charging_bench::discharge(&host, &full, 17.0).unwrap();
            paid.set_count(count).unwrap();
            let mut held = full.clone();
            held.set_count(count).unwrap();
            let state = host.game.players.get_mut(1).unwrap();
            state.persistent_data.insert(
                "PlayerPersisted".into(),
                Tag::compound([("slimefun:portable_teleporter", Tag::Byte(1))]),
            );
            state.slots.insert(slot, held.clone());
            state.slots.insert(other, full);
            let mut expected = state.slots.clone();
            expected.insert(slot, paid.clone());
            host.next_window = Some(12);
            for stack in [&held, &paid] {
                let result = host.block_click(
                    &plugin,
                    hand,
                    TriState::Default,
                    TriState::Default,
                    false,
                    Some(stack),
                );
                assert_eq!(result.0, (Flow::Cancel, InteractionResult::Consume));
                assert_eq!(host.active_window, Some(12));
                assert_eq!(host.game.players.get(1).unwrap().slots, expected);
            }
            if count > 1 {
                host.next_window = Some(13);
                plugin.menu_clicked(&mut host, &mut click(12, 51, 0, 0));
                assert_eq!(host.active_window, Some(13));
                assert_eq!(button(&host, 19), "§aP21");
                assert_eq!(host.game.players.get(1).unwrap().slots, expected);
            }
            let window = host.active_window.unwrap();
            plugin.menu_clicked(&mut host, &mut click(window, 19, 0, 0));
            host.gps.position = Some([1.5, 64.0, 0.5]);
            tick(&plugin, &mut host, 10);
            assert_eq!(host.gps.titles.last().unwrap(), "Teleportation cancelled!");
            assert!(host.gps.moves.is_empty());
            assert_eq!(host.game.players.get(1).unwrap().slots, expected);
        }
    }
}

#[test]
fn admin_teleport_uses_target_profile_and_finishes_only_on_confirmed_arrival() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for queued in [false, true] {
        let (plugin, mut host) = setup();
        let dimension = if queued { NETHER } else { WORLD };
        point(&host, 9, dimension);
        open(&plugin, &mut host, 9, 4);
        assert_eq!(host.gps.title, "Teleporter");
        assert_eq!(button(&host, 4), "§eYour waypoints");
        let tag = host.gps.items[19]
            .as_ref()
            .unwrap()
            .components()
            .unwrap()
            .as_nbt();
        let Tag::List(lines) = tag.get(&"minecraft:lore".into()).unwrap() else {
            panic!("missing tooltip")
        };
        assert_eq!(lines.len(), 8);
        assert!(
            paper_text(&lines[5])
                .unwrap()
                .contains("Estimated time: §f0.5s")
        );
        assert!(paper_text(&lines[7]).unwrap().contains("Click to teleport"));
        for (window, slot, mode, button) in [
            (5, 19, 0, 0),
            (4, 19, 2, 9),
            (4, 18, 0, 0),
            (4, 19, 1, 1),
            (4, 19, 0, 0),
        ] {
            plugin.menu_clicked(&mut host, &mut click(window, slot, mode, button));
        }
        assert_eq!(host.closes, 1);
        assert_eq!(host.gps.titles, ["Teleporting..."]);
        host.gps.result = Some(Ok(if queued {
            PlayerTeleportStatus::Queued
        } else {
            PlayerTeleportStatus::Moved
        }));
        tick(&plugin, &mut host, 9);
        assert!(host.gps.moves.is_empty());
        tick(&plugin, &mut host, 10);
        assert_eq!(
            host.gps.moves,
            [(dimension.into(), [7.25, 65.0, 29.5], [73.0, -10.0])]
        );
        if queued {
            plugin
                .transport
                .teleported(&plugin.guide, &mut host, 1, WORLD, [7.25, 65.0, 29.5]);
            assert_eq!(host.gps.titles.len(), 1);
            for _ in 0..2 {
                plugin.transport.teleported(
                    &plugin.guide,
                    &mut host,
                    1,
                    NETHER,
                    [7.25, 65.0, 29.5],
                );
            }
        }
        tick(&plugin, &mut host, 1211);
        assert_eq!(host.gps.titles, ["Teleporting...", "Teleported!"]);
        assert_eq!(host.gps.times, [[0, 60, 0], [20, 60, 20]]);
        assert_eq!(host.gps.subtitles[1].plain(), "100%");
        assert_eq!(host.gps.moves.len(), 1);
    }
}

#[test]
fn three_high_altitude_transmitters_keep_papers_estimate_and_integer_progress() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let transmitter = crate::geology::transmitter("GPS_TRANSMITTER_4").unwrap();
    // Paper shows half the interval count in seconds but advances by
    // floor(100 / intervals) percent every ten ticks, including at 40.
    for (y, estimate, increment, arrival_tick) in [
        (309, "20.0s", "2%", 500),
        (310, "8.0s", "6%", 170),
        (319, "1.0s", "50%", 20),
    ] {
        let (plugin, mut host) = setup();
        point(&host, 1, NETHER);
        let player = host.player(1).unwrap();
        host.next_window = Some(4);
        plugin.transport.open_test_network(
            &plugin.guide,
            &mut host,
            player,
            3 * transmitter.strength(y),
        );
        let item = host.gps.items[19].as_ref().unwrap();
        let data = item.components().unwrap().as_nbt();
        let Some(Tag::List(lines)) = data.get(&"minecraft:lore".into()) else {
            panic!("missing destination tooltip")
        };
        assert!(paper_text(&lines[5]).unwrap().ends_with(estimate), "Y={y}");
        plugin.menu_clicked(&mut host, &mut click(4, 19, 0, 0));
        host.gps.result = Some(Ok(PlayerTeleportStatus::Queued));
        tick(&plugin, &mut host, 10);
        assert_eq!(host.gps.subtitles[1].plain(), increment, "Y={y}");
        for now in (20..arrival_tick).step_by(10) {
            tick(&plugin, &mut host, now);
        }
        assert!(host.gps.moves.is_empty());
        tick(&plugin, &mut host, arrival_tick);
        assert_eq!(
            host.gps.moves,
            [(NETHER.into(), [7.25, 65.0, 29.5], [73.0, -10.0])]
        );
    }
}

#[test]
fn a_replaced_world_cancels_the_countdown_without_moving_the_player() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    host.game.level.world_uuid = Some(11);
    point(&host, 1, WORLD);
    open(&plugin, &mut host, 1, 1);
    plugin.menu_clicked(&mut host, &mut click(1, 19, 0, 0));
    assert_eq!(host.gps.titles.last().unwrap(), "Teleporting...");
    host.game.level.world_uuid = Some(12);
    host.gps.result = Some(Ok(PlayerTeleportStatus::Moved));
    tick(&plugin, &mut host, 10);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleportation cancelled!");
    assert!(host.gps.moves.is_empty());
    assert!(gps_waypoints::load(&host, 1).unwrap().entries.is_empty());

    host.game.level.world_uuid = Some(11);
    open(&plugin, &mut host, 1, 2);
    plugin.menu_clicked(&mut host, &mut click(2, 19, 0, 0));
    tick(&plugin, &mut host, 20);
    assert_eq!(host.gps.moves.len(), 1);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleported!");
}

#[test]
fn queued_cross_world_timeout_allows_retry_and_ignores_late_arrival() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    point(&host, 1, NETHER);
    open(&plugin, &mut host, 1, 1);
    plugin.menu_clicked(&mut host, &mut click(1, 19, 0, 0));
    host.gps.result = Some(Ok(PlayerTeleportStatus::Queued));
    tick(&plugin, &mut host, 10);
    tick(&plugin, &mut host, 1209);
    assert_eq!(host.gps.titles, ["Teleporting..."]);
    assert_eq!(host.gps.moves.len(), 1);
    tick(&plugin, &mut host, 1210);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleportation cancelled!");

    // The former request must not finish a new journey to another world.
    point(&host, 1, WORLD);
    open(&plugin, &mut host, 1, 2);
    plugin.menu_clicked(&mut host, &mut click(2, 19, 0, 0));
    plugin
        .transport
        .teleported(&plugin.guide, &mut host, 1, NETHER, [7.25, 65.0, 29.5]);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleporting...");
    host.gps.result = Some(Ok(PlayerTeleportStatus::Moved));
    tick(&plugin, &mut host, 1220);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleported!");
    assert_eq!(
        host.gps.moves,
        [
            (NETHER.into(), [7.25, 65.0, 29.5], [73.0, -10.0]),
            (WORLD.into(), [7.25, 65.0, 29.5], [73.0, -10.0]),
        ]
    );
}

#[test]
fn a_changed_point_movement_or_denied_travel_never_claims_success_or_blocks_retry() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = setup();
    point(&host, 1, WORLD);
    open(&plugin, &mut host, 1, 1);
    point(&host, 1, NETHER);
    plugin.menu_clicked(&mut host, &mut click(1, 19, 0, 0));
    assert!(host.gps.titles.is_empty());
    assert!(
        host.handler_messages
            .pop()
            .unwrap()
            .plain()
            .contains("waypoint has changed")
    );
    open(&plugin, &mut host, 1, 2);
    plugin.menu_clicked(&mut host, &mut click(2, 19, 0, 0));
    host.gps.position = Some([1.5, 64.0, 0.5]); // exactly two blocks squared
    tick(&plugin, &mut host, 10);
    assert!(host.gps.moves.is_empty());
    assert_eq!(host.gps.titles.last().unwrap(), "Teleportation cancelled!");
    let cancelled = host.gps.subtitles.last().unwrap();
    assert_eq!(cancelled.children[0].style.obfuscated, Some(true));
    assert_ne!(cancelled.children[1].style.obfuscated, Some(true));
    host.gps.position = Some([0.5, 64.0, 0.5]);
    open(&plugin, &mut host, 1, 3);
    plugin.menu_clicked(&mut host, &mut click(3, 19, 0, 0));
    host.gps.result = Some(Err(PlayerTeleportError::Denied));
    tick(&plugin, &mut host, 20);
    assert_eq!(host.gps.moves.len(), 1);
    assert_eq!(host.gps.titles.last().unwrap(), "Teleportation cancelled!");
    assert!(!host.gps.titles.iter().any(|title| title == "Teleported!"));
    open(&plugin, &mut host, 1, 4);
    plugin.transport.unload(&host, WORLD);
    open(&plugin, &mut host, 1, 5);
}
