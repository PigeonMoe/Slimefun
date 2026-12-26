// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use super::*;
use crate::{guide::Guide, items::Kind};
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
use mod_api::{Host, Identifier, ItemKey};

const PLAYER: u128 = 0x5428;
const POS: Position = [23, 70, 8];
const WINDOW: i32 = 12;

enum Opening {
    Allow,
    Deny,
    EditCargo,
    FailBinding,
    ReplaceWindow,
}

// Cargo node attachments and player inventory share the same transaction.
// Only the menu, registry and network-facing player methods are simulated.
struct CargoHost {
    game: FakeHost,
    cursor_reads: std::cell::Cell<usize>,
    backing: Vec<MenuSlotPlace>,
    shown: Vec<Option<ItemStack>>,
    refreshes: usize,
    generation: u64,
    closed: bool,
    opening: Opening,
    bypass: Result<bool, mod_api::PermissionError>,
    deny_interact: bool,
    checks: usize,
    messages: Vec<String>,
    ignore_write: bool,
    replace_on_write: bool,
}

impl Host for CargoHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for CargoHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for CargoHost {}
impl BackendMut for CargoHost {}
mod_api::impl_host_areas!(
    CargoHost,
    except(block_entities, config, items, mod_state, players)
);
mod_api::impl_server_host_areas!(CargoHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(CargoHost, except(entities, keys, levels, menus, players));
mod_api::impl_backend_mut_areas!(CargoHost, except(players));

impl ModStateHost for CargoHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for CargoHost {
    fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
        assert_eq!(topic, "slimefun:interact_block");
        let data: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(data["position"], serde_json::json!(POS));
        assert_eq!(data["dimension"], "minecraft:overworld");
        self.checks += 1;
        self.deny_interact
    }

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
impl ConfigHost for CargoHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl ItemsHost for CargoHost {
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
impl KeysBackend for CargoHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(key, block_key(0));
        "minecraft:player_wall_head".into()
    }
}
impl LevelsClientBackend for CargoHost {}
impl LevelsBackend for CargoHost {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_block(&self, level: LevelRef, pos: Position) -> Option<BlockKey> {
        (self.level_in_place(level) && pos == POS).then(|| block_key(0))
    }
}
impl BlockEntitiesHost for CargoHost {
    fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl EntitiesBackend for CargoHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
}
impl PlayersHost for CargoHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for CargoHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        self.game.player_inventory_slot_empty(player, slot)
    }
    fn permission_query_read(
        &self,
        node: &mod_api::PermissionNode,
        uuid: u128,
        _: &[mod_api::PermissionContext],
    ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
        assert_eq!(uuid, PLAYER);
        assert_eq!(node.name, "slimefun.cargo.bypass");
        Ok(mod_api::PermissionRead {
            value: mod_api::PermissionValue::Boolean(self.bypass.clone()?),
            builtin: false,
        })
    }

    fn player_frozen_handover(&self, uuid: u128) -> Option<u128> {
        self.game.player_frozen_handover(uuid)
    }
}
impl PlayersClientBackend for CargoHost {}
impl PlayersBackend for CargoHost {
    fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
        None
    }
    fn player_client_language(&self, _: PlayerRef) -> Option<String> {
        Some("en_us".into())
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
impl PlayersBackendMut for CargoHost {
    fn player_back_mod_menu_slots(
        &mut self,
        _: PlayerRef,
        window: i32,
        slots: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        assert_eq!(window, WINDOW);
        // The real filter capability only resolves once the attachment has settings.
        let level = self.game.level.level();
        assert!(block_data(self, level, POS).unwrap().cargo.is_some());
        match self.opening {
            Opening::FailBinding => return Err(MenuSlotBackRefusal::PlaceUnresolved { index: 19 }),
            Opening::ReplaceWindow => {
                self.generation += 1;
                return Err(MenuSlotBackRefusal::NoPlayerOrWindow);
            }
            _ => {}
        }
        self.backing = slots;
        Ok(())
    }
    fn player_tell(&mut self, _: PlayerRef, text: Text) -> Result<bool, mod_api::TextFormError> {
        self.messages.push(text.plain());
        Ok(true)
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
impl MenusServerHost for CargoHost {
    fn open_block_inventory_menu(
        &mut self,
        player: PlayerRef,
        entity: BlockEntityRef,
        rows: u8,
        _: Text,
        items: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, mod_api::StackWriteError> {
        assert_eq!(
            self.game.block_entity(self.game.level.level(), POS),
            Some(entity)
        );
        assert_eq!(player.uuid(), PLAYER);
        assert_eq!(items.len(), usize::from(rows) * 9);
        match self.opening {
            Opening::Deny => return Ok(None),
            Opening::EditCargo => {
                let level = self.game.level.level();
                let mut data = block_data(self, level, POS).unwrap();
                data.cargo = Some(CargoSettings::legacy(9, false));
                NETWORK_STATE
                    .set(&mut self.game.attachments, Holder::BlockEntity(POS), data)
                    .unwrap();
            }
            _ => {}
        }
        self.closed = false;
        self.shown = items;
        Ok(Some(WINDOW))
    }
    fn menu_set_items(
        &mut self,
        uuid: u128,
        window: i32,
        items: Vec<Option<ItemStack>>,
    ) -> Result<(), mod_api::MenuItemsRefusal> {
        assert!(self.menu(uuid, window).is_some());
        assert_eq!(items.len(), self.backing.len());
        self.shown = items;
        self.refreshes += 1;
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
impl MenusClientBackend for CargoHost {}
impl MenusBackend for CargoHost {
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
        Some(MenuSlotBacking::Place(self.backing.get(slot)?.clone()))
    }
}

fn open(id: &str, unavailable: bool) -> (CargoHost, Mutex<Networks>) {
    open_at_channel(id, unavailable, 5)
}

fn open_at_channel(id: &str, unavailable: bool, channel: u8) -> (CargoHost, Mutex<Networks>) {
    let (mut host, networks) = fixture(id, unavailable, channel);
    assert!(activate(&mut host, &networks, false));
    assert!(!host.closed);
    (host, networks)
}

fn fixture(id: &str, unavailable: bool, channel: u8) -> (CargoHost, Mutex<Networks>) {
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:stone",
                "minecraft:dirt",
                "minecraft:barrier",
                "minecraft:paper",
                "minecraft:player_head",
                "minecraft:cyan_stained_glass_pane",
                "minecraft:white_wool",
                "minecraft:black_wool",
                "minecraft:lime_wool",
                "minecraft:map",
                "minecraft:written_book",
                "minecraft:writable_book",
            ]
            .map(|item| Identifier::parse(item).unwrap()),
        )
        .unwrap();
    let level = game.level.level();
    game.level.block_entity(POS);
    let mut networks = Networks::default();
    let metadata = format!(
        r#"
frequency = "{channel}"
filter-type = "whitelist"
filter-lore = "true"
round-robin = "true"
smart-fill = "true"
"#
    )
    .parse()
    .unwrap();
    networks.bind_fixture_node(&mut game, level, POS, id, &metadata, true);
    if unavailable {
        let mut data = block_data(&mut game, level, POS).unwrap();
        let cargo = data.cargo.as_mut().unwrap();
        cargo.imported_paper = true;
        let mut sample = Kind::Vanilla("minecraft:stone")
            .stack(&game, 7)
            .unwrap()
            .to_nbt(&game)
            .unwrap();
        sample.insert("id".into(), Tag::String("addon:filter_sample".into()));
        cargo.filters.insert(19, sample);
        NETWORK_STATE
            .set(&mut game.attachments, Holder::BlockEntity(POS), data)
            .unwrap();
    }
    game.join(PLAYER, 13).persistent_data.insert(
        "PlayerPersisted".into(),
        Tag::compound([
            ("slimefun:cargo_nodes", Tag::Byte(1)),
            ("slimefun:advanced_output_node", Tag::Byte(1)),
        ]),
    );
    let host = CargoHost {
        cursor_reads: Default::default(),
        game,
        backing: Vec::new(),
        shown: Vec::new(),
        refreshes: 0,
        generation: 1,
        closed: true,
        opening: Opening::Allow,
        bypass: Ok(false),
        deny_interact: false,
        checks: 0,
        messages: Vec::new(),
        ignore_write: false,
        replace_on_write: false,
    };
    (host, Mutex::new(networks))
}

fn activate(host: &mut CargoHost, networks: &Mutex<Networks>, sneaking_with_item: bool) -> bool {
    let level = host.game.level.level();
    let player = host.player(PLAYER).unwrap();
    use_node(
        networks,
        host,
        player,
        level,
        POS,
        "minecraft:overworld",
        &Guide::default(),
        sneaking_with_item,
    )
}

fn click(host: &mut CargoHost, networks: &Mutex<Networks>, window: i32, slot: usize, button: u8) {
    press(host, networks, window, slot, 2, button);
}

fn press(
    host: &mut CargoHost,
    networks: &Mutex<Networks>,
    window: i32,
    slot: usize,
    mode: u8,
    button: u8,
) {
    menu_click(
        networks,
        &Guide::default(),
        host,
        &MenuClickedEvent {
            uuid: PLAYER,
            window,
            slot: slot as _,
            button: button as _,
            mode: mode as _,
        },
    );
}

fn saved(host: &mut CargoHost) -> CargoSettings {
    let level = host.game.level.level();
    block_data(host, level, POS).unwrap().cargo.unwrap()
}

#[test]
fn manager_toggles_the_visualizer_without_consuming_normal_or_sneaking_item_use() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, networks) = fixture("CARGO_MANAGER", false, 0);
    let level = host.game.level.level();
    for disabled in [true, false] {
        assert!(!activate(&mut host, &networks, !disabled));
        let data = block_data(&mut host, level, POS).unwrap();
        assert_eq!(data.cargo_visualizer_disabled, disabled);
        assert!(data.cargo.is_none());
        assert!(host.closed);
    }
    assert_eq!(
        host.messages,
        ["Cargo Net Visualizer: ✘", "Cargo Net Visualizer: ✔"]
    );
}

fn legacy_fixture(id: &str) -> (CargoHost, Mutex<Networks>) {
    let (mut host, mut networks) = fixture(id, false, 5);
    // The old network stored both values in its registration, outside the attachment.
    let nodes = networks
        .get_mut()
        .unwrap()
        .levels
        .get_mut("minecraft:overworld")
        .unwrap();
    let node = std::sync::Arc::make_mut(nodes).get_mut(&POS).unwrap();
    node.channel = 5;
    node.passes_unfiltered = false;
    let level = host.game.level.level();
    let mut data = block_data(&mut host, level, POS).unwrap();
    data.cargo = None;
    NETWORK_STATE
        .set(&mut host.game.attachments, Holder::BlockEntity(POS), data)
        .unwrap();
    (host, networks)
}

#[test]
fn cargo_permission_only_skips_secondary_protection_and_never_forces_a_container_open() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for id in [
        "CARGO_NODE_INPUT",
        "CARGO_NODE_OUTPUT",
        "CARGO_NODE_OUTPUT_ADVANCED",
    ] {
        let (mut host, networks) = legacy_fixture(id);
        let level = host.game.level.level();
        host.deny_interact = true;
        assert!(!activate(&mut host, &networks, true));
        assert_eq!(host.checks, 0);
        for grant in [Ok(false), Err(mod_api::PermissionError::HandlerFailed)] {
            host.bypass = grant;
            assert!(activate(&mut host, &networks, false));
            assert!(host.closed && host.shown.is_empty());
            assert!(block_data(&mut host, level, POS).unwrap().cargo.is_none());
        }
        assert_eq!(host.checks, 2);
        assert_eq!(host.messages.len(), 2);
        host.bypass = Ok(true);
        host.opening = Opening::Deny;
        assert!(activate(&mut host, &networks, false));
        assert!(host.closed && networks.lock().unwrap().menus.is_empty());
        assert!(block_data(&mut host, level, POS).unwrap().cargo.is_none());
        host.opening = Opening::Allow;
        assert!(activate(&mut host, &networks, false));
        assert!(!host.closed && networks.lock().unwrap().menus.contains_key(&PLAYER));
        assert_eq!(host.checks, 2);
        assert_eq!(saved(&mut host).channel, 5);
    }
}

