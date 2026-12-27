// SPDX-License-Identifier: GPL-3.0-only

//! Offer an already imported player profile to addons before normal join callbacks.
//! Paper's load event allows a replacement for the same UUID, never a login veto.

use std::collections::{BTreeMap, BTreeSet};

use mod_api::{Compound, HostTransaction, PlayerRef, ServerHost, Tag};
use serde::{Deserialize, Serialize};

use crate::{
    backpacks::profile_edit::{Bags, Snapshot},
    gps_waypoints::{self, Waypoint},
    pm_profile, research,
};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Profile {
    player: String,
    researches: BTreeSet<String>,
    waypoints: BTreeMap<String, Waypoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backpacks: Option<Bags>,
}

fn registered() -> BTreeSet<String> {
    pm_profile::paper_researches()
        .map(|(id, _)| id)
        .chain(crate::recipes::researches().map(|topic| topic.id))
        .chain(crate::guide::research_topics().map(|topic| topic.id))
        .filter(|id| !id.is_empty() && research::policy::registered(id))
        .map(|id| format!("slimefun:{id}"))
        .collect()
}

fn stage_researches(
    data: &mut Compound,
    known: &BTreeSet<String>,
    before: &Profile,
    after: &Profile,
) -> Option<()> {
    if before.player != after.player || !after.researches.is_subset(known) {
        return None;
    }
    if before.researches == after.researches {
        return Some(());
    }
    // Grant through the normal importer to finish matching paid studies.
    // Never replace unrelated persisted keys, pending studies, or sync flags.
    research::grant_shared(data, after.researches.difference(&before.researches)).ok()?;
    let Tag::Compound(saved) = data.get_mut(&"PlayerPersisted".into())? else {
        return None;
    };
    for key in before.researches.difference(&after.researches) {
        saved.remove(&key.as_str().into());
        saved.insert(research::SKIP_LEGACY_IMPORT.into(), Tag::Byte(1));
    }
    Some(())
}

