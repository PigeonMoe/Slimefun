// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf, Fields, menu_ref},
    BackendMutRef, BackendRef, Hooks, Identifier, MenuClickedEvent, MenuRef, MenuSlotBacking,
    PlayerDataRefusal, StackWriteError, TransactionSeal,
    prelude::{
        ItemsHost, KeysBackend, MenusBackend, MenusServerHost, ModStateHost, ModStateServerHost,
        PlayersBackend, PlayersBackendMut, PlayersHost, PlayersServerHost,
    },
    testing::FakeHost,
};

const PRESET: &str = "PAPER_SHARED";
const FIRST: u128 = 71;
const SECOND: u128 = 72;
const WINDOW: i32 = 42;

struct SharedHost {
    game: FakeHost,
    cursor_reads: std::cell::Cell<usize>,
    menus: BTreeMap<u128, (MenuRef, Vec<MenuSlotPlace>)>,
    shown: BTreeMap<u128, Vec<Option<ItemStack>>>,
    deopped: Option<u128>,
    refuse_write: bool,
    attempts: usize,
}

impl Host for SharedHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for SharedHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl mod_api::Backend for SharedHost {}
impl mod_api::BackendMut for SharedHost {}
mod_api::impl_host_areas!(SharedHost, except(items, mod_state, players));
mod_api::impl_server_host_areas!(SharedHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(SharedHost, except(keys, menus, players));
mod_api::impl_backend_mut_areas!(SharedHost, except(players));
impl mod_api::prelude::MenusClientBackend for SharedHost {}
impl mod_api::prelude::PlayersClientBackend for SharedHost {}
impl mod_api::prelude::PlayersClientBackendMut for SharedHost {}

impl ItemsHost for SharedHost {
    fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, item: mod_api::ItemKey) -> Option<u32> {
        self.game.max_stack_size(item)
    }
    fn item_default_component(&self, item: mod_api::ItemKey, key: &str) -> Option<Tag> {
        self.game.item_default_component(item, key)
    }
}
impl KeysBackend for SharedHost {
    fn item_key_id(&self, key: mod_api::ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl ModStateHost for SharedHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for SharedHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit)
    }
}
impl PlayersHost for SharedHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for SharedHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        self.game.player_inventory_slot_empty(player, slot)
    }
    fn player_frozen_handover(&self, _: u128) -> Option<u128> {
        None
    }
}
impl PlayersBackend for SharedHost {
    fn player_permission_level(&self, player: PlayerRef) -> Option<u8> {
        Some(if self.deopped == Some(player.uuid()) {
            1
        } else {
            2
        })
    }
    fn player_inventory_slots(&self, player: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
        Some(
            self.game
                .players
                .get(player.uuid())?
                .slots
                .iter()
                .map(|(&n, stack)| (if n == -106 { 40 } else { n as u32 }, stack.clone()))
                .collect(),
        )
    }
}
impl PlayersBackendMut for SharedHost {
    fn player_set_inventory_slot(
        &mut self,
        player: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        assert!(self.game.transaction_current().is_some());
        self.attempts += 1;
        if self.refuse_write {
            return Err(PlayerDataRefusal::Stale);
        }
        let slot = if slot == 40 { -106 } else { slot as i32 };
        let slots = &mut self.game.players.get_mut(player.uuid()).unwrap().slots;
        if let Some(stack) = stack {
            slots.insert(slot, stack);
        } else {
            slots.remove(&slot);
        }
        Ok(())
    }
    fn player_back_mod_menu_slots(
        &mut self,
        player: PlayerRef,
        window: i32,
        places: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        self.menus
            .insert(player.uuid(), (menu_ref(player, window, 1), places));
        Ok(())
    }
}
impl MenusServerHost for SharedHost {
    fn open_menu(
        &mut self,
        _: u128,
        rows: u8,
        _: Text,
        _: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, StackWriteError> {
        assert_eq!(rows, 1);
        Ok(Some(WINDOW))
    }
    fn menu(&self, uuid: u128, window: i32) -> Option<MenuRef> {
        self.menus
            .get(&uuid)
            .filter(|_| window == WINDOW)
            .map(|v| v.0)
    }
    fn close_menu(&mut self, uuid: u128) {
        self.menus.remove(&uuid);
        self.shown.remove(&uuid);
    }
}
impl MenusBackend for SharedHost {
    fn menu_carried(&self, _: MenuRef) -> Option<Option<ItemStack>> {
        self.cursor_reads.set(self.cursor_reads.get() + 1);
        let id = Identifier::parse("minecraft:diamond").unwrap();
        Some(Some(ItemStack::of(self.item_key(&id).unwrap())))
    }
    fn menu_slot_count(&self, menu: MenuRef) -> Option<usize> {
        self.menus
            .values()
            .find(|v| v.0 == menu)
            .map(|v| v.1.len() + 36)
    }
    fn menu_slot_backing(&self, menu: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        let places = &self.menus.values().find(|v| v.0 == menu)?.1;
        Some(MenuSlotBacking::Place(*places.get(slot)?))
    }
    fn menu_slot(&self, menu: MenuRef, slot: usize) -> Option<Option<ItemStack>> {
        self.shown
            .get(&menu.fields().player.uuid())?
            .get(slot)
            .cloned()
    }
    fn menu_slot_gives(&self, menu: MenuRef, slot: usize) -> Option<bool> {
        self.menu_slot_backing(menu, slot)?;
        Some(slot == 8)
    }
    fn menu_slot_holds(&self, menu: MenuRef, slot: usize, _: &ItemStack) -> Option<u32> {
        self.menu_slot_backing(menu, slot)?;
        Some(if slot == 8 { 64 } else { 0 })
    }
}

fn shared_menu() -> (crate::Slimefun, SharedHost, ItemStack) {
    let plugin = crate::Slimefun::default();
    let mut host = SharedHost {
        cursor_reads: Default::default(),
        game: FakeHost::new(),
        menus: BTreeMap::new(),
        shown: BTreeMap::new(),
        deopped: None,
        refuse_write: false,
        attempts: 0,
    };
    let diamond = Identifier::parse("minecraft:diamond").unwrap();
    host.game
        .registries
        .resolve_items([diamond.clone()])
        .unwrap();
    let mut archived = ItemStack::new(host.item_key(&diamond).unwrap(), 7).unwrap();
    archived
        .set_components(Compound::from([(
            "minecraft:custom_name".into(),
            Tag::String("From Paper".into()),
        )]))
        .unwrap();
    let inventory = Inventory {
        layout: Layout {
            title: "Paper".into(),
            size: 9,
            slots: 1 << 8,
        },
        items: BTreeMap::from([(8, archived.clone())]),
    };
    host.transaction(|host, _| save(host, PRESET, &inventory))
        .unwrap();
    for uuid in [FIRST, SECOND] {
        host.game.join(uuid, uuid as u32);
        let player = host.player(uuid).unwrap();
        plugin.universal.open(&mut host, player, PRESET).unwrap();
        let mut shown = vec![None; 9];
        shown[8] = Some(archived.clone());
        host.shown.insert(uuid, shown);
    }
    (plugin, host, archived)
}

#[test]
fn universal_throw_checks_cursor_only_for_authorized_live_slots_and_player_inventory() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, archived) = shared_menu();
    let press = |host: &mut SharedHost, slot, button| {
        plugin.menu_clicked(
            host,
            &mut MenuClickedEvent {
                uuid: FIRST,
                window: WINDOW,
                slot,
                mode: 4,
                button,
            },
        );
    };
    press(&mut host, 0, 0);
    let other = host.menus[&SECOND].1[8];
    let own = std::mem::replace(&mut host.menus.get_mut(&FIRST).unwrap().1[8], other);
    press(&mut host, 8, 1);
    assert_eq!(host.cursor_reads.get(), 0);
    host.menus.get_mut(&FIRST).unwrap().1[8] = own;
    press(&mut host, 8, 0);
    press(&mut host, 9, 1);
    press(&mut host, 44, 0);
    assert_eq!(host.cursor_reads.get(), 3);
    host.deopped = Some(FIRST);
    press(&mut host, 8, 1);
    assert!(!host.menus.contains_key(&FIRST));
    assert_eq!(host.cursor_reads.get(), 3);
    assert_eq!(live_stack(&mut host, PRESET, 8), Some(archived));
}

