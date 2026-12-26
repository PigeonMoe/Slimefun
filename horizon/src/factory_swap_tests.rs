// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf, menu_ref},
        parts_installation::block_key,
    },
    Backend, BackendMut, BackendMutRef, BackendRef, BlockKey, EntityRef, MenuClickedEvent, MenuRef,
    MenuSlotBacking, PlayerDataRefusal, TransactionSeal,
    prelude::{
        BlockEntitiesHost, ConfigHost, EntitiesBackend, ItemsBackendMut, ItemsHost, KeysBackend,
        LevelsBackend, LevelsClientBackend, MenusBackend, MenusClientBackend, MenusServerHost,
        ModStateHost, ModStateServerHost, PlayersBackend, PlayersBackendMut, PlayersClientBackend,
        PlayersHost, PlayersServerHost,
    },
    testing::FakeHost,
};

const PLAYER: u128 = 0x5138;
const POS: Position = [23, 70, 8];
const WINDOW: i32 = 12;

// Real furnace attachments and player inventory share the same transaction.
// Only the menu, registry and network-facing player methods are simulated.
struct FurnaceHost {
    game: FakeHost,
    cursor_reads: std::cell::Cell<usize>,
    cursor: Option<ItemStack>,
    cursor_frames: Vec<Option<ItemStack>>,
    carrier: &'static str,
    block: BlockKey,
    backing: Vec<MenuSlotPlace>,
    shown: Vec<Option<ItemStack>>,
    pickup: Option<bool>,
    limit: Option<u32>,
    generation: u64,
    closed: bool,
    ignore_write: bool,
    replace_on_write: bool,
}