#[test]
fn legacy_settings_are_saved_only_after_the_container_and_slots_are_accepted() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for id in [
        "CARGO_NODE_INPUT",
        "CARGO_NODE_OUTPUT",
        "CARGO_NODE_OUTPUT_ADVANCED",
    ] {
        let (mut host, networks) = legacy_fixture(id);
        let level = host.game.level.level();
        for opening in [Opening::Deny, Opening::FailBinding, Opening::ReplaceWindow] {
            host.opening = opening;
            assert!(activate(&mut host, &networks, false));
            assert!(block_data(&mut host, level, POS).unwrap().cargo.is_none());
            assert!(networks.lock().unwrap().menus.is_empty());
            assert!(host.backing.is_empty());
            assert_eq!(host.closed, !matches!(host.opening, Opening::ReplaceWindow));
        }
        host.opening = Opening::Allow;
        assert!(activate(&mut host, &networks, false));
        assert!(!host.closed);
        assert!(networks.lock().unwrap().menus.contains_key(&PLAYER));
        assert_eq!(saved(&mut host), CargoSettings::legacy(5, false));
        let next = if id == "CARGO_NODE_OUTPUT" { 14 } else { 43 };
        click(&mut host, &networks, WINDOW, next, 0);
        assert_eq!(saved(&mut host).channel, 6);
    }
}

