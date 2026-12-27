// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{Compound, Host, HostTransaction, ItemStack, PlayerRef, ServerHost, Tag, TaskId};

use super::{COMMON_TALISMAN, LUMP_3, Talisman, Talismans, infused, recipe};
use crate::{
    hologram_projector::colored_lore,
    items::{Kind, item},
    recipes::{CraftingRecipe, Research},
};

item!(
    ANVIL_TALISMAN,
    "emerald",
    "Talisman of the Anvil",
    "green",
    None,
    None
);
item!(
    ENDER_ANVIL_TALISMAN,
    "emerald",
    "Ender Talisman of the Anvil",
    "dark_purple",
    None,
    None
);

pub(super) const RESEARCH: Research = Research {
    id: "anvil_talisman",
    name: "Talisman of the Anvil",
    cost: 18,
};

const ANVIL: Option<Kind> = Some(Kind::Vanilla("minecraft:anvil"));
pub(crate) const CRAFTING: [CraftingRecipe; 2] = [
    recipe(
        ANVIL_TALISMAN,
        &RESEARCH,
        4,
        [
            LUMP_3,
            None,
            LUMP_3,
            ANVIL,
            Some(COMMON_TALISMAN),
            ANVIL,
            LUMP_3,
            None,
            LUMP_3,
        ],
    ),
    infused(ENDER_ANVIL_TALISMAN, ANVIL_TALISMAN, 4),
];

const TALISMAN: Talisman = Talisman {
    normal: ANVIL_TALISMAN,
    ender: ENDER_ANVIL_TALISMAN,
    research: &RESEARCH,
    chance: 100,
    message_key: "talisman.anvil",
    lore: &[],
};

pub(super) fn lore(id: &str) -> Option<Tag> {
    let mut lines = if id == ANVIL_TALISMAN.id() {
        Vec::new()
    } else if id == ENDER_ANVIL_TALISMAN.id() {
        vec![colored_lore("&7&oEnder Infused"), colored_lore("")]
    } else {
        return None;
    };
    lines.extend(
        [
            "",
            "&fEach Talisman can prevent",
            "&f1 Tool from breaking, but will then",
            "&fbe consumed",
            "",
            "&4&lWARNING:",
            "&4This Talisman does not work on",
            "&4Tools which are too powerful",
            "&4due to their complexity",
        ]
        .into_iter()
        .map(colored_lore),
    );
    Some(Tag::List(lines))
}

#[derive(Default)]
pub(crate) struct Repairs(Mutex<BTreeMap<TaskId, Repair>>);

const PENDING: &str = "slimefun:pending_anvil_repairs";

struct Repair {
    player: PlayerRef,
    key: String,
}

// Keep the item in the same player save as the paid charge, including across
// respawns. A scheduled callback is just a wake-up, never a second item copy.
fn save_repair(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    slot: u32,
    stack: &ItemStack,
) -> Result<Repair, ()> {
    let mut data = player.persistent_data(host).ok_or(())?;
    let Tag::Compound(saved) = data
        .entry("PlayerPersisted".into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return Err(());
    };
    let Tag::Compound(jobs) = saved
        .entry(PENDING.into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return Err(());
    };
    let key = (0..=jobs.len())
        .map(|n| n.to_string())
        .find(|key| !jobs.contains_key(&key.as_str().into()))
        .ok_or(())?;
    let mut repaired = stack.clone();
    repaired.set_damage(0);
    jobs.insert(
        key.as_str().into(),
        Tag::compound([
            ("slot", Tag::Int(slot as i32)),
            (
                "stack",
                Tag::Compound(repaired.to_saved_nbt(host).ok_or(())?),
            ),
        ]),
    );
    player.set_persistent_data(host, data).map_err(|_| ())?;
    Ok(Repair { player, key })
}

fn pending(data: &Compound) -> Option<&Tag> {
    let Tag::Compound(saved) = data.get(&"PlayerPersisted".into())? else {
        return None;
    };
    saved.get(&PENDING.into())
}

pub(crate) fn transfer_ready(entries: Option<&Tag>) -> Result<(), &'static str> {
    if entries.is_some_and(|saved| saved.get(PENDING).is_some()) {
        return Err("铁砧护身符正在返还装备，请留出背包空位后重试换服。");
    }
    Ok(())
}

