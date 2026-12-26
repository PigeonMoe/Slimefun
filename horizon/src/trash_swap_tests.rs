// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf, menu_ref},
        parts_installation::block_key,
    },
    Backend, BackendMut, BackendMutRef, BackendRef, BlockKey, EntityRef, Hooks, HostTransaction,
    Identifier, ItemKey, MenuClickedEvent, MenuRef, MenuSlotBacking, PlayerDataRefusal,
    TransactionSeal,
    prelude::{
        BlockEntitiesHost, ConfigHost, EntitiesBackend, ItemsHost, KeysBackend, LevelsBackend,
        LevelsClientBackend, MenusBackend, MenusClientBackend, MenusServerHost, ModStateHost,
        ModStateServerHost, PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersHost,
        PlayersServerHost,
    },
    testing::FakeHost,
};

const PLAYER: u128 = 0x54ca;
const POS: Position = [23, 70, 8];
const WINDOW: i32 = 12;

// Trash Can attachments and player inventory share the same transaction.
// Only the menu, registry and network-facing player methods are simulated.
struct TrashHost {
    game: FakeHost,
    cursor_reads: std::cell::Cell<usize>,
    backing: Vec<MenuSlotPlace>,
    shown: Vec<Option<ItemStack>>,
    generation: u64,
    closed: bool,
    ignore_write: bool,
    replace_on_write: bool,
}

impl Host for TrashHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for TrashHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for TrashHost {}
impl BackendMut for TrashHost {}
mod_api::impl_host_areas!(
    TrashHost,
    except(block_entities, config, items, mod_state, players)
);
mod_api::impl_server_host_areas!(TrashHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(TrashHost, except(entities, keys, levels, menus, players));
mod_api::impl_backend_mut_areas!(TrashHost, except(items, players));
impl mod_api::prelude::ItemsBackendMut for TrashHost {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        mod_api::prelude::ItemsBackendMut::game_stack(&mut self.game, place)
    }
}

impl ModStateHost for TrashHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for TrashHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
}
impl ConfigHost for TrashHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl ItemsHost for TrashHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
        self.game.max_stack_size(item)
    }
    fn item_default_component(&self, item: ItemKey, component: &str) -> Option<Tag> {
        self.game.item_default_component(item, component)
    }
}
impl KeysBackend for TrashHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(key, block_key(0));
        "minecraft:player_head".into()
    }
}
impl LevelsClientBackend for TrashHost {}
impl LevelsBackend for TrashHost {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_block(&self, level: LevelRef, pos: Position) -> Option<BlockKey> {
        (self.level_in_place(level) && pos == POS).then(|| block_key(0))
    }
}
impl BlockEntitiesHost for TrashHost {
    fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl EntitiesBackend for TrashHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
}
impl PlayersHost for TrashHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for TrashHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        self.game.player_inventory_slot_empty(player, slot)
    }
    fn player_frozen_handover(&self, uuid: u128) -> Option<u128> {
        self.game.player_frozen_handover(uuid)
    }
}
impl PlayersClientBackend for TrashHost {}
impl PlayersBackend for TrashHost {
    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        self.game.player_persistent_data(player)
    }
    fn player_inventory_slots(&self, player: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
        Some(
            self.game
                .players
                .get(player.uuid())?
                .slots
                .iter()
                .map(|(&slot, stack)| (if slot == -106 { 40 } else { slot as u32 }, stack.clone()))
                .collect(),
        )
    }
}
impl PlayersBackendMut for TrashHost {
    fn player_play_sound(
        &mut self,
        _: PlayerRef,
        sound: &str,
        source: SoundSource,
        volume: f32,
        pitch: f32,
    ) -> bool {
        assert_eq!(
            (sound, source, volume, pitch),
            ("minecraft:block.anvil.land", SoundSource::Master, 1.0, 1.0)
        );
        true
    }
    fn player_back_mod_menu_slots(
        &mut self,
        player: PlayerRef,
        window: i32,
        places: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        assert_eq!((player.uuid(), window, places.len()), (PLAYER, WINDOW, 27));
        self.backing = places;
        Ok(())
    }

