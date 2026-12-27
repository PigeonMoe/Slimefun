// SPDX-License-Identifier: GPL-3.0-only

//! Keep ownership, transfer generations and recovery flags outside the addon payload.
use super::*;
use crate::{item_action, pm_profile};
use serde_json::Value;

pub(crate) type Bags = BTreeMap<u32, Vec<Value>>;
const JSON_LIMIT: usize = 64 * 1024;

pub(crate) struct Snapshot {
    owner: u128,
    generation: Option<u128>,
    originals: BTreeMap<u32, Backpack>,
}

impl Snapshot {
    pub(crate) fn capture(host: &dyn ServerHost, owner: u128) -> Option<(Self, Bags)> {
        require_unfrozen_owner(host, owner).ok()?;
        let generation = pm_profile::committed_generation(host, owner).ok()?;
        let legacy = match generation {
            None => read_profile(host, owner).ok()?,
            Some(_) => None,
        };
        let source = match generation {
            Some(id) => CaptureBags::Committed(id),
            None => CaptureBags::Legacy(legacy.as_ref()),
        };
        let mut bags = Bags::new();
        let mut originals = BTreeMap::new();
        let mut remaining = JSON_LIMIT;
        let mut add = |id, bag: Backpack| -> Result<(), String> {
            let mut slots = vec![Value::Null; bag.size as usize];
            for (&slot, stack) in &bag.slots {
                slots[slot as usize] =
                    item_action::stack_value(host, stack).ok_or("背包物品无法编码。")?;
            }
            remaining = remaining
                .checked_sub(
                    serde_json::to_vec(&slots)
                        .map_err(|_| "背包编码失败。")?
                        .len(),
                )
                .ok_or("背包超出事件容量。")?;
            originals.insert(id, bag);
            bags.insert(id, slots);
            Ok(())
        };
        // Live entries override the imported snapshot. Only decode the still-lazy bags.
        let mut live = std::collections::BTreeSet::new();
        visit_snapshot_bags(
            host,
            owner,
            source,
            pm_profile::MAX_BACKPACKS,
            |_, id, bag| {
                live.insert(id);
                add(id, bag)
            },
        )
        .ok()?;
        let mut fill = |profile: &pm_profile::Profile<'_>| -> Result<(), String> {
            for (&id, slots) in &profile.backpacks {
                if live.contains(&id) {
                    continue;
                }
                let record = stage_snapshot_bag(
                    host,
                    id,
                    slots.iter().map(std::borrow::Cow::as_ref),
                    |bytes| host.item_from_saved_gzip_nbt(bytes.to_vec()),
                )?;
                // A local SFP1 archive is recoverable like a normalized Paper
                // bag. Only the committed generation is an authoritative transfer.
                let mut bag = Backpack::from_nbt(host, &record)?;
                bag.paper = generation.is_none();
                add(id, bag)?;
            }
            Ok(())
        };
        if let Some(id) = generation {
            pm_profile::with_committed_profile(host, owner, id, fill).ok()?;
        } else if legacy.is_none() {
            pm_profile::with_archive(host, owner, |profile| fill(&profile)).ok()?;
        }
        Some((
            Self {
                owner,
                generation,
                originals,
            },
            bags,
        ))
    }

    pub(crate) fn stage(
        &self,
        host: &mut dyn ServerHost,
        before: &Bags,
        after: &Bags,
    ) -> Option<Changes> {
        // Paper's getBackpack edits slots in place. createBackpack appends max(id)+1.
        if after.len() > pm_profile::MAX_BACKPACKS
            || before.keys().ne(self.originals.keys())
            || !before.keys().all(|id| after.contains_key(id))
        {
            return None;
        }
        let mut last = before.last_key_value().map(|(&id, _)| id);
        let mut records = BTreeMap::new();
        for (&number, slots) in after {
            let size = u32::try_from(slots.len())
                .ok()
                .filter(|&size| valid_size(size))?;
            let previous = before.get(&number);
            let mut bag = match previous {
                Some(previous) if previous == slots => continue,
                Some(previous) if previous.len() == slots.len() => self.originals[&number].clone(),
                Some(_) => return None,
                None => {
                    let next = match last {
                        None => 0,
                        Some(id) => id.checked_add(1)?,
                    };
                    if number != next || number > i32::MAX as u32 {
                        return None;
                    }
                    last = Some(number);
                    Backpack {
                        size,
                        slots: BTreeMap::new(),
                        paper: false,
                    }
                }
            };
            for (slot, value) in slots.iter().enumerate() {
                // The public JSON omits private stack identities. Keep the original
                // only at its unchanged position, even if another slot is identical.
                if previous.is_some_and(|old| old[slot] == *value) {
                    continue;
                }
                if value.is_null() {
                    bag.slots.remove(&(slot as u32));
                } else {
                    let item = item_action::validated_stack(host, value)?;
                    bag.slots.insert(slot as u32, item);
                }
            }
            records.insert(number, bag.to_nbt(host).ok()?);
        }
        Some(Changes {
            owner: self.owner,
            generation: self.generation,
            records,
        })
    }
}