impl Host for FurnaceHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for FurnaceHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for FurnaceHost {}
impl BackendMut for FurnaceHost {}
mod_api::impl_host_areas!(
    FurnaceHost,
    except(block_entities, config, items, mod_state, players)
);
mod_api::impl_server_host_areas!(FurnaceHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(FurnaceHost, except(entities, keys, levels, menus, players));
mod_api::impl_backend_mut_areas!(FurnaceHost, except(items, players));

impl ModStateHost for FurnaceHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for FurnaceHost {
    fn transaction_open(&mut self) -> TransactionSeal {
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
        self.game.transaction_close(seal, commit);
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
}
impl ItemsBackendMut for FurnaceHost {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        if let ItemPlace::PlayerCursor { menu } = place {
            return menu.carried(self)?;
        }
        self.game.game_stack(place)
    }
    fn game_insert(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        count: u32,
        tx: &Transaction,
    ) -> Result<u32, mod_api::StackWriteError> {
        let ItemPlace::PlayerCursor { menu } = place else {
            return self.game.game_insert(place, resource, count, tx);
        };
        assert!(self.game.transaction_depth(tx).is_some());
        if self.menu(PLAYER, WINDOW) != Some(*menu)
            || self
                .cursor
                .as_ref()
                .is_some_and(|stack| !resource.matches(stack))
        {
            return Ok(0);
        }
        let have = self.cursor.as_ref().map_or(0, ItemStack::count);
        self.cursor = resource.to_stack(have + count);
        Ok(count)
    }
}
impl ConfigHost for FurnaceHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl ItemsHost for FurnaceHost {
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
impl KeysBackend for FurnaceHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(key, self.block);
        self.carrier.into()
    }
}
impl LevelsClientBackend for FurnaceHost {}
impl LevelsBackend for FurnaceHost {
    fn dimension_key_id(&self, _: mod_api::DimensionKey) -> Option<String> {
        Some("minecraft:overworld".into())
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_block(&self, level: LevelRef, pos: Position) -> Option<BlockKey> {
        (self.level_in_place(level) && pos == POS).then_some(self.block)
    }
    fn level_block_state(&self, level: LevelRef, pos: Position) -> Option<mod_api::BlockState> {
        Some(mod_api::BlockStateRecord::new(self.level_block(level, pos)?, 0).into())
    }
}
impl BlockEntitiesHost for FurnaceHost {
    fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl EntitiesBackend for FurnaceHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
}
impl PlayersHost for FurnaceHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for FurnaceHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        self.game.player_inventory_slot_empty(player, slot)
    }
    fn player_frozen_handover(&self, uuid: u128) -> Option<u128> {
        self.game.player_frozen_handover(uuid)
    }
}
impl PlayersClientBackend for FurnaceHost {}
impl PlayersBackend for FurnaceHost {
    fn player_game_mode(&self, player: PlayerRef) -> Option<mod_api::GameMode> {
        Some(if self.game.players.get(player.uuid())?.creative {
            mod_api::GameMode::Creative
        } else {
            mod_api::GameMode::Survival
        })
    }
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
impl PlayersBackendMut for FurnaceHost {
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
impl MenusServerHost for FurnaceHost {
    fn menu(&self, uuid: u128, window: i32) -> Option<MenuRef> {
        let player = self.player(uuid)?;
        (!self.closed && window == WINDOW).then(|| menu_ref(player, window, self.generation))
    }
    fn close_menu(&mut self, uuid: u128) {
        assert_eq!(uuid, PLAYER);
        self.closed = true;
    }
    fn menu_set_items(
        &mut self,
        uuid: u128,
        window: i32,
        items: Vec<Option<ItemStack>>,
    ) -> Result<(), mod_api::MenuItemsRefusal> {
        assert!(self.menu(uuid, window).is_some());
        assert!(self.game.transaction_current().is_none());
        assert_eq!(items.len(), self.backing.len());
        self.shown = items;
        Ok(())
    }
}
impl MenusClientBackend for FurnaceHost {}
impl MenusBackend for FurnaceHost {
    fn menu_carried(&self, menu: MenuRef) -> Option<Option<ItemStack>> {
        self.cursor_reads.set(self.cursor_reads.get() + 1);
        (self.menu(PLAYER, WINDOW) == Some(menu)).then(|| self.cursor.clone())
    }
    fn menu_slot_count(&self, _: MenuRef) -> Option<usize> {
        Some(self.backing.len() + 36)
    }
    fn menu_slot_backing(&self, _: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        if let Some(&place) = self.backing.get(slot) {
            return Some(MenuSlotBacking::Place(place));
        }
        let offset = slot - self.backing.len();
        (offset < 36).then(|| MenuSlotBacking::Player((offset + 9) % 36))
    }
    fn menu_slot(&self, menu: MenuRef, slot: usize) -> Option<Option<ItemStack>> {
        if let Some(shown) = self.shown.get(slot) {
            return Some(shown.clone());
        }
        let MenuSlotBacking::Player(index) = self.menu_slot_backing(menu, slot)? else {
            return None;
        };
        Some(
            self.game
                .players
                .get(PLAYER)?
                .slots
                .get(&(index as i32))
                .cloned(),
        )
    }
    fn menu_slot_gives(&self, menu: MenuRef, slot: usize) -> Option<bool> {
        match self.menu_slot_backing(menu, slot)? {
            MenuSlotBacking::Place(place) if place.is_decoration() => Some(false),
            _ => self.pickup,
        }
    }
    fn menu_slot_holds(&self, _: MenuRef, slot: usize, _: &ItemStack) -> Option<u32> {
        if self.backing.get(slot)?.allows_insertion() {
            self.limit
        } else {
            Some(0)
        }
    }
}

fn furnace() -> (FurnaceHost, FactoryViewers, Storage) {
    machine_menu("ELECTRIC_FURNACE")
}

fn machine_menu(id: &str) -> (FurnaceHost, FactoryViewers, Storage) {
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:iron_ore",
                "minecraft:iron_ingot",
                "minecraft:sand",
            ]
            .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    let level = game.level.level();
    let furnace = ElectricMachine::for_item(id).unwrap();
    let storage = furnace.storage(level, POS);
    if !storage.plain {
        game.level.block_entity(POS);
    }
    let entity = game.block_entity(level, POS);
    network_runtime::Networks::default().bind_fixture_node(
        &mut game,
        level,
        POS,
        furnace.id,
        &toml::Table::new(),
        true,
    );
    let player = game.join(PLAYER, 13);
    let key = format!("slimefun:{}", furnace.research.id);
    player.persistent_data.insert(
        "PlayerPersisted".into(),
        Tag::compound([(key.as_str(), Tag::Byte(1))]),
    );
    let size = if furnace.reactor_menu() { 54 } else { 45 };
    let mut backing = vec![MenuSlotPlace::Decoration; size];
    for (slot, &raw) in furnace.menu_slots().iter().enumerate() {
        backing[raw] = furnace.backing(block_key(0), storage, entity, slot);
    }
    let mut host = FurnaceHost {
        cursor_reads: Default::default(),
        cursor: Kind::Vanilla("minecraft:sand").stack(&game, 1),
        cursor_frames: Vec::new(),
        game,
        carrier: furnace.carrier,
        block: block_key(0),
        shown: vec![None; size],
        pickup: Some(true),
        limit: Some(64),
        backing,
        generation: 1,
        closed: false,
        ignore_write: false,
        replace_on_write: false,
    };
    let viewers = FactoryViewers::default();
    let view = ViewState::read(&mut host, storage, furnace, &Compound::new());
    viewers.0.lock().unwrap().insert(
        PLAYER,
        Viewer {
            furnace,
            storage,
            entity,
            window: WINDOW,
            view,
        },
    );
    (host, viewers, storage)
}

#[test]
fn assembler_paper_buttons_use_non_mouse_clicks_without_reversing_offset_or_swapping() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = machine_menu("IRON_GOLEM_ASSEMBLER");
    let sand = Kind::Vanilla("minecraft:sand").stack(&host, 7).unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(1, sand.clone());
    let action = |host: &mut FurnaceHost, slot, mode, button| {
        viewers.clicked(
            &Guide::default(),
            host,
            &MenuClickedEvent {
                uuid: PLAYER,
                window: WINDOW,
                slot,
                mode,
                button,
            },
        );
        assert!(!host.closed);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&1], sand);
        assemblers::Controls::read(&data_at(host, storage).unwrap())
    };
    let mut expected = assemblers::Controls::read(&Compound::new());
    for (mode, button) in [(2, 9), (2, 39), (3, 0), (4, 2), (5, 0), (6, 2), (7, 0)] {
        assert_eq!(action(&mut host, 22, mode, button), expected);
    }
    let input = ElectricMachine::for_item("IRON_GOLEM_ASSEMBLER")
        .unwrap()
        .menu_slots()[0];
    host.backing.swap(input, 22);
    assert_eq!(action(&mut host, 22, 2, 1), expected);
    host.backing.swap(input, 22);
    for (mode, button) in [
        (2, 1),
        (2, 40),
        (3, 2),
        (4, 0),
        (4, 1),
        (6, 0),
        (6, 1),
        (0, 1),
        (1, 1),
    ] {
        for slot in [22, 31] {
            let right = matches!(mode, 0 | 1) && button == 1;
            expected = expected.click(slot, i32::from(right)).unwrap();
            assert_eq!(
                action(&mut host, slot, mode, button),
                expected,
                "{slot} {mode}/{button}"
            );
        }
    }
}

