// SPDX-License-Identifier: GPL-3.0-only

//! The coordinator owns admission; a local save never authorizes a new session.

use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use mod_api::{Host, PlayerRef, ServerHost};

use crate::{pm_profile, research};

pub(crate) const NOT_READY: &str = "Slimefun 同步档案尚未就绪，请通过跨服代理重新连接。";
static STRICT: AtomicBool = AtomicBool::new(false);
static READY: Mutex<BTreeMap<u128, (PlayerRef, u128)>> = Mutex::new(BTreeMap::new());

pub(crate) fn configure(options: Option<&toml::Value>) {
    let enabled = options
        .and_then(|config| config.get("enabled"))
        .and_then(toml::Value::as_bool)
        == Some(true);
    if STRICT.swap(enabled, Ordering::Relaxed) != enabled {
        clear();
    }
}

pub(crate) fn strict() -> bool {
    STRICT.load(Ordering::Relaxed)
}

pub(crate) fn expected(host: &dyn ServerHost, owner: u128) -> bool {
    host.player_expects_transfer_profile(owner, &pm_profile::SECTION, 1)
}

/// The pre-login hook only checks the proxy expectation. The engine holds the
/// player until the destination has saved all sections and placed this session.
/// Check the new payload and projected state before loading any local data.
pub(crate) fn placed(host: &dyn ServerHost, player: PlayerRef) -> Result<Option<u128>, String> {
    if !strict() {
        return Ok(None);
    }
    let owner = player.uuid();
    forget(owner);
    if !expected(host, owner) || !research::transferred_guide_managed(host, player) {
        return Err(NOT_READY.into());
    }
    let generation = pm_profile::committed_generation(host, owner)?.ok_or(NOT_READY)?;
    pm_profile::refresh_committed_profile(host, owner, generation)?;
    Ok(Some(generation))
}

pub(crate) fn ready(player: PlayerRef, generation: u128) {
    READY
        .lock()
        .unwrap()
        .insert(player.uuid(), (player, generation));
}

pub(crate) fn forget(owner: u128) {
    READY.lock().unwrap().remove(&owner);
}

pub(crate) fn clear() {
    READY.lock().unwrap().clear();
}

/// On a live switch to strict mode, keep already initialized transferred
/// players. An ordinary connection must rejoin through the coordinator.
pub(crate) fn recheck_online(host: &mut dyn ServerHost) {
    for player in host.players().server_players() {
        if let Ok(Some(generation)) = placed(host, player)
            && research::sync_guide_already_issued(host, player)
            && crate::gps_waypoints::load(host, player.uuid()).is_ok()
        {
            ready(player, generation);
        } else {
            let _ = player.disconnect(host, mod_api::Text::literal(NOT_READY));
        }
    }
}

fn session(host: &dyn Host, owner: u128) -> Option<u128> {
    let (player, generation) = READY.lock().unwrap().get(&owner).copied()?;
    (host.player(owner) == Some(player)).then_some(generation)
}

// Physical triggers and equipment reactions only have a UUID, no server host.
// The engine suppresses held and frozen players before they can trigger a block.
pub(crate) fn physical_blocked(owner: u128) -> bool {
    strict() && !READY.lock().unwrap().contains_key(&owner)
}

// Read-only host hooks can reject missing and stale player handles.
pub(crate) fn admitted(host: &dyn Host, owner: u128) -> bool {
    !strict() || session(host, owner).is_some()
}

pub(crate) fn active_generation(
    host: &dyn ServerHost,
    owner: u128,
) -> Result<Option<u128>, String> {
    if !strict() {
        return pm_profile::committed_generation(host, owner);
    }
    let expected = session(host, owner).ok_or(NOT_READY)?;
    match pm_profile::committed_generation(host, owner)? {
        Some(active) if active == expected => Ok(Some(active)),
        _ => Err(NOT_READY.into()),
    }
}

pub(crate) fn blocked(host: &dyn ServerHost, owner: u128) -> bool {
    strict() && active_generation(host, owner).is_err()
}

