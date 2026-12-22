// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf, Fields},
    Backend, BackendMut, BackendMutRef, BackendRef, EntityRef, ItemEntityRef, ItemTossEvent,
    LevelRef, StackWriteError, TransactionSeal,
    prelude::{
        EntitiesBackend, ItemEntitiesBackend, ItemEntitiesBackendMut, ItemsBackendMut, ItemsHost,
        KeysBackend, LevelsBackendMut, MenusServerHost, ModStateHost, ModStateServerHost,
        PlayersBackendMut, PlayersHost, PlayersServerHost,
    },
    testing::FakeHost,
};

struct MenuHost {
    game: FakeHost,
    stack: Option<ItemStack>,
    can_return: bool,
    requests: Vec<ItemEntityRef>,
    sounds: Vec<Option<u128>>,
    refuse_edit: bool,
    swap_on_open: Option<ItemStack>,
    closed: bool,
    hand: Option<Hand>,
    shown: Vec<Option<ItemStack>>,
    denied_pickup: Option<usize>,
    slot_limit: Option<(usize, u32)>,
    ignored_write: Option<u32>,
    cursor: Option<ItemStack>,
    cursor_frames: Vec<Option<ItemStack>>,
    refuse_cursor: bool,
    refuse_drop: bool,
    drops: Vec<ItemStack>,
}

impl Host for MenuHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}

impl ServerHost for MenuHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}