    fn player_set_inventory_slot(
        &mut self,
        player: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        assert!(self.game.transaction_current().is_some());
        assert!(matches!(slot, 0..=35 | 40));
        if self.ignore_write {
            return Ok(());
        }
        let slot = if slot == 40 { -106 } else { slot as i32 };
        let slots = &mut self.game.players.get_mut(player.uuid()).unwrap().slots;
        match stack {
            Some(stack) => slots.insert(slot, stack),
            None => slots.remove(&slot),
        };
        if self.replace_on_write {
            self.generation += 1;
        }
        Ok(())
    }
}
impl MenusServerHost for TrashHost {
    fn open_menu(
        &mut self,
        uuid: u128,
        rows: u8,
        title: Text,
        items: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, mod_api::StackWriteError> {
        assert_eq!((uuid, rows, items.len()), (PLAYER, 3, 0));
        assert_eq!(title.plain(), "Delete Items");
        self.backing.clear();
        self.shown = vec![None; 27];
        self.closed = false;
        self.generation += 1;
        Ok(Some(WINDOW))
    }
    fn open_block_inventory_menu(
        &mut self,
        player: PlayerRef,
        entity: BlockEntityRef,
        rows: u8,
        title: Text,
        items: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, mod_api::StackWriteError> {
        assert_eq!(
            self.game.block_entity(self.game.level.level(), POS),
            Some(entity)
        );
        assert_eq!((player.uuid(), rows, items.len()), (PLAYER, 3, 27));
        assert_eq!(title.plain(), "Trash Can");
        self.shown = items;
        for (index, item) in self.shown.iter().enumerate() {
            if !(10..=16).contains(&index) {
                assert_eq!(
                    item.as_ref().unwrap().item().id(self),
                    "minecraft:red_stained_glass_pane"
                );
            }
        }
        self.closed = false;
        self.generation += 1;
        Ok(Some(WINDOW))
    }

    fn menu(&self, uuid: u128, window: i32) -> Option<MenuRef> {
        let player = self.player(uuid)?;
        (!self.closed && window == WINDOW).then(|| menu_ref(player, window, self.generation))
    }
    fn close_menu(&mut self, uuid: u128) {
        assert_eq!(uuid, PLAYER);
        self.closed = true;
    }
}
impl MenusClientBackend for TrashHost {}
impl MenusBackend for TrashHost {
    fn menu_carried(&self, _: MenuRef) -> Option<Option<ItemStack>> {
        self.cursor_reads.set(self.cursor_reads.get() + 1);
        let id = Identifier::parse("minecraft:stone").unwrap();
        Some(Some(ItemStack::of(self.item_key(&id).unwrap())))
    }
    fn menu_slot_count(&self, _: MenuRef) -> Option<usize> {
        Some(self.backing.len() + 36)
    }
    fn menu_slot(&self, _: MenuRef, slot: usize) -> Option<Option<ItemStack>> {
        self.shown.get(slot).cloned()
    }
    fn menu_slot_gives(&self, _: MenuRef, slot: usize) -> Option<bool> {
        Some(!self.backing.get(slot)?.is_decoration())
    }
    fn menu_slot_holds(&self, _: MenuRef, slot: usize, _: &ItemStack) -> Option<u32> {
        Some(if self.backing.get(slot)?.allows_insertion() {
            64
        } else {
            0
        })
    }
    fn menu_slot_backing(&self, _: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        Some(MenuSlotBacking::Place(*self.backing.get(slot)?))
    }
}

fn open_bin(host: &mut TrashHost) {
    let player = host.player(PLAYER).unwrap();
    let level = host.game.level.level();
    super::open(host, player, level, POS);
    assert!(!host.closed);
    assert_eq!(host.backing.len(), 27);
}

fn bin() -> (crate::Slimefun, TrashHost, TrashInventory) {
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:stone",
                "minecraft:diamond",
                "minecraft:red_stained_glass_pane",
                "minecraft:player_head",
            ]
            .map(|name| Identifier::parse(name).unwrap()),
        )
        .unwrap();
    let level = game.level.level();
    game.level.block_entity(POS);
    let entity = game.block_entity(level, POS).unwrap();
    let (_, marker) = super::super::imported(TRASH_CAN_BLOCK.id(), &toml::Table::new()).unwrap();
    super::super::write_marker(&mut game, POS, marker).unwrap();
    restore_items(&mut game, POS, BTreeMap::new()).unwrap();
    game.join(PLAYER, 13).persistent_data.insert(
        "PlayerPersisted".into(),
        Tag::compound([
            ("slimefun:trash_can", Tag::Byte(1)),
            ("slimefun:portable_dustbin", Tag::Byte(1)),
        ]),
    );
    let mut host = TrashHost {
        cursor_reads: Default::default(),
        game,
        backing: Vec::new(),
        shown: Vec::new(),
        generation: 0,
        closed: true,
        ignore_write: false,
        replace_on_write: false,
    };
    let plugin = crate::Slimefun::default();
    open_bin(&mut host);
    (
        plugin,
        host,
        TrashInventory {
            level,
            pos: POS,
            entity,
        },
    )
}