#[test]
fn opening_hooks_cannot_be_overwritten_by_a_stale_cargo_preview() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (mut host, networks) in [
        legacy_fixture("CARGO_NODE_INPUT"),
        fixture("CARGO_NODE_INPUT", false, 5),
    ] {
        host.opening = Opening::EditCargo;
        assert!(activate(&mut host, &networks, false));
        assert_eq!(saved(&mut host), CargoSettings::legacy(9, false));
        assert!(host.closed);
        assert!(host.backing.is_empty());
        assert!(networks.lock().unwrap().menus.is_empty());
    }
}

#[test]
fn the_first_filter_menu_after_a_chunk_reload_can_refresh_the_cached_attachment() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    const DIM: &str = "minecraft:overworld";
    const ROOT: Position = [21, 70, 8];
    let south = [23, 70, 9];
    let west = [22, 70, 8];
    for id in [
        "CARGO_NODE_OUTPUT",
        "CARGO_NODE_INPUT",
        "CARGO_NODE_OUTPUT_ADVANCED",
    ] {
        let (mut host, networks) = fixture(id, false, 0);
        let level = host.game.level.level();
        let before = host.block_entity(level, POS).unwrap();
        let manager = super::super::imported("CARGO_MANAGER", &toml::Table::new())
            .unwrap()
            .0;
        let node = super::super::imported(id, &toml::Table::new()).unwrap().0;
        let active = BTreeMap::from([(ROOT, (&manager, 0)), (POS, (&node, 0))]);
        {
            let mut guard = networks.lock().unwrap();
            let graph = guard.discoveries.entry(DIM.into()).or_default();
            graph.discover(&active, 200, |_| true);
            assert_eq!(
                graph.cargo_target(ROOT, POS, before, || Some(south)),
                Some(south)
            );
            host.game.level.remove_block_entity(POS);
            host.game.level.block_entity(POS);
            guard.invalidate_saved_network_column(DIM, [1, 0]);
        }
        let after = host.block_entity(level, POS).unwrap();
        assert_ne!(before, after);
        assert!(activate(&mut host, &networks, false));
        menu_closed(
            &networks,
            &MenuClosedEvent {
                uuid: PLAYER,
                window: WINDOW,
            },
        );
        let mut guard = networks.lock().unwrap();
        let graph = guard.discoveries.get_mut(DIM).unwrap();
        assert_eq!(
            graph.cargo_target(ROOT, POS, after, || Some(west)),
            Some(if node.filters_items() { west } else { south }),
            "{id}"
        );
    }
}