impl Backend for MenuHost {}
impl BackendMut for MenuHost {}
mod_api::impl_host_areas!(MenuHost, except(items, mod_state, players));
mod_api::impl_server_host_areas!(MenuHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(
    MenuHost,
    except(entities, item_entities, items, keys, menus, players)
);
mod_api::impl_backend_mut_areas!(MenuHost, except(item_entities, items, levels, players));

impl ModStateHost for MenuHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for MenuHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        // FakeHost journals the player and bag attachments, but not the menu cursor.
        self.cursor_frames.push(self.cursor.clone());
        self.game.transaction_open()
    }
    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        let before = self.cursor_frames.pop().unwrap();
        if !commit {
            self.cursor = before;
        }
        self.game.transaction_close(seal, commit)
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
}
impl MenusServerHost for MenuHost {
    fn menu(&self, uuid: u128, window: i32) -> Option<mod_api::MenuRef> {
        self.hand?;
        let player = self.game.player(uuid)?;
        (!self.closed && window == 42)
            .then(|| mod_api::__private::game::menu_ref(player, window, 1))
    }
    fn menu_set_items(
        &mut self,
        uuid: u128,
        window: i32,
        items: Vec<Option<ItemStack>>,
    ) -> Result<(), mod_api::MenuItemsRefusal> {
        assert!(self.menu(uuid, window).is_some());
        assert!(self.game.transaction_current().is_none());
        self.shown = items;
        Ok(())
    }
    fn open_menu(
        &mut self,
        uuid: u128,
        _: u8,
        _: Text,
        _: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, StackWriteError> {
        if let Some(other) = self.swap_on_open.take() {
            self.game
                .players
                .get_mut(uuid)
                .unwrap()
                .slots
                .insert(0, other);
        }
        Ok(Some(42))
    }
    fn close_menu(&mut self, _: u128) {
        self.closed = true;
    }
}
impl KeysBackend for MenuHost {
    fn item_key_id(&self, key: mod_api::ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl mod_api::prelude::ItemsBackend for MenuHost {
    fn item_container_slots(&self, _: &ItemStack) -> Option<Vec<Option<ItemStack>>> {
        None
    }
    fn item_bundle_slots(&self, _: &ItemStack) -> Option<Vec<Option<ItemStack>>> {
        None
    }
}
impl ItemsBackendMut for MenuHost {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        if let ItemPlace::PlayerCursor { menu } = place {
            return menu.carried(self)?;
        }
        self.game.game_stack(place)
    }
    // Match the server's creative hand: it supplies an item without losing it
    // and a different inserted resource goes into inventory, never the hand.
    fn game_extract(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        count: u32,
        tx: &Transaction,
    ) -> Result<u32, StackWriteError> {
        if let ItemPlace::PlayerSlot { slot, .. } = place {
            if self.ignored_write == Some(*slot as u32) {
                return Ok(0);
            }
            return self.game.game_extract(place, resource, count, tx);
        }
        if let ItemPlace::PlayerCursor { menu } = place {
            assert!(self.game.transaction_depth(tx).is_some());
            let Some(Some(held)) = menu.carried(self) else {
                return Ok(0);
            };
            if !resource.matches(&held) {
                return Ok(0);
            }
            let moved = held.count().min(count);
            self.cursor = resource.to_stack(held.count() - moved);
            return Ok(moved);
        }
        Ok(self
            .game_stack(place)
            .filter(|held| resource.matches(held))
            .map_or(0, |held| held.count().min(count)))
    }
    fn game_insert(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        count: u32,
        tx: &Transaction,
    ) -> Result<u32, StackWriteError> {
        if let ItemPlace::PlayerCursor { menu } = place {
            assert!(self.game.transaction_depth(tx).is_some());
            if self.menu(menu.fields().player.uuid(), 42) != Some(*menu) {
                return Ok(0);
            }
            if self
                .cursor
                .as_ref()
                .is_some_and(|held| !resource.matches(held))
            {
                return Ok(0);
            }
            let have = self.cursor.as_ref().map_or(0, ItemStack::count);
            let max = ComponentId::new("minecraft:max_stack_size").unwrap();
            let limit = match resource.value(self, &max) {
                Some(Tag::Int(n)) => n,
                Some(Tag::Short(n)) => i32::from(n),
                None => 1,
                _ => return Ok(0),
            };
            // Don't let an oversized offer silently spill into another slot.
            assert!(have + count <= limit as u32);
            // A short write can still change the cursor before the root aborts.
            let moved = if self.refuse_cursor { count / 2 } else { count };
            self.cursor = resource.to_stack(have + moved);
            return Ok(moved);
        }
        if matches!(place, ItemPlace::PlayerSlot { .. }) {
            return self.game.game_insert(place, resource, count, tx);
        }
        let ItemPlace::PlayerHand { player, .. } = place else {
            return Ok(0);
        };
        self.game
            .players
            .get_mut(*player)
            .unwrap()
            .given
            .push(resource.to_stack(1).unwrap());
        Ok(count)
    }
    fn game_edit(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        tx: &Transaction,
    ) -> Result<bool, StackWriteError> {
        if self.refuse_edit {
            return Ok(false);
        }
        self.game.game_edit(place, resource, tx)
    }
}

impl PlayersHost for MenuHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for MenuHost {
    fn player_frozen_handover(&self, owner: u128) -> Option<u128> {
        self.game.player_frozen_handover(owner)
    }
    fn player_transfer_profile_generation(
        &self,
        owner: u128,
        id: &Identifier,
    ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
        self.game.player_transfer_profile_generation(owner, id)
    }
}
impl ItemsHost for MenuHost {
    fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, key: mod_api::ItemKey) -> Option<u32> {
        self.game.max_stack_size(key)
    }
    fn item_default_component(&self, key: mod_api::ItemKey, component: &str) -> Option<Tag> {
        self.game.item_default_component(key, component)
    }
}
impl mod_api::prelude::MenusClientBackend for MenuHost {}
impl mod_api::prelude::MenusBackend for MenuHost {
    fn menu_carried(&self, menu: mod_api::MenuRef) -> Option<Option<ItemStack>> {
        (self.menu(menu.fields().player.uuid(), 42) == Some(menu)).then(|| self.cursor.clone())
    }
    fn menu_slot_gives(&self, _: mod_api::MenuRef, slot: usize) -> Option<bool> {
        Some(slot < self.shown.len() + 36 && self.denied_pickup != Some(slot))
    }
    fn menu_slot_holds(&self, _: mod_api::MenuRef, slot: usize, _: &ItemStack) -> Option<u32> {
        (slot < self.shown.len() + 36).then(|| {
            self.slot_limit
                .filter(|(restricted, _)| *restricted == slot)
                .map_or(64, |(_, limit)| limit)
        })
    }
    fn menu_slot(&self, menu: mod_api::MenuRef, slot: usize) -> Option<Option<ItemStack>> {
        if let Some(stack) = self.shown.get(slot) {
            return Some(stack.clone());
        }
        let mod_api::MenuSlotBacking::Player(index) = self.menu_slot_backing(menu, slot)? else {
            return None;
        };
        let player = self.game.players.get(menu.fields().player.uuid())?;
        Some(player.slots.get(&(index as i32)).cloned())
    }
    fn menu_slot_count(&self, _: mod_api::MenuRef) -> Option<usize> {
        Some(self.shown.len() + 36)
    }
    fn menu_slot_backing(
        &self,
        _: mod_api::MenuRef,
        slot: usize,
    ) -> Option<mod_api::MenuSlotBacking> {
        Some(match slot.checked_sub(self.shown.len()) {
            None => mod_api::MenuSlotBacking::Place(MenuSlotPlace::HeldItem {
                hand: self.hand?,
                slot,
            }),
            Some(n @ 0..=26) => mod_api::MenuSlotBacking::Player(n + 9),
            Some(n @ 27..=35) => mod_api::MenuSlotBacking::Player(n - 27),
            _ => return None,
        })
    }
}
impl mod_api::prelude::PlayersClientBackend for MenuHost {}
impl mod_api::prelude::PlayersBackend for MenuHost {
    fn player_game_mode(&self, player: PlayerRef) -> Option<mod_api::GameMode> {
        Some(if self.game.players.get(player.uuid())?.creative {
            mod_api::GameMode::Creative
        } else {
            mod_api::GameMode::Survival
        })
    }
    fn player_selected_slot(&self, player: PlayerRef) -> Option<usize> {
        Some(self.game.players.get(player.uuid())?.selected_slot)
    }
    fn player_inventory_slots(&self, player: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
        Some(
            self.game
                .players
                .get(player.uuid())?
                .slots
                .iter()
                .map(|(&slot, value)| (if slot == -106 { 40 } else { slot as u32 }, value.clone()))
                .collect(),
        )
    }
}
impl EntitiesBackend for MenuHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
    fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
        Some([1.5, 64.0, 2.5])
    }
}
impl ItemEntitiesBackend for MenuHost {
    fn item_entity_stack(&self, _: ItemEntityRef) -> Option<ItemStack> {
        self.stack.clone()
    }
}
impl ItemEntitiesBackendMut for MenuHost {
    fn item_entity_return_on_cancel(&mut self, item: ItemEntityRef) -> bool {
        self.requests.push(item);
        self.can_return
    }
}
impl LevelsBackendMut for MenuHost {
    fn level_play_sound(
        &mut self,
        level: LevelRef,
        sound: &str,
        at: [f64; 3],
        source: SoundSource,
        volume: f32,
        pitch: f32,
    ) -> bool {
        assert_eq!(level, self.game.level.level());
        assert_eq!(at, [1.5, 64.0, 2.5]);
        assert_eq!(sound, "minecraft:entity.horse.armor");
        assert_eq!((source, volume, pitch), (SoundSource::Players, 1.0, 1.0));
        self.sounds.push(None);
        true
    }
}
impl PlayersBackendMut for MenuHost {
    fn player_drop_stack(
        &mut self,
        _: PlayerRef,
        stack: ItemStack,
        thrown_by_player: bool,
    ) -> Result<Option<ItemStack>, StackWriteError> {
        assert!(self.game.transaction_current().is_some());
        assert!(thrown_by_player);
        if self.refuse_drop {
            return Ok(Some(stack));
        }
        self.drops.push(stack);
        Ok(None)
    }
    fn player_set_inventory_slot(
        &mut self,
        player: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), mod_api::PlayerDataRefusal> {
        assert!(self.game.transaction_current().is_some());
        assert!(matches!(slot, 0..=35 | 40));
        if self.ignored_write != Some(slot) {
            let index = if slot == 40 { -106 } else { slot as i32 };
            let slots = &mut self.game.players.get_mut(player.uuid()).unwrap().slots;
            if let Some(stack) = stack {
                slots.insert(index, stack);
            } else {
                slots.remove(&index);
            }
        }
        Ok(())
    }
    fn player_back_mod_menu_slots(
        &mut self,
        _: PlayerRef,
        _: i32,
        _: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        Ok(())
    }
    fn player_tell(&mut self, _: PlayerRef, _: Text) -> Result<bool, mod_api::TextFormError> {
        Ok(true)
    }
    fn player_play_sound(
        &mut self,
        player: PlayerRef,
        sound: &str,
        source: SoundSource,
        volume: f32,
        pitch: f32,
    ) -> bool {
        assert_eq!(sound, "minecraft:entity.horse.armor");
        assert_eq!((source, volume, pitch), (SoundSource::Players, 1.0, 1.0));
        self.sounds.push(Some(player.uuid()));
        true
    }
}

