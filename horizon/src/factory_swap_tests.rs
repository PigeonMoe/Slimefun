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
        "minecraft:furnace".into()
    }
}
impl LevelsClientBackend for FurnaceHost {}
impl LevelsBackend for FurnaceHost {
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
    fn menu_slot_count(&self, _: MenuRef) -> Option<usize> {
        Some(self.backing.len() + 36)
    }
    fn menu_slot_backing(&self, _: MenuRef, slot: usize) -> Option<MenuSlotBacking> {
        Some(MenuSlotBacking::Place(self.backing.get(slot)?.clone()))
    }
}

fn furnace() -> (FurnaceHost, FactoryViewers, Storage) {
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
    let furnace = ElectricMachine::for_item("ELECTRIC_FURNACE").unwrap();
    let storage = furnace.storage(level, POS);
    game.level.block_entity(POS);
    let entity = game.block_entity(level, POS).unwrap();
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
    let mut backing = vec![MenuSlotPlace::Decoration; 45];
    for (slot, raw) in [19, 20, 24, 25].into_iter().enumerate() {
        backing[raw] = MenuSlotPlace::BlockEntityItems {
            entity,
            slot,
            allow_insert: slot < 2,
        };
    }
    let mut host = FurnaceHost {
        game,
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
            entity: Some(entity),
            window: WINDOW,
            view,
        },
    );
    (host, viewers, storage)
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
