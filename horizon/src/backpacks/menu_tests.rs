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
    messages: Vec<String>,
    sneaking: bool,
    refuse_edit: bool,
    swap_on_open: Option<ItemStack>,
    closed: bool,
    hand: Option<Hand>,
    shown: Vec<Option<ItemStack>>,
    denied_pickup: Option<usize>,
    slot_limit: Option<(usize, u32)>,
    ignored_write: Option<u32>,
    // Only the original unknown item is omitted. Overwriting it with a
    // vanilla item would make the slot appear in the next ordinary read.
    hidden: Option<(u32, mod_api::ItemKey)>,
    unavailable_slot: Option<u32>,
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
mod_api::impl_host_areas!(MenuHost, except(config, items, mod_state, players));
mod_api::impl_server_host_areas!(MenuHost, except(config, menus, mod_state, players));
mod_api::impl_backend_areas!(
    MenuHost,
    except(entities, item_entities, items, keys, menus, players)
);
mod_api::impl_backend_mut_areas!(MenuHost, except(item_entities, items, levels, players));

impl mod_api::prelude::ConfigHost for MenuHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl mod_api::prelude::ConfigServerHost for MenuHost {
    fn world_data_files(&self) -> &dyn mod_api::ConfigFiles {
        self
    }
}
// Opening a blank backpack checks both Paper and PM-Sync archives before
// allocating an ID. Neither archive exists in this world.
impl mod_api::ConfigFiles for MenuHost {
    fn read(&self, _: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
        Err(ConfigFileError::NotFound)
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
    ) -> Result<Vec<mod_api::ConfigEntry>, ConfigFileError> {
        unreachable!()
    }
    fn stat(&self, _: &ConfigPath) -> Result<Option<mod_api::ConfigStat>, ConfigFileError> {
        unreachable!()
    }
}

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
        rows: u8,
        _: Text,
        _: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, StackWriteError> {
        self.closed = false;
        self.hand = None;
        self.shown = vec![None; usize::from(rows) * 9];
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
        let stack = self.game.game_stack(place)?;
        if let ItemPlace::PlayerSlot { slot, .. } = place
            && self.hidden == Some((*slot as u32, stack.item()))
        {
            return None;
        }
        Some(stack)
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
        if let ItemPlace::PlayerSlot { player, slot } = place {
            // A real PlayerSlot can report success when the item actually
            // spilled into another slot or was dropped at the player's feet.
            if self.game.game_stack(place).is_some_and(|stack| {
                self.hidden == Some((*slot as u32, stack.item())) || !resource.matches(&stack)
            }) {
                self.game
                    .players
                    .get_mut(*player)
                    .unwrap()
                    .given
                    .push(resource.to_stack(count).unwrap());
                return Ok(count);
            }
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
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        if self.unavailable_slot == Some(slot) {
            return None;
        }
        self.game.player_inventory_slot_empty(player, slot)
    }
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
    fn player_saved_true_flags(
        &self,
        owner: u128,
        keys: &[Identifier],
    ) -> Result<Option<Vec<Identifier>>, mod_api::PlayerFlagReadError> {
        self.game.player_saved_true_flags(owner, keys)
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
    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        Some(
            self.game
                .players
                .get(player.uuid())?
                .persistent_data
                .clone(),
        )
    }
    fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
        None
    }
    fn player_client_language(&self, _: PlayerRef) -> Option<String> {
        Some("en_us".into())
    }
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
                .filter(|(slot, value)| self.hidden != Some((*slot, value.item())))
                .collect(),
        )
    }
}
impl EntitiesBackend for MenuHost {
    fn entity_is_shift_key_down(&self, _: EntityRef) -> Option<bool> {
        Some(self.sneaking)
    }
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
        player: PlayerRef,
        window: i32,
        places: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        assert_eq!(window, 42);
        assert_eq!(places.len(), self.shown.len());
        let MenuSlotPlace::HeldItem { hand, .. } = places[0] else {
            panic!("backpack needs a held item");
        };
        let held = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        if held
            .stack(self)
            .is_some_and(|stack| crate::multi_tool::is_tool(self, &stack))
        {
            // The real server resolves storage before the acting player's
            // new menu becomes visible through menu().
            assert!(self.menu(player.uuid(), window).is_none());
            for (slot, place) in places.into_iter().enumerate() {
                assert_eq!(place, MenuSlotPlace::HeldItem { hand, slot });
                if !place.resolves(self, player) {
                    return Err(mod_api::MenuSlotBackRefusal::PlaceUnresolved { index: slot });
                }
            }
        }
        self.hand = Some(hand);
        Ok(())
    }
    fn player_tell(&mut self, _: PlayerRef, message: Text) -> Result<bool, mod_api::TextFormError> {
        self.messages.push(message.plain());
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
                "minecraft:shears",
                "minecraft:enchanted_book",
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
        messages: Vec::new(),
        sneaking: false,
        refuse_edit: false,
        swap_on_open: None,
        closed: false,
        hand: None,
        shown: Vec::new(),
        denied_pickup: None,
        slot_limit: None,
        ignored_write: None,
        hidden: None,
        unavailable_slot: None,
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
            cooler: kind == COOLER,
            window: 42,
            generation: None,
            tool: None,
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
        "slimefun",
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
fn pickups_and_shift_clicks_obey_the_open_bag_in_both_panes_only() {
    use mod_api::{BackedMenuClickPreEvent, Flow, Hooks};

    with_backpack_parts(|| {
        let plugin = crate::Slimefun::default();
        for (kind, hand, size) in [(SMALL_BACKPACK, Hand::Main, 9), (COOLER, Hand::Off, 27)] {
            let (host, id) = swap_view(kind, hand, size);
            let juice = crate::items::GOLDEN_APPLE_JUICE.stack(&host, 1).unwrap();
            let potion = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
            let shulker = Kind::Vanilla("minecraft:shulker_box")
                .stack(&host, 1)
                .unwrap();
            let bag = SMALL_BACKPACK.stack(&host, 1).unwrap();
            let denied = |player, window, slot, button, mode, stack: &ItemStack| {
                matches!(
                    plugin.backed_menu_click_pre(
                        &host,
                        &mut BackedMenuClickPreEvent {
                            player,
                            window,
                            slot,
                            button,
                            mode,
                            stack,
                            cancelled: false,
                        },
                    ),
                    Flow::Cancel
                )
            };
            for slot in [size as i32 - 1, size as i32, size as i32 + 35] {
                for (button, mode) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    assert!(denied(id.owner, 42, slot, button, mode, &shulker));
                    assert!(denied(id.owner, 42, slot, button, mode, &bag));
                    assert!(!denied(id.owner, 42, slot, button, mode, &juice));
                    assert_eq!(
                        denied(id.owner, 42, slot, button, mode, &potion),
                        kind == COOLER
                    );
                }
            }
            assert!(!denied(id.owner, 43, 0, 0, 0, &bag));
            assert!(!denied(id.owner + 1, 42, 0, 0, 0, &bag));
            BackpackMenus.logout(id.owner);
            assert!(!denied(id.owner, 42, 0, 0, 0, &bag));
        }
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

fn backpack_tool_fixture(
    owner: u128,
    first: Kind,
    second: Kind,
) -> (crate::Slimefun, MenuHost, PlayerRef, ItemStack) {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};

    let plugin = crate::Slimefun::default();
    let settings = toml::from_str(&format!(
        "[STEEL_MULTI_TOOL.mode.0]\nitem = '{}'\n[STEEL_MULTI_TOOL.mode.1]\nitem = '{}'",
        first.id(),
        second.id(),
    ))
    .unwrap();
    plugin.multi_tools.configure(Some(&settings));
    let (mut host, player, _) = toss_fixture(owner, STEEL_MULTI_TOOL);
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 3.0).unwrap();
    host.game.players.get_mut(owner).unwrap().selected_slot = 3;
    (plugin, host, player, charged)
}

fn tool_research(host: &mut MenuHost, owner: u128, backpacks: bool) {
    host.game
        .players
        .get_mut(owner)
        .unwrap()
        .persistent_data
        .insert(
            "PlayerPersisted".into(),
            Tag::compound([
                ("slimefun:multitools", Tag::Byte(1)),
                ("slimefun:cooler", Tag::Byte(1)),
                ("slimefun:backpacks", Tag::Byte(i8::from(backpacks))),
                ("slimefun:radiant_backpack", Tag::Byte(1)),
            ]),
        );
}

fn tool_with_placeholder(mut stack: ItemStack) -> ItemStack {
    let mut components = stack.components().unwrap().as_nbt().clone();
    let Some(Tag::List(lines)) = components.get_mut(&"minecraft:lore".into()) else {
        panic!("charged tool has no lore");
    };
    lines.push(text("ID: <ID>", "gray", false));
    stack.set_components(components).unwrap();
    assert_eq!(binding(&stack), Ok(Binding::Blank));
    stack
}

#[test]
fn multi_tool_cooler_mode_checks_the_clicked_stack_like_a_real_cooler() {
    use mod_api::{BackedMenuClickPreEvent, Flow, Hooks};

    with_backpack_parts(|| {
        let owner = 0x5a71_25ba_7211;
        let (plugin, mut host, player, charged) =
            backpack_tool_fixture(owner, COOLER, SMALL_BACKPACK);
        tool_research(&mut host, owner, true);
        let tool = tool_with_placeholder(charged);
        host.game
            .players
            .get_mut(owner)
            .unwrap()
            .slots
            .insert(3, tool.clone());
        assert!(plugin.use_multi_tool(&mut host, player, Hand::Main, &tool, None));
        assert_eq!(host.shown.len(), 27);
        assert_eq!(host.hand, Some(Hand::Main));
        let click = |item: Kind| {
            plugin.backed_menu_click_pre(
                &host,
                &mut BackedMenuClickPreEvent {
                    player: owner,
                    window: 42,
                    slot: 27,
                    button: 0,
                    mode: 1,
                    stack: &item.stack(&host, 1).unwrap(),
                    cancelled: false,
                },
            )
        };
        assert!(matches!(
            click(Kind::Vanilla("minecraft:potion")),
            Flow::Cancel
        ));
        assert!(matches!(
            click(crate::items::GOLDEN_APPLE_JUICE),
            Flow::Continue
        ));
        BackpackMenus.logout(owner);
    });
}

#[test]
fn multi_tool_checks_backpack_research_and_never_assigns_an_id_without_a_placeholder() {
    with_backpack_parts(|| {
        let owner = 0x5a71_25ba_7201;
        let (plugin, mut host, player, charged) =
            backpack_tool_fixture(owner, SMALL_BACKPACK, RADIANT_BACKPACK);
        let id = BackpackId { owner, number: 0 };
        for (unlocked, stack) in [
            (false, charged.clone()),
            (false, tool_with_placeholder(charged.clone())),
            (true, charged),
        ] {
            tool_research(&mut host, owner, unlocked);
            host.messages.clear();
            host.game
                .players
                .get_mut(owner)
                .unwrap()
                .slots
                .insert(3, stack.clone());
            let paid = crate::factory::charging_bench::discharge(&host, &stack, 0.3).unwrap();
            assert!(plugin.use_multi_tool(&mut host, player, Hand::Main, &stack, None));
            assert_eq!(host.game.players.get(owner).unwrap().slots[&3], paid);
            assert!(host.shown.is_empty());
            assert!(host.hand.is_none());
            assert_eq!(load_bag(&mut host, id).unwrap(), None);
            if unlocked {
                assert_eq!(host.sounds, [None]);
                assert!(host.messages.is_empty());
            } else {
                assert!(host.sounds.is_empty());
                assert_eq!(host.messages.len(), 1);
            }
        }
    });
}

#[test]
fn multi_tool_backpack_keeps_the_stored_capacity_and_only_backs_the_authorized_hand() {
    with_backpack_parts(|| {
        for (hand, slot, other, first, second, size) in [
            (
                Hand::Main,
                3,
                Hand::Off,
                SMALL_BACKPACK,
                RADIANT_BACKPACK,
                9,
            ),
            (
                Hand::Off,
                -106,
                Hand::Main,
                RADIANT_BACKPACK,
                SMALL_BACKPACK,
                54,
            ),
        ] {
            let owner = 0x5a71_25ba_7202;
            let (plugin, mut host, player, charged) = backpack_tool_fixture(owner, first, second);
            tool_research(&mut host, owner, true);
            let id = BackpackId { owner, number: 0 };
            let at = ItemPlace::PlayerSlot {
                player: owner,
                slot,
            };
            let click = |host: &mut MenuHost| {
                let stack = at.stack(host).unwrap();
                assert!(plugin.use_multi_tool(host, player, hand, &stack, None));
            };
            let last = size - 1;
            let place = |hand| MenuSlotPlace::HeldItem { hand, slot: last };
            let blank = tool_with_placeholder(charged);
            let mut bound = crate::factory::charging_bench::discharge(&host, &blank, 0.3).unwrap();
            assign_item_id(&mut bound, id).unwrap();
            host.game
                .players
                .get_mut(owner)
                .unwrap()
                .slots
                .insert(slot, blank);
            assert!(!place(hand).resolves(&mut host, player));
            click(&mut host);
            assert_eq!(at.stack(&mut host), Some(bound.clone()));
            assert_eq!(host.hand, Some(hand));
            assert_eq!(host.shown.len(), size);
            assert_eq!(host.sounds, [None]);
            assert!(place(hand).resolves(&mut host, player));

            // An identical copy in the other hand (or a different hotbar
            // slot) does not acquire the open tool's storage capability.
            let p = host.game.players.get_mut(owner).unwrap();
            p.slots
                .insert(if slot == 3 { -106 } else { 3 }, bound.clone());
            p.slots.insert(5, bound.clone());
            assert!(!place(other).resolves(&mut host, player));
            let inventory = BackpackInventory::held(&mut host, &at).unwrap();
            if hand == Hand::Main {
                host.game.players.get_mut(owner).unwrap().selected_slot = 5;
                assert!(!place(hand).resolves(&mut host, player));
                assert!(inventory.read(&mut host).is_none());
                host.game.players.get_mut(owner).unwrap().selected_slot = 3;
            }
            let stone = Kind::Vanilla("minecraft:stone").stack(&host, 11).unwrap();
            host.transaction(|host, tx| {
                assert_eq!(
                    inventory.insert(host, tx, 0, &ItemResource::of(&bound), 1),
                    0
                );
                assert_eq!(
                    inventory.insert(host, tx, last, &ItemResource::of(&stone), 11),
                    11
                );
                Ok::<_, ()>(())
            })
            .unwrap();
            let saved = load_bag(&mut host, id).unwrap().unwrap();
            assert_eq!(saved.size as usize, size);
            assert_eq!(saved.slots[&(last as u32)], stone);
            let close = |host: &mut MenuHost| {
                host.close_menu(owner);
                BackpackMenus.closed(
                    host,
                    &MenuClosedEvent {
                        uuid: owner,
                        window: 42,
                    },
                );
            };
            close(&mut host);
            assert_eq!(host.sounds, [None, Some(owner)]);
            assert!(!place(hand).resolves(&mut host, player));
            assert!(inventory.read(&mut host).is_none());

            // Reusing the same window number, item, mode and slot cannot
            // make a capability from the closed menu usable again.
            click(&mut host);
            assert!(place(hand).resolves(&mut host, player));
            assert!(inventory.read(&mut host).is_none());
            close(&mut host);

            // Cycle to a different tier through the real crouch-click path.
            host.sneaking = true;
            click(&mut host);
            host.sneaking = false;
            let selected = at.stack(&mut host).unwrap();
            assert_eq!(
                crate::multi_tool::tool_binding(&host, &selected),
                Some(("STEEL_MULTI_TOOL", 1))
            );
            assert_eq!(binding(&selected), Ok(Binding::Named(id)));
            if second == SMALL_BACKPACK {
                tool_research(&mut host, owner, false);
                host.messages.clear();
                click(&mut host);
                assert_eq!(host.messages.len(), 1);
                assert!(host.closed);
                assert!(!place(hand).resolves(&mut host, player));
                tool_research(&mut host, owner, true);
            }
            click(&mut host);
            assert_eq!(host.shown.len(), size);
            assert!(place(hand).resolves(&mut host, player));
            let reopened = BackpackInventory::held(&mut host, &at).unwrap();
            assert_eq!(reopened.read(&mut host), Some(saved));
            // A live upgrade must not give the original nine-slot window
            // a fresh capability over the larger record.
            if size == 9 {
                let mut upgraded = load_bag(&mut host, id).unwrap().unwrap();
                upgraded.size = 54;
                let data = upgraded.to_nbt(&host).unwrap();
                host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, data))
                    .unwrap();
                assert!(reopened.read(&mut host).is_none());
                assert!(BackpackInventory::held(&mut host, &at).is_none());
            }
            assert_eq!(
                load_bag(&mut host, BackpackId { owner, number: 1 }).unwrap(),
                None
            );
            BackpackMenus.logout(owner);
        }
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
fn hotbar_and_offhand_swaps_preserve_unlisted_items_and_refuse_unreadable_slots() {
    with_backpack_parts(|| {
        for (button, slot) in [(8, 8), (40, -106)] {
            let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
            let stone = host.shown[8].clone().unwrap();
            let hidden = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
            let bag = load_bag(&mut host, id).unwrap().unwrap();
            host.hidden = Some((button as u32, hidden.item()));
            host.game
                .players
                .get_mut(id.owner)
                .unwrap()
                .slots
                .insert(slot, hidden.clone());
            menu_key(&mut host, id, 8, 2, button);
            assert_eq!(
                host.game.players.get(id.owner).unwrap().slots[&slot],
                hidden
            );
            assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), bag);
            assert_eq!(host.shown[8].as_ref(), Some(&stone));

            host.game
                .players
                .get_mut(id.owner)
                .unwrap()
                .slots
                .remove(&slot);
            host.unavailable_slot = Some(button as u32);
            menu_key(&mut host, id, 8, 2, button);
            assert!(
                !host
                    .game
                    .players
                    .get(id.owner)
                    .unwrap()
                    .slots
                    .contains_key(&slot)
            );
            assert_eq!(load_bag(&mut host, id).unwrap().unwrap(), bag);

            // A different unavailable cell does not prevent the same swap.
            host.hidden = None;
            host.unavailable_slot = Some(7);
            menu_key(&mut host, id, 8, 2, button);
            assert_eq!(host.game.players.get(id.owner).unwrap().slots[&slot], stone);
            assert!(host.shown[8].is_none());
            BackpackMenus.logout(id.owner);
        }
    });
}