fn toss_fixture(uuid: u128, kind: Kind) -> (MenuHost, PlayerRef, ItemTossEvent) {
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:player_head",
                "minecraft:shulker_box",
                "minecraft:stone",
                "minecraft:diamond",
                "minecraft:potion",
            ]
            .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    game.join(uuid, 12);
    let player = game.player(uuid).unwrap();
    let host = MenuHost {
        stack: Some(kind.stack(&game, 1).unwrap()),
        game,
        can_return: true,
        requests: Vec::new(),
        sounds: Vec::new(),
        refuse_edit: false,
        swap_on_open: None,
        closed: false,
        hand: None,
        shown: Vec::new(),
        denied_pickup: None,
        slot_limit: None,
        ignored_write: None,
        cursor: None,
        cursor_frames: Vec::new(),
        refuse_cursor: false,
        refuse_drop: false,
        drops: Vec::new(),
    };
    let toss = ItemTossEvent {
        player: uuid,
        item: ItemEntityRef::new(EntityRef::new(host.game.level.level().epoch(), 99)),
        cancelled: false,
    };
    (host, player, toss)
}

fn swap_view(kind: Kind, hand: Hand, size: u32) -> (MenuHost, BackpackId) {
    let owner = 0x5a71_25ba_0024;
    let (mut host, player, _) = toss_fixture(owner, kind);
    let id = BackpackId { owner, number: 6 };
    let mut held = kind.stack(&host.game, 1).unwrap();
    assign_item_id(&mut held, id).unwrap();
    let p = host.game.players.get_mut(owner).unwrap();
    p.selected_slot = 3;
    p.creative = true;
    p.slots
        .insert(if hand == Hand::Main { 3 } else { -106 }, held);
    let saved = Backpack {
        size,
        slots: BTreeMap::from([(
            size - 1,
            Kind::Vanilla("minecraft:stone").stack(&host, 11).unwrap(),
        )]),
        paper: true,
    }
    .to_nbt(&host)
    .unwrap();
    host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, saved))
        .unwrap();
    host.hand = Some(hand);
    host.shown = vec![None; size as usize];
    host.shown[size as usize - 1] = Kind::Vanilla("minecraft:stone").stack(&host, 11);
    BackpackMenus.opened(
        &mut host,
        player,
        OpenBackpack {
            id,
            window: 42,
            generation: None,
        },
    );
    (host, id)
}

struct BackpackParts;

#[mod_api::__subscriptions]
impl mod_api::Hooks for BackpackParts {
    fn register(&self, registrar: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        super::register(registrar);
    }
}

// Exercise the same ITEM_ITEMS provider that HeldItem::resolves, stack and
// extract use on the server, rather than making the menu mirror the storage.
fn with_backpack_parts(test: impl FnOnce()) {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    mod_api::__private::part_tests::install_parts_fixture(&[mod_api::ModEntry::new(
        "backpack_fixture",
        Box::new(BackpackParts),
    )])
    .unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    test();
}

fn throw_key(host: &mut MenuHost, id: BackpackId, slot: i32, button: i32) {
    menu_key(host, id, slot, 4, button);
}

fn menu_key(host: &mut MenuHost, id: BackpackId, slot: i32, mode: i32, button: i32) {
    assert!(BackpackMenus.clicked(
        host,
        &mod_api::MenuClickedEvent {
            uuid: id.owner,
            window: 42,
            slot,
            button,
            mode,
        }
    ));
}

