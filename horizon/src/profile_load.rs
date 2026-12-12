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
        BackendMutRef, BackendRef, ConfigEntry, ConfigFileError, ConfigFiles, ConfigPath,
        ConfigStat, Host, Transaction, TransactionSeal,
        prelude::{ConfigServerHost, ModStateServerHost, PlayersHost},
        testing::FakeHost,
    };
    use std::sync::Mutex;

    struct Listener {
        game: FakeHost,
        waypoints: Mutex<Option<Vec<u8>>>,
        refuse: bool,
        snapshots: Vec<Profile>,
    }

    impl Host for Listener {
        fn backend(&self) -> Option<BackendRef<'_>> {
            self.game.backend()
        }
    }
    impl ServerHost for Listener {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            self.game.backend_mut()
        }
    }
    mod_api::impl_host_areas!(Listener, except(mod_state));
    impl mod_api::prelude::ModStateHost for Listener {
        fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
            &mut self.game.attachments
        }
    }
    mod_api::impl_server_host_areas!(Listener, except(config, mod_state, players));
    impl mod_api::prelude::PlayersServerHost for Listener {
        fn player_frozen_handover(&self, _: u128) -> Option<u128> {
            None
        }
        fn player_transfer_profile_generation(
            &self,
            _: u128,
            _: &mod_api::Identifier,
        ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
            Ok(None)
        }
    }

    impl ConfigServerHost for Listener {
        fn world_data_files(&self) -> &dyn ConfigFiles {
            self
        }
    }

    impl ConfigFiles for Listener {
        fn read(&self, path: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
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
            waypoints: Mutex::new(None),
            refuse: true,
            snapshots: Vec::new(),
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
}