pub(crate) struct Changes {
    owner: u128,
    generation: Option<u128>,
    records: BTreeMap<u32, Compound>,
}

impl Changes {
    pub(crate) fn apply(self, host: &mut dyn ServerHost, _: &Transaction) -> Result<(), ()> {
        require_unfrozen_owner(host, self.owner).map_err(|_| ())?;
        if pm_profile::committed_generation(host, self.owner).map_err(|_| ())? != self.generation {
            return Err(());
        }
        write_bag_records(host, self.owner, self.generation, self.records).map_err(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_machine::craft_tests::CraftHost;
    use serde_json::json;

    #[test]
    fn editing_a_lazy_sfp1_archive_keeps_manual_recovery_idempotent() {
        use mod_api::{ConfigEntry, ConfigFiles, ConfigStat, TransferProfileReadError};

        struct Archive(Vec<u8>);
        impl Host for Archive {
            fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
                None
            }
        }
        impl ServerHost for Archive {}
        mod_api::impl_host_areas!(Archive);
        mod_api::impl_server_host_areas!(Archive, except(config, mod_state, players));
        impl mod_api::prelude::PlayersServerHost for Archive {
            fn player_frozen_handover(&self, _: u128) -> Option<u128> {
                None
            }
            fn player_transfer_profile_generation(
                &self,
                _: u128,
                _: &Identifier,
            ) -> Result<Option<u128>, TransferProfileReadError> {
                Ok(None)
            }
            fn player_saved_true_flags(
                &self,
                _: u128,
                _: &[Identifier],
            ) -> Result<Option<Vec<Identifier>>, mod_api::PlayerFlagReadError> {
                Ok(None)
            }
        }
        impl mod_api::prelude::ModStateServerHost for Archive {
            fn server_attachment_entries(
                &self,
                _: &Identifier,
                _: &str,
                _: u32,
            ) -> Result<Compound, mod_api::AttachmentError> {
                Ok(Compound::new())
            }
        }
        impl mod_api::prelude::ConfigServerHost for Archive {
            fn world_data_files(&self) -> &dyn ConfigFiles {
                self
            }
        }
        impl ConfigFiles for Archive {
            fn read(&self, path: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
                if path.as_str() == format!("pm-sync-import/{:032x}.sfp1", 1) {
                    Ok(self.0.clone())
                } else {
                    Err(ConfigFileError::NotFound)
                }
            }
            fn write(&self, _: &ConfigPath, _: &[u8]) -> Result<(), ConfigFileError> {
                unreachable!()
            }
            fn delete(&self, _: &ConfigPath) -> Result<(), ConfigFileError> {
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
            fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
                unreachable!()
            }
        }

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let id = BackpackId {
            owner: 1,
            number: 3,
        };
        let mut profile = pm_profile::Profile::default();
        profile
            .backpacks
            .insert(id.number, vec![Default::default(); 9]);
        let archive = Archive(profile.encode(id.owner).unwrap());
        let (snapshot, before) = Snapshot::capture(&archive, id.owner).unwrap();
        let mut after = before.clone();
        after.get_mut(&id.number).unwrap()[8] = json!({"id":"minecraft:diamond","count":2});
        let changes = snapshot.stage(&mut host, &before, &after).unwrap();
        host.transaction(|host, tx| changes.apply(host, tx))
            .unwrap();
        let restored = host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, id, Some(9), |_, _, _| {
                panic!("reloading the archive would overwrite the edit")
            })
        });
        assert_eq!(restored, Ok(Restored::AlreadyInstalled));
        let bag = load_bag(&mut host, id).unwrap().unwrap();
        assert_eq!(bag.slots[&8].count(), 2);
    }

    #[test]
    fn edited_bags_require_complete_existing_sizes_valid_items_and_the_next_paper_id() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let ender = special::ENDER_BACKPACK.stack(&host, 1).unwrap();
        let snapshot = Snapshot {
            owner: 1,
            generation: None,
            originals: BTreeMap::from([(
                3,
                Backpack {
                    size: 9,
                    paper: true,
                    slots: BTreeMap::from([(8, ender.clone())]),
                },
            )]),
        };
        let mut original = Bags::from([(3, vec![Value::Null; 9])]);
        original.get_mut(&3).unwrap()[8] = item_action::stack_value(&host, &ender).unwrap();
        let mut edited = original.clone();
        edited.get_mut(&3).unwrap()[7] = json!({"id":"minecraft:diamond","count":2});
        edited.insert(4, vec![Value::Null; 18]);
        let changes = snapshot.stage(&mut host, &original, &edited).unwrap();
        let saved = |number| Backpack::from_nbt(&host, &changes.records[&number]).unwrap();
        assert_eq!(saved(3).slots[&7].count(), 2);
        assert_eq!(saved(3).slots[&8], ender);
        assert!(saved(3).paper);
        assert_eq!(saved(4).size, 18);
        assert!(!saved(4).paper);
        assert!(snapshot.stage(&mut host, &original, &Bags::new()).is_none());
        let nested = SMALL_BACKPACK.stack(&host, 1).unwrap();
        let mut invalid = edited.clone();
        invalid.get_mut(&3).unwrap()[8] = item_action::stack_value(&host, &nested).unwrap();
        assert!(snapshot.stage(&mut host, &original, &invalid).is_none());
        for (number, size) in [(3, 18), (4, 10), (5, 9)] {
            let mut invalid = original.clone();
            invalid.insert(number, vec![Value::Null; size]);
            assert!(snapshot.stage(&mut host, &original, &invalid).is_none());
        }
        edited.get_mut(&4).unwrap()[17] = json!({"id":"minecraft:diamond","count":65});
        assert!(snapshot.stage(&mut host, &original, &edited).is_none());
    }

    #[test]
    fn editing_one_checkpoint_slot_keeps_local_ids_private_and_in_place() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut validator = CraftHost::new("minecraft:oak_log", None);
        let host = &mut validator.game;
        let owner = 914;
        let id = BackpackId { owner, number: 3 };
        host.join(owner, 7);
        let baseline = pm_profile::Profile::default().encode(owner).unwrap();
        host.transfer_profiles
            .insert((owner, pm_profile::SECTION.clone()), (914, baseline));
        let plain = Kind::Vanilla("minecraft:diamond")
            .stack(host, 1)
            .unwrap()
            .to_nbt(host)
            .unwrap();
        let mut tracked = plain.clone();
        tracked.insert("horizon:provenance".into(), Tag::LongArray(vec![714]));
        let mut legacy = plain.clone();
        legacy.insert("count".into(), Tag::Int(65));
        let record = Compound::from([
            ("size".into(), Tag::Int(9)),
            ("paper".into(), Tag::Byte(0)),
            (
                "slots".into(),
                Tag::compound([
                    ("0", Tag::Compound(tracked.clone())),
                    ("1", Tag::Compound(plain.clone())),
                    ("3", Tag::Compound(legacy.clone())),
                ]),
            ),
        ]);
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, record))
            .unwrap();
        let (snapshot, before) = Snapshot::capture(host, owner).unwrap();
        assert_eq!(before[&3][0], json!({"id":"minecraft:diamond","count":1}));
        let mut edited = before.clone();
        edited.get_mut(&3).unwrap()[1] = Value::Null;
        let changes = snapshot.stage(&mut validator, &before, &edited).unwrap();
        let host = &mut validator.game;
        host.transaction(|host, tx| changes.apply(host, tx))
            .unwrap();
        let saved = load_bag(host, id).unwrap().unwrap();
        assert_eq!(saved.slots[&0].to_saved_nbt(host), Some(tracked));
        assert!(!saved.slots.contains_key(&1));
        assert_eq!(saved.slots[&3].to_saved_nbt(host), Some(legacy));

        let (snapshot, before) = Snapshot::capture(host, owner).unwrap();
        assert_eq!(before, edited);
        let slots = edited.get_mut(&3).unwrap();
        slots[2] = slots[0].clone();
        slots[0] = json!({"id":"minecraft:diamond","count":2,"horizon:provenance":[715]});
        let changes = snapshot.stage(&mut validator, &before, &edited).unwrap();
        let host = &mut validator.game;
        host.transaction(|host, tx| changes.apply(host, tx))
            .unwrap();
        let saved = load_bag(host, id).unwrap().unwrap();
        assert_eq!(saved.slots[&0].count(), 2);
        assert_eq!(
            saved.slots[&0].to_saved_nbt(host),
            saved.slots[&0].to_nbt(host)
        );
        assert_eq!(saved.slots[&2].to_saved_nbt(host), Some(plain));
        let (_, public) = Snapshot::capture(host, owner).unwrap();
        assert_eq!(public[&3][0], json!({"id":"minecraft:diamond","count":2}));
    }

    #[test]
    fn addon_batch_is_rolled_back_and_saved_with_the_committed_player() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = mod_api::testing::FakeHost::new();
        let owner = 27;
        host.join(owner, 7);
        let section = pm_profile::SECTION.clone();
        let baseline = pm_profile::Profile::default().encode(owner).unwrap();
        host.transfer_profiles
            .insert((owner, section.clone()), (813, baseline.clone()));
        let (snapshot, before) = Snapshot::capture(&host, owner).unwrap();
        assert!(before.is_empty());
        let edited = Bags::from([(0, vec![Value::Null; 9]), (1, vec![Value::Null; 18])]);
        let apply = |host: &mut mod_api::testing::FakeHost, commit: bool| {
            let changes = snapshot.stage(host, &before, &edited).unwrap();
            host.transaction(|host, tx| {
                changes.apply(host, tx)?;
                assert_eq!(Snapshot::capture(host, owner).unwrap().1, edited);
                commit.then_some(()).ok_or(())
            })
        };
        assert!(apply(&mut host, false).is_err());
        assert!(Snapshot::capture(&host, owner).unwrap().1.is_empty());
        apply(&mut host, true).unwrap();
        host.attachments = mod_api::Attachments::default();
        assert_eq!(Snapshot::capture(&host, owner).unwrap().1, edited);
        assert_eq!(next_number(&mut host, owner, None), Ok(2));
        let bytes = pm_profile::capture_prepared(&host, owner, &section, 1).unwrap();
        let outgoing = pm_profile::Profile::decode(owner, &bytes).unwrap();
        assert_eq!(outgoing.backpacks[&0].len(), 9);
        assert_eq!(outgoing.backpacks[&1].len(), 18);
        host.transfer_profiles
            .insert((owner, section), (814, baseline));
        assert!(Snapshot::capture(&host, owner).unwrap().1.is_empty());
        assert!(apply(&mut host, true).is_err());
    }

    #[test]
    fn changed_generation_and_departing_owner_both_refuse_a_prepared_edit() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = mod_api::testing::FakeHost::new();
        let owner = 19;
        let snapshot = Snapshot {
            owner,
            generation: None,
            originals: BTreeMap::new(),
        };
        let after = Bags::from([(0, vec![Value::Null; 9])]);
        let prepare =
            |host: &mut dyn ServerHost| snapshot.stage(host, &Bags::new(), &after).unwrap();
        let change = prepare(&mut host);
        host.frozen_player_handovers.insert(owner, 111);
        assert!(host.transaction(|host, tx| change.apply(host, tx)).is_err());
        host.frozen_player_handovers.clear();
        let change = prepare(&mut host);
        host.transfer_profiles.insert(
            (owner, Identifier::parse("slimefun:profile").unwrap()),
            (12, Vec::new()),
        );
        assert!(host.transaction(|host, tx| change.apply(host, tx)).is_err());
        host.transfer_profiles.clear();
        assert!(
            load_bag(&mut host, BackpackId { owner, number: 0 })
                .unwrap()
                .is_none()
        );
    }
}