#[test]
fn backpack_double_click_collects_partial_stacks_first_in_both_directions() {
    with_backpack_parts(|| {
        // Raw slots 0 and 44 are full. 1 and 8 are in the backpack, 9 and 43
        // in the player's inventory. A differently named stone is never swept.
        for (button, initial, expected) in [
            (0, 56, [64, 0, 7, 6, 5, 64]),
            (1, 56, [64, 4, 11, 3, 0, 64]),
            (0, 37, [63, 0, 0, 0, 0, 64]),
            (1, 37, [64, 0, 0, 0, 0, 63]),
        ] {
            let (mut host, id) = swap_view(RESTORED_BACKPACK, Hand::Main, 9);
            let stone = ItemResource::of(host.shown[8].as_ref().unwrap());
            let mut named = stone.to_stack(3).unwrap();
            named
                .set_components(Compound::from([(
                    "minecraft:custom_name".into(),
                    Tag::String("Different".into()),
                )]))
                .unwrap();
            let mut bag = load_bag(&mut host, id).unwrap().unwrap();
            for (slot, count) in [(0, 64), (1, 4)] {
                host.shown[slot] = stone.to_stack(count);
                bag.slots
                    .insert(slot as u32, stone.to_stack(count).unwrap());
            }
            let data = bag.to_nbt(&host).unwrap();
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, data))
                .unwrap();
            let player = host.game.players.get_mut(id.owner).unwrap();
            player.creative = button == 1;
            player.slots.extend([
                (9, stone.to_stack(6).unwrap()),
                (10, named.clone()),
                (7, stone.to_stack(5).unwrap()),
                (8, stone.to_stack(64).unwrap()),
            ]);
            let locked = player.slots[&3].clone();
            host.cursor = stone.to_stack(initial);
            // Double-click an empty slot in either pane, as after the first pickup.
            menu_key(&mut host, id, if button == 0 { 2 } else { 11 }, 6, button);
            assert_eq!(host.cursor, stone.to_stack(64));
            let bag = load_bag(&mut host, id).unwrap().unwrap();
            assert!(bag.paper);
            for (slot, count) in [0, 1, 8].into_iter().zip(&expected[..3]) {
                let stack = stone.to_stack(*count);
                assert_eq!(bag.slots.get(&(slot as u32)), stack.as_ref());
                assert_eq!(host.shown[slot], stack);
            }
            let player = host.game.players.get(id.owner).unwrap();
            for (slot, count) in [9, 7, 8].into_iter().zip(&expected[3..]) {
                assert_eq!(player.slots.get(&slot), stone.to_stack(*count).as_ref());
            }
            assert_eq!(player.slots[&10], named);
            assert_eq!(player.slots[&3], locked);
            assert!(player.given.is_empty() && host.drops.is_empty());
            BackpackMenus.logout(id.owner);
        }
    });
}