fn deliver(host: &mut dyn ServerHost, repair: &Repair) -> Result<(), ()> {
    let player = repair.player;
    let mut data = player.persistent_data(host).ok_or(())?;
    let Some(Tag::Compound(saved)) = data.get_mut(&"PlayerPersisted".into()) else {
        return Ok(());
    };
    let Some(Tag::Compound(jobs)) = saved.get_mut(&PENDING.into()) else {
        return Ok(());
    };
    let Some(Tag::Compound(job)) = jobs.remove(&repair.key.as_str().into()) else {
        return Ok(());
    };
    let (Some(Tag::Int(slot)), Some(Tag::Compound(stack))) =
        (job.get(&"slot".into()), job.get(&"stack".into()))
    else {
        return Err(());
    };
    let slot = *slot as u32;
    let stack = ItemStack::from_saved_nbt(host, stack).ok_or(())?;
    if !matches!(slot, 0..=8 | 36..=40) || stack.count() != 1 || stack.damage() != 0 {
        return Err(());
    }
    let inventory = player.inventory_slots(host).ok_or(())?;
    // The break hook is post-decrement. Anything now in the captured slot
    // belongs to the player, even a second tool identical to the restored one.
    if let Some((_, displaced)) = inventory.iter().find(|(at, _)| *at == slot) {
        let free = (0..36)
            .find(|at| {
                !inventory.iter().any(|(taken, _)| taken == at)
                    && host.player_inventory_slot_empty(player, *at) == Some(true)
            })
            .ok_or(())?;
        player
            .set_inventory_slot(host, free, Some(displaced.clone()))
            .map_err(|_| ())?;
    } else if host.player_inventory_slot_empty(player, slot) != Some(true) {
        // An omitted item cannot be displaced. Keep the paid job for retry.
        return Err(());
    }
    player
        .set_inventory_slot(host, slot, Some(stack))
        .map_err(|_| ())?;
    if jobs.is_empty() {
        saved.remove(&PENDING.into());
    }
    player.set_persistent_data(host, data).map_err(|_| ())
}

impl Repairs {
    pub(crate) fn broke(
        &self,
        host: &mut dyn ServerHost,
        talismans: &Talismans,
        uuid: u128,
        inventory_slot: u32,
        stack: &ItemStack,
    ) {
        let Some(player) = host.player(uuid) else {
            return;
        };
        // Anvil succeeds on every Paper roll. Consumption precedes identifying the
        // target, but a supported target only pays if its next-tick job can be queued.
        let Ok((approved, pending)) = host.transaction(|host, _| -> Result<_, ()> {
            let approved = talismans
                .activate(host, player, &TALISMAN, true)
                .ok_or(())?;
            // The repair runs in the Paper listener after trigger(), including
            // when the activation itself was cancelled.
            let Some(slot) = repair_slot(host, player, inventory_slot, stack) else {
                return Ok((approved, None));
            };
            let repair = save_repair(host, player, slot, stack)?;
            let id = host.schedule_task(1, 0).map_err(|_| ())?;
            Ok((approved, Some((id, repair))))
        }) else {
            return;
        };
        if let Some((id, repair)) = pending {
            self.0.lock().unwrap().insert(id, repair);
        }
        if approved {
            talismans.notify(host, player, &TALISMAN);
        }
    }

    pub(crate) fn due(&self, host: &mut dyn ServerHost, owner: &str, id: TaskId) {
        if owner != "slimefun" {
            return;
        }
        let repair = self.0.lock().unwrap().remove(&id);
        if let Some(repair) = repair {
            self.try_return(host, repair);
        }
    }

    fn try_return(&self, host: &mut dyn ServerHost, repair: Repair) {
        let player = repair.player;
        if host.player(player.uuid()) != Some(player) {
            return;
        }
        if (crate::player_sync::blocked(host, player.uuid())
            || host.transaction(|host, _| deliver(host, &repair)).is_err())
            && let Ok(id) = host.schedule_task(20, 0)
        {
            self.0.lock().unwrap().insert(id, repair);
        }
    }