pub(crate) fn loaded(host: &mut dyn ServerHost, player: PlayerRef) {
    let uuid = player.uuid();
    let Some(mut data) = player.persistent_data(host) else {
        return;
    };
    let Ok(mut points) = gps_waypoints::load(host, uuid) else {
        return;
    };
    let known = registered();
    let (snapshot, backpacks) = Snapshot::capture(host, uuid).unzip();
    let mut before = Profile {
        player: pm_profile::uuid_string(uuid),
        researches: known
            .iter()
            .filter(|id| research::learned_key(&data, id))
            .cloned()
            .collect(),
        waypoints: std::mem::take(&mut points.entries),
        backpacks,
    };
    // A large or unavailable bag collection must never suppress research and GPS edits.
    if before.backpacks.is_some()
        && serde_json::to_string(&before).is_ok_and(|s| s.len() > 64 * 1024)
    {
        before.backpacks = None;
    }
    let Ok(proposed) = serde_json::to_string(&before) else {
        return;
    };
    let context = serde_json::json!({"player": before.player});
    let Some(reply) = host.edit_mod_action(
        "slimefun:async_profile_load",
        &context.to_string(),
        &proposed,
    ) else {
        return;
    };
    if reply == proposed {
        return;
    }
    let Ok(after) = serde_json::from_str::<Profile>(&reply) else {
        return;
    };
    if before == after || stage_researches(&mut data, &known, &before, &after).is_none() {
        return;
    }
    let changes = match (&before.backpacks, &after.backpacks) {
        (Some(old), Some(new)) if old != new => {
            let Some(changes) = snapshot.and_then(|snapshot| snapshot.stage(host, old, new)) else {
                return;
            };
            Some(changes)
        }
        (None, Some(_)) => return,
        _ => None,
    };
    let research_changed = before.researches != after.researches;
    let points_changed = before.waypoints != after.waypoints;
    if points_changed && !points.replace_entries(after.waypoints) {
        return;
    }
    // Player data is journalled. The external waypoint write is the last step:
    // an I/O refusal must also roll back changes to research.
    let _ = host.transaction(|host, tx| {
        if let Some(changes) = changes {
            changes.apply(host, tx)?;
        }
        if research_changed {
            player.set_persistent_data(host, data).map_err(|_| ())?;
        }
        if points_changed {
            gps_waypoints::save(host, uuid, &points).map_err(|_| ())?;
        }
        Ok::<_, ()>(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: u128, key: &str) -> Profile {
        Profile {
            player: pm_profile::uuid_string(id),
            researches: BTreeSet::from([key.to_owned()]),
            waypoints: BTreeMap::new(),
            backpacks: None,
        }
    }

    #[test]
    fn replacement_is_owner_bound_and_rejects_unknown_keys_before_any_write() {
        let known = registered();
        let old = profile(42, "slimefun:walking_sticks");
        let mut data = Compound::new();
        for edited in [
            profile(43, "slimefun:portable_crafter"),
            profile(42, "slimefun:skip_legacy_research_import"),
            profile(42, "foreign:private"),
        ] {
            assert!(stage_researches(&mut data, &known, &old, &edited).is_none());
            assert!(data.is_empty());
        }
    }

    #[test]
    fn profile_edits_preserve_unrelated_keys_and_do_not_resurrect_removed_research() {
        let known = registered();
        let old = profile(42, "slimefun:walking_sticks");
        let edited = profile(42, "slimefun:portable_crafter");
        let mut data = Compound::from([(
            "PlayerPersisted".into(),
            Tag::compound([
                ("foreign:unchanged", Tag::Byte(1)),
                ("slimefun:walking_sticks", Tag::Byte(1)),
                ("slimefun:sync_guide_issued", Tag::Byte(1)),
            ]),
        )]);
        stage_researches(&mut data, &known, &old, &edited).unwrap();
        assert!(!research::learned_key(&data, "slimefun:walking_sticks"));
        for key in [
            "foreign:unchanged",
            "slimefun:portable_crafter",
            "slimefun:sync_guide_issued",
            research::SKIP_LEGACY_IMPORT,
        ] {
            assert!(research::learned_key(&data, key), "{key}");
        }
    }

    #[test]
    fn invalid_waypoints_cannot_replace_existing_records() {
        let mut points = gps_waypoints::Waypoints::default();
        let mut waypoint = Waypoint {
            name: "home".into(),
            location: gps_waypoints::Location {
                dimension: "minecraft:overworld".into(),
                position: [2.0, 64.0, 8.0],
                rotation: [0.0, 90.0],
            },
        };
        let old = BTreeMap::from([("HOME".to_string(), waypoint.clone())]);
        assert!(points.replace_entries(old.clone()));
        waypoint.location.position[0] = f64::INFINITY;
        assert!(!points.replace_entries(BTreeMap::from([("HOME".into(), waypoint)])));
        assert_eq!(points.entries, old);
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;
    use mod_api::{
        __private::game::BackendMutRefOf,
        BackendMutRef, BackendRef, ConfigEntry, ConfigFileError, ConfigFiles, ConfigPath,
        ConfigStat, Host, Transaction, TransactionSeal,
        prelude::{ConfigServerHost, ModStateServerHost, PlayersHost},
        testing::FakeHost,
    };
    use std::{cell::Cell, sync::Mutex};

    #[derive(Default)]
    struct Listener {
        game: FakeHost,
        waypoints: Mutex<Option<Vec<u8>>>,
        archives: BTreeMap<String, Vec<u8>>,
        lose_data_after_placement: Option<Cell<bool>>,
        disconnected: Vec<u128>,
        refuse: bool,
        corrupt_profile: bool,
        snapshots: Vec<Profile>,
        closed: Vec<u128>,
    }

    impl Host for Listener {
        fn backend(&self) -> Option<BackendRef<'_>> {
            if self
                .lose_data_after_placement
                .as_ref()
                .is_some_and(Cell::get)
            {
                return None;
            }
            self.game.backend()
        }
    }
    impl ServerHost for Listener {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            if self.archives.is_empty() && self.lose_data_after_placement.is_none() {
                self.game.backend_mut()
            } else {
                Some(BackendMutRef::of(self))
            }
        }
    }
    mod_api::impl_backend_areas!(Listener);
    mod_api::impl_backend_mut_areas!(Listener, except(players));
    impl mod_api::Backend for Listener {}
    impl mod_api::BackendMut for Listener {}
    impl mod_api::prelude::PlayersBackendMut for Listener {
        fn player_set_persistent_data(
            &mut self,
            player: PlayerRef,
            data: Compound,
        ) -> Result<(), mod_api::PlayerDataRefusal> {
            self.game.player_set_persistent_data(player, data)
        }
        fn player_tell(
            &mut self,
            _: PlayerRef,
            _: mod_api::Text,
        ) -> Result<bool, mod_api::TextFormError> {
            Ok(true)
        }
        fn player_disconnect(
            &mut self,
            player: PlayerRef,
            _: mod_api::Text,
        ) -> Result<bool, mod_api::TextFormError> {
            self.disconnected.push(player.uuid());
            Ok(true)
        }
    }
    mod_api::impl_host_areas!(Listener, except(entities, mod_state, players));
    impl mod_api::prelude::EntitiesHost for Listener {
        fn level(&self, dimension: &str) -> Option<mod_api::LevelRef> {
            self.game.level(dimension)
        }
    }
    impl PlayersHost for Listener {
        fn player(&self, owner: u128) -> Option<PlayerRef> {
            self.game.player(owner)
        }
    }
    impl mod_api::prelude::ModStateHost for Listener {
        fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
            &mut self.game.attachments
        }
    }
    mod_api::impl_server_host_areas!(
        Listener,
        except(config, menus, mod_state, players, services)
    );
    impl mod_api::prelude::MenusServerHost for Listener {
        fn close_menu(&mut self, owner: u128) {
            self.closed.push(owner);
        }
    }
    impl mod_api::prelude::ServicesServerHost for Listener {
        fn players(&self) -> &dyn mod_api::Players {
            &self.game.players
        }
    }
    impl mod_api::prelude::PlayersServerHost for Listener {
        fn player_frozen_handover(&self, owner: u128) -> Option<u128> {
            self.game.player_frozen_handover(owner)
        }
        fn player_expects_transfer_profile(
            &self,
            owner: u128,
            id: &mod_api::Identifier,
            schema: u32,
        ) -> bool {
            self.game.player_expects_transfer_profile(owner, id, schema)
        }
        fn player_transfer_profile_generation(
            &self,
            owner: u128,
            id: &mod_api::Identifier,
        ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
            self.game.player_transfer_profile_generation(owner, id)
        }
        fn player_saved_true_flags(
            &self,
            owner: u128,
            keys: &[mod_api::Identifier],
        ) -> Result<Option<Vec<mod_api::Identifier>>, mod_api::PlayerFlagReadError> {
            self.game.player_saved_true_flags(owner, keys)
        }
        fn player_transfer_profile_entries(
            &self,
            owner: u128,
            id: &mod_api::Identifier,
            generation: u128,
            key: &str,
        ) -> Result<Compound, mod_api::TransferProfileReadError> {
            self.game
                .player_transfer_profile_entries(owner, id, generation, key)
        }
        fn player_update_transfer_profile_entries(
            &mut self,
            owner: u128,
            id: &mod_api::Identifier,
            generation: u128,
            entries: Compound,
        ) -> Result<(), mod_api::TransferProfileReadError> {
            self.game
                .player_update_transfer_profile_entries(owner, id, generation, entries)
        }
        fn player_transfer_profile_payload(
            &self,
            owner: u128,
            id: &mod_api::Identifier,
            generation: u128,
        ) -> Result<Vec<u8>, mod_api::TransferProfileReadError> {
            // The engine checks file length when reading the generation, but
            // verifies the sidecar digest only when reading the payload.
            if self.corrupt_profile {
                return Err(mod_api::TransferProfileReadError::Corrupt);
            }
            if let Some(lost) = &self.lose_data_after_placement {
                lost.set(true);
            }
            self.game
                .player_transfer_profile_payload(owner, id, generation)
        }
    }

    impl ConfigServerHost for Listener {
        fn world_data_files(&self) -> &dyn ConfigFiles {
            self
        }
    }

    impl ConfigFiles for Listener {
        fn read(&self, path: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
            if let Some(bytes) = self.archives.get(path.as_str()) {
                return if self.refuse {
                    Err(ConfigFileError::Io("temporary read failure".into()))
                } else {
                    Ok(bytes.clone())
                };
            }
            if !path.as_str().starts_with("waypoints/") {
                return Err(ConfigFileError::NotFound);
            }
            self.waypoints
                .lock()
                .unwrap()
                .clone()
                .ok_or(ConfigFileError::NotFound)
        }

        fn write(&self, _: &ConfigPath, bytes: &[u8]) -> Result<(), ConfigFileError> {
            if self.refuse {
                return Err(ConfigFileError::TooLarge);
            }
            *self.waypoints.lock().unwrap() = Some(bytes.to_vec());
            Ok(())
        }

        fn delete(&self, path: &ConfigPath) -> Result<(), ConfigFileError> {
            if matches!(path.as_str(), "" | "waypoints") {
                return Err(ConfigFileError::NotAFile);
            }
            if path.as_str() != format!("waypoints/{:032x}.toml", 42) {
                return Err(ConfigFileError::NotFound);
            }
            self.waypoints
                .lock()
                .unwrap()
                .take()
                .map(|_| ())
                .ok_or(ConfigFileError::NotFound)
        }

        fn list(
            &self,
            _: &ConfigPath,
            _: Option<&str>,
            _: u32,
        ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
            panic!("only the joining player is read")
        }
        fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
            panic!("direct load")
        }
    }

    impl ModStateServerHost for Listener {
        fn server_attachment_entries(
            &self,
            id: &mod_api::Identifier,
            prefix: &str,
            max: u32,
        ) -> Result<Compound, mod_api::AttachmentError> {
            self.game.server_attachment_entries(id, prefix, max)
        }
        fn transaction_open(&mut self) -> TransactionSeal {
            self.game.transaction_open()
        }
        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            self.game.transaction_close(seal, commit)
        }
        fn transaction_current(&self) -> Option<Transaction> {
            self.game.transaction_current()
        }
        fn edit_mod_action(
            &mut self,
            topic: &str,
            context: &str,
            proposal: &str,
        ) -> Option<String> {
            assert_eq!(topic, "slimefun:async_profile_load");
            let mut edited: Profile = serde_json::from_str(proposal).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(context).unwrap()["player"],
                edited.player
            );
            self.snapshots.push(serde_json::from_str(proposal).unwrap());
            if !self.archives.is_empty() {
                return None;
            }
            edited
                .backpacks
                .as_mut()
                .unwrap()
                .entry(0)
                .or_insert_with(|| vec![serde_json::Value::Null; 9]);
            edited.researches.insert("slimefun:walking_sticks".into());
            edited.waypoints.insert(
                "HOME".to_owned(),
                Waypoint {
                    name: "Home".into(),
                    location: gps_waypoints::Location {
                        dimension: "minecraft:overworld".into(),
                        position: [-2.25, 64.0, 3.5],
                        rotation: [12.0, 4.0],
                    },
                },
            );
            serde_json::to_string(&edited).ok()
        }
    }

    #[test]
    fn failed_waypoint_io_rolls_back_research_and_the_next_load_sees_only_committed_changes() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut game = FakeHost::new();
        game.players.join(42, 100, game.level.level());
        let player = game.player(42).unwrap();
        let mut host = Listener {
            game,
            refuse: true,
            ..Default::default()
        };
        let key = "slimefun:walking_sticks";
        loaded(&mut host, player);
        assert!(!research::learned_key(
            &player.persistent_data(&host).unwrap(),
            key
        ));
        assert!(host.waypoints.lock().unwrap().is_none());
        host.refuse = false;
        loaded(&mut host, player);
        assert!(research::learned_key(
            &player.persistent_data(&host).unwrap(),
            key
        ));
        assert_eq!(
            gps_waypoints::load(&host, 42).unwrap().entries["HOME"].name,
            "Home"
        );
        loaded(&mut host, player);
        assert_eq!(host.snapshots.len(), 3);
        assert!(host.snapshots[1].researches.is_empty());
        assert!(host.snapshots[1].waypoints.is_empty());
        assert!(host.snapshots[1].backpacks.as_ref().unwrap().is_empty());
        assert_eq!(host.snapshots[2].backpacks.as_ref().unwrap()[&0].len(), 9);
        assert!(host.snapshots[2].researches.contains(key));
        assert_eq!(host.snapshots[2].waypoints["HOME"].name, "Home");
    }

    #[test]
    fn first_transfer_blocks_unreadable_sfp1_until_relogin() {
        failed_import(true, true);
    }

    #[test]
    fn first_transfer_blocks_unstored_sfp1_until_relogin() {
        failed_import(true, false);
    }

    #[test]
    fn first_transfer_blocks_unreadable_v4_until_relogin() {
        failed_import(false, true);
    }

    #[test]
    fn first_transfer_blocks_unstored_v4_until_relogin() {
        failed_import(false, false);
    }

    fn failed_import(raw: bool, read_error: bool) {
        use mod_api::{
            Hooks, PlayerLoggedInEvent, PlayerLoggedOutEvent, PlayerTransferProfileCaptureEvent,
        };
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let owner = 42;
        let archive = if raw {
            let source = pm_profile::Profile {
                guide_issued: false,
                researches: BTreeSet::from(["slimefun:lumps".into(), "addon:opaque".into()]),
                legacy_researches: BTreeSet::from([173]),
                ..Default::default()
            };
            (
                format!("pm-sync-import/{owner:032x}.sfp1"),
                source.encode(owner).unwrap(),
            )
        } else {
            let source = format!(
                "slimefun-research-import-v4\n{owner:032x}\npm-guide-issued=false\n\
                 slimefun:lumps\nlegacy:173\npm-key=addon:opaque\n"
            );
            (
                format!("research-import/{owner:032x}.txt"),
                source.into_bytes(),
            )
        };
        let mut host = Listener {
            archives: BTreeMap::from([archive]),
            refuse: read_error,
            ..Default::default()
        };
        let login = |host: &mut Listener| {
            plugin.player_logged_in(
                host,
                &mut PlayerLoggedInEvent {
                    player: owner,
                    name: "Learner",
                },
            );
        };
        let relog = |host: &mut Listener| {
            plugin.player_logged_out(
                host,
                &mut PlayerLoggedOutEvent {
                    player: owner,
                    name: "Learner",
                },
            );
            login(host);
        };
        let capture = |host: &Listener| {
            let mut reply = None;
            plugin.player_transfer_profile_capture(
                host,
                &mut PlayerTransferProfileCaptureEvent {
                    mod_id: "slimefun",
                    owner,
                    id: &pm_profile::SECTION,
                    schema: 1,
                    reply: &mut reply,
                },
            );
            reply.unwrap()
        };

        host.game.join(owner, 100);
        let player = host.player(owner).unwrap();
        if !read_error {
            host.game.frozen_player_handovers.insert(owner, 7);
        }
        login(&mut host);
        host.refuse = false;
        host.game.frozen_player_handovers.clear();
        assert!(!research::sync_guide_already_issued(&host, player));
        assert!(
            capture(&host).is_err(),
            "must not publish a failed import as an empty profile"
        );
        assert!(host.snapshots.is_empty());
        assert!(host.disconnected.is_empty());
        plugin.player_first_join(
            &mut host,
            &mut mod_api::PlayerFirstJoinEvent {
                player: owner,
                name: "Learner",
            },
        );
        assert!(host.game.players.get(owner).unwrap().slots.is_empty());

        plugin.guide.configure(
            Some(&toml::from_str("receive-on-first-join=false").unwrap()),
            None,
        );
        relog(&mut host);
        assert!(research::sync_guide_already_issued(&host, player));
        let exported = capture(&host).unwrap();
        let recovered = pm_profile::Profile::decode(owner, &exported).unwrap();
        assert!(recovered.guide_issued);
        for id in [
            "slimefun:lumps",
            "slimefun:bio_reactor",
            "slimefun:coal_generator",
            "addon:opaque",
        ] {
            assert!(recovered.researches.contains(id), "{id}");
        }
        assert!(recovered.legacy_researches.is_empty());
        assert_eq!(
            research::bulk_change(&mut host, player, research::BulkChange::Clear),
            Ok(3)
        );
        relog(&mut host);
        let exported = capture(&host).unwrap();
        let cleared = pm_profile::Profile::decode(owner, &exported).unwrap();
        assert!(cleared.guide_issued);
        assert_eq!(cleared.researches, BTreeSet::from(["addon:opaque".into()]));
        assert!(cleared.legacy_researches.is_empty());
    }

    #[test]
    fn strict_profile_losing_player_data_after_placement_never_becomes_ready() {
        use crate::player_sync;
        use mod_api::{Hooks, PlayerLoggedInEvent};
        if !player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let mut host = Listener {
            lose_data_after_placement: Some(Cell::new(false)),
            ..Default::default()
        };
        let owner = 42;
        let key = (owner, (*pm_profile::SECTION).clone());
        let profile = pm_profile::Profile {
            guide_issued: true,
            ..Default::default()
        };
        host.game
            .transfer_profiles
            .insert(key.clone(), (11, profile.encode(owner).unwrap()));
        host.game.expected_transfer_profiles.insert(key, 1);
        host.game.join(owner, 100).persistent_data =
            research::stage_replacement(&Compound::new(), &BTreeSet::new(), true).unwrap();
        player_sync::configure(Some(&toml::from_str("enabled=true").unwrap()));
        plugin.player_logged_in(
            &mut host,
            &mut PlayerLoggedInEvent {
                player: owner,
                name: "Learner",
            },
        );
        assert!(host.lose_data_after_placement.as_ref().unwrap().get());
        assert!(player_sync::physical_blocked(owner));
        assert_eq!(host.disconnected, [owner]);
        assert!(host.snapshots.is_empty());
    }

    #[test]
    fn strict_profile_requires_current_proxy_admission_and_a_live_committed_session() {
        use crate::{Slimefun, player_sync};
        use mod_api::{
            Flow, Hooks, PlayerCommandEvent, PlayerLoggedInEvent, PlayerLoginEvent,
            PlayerTransferProfileStageEvent, Text, TransferProfileReadError,
        };

        if !player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = Slimefun::default();
        let mut host = Listener::default();
        let owner = 42;
        let id = (*pm_profile::SECTION).clone();
        let key = (owner, id.clone());
        let login = |host: &mut Listener, allowed: bool| {
            let mut reason = None;
            let flow = plugin.player_login(
                host,
                &mut PlayerLoginEvent {
                    player: owner,
                    name: "Learner",
                    reason: &mut reason,
                    cancelled: false,
                },
            );
            assert_eq!(flow == Flow::Continue, allowed);
            assert_eq!(
                reason,
                (!allowed).then(|| Text::literal(player_sync::NOT_READY))
            );
        };
        let command = |host: &mut Listener, line: &str| {
            let mut replies = Vec::new();
            plugin.player_command(
                host,
                &mut PlayerCommandEvent {
                    player: owner,
                    name: "Learner",
                    command: line,
                    replies: &mut replies,
                    cancelled: false,
                },
            )
        };
        let config = toml::Value::Table("enabled = true".parse::<toml::Table>().unwrap());
        login(&mut host, true);
        assert_eq!(command(&mut host, "sf help"), Flow::Continue);
        player_sync::configure(Some(&config));
        login(&mut host, false);
        let profile = pm_profile::Profile {
            guide_issued: true,
            ..Default::default()
        };
        let bytes = profile.encode(owner).unwrap();
        host.game
            .transfer_profiles
            .insert(key.clone(), (10, bytes.clone()));
        login(&mut host, false); // An old destination save cannot admit this connection.
        host.game.expected_transfer_profiles.insert(key.clone(), 2);
        login(&mut host, false);
        host.game.expected_transfer_profiles.insert(key.clone(), 1);
        login(&mut host, true);
        for line in [
            "SF help",
            "slimefun",
            "/slimefun:sf",
            "/slimefun:slimefun guide",
        ] {
            assert_eq!(command(&mut host, line), Flow::Cancel);
        }
        assert_eq!(command(&mut host, "sfx help"), Flow::Continue);
        assert_eq!(command(&mut host, "say hello"), Flow::Continue);

        let mut reply = None;
        plugin.player_transfer_profile_stage(
            &host,
            &mut PlayerTransferProfileStageEvent {
                mod_id: "slimefun",
                owner,
                id: &id,
                schema: 1,
                payload: &bytes,
                candidate: &Compound::new(),
                reply: &mut reply,
            },
        );
        let projected = reply.unwrap().unwrap();
        host.game
            .join(owner, 100)
            .persistent_data
            .insert("PlayerPersisted".into(), Tag::Compound(projected));
        let player = host.player(owner).unwrap();
        host.game.transfer_profiles.remove(&key);
        assert!(player_sync::placed(&host, player).is_err());
        host.game
            .transfer_profiles
            .insert(key.clone(), (11, vec![1]));
        assert!(player_sync::placed(&host, player).is_err());
        host.game
            .transfer_profiles
            .insert(key.clone(), (11, bytes.clone()));
        host.game
            .transfer_profile_refusals
            .insert(owner, TransferProfileReadError::Transferring);
        assert!(player_sync::placed(&host, player).is_err());
        host.game.transfer_profile_refusals.clear();
        assert_eq!(command(&mut host, "sf"), Flow::Cancel);
        assert!(research::bulk_change(&mut host, player, research::BulkChange::Clear).is_err());
        for mode in [0, 1, 5] {
            plugin.menu_clicked(
                &mut host,
                &mut mod_api::MenuClickedEvent {
                    uuid: owner,
                    slot: 0,
                    button: 0,
                    mode,
                    window: 1,
                },
            );
        }
        assert_eq!(host.closed, [owner; 3]);
        assert!(player_sync::physical_blocked(owner));
        plugin.player_logged_in(
            &mut host,
            &mut PlayerLoggedInEvent {
                player: owner,
                name: "Learner",
            },
        );
        assert_eq!(host.snapshots.len(), 1);
        assert!(!player_sync::physical_blocked(owner));
        assert!(crate::backpacks::check_workbench(&host, player, &[const { None }; 9]).is_ok());
        assert!(research::learned_key(
            &player.persistent_data(&host).unwrap(),
            "slimefun:walking_sticks"
        ));
        assert_eq!(command(&mut host, "sf"), Flow::Continue);
        host.corrupt_profile = true;
        assert_eq!(pm_profile::committed_generation(&host, owner), Ok(Some(11)));
        // Slot reads can share a validated decode, but a new admission cannot.
        assert!(pm_profile::with_committed_profile(&host, owner, 11, |_| Ok(())).is_ok());
        assert!(player_sync::placed(&host, player).is_err());
        assert_eq!(command(&mut host, "sf"), Flow::Cancel);
        assert!(pm_profile::with_committed_profile(&host, owner, 11, |_| Ok(())).is_err());
        host.corrupt_profile = false;
        player_sync::configure(None);
        player_sync::configure(Some(&config));
        player_sync::recheck_online(&mut host);
        assert_eq!(command(&mut host, "sf"), Flow::Continue);
        host.game.frozen_player_handovers.insert(owner, 12);
        assert_eq!(command(&mut host, "sf"), Flow::Cancel);
        host.game.frozen_player_handovers.clear();
        assert_eq!(command(&mut host, "sf"), Flow::Continue);
        host.game
            .transfer_profiles
            .insert(key.clone(), (12, bytes.clone()));
        assert_eq!(command(&mut host, "sf"), Flow::Cancel);
        host.game.transfer_profiles.insert(key, (11, bytes));
        plugin.player_logged_out(
            &mut host,
            &mut mod_api::PlayerLoggedOutEvent {
                player: owner,
                name: "Learner",
            },
        );
        assert_eq!(command(&mut host, "sf"), Flow::Cancel);
        player_sync::configure(None);
        assert_eq!(command(&mut host, "sf"), Flow::Continue);
    }
}
