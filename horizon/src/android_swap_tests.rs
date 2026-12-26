// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf, menu_ref},
        parts_installation::block_key,
    },
    Backend, BackendMut, BackendMutRef, BackendRef, BlockKey, EntityRef, Hooks, Identifier,
    ItemKey, MenuClickedEvent, MenuRef, MenuSlotBacking, PlayerDataRefusal, StackWriteError,
    Transaction, TransactionSeal,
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

// Real Android attachments and player inventory share the same transaction.
// Only the menu, registry and network-facing player methods are simulated.
struct RobotHost {
    game: FakeHost,
    cursor: Option<ItemStack>,
    cursor_reads: std::cell::Cell<usize>,
    backing: Vec<MenuSlotPlace>,
    generation: u64,
    closed: bool,
    ignore_write: bool,
    replace_on_write: bool,
    unknown_fuel: bool,
    shown: Vec<Option<ItemStack>>,
}

impl Host for RobotHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for RobotHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for RobotHost {}
impl BackendMut for RobotHost {}
mod_api::impl_host_areas!(
    RobotHost,
    except(block_entities, config, items, mod_state, players)
);
mod_api::impl_server_host_areas!(RobotHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(RobotHost, except(entities, keys, levels, menus, players));
mod_api::impl_backend_mut_areas!(RobotHost, except(players));

impl ModStateHost for RobotHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for RobotHost {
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
impl ConfigHost for RobotHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl ItemsHost for RobotHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        if self.unknown_fuel && id.path() == "coal" {
            return None;
        }
        self.game.item_key(id)
    }
    fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
        self.game.max_stack_size(item)
    }
    fn item_default_component(&self, item: ItemKey, component: &str) -> Option<Tag> {
        self.game.item_default_component(item, component)
    }
}
impl KeysBackend for RobotHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(key, block_key(0));
        "minecraft:player_head".into()
    }
}
impl LevelsClientBackend for RobotHost {}
impl LevelsBackend for RobotHost {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_block(&self, level: LevelRef, pos: Position) -> Option<BlockKey> {
        (self.level_in_place(level) && pos == POS).then(|| block_key(0))
    }
}
impl BlockEntitiesHost for RobotHost {
    fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl EntitiesBackend for RobotHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
}
impl PlayersHost for RobotHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for RobotHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        self.game.player_inventory_slot_empty(player, slot)
    }
    fn permission_query_read(
        &self,
        node: &mod_api::PermissionNode,
        _: u128,
        _: &[mod_api::PermissionContext],
    ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
        assert_eq!(node.name, crate::command_permissions::ANDROID_BYPASS);
        Ok(mod_api::PermissionRead {
            value: mod_api::PermissionValue::Boolean(false),
            builtin: false,
        })
    }
    fn player_frozen_handover(&self, uuid: u128) -> Option<u128> {
        self.game.player_frozen_handover(uuid)
    }
}
impl PlayersClientBackend for RobotHost {}
impl PlayersBackend for RobotHost {
    fn player_client_language(&self, _: PlayerRef) -> Option<String> {
        Some("en_us".into())
    }
    fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
        None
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
impl PlayersBackendMut for RobotHost {
    fn player_tell(&mut self, _: PlayerRef, _: Text) -> Result<bool, mod_api::TextFormError> {
        Ok(true)
    }
    fn player_back_mod_menu_slots_with_empty_cursor(
        &mut self,
        player: PlayerRef,
        window: i32,
        places: Vec<MenuSlotPlace>,
        outputs: Vec<usize>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        assert_eq!(outputs, [20, 21, 22, 29, 30, 31]);
        self.player_back_mod_menu_slots(player, window, places)
    }
    fn player_back_mod_menu_slots(
        &mut self,
        _: PlayerRef,
        _: i32,
        places: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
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
impl MenusServerHost for RobotHost {
    fn open_block_inventory_menu(
        &mut self,
        _: PlayerRef,
        _: BlockEntityRef,
        rows: u8,
        _: Text,
        items: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, StackWriteError> {
        assert_eq!(usize::from(rows) * 9, items.len());
        self.shown = items;
        Ok(Some(WINDOW))
    }
    fn menu_set_items(
        &mut self,
        _: u128,
        _: i32,
        items: Vec<Option<ItemStack>>,
    ) -> Result<(), mod_api::MenuItemsRefusal> {
        assert!(self.game.transaction_current().is_none());
        self.shown = items;
        Ok(())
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
impl MenusClientBackend for RobotHost {}
impl MenusBackend for RobotHost {
    fn menu_carried(&self, _: MenuRef) -> Option<Option<ItemStack>> {
        self.cursor_reads.set(self.cursor_reads.get() + 1);
        Some(self.cursor.clone())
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

fn robot() -> (crate::Slimefun, RobotHost) {
    let plugin = crate::Slimefun::default();
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:coal",
                "minecraft:diamond",
                "minecraft:stone",
                "minecraft:player_head",
                "minecraft:paper",
                "minecraft:gray_stained_glass_pane",
                "minecraft:orange_stained_glass_pane",
            ]
            .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    let level = game.level.level();
    game.level.block_entity(POS);
    let mut host = RobotHost {
        cursor_reads: Default::default(),
        cursor: Kind::Vanilla("minecraft:stone").stack(&game, 1),
        game,
        backing: Vec::new(),
        shown: Vec::new(),
        generation: 1,
        closed: false,
        ignore_write: false,
        replace_on_write: false,
        unknown_fuel: false,
    };
    let mut products = Kind::Vanilla("minecraft:diamond").stack(&host, 4).unwrap();
    products
        .set_components(Compound::from([(
            "minecraft:custom_name".into(),
            Tag::String("Miner".into()),
        )]))
        .unwrap();
    let coal = Kind::Vanilla("minecraft:coal").stack(&host, 15).unwrap();
    let stone = Kind::Vanilla("minecraft:stone").stack(&host, 7).unwrap();
    let metadata = toml::Table::from_iter([
        (
            "owner".to_owned(),
            toml::Value::String(crate::pm_profile::uuid_string(PLAYER)),
        ),
        ("fuel".to_owned(), toml::Value::String("23".into())),
    ]);
    network_runtime::Networks::default().bind_fixture_node(
        &mut host,
        level,
        POS,
        "PROGRAMMABLE_ANDROID",
        &metadata,
        true,
    );
    android_machine::restore_paper(
        &mut host,
        POS,
        &metadata,
        Some(BTreeMap::from([(43, coal), (31, products)])),
    )
    .unwrap();
    let player = host.game.join(PLAYER, 12);
    player.slots.insert(8, stone);
    player.persistent_data.insert(
        "PlayerPersisted".into(),
        Tag::compound([("slimefun:programmable_androids", Tag::Byte(1))]),
    );
    let player = host.player(PLAYER).unwrap();
    assert!(
        plugin
            .androids
            .use_at(&plugin.guide, &mut host, player, level, POS)
    );
    assert_eq!(host.backing.len(), 54);
    (plugin, host)
}

fn swap(plugin: &crate::Slimefun, host: &mut RobotHost, slot: i32, button: i32) {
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
fn android_throw_checks_cursor_for_main_storage_but_not_the_editor_or_controls() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = robot();
    let before = host.game.attachments.to_nbt();
    let press = |host: &mut RobotHost, slot, button| {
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
    host.backing.swap(31, 30);
    press(&mut host, 31, 0);
    host.backing.swap(31, 30);
    press(&mut host, 34, 1);
    assert_eq!(host.cursor_reads.get(), 0);
    for (n, (slot, button)) in [(43, 0), (31, 1), (54, 0), (89, 1)].into_iter().enumerate() {
        press(&mut host, slot, button);
        assert_eq!(host.cursor_reads.get(), n + 1);
        assert_eq!(host.game.attachments.to_nbt(), before);
    }
    press(&mut host, 16, 1); // Q still activates the memory button.
    assert_eq!(host.shown.len(), 9);
    press(&mut host, 9, 0);
    press(&mut host, 43, 1);
    assert_eq!(host.cursor_reads.get(), 4);
    assert_eq!(host.shown.len(), 9);
}

#[test]
fn android_number_and_offhand_keys_swap_fuel_and_only_take_from_output() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = robot();
    let level = host.game.level.level();
    let original = host.game.players.get(PLAYER).unwrap().slots.clone();
    let fuel = host.shown[43].clone().unwrap();
    let product = host.shown[31].clone().unwrap();
    let before = host.game.attachments.to_nbt();
    for slot in [34, 19, 20, 31, 90, -999] {
        swap(&plugin, &mut host, slot, 8);
        assert!(!host.closed);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots, original);
        assert_eq!(host.game.attachments.to_nbt(), before);
    }
    swap(&plugin, &mut host, 43, 8);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&8], fuel);
    assert_eq!(host.shown[43].as_ref(), Some(&original[&8]));
    host.cursor = Some(product.clone());
    for button in [0, 40] {
        swap(&plugin, &mut host, 31, button);
        assert_eq!(host.shown[31].as_ref(), Some(&product));
        assert_eq!(host.cursor.as_ref(), Some(&product));
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots.len(), 1);
    }
    host.cursor = None;
    swap(&plugin, &mut host, 31, 40);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], product);
    assert!(host.shown[31].is_none());
    let current = android_machine::data(&mut host, level, POS).unwrap();
    assert_eq!(current.fuel, 23.0);
    assert!(current.paused);
    assert!(android_machine::slot(&host, &current, 5).is_none());
    assert_eq!(
        android_machine::slot(&host, &current, FUEL).as_ref(),
        Some(&original[&8])
    );
    // The lower inventory uses ChestMenu order; 54 maps to inventory slot 9.
    swap(&plugin, &mut host, 54, 40);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&9], product);
    assert!(
        !host
            .game
            .players
            .get(PLAYER)
            .unwrap()
            .slots
            .contains_key(&-106)
    );
}