#[test]
fn a_channel_edit_before_unload_preserves_the_new_turn_while_storage_is_busy() {
    use crate::network_runtime::network_saved_nodes::cargo_member;

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dimension = "minecraft:overworld";
    for (id, center) in [
        ("CARGO_NODE_OUTPUT", 13usize),
        ("CARGO_NODE_OUTPUT_ADVANCED", 42),
        ("CARGO_NODE_INPUT", 42),
    ] {
        let (mut host, networks) = open_at_channel(id, false, 0);
        networks
            .lock()
            .unwrap()
            .cargo_relays
            .entry(dimension.into())
            .or_default()
            .observe_channels([(POS, 0)]);
        press(&mut host, &networks, WINDOW, center - 1, 0, 0);
        press(&mut host, &networks, WINDOW - 1, center + 1, 0, 0);
        assert_eq!(saved(&mut host).channel, 15);
        let mut state = networks.lock().unwrap();
        let nodes = state.nodes(&host, dimension).unwrap();
        let cold = state.cargo_relays.get_mut(dimension).unwrap().connect(
            &nodes,
            &mut BTreeMap::new(),
            1,
            cargo_member,
            |_| false,
            |_| Err(mod_api::SavedBlockReadError::Busy),
        );
        assert_eq!(cold.get(&POS), Some(&15), "{id}");
    }
}