#[test]
fn universal_swaps_share_one_live_stack_and_refuse_stale_or_unauthorized_moves() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, archived) = shared_menu();
    let click = |host: &mut SharedHost, uuid, window, slot, button| {
        plugin.menu_clicked(
            host,
            &mut MenuClickedEvent {
                uuid,
                window,
                slot,
                button,
                mode: 2,
            },
        );
    };
    click(&mut host, FIRST, WINDOW - 1, 8, 2);
    click(&mut host, FIRST, WINDOW, 0, 2);
    assert_eq!(host.attempts, 0);
    host.refuse_write = true;
    click(&mut host, FIRST, WINDOW, 8, 2);
    assert_eq!(host.attempts, 1);
    assert_eq!(live_stack(&mut host, PRESET, 8).as_ref(), Some(&archived));
    assert!(host.game.players.get(FIRST).unwrap().slots.is_empty());
    host.refuse_write = false;
    click(&mut host, FIRST, WINDOW, 8, 2);
    host.shown.get_mut(&FIRST).unwrap()[8] = None;
    click(&mut host, SECOND, WINDOW, 8, 40);
    assert_eq!(host.game.players.get(FIRST).unwrap().slots[&2], archived);
    assert!(host.game.players.get(SECOND).unwrap().slots.is_empty());
    assert!(live_stack(&mut host, PRESET, 8).is_none());

    // The second viewer has not seen the removal. Even a nonempty hotkey
    // must not deposit anything or trigger a player write on a stale view.
    let spare = ItemStack::of(archived.item());
    host.game
        .players
        .get_mut(SECOND)
        .unwrap()
        .slots
        .insert(3, spare.clone());
    let attempts = host.attempts;
    click(&mut host, SECOND, WINDOW, 8, 3);
    assert_eq!(host.attempts, attempts);
    assert_eq!(host.game.players.get(SECOND).unwrap().slots[&3], spare);
    assert!(live_stack(&mut host, PRESET, 8).is_none());

    // A decoration must also refuse a nonempty incoming stack.
    click(&mut host, FIRST, WINDOW, 0, 2);
    assert_eq!(host.game.players.get(FIRST).unwrap().slots[&2], archived);
    click(&mut host, FIRST, WINDOW, 8, 2);
    assert!(host.game.players.get(FIRST).unwrap().slots.is_empty());
    host.deopped = Some(FIRST);
    click(&mut host, FIRST, WINDOW, 8, 2);
    assert!(!host.menus.contains_key(&FIRST));
    assert_eq!(live_stack(&mut host, PRESET, 8).as_ref(), Some(&archived));
    click(&mut host, SECOND, WINDOW, 8, 40);
    assert_eq!(
        host.game.players.get(SECOND).unwrap().slots,
        BTreeMap::from([(-106, archived), (3, spare)])
    );
    assert!(live_stack(&mut host, PRESET, 8).is_none());
}
