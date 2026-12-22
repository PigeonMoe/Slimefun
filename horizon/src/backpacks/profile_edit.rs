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
    paper: BTreeMap<u32, bool>,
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
        let mut paper = BTreeMap::new();
        let mut remaining = JSON_LIMIT;
        let mut add = |id, bag: Backpack| -> Result<(), String> {
            let mut slots = vec![Value::Null; bag.size as usize];
            for (slot, stack) in bag.slots {
                slots[slot as usize] =
                    item_action::stack_value(host, &stack).ok_or("背包物品无法编码。")?;
            }
            remaining = remaining
                .checked_sub(
                    serde_json::to_vec(&slots)
                        .map_err(|_| "背包编码失败。")?
                        .len(),
                )
                .ok_or("背包超出事件容量。")?;
            paper.insert(id, bag.paper);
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
                add(id, Backpack::from_nbt(host, &record)?)?;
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
                paper,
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
            || before.keys().ne(self.paper.keys())
            || !before.keys().all(|id| after.contains_key(id))
        {
            return None;
        }
        let mut last = before.last_key_value().map(|(&id, _)| id);
        let mut records = Compound::new();
        for (&number, slots) in after {
            let size = u32::try_from(slots.len())
                .ok()
                .filter(|&size| valid_size(size))?;
            let paper = match before.get(&number) {
                Some(previous) if previous == slots => continue,
                Some(previous) if previous.len() == slots.len() => self.paper[&number],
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
                    false
                }
            };
            let mut bag = Backpack {
                size,
                slots: BTreeMap::new(),
                paper,
            };
            for (slot, value) in slots.iter().enumerate() {
                if !value.is_null() {
                    let item = item_action::validated_stack(host, value)?;
                    bag.slots.insert(slot as u32, item);
                }
            }
            let id = BackpackId {
                owner: self.owner,
                number,
            };
            let key = id.storage_key_for(self.generation);
            records.insert(key.as_str().into(), Tag::Compound(bag.to_nbt(host).ok()?));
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
    records: Compound,
}

impl Changes {
    pub(crate) fn apply(self, host: &mut dyn ServerHost, _: &Transaction) -> Result<(), ()> {
        require_unfrozen_owner(host, self.owner).map_err(|_| ())?;
        if pm_profile::committed_generation(host, self.owner).map_err(|_| ())? != self.generation {
            return Err(());
        }
        let mut data = RECORDS
            .get_existing(host, Holder::Server)
            .map_err(|_| ())?
            .unwrap_or_default();
        data.extend(self.records);
        RECORDS.set(host, Holder::Server, data).map_err(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_machine::craft_tests::CraftHost;
    use serde_json::json;

    #[test]
    fn edited_bags_require_complete_existing_sizes_valid_items_and_the_next_paper_id() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let snapshot = Snapshot {
            owner: 1,
            generation: None,
            paper: BTreeMap::from([(3, true)]),
        };
        let ender = special::ENDER_BACKPACK.stack(&host, 1).unwrap();
        let mut original = Bags::from([(3, vec![Value::Null; 9])]);
        original.get_mut(&3).unwrap()[8] = item_action::stack_value(&host, &ender).unwrap();
        let mut edited = original.clone();
        edited.get_mut(&3).unwrap()[7] = json!({"id":"minecraft:diamond","count":2});
        edited.insert(4, vec![Value::Null; 18]);
        let changes = snapshot.stage(&mut host, &original, &edited).unwrap();
        let saved = |number| {
            let key = BackpackId { owner: 1, number }.storage_key();
            let Some(Tag::Compound(data)) = changes.records.get(&key.as_str().into()) else {
                panic!()
            };
            Backpack::from_nbt(&host, data).unwrap()
        };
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
    fn changed_generation_and_departing_owner_both_refuse_a_prepared_edit() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = mod_api::testing::FakeHost::new();
        let owner = 19;
        let snapshot = Snapshot {
            owner,
            generation: None,
            paper: BTreeMap::new(),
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