#[test]
fn android_swap_refreshes_stale_fuel_before_exchanging_any_stack() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = robot();
    let original = host.game.players.get(PLAYER).unwrap().slots.clone();
    let fuel = host.shown[43].take().unwrap();
    let before = host.game.attachments.to_nbt();
    swap(&plugin, &mut host, 43, 8);
    assert_eq!(host.game.attachments.to_nbt(), before);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots, original);
    assert_eq!(host.shown[43].as_ref(), Some(&fuel));
    swap(&plugin, &mut host, 43, 8);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&8], fuel);
    assert_eq!(host.shown[43].as_ref(), Some(&original[&8]));
}

#[test]
fn android_paper_buttons_use_keyboard_drop_middle_and_double_without_deleting_or_swapping() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = robot();
    let level = host.game.level.level();
    let original = host.game.players.get(PLAYER).unwrap().slots.clone();
    let machine = |host: &mut RobotHost| android_machine::data(host, level, POS).unwrap();
    let script = machine(&mut host).script;
    let click = |host: &mut RobotHost, slot, mode, button| {
        plugin.menu_clicked(
            host,
            &mut MenuClickedEvent {
                uuid: PLAYER,
                window: WINDOW,
                slot,
                button,
                mode,
            },
        );
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots, original);
    };
    for (mode, button) in [(2, 9), (2, 39), (3, 0), (4, 2), (5, 0), (6, 2), (7, 0)] {
        click(&mut host, 15, mode, button);
        assert!(!host.closed && machine(&mut host).paused);
    }
    host.backing.swap(15, 43);
    click(&mut host, 15, 2, 8);
    assert!(!host.closed && machine(&mut host).paused);
    host.backing.swap(15, 43);
    click(&mut host, 16, 2, 40); // F opens the memory menu
    assert_eq!(host.shown.len(), 9);
    click(&mut host, 1, 3, 2); // middle opens the existing script
    assert!(matches!(
        plugin.androids.views.lock().unwrap()[&PLAYER].screen,
        Screen::Script(_)
    ));
    click(&mut host, 1, 2, 1); // key 2 edits instead of deleting
    assert_eq!(host.shown.len(), 18);
    assert_eq!(machine(&mut host).script, script);
    click(&mut host, 10, 4, 1); // Ctrl+Q selects WAIT
    assert_eq!(machine(&mut host).script.source(), "START-WAIT-REPEAT");
    click(&mut host, 1, 6, 1); // double click edits instead of deleting
    assert_eq!(host.shown.len(), 18);
    assert_eq!(machine(&mut host).script.source(), "START-WAIT-REPEAT");
    click(&mut host, 9, 4, 0); // Q selects Do Nothing
    assert_eq!(machine(&mut host).script.source(), "START-REPEAT");
    click(&mut host, 0, 6, 0);
    assert_eq!(host.shown.len(), 54);
    click(&mut host, 15, 2, 8);
    assert!(host.closed && !machine(&mut host).paused);
}