fn swap(plugin: &crate::Slimefun, host: &mut TrashHost, slot: i32, button: i32) {
    plugin.menu_clicked(
        host,
        &mut MenuClickedEvent {
            uuid: PLAYER,
            window: WINDOW,
            slot,
            button,
            mode: 2,
        },
    );
}

#[test]
fn trash_throw_checks_cursor_for_the_seven_real_slots_and_current_portable_bin() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, storage) = bin();
    let item = Kind::Vanilla("minecraft:diamond").stack(&host, 4).unwrap();
    storage.write(&mut host, 0, Some(item.clone())).unwrap();
    let press = |host: &mut TrashHost, slot, button| {
        plugin.menu_clicked(
            host,
            &mut MenuClickedEvent {
                uuid: PLAYER,
                window: WINDOW,
                slot,
                mode: 4,
                button,
            },
        );
    };
    press(&mut host, 9, 1);
    press(&mut host, 17, 0);
    host.backing.swap(10, 11);
    press(&mut host, 10, 0);
    host.backing.swap(10, 11);
    assert_eq!(host.cursor_reads.get(), 0);
    for slot in 10..=16 {
        press(&mut host, slot, slot % 2);
    }
    press(&mut host, 27, 1);
    assert_eq!(host.cursor_reads.get(), 8);
    assert_eq!(storage.stack(&mut host, 0), Some(item));
    portable_bin(&mut host);
    let old = host.backing[0];
    portable_bin(&mut host);
    let current = std::mem::replace(&mut host.backing[0], old);
    press(&mut host, 0, 0);
    assert_eq!(host.cursor_reads.get(), 8);
    host.backing[0] = current;
    press(&mut host, 0, 0);
    press(&mut host, 26, 1);
    press(&mut host, 62, 1);
    assert_eq!(host.cursor_reads.get(), 11);
}