#[test]
fn cargo_channel_buttons_wrap_on_hotkeys_drop_clone_and_double_click() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (id, center) in [
        ("CARGO_NODE_OUTPUT", 13usize),
        ("CARGO_NODE_OUTPUT_ADVANCED", 42),
        ("CARGO_NODE_INPUT", 42),
    ] {
        let (mut host, networks) = open_at_channel(id, false, 0);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 4).unwrap();
        let slots = BTreeMap::from([(0, stone.clone()), (8, stone.clone()), (-106, stone)]);
        host.game.players.get_mut(PLAYER).unwrap().slots = slots.clone();
        let mut expected = saved(&mut host);
        let first = host.shown[center].clone().unwrap();
        for (mode, button) in [
            (2, 0),
            (2, 8),
            (2, 40),
            (3, 2),
            (4, 0),
            (4, 1),
            (6, 0),
            (6, 1),
        ] {
            let count = host.refreshes;
            press(&mut host, &networks, WINDOW, center - 1, mode, button);
            expected.channel = 15;
            assert_eq!(saved(&mut host), expected, "{id} {mode}/{button}");
            assert_eq!(host.refreshes, count + 1);
            assert_ne!(host.shown[center].as_ref().unwrap(), &first);
            press(&mut host, &networks, WINDOW, center, mode, button);
            assert_eq!(saved(&mut host), expected);
            assert_eq!(host.refreshes, count + 1);
            press(&mut host, &networks, WINDOW, center + 1, mode, button);
            expected.channel = 0;
            assert_eq!(saved(&mut host), expected);
            assert_eq!(host.refreshes, count + 2);
            assert_eq!(host.shown[center].as_ref(), Some(&first));
            assert_eq!(host.game.players.get(PLAYER).unwrap().slots, slots);
        }
        // A migrated terminal can initially show channel 17. Both arrows
        // lead back into the ordinary sixteen-channel cycle.
        for (slot, channel) in [(center - 1, 15), (center + 1, 0)] {
            let (mut host, networks) = open_at_channel(id, false, 16);
            assert_eq!(saved(&mut host).channel, 16);
            click(&mut host, &networks, WINDOW, slot, 40);
            assert_eq!(saved(&mut host).channel, channel);
            assert_eq!(host.refreshes, 1);
        }
    }
}

fn paper_filter_sequence(id: &str, slot: usize) -> [(bool, bool); 3] {
    use crate::network_runtime::cargo_topology::tests::ships_with_filter;

    let (mut host, networks) = fixture(id, false, 0);
    let level = host.game.level.level();
    let mut marker = block_data(&mut host, level, POS).unwrap();
    let mut cargo = CargoSettings::from_paper(&toml::Table::new(), true).unwrap();
    let mut shipment = Kind::Vanilla("minecraft:stone").stack(&host, 3).unwrap();
    let mut filters = BTreeMap::new();
    if slot == 25 {
        // A whitelist sample matching the material but not the shipment's lore.
        cargo =
            CargoSettings::from_paper(&"filter-type = 'whitelist'".parse().unwrap(), true).unwrap();
        let lore = |line: &str| {
            Compound::from([(
                "minecraft:lore".into(),
                Tag::List(vec![Tag::String(line.into())]),
            )])
        };
        let mut sample = shipment.clone();
        sample.set_components(lore("sample")).unwrap();
        filters.insert(19, sample.to_nbt(&host).unwrap());
        shipment.set_components(lore("shipment")).unwrap();
    }
    cargo.import_filters(filters).unwrap();
    marker.cargo = Some(cargo);
    NETWORK_STATE
        .set(&mut host.game.attachments, Holder::BlockEntity(POS), marker)
        .unwrap();
    assert!(activate(&mut host, &networks, false));
    [0, 1, 2].map(|clicks| {
        if clicks > 0 {
            press(&mut host, &networks, WINDOW, slot, 0, 0);
        }
        let icon = host.shown[slot].as_ref().unwrap();
        let name = &icon.components().unwrap().as_nbt()[&"minecraft:custom_name".into()];
        let label = crate::network_runtime::paper_text(name).unwrap();
        let initial_label = label.contains(if slot == 15 { "Whitelist" } else { "✔" });
        let settings = saved(&mut host);
        let moved = ships_with_filter(
            &mut host.game,
            id == "CARGO_NODE_INPUT",
            settings,
            &shipment,
        );
        (initial_label, moved)
    })
}