#[test]
fn android_swaps_check_the_backing_owner_saved_stack_and_commit_before_moving_items() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (plugin, mut host) = robot();
    let before = host.game.attachments.to_nbt();
    let original = host.game.players.get(PLAYER).unwrap().slots.clone();
    let check = |host: &mut RobotHost| {
        swap(&plugin, host, 43, 8);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots, original);
        assert_eq!(host.game.attachments.to_nbt(), before);
    };
    let main = plugin.androids.views.lock().unwrap()[&PLAYER].clone();
    plugin
        .androids
        .views
        .lock()
        .unwrap()
        .get_mut(&PLAYER)
        .unwrap()
        .screen = Screen::Script(Script::default());
    check(&mut host);
    plugin.androids.views.lock().unwrap().insert(PLAYER, main);
    host.backing.swap(31, 43);
    check(&mut host);
    host.backing.swap(31, 43);
    host.unknown_fuel = true;
    check(&mut host);
    host.unknown_fuel = false;
    host.ignore_write = true;
    check(&mut host);
    host.ignore_write = false;
    host.replace_on_write = true;
    check(&mut host);
    assert_eq!(host.generation, 2);
    host.replace_on_write = false;
    let level = host.game.level.level();
    let mut changed = android_machine::data(&mut host, level, POS).unwrap();
    changed.owner = PLAYER + 1;
    assert!(android_machine::save(&mut host, POS, changed));
    swap(&plugin, &mut host, 43, 8);
    assert!(host.closed);
    assert_eq!(host.game.players.get(PLAYER).unwrap().slots, original);
    assert_eq!(
        android_machine::data(&mut host, level, POS).unwrap().owner,
        PLAYER + 1
    );
}