#[test]
fn backpack_double_click_refusals_leave_cursor_bag_and_inventory_unchanged() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
        let stone = ItemResource::of(host.shown[8].as_ref().unwrap());
        let player = host.game.players.get_mut(id.owner).unwrap();
        player.slots.insert(9, stone.to_stack(7).unwrap());
        let before = player.slots.clone();
        let bag = load_bag(&mut host, id).unwrap().unwrap();
        let mirror = host.shown.clone();
        host.cursor = stone.to_stack(3);
        let unchanged = |host: &mut MenuHost| {
            assert_eq!(host.cursor, stone.to_stack(3));
            assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
            assert_eq!(load_bag(host, id).unwrap().unwrap(), bag);
            assert_eq!(host.shown, mirror);
            assert!(host.cursor_frames.is_empty());
        };
        for (slot, button) in [(8, 0), (9, 1), (39, 0), (45, 1), (-999, 0), (0, 2)] {
            menu_key(&mut host, id, slot, 6, button);
            unchanged(&mut host);
        }
        host.game.frozen_player_handovers.insert(id.owner, 9);
        menu_key(&mut host, id, 0, 6, 0);
        host.game.frozen_player_handovers.clear();
        unchanged(&mut host);
        // The backpack is debited before the lower inventory refuses a write.
        // Both sources and a partially written cursor must roll back together.
        host.ignored_write = Some(9);
        menu_key(&mut host, id, 0, 6, 0);
        host.ignored_write = None;
        unchanged(&mut host);
        host.refuse_cursor = true;
        menu_key(&mut host, id, 0, 6, 1);
        host.refuse_cursor = false;
        unchanged(&mut host);
        // A second copy on the cursor must never pull the open bag into it.
        host.cursor = Some(before[&3].clone());
        menu_key(&mut host, id, 0, 6, 1);
        assert_eq!(host.cursor.as_ref(), Some(&before[&3]));
        assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
        host.cursor = stone.to_stack(3);
        menu_key(&mut host, id, 0, 6, 0);
        assert_eq!(host.cursor, stone.to_stack(21));
        assert!(
            !host
                .game
                .players
                .get(id.owner)
                .unwrap()
                .slots
                .contains_key(&9)
        );
        assert!(host.shown[8].is_none());
        assert!(load_bag(&mut host, id).unwrap().unwrap().slots.is_empty());
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn backpack_middle_click_clones_only_real_allowed_stacks_onto_an_empty_creative_cursor() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
        let stone = ItemResource::of(host.shown[8].as_ref().unwrap());
        let mut sample = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
        sample
            .set_components(Compound::from([
                ("minecraft:custom_name".into(), Tag::String("Sample".into())),
                ("minecraft:max_stack_size".into(), Tag::Int(16)),
            ]))
            .unwrap();
        let player = host.game.players.get_mut(id.owner).unwrap();
        player.slots.insert(9, sample.clone());
        let before = player.slots.clone();
        let bag = load_bag(&mut host, id).unwrap().unwrap();
        host.game.players.get_mut(id.owner).unwrap().creative = false;
        menu_key(&mut host, id, 8, 3, 2);
        assert!(host.cursor.is_none());
        host.game.players.get_mut(id.owner).unwrap().creative = true;
        for (slot, button) in [(39, 2), (0, 2), (8, 1)] {
            menu_key(&mut host, id, slot, 3, button);
            assert!(host.cursor.is_none());
        }
        menu_key(&mut host, id, 8, 3, 2);
        assert_eq!(host.cursor, stone.to_stack(64));
        menu_key(&mut host, id, 9, 3, 2);
        assert_eq!(host.cursor, stone.to_stack(64));
        host.cursor = None;
        menu_key(&mut host, id, 9, 3, 2);
        assert_eq!(host.cursor, ItemResource::of(&sample).to_stack(16));
        assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
        for (name, value, maximum) in [
            ("minecraft:max_stack_size", Tag::Short(16), 16),
            (
                "!minecraft:max_stack_size",
                Tag::Compound(Compound::new()),
                1,
            ),
        ] {
            let mut single = stone.to_stack(1).unwrap();
            single
                .set_components(Compound::from([(name.into(), value)]))
                .unwrap();
            host.game
                .players
                .get_mut(id.owner)
                .unwrap()
                .slots
                .insert(9, single.clone());
            host.cursor = None;
            menu_key(&mut host, id, 9, 3, 2);
            assert_eq!(host.cursor, ItemResource::of(&single).to_stack(maximum));
            assert_eq!(host.game.players.get(id.owner).unwrap().slots[&9], single);
        }
        assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), bag);
        assert_eq!(host.shown[8], stone.to_stack(11));
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn cooler_middle_click_rejects_non_juice_in_both_panes() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(COOLER, Hand::Off, 27);
        host.game.registries.item_component(
            "minecraft:potion",
            "minecraft:max_stack_size",
            Tag::Int(1),
        );
        let juice = crate::items::GOLDEN_APPLE_JUICE.stack(&host, 1).unwrap();
        let water = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
        let player = host.game.players.get_mut(id.owner).unwrap();
        player.slots.extend([(9, water), (10, juice.clone())]);
        let before = player.slots.clone();
        let bag = load_bag(&mut host, id).unwrap().unwrap();
        // The legacy cooler has stone in its final slot. An ordinary
        // potion in the player inventory also fails BackpackListener.isAllowed.
        for slot in [26, 27] {
            menu_key(&mut host, id, slot, 3, 2);
            assert!(host.cursor.is_none());
        }
        menu_key(&mut host, id, 28, 3, 2);
        assert_eq!(host.cursor, Some(juice));
        assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
        assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), bag);
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn held_backpack_provider_follows_selected_slots_and_expires_when_switching_away() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
        let player = host.player(id.owner).unwrap();
        let slot = |slot| ItemPlace::PlayerSlot {
            player: id.owner,
            slot,
        };
        let held = MenuSlotPlace::HeldItem {
            hand: Hand::Main,
            slot: 8,
        };
        assert!(held.resolves(&mut host, player));
        let old = BackpackInventory::held(&mut host, &slot(3)).unwrap();
        let bag = slot(3).stack(&mut host).unwrap();
        host.game.players.get_mut(id.owner).unwrap().slots.extend([
            (5, bag.clone()),
            (9, bag.clone()),
            (-106, bag),
        ]);
        assert!(BackpackInventory::held(&mut host, &slot(5)).is_none());
        assert!(BackpackInventory::held(&mut host, &slot(9)).is_none());
        host.game.players.get_mut(id.owner).unwrap().selected_slot = 5;
        assert!(old.read(&mut host).is_none());
        assert!(BackpackInventory::held(&mut host, &slot(5)).is_some());
        let off = MenuSlotPlace::HeldItem {
            hand: Hand::Off,
            slot: 8,
        };
        assert!(off.resolves(&mut host, player));
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn backpack_throw_keys_extract_exact_counts_and_rollback_refused_drops() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(RESTORED_BACKPACK, Hand::Main, 9);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 11).unwrap();
        let diamond = Kind::Vanilla("minecraft:diamond").stack(&host, 4).unwrap();
        let box_item = Kind::Vanilla("minecraft:shulker_box")
            .stack(&host, 1)
            .unwrap();
        let nested = SMALL_BACKPACK.stack(&host, 1).unwrap();
        host.game.players.get_mut(id.owner).unwrap().slots.extend([
            (9, diamond.clone()),
            (10, box_item),
            (8, nested),
        ]);
        let before = host.game.players.get(id.owner).unwrap().slots.clone();
        let saved = load_bag(&mut host, id).unwrap().unwrap();
        for (slot, button) in [(39, 1), (10, 0), (44, 1), (8, 2), (-999, 0), (45, 0)] {
            throw_key(&mut host, id, slot, button);
        }
        host.cursor = Some(diamond.clone());
        throw_key(&mut host, id, 8, 1);
        host.cursor = None;
        host.game.frozen_player_handovers.insert(id.owner, 9);
        throw_key(&mut host, id, 9, 1);
        host.game.frozen_player_handovers.clear();
        VIEWERS
            .lock()
            .unwrap()
            .get_mut(&id.owner)
            .unwrap()
            .generation = Some(7);
        throw_key(&mut host, id, 9, 0);
        VIEWERS
            .lock()
            .unwrap()
            .get_mut(&id.owner)
            .unwrap()
            .generation = None;
        host.game.players.get_mut(id.owner).unwrap().selected_slot = 1;
        throw_key(&mut host, id, 9, 1);
        host.game.players.get_mut(id.owner).unwrap().selected_slot = 3;
        host.refuse_drop = true;
        throw_key(&mut host, id, 8, 0);
        throw_key(&mut host, id, 9, 1);
        host.refuse_drop = false;
        assert!(host.drops.is_empty());
        assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
        assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), saved);
        assert_eq!(host.shown[8].as_ref(), Some(&stone));

        throw_key(&mut host, id, 8, 0);
        let rest = stone.clone().shrink(1).unwrap();
        assert_eq!(host.shown[8].as_ref(), Some(&rest));
        let bag = load_bag(&mut host, id).unwrap().unwrap();
        assert!(bag.paper);
        assert_eq!(bag.slots[&8], rest);
        throw_key(&mut host, id, 8, 1);
        assert!(host.shown[8].is_none());
        assert!(load_bag(&mut host, id).unwrap().unwrap().slots.is_empty());
        throw_key(&mut host, id, 9, 1);
        let player = host.game.players.get(id.owner).unwrap();
        assert_eq!(player.slots[&3], before[&3]);
        assert!(!player.slots.contains_key(&9));
        assert!(player.given.is_empty());
        assert_eq!(host.drops, [stone.shrink(10).unwrap(), rest, diamond]);
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn cooler_throw_keys_require_juice_in_both_rows_but_swap_still_removes_legacy_items() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(COOLER, Hand::Off, 27);
        let juice = crate::items::GOLDEN_APPLE_JUICE.stack(&host, 1).unwrap();
        let water = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
        let player = host.game.players.get_mut(id.owner).unwrap();
        player.creative = false;
        player
            .slots
            .extend([(9, water), (3, juice.clone()), (8, juice.clone())]);
        let before = player.slots.clone();
        throw_key(&mut host, id, 26, 1);
        throw_key(&mut host, id, 27, 0);
        assert!(host.drops.is_empty());
        assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
        assert!(BackpackMenus.clicked(
            &mut host,
            &mod_api::MenuClickedEvent {
                uuid: id.owner,
                window: 42,
                slot: 26,
                button: 3,
                mode: 2,
            }
        ));
        assert_eq!(host.shown[26].as_ref(), Some(&juice));
        throw_key(&mut host, id, 26, 0);
        throw_key(&mut host, id, 62, 1);
        assert_eq!(host.drops, [juice.clone(), juice]);
        assert!(host.shown[26].is_none());
        assert!(load_bag(&mut host, id).unwrap().unwrap().slots.is_empty());
        let player = host.game.players.get(id.owner).unwrap();
        assert_eq!(player.slots[&-106], before[&-106]);
        assert_eq!(player.slots[&9], before[&9]);
        assert_eq!(player.slots[&3].count(), 11);
        assert!(!player.slots.contains_key(&8));
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn backpack_offhand_swap_respects_pickup_veto_and_the_whole_incoming_stack_limit() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
        let diamonds = Kind::Vanilla("minecraft:diamond").stack(&host, 4).unwrap();
        let player = host.game.players.get_mut(id.owner).unwrap();
        player.creative = false;
        player.slots.insert(-106, diamonds.clone());
        let before = player.slots.clone();
        let saved = load_bag(&mut host, id).unwrap().unwrap();
        for (veto, limit) in [(Some(8), 64), (None, 3)] {
            host.denied_pickup = veto;
            host.slot_limit = Some((8, limit));
            menu_key(&mut host, id, 8, 2, 40);
            assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
            assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), saved);
            assert_eq!(host.shown[8].as_ref(), saved.slots.get(&8));
        }
        host.slot_limit = Some((8, 4));
        menu_key(&mut host, id, 8, 2, 40);
        assert_eq!(
            host.game.players.get(id.owner).unwrap().slots[&-106],
            saved.slots[&8]
        );
        assert_eq!(host.shown[8].as_ref(), Some(&diamonds));
        assert_eq!(
            load_bag(&mut host, id).unwrap().unwrap().slots[&8],
            diamonds
        );
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn cooler_number_key_refreshes_replaced_then_consumed_drinks_before_retrying() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(COOLER, Hand::Off, 27);
        let juice = crate::items::GOLDEN_APPLE_JUICE.stack(&host, 1).unwrap();
        let eggnog = crate::items::CHRISTMAS_EGG_NOG.stack(&host, 1).unwrap();
        let player = host.game.players.get_mut(id.owner).unwrap();
        player.creative = false;
        player.slots.insert(4, juice.clone());
        let before = player.slots.clone();
        let mut saved = load_bag(&mut host, id).unwrap().unwrap();
        // A listener replaced an old Paper item, then auto-feeding consumed
        // the drink. The menu mirror is one update behind in both cases.
        for live in [Some(eggnog), None] {
            saved.slots = live.clone().map(|item| (26, item)).into_iter().collect();
            let record = saved.to_nbt(&host).unwrap();
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, record))
                .unwrap();
            menu_key(&mut host, id, 26, 2, 4);
            assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
            assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), saved);
            assert_eq!(host.shown[26], live);
            assert!(host.cursor_frames.is_empty());
        }
        menu_key(&mut host, id, 26, 2, 4);
        assert!(
            !host
                .game
                .players
                .get(id.owner)
                .unwrap()
                .slots
                .contains_key(&4)
        );
        assert_eq!(host.shown[26].as_ref(), Some(&juice));
        assert_eq!(load_bag(&mut host, id).unwrap().unwrap().slots[&26], juice);
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn backpack_swap_keys_use_real_slots_and_rollback_refused_writes() {
    use mod_api::Hooks;

    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let (mut host, id) = swap_view(RESTORED_BACKPACK, Hand::Main, 9);
    let player_slots = |host: &MenuHost| host.game.players.get(id.owner).unwrap().slots.clone();
    let click = |host: &mut MenuHost, slot, button| {
        plugin.menu_clicked(
            host,
            &mut mod_api::MenuClickedEvent {
                uuid: id.owner,
                window: 42,
                slot,
                button,
                mode: 2,
            },
        );
    };
    let mut diamonds = Kind::Vanilla("minecraft:diamond").stack(&host, 4).unwrap();
    diamonds
        .set_components(Compound::from([(
            "minecraft:custom_name".into(),
            Tag::String("Test".into()),
        )]))
        .unwrap();
    let stone = Kind::Vanilla("minecraft:stone").stack(&host, 11).unwrap();
    let shulker = Kind::Vanilla("minecraft:shulker_box")
        .stack(&host, 1)
        .unwrap();
    let nested = SMALL_BACKPACK.stack(&host, 1).unwrap();
    host.game.players.get_mut(id.owner).unwrap().slots.extend([
        (8, diamonds.clone()),
        (2, shulker),
        (-106, nested),
    ]);
    let copy = player_slots(&host)[&3].clone();
    host.game
        .players
        .get_mut(id.owner)
        .unwrap()
        .slots
        .insert(10, copy);
    let before = player_slots(&host);
    let bag = load_bag(&mut host, id).unwrap().unwrap();
    for (slot, button) in [
        (8, 2),
        (8, 40),
        (8, 3),
        (39, 40),
        (10, 40),
        (9, 3),
        (-999, 8),
        (45, 8),
        (8, 9),
    ] {
        click(&mut host, slot, button);
        assert_eq!(player_slots(&host), before);
        assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), bag);
    }
    host.ignored_write = Some(8);
    click(&mut host, 8, 8);
    assert_eq!(player_slots(&host), before);
    assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), bag);
    host.ignored_write = None;
    click(&mut host, 8, 8);
    assert_eq!(player_slots(&host)[&8], stone);
    assert_eq!(host.shown[8].as_ref(), Some(&diamonds));
    let saved = load_bag(&mut host, id).unwrap().unwrap();
    assert_eq!(saved.slots[&8], diamonds);
    assert!(saved.paper);
    // The first player row starts at 9. Slot 44 is the last hotbar slot.
    click(&mut host, 9, 40);
    assert_eq!(player_slots(&host)[&9], before[&-106]);
    click(&mut host, 8, 40);
    assert_eq!(player_slots(&host)[&-106], diamonds);
    assert!(host.shown[8].is_none());
    click(&mut host, 44, 0);
    assert_eq!(player_slots(&host)[&0], stone);
    assert!(!player_slots(&host).contains_key(&8));
    assert_eq!(player_slots(&host)[&3], before[&3]);
    assert!(host.game.players.get(id.owner).unwrap().given.is_empty());
    BackpackMenus.logout(id.owner);
}