    pub(crate) fn resume(&self, host: &mut dyn ServerHost, player: PlayerRef) {
        let Some(data) = player.persistent_data(host) else {
            return;
        };
        self.0
            .lock()
            .unwrap()
            .retain(|_, repair| repair.player.uuid() != player.uuid());
        if let Some(Tag::Compound(jobs)) = pending(&data) {
            for key in jobs.keys() {
                self.try_return(
                    host,
                    Repair {
                        player,
                        key: key.to_string_lossy(),
                    },
                );
            }
        }
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

fn repair_slot(host: &dyn Host, player: PlayerRef, broken: u32, stack: &ItemStack) -> Option<u32> {
    // The captured hotbar cell was the selected hand when the wear landed.
    if broken < 9 {
        return Some(broken);
    }
    let selected = player
        .selected_slot(host)
        .filter(|slot| *slot < 9)
        .map(|slot| slot as u32);
    let inventory = player.inventory_slots(host).unwrap_or_default();
    // Paper checked the main hand, offhand, then head through feet before the
    // shrink. Supply the snapshot at its original cell for that comparison.
    selected
        .into_iter()
        .chain([40, 39, 38, 37, 36])
        .find(|slot| {
            *slot == broken
                || inventory
                    .iter()
                    .any(|(at, held)| at == slot && held == stack)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        __private::game::{BackendMutRefOf, BackendRefOf},
        BackendMutRef, BackendRef, Compound, Identifier, PlayerDataRefusal, ScheduleError, Text,
        TextFormError, TransactionSeal,
        prelude::{
            ConfigHost, ItemsHost, KeysBackend, ModStateServerHost, PlayersBackend,
            PlayersBackendMut, PlayersClientBackend, PlayersHost,
        },
        testing::{FakeHost, FakeJournal},
        wire::{Reader, Writer},
    };

    use serde_json::{Value, json};

    const PLAYER: u128 = 23;
    const TASK: TaskId = TaskId(67);
    type Inventory = BTreeMap<u32, ItemStack>;

    #[derive(Default)]
    struct AnvilHost {
        identity: FakeHost,
        slots: Inventory,
        ender: Inventory,
        journal: FakeJournal<(Inventory, Inventory, Compound)>,
        saved: Compound,
        unreadable_inventory: bool,
        hidden_slot: Option<u32>,
        refuse_save: bool,
        learned: bool,
        refuse_task: bool,
        online: bool,
        selected: usize,
        scheduled: Vec<u32>,
        actionbars: Vec<String>,
        chat: Vec<String>,
        language: Option<&'static str>,
        dimension: Option<&'static str>,
        activation_edit: Option<Option<String>>,
        activations: Vec<(Value, Value)>,
    }

    impl Host for AnvilHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for AnvilHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    mod_api::impl_host_areas!(AnvilHost, except(config, items, players));
    mod_api::impl_server_host_areas!(AnvilHost, except(mod_state, players));
    impl mod_api::prelude::PlayersServerHost for AnvilHost {
        fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
            assert_eq!(player.uuid(), PLAYER);
            (self.online && !self.unreadable_inventory).then(|| !self.slots.contains_key(&slot))
        }
        fn permission_query_read(
            &self,
            node: &mod_api::PermissionNode,
            uuid: u128,
            _: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            assert_eq!(uuid, PLAYER);
            assert_eq!(node.name, "example.anvil");
            Ok(mod_api::PermissionRead {
                value: mod_api::PermissionValue::Boolean(false),
                builtin: false,
            })
        }
    }
    mod_api::impl_backend_areas!(AnvilHost, except(keys, players));
    mod_api::impl_backend_mut_areas!(AnvilHost, except(players));
    impl mod_api::Backend for AnvilHost {}
    impl mod_api::BackendMut for AnvilHost {}
    impl PlayersClientBackend for AnvilHost {}

    impl ConfigHost for AnvilHost {
        fn dimension(&self) -> &'static str {
            "minecraft:overworld"
        }
    }

    impl ItemsHost for AnvilHost {
        fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
            self.identity.item_key(id)
        }
        fn item_default_component(
            &self,
            item: mod_api::ItemKey,
            component: &str,
        ) -> Option<mod_api::Tag> {
            self.identity.item_default_component(item, component)
        }
    }

    impl KeysBackend for AnvilHost {
        fn item_key_id(&self, key: mod_api::ItemKey) -> String {
            self.identity.item_key_id(key)
        }
    }