#[test]
fn trash_can_hotkeys_bind_only_seven_slots_and_tick_voids_the_live_contents() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, inventory) = bin();
    for (raw, backing) in host.backing.iter().enumerate() {
        if (10..=16).contains(&raw) {
            assert_eq!(
                *backing,
                MenuSlotPlace::BlockEntityItems {
                    entity: inventory.entity,
                    slot: raw - 10,
                    allow_insert: true,
                }
            );
        } else {
            assert_eq!(*backing, MenuSlotPlace::Decoration);
        }
    }
    let mut saved = Kind::Vanilla("minecraft:diamond").stack(&host, 2).unwrap();
    saved
        .apply_components(&Compound::from([(
            "minecraft:custom_name".into(),
            Tag::String("Keep me".into()),
        )]))
        .unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(-106, saved.clone());
    let batch: Vec<_> = (1..=7)
        .map(|n| Kind::Vanilla("minecraft:stone").stack(&host, n).unwrap())
        .collect();
    for (index, stack) in batch.iter().enumerate() {
        host.game
            .players
            .get_mut(PLAYER)
            .unwrap()
            .slots
            .insert(index as i32, stack.clone());
        swap(&plugin, &mut host, 10 + index as i32, index as i32);
        assert_eq!(inventory.stack(&mut host, index).as_ref(), Some(stack));
        host.shown[10 + index] = Some(stack.clone());
    }
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots.len(), 1);
    let initial = inventory.data(&mut host).unwrap();
    for edge in [0, 9, 17, 26] {
        swap(&plugin, &mut host, edge, 40);
        assert_eq!(inventory.data(&mut host).unwrap(), initial);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], saved);
    }

    swap(&plugin, &mut host, 16, 40);
    assert_eq!(
        host.game.players.get(PLAYER).unwrap().slots[&-106],
        batch[6]
    );
    assert_eq!(inventory.stack(&mut host, 6), Some(saved.clone()));
    host.shown[16] = Some(saved.clone());
    swap(&plugin, &mut host, 16, 8);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&8], saved);
    assert!(inventory.stack(&mut host, 6).is_none());
    super::clear(&mut host, POS);
    assert_eq!(
        inventory.data(&mut host).unwrap(),
        Compound::from([(RESTORED.into(), Tag::Byte(1))])
    );
    // The stale preview must neither resurrect a voided stack nor eat an incoming stack.
    swap(&plugin, &mut host, 10, 0);
    swap(&plugin, &mut host, 10, 8);
    assert!(inventory.stack(&mut host, 0).is_none());
    let slots = &host.game.players.get(PLAYER).unwrap().slots;
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[&8], saved);
    assert_eq!(slots[&-106], batch[6]);
}

#[test]
fn trash_can_rejects_unreadable_or_rebound_slots_and_rolls_back_stale_swaps() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, inventory) = bin();
    let stack = Kind::Vanilla("minecraft:stone").stack(&host, 6).unwrap();
    let mut original = inventory.data(&mut host).unwrap();
    original.insert(
        "10".into(),
        Tag::compound([
            ("id", Tag::String("missing:legacy_item".into())),
            ("count", Tag::Int(3)),
        ]),
    );
    original.insert(
        "16".into(),
        Tag::compound([
            ("id", Tag::String("minecraft:stone".into())),
            ("count", Tag::Int(2)),
            ("components", Tag::Int(1)),
        ]),
    );
    CONTENTS
        .set(
            &mut host as &mut dyn ServerHost,
            Holder::BlockEntity(POS),
            original.clone(),
        )
        .unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(2, stack.clone());
    let unchanged = |host: &mut TrashHost| {
        assert_eq!(
            CONTENTS
                .get(&mut host.game.attachments, Holder::BlockEntity(POS))
                .unwrap(),
            original
        );
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&2], stack);
    };

    swap(&plugin, &mut host, 10, 2);
    swap(&plugin, &mut host, 16, 2);
    unchanged(&mut host);
    let resource = ItemResource::of(&stack);
    let moved = host
        .transaction(|host, tx| Ok::<_, ()>(inventory.insert(host, tx, 0, &resource, 6)))
        .unwrap();
    assert_eq!(moved, 0);
    unchanged(&mut host);

    open_bin(&mut host);
    host.backing.swap(11, 12);
    swap(&plugin, &mut host, 11, 2);
    unchanged(&mut host);
    open_bin(&mut host);
    host.ignore_write = true;
    swap(&plugin, &mut host, 11, 2);
    unchanged(&mut host);
    host.ignore_write = false;
    host.replace_on_write = true;
    let generation = host.generation;
    swap(&plugin, &mut host, 11, 2);
    assert_eq!(host.generation, generation + 1);
    unchanged(&mut host);
    host.replace_on_write = false;
    open_bin(&mut host);
    host.game.level.remove_block_entity(POS);
    host.game.level.block_entity(POS);
    assert_ne!(
        host.game.block_entity(inventory.level, POS),
        Some(inventory.entity)
    );
    swap(&plugin, &mut host, 11, 2);
    unchanged(&mut host);
}