#[test]
fn cooler_swaps_only_juice_in_and_lets_legacy_items_out_without_moving_the_open_bag() {
    use mod_api::Hooks;

    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let (mut host, id) = swap_view(COOLER, Hand::Off, 27);
    let click = |host: &mut MenuHost, window, slot, button| {
        plugin.menu_clicked(
            host,
            &mut mod_api::MenuClickedEvent {
                uuid: id.owner,
                window,
                slot,
                button,
                mode: 2,
            },
        );
    };
    let juice = crate::items::GOLDEN_APPLE_JUICE.stack(&host, 1).unwrap();
    let water = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
    let player = host.game.players.get_mut(id.owner).unwrap();
    player.slots.extend([(1, water), (3, juice.clone())]);
    let before = player.slots.clone();
    for (window, slot, button) in [(41, 26, 3), (42, 26, 1), (42, 26, 40), (42, 57, 40)] {
        click(&mut host, window, slot, button);
        assert_eq!(host.game.players.get(id.owner).unwrap().slots, before);
    }
    click(&mut host, 42, 26, 3);
    assert_eq!(load_bag(&mut host, id).unwrap().unwrap().slots[&26], juice);
    let player = host.game.players.get(id.owner).unwrap();
    assert_eq!(player.slots[&-106], before[&-106]);
    assert_eq!(
        player.slots[&3],
        Kind::Vanilla("minecraft:stone").stack(&host, 11).unwrap()
    );
    click(&mut host, 42, 26, 0);
    assert_eq!(host.game.players.get(id.owner).unwrap().slots[&0], juice);
    assert!(load_bag(&mut host, id).unwrap().unwrap().slots.is_empty());
    BackpackMenus.logout(id.owner);
}