#[test]
fn player_row_swaps_check_both_numbered_slots_before_writing_either() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
        let stone = host.shown[8].clone().unwrap();
        let diamond = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
        let inventory = |host: &MenuHost| host.game.players.get(id.owner).unwrap().slots.clone();
        host.game
            .players
            .get_mut(id.owner)
            .unwrap()
            .slots
            .extend([(9, diamond.clone()), (-106, stone.clone())]);
        let before = inventory(&host);
        for omitted in [(9, diamond.item()), (40, stone.item())] {
            host.hidden = Some(omitted);
            menu_key(&mut host, id, 9, 2, 40);
            assert_eq!(inventory(&host), before);
        }
        host.hidden = Some((3, before[&3].item()));
        menu_key(&mut host, id, 9, 2, 40);
        assert_eq!(inventory(&host)[&9], stone);
        assert_eq!(inventory(&host)[&-106], diamond);
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn give_preserves_an_unlisted_stack_and_uses_only_real_empty_slots() {
    with_backpack_parts(|| {
        // Exercise the grant path with the same filtered inventory as a menu.
        let (mut host, player, _) = toss_fixture(807, SMALL_BACKPACK);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap();
        let hidden = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
        host.hidden = Some((0, hidden.item()));
        let p = host.game.players.get_mut(player.uuid()).unwrap();
        p.slots.extend((0..36).map(|i| (i, hidden.clone())));
        p.slots.remove(&6);
        assert_eq!(
            crate::admin_commands::insert(&mut host, player, &stone, 65),
            Ok(1)
        );
        let p = host.game.players.get(player.uuid()).unwrap();
        assert_eq!(p.slots[&0], hidden);
        assert_eq!(p.slots[&6].count(), 64);
        assert!(p.slots[&6].is_stackable_with(&stone));
        assert!(p.given.is_empty() && host.drops.is_empty());

        // A full bar can still take items through a compatible stack even if
        // a different physical slot cannot be queried.
        host.unavailable_slot = Some(0);
        let p = host.game.players.get_mut(player.uuid()).unwrap();
        p.slots.get_mut(&6).unwrap().set_count(63).unwrap();
        assert_eq!(
            crate::admin_commands::insert(&mut host, player, &stone, 1),
            Ok(0)
        );
        let p = host.game.players.get(player.uuid()).unwrap();
        assert_eq!(p.slots[&0], hidden);
        assert_eq!(p.slots[&6].count(), 64);
    });
}