#[test]
fn reactor_paper_focus_responds_once_per_button_click_and_rejects_drag_or_stale_window() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = machine_menu("NUCLEAR_REACTOR");
    let mut production =
        network_runtime::reactor_production(&mut host, storage.level, POS).unwrap();
    for (mode, button, window) in [
        (2, 8, WINDOW - 1),
        (5, 0, WINDOW),
        (2, 40, WINDOW),
        (3, 2, WINDOW),
        (4, 1, WINDOW),
        (6, 1, WINDOW),
    ] {
        viewers.clicked(
            &Guide::default(),
            &mut host,
            &MenuClickedEvent {
                uuid: PLAYER,
                window,
                slot: 4,
                mode,
                button,
            },
        );
        if window == WINDOW && mode != 5 {
            production = !production;
        }
        assert!(!host.closed);
        assert_eq!(
            network_runtime::reactor_production(&mut host, storage.level, POS),
            Some(production)
        );
    }
}

fn click(host: &mut FurnaceHost, viewers: &FactoryViewers, window: i32, slot: i32, button: i32) {
    viewers.clicked(
        &Guide::default(),
        host,
        &MenuClickedEvent {
            uuid: PLAYER,
            window,
            slot: slot as _,
            button: button as _,
            mode: 2,
        },
    );
}

// Bind the same handler as factory::register so a MenuSlot extraction has
// to debit the persistent furnace attachment, independently of the mirror.
struct FurnaceParts(Arc<Mutex<Option<BlockKey>>>);

#[mod_api::__subscriptions]
impl mod_api::Hooks for FurnaceParts {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let furnace = ElectricMachine::for_item("ELECTRIC_FURNACE").unwrap();
        let block = registrar.block_key(furnace.carrier);
        *self.0.lock().unwrap() = Some(block);
        registrar.block_capability_before_game(
            &ITEMS,
            &block,
            move |_, pos, side, _, entity, offer| {
                if pos == POS && side.is_none() && entity.is_some() {
                    offer.offer(move |_, at| {
                        Box::new(MachineInventory {
                            storage: furnace.storage(at.level, at.pos),
                            slot_keys: furnace.slot_keys(),
                            size: furnace.slot_count(),
                        })
                    });
                }
            },
        );
    }
}