#[test]
fn creative_first_open_binds_each_hand_without_supplying_an_extra_backpack() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let owner = 0x5a71_25ba_9901;
    let (mut host, _, _) = toss_fixture(owner, SMALL_BACKPACK);
    for (hand, slot, kind, size, number) in [
        (Hand::Main, 3, SMALL_BACKPACK, 9, 0),
        (Hand::Off, -106, COOLER, 27, 1),
    ] {
        let mut expected = kind.stack(&host.game, 1).unwrap();
        let player = host.game.players.get_mut(owner).unwrap();
        player.creative = true;
        player.selected_slot = 3;
        player.slots.insert(slot, expected.clone());
        let place = ItemPlace::PlayerHand {
            player: owner,
            hand,
        };
        let id = BackpackId { owner, number };
        host.refuse_edit = true;
        assert!(initialize_held(&mut host, &place, owner, None).is_err());
        assert_eq!(place.stack(&mut host).as_ref(), Some(&expected));
        assert_eq!(load_bag(&mut host, id).unwrap(), None);
        host.refuse_edit = false;
        assert_eq!(
            initialize_held(&mut host, &place, owner, None),
            Ok((id, size))
        );
        assign_item_id(&mut expected, id).unwrap();
        assert_eq!(place.stack(&mut host), Some(expected));
        assert!(host.game.players.get(owner).unwrap().given.is_empty());
        assert!(
            live_bag(&mut host, id, size)
                .unwrap()
                .unwrap()
                .slots
                .is_empty()
        );
    }
}