fn portable_bin(host: &mut TrashHost) {
    let player = host.player(PLAYER).unwrap();
    let item = PORTABLE_DUSTBIN.stack(host, 1).unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(0, item);
    assert!(portable(host, player, Hand::Main));
    assert_eq!(host.backing.len(), 27);
    assert!(
        host.backing
            .iter()
            .all(|p| matches!(p, MenuSlotPlace::ModSlot { .. }))
    );
}

#[test]
fn dustbin_retains_items_until_close_and_never_saves_or_reopens_them() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, _) = bin();
    let before = host.game.attachments.to_nbt();
    portable_bin(&mut host);
    let bindings = host.backing.clone();
    let item = Kind::Vanilla("minecraft:diamond").stack(&host, 13).unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(8, item.clone());
    swap(&plugin, &mut host, 26, 8);
    assert!(
        !host
            .game
            .players
            .get(PLAYER)
            .unwrap()
            .slots
            .contains_key(&8)
    );
    assert_eq!(host.game.attachments.to_nbt(), before);
    host.shown[26] = Some(item.clone());
    let close = |host: &mut TrashHost, window| {
        plugin.menu_closed(
            host,
            &mut mod_api::MenuClosedEvent {
                uuid: PLAYER,
                window,
            },
        )
    };
    close(&mut host, WINDOW + 1);
    swap(&plugin, &mut host, 26, 40);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], item);
    swap(&plugin, &mut host, 0, 40);
    close(&mut host, WINDOW);
    assert_eq!(host.game.attachments.to_nbt(), before);
    portable_bin(&mut host);
    assert_ne!(bindings, host.backing);
    swap(&plugin, &mut host, 0, 8);
    swap(&plugin, &mut host, 26, 40);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots.len(), 1);
}

#[test]
fn dustbin_refuses_stale_bindings_and_rolls_back_each_side_of_a_swap() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host, _) = bin();
    portable_bin(&mut host);
    let stone = Kind::Vanilla("minecraft:stone").stack(&host, 3).unwrap();
    let diamond = Kind::Vanilla("minecraft:diamond").stack(&host, 7).unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .extend([(1, stone.clone()), (2, diamond.clone())]);
    host.backing.swap(1, 2);
    swap(&plugin, &mut host, 1, 1);
    host.backing.swap(1, 2);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&1], stone);
    swap(&plugin, &mut host, 1, 1);
    // The newly inserted stack has not reached this viewer's mirror yet.
    swap(&plugin, &mut host, 1, 2);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&2], diamond);
    host.shown[1] = Some(stone.clone());
    host.ignore_write = true;
    swap(&plugin, &mut host, 1, 2);
    host.ignore_write = false;
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&2], diamond);
    swap(&plugin, &mut host, 1, 2);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&2], stone);
    host.shown[1] = Some(diamond.clone());
    swap(&plugin, &mut host, 1, 1);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&1], diamond);
    swap(&plugin, &mut host, 27, 1);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&9], diamond);
}

#[test]
fn portable_provider_moves_partial_stacks_and_invalidates_old_keys_on_logout() {
    use mod_api::PlaceProvider;
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (_, mut host, _) = bin();
    portable_bin(&mut host);
    let MenuSlotPlace::ModSlot { key, .. } = host.backing[1] else {
        panic!()
    };
    let provider = menu::Portable;
    let stone = ItemResource::of(&Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap());
    assert!(provider.menu_slot_exists(&mut host, key));
    assert_eq!(provider.menu_slot_capacity(&mut host, key, &stone), 64);
    host.transaction(|host, tx| {
        assert_eq!(provider.insert(host, tx, key, &stone, 60), 60);
        assert_eq!(provider.insert(host, tx, key, &stone, 8), 4);
        assert_eq!(provider.extract(host, tx, key, &stone, 12), 12);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert!(
        host.transaction(|host, tx| {
            assert_eq!(provider.extract(host, tx, key, &stone, 64), 52);
            Err::<(), _>(())
        })
        .is_err()
    );
    assert_eq!(provider.stack(&mut host, key), stone.to_stack(52));
    logout(&mut host, PLAYER);
    assert!(!provider.menu_slot_exists(&mut host, key));
    portable_bin(&mut host);
    assert!(!provider.menu_slot_exists(&mut host, key));
}