fn with_furnace_output(
    test: impl FnOnce(&mut FurnaceHost, &FactoryViewers, Storage, ItemResource),
) {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let key = Arc::new(Mutex::new(None));
    mod_api::__private::part_tests::install_parts_fixture(&[mod_api::ModEntry::new(
        "furnace_fixture",
        Box::new(FurnaceParts(key.clone())),
    )])
    .unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = furnace();
    host.block = key.lock().unwrap().unwrap();
    host.cursor = None;
    let mut ingots = Kind::Vanilla("minecraft:iron_ingot")
        .stack(&host, 8)
        .unwrap();
    ingots
        .set_components(Compound::from([
            (
                "minecraft:custom_name".into(),
                Tag::String("Batch 3".into()),
            ),
            ("minecraft:max_stack_size".into(), Tag::Int(16)),
        ]))
        .unwrap();
    let mut data = Compound::new();
    assert!(write_stack(&host, &mut data, 2, Some(ingots.clone())));
    assert!(save(&mut host, storage, data));
    let product = ItemResource::of(&ingots);
    host.shown[24] = Some(ingots);
    // Same visible stack, but this one is a progress icon, never a source.
    host.shown[22] = product.to_stack(1);
    test(&mut host, &viewers, storage, product);
}

fn cursor_key(host: &mut FurnaceHost, viewers: &FactoryViewers, slot: i32, mode: i32, button: i32) {
    viewers.clicked(
        &Guide::default(),
        host,
        &MenuClickedEvent {
            uuid: PLAYER,
            window: WINDOW,
            slot,
            mode,
            button,
        },
    );
    assert!(!host.closed);
    assert!(host.cursor_frames.is_empty());
}

#[test]
fn furnace_creative_clone_keeps_component_limits_and_never_copies_buttons() {
    with_furnace_output(|host, viewers, storage, product| {
        let saved = data_at(host, storage).unwrap();
        let shown = host.shown.clone();
        cursor_key(host, viewers, 24, 3, 2);
        assert!(host.cursor.is_none());
        host.game.players.get_mut(PLAYER).unwrap().creative = true;
        for raw in [22, 19, 25] {
            cursor_key(host, viewers, raw, 3, 2);
            assert!(host.cursor.is_none());
        }
        cursor_key(host, viewers, 24, 3, 2);
        assert_eq!(host.cursor, product.to_stack(16));
        assert_eq!(host.shown, shown);
        assert_eq!(data_at(host, storage).unwrap(), saved);
        assert!(host.game.players.get(PLAYER).unwrap().slots.is_empty());
    });
}

#[test]
fn furnace_double_click_sweeps_results_from_empty_inputs_or_player_slots_only() {
    with_furnace_output(|host, viewers, storage, product| {
        let saved = data_at(host, storage).unwrap();
        host.cursor = product.to_stack(12);
        // ChestMenuUtils' output handler forbids starting with a carried
        // stack, even if the clicked output is empty. The icon is also inert.
        for raw in [25, 24, 22] {
            cursor_key(host, viewers, raw, 6, 0);
            assert_eq!(host.cursor, product.to_stack(12));
            assert_eq!(data_at(host, storage).unwrap(), saved);
        }
        cursor_key(host, viewers, 19, 6, 0);
        assert_eq!(host.cursor, product.to_stack(16));
        let data = data_at(host, storage).unwrap();
        assert_eq!(stack_in(host, &data, 2), product.to_stack(4));
        assert_eq!(host.shown[24], product.to_stack(4));
        host.cursor = product.to_stack(1);
        cursor_key(host, viewers, 45, 6, 1);
        assert_eq!(host.cursor, product.to_stack(5));
        let data = data_at(host, storage).unwrap();
        assert!(stack_in(host, &data, 2).is_none());
        assert!(host.shown[24].is_none());
        assert_eq!(host.shown[22], product.to_stack(1));
    });
}

#[test]
fn furnace_double_click_rolls_back_outputs_when_player_write_fails_or_window_changes() {
    with_furnace_output(|host, viewers, storage, product| {
        let saved = data_at(host, storage).unwrap();
        let shown = host.shown.clone();
        let player = host.game.players.get_mut(PLAYER).unwrap();
        player.slots.insert(9, product.to_stack(4).unwrap());
        let before = player.slots.clone();
        host.cursor = product.to_stack(1);
        for replace in [false, true] {
            host.ignore_write = !replace;
            host.replace_on_write = replace;
            cursor_key(host, viewers, 20, 6, 0);
            assert_eq!(host.cursor, product.to_stack(1));
            assert_eq!(host.shown, shown);
            assert_eq!(data_at(host, storage).unwrap(), saved);
            assert_eq!(host.game.players.get(PLAYER).unwrap().slots, before);
        }
        // The callback actually replaced the menu after extraction.
        assert_eq!(host.generation, 2);
    });
}