#[test]
fn recovered_backpack_never_spills_when_only_an_unlisted_slot_looks_empty() {
    with_backpack_parts(|| {
        let (mut host, id) = swap_view(SMALL_BACKPACK, Hand::Main, 9);
        let player = host.player(id.owner).unwrap();
        let filler = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
        host.hidden = Some((0, filler.item()));
        let p = host.game.players.get_mut(id.owner).unwrap();
        p.slots
            .extend((0..36).filter(|&i| i != 3).map(|i| (i, filler.clone())));
        let full = p.slots.clone();
        let recover =
            |host: &mut MenuHost| issue_recovered(host, player, id, |_, _, _| unreachable!());
        assert!(recover(&mut host).is_err());
        let p = host.game.players.get_mut(id.owner).unwrap();
        assert!(p.given.is_empty());
        assert_eq!(p.slots, full);
        p.slots.remove(&6);
        recover(&mut host).unwrap();
        let p = host.game.players.get(id.owner).unwrap();
        assert_eq!(binding(&p.slots[&6]), Ok(Binding::Named(id)));
        assert_eq!(p.slots[&0], filler);
        assert!(p.given.is_empty());
        BackpackMenus.logout(id.owner);
    });
}

#[test]
fn guide_does_not_drop_a_new_book_when_all_storage_is_occupied() {
    with_backpack_parts(|| {
        let (mut host, player, _) = toss_fixture(808, SMALL_BACKPACK);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 64).unwrap();
        host.game
            .players
            .get_mut(808)
            .unwrap()
            .slots
            .extend((0..36).map(|slot| (slot, stone.clone())));
        crate::guide::give(&mut host, player);
        let p = host.game.players.get(808).unwrap();
        assert!(p.given.is_empty());
        assert!((0..36).all(|slot| p.slots[&slot] == stone));
    });
}

#[test]
fn guide_and_storage_grants_skip_unlisted_cells_instead_of_triggering_a_drop() {
    with_backpack_parts(|| {
        let (mut host, player, _) = toss_fixture(807, SMALL_BACKPACK);
        let hidden = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap();
        host.hidden = Some((0, hidden.item()));
        host.game
            .players
            .get_mut(807)
            .unwrap()
            .slots
            .insert(0, hidden.clone());
        crate::guide::give(&mut host, player);
        let p = host.game.players.get(807).unwrap();
        assert!(p.given.is_empty());
        assert!(crate::guide::is_guide_book(&host, &p.slots[&1]));
        host.transaction(|host, tx| {
            assert_eq!(
                crate::item_clicks::insert_storage(host, tx, player, &stone, 1),
                1
            );
            Ok::<_, ()>(())
        })
        .unwrap();
        let p = host.game.players.get(807).unwrap();
        assert_eq!(p.slots[&0], hidden);
        assert_eq!(p.slots[&2], stone);
        assert!(p.given.is_empty());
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
        cooler: false,
        window: 42,
        generation: None,
        tool: None,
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
