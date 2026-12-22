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
        BlockEntitiesHost, ConfigHost, EntitiesBackend, ItemsHost, KeysBackend, LevelsBackend,
        LevelsClientBackend, MenusBackend, MenusClientBackend, MenusServerHost, ModStateHost,
        ModStateServerHost, PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersHost,
        PlayersServerHost,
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
    carrier: &'static str,
    backing: Vec<MenuSlotPlace>,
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
mod_api::impl_backend_mut_areas!(FurnaceHost, except(players));

impl ModStateHost for FurnaceHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for FurnaceHost {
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
        assert_eq!(key, block_key(0));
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
        (self.level_in_place(level) && pos == POS).then(|| block_key(0))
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
    fn player_frozen_handover(&self, uuid: u128) -> Option<u128> {
        self.game.player_frozen_handover(uuid)
    }
}
impl PlayersClientBackend for FurnaceHost {}
impl PlayersBackend for FurnaceHost {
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
}
impl MenusClientBackend for FurnaceHost {}
impl MenusBackend for FurnaceHost {
    fn menu_carried(&self, _: MenuRef) -> Option<Option<ItemStack>> {
        self.cursor_reads.set(self.cursor_reads.get() + 1);
        let id = Identifier::parse("minecraft:sand").unwrap();
        Some(Some(ItemStack::of(self.item_key(&id).unwrap())))
    }
    fn menu_slot_count(&self, _: MenuRef) -> Option<usize> {
        Some(self.backing.len() + 36)
    }
    fn menu_slot_backing(&self, _: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        Some(MenuSlotBacking::Place(self.backing.get(slot)?.clone()))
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
        game,
        carrier: furnace.carrier,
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
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], ore);
    click(&mut host, &viewers, WINDOW, 24, 40);
    assert_eq!(machine(&mut host, 2), Some(ingots.clone()));
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], ore);
    click(&mut host, &viewers, WINDOW, 19, 3);
    assert_eq!(machine(&mut host, 0), None);
    click(&mut host, &viewers, WINDOW, 20, 40);
    click(&mut host, &viewers, WINDOW, 24, 40);
    assert_eq!(machine(&mut host, 1), Some(ore));
    assert_eq!(machine(&mut host, 2), None);
    let player = host.game.players.get(PLAYER).unwrap();
    assert_eq!(player.slots, BTreeMap::from([(3, sand), (-106, ingots)]));
    assert!(player.given.is_empty());
    assert!(!host.closed);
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