#[test]
fn furnace_throw_checks_cursor_on_input_output_and_player_slots_only() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = furnace();
    let product = Kind::Vanilla("minecraft:iron_ingot")
        .stack(&host, 8)
        .unwrap();
    let mut data = Compound::new();
    assert!(write_stack(&host, &mut data, 2, Some(product)));
    assert!(save(&mut host, storage, data.clone()));
    let press = |host: &mut FurnaceHost, slot, button| {
        viewers.clicked(
            &Guide::default(),
            host,
            &MenuClickedEvent {
                uuid: PLAYER,
                window: WINDOW,
                slot,
                mode: 4,
                button,
            },
        );
    };
    press(&mut host, 22, 0); // Progress icon
    press(&mut host, 24, 2);
    host.backing.swap(24, 25);
    press(&mut host, 24, 1);
    host.backing.swap(24, 25);
    assert_eq!(host.cursor_reads.get(), 0);
    for (n, (slot, button)) in [(19, 0), (24, 1), (45, 0), (80, 1)].into_iter().enumerate() {
        press(&mut host, slot, button);
        assert_eq!(host.cursor_reads.get(), n + 1);
        assert_eq!(data_at(&mut host, storage).unwrap(), data);
    }
    host.game.level.remove_block_entity(POS);
    press(&mut host, 24, 1);
    assert!(host.closed);
    assert_eq!(host.cursor_reads.get(), 4);
}

#[test]
fn unguarded_reactor_and_experience_slots_still_allow_hotkey_takes_with_a_cursor() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (id, storage_slot, raw) in [
        ("XP_COLLECTOR", 0, 12),
        ("NUCLEAR_REACTOR", 6, 40),
        ("REACTOR_ACCESS_PORT", 6, 40),
    ] {
        let (mut host, viewers, storage) = machine_menu(id);
        let before = host.cursor.clone();
        assert!(before.is_some());
        let item = Kind::Vanilla("minecraft:iron_ingot")
            .stack(&host, 3)
            .unwrap();
        let mut data = Compound::new();
        assert!(write_stack(
            &host,
            &mut data,
            storage_slot,
            Some(item.clone())
        ));
        assert!(save(&mut host, storage, data));
        host.shown[raw] = Some(item.clone());
        assert!(!host.backing[raw].allows_insertion());
        click(&mut host, &viewers, WINDOW, raw as i32, 0);
        assert_eq!(
            host.game.players.get(PLAYER).unwrap().slots.get(&0),
            Some(&item),
            "{id}"
        );
        let after = data_at(&mut host, storage).unwrap();
        assert!(stack_in(&host, &after, storage_slot).is_none());
        assert_eq!(host.cursor, before);
    }
}

#[test]
fn furnace_menu_swaps_hotbar_and_offhand_without_allowing_output_deposits() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = furnace();
    let mut ore = Kind::Vanilla("minecraft:iron_ore")
        .stack(&host, 13)
        .unwrap();
    ore.set_components(Compound::from([(
        "minecraft:custom_name".into(),
        Tag::String("Batch 3".into()),
    )]))
    .unwrap();
    let sand = Kind::Vanilla("minecraft:sand").stack(&host, 7).unwrap();
    let ingots = Kind::Vanilla("minecraft:iron_ingot")
        .stack(&host, 6)
        .unwrap();
    let mut data = Compound::new();
    assert!(write_stack(&host, &mut data, 2, Some(ingots.clone())));
    assert!(save(&mut host, storage, data));
    host.shown[24] = Some(ingots.clone());
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .extend([(3, ore.clone()), (-106, sand.clone())]);
    let machine = |host: &mut FurnaceHost, index| {
        let saved = data_at(host, storage).unwrap();
        stack_in(host, &saved, index)
    };
    click(&mut host, &viewers, WINDOW, 19, 3);
    assert_eq!(machine(&mut host, 0), Some(ore.clone()));
    host.shown[19] = Some(ore.clone());
    assert!(
        !host
            .game
            .players
            .get(PLAYER)
            .unwrap()
            .slots
            .contains_key(&3)
    );
    click(&mut host, &viewers, WINDOW, 19, 40);
    assert_eq!(machine(&mut host, 0), Some(sand.clone()));
    host.shown[19] = Some(sand.clone());
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], ore);
    click(&mut host, &viewers, WINDOW, 24, 40);
    assert_eq!(machine(&mut host, 2), Some(ingots.clone()));
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], ore);
    click(&mut host, &viewers, WINDOW, 19, 3);
    assert_eq!(machine(&mut host, 0), None);
    click(&mut host, &viewers, WINDOW, 20, 40);
    for button in [0, 40] {
        click(&mut host, &viewers, WINDOW, 24, button);
        assert_eq!(machine(&mut host, 2), Some(ingots.clone()));
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots.len(), 1);
    }
    host.cursor = None;
    click(&mut host, &viewers, WINDOW, 24, 40);
    assert_eq!(machine(&mut host, 1), Some(ore));
    assert_eq!(machine(&mut host, 2), None);
    let player = host.game.players.get(PLAYER).unwrap();
    assert_eq!(player.slots, BTreeMap::from([(3, sand), (-106, ingots)]));
    assert!(player.given.is_empty());
    assert!(!host.closed);
}