    impl PlayersHost for AnvilHost {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            self.online.then(|| self.identity.player(uuid)).flatten()
        }
    }

    impl PlayersBackend for AnvilHost {
        fn player_dimension(&self, _: PlayerRef) -> Option<Identifier> {
            Identifier::parse(self.dimension.unwrap_or("minecraft:overworld")).ok()
        }

        fn player_client_language(&self, _: PlayerRef) -> Option<String> {
            Some("en_us".into())
        }

        fn player_paper_persistent_value(&self, _: PlayerRef, key: &Identifier) -> Option<Tag> {
            assert_eq!(key.to_string(), "slimefun:language");
            self.language.map(|code| Tag::String(code.into()))
        }

        fn player_selected_slot(&self, _: PlayerRef) -> Option<usize> {
            Some(self.selected)
        }

        fn player_inventory_slots(&self, _: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
            (!self.unreadable_inventory).then(|| {
                self.slots
                    .clone()
                    .into_iter()
                    .filter(|(slot, _)| self.hidden_slot != Some(*slot))
                    .collect()
            })
        }

        fn player_ender_chest(&self, _: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
            Some(self.ender.clone().into_iter().collect())
        }

        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            let mut data = self.saved.clone();
            if let Tag::Compound(saved) = data
                .entry("PlayerPersisted".into())
                .or_insert_with(|| Tag::Compound(Compound::new()))
            {
                saved.insert(
                    "slimefun:anvil_talisman".into(),
                    Tag::Byte(i8::from(self.learned)),
                );
            }
            Some(data)
        }
    }

    impl PlayersBackendMut for AnvilHost {
        fn player_set_persistent_data(
            &mut self,
            player: PlayerRef,
            data: Compound,
        ) -> Result<(), PlayerDataRefusal> {
            assert_eq!(player.uuid(), PLAYER);
            if self.refuse_save {
                return Err(PlayerDataRefusal::TooDeep);
            }
            self.saved = data;
            Ok(())
        }

        fn player_set_inventory_slot(
            &mut self,
            player: PlayerRef,
            slot: u32,
            stack: Option<ItemStack>,
        ) -> Result<(), PlayerDataRefusal> {
            assert_eq!(player.uuid(), PLAYER);
            self.slots.remove(&slot);
            self.slots.extend(stack.map(|stack| (slot, stack)));
            Ok(())
        }

        fn player_set_ender_chest_slot(
            &mut self,
            player: PlayerRef,
            slot: u32,
            stack: Option<ItemStack>,
        ) -> Result<(), PlayerDataRefusal> {
            assert_eq!(player.uuid(), PLAYER);
            self.ender.remove(&slot);
            self.ender.extend(stack.map(|stack| (slot, stack)));
            Ok(())
        }

        fn player_tell(&mut self, _: PlayerRef, message: Text) -> Result<bool, TextFormError> {
            self.chat.push(message.plain());
            Ok(true)
        }

        fn player_action_bar(
            &mut self,
            _: PlayerRef,
            message: Text,
        ) -> Result<bool, TextFormError> {
            self.actionbars.push(message.plain());
            Ok(true)
        }
    }

    impl ModStateServerHost for AnvilHost {
        fn edit_mod_action(
            &mut self,
            topic: &str,
            context: &str,
            proposal: &str,
        ) -> Option<String> {
            assert_eq!(topic, "slimefun:talisman_activate");
            self.activations.push((
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposal).unwrap(),
            ));
            self.activation_edit
                .clone()
                .unwrap_or_else(|| Some(proposal.to_owned()))
        }

        fn transaction_open(&mut self) -> TransactionSeal {
            self.journal
                .open((self.slots.clone(), self.ender.clone(), self.saved.clone()))
        }

        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            if let Some(state) = self.journal.close(seal, commit) {
                (self.slots, self.ender, self.saved) = state;
            }
        }

        fn schedule_task(&mut self, delay_ticks: u32, _: u64) -> Result<TaskId, ScheduleError> {
            if self.refuse_task {
                return Err(ScheduleError::TooMany);
            }
            self.scheduled.push(delay_ticks);
            Ok(TaskId(TASK.0 + self.scheduled.len() as u64 - 1))
        }
    }

    fn fixture() -> (AnvilHost, ItemStack) {
        let mut host = AnvilHost {
            online: true,
            learned: true,
            selected: 4,
            ..Default::default()
        };
        host.identity
            .registries
            .resolve_items(
                ["minecraft:emerald", "minecraft:diamond_pickaxe"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        host.identity.join(PLAYER, 100);
        let mut snapshot = Kind::Vanilla("minecraft:diamond_pickaxe")
            .stack(&host, 1)
            .unwrap();
        snapshot
            .apply_components(&Compound::from([
                ("minecraft:damage".into(), Tag::Int(1561)),
                (
                    "minecraft:custom_name".into(),
                    Tag::String("Archived pick".into()),
                ),
                (
                    "minecraft:custom_data".into(),
                    Tag::compound([("Paper", Tag::IntArray(vec![7, -1, 2]))]),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![Tag::String("Original metadata".into())]),
                ),
                ("!minecraft:tool".into(), Tag::Compound(Compound::new())),
            ]))
            .unwrap();
        let mut wire = Writer::new();
        wire.put(&snapshot);
        let decoded = Reader::decode(wire.bytes()).unwrap();
        assert_eq!(snapshot, decoded);
        (host, decoded)
    }

    #[test]
    fn a_verified_legacy_talisman_pays_once_before_ender_storage_and_preserves_metadata() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for ender in [false, true] {
            let (mut host, snapshot) = fixture();
            let kind = if ender {
                ENDER_ANVIL_TALISMAN
            } else {
                ANVIL_TALISMAN
            };
            let mut legacy = kind
                .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
                .unwrap();
            let mut parts = legacy.components().unwrap().as_nbt().clone();
            parts.insert(
                "minecraft:custom_data".into(),
                Tag::compound([("keep", Tag::Int(12))]),
            );
            legacy.set_components(parts.clone()).unwrap();
            let mut renamed = legacy.clone();
            let mut partial = parts.clone();
            partial.remove(&"minecraft:lore".into());
            renamed.set_components(partial).unwrap();
            let mut conflict = legacy.clone();
            parts.insert(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("BATTERY"),
            );
            conflict.set_components(parts).unwrap();
            let backup = ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap();
            host.ender.insert(20, backup.clone());
            let slots = if ender {
                &mut host.ender
            } else {
                &mut host.slots
            };
            slots.insert(0, renamed.clone());
            slots.insert(1, conflict.clone());
            slots.insert(2, legacy.clone());
            let repairs = Repairs::default();
            repairs.broke(&mut host, &Talismans::default(), PLAYER, 4, &snapshot);
            let slots = if ender { &host.ender } else { &host.slots };
            assert_eq!(slots[&0], renamed);
            assert_eq!(slots[&1], conflict);
            assert_eq!(slots[&2], legacy.shrink(1).unwrap());
            assert_eq!(host.ender[&20], backup);
            assert_eq!(host.scheduled, [1]);
            repairs.due(&mut host, "slimefun", TASK);
            assert_eq!(host.slots[&4].damage(), 0);
        }
    }

    #[test]
    fn unreadable_inventory_never_spends_an_ender_charge() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, snapshot) = fixture();
        host.ender
            .insert(3, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());
        host.unreadable_inventory = true;
        Repairs::default().broke(&mut host, &Talismans::default(), PLAYER, 4, &snapshot);
        assert_eq!(host.ender[&3].count(), 2);
        assert!(host.activations.is_empty());
        assert!(host.scheduled.is_empty());
    }

    #[test]
    fn anvil_repair_never_overwrites_a_replacement_or_duplicates_it_after_a_retry() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, mut snapshot) = fixture();
        host.saved.insert("other:record".into(), Tag::Int(21));
        host.ender
            .insert(3, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());
        let repairs = Repairs::default();
        repairs.broke(&mut host, &Talismans::default(), PLAYER, 38, &snapshot);
        assert_eq!(host.ender[&3].count(), 1);
        let replacement = ANVIL_TALISMAN.stack(&host, 8).unwrap();
        host.slots.insert(38, replacement.clone());
        let charged = host.saved.clone();
        host.refuse_save = true;
        repairs.due(&mut host, "slimefun", TASK);
        assert_eq!(host.slots, Inventory::from([(38, replacement.clone())]));
        assert_eq!(host.saved, charged);
        assert_eq!(host.scheduled, [1, 20]);
        host.refuse_save = false;
        repairs.due(&mut host, "slimefun", TaskId(TASK.0 + 1));
        snapshot.set_damage(0);
        assert_eq!(
            host.slots,
            Inventory::from([(0, replacement), (38, snapshot)])
        );
        assert_eq!(host.saved.get(&"other:record".into()), Some(&Tag::Int(21)));
        host.slots.remove(&38);
        repairs.due(&mut host, "slimefun", TASK);
        repairs.due(&mut host, "slimefun", TaskId(TASK.0 + 1));
        assert!(!host.slots.contains_key(&38));
        assert_eq!(host.ender[&3].count(), 1);
    }

    #[test]
    fn anvil_waits_for_an_unlisted_offhand_item_before_delivering_once() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, mut snapshot) = fixture();
        let repairs = Repairs::default();
        host.slots
            .insert(0, ANVIL_TALISMAN.stack(&host, 2).unwrap());
        repairs.broke(&mut host, &Talismans::default(), PLAYER, 40, &snapshot);
        let pending = host.saved.clone();
        let hidden = ENDER_ANVIL_TALISMAN.stack(&host, 7).unwrap();
        host.slots.insert(40, hidden.clone());
        host.hidden_slot = Some(40);
        repairs.due(&mut host, "slimefun", TASK);
        assert_eq!(host.slots[&40], hidden);
        assert_eq!(host.saved, pending);
        assert_eq!(host.scheduled, [1, 20]);
        host.slots.remove(&40);
        repairs.due(&mut host, "slimefun", TaskId(TASK.0 + 1));
        snapshot.set_damage(0);
        assert_eq!(host.slots[&40], snapshot);
        assert_eq!(host.slots[&0].count(), 1);
        assert_eq!(host.slots.len(), 2);
        assert!(transfer_ready(host.saved.get(&"PlayerPersisted".into())).is_ok());
    }

    #[test]
    fn anvil_skips_unlisted_storage_when_relocating_an_equipped_replacement() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, mut snapshot) = fixture();
        let repairs = Repairs::default();
        host.ender
            .insert(1, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());
        repairs.broke(&mut host, &Talismans::default(), PLAYER, 38, &snapshot);
        let hidden = ENDER_ANVIL_TALISMAN.stack(&host, 7).unwrap();
        let displaced = ANVIL_TALISMAN.stack(&host, 8).unwrap();
        host.slots
            .extend([(0, hidden.clone()), (38, displaced.clone())]);
        host.hidden_slot = Some(0);
        repairs.due(&mut host, "slimefun", TASK);
        snapshot.set_damage(0);
        assert_eq!(
            host.slots,
            Inventory::from([(0, hidden), (1, displaced), (38, snapshot)])
        );
        assert_eq!(host.ender[&1].count(), 1);
        assert!(transfer_ready(host.saved.get(&"PlayerPersisted".into())).is_ok());
    }

    #[test]
    fn anvil_retries_a_full_inventory_and_delivers_both_items_once_space_opens() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, mut snapshot) = fixture();
        host.slots
            .insert(0, ANVIL_TALISMAN.stack(&host, 2).unwrap());
        let repairs = Repairs::default();
        repairs.broke(&mut host, &Talismans::default(), PLAYER, 4, &snapshot);
        let replacement = ENDER_ANVIL_TALISMAN.stack(&host, 17).unwrap();
        host.slots
            .extend((1..36).map(|slot| (slot, replacement.clone())));
        let full = host.slots.clone();
        repairs.due(&mut host, "slimefun", TASK);
        assert_eq!(host.slots, full);
        assert_eq!(host.scheduled, [1, 20]);
        host.slots.remove(&8);
        repairs.due(&mut host, "slimefun", TaskId(TASK.0 + 1));
        snapshot.set_damage(0);
        assert_eq!(host.slots[&4], snapshot);
        assert_eq!(host.slots[&8], replacement);
        assert_eq!(host.slots[&0].count(), 1);
        assert_eq!(host.slots.len(), 36);
        assert_eq!(host.actionbars.len(), 1);
    }

    #[test]
    fn simultaneous_anvil_repairs_retain_only_the_unreturned_tool_after_logout() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, mut snapshot) = fixture();
        let repairs = Repairs::default();
        let talismans = Talismans::default();
        host.ender
            .insert(3, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());
        repairs.broke(&mut host, &talismans, PLAYER, 4, &snapshot);
        repairs.broke(&mut host, &talismans, PLAYER, 40, &snapshot);
        assert!(host.ender.is_empty());
        assert_eq!(host.scheduled, [1, 1]);
        repairs.due(&mut host, "slimefun", TASK);
        host.online = false;
        repairs.due(&mut host, "slimefun", TaskId(TASK.0 + 1));
        repairs.clear();
        snapshot.set_damage(0);
        assert_eq!(host.slots, Inventory::from([(4, snapshot.clone())]));
        let Tag::Compound(saved) = &host.saved[&"PlayerPersisted".into()] else {
            panic!("missing player data");
        };
        let Tag::Compound(jobs) = &saved[&"slimefun:pending_anvil_repairs".into()] else {
            panic!("missing pending repair");
        };
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            jobs.values().next(),
            Some(&Tag::compound([
                ("slot", Tag::Int(40)),
                (
                    "stack",
                    Tag::Compound(snapshot.to_saved_nbt(&host).unwrap())
                ),
            ]))
        );
    }

    #[test]
    fn anvil_cannot_charge_for_a_repair_that_failed_to_persist() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, snapshot) = fixture();
        host.refuse_save = true;
        host.slots
            .insert(0, ANVIL_TALISMAN.stack(&host, 2).unwrap());
        Repairs::default().broke(&mut host, &Talismans::default(), PLAYER, 4, &snapshot);
        assert_eq!(host.slots[&0].count(), 2);
        assert!(host.scheduled.is_empty());
        assert!(host.actionbars.is_empty());
    }

    #[test]
    fn repair_uses_the_captured_slot_one_tick_later_and_preserves_the_snapshot() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, snapshot) = fixture();
        let ordinary = ANVIL_TALISMAN.stack(&host, 2).unwrap();
        let ender = ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap();
        host.slots.insert(0, ordinary);
        host.ender.insert(0, ender.clone());
        let talismans = Talismans::default();
        let repairs = Repairs::default();

        repairs.broke(&mut host, &talismans, PLAYER, 4, &snapshot);
        assert!(!host.slots.contains_key(&4));
        assert_eq!(host.scheduled, [1]);
        assert_eq!(host.slots[&0].count(), 1);
        assert_eq!(host.ender[&0], ender);
        assert_eq!(host.actionbars.len(), 1);

        host.selected = 2;
        host.slots.insert(4, ender.clone());
        repairs.due(&mut host, "other-mod", TASK);
        assert_eq!(host.slots[&4], ender);
        repairs.due(&mut host, "slimefun", TASK);
        let mut expected = snapshot.clone();
        expected.set_damage(0);
        assert_eq!(host.slots[&4], expected);
        assert_eq!(host.slots[&1], ender);
        assert!(!host.slots.contains_key(&2));
        assert_eq!(snapshot.damage(), 1561);

        host.slots.remove(&4);
        repairs.due(&mut host, "slimefun", TASK);
        assert!(!host.slots.contains_key(&4));
    }

    #[test]
    fn repairs_share_the_players_language_and_only_chat_has_a_prefix() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        plugin.guide.configure_languages(Some(
            &toml::from_str("language = 'en'\nauto-detect-language = true\nchat-prefix = '[SF] '")
                .unwrap(),
        ));
        for (kind, actionbar) in [(ANVIL_TALISMAN, true), (ENDER_ANVIL_TALISMAN, false)] {
            let (mut host, snapshot) = fixture();
            host.language = Some("zh-CN");
            let item = kind.stack(&host, 2).unwrap();
            if actionbar {
                host.slots.insert(0, item);
            } else {
                host.ender.insert(0, item);
            }
            plugin.talismans.configure(
                &format!("[talismans]\nuse-actionbar = {actionbar}")
                    .parse()
                    .unwrap(),
            );
            plugin
                .anvil_repairs
                .broke(&mut host, &plugin.talismans, PLAYER, 4, &snapshot);
            let expected = "你的护身符使你的工具免于损坏";
            if actionbar {
                assert_eq!(host.actionbars, [expected]);
                assert!(host.chat.is_empty());
                assert_eq!(host.slots[&0].count(), 1);
            } else {
                assert_eq!(host.chat, [format!("[SF] {expected}")]);
                assert!(host.actionbars.is_empty());
                assert_eq!(host.ender[&0].count(), 1);
            }
            assert_eq!(host.activations.len(), 1);
        }
    }

    #[test]
    fn passive_talismans_use_the_base_items_availability_in_the_players_current_world() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        crate::availability::configure(
            &r#"
                [worlds."fixture:disabled_base".items]
                ANVIL_TALISMAN = false
                ENDER_ANVIL_TALISMAN = true
                [worlds."fixture:disabled_ender".items]
                ANVIL_TALISMAN = true
                ENDER_ANVIL_TALISMAN = false
            "#
            .parse()
            .unwrap(),
        );
        let (mut host, snapshot) = fixture();
        let plugin = crate::Slimefun::default();
        host.ender
            .insert(3, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());
        let repair = |host: &mut AnvilHost| {
            plugin
                .anvil_repairs
                .broke(host, &plugin.talismans, PLAYER, 4, &snapshot);
        };
        host.dimension = Some("fixture:disabled_base");
        repair(&mut host);
        assert!(host.activations.is_empty());
        assert!(host.scheduled.is_empty());
        assert_eq!(host.ender[&3].count(), 2);
        assert_eq!(host.chat.len(), 1);
        assert!(host.actionbars.is_empty());
        host.dimension = Some("fixture:disabled_ender");
        host.learned = false;
        repair(&mut host);
        assert_eq!(host.ender[&3].count(), 2);
        assert_eq!(host.chat.len(), 2);
        assert!(host.activations.is_empty());
        host.learned = true;
        repair(&mut host);
        assert_eq!(host.ender[&3].count(), 1);
        assert_eq!(host.chat.len(), 2);
        assert_eq!(host.actionbars.len(), 1);
        assert_eq!(host.activations.len(), 1);
        assert_eq!(host.scheduled, [1]);
    }

    #[test]
    fn a_denied_base_talisman_never_fires_or_spends_the_ender_variant() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (slot, kind) in [(0, ANVIL_TALISMAN), (1, ENDER_ANVIL_TALISMAN)] {
            let (mut host, snapshot) = fixture();
            let plugin = crate::Slimefun::default();
            let item = kind.stack(&host, 2).unwrap();
            if slot == 0 {
                host.slots.insert(slot, item.clone());
            } else {
                host.ender.insert(slot, item.clone());
            }
            plugin.guide.item_permissions.configure(
                &r#"
                [item-permissions.ANVIL_TALISMAN]
                permission = "example.anvil"
            "#
                .parse()
                .unwrap(),
            );
            let repair = |host: &mut AnvilHost| {
                plugin
                    .anvil_repairs
                    .broke(host, &plugin.talismans, PLAYER, 4, &snapshot)
            };
            repair(&mut host);
            assert!(host.scheduled.is_empty());
            assert!(host.activations.is_empty());
            assert_eq!(host.chat.len(), 1);
            assert!(host.chat[0].contains("permission"));
            let held = |host: &AnvilHost| {
                if slot == 0 {
                    host.slots[&slot].clone()
                } else {
                    host.ender[&slot].clone()
                }
            };
            assert_eq!(held(&host), item);
            plugin.guide.item_permissions.configure(
                &r#"
                [item-permissions.ENDER_ANVIL_TALISMAN]
                permission = "example.ender"
            "#
                .parse()
                .unwrap(),
            );
            repair(&mut host);
            assert_eq!(host.scheduled, [1]);
            assert_eq!(host.activations.len(), 1);
            assert_eq!(held(&host).count(), 1);
        }
    }

    #[test]
    fn ender_payment_respects_research_and_rolls_back_if_scheduling_fails() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (mut host, snapshot) = fixture();
        let talismans = Talismans::default();
        let repairs = Repairs::default();
        host.slots
            .insert(36, ANVIL_TALISMAN.stack(&host, 2).unwrap());
        host.ender
            .insert(1, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());

        host.learned = false;
        repairs.broke(&mut host, &talismans, PLAYER, 38, &snapshot);
        assert!(host.scheduled.is_empty());
        assert_eq!(host.ender[&1].count(), 2);

        host.learned = true;
        host.refuse_task = true;
        repairs.broke(&mut host, &talismans, PLAYER, 38, &snapshot);
        assert!(host.scheduled.is_empty());
        assert_eq!(host.ender[&1].count(), 2);
        assert_eq!(host.actionbars.len(), 0);
        assert!(host.saved.is_empty());

        host.refuse_task = false;
        repairs.broke(&mut host, &talismans, PLAYER, 38, &snapshot);
        assert_eq!(host.scheduled, [1]);
        assert_eq!(host.slots[&36].count(), 2);
        assert_eq!(host.ender[&1].count(), 1);
        host.online = false;
        repairs.due(&mut host, "slimefun", TASK);
        assert!(!host.slots.contains_key(&38));
    }

    #[test]
    fn uses_paper_slot_order_and_ignores_non_equipped_storage_cells() {
        let (mut host, snapshot) = fixture();
        let player = host.player(PLAYER).unwrap();
        assert_eq!(repair_slot(&host, player, 2, &snapshot), Some(2));
        assert_eq!(repair_slot(&host, player, 40, &snapshot), Some(40));
        assert_eq!(repair_slot(&host, player, 38, &snapshot), Some(38));
        assert_eq!(repair_slot(&host, player, 14, &snapshot), None);
        assert_eq!(repair_slot(&host, player, 41, &snapshot), None);
        host.slots.insert(40, snapshot.clone());
        assert_eq!(repair_slot(&host, player, 38, &snapshot), Some(40));
        host.slots.insert(4, snapshot.clone());
        assert_eq!(repair_slot(&host, player, 38, &snapshot), Some(4));
    }

    #[test]
    fn recipes_produce_four_consumable_talismans_and_use_paper_researches() {
        let [normal, ender] = &CRAFTING;
        assert_eq!((normal.output.count, ender.output.count), (4, 4));
        assert_eq!(normal.research.id, "anvil_talisman");
        assert_eq!(normal.research.cost, 18);
        assert_eq!(normal.inputs[3..6], [ANVIL, Some(COMMON_TALISMAN), ANVIL]);
        assert_eq!(ender.research.id, "ender_talismans");
        assert_eq!(ender.inputs[4], Some(ANVIL_TALISMAN));
    }

    #[test]
    fn anvil_talisman_can_preserve_its_charges_or_cancel_activation_without_losing_the_repair() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (response, notices) in [
            (None, 0),
            (Some(json!({"prevent_consumption":true}).to_string()), 1),
        ] {
            let (mut host, snapshot) = fixture();
            let talismans = Talismans::default();
            let repairs = Repairs::default();
            host.ender
                .insert(1, ENDER_ANVIL_TALISMAN.stack(&host, 2).unwrap());
            host.activation_edit = Some(response);
            repairs.broke(&mut host, &talismans, PLAYER, 4, &snapshot);
            assert_eq!(host.ender[&1].count(), 2);
            assert_eq!(host.actionbars.len(), notices);
            assert_eq!(host.scheduled, [1]);
            let [(context, proposal)] = host.activations.as_slice() else {
                panic!("expected one activation");
            };
            assert_eq!(context["player"], crate::pm_profile::uuid_string(PLAYER));
            assert_eq!(context["talisman"], ENDER_ANVIL_TALISMAN.id());
            assert_eq!(context["item"]["count"], 1);
            assert_eq!(context["storage"], "ender_chest");
            assert_eq!(context["consumable"], true);
            assert_eq!(*proposal, json!({"prevent_consumption":false}));
            repairs.due(&mut host, "slimefun", TASK);
            assert_eq!(host.slots[&4].damage(), 0);
        }
    }
}