#[test]
fn opening_a_menu_cannot_bind_a_replacement_backpack_after_close_listeners() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let owner = 0x5a71_25ba_9902;
    let (mut host, player, _) = toss_fixture(owner, RESTORED_BACKPACK);
    let mut heads = Vec::new();
    for _ in 0..2 {
        let id = host
            .transaction(|host, tx| create_record(host, tx, owner, 9, None))
            .unwrap();
        let mut head = RESTORED_BACKPACK.stack(&host.game, 1).unwrap();
        assign_item_id(&mut head, id).unwrap();
        heads.push(head);
    }
    host.game
        .players
        .get_mut(owner)
        .unwrap()
        .slots
        .insert(0, heads[0].clone());
    host.swap_on_open = Some(heads[1].clone());
    let guide = crate::guide::Guide::default();
    assert!(BackpackMenus.use_held(&mut host, player, Hand::Main, &heads[0], &guide));
    assert!(host.closed);
    assert!(host.sounds.is_empty());
    assert!(!VIEWERS.lock().unwrap().contains_key(&owner));
    assert_eq!(host.game.players.get(owner).unwrap().slots[&0], heads[1]);
    host.closed = false;
    assert!(BackpackMenus.use_held(&mut host, player, Hand::Main, &heads[1], &guide));
    assert!(!host.closed);
    assert_eq!(host.sounds, [None]);
    BackpackMenus.logout(owner);
}

#[test]
fn strict_sync_returns_a_blocked_toss_even_without_a_backpack_menu() {
    use crate::{player_sync, pm_profile};
    use mod_api::{Flow, Hooks};

    if !player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let (mut host, player, mut toss) = toss_fixture(42, Kind::Vanilla("minecraft:stone"));
    let key = (player.uuid(), (*pm_profile::SECTION).clone());
    host.game
        .transfer_profiles
        .insert(key.clone(), (5, Vec::new()));
    let config = toml::Value::Table("enabled = true".parse().unwrap());
    player_sync::configure(Some(&config));
    assert_eq!(plugin.item_toss(&mut host, &mut toss), Flow::Cancel);
    assert_eq!(host.requests, [toss.item]);

    player_sync::ready(player, 5);
    assert_eq!(plugin.item_toss(&mut host, &mut toss), Flow::Continue);
    assert_eq!(host.requests, [toss.item]);

    host.game.transfer_profiles.insert(key, (6, Vec::new()));
    assert_eq!(plugin.item_toss(&mut host, &mut toss), Flow::Cancel);
    assert_eq!(host.requests, [toss.item; 2]);
    player_sync::configure(None);
}

#[test]
fn only_active_backpack_views_return_tosses_and_play_the_paper_sounds_once() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let uuid = 0x5a71_25ba_0099;
    let (mut host, player, toss) = toss_fixture(uuid, SMALL_BACKPACK);
    let view = OpenBackpack {
        id: BackpackId {
            owner: uuid,
            number: 3,
        },
        window: 42,
        generation: None,
    };
    let menus = BackpackMenus;
    assert!(!menus.cancel_toss(&mut host, &toss));
    menus.opened(&mut host, player, view);
    menus.closed(&mut host, &MenuClosedEvent { uuid, window: 41 });
    assert_eq!(host.sounds, [None]);
    for kind in [
        special::ENDER_BACKPACK,
        Kind::Vanilla("minecraft:shulker_box"),
        Kind::Vanilla("minecraft:player_head"),
    ] {
        host.stack = kind.stack(&host.game, 1);
        assert!(!menus.cancel_toss(&mut host, &toss));
    }
    assert!(host.requests.is_empty());
    for kind in [
        SMALL_BACKPACK,
        COOLER,
        special::BOUND_BACKPACK,
        RESTORED_BACKPACK,
    ] {
        host.stack = kind.stack(&host.game, 1);
        assert!(menus.cancel_toss(&mut host, &toss));
    }
    assert_eq!(host.requests, [toss.item; 4]);
    host.can_return = false;
    assert!(!menus.cancel_toss(&mut host, &toss));
    assert_eq!(host.requests, [toss.item; 5]);
    host.can_return = true;
    for _ in 0..2 {
        menus.closed(&mut host, &MenuClosedEvent { uuid, window: 42 });
    }
    assert_eq!(host.sounds, [None, Some(uuid)]);
    assert!(!menus.cancel_toss(&mut host, &toss));
    menus.opened(&mut host, player, view);
    menus.logout(uuid);
    assert!(!menus.cancel_toss(&mut host, &toss));
    assert_eq!(host.requests, [toss.item; 5]);
}