pub(crate) fn inventory_access(host: &dyn ServerHost, owner: u128) -> mod_api::Flow {
    if blocked(host, owner) {
        mod_api::Flow::Cancel
    } else {
        mod_api::Flow::Continue
    }
}

pub(crate) fn acting_blocked(host: &dyn ServerHost) -> bool {
    strict()
        && host
            .players()
            .acting_player()
            .is_some_and(|player| blocked(host, player.uuid()))
}

pub(crate) fn command(line: &str) -> bool {
    let Some(root) = line.split_whitespace().next() else {
        return false;
    };
    ["sf", "slimefun", "slimefun:sf", "slimefun:slimefun"]
        .iter()
        .any(|alias| alias.eq_ignore_ascii_case(root.trim_start_matches('/')))
}

/// Each test changing a whole server's configuration runs in its own process.
#[cfg(test)]
pub(crate) fn isolated_test() -> bool {
    const CHILD: &str = "SLIMEFUN_PROFILE_GUARD_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let current = std::thread::current();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", current.name().unwrap()])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed;"),
        "{}\n{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        __private::built, BlockClick, BlockHit, CommandInvocation, CommandSource, Flow, Hand,
        Hooks, HostSide, Identifier, InteractionResult, LevelDimension, LogicalSide,
        PermissionLevel, PlayerTransferProfileCaptureEvent, RightClickBlockEvent,
        RightClickItemEvent, RunModCommandEvent, Text, TriState, prelude::PlayersHost,
        testing::FakeHost,
    };

    #[test]
    fn strict_sync_checks_the_live_profile_before_vanilla_inventory_changes() {
        if !isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let mut host = FakeHost::new();
        let owner = 27;
        host.join(owner, 1);
        host.join(28, 2);
        let player = host.player(owner).unwrap();
        let section = (*pm_profile::SECTION).clone();
        let key = (owner, section.clone());
        let data = pm_profile::Profile::default().encode(owner).unwrap();
        let check = |host: &mut FakeHost, player, expected| {
            assert_eq!(
                plugin.container_opened(
                    host,
                    &mut mod_api::ContainerOpenedEvent {
                        player,
                        name: "Builder",
                        kind: "minecraft:generic_9x3",
                        pos: Some([0, 64, 0]),
                        cancelled: false,
                    },
                ),
                expected,
                "open a chest"
            );
            for (window, action) in [
                (0, "click"),
                (0, "drag"),
                (1, "click"),
                (1, "drag"),
                (1, "button"),
                (1, "slot_state"),
                (1, "rename"),
                (1, "set_beacon"),
                (1, "select_trade"),
                (1, "select_bundle_item"),
                (1, "place_recipe"),
                (1, "recipe_transfer"),
            ] {
                assert_eq!(
                    plugin.menu_input_pre(
                        host,
                        &mut mod_api::MenuInputPreEvent {
                            player,
                            window,
                            action,
                            cancelled: false,
                        },
                    ),
                    expected,
                    "window {window}, action {action}"
                );
            }
            for slot in [36, -1] {
                assert_eq!(
                    plugin.creative_slot(
                        host,
                        &mut mod_api::CreativeSlotEvent {
                            player,
                            name: "Builder",
                            slot,
                            item: "minecraft:stick",
                            count: 1,
                            cancelled: false,
                        },
                    ),
                    expected,
                    "creative slot {slot}"
                );
            }
        };

        check(&mut host, owner, Flow::Continue);
        let config = toml::Value::Table("enabled = true".parse::<toml::Table>().unwrap());
        configure(Some(&config));
        check(&mut host, owner, Flow::Cancel);
        host.expected_transfer_profiles.insert(key.clone(), 1);
        host.transfer_profiles.insert(key.clone(), (5, data));
        check(&mut host, owner, Flow::Cancel);
        ready(player, 5);
        check(&mut host, owner, Flow::Continue);
        check(&mut host, 28, Flow::Cancel);
        host.transfer_profiles.get_mut(&key).unwrap().0 = 6;
        check(&mut host, owner, Flow::Cancel);
        ready(player, 6);
        check(&mut host, owner, Flow::Continue);
        forget(owner);
        check(&mut host, owner, Flow::Cancel);
        configure(None);
        check(&mut host, owner, Flow::Continue);
    }

    #[test]
    fn strict_mode_blocks_direct_dispatch_and_clicks_before_the_load_callback() {
        if !isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let mut host = FakeHost::new();
        let owner = 27;
        host.join(owner, 1);
        let player = host.player(owner).unwrap();
        let section = (*pm_profile::SECTION).clone();
        host.expected_transfer_profiles
            .insert((owner, section.clone()), 1);
        let data = pm_profile::Profile::default().encode(owner).unwrap();
        host.transfer_profiles
            .insert((owner, section.clone()), (5, data));
        let config = toml::Value::Table("enabled = true".parse::<toml::Table>().unwrap());
        configure(Some(&config));
        assert!(placed(&host, player).is_err(), "projected data is missing");
        let source = CommandSource::Player {
            player,
            permission: PermissionLevel::Owners,
        };
        let command = CommandInvocation::new(
            vec!["sf".into(), "help".into()],
            Vec::new(),
            host.level.level().dimension(),
            [0.0; 3],
        );
        plugin.run_mod_command(
            &mut host,
            &mut RunModCommandEvent {
                source: &source,
                command: &command,
                cancelled: false,
            },
        );
        assert_eq!(host.commands.feedback, vec![Text::literal(NOT_READY)]);

        let pos = [0, 64, 0];
        let click = BlockClick::from(built::BlockClick {
            side: LogicalSide::Server,
            dimension: LevelDimension::Overworld,
            pos,
            hit: BlockHit::new(pos.map(f64::from), [0, 1, 0], false),
            hand: Hand::Main,
            stack: None,
            player: owner,
            player_entity_id: 1,
        });
        let mut item = TriState::True;
        let mut block = TriState::True;
        let mut result = InteractionResult::Pass;
        let flow = plugin.right_click_block(
            HostSide::Server(&mut host),
            &mut RightClickBlockEvent {
                click: &click,
                use_block: &mut block,
                use_item: &mut item,
                cancellation_result: &mut result,
                cancelled: false,
            },
        );
        assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Consume));
        assert_eq!((item, block), (TriState::False, TriState::False));
        host.registries
            .resolve_items([Identifier::parse("minecraft:stick").unwrap()])
            .unwrap();
        let stack = crate::items::Kind::Vanilla("minecraft:stick")
            .stack(&host, 1)
            .unwrap();
        let air = mod_api::ItemClick::from(built::ItemClick {
            side: LogicalSide::Server,
            dimension: LevelDimension::Overworld,
            pos,
            hand: Hand::Off,
            stack: &stack,
            player: owner,
            player_entity_id: 1,
        });
        result = InteractionResult::Pass;
        let flow = plugin.right_click_item(
            HostSide::Server(&mut host),
            &mut RightClickItemEvent {
                click: &air,
                cancellation_result: &mut result,
                cancelled: false,
            },
        );
        assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Consume));

        let mut reply = None;
        plugin.player_transfer_profile_capture(
            &host,
            &mut PlayerTransferProfileCaptureEvent {
                mod_id: "slimefun",
                owner,
                id: &section,
                schema: 1,
                reply: &mut reply,
            },
        );
        assert_eq!(reply, Some(Err(NOT_READY.into())));
        assert!(crate::backpacks::check_workbench(&host, player, &[const { None }; 9]).is_err());
        assert!(
            research::begin(
                &mut host,
                player,
                &crate::recipes::CHEST_RESEARCH,
                true,
                false,
                Some("CHEST")
            )
            .is_err()
        );
        assert!(player.persistent_data(&host).unwrap().is_empty());
    }
}