#[test]
fn paper_missing_filter_type_first_click_selects_blacklist_and_keeps_shipping() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
        assert_eq!(
            paper_filter_sequence(id, 15),
            [(true, true), (false, true), (true, false)],
            "{id}: (shows whitelist, ships with empty sample list)"
        );
    }
}

#[test]
fn paper_missing_filter_lore_first_click_disables_lore_and_keeps_shipping() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
        assert_eq!(
            paper_filter_sequence(id, 25),
            [(true, true), (false, true), (true, false)],
            "{id}: (shows lore enabled, ships with mismatching lore)"
        );
    }
}

#[test]
fn cargo_filter_buttons_dispatch_once_and_preserve_live_and_unavailable_samples() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
        let (mut host, networks) = open(id, true);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 8).unwrap();
        let dirt = Kind::Vanilla("minecraft:dirt").stack(&host, 3).unwrap();
        let slots = BTreeMap::from([(7, stone.clone()), (-106, dirt)]);
        host.game.players.get_mut(PLAYER).unwrap().slots = slots.clone();
        let mut expected = saved(&mut host);
        click(&mut host, &networks, WINDOW, 20, 7);
        expected.filters.insert(20, stone.to_nbt(&host).unwrap());
        assert_eq!(saved(&mut host), expected);
        assert_eq!(host.refreshes, 0);
        for (slot, mode, button) in [
            (15usize, 2, 40),
            (25, 4, 1),
            (16, 3, 2),
            (24, 6, 0),
            (15, 6, 1),
            (25, 2, 7),
            (16, 4, 0),
            (24, 2, 40),
        ] {
            let before = host.shown[slot].clone().unwrap();
            let count = host.refreshes;
            press(&mut host, &networks, WINDOW, slot, mode, button);
            match slot {
                15 => expected.blacklist = !expected.blacklist,
                25 => expected.lore = !expected.lore,
                16 if id == "CARGO_NODE_INPUT" => expected.smart_fill = !expected.smart_fill,
                24 if id == "CARGO_NODE_INPUT" => expected.round_robin = !expected.round_robin,
                _ => {
                    assert_eq!(saved(&mut host), expected);
                    assert_eq!(host.refreshes, count);
                    continue;
                }
            }
            assert_eq!(saved(&mut host), expected, "{id} {slot} {mode}/{button}");
            assert_eq!(host.refreshes, count + 1);
            assert_ne!(host.shown[slot].as_ref().unwrap(), &before);
            assert_eq!(host.shown[20].as_ref(), Some(&stone));
            assert_eq!(host.backing[19], MenuSlotPlace::Decoration);
        }
        click(&mut host, &networks, WINDOW, 20, 7);
        expected.filters.remove(&20);
        assert_eq!(saved(&mut host), expected);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots, slots);
    }
}

#[test]
fn cargo_controls_ignore_drags_bad_buttons_frozen_players_and_stale_backing() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, networks) = open("CARGO_NODE_INPUT", false);
    let before = saved(&mut host);
    for (mode, button) in [
        (0, 2),
        (1, 2),
        (2, 9),
        (3, 0),
        (4, 2),
        (5, 1),
        (6, 2),
        (7, 0),
    ] {
        press(&mut host, &networks, WINDOW, 15, mode, button);
    }
    press(&mut host, &networks, WINDOW - 1, 15, 0, 0);
    host.game.frozen_player_handovers.insert(PLAYER, 1);
    press(&mut host, &networks, WINDOW, 15, 0, 1);
    host.game.frozen_player_handovers.remove(&PLAYER);
    host.backing.swap(15, 19);
    press(&mut host, &networks, WINDOW, 15, 1, 1);
    host.backing.swap(15, 19);
    assert_eq!(host.refreshes, 0);
    assert_eq!(saved(&mut host), before);
    press(&mut host, &networks, WINDOW, 15, 1, 1);
    assert_eq!(host.refreshes, 1);
    assert!(saved(&mut host).blacklist);
}