#[test]
fn furnace_swaps_require_exact_mirror_pickup_and_full_slot_capacity() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = furnace();
    let ore = Kind::Vanilla("minecraft:iron_ore").stack(&host, 6).unwrap();
    let sand = Kind::Vanilla("minecraft:sand").stack(&host, 8).unwrap();
    let mut data = Compound::new();
    assert!(write_stack(&host, &mut data, 0, Some(ore.clone())));
    assert!(save(&mut host, storage, data.clone()));
    let before = BTreeMap::from([(-106, sand.clone())]);
    host.game.players.get_mut(PLAYER).unwrap().slots = before.clone();
    let refuse = |host: &mut FurnaceHost| {
        click(host, &viewers, WINDOW, 19, 40);
        assert_eq!(data_at(host, storage).unwrap(), data);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots, before);
    };
    refuse(&mut host); // The slot still looks empty.
    host.shown[19] = ItemResource::of(&ore).to_stack(5);
    refuse(&mut host);
    host.shown[19] = Some(ore.clone());
    for pickup in [None, Some(false)] {
        host.pickup = pickup;
        refuse(&mut host);
    }
    host.pickup = Some(true);
    for limit in [None, Some(0), Some(7)] {
        host.limit = limit;
        refuse(&mut host);
    }
    host.limit = Some(8);
    click(&mut host, &viewers, WINDOW, 19, 40);
    let after = data_at(&mut host, storage).unwrap();
    assert_eq!(stack_in(&host, &after, 0), Some(sand));
    let player = host.game.players.get(PLAYER).unwrap();
    assert_eq!(player.slots, BTreeMap::from([(-106, ore)]));
    assert!(player.given.is_empty());
}

#[test]
fn furnace_menu_protects_decorations_unreadable_slots_and_replaced_machines() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, viewers, storage) = furnace();
    let sand = Kind::Vanilla("minecraft:sand").stack(&host, 8).unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(2, sand.clone());
    let saved = Compound::from([("19".into(), Tag::String("unreadable".into()))]);
    assert!(save(&mut host, storage, saved.clone()));
    let unchanged = |host: &mut FurnaceHost| {
        assert_eq!(data_at(host, storage).unwrap(), saved);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&2], sand);
    };
    for (window, slot) in [(WINDOW, 22), (WINDOW, 19), (WINDOW, 25), (WINDOW - 1, 20)] {
        click(&mut host, &viewers, window, slot, 2);
        unchanged(&mut host);
    }
    host.backing.swap(19, 20);
    click(&mut host, &viewers, WINDOW, 20, 2);
    unchanged(&mut host);
    host.backing.swap(19, 20);
    host.ignore_write = true;
    click(&mut host, &viewers, WINDOW, 20, 2);
    unchanged(&mut host);
    host.ignore_write = false;
    host.replace_on_write = true;
    click(&mut host, &viewers, WINDOW, 20, 2);
    assert_eq!(host.generation, 2);
    unchanged(&mut host);
    assert!(!host.closed);
    host.game.level.remove_block_entity(POS);
    host.game.level.block_entity(POS);
    click(&mut host, &viewers, WINDOW, 20, 2);
    assert!(host.closed);
    unchanged(&mut host);
}