#[test]
fn cargo_throw_checks_cursor_for_live_samples_and_player_slots_in_both_layouts() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (id, size) in [
        ("CARGO_NODE_OUTPUT", 27),
        ("CARGO_NODE_OUTPUT_ADVANCED", 54),
        ("CARGO_NODE_INPUT", 54),
    ] {
        let (mut host, networks) = open(id, size == 54);
        let before = saved(&mut host);
        press(&mut host, &networks, WINDOW, 19, 4, 0); // inert border or unavailable sample
        press(&mut host, &networks, WINDOW - 1, size, 4, 1);
        if size == 54 {
            host.backing.swap(20, 21);
            press(&mut host, &networks, WINDOW, 20, 4, 0);
            host.backing.swap(20, 21);
        }
        assert_eq!(host.cursor_reads.get(), 0);
        press(&mut host, &networks, WINDOW, size, 4, 0);
        press(&mut host, &networks, WINDOW, size + 35, 4, 1);
        assert_eq!(host.cursor_reads.get(), 2);
        if size == 54 {
            press(&mut host, &networks, WINDOW, 20, 4, 0);
            press(&mut host, &networks, WINDOW, 39, 4, 1);
            assert_eq!(host.cursor_reads.get(), 4);
        }
        assert_eq!(saved(&mut host), before);
    }
}

#[test]
fn cargo_node_hotkeys_swap_live_samples_without_changing_filter_controls() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
        let (mut host, networks) = open(id, false);
        assert_eq!(host.backing.len(), 54);
        let before = saved(&mut host);
        assert!(before.lore && !before.blacklist);
        let mut sample = Kind::Vanilla("minecraft:stone").stack(&host, 8).unwrap();
        sample
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Shipment".into()),
            )]))
            .unwrap();
        let dirt = Kind::Vanilla("minecraft:dirt").stack(&host, 5).unwrap();
        host.game
            .players
            .get_mut(PLAYER)
            .unwrap()
            .slots
            .extend([(8, sample.clone()), (-106, dirt.clone())]);
        for slot in [0, 2, 12, 13, 14, 42] {
            click(&mut host, &networks, WINDOW, slot, 8);
            assert_eq!(saved(&mut host), before);
            assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&8], sample);
        }
        for slot in FILTER_SLOTS {
            click(&mut host, &networks, WINDOW, slot, 8);
            let mut expected = before.clone();
            expected.filters.insert(slot, sample.to_nbt(&host).unwrap());
            assert_eq!(saved(&mut host), expected);
            host.shown[slot] = Some(sample.clone());
            assert!(
                !host
                    .game
                    .players
                    .get(PLAYER)
                    .unwrap()
                    .slots
                    .contains_key(&8)
            );
            click(&mut host, &networks, WINDOW, slot, 40);
            expected.filters.insert(slot, dirt.to_nbt(&host).unwrap());
            assert_eq!(saved(&mut host), expected);
            assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&-106], sample);
            host.shown[slot] = Some(dirt.clone());
            click(&mut host, &networks, WINDOW, slot, 40);
            host.shown[slot] = Some(sample.clone());
            click(&mut host, &networks, WINDOW, slot, 8);
            assert_eq!(saved(&mut host), before);
            assert_eq!(
                host.game.players.get(PLAYER).unwrap().slots,
                BTreeMap::from([(8, sample.clone()), (-106, dirt.clone())])
            );
        }
        assert!(!host.closed);
    }
}

#[test]
fn cargo_swap_rejects_an_outdated_sample_with_the_same_item_and_count() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, networks) = open("CARGO_NODE_INPUT", false);
    let shown = Kind::Vanilla("minecraft:stone").stack(&host, 5).unwrap();
    let mut sample = shown.clone();
    sample
        .set_components(Compound::from([(
            "minecraft:custom_name".into(),
            Tag::String("New shipment".into()),
        )]))
        .unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(2, sample.clone());
    click(&mut host, &networks, WINDOW, 19, 2);
    let before = saved(&mut host);
    assert_eq!(before.filters[&19], sample.to_nbt(&host).unwrap());
    host.shown[19] = Some(shown);
    click(&mut host, &networks, WINDOW, 19, 40);
    assert_eq!(saved(&mut host), before);
    assert!(host.game.players.get(PLAYER).unwrap().slots.is_empty());
    host.shown[19] = Some(sample.clone());
    click(&mut host, &networks, WINDOW, 19, 40);
    assert!(!saved(&mut host).filters.contains_key(&19));
    assert_eq!(
        host.game.players.get(PLAYER).unwrap().slots,
        BTreeMap::from([(-106, sample)])
    );
}

#[test]
fn cargo_node_hotkeys_use_the_correct_player_rows_for_both_inventory_sizes() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (id, size) in [("CARGO_NODE_OUTPUT", 27), ("CARGO_NODE_INPUT", 54)] {
        let (mut host, networks) = open(id, false);
        assert_eq!(host.backing.len(), size);
        let before = saved(&mut host);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 13).unwrap();
        let dirt = Kind::Vanilla("minecraft:dirt").stack(&host, 2).unwrap();
        host.game
            .players
            .get_mut(PLAYER)
            .unwrap()
            .slots
            .extend([(9, stone.clone()), (8, dirt.clone())]);
        click(&mut host, &networks, WINDOW, size, 8);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&9], dirt);
        click(&mut host, &networks, WINDOW, size + 35, 40);
        assert_eq!(
            host.game.players.get(PLAYER).unwrap().slots,
            BTreeMap::from([(9, dirt), (-106, stone)])
        );
        let slots = host.game.players.get(PLAYER).unwrap().slots.clone();
        for slot in [11, 13, 17, size + 36] {
            click(&mut host, &networks, WINDOW, slot, 40);
        }
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots, slots);
        assert_eq!(saved(&mut host), before);
        assert!(!host.closed);
    }
}

#[test]
fn cargo_swaps_preserve_unavailable_samples_and_abort_on_stale_or_failed_writes() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, networks) = open("CARGO_NODE_INPUT", true);
    let sample = Kind::Vanilla("minecraft:stone").stack(&host, 3).unwrap();
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(4, sample.clone());
    let before = saved(&mut host);
    assert_eq!(host.backing[19], MenuSlotPlace::Decoration);
    let unchanged = |host: &mut CargoHost| {
        assert_eq!(saved(host), before);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&4], sample);
    };
    click(&mut host, &networks, WINDOW - 1, 20, 4);
    click(&mut host, &networks, WINDOW, 19, 4);
    unchanged(&mut host);
    host.backing.swap(20, 21);
    click(&mut host, &networks, WINDOW, 20, 4);
    unchanged(&mut host);
    host.backing.swap(20, 21);
    host.game.frozen_player_handovers.insert(PLAYER, 17);
    click(&mut host, &networks, WINDOW, 20, 4);
    host.game.frozen_player_handovers.remove(&PLAYER);
    unchanged(&mut host);
    host.ignore_write = true;
    click(&mut host, &networks, WINDOW, 20, 4);
    unchanged(&mut host);
    host.ignore_write = false;
    host.replace_on_write = true;
    click(&mut host, &networks, WINDOW, 20, 4);
    assert_eq!(host.generation, 2);
    unchanged(&mut host);
    let (mut host, networks) = open("CARGO_NODE_INPUT", true);
    host.game
        .players
        .get_mut(PLAYER)
        .unwrap()
        .slots
        .insert(4, sample.clone());
    click(&mut host, &networks, WINDOW, 20, 4);
    let mut expected = before;
    expected.filters.insert(20, sample.to_nbt(&host).unwrap());
    assert_eq!(saved(&mut host), expected);
    assert!(host.game.players.get(PLAYER).unwrap().slots.is_empty());
}

#[test]
fn cargo_swaps_close_the_view_after_research_loss_or_node_replacement() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for replaced in [true, false] {
        let (mut host, networks) = open("CARGO_NODE_INPUT", false);
        let before = saved(&mut host);
        let sample = Kind::Vanilla("minecraft:stone").stack(&host, 7).unwrap();
        host.game
            .players
            .get_mut(PLAYER)
            .unwrap()
            .slots
            .insert(4, sample.clone());
        if replaced {
            host.game.level.remove_block_entity(POS);
            host.game.level.block_entity(POS);
        } else {
            host.game
                .players
                .get_mut(PLAYER)
                .unwrap()
                .persistent_data
                .clear();
        }
        click(&mut host, &networks, WINDOW, 19, 4);
        assert!(host.closed);
        assert_eq!(saved(&mut host), before);
        assert_eq!(host.game.players.get(PLAYER).unwrap().slots[&4], sample);
    }
}
