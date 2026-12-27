// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::machine::{Dispenser, Machine, Settings};
use crate::recipes::{
    COMPRESSING, CRUSHING, CraftingRecipe, GRINDING, JUICER, JUICING, MAKESHIFT_SMELTERY,
    ORE_WASHER, PRESSING, PRESSURE_CHAMBER, SMELTERY, SingleRecipe, WASHER_DUSTS, WASHING,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::{block_key, dimension_key},
    },
    AttachmentStore, BackendMutRef, BackendRef, BlockEntityRef, BlockKey, BlockSide, BlockState,
    BlockStateRecord, BlockUpdateFlags, Compound, DimensionKey, EntityRef, ItemKey, LegacyRandom,
    LevelWriteError, PermissionValue, RandomSource, RegistryEntry, ScheduleError,
    ScheduledTaskEvent, StackWriteError, Tag, TaskId, TextFormError, Transaction, TransactionSeal,
    prelude::{
        BlockEntitiesBackend, BlockEntitiesHost, BlockStatesHost, ConfigHost, EntitiesHost,
        ItemsBackend, ItemsBackendMut, ItemsHost, ItemsServerHost, KeysBackend, KeysHost,
        LevelsBackend, LevelsBackendMut, LevelsHost, ModStateHost, ModStateServerHost,
        PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersClientBackendMut,
        PlayersHost, PlayersServerHost,
    },
    testing::FakeHost,
};
use serde_json::{Value, json};

const AT: [i32; 3] = [4, 64, 9];
const CAULDRON: [i32; 3] = [4, 63, 9];
const FIRST: [i32; 3] = [4, 63, 8];
const SECOND: [i32; 3] = [5, 63, 9];
const SAW_CHEST: [i32; 3] = [5, 64, 9];

pub(crate) struct CraftHost {
    pub(crate) game: FakeHost,
    pub(crate) hidden_slot: Option<i32>,
    response: Option<Value>,
    calls: Vec<(Value, Value, u32)>,
    pub(crate) spawn_calls: Vec<(Value, Value)>,
    cancel_spawn: bool,
    spawn_response: Option<String>,
    pub(crate) auxiliary_response: Option<Option<String>>,
    pub(crate) auxiliary_actions: Vec<(String, Value, Value)>,
    pub(crate) notifications: Vec<(String, Value)>,
    pub(crate) reject_entity: bool,
    pub(crate) reject_at_commit: bool,
    pub(crate) spawn_callback: Option<fn(&mut CraftHost)>,
    pub(crate) tick_time: Option<i64>,
    spawn_attempts: usize,
    pub(crate) active_level: LevelRef,
    pub(crate) level_loaded: bool,
    chests: Vec<[i32; 3]>,
    dispenser: Option<[i32; 3]>,
    dispenser_at_event: Option<Vec<Option<ItemStack>>>,
    dispenser_debits: Vec<(usize, u32)>,
    refuse_debit_slot: Option<usize>,
    locked: bool,
    fire: Option<[i32; 3]>,
    pub(crate) drops: Vec<([f64; 3], ItemStack, u32)>,
    tasks: Vec<(u32, TaskId)>,
    sounds: Vec<String>,
    messages: Vec<Text>,
    pub(crate) game_mode: GameMode,
    permission_queries: std::cell::Cell<usize>,
    random: LegacyRandom,
}

impl Host for CraftHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for CraftHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl mod_api::Backend for CraftHost {}
impl mod_api::BackendMut for CraftHost {}
mod_api::impl_host_areas!(
    CraftHost,
    except(
        block_entities,
        block_states,
        config,
        entities,
        items,
        keys,
        levels,
        mod_state,
        players
    )
);
mod_api::impl_server_host_areas!(
    CraftHost,
    except(config, items, mod_state, players, services)
);

impl mod_api::prelude::ServicesServerHost for CraftHost {
    fn players(&self) -> &dyn mod_api::Players {
        &self.game.players
    }
}

impl mod_api::prelude::ConfigServerHost for CraftHost {
    fn world_data_files(&self) -> &dyn mod_api::ConfigFiles {
        self
    }
}

// The player has no imported backpacks or transfer profile.
impl mod_api::ConfigFiles for CraftHost {
    fn read(&self, _: &mod_api::ConfigPath) -> Result<Vec<u8>, mod_api::ConfigFileError> {
        Err(mod_api::ConfigFileError::NotFound)
    }
    fn write(&self, _: &mod_api::ConfigPath, _: &[u8]) -> Result<(), mod_api::ConfigFileError> {
        unreachable!()
    }
    fn list(
        &self,
        _: &mod_api::ConfigPath,
        _: Option<&str>,
        _: u32,
    ) -> Result<Vec<mod_api::ConfigEntry>, mod_api::ConfigFileError> {
        unreachable!()
    }
    fn stat(
        &self,
        _: &mod_api::ConfigPath,
    ) -> Result<Option<mod_api::ConfigStat>, mod_api::ConfigFileError> {
        unreachable!()
    }
    fn delete(&self, _: &mod_api::ConfigPath) -> Result<(), mod_api::ConfigFileError> {
        unreachable!()
    }
}
mod_api::impl_backend_areas!(
    CraftHost,
    except(block_entities, items, keys, levels, players)
);
mod_api::impl_backend_mut_areas!(CraftHost, except(entities, items, levels, players));
impl mod_api::prelude::EntitiesBackendMut for CraftHost {
    fn entity_discard(&mut self, entity: EntityRef) -> bool {
        assert!(self.game.transaction_current().is_none());
        assert_eq!(entity, EntityRef::new(self.active_level.epoch(), 2));
        self.drops.pop().is_some()
    }
}
impl PlayersBackendMut for CraftHost {
    fn player_play_sound(
        &mut self,
        _: PlayerRef,
        sound: &str,
        _: SoundSource,
        _: f32,
        _: f32,
    ) -> bool {
        self.sounds.push(sound.into());
        true
    }

    fn player_tell(&mut self, _: PlayerRef, message: Text) -> Result<bool, TextFormError> {
        self.messages.push(message);
        Ok(true)
    }
}
impl PlayersClientBackendMut for CraftHost {}
impl PlayersClientBackend for CraftHost {}

impl ConfigHost for CraftHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl BlockEntitiesHost for CraftHost {
    fn block_entity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl BlockEntitiesBackend for CraftHost {
    fn block_entity_lock(&self, _: BlockEntityRef) -> Option<Compound> {
        self.locked.then(Compound::new)
    }
}
impl BlockStatesHost for CraftHost {
    fn block_state_id(&self, id: &str) -> Option<BlockState> {
        (id == "minecraft:air").then(|| BlockStateRecord::new(block_key(2), 0).into())
    }
}
impl ItemsHost for CraftHost {
    fn enchantment_supports(&self, id: &str, item: ItemKey) -> bool {
        self.game.enchantment_supports(id, item)
    }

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
impl ItemsServerHost for CraftHost {
    fn scratch_stack(
        &mut self,
        tx: &Transaction,
        stack: ItemStack,
    ) -> Result<Option<ItemPlace>, StackWriteError> {
        assert_eq!(self.game.transaction_current().as_ref(), Some(tx));
        let limit = stack
            .components()
            .and_then(|patch| patch.as_nbt().get(&"minecraft:max_stack_size".into()));
        if limit == Some(&Tag::Int(0)) {
            return Err(StackWriteError::InvalidMaximum);
        }
        if stack.count() > 64 {
            return Err(StackWriteError::CountExceeded { maximum: 64 });
        }
        Ok(Some(ItemPlace::Scratch(0)))
    }
}
impl KeysHost for CraftHost {
    fn block_key(&self, id: &str) -> Option<BlockKey> {
        (id == "minecraft:chest").then(|| block_key(0))
    }

    fn registry_entry(&self, registry: &str, id: &str) -> Option<RegistryEntry> {
        if registry == "minecraft:entity_type"
            && !matches!(
                id,
                "minecraft:cave_spider" | "minecraft:pig" | "minecraft:zombie"
            )
        {
            return None;
        }
        Some(RegistryEntry::new(
            Identifier::parse(registry).ok()?,
            Identifier::parse(id).ok()?,
        ))
    }

    fn registry_entry_in_tag(&self, entry: &RegistryEntry, tag: &str) -> Option<bool> {
        Some(entry.id.to_string() == "minecraft:oak_log" && tag == "minecraft:logs")
    }
}
impl KeysBackend for CraftHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }

    fn block_key_id(&self, block: BlockKey) -> String {
        if block == block_key(0) {
            "minecraft:chest".into()
        } else {
            assert_eq!(block, block_key(1));
            "minecraft:fire".into()
        }
    }
}
impl PlayersHost for CraftHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for CraftHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        self.game.player_inventory_slot_empty(player, slot)
    }
    fn permission_query_read(
        &self,
        key: &mod_api::PermissionNode,
        uuid: u128,
        _: &[mod_api::PermissionContext],
    ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
        assert_eq!(key.name, "test.original_output");
        assert_eq!(uuid, self.game.player(1).unwrap().uuid());
        assert_eq!(
            self.calls.len(),
            1,
            "the edit event must run before the query"
        );
        self.permission_queries
            .set(self.permission_queries.get() + 1);
        Ok(mod_api::PermissionRead {
            value: PermissionValue::Boolean(false),
            builtin: false,
        })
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

impl PlayersBackend for CraftHost {
    fn player_client_language(&self, _: PlayerRef) -> Option<String> {
        Some("en_us".into())
    }

    fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
        Some(self.game_mode)
    }

    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        player.persistent_data(&self.game)
    }

    fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
        None
    }
}
impl EntitiesHost for CraftHost {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        match dimension {
            "minecraft:overworld" => Some(self.game.level.level()),
            "minecraft:the_nether" => Some(self.nether()),
            _ => None,
        }
    }
}
impl LevelsHost for CraftHost {
    fn chunk(&self, level: LevelRef, pos: [i32; 2]) -> Option<mod_api::ChunkRef> {
        (self.level_in_place(level) && self.level_loaded)
            .then(|| mod_api::ChunkRef::new(level, pos))
    }
}

impl mod_api::prelude::LevelsClientBackend for CraftHost {}

impl LevelsBackend for CraftHost {
    fn dimension_key_id(&self, key: DimensionKey) -> Option<String> {
        Some(
            if key == self.nether().dimension() {
                "minecraft:the_nether"
            } else {
                "minecraft:overworld"
            }
            .into(),
        )
    }

    fn level_in_place(&self, level: LevelRef) -> bool {
        level == self.active_level
    }

    fn level_height(&self, _: LevelRef) -> Option<(i32, i32)> {
        Some((-64, 384))
    }

    fn level_is_loaded(&self, level: LevelRef, _: [i32; 3]) -> bool {
        self.level_in_place(level) && self.level_loaded
    }

    fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        if !self.level_in_place(level) {
            return None;
        }
        if self.fire == Some(pos) {
            Some(BlockStateRecord::new(block_key(1), 0).into())
        } else {
            self.chests
                .contains(&pos)
                .then(|| BlockStateRecord::new(block_key(0), 0).into())
        }
    }

    fn level_game_time(&self, _: LevelRef) -> Option<i64> {
        self.tick_time
    }

    fn level_random(&self, _: LevelRef) -> Option<LegacyRandom> {
        Some(self.random.clone())
    }
}
impl LevelsBackendMut for CraftHost {
    fn level_set_block(
        &mut self,
        _: LevelRef,
        pos: [i32; 3],
        state: BlockState,
        _: BlockUpdateFlags,
    ) -> Result<bool, LevelWriteError> {
        assert_eq!(self.fire, Some(pos));
        assert_eq!(state.block(), block_key(2));
        self.fire = None;
        Ok(true)
    }

    fn level_set_random(&mut self, _: LevelRef, rng: LegacyRandom) -> bool {
        self.random = rng;
        true
    }

    fn level_spawn_item(
        &mut self,
        level: LevelRef,
        x: f64,
        y: f64,
        z: f64,
        stack: ItemStack,
        delay: u32,
    ) -> Result<Option<EntityRef>, StackWriteError> {
        assert_eq!(level, self.active_level);
        self.spawn_attempts += 1;
        if self.reject_entity {
            return Ok(None);
        }
        if self.reject_at_commit {
            return Ok(self
                .game
                .transaction_current()
                .is_some()
                .then(|| EntityRef::new(level.epoch(), 2)));
        }
        if let Some(callback) = self.spawn_callback.take() {
            callback(self);
        }
        self.drops.push(([x, y, z], stack, delay));
        Ok(Some(EntityRef::new(level.epoch(), 2)))
    }

    fn level_play_sound(
        &mut self,
        _: LevelRef,
        sound: &str,
        _: [f64; 3],
        _: SoundSource,
        _: f32,
        _: f32,
    ) -> bool {
        self.sounds.push(sound.into());
        true
    }
}
impl ItemsBackend for CraftHost {
    fn container_size(&self, at: BlockSide) -> Option<usize> {
        self.game.container_size(at)
    }

    fn container_stack(&self, at: BlockSide, slot: usize) -> Option<ItemStack> {
        self.game.container_stack(at, slot)
    }

    fn container_capacity(&self, at: BlockSide, slot: usize, stack: &ItemStack) -> u32 {
        self.game.container_capacity(at, slot, stack)
    }
}
impl ItemsBackendMut for CraftHost {
    fn container_insert(
        &mut self,
        at: BlockSide,
        slot: usize,
        resource: &ItemResource,
        amount: u32,
        tx: &Transaction,
    ) -> Result<Option<ItemStack>, StackWriteError> {
        self.game.container_insert(at, slot, resource, amount, tx)
    }

    fn container_extract(
        &mut self,
        at: BlockSide,
        slot: usize,
        max: u32,
        tx: &Transaction,
    ) -> Option<ItemStack> {
        if self.dispenser == Some(at.pos) {
            self.dispenser_debits.push((slot, max));
            if self.refuse_debit_slot == Some(slot) {
                return None;
            }
        }
        self.game.container_extract(at, slot, max, tx)
    }

    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        if let ItemPlace::PlayerSlot { slot, .. } = place
            && self.hidden_slot == Some(*slot)
        {
            return None;
        }
        ItemsBackendMut::game_stack(&mut self.game, place)
    }

    fn game_insert(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        amount: u32,
        tx: &Transaction,
    ) -> Result<u32, StackWriteError> {
        self.game.game_insert(place, resource, amount, tx)
    }

    fn game_extract(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        amount: u32,
        tx: &Transaction,
    ) -> Result<u32, StackWriteError> {
        self.game.game_extract(place, resource, amount, tx)
    }
}
impl ModStateHost for CraftHost {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for CraftHost {
    fn publish_mod_event(&mut self, topic: &str, payload: &str) -> bool {
        self.notifications
            .push((topic.to_owned(), serde_json::from_str(payload).unwrap()));
        false
    }

    fn edit_mod_action(&mut self, topic: &str, context: &str, proposed: &str) -> Option<String> {
        if topic == "slimefun:item_spawn" {
            self.spawn_calls.push((
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposed).unwrap(),
            ));
            return (!self.cancel_spawn).then(|| {
                self.spawn_response
                    .clone()
                    .unwrap_or_else(|| proposed.to_owned())
            });
        }
        if matches!(
            topic,
            "slimefun:ancient_altar_craft" | "slimefun:cooler_feed_player"
                | "slimefun:auto_enchant" | "slimefun:async_auto_enchanter_process"
        ) {
            self.auxiliary_actions.push((
                topic.to_owned(),
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposed).unwrap(),
            ));
            if topic == "slimefun:async_auto_enchanter_process" {
                return Some(proposed.to_owned());
            }
            return self
                .auxiliary_response
                .clone()
                .unwrap_or_else(|| Some(proposed.to_owned()));
        }
        assert_eq!(topic, "slimefun:multiblock_craft");
        assert!(self.tasks.is_empty() && self.drops.is_empty() && self.sounds.is_empty());
        self.calls.push((
            serde_json::from_str(context).unwrap(),
            serde_json::from_str(proposed).unwrap(),
            self.held().count(),
        ));
        self.dispenser_at_event = self.dispenser.map(|pos| self.slots(pos).to_vec());
        self.response.as_ref().map(Value::to_string)
    }

    fn schedule_task(&mut self, delay: u32, _: u64) -> Result<TaskId, ScheduleError> {
        let id = TaskId(self.tasks.len() as u64 + 1);
        self.tasks.push((delay, id));
        Ok(id)
    }

    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }

    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }

    fn transaction_lifecycle(&self) -> mod_api::TransactionLifecycle {
        self.game.transaction_lifecycle()
    }

    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }
}

impl CraftHost {
    pub(crate) fn new(input: &str, response: Option<Value>) -> Self {
        mod_api::__private::initialize().unwrap();
        let mut game = FakeHost::new();
        game.registries
            .resolve_items(
                [
                    "minecraft:diamond_sword",
                    "minecraft:enchanted_book",
                    "minecraft:book",
                    "minecraft:oak_log",
                    "minecraft:oak_planks",
                    "minecraft:diamond",
                    "minecraft:gravel",
                    "minecraft:flint",
                    "minecraft:magma_block",
                    "minecraft:iron_ingot",
                    "minecraft:sugar",
                    "minecraft:bucket",
                    "minecraft:glass_bottle",
                    crate::items::IRON_DUST.material(),
                    crate::items::SIFTED_ORE.material(),
                    crate::items::STONE_CHUNK.material(),
                    crate::items::STEEL_INGOT.material(),
                    crate::items::STEEL_PLATE.material(),
                    crate::items::CHRISTMAS_CARAMEL.material(),
                    "minecraft:player_head",
                    "minecraft:potion",
                    "minecraft:splash_potion",
                    "minecraft:sugar",
                    crate::items::SULFATE.material(),
                ]
                .into_iter()
                .chain(
                    [
                        GRINDING[0],
                        JUICING[0],
                        CRUSHING[1],
                        COMPRESSING[1],
                        PRESSING[0],
                    ]
                    .into_iter()
                    .flat_map(|recipe| {
                        [recipe.input.kind.material(), recipe.output.kind.material()]
                    }),
                )
                .chain(WASHING.iter().flat_map(|recipe| {
                    [recipe.input.kind.material(), recipe.output.kind.material()]
                }))
                .chain(WASHER_DUSTS.iter().map(|kind| kind.material()))
                .chain(
                    crate::spawner_repair::ALTAR
                        .inputs
                        .into_iter()
                        .flatten()
                        .map(crate::items::Kind::material),
                )
                .chain(
                    crate::recipes::paper_smeltery_recipes()
                        .iter()
                        .flat_map(|recipe| {
                            recipe
                                .inputs
                                .iter()
                                .map(|input| input.kind.material())
                                .chain([recipe.output.kind.material()])
                        }),
                )
                .chain(shaped_recipes().into_iter().flat_map(|(_, recipe)| {
                    recipe
                        .inputs
                        .into_iter()
                        .flatten()
                        .chain([recipe.output.kind])
                        .map(|kind| kind.material())
                }))
                .chain(
                    crate::recipes::crafting()
                        .chain(crate::recipes::magic_crafting())
                        .filter(|recipe| {
                            matches!(
                                recipe.output.kind.id(),
                                "MEDIUM_BACKPACK" | "BOUND_BACKPACK" | "ENHANCED_AUTO_CRAFTER"
                            )
                        })
                        .flat_map(|recipe| {
                            recipe
                                .inputs
                                .into_iter()
                                .flatten()
                                .chain([recipe.output.kind])
                        })
                        .map(crate::items::Kind::material),
                )
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let stack = ItemStack::new(
            game.item_key(&Identifier::parse(input).unwrap()).unwrap(),
            3,
        )
        .unwrap();
        game.join(1, 1);
        let player = game.players.get_mut(1).unwrap();
        player.slots.insert(0, stack);
        player.persistent_data.insert(
            "PlayerPersisted".into(),
            Tag::Compound(
                [
                    TABLE_SAW.id,
                    AUTOMATED_PANNING_MACHINE.id,
                    JUICER.id,
                    PRESSURE_CHAMBER.id,
                    "grind_stone",
                    "ore_crusher",
                    "compressor_and_carbon",
                    "magic_workbench",
                    ORE_WASHER.id,
                    SMELTERY.id,
                    MAKESHIFT_SMELTERY.id,
                    crate::armor_forge::FORGE_RESEARCH.id,
                ]
                .into_iter()
                .chain(shaped_recipes().map(|(_, recipe)| recipe.research.id))
                .map(|id| (format!("slimefun:{id}").as_str().into(), Tag::Byte(1)))
                .collect(),
            ),
        );
        let active_level = game.level.level();
        Self {
            game,
            hidden_slot: None,
            response,
            calls: Vec::new(),
            spawn_calls: Vec::new(),
            cancel_spawn: false,
            spawn_response: None,
            auxiliary_response: None,
            auxiliary_actions: Vec::new(),
            notifications: Vec::new(),
            reject_entity: false,
            reject_at_commit: false,
            spawn_callback: None,
            tick_time: None,
            spawn_attempts: 0,
            active_level,
            level_loaded: true,
            chests: Vec::new(),
            dispenser: None,
            dispenser_at_event: None,
            dispenser_debits: Vec::new(),
            refuse_debit_slot: None,
            locked: false,
            fire: None,
            drops: Vec::new(),
            tasks: Vec::new(),
            sounds: Vec::new(),
            messages: Vec::new(),
            game_mode: GameMode::Survival,
            permission_queries: Default::default(),
            random: LegacyRandom::new(7264),
        }
    }

    fn nether(&self) -> LevelRef {
        let overworld = self.game.level.level();
        let key = if overworld.dimension() == dimension_key(0) {
            1
        } else {
            0
        };
        LevelRef::new(overworld.epoch(), dimension_key(key))
    }

    fn held(&self) -> &ItemStack {
        self.game.players.get(1).unwrap().main_hand().unwrap()
    }

    fn saved_research(&mut self) -> &mut Compound {
        let pdc = &mut self.game.players.get_mut(1).unwrap().persistent_data;
        let Some(Tag::Compound(research)) = pdc.get_mut(&"PlayerPersisted".into()) else {
            unreachable!("fixture always provisions research storage");
        };
        research
    }

    fn remove_research(&mut self, id: &str) {
        assert!(
            self.saved_research()
                .remove(&format!("slimefun:{id}").as_str().into())
                .is_some()
        );
    }

    pub(crate) fn stock(&self, id: &str, count: u32) -> ItemStack {
        ItemStack::new(
            self.item_key(&Identifier::parse(id).unwrap()).unwrap(),
            count,
        )
        .unwrap()
    }

    fn inventory(&mut self, pos: [i32; 3], slots: Vec<Option<ItemStack>>) {
        let capacity = slots.len();
        self.game
            .level
            .block_entity(pos)
            .with_items(capacity)
            .items
            .as_mut()
            .unwrap()
            .slots = slots;
    }

    fn chest(&mut self, pos: [i32; 3], slots: Vec<Option<ItemStack>>) {
        let level = self.game.level.level();
        self.chests.push(pos);
        self.inventory(pos, slots);
        assert!(output_chest::restore_paper_marker(self, level, pos));
    }

    fn dispenser(&mut self, pos: [i32; 3], slots: Vec<Option<ItemStack>>) {
        assert_eq!(slots.len(), 9);
        self.dispenser = Some(pos);
        self.inventory(pos, slots);
    }

    fn activate_dispenser(&mut self, machine: Machine) -> DelayedCrafts {
        self.activate_dispenser_with(machine, Settings::default())
    }

    fn activate_dispenser_with(&mut self, machine: Machine, settings: Settings) -> DelayedCrafts {
        self.activate_dispenser_with_guide(machine, settings, &crate::guide::Guide::default())
    }

    fn activate_dispenser_with_guide(
        &mut self,
        machine: Machine,
        settings: Settings,
        guide: &crate::guide::Guide,
    ) -> DelayedCrafts {
        let player = self.game.player(1).unwrap();
        let dispenser = Dispenser {
            level: self.game.level.level(),
            position: self.dispenser.unwrap(),
        };
        let delayed = DelayedCrafts::default();
        machine.activate(
            self,
            player,
            dispenser,
            AT,
            &delayed,
            settings,
            &Rolls::default(),
            guide,
        );
        delayed
    }

    fn slots(&self, pos: [i32; 3]) -> &[Option<ItemStack>] {
        &self
            .game
            .level
            .block_entity_at(pos)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots
    }

    fn activate(&mut self, machine: HandMachine, flint_weight: u32) -> DelayedCrafts {
        let player = self.game.player(1).unwrap();
        let level = self.game.level.level();
        let delayed = DelayedCrafts::default();
        let mut weights = Weights::default();
        let config = format!(
            "[GOLD_PAN.chance]\nFLINT = {flint_weight}\nCLAY = 0\nSIFTED_ORE = 0\nIRON_NUGGET = 0"
        )
        .parse::<toml::Table>()
        .unwrap();
        weights.read_config(Some(&toml::Value::Table(config)));
        machine.activate(
            self,
            player,
            level,
            AT,
            &delayed,
            &Rolls::default(),
            &weights,
            &crate::guide::Guide::default(),
        );
        delayed
    }

    fn complete_panning(&mut self, delayed: &DelayedCrafts) {
        assert_eq!(
            self.tasks
                .iter()
                .map(|&(delay, _)| delay)
                .collect::<Vec<_>>(),
            [20, 40, 60, 80, 100, 120]
        );
        for (_, id) in self.tasks.clone() {
            delayed.scheduled_task(
                self,
                &ScheduledTaskEvent {
                    id,
                    owner: "slimefun",
                    token: 0,
                },
            );
        }
    }
}

fn replacement(count: u32) -> (Value, Compound) {
    let components = Compound::from([
        (
            "minecraft:custom_data".into(),
            Tag::compound([
                ("typed_bytes", Tag::ByteArray(vec![255, 0, 42].into())),
                ("exact", Tag::Long(5_000_000_000)),
            ]),
        ),
        (
            "!minecraft:enchantment_glint_override".into(),
            Tag::Compound(Compound::new()),
        ),
    ]);
    let bytes = Vec::<u8>::try_from(&Tag::Compound(components.clone())).unwrap();
    (
        json!({"id": "minecraft:diamond", "count": count, "components_nbt": STANDARD.encode(bytes)}),
        components,
    )
}

fn decorated(host: &CraftHost, count: u32, components: &Compound) -> ItemStack {
    let mut stack = host.stock("minecraft:diamond", count);
    stack.set_components(components.clone()).unwrap();
    stack
}

#[test]
fn multiblock_craft_saw_vetoes_before_consuming_and_checks_replacement_capacity() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let invalid_component = Tag::compound([("minecraft:max_stack_size", Tag::Int(0))]);
    let invalid_component = STANDARD.encode(Vec::<u8>::try_from(&invalid_component).unwrap());
    for (response, chest_counts, creative) in [
        (None, [62, 63], false),
        (
            Some(json!({"id": "minecraft:diamond", "count": 0})),
            [62, 63],
            false,
        ),
        (
            Some(json!({"id": "minecraft:diamond", "count": 65})),
            [62, 63],
            false,
        ),
        (
            Some(json!({"id": "minecraft:diamond", "count": 2, "components_nbt": "invalid!"})),
            [62, 63],
            false,
        ),
        (
            Some(
                json!({"id": "minecraft:diamond", "count": 2, "components_nbt": invalid_component}),
            ),
            [62, 63],
            false,
        ),
        (Some(replacement(2).0), [62, 63], false),
        (Some(replacement(2).0), [62, 63], true),
        (Some(replacement(2).0), [63, 63], false),
    ] {
        let accepted = response == Some(replacement(2).0);
        let mut host = CraftHost::new("minecraft:oak_log", response);
        if creative {
            host.game_mode = GameMode::Creative;
        }
        let (_, components) = replacement(2);
        let slots = chest_counts.map(|count| Some(decorated(&host, count, &components)));
        host.chest(SAW_CHEST, slots.to_vec());
        host.activate(HandMachine::TableSaw, 0);
        assert_eq!(
            host.calls,
            [(
                json!({"player": "00000000-0000-0000-0000-000000000001", "dimension": "minecraft:overworld",
                "multiblock": "TABLE_SAW", "position": AT, "input": [{"id": "minecraft:oak_log", "count": 3}]}),
                json!({"id": "minecraft:oak_planks", "count": 8}),
                3,
            )]
        );
        if !accepted {
            assert_eq!(host.held().count(), 3);
            assert_eq!(host.slots(SAW_CHEST), slots);
            assert!(host.drops.is_empty() && host.sounds.is_empty());
        } else if chest_counts[0] == 62 {
            assert_eq!(host.held().count(), if creative { 3 } else { 2 });
            assert_eq!(
                host.slots(SAW_CHEST)[0],
                Some(decorated(&host, 64, &components))
            );
            assert!(host.drops.is_empty());
        } else {
            assert_eq!(host.held().count(), 2);
            assert_eq!(host.slots(SAW_CHEST), slots);
            assert_eq!(host.drops[0].1, decorated(&host, 2, &components));
            assert_eq!(host.drops[0].2, 10);
            assert_eq!(host.drops.len(), 1);
        }
    }
}

#[test]
fn multiblock_craft_panner_probes_with_original_roll_and_delivers_only_at_completion() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (replacement, components) = replacement(3);
    for (response, raw_fits) in [
        (None, true),
        (Some(Value::Null), true),
        (Some(replacement.clone()), true),
        (Some(replacement.clone()), false),
    ] {
        let cancelled = response.is_none();
        let empty = response == Some(Value::Null);
        let mut host = CraftHost::new("minecraft:gravel", response);
        let first = if raw_fits {
            host.stock("minecraft:flint", 63)
        } else {
            host.stock("minecraft:flint", 64)
        };
        let partial = decorated(&host, 63, &components);
        host.chest(FIRST, vec![Some(first.clone()), Some(partial.clone())]);
        host.chest(SECOND, vec![Some(partial.clone())]);
        let delayed = host.activate(HandMachine::AutomatedPan { cauldron: CAULDRON }, 100);
        assert_eq!(host.calls.len(), 1);
        assert_eq!(host.calls[0].0["multiblock"], "AUTOMATED_PANNING_MACHINE");
        assert_eq!(
            host.calls[0].1,
            json!({"id": "minecraft:flint", "count": 1})
        );
        assert_eq!(host.calls[0].2, 3);
        assert_eq!(host.held().count(), if cancelled { 3 } else { 2 });
        assert_eq!(
            host.slots(FIRST),
            [Some(first.clone()), Some(partial.clone())]
        );
        assert!(host.drops.is_empty() && host.sounds.is_empty());
        if cancelled {
            assert!(host.tasks.is_empty());
            continue;
        }
        host.complete_panning(&delayed);
        assert_eq!(host.slots(SECOND), [Some(partial.clone())]);
        if empty {
            assert_eq!(host.slots(FIRST), [Some(first), Some(partial)]);
            assert!(host.drops.is_empty());
            assert_eq!(
                host.sounds.last().unwrap(),
                "minecraft:entity.armor_stand.break"
            );
        } else if raw_fits {
            assert_eq!(
                host.slots(FIRST),
                [Some(first), Some(decorated(&host, 64, &components))]
            );
            assert!(host.drops.is_empty());
        } else {
            assert_eq!(host.slots(FIRST), [Some(first), Some(partial)]);
            assert_eq!(host.drops.len(), 1);
            assert_eq!(host.drops[0].1, decorated(&host, 3, &components));
        }
    }
}

#[test]
fn multiblock_craft_panner_can_replace_air_and_probes_only_empty_slots() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (replacement, components) = replacement(3);
    let mut host = CraftHost::new("minecraft:gravel", Some(replacement));
    let nearly_full = decorated(&host, 61, &components);
    host.chest(FIRST, vec![Some(nearly_full.clone())]);
    host.chest(SECOND, vec![None]);
    let delayed = host.activate(HandMachine::AutomatedPan { cauldron: CAULDRON }, 0);
    assert_eq!(host.calls[0].1, Value::Null);
    assert_eq!(host.held().count(), 2);
    host.complete_panning(&delayed);
    assert_eq!(host.slots(FIRST), [Some(nearly_full)]);
    assert_eq!(host.slots(SECOND), [Some(decorated(&host, 3, &components))]);
    assert!(host.drops.is_empty());
}

fn loaded_dispenser(host: &CraftHost, recipe: SingleRecipe) -> Vec<Option<ItemStack>> {
    let mut slots = vec![Some(host.stock("minecraft:diamond", 64)); 9];
    slots[0] = recipe.input.kind.stack(host, recipe.input.count + 1);
    slots
}

fn original_output(host: &CraftHost, recipe: SingleRecipe) -> ItemStack {
    recipe.output.kind.stack(host, recipe.output.count).unwrap()
}

#[test]
fn output_chest_uses_dough_eligibility_without_merging_hidden_components() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    let level = host.active_level;
    let hidden = |host: &CraftHost, count, marker| {
        let mut stack = host.stock("minecraft:diamond", count);
        stack
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("machine_tag", Tag::Int(marker))]),
            )]))
            .unwrap();
        stack
    };
    let output = hidden(&host, 4, 1);
    let different = hidden(&host, 60, 2);
    let exact = hidden(&host, 62, 1);
    host.chest(FIRST, vec![Some(different.clone()), Some(exact.clone())]);
    host.chest(SECOND, vec![None]);

    // Dough accepts the hidden-data pile, but only two items can actually be inserted.
    assert_eq!(
        output_chest::paper_output_chest(&mut host, level, CAULDRON, Some(&output)),
        Some((SECOND, 1))
    );
    assert_eq!(
        host.slots(FIRST),
        [Some(different.clone()), Some(exact.clone())]
    );

    // The same Paper probe now admits the first chest, with four exact spaces
    // split across two other piles. The hidden-data pile must stay untouched.
    host.inventory(
        FIRST,
        vec![Some(different.clone()), Some(exact.clone()), Some(exact)],
    );
    let (destination, slots) =
        output_chest::paper_output_chest(&mut host, level, CAULDRON, Some(&output)).unwrap();
    assert_eq!((destination, slots), (FIRST, 3));
    let _: Result<(), ()> = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
        assert_eq!(
            crate::machine::deposit_into(
                host,
                tx,
                level,
                destination,
                0..slots,
                &output,
                output.count()
            ),
            0
        );
        Ok(())
    });
    let full = hidden(&host, 64, 1);
    assert_eq!(
        host.slots(FIRST),
        [Some(different), Some(full.clone()), Some(full)]
    );
    assert_eq!(host.slots(SECOND), [None]);
}

fn shaped_recipes() -> [(Machine, CraftingRecipe); 3] {
    let heavy_cream = crate::recipes::crafting()
        .find(|recipe| recipe.output.kind == crate::medical::HEAVY_CREAM)
        .unwrap();
    [
        (Machine::Crafting, *heavy_cream),
        (
            Machine::MagicCrafting { table: AT },
            crate::snacks::DIET_RECIPE,
        ),
        (Machine::ArmorCrafting, crate::armor_forge::RECIPES[0]),
    ]
}

#[test]
fn multiblock_feedback_distinguishes_an_empty_grid_bad_pattern_and_unknown_material() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let guide = crate::guide::Guide::default();
    let options = toml::Value::Table("chat-prefix = '&b[研] '".parse().unwrap());
    guide.configure_languages(Some(&options));
    let check = |machine, filled, expected: &str| {
        let mut host = CraftHost::new("minecraft:oak_log", None);
        host.saved_research()
            .insert("slimefun:language".into(), Tag::String("zh-CN".into()));
        let mut slots = vec![None; 9];
        if filled {
            // A nonempty final slot must count even when the first eight slots are empty.
            slots[8] = Some(host.stock("minecraft:diamond", 2));
        }
        host.dispenser(CAULDRON, slots.clone());
        host.activate_dispenser_with_guide(machine, Settings::default(), &guide);
        let notice = host
            .messages
            .first()
            .expect("feedback for unmatched input")
            .plain();
        assert!(
            notice.starts_with("[研] ") && notice.contains(expected),
            "{notice}"
        );
        assert_eq!(host.messages.len(), 1);
        assert_eq!(host.slots(CAULDRON), slots);
        assert!(host.calls.is_empty() && host.drops.is_empty() && host.tasks.is_empty());
    };
    for (machine, _) in shaped_recipes() {
        check(machine, false, "你成功制造了一台多方块结构的机器");
        check(machine, true, "这不是正确的合成配方");
    }
    for machine in [
        Machine::Crushing,
        Machine::Compressing,
        Machine::Grinding,
        Machine::Pressing,
        Machine::Washing,
        Machine::Juicing,
        Machine::Smelting {
            heat: AT,
            makeshift: false,
        },
        Machine::Smelting {
            heat: AT,
            makeshift: true,
        },
    ] {
        check(machine, false, "我无法识别在发射器里的物品");
    }
}

#[test]
fn wrong_table_saw_and_panner_ingredients_leave_the_hand_unchanged() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for machine in [
        HandMachine::TableSaw,
        HandMachine::AutomatedPan { cauldron: CAULDRON },
    ] {
        let mut host = CraftHost::new("minecraft:diamond", None);
        let before = host.game.players.get(1).unwrap().slots.clone();
        host.activate(machine, 0);
        assert_eq!(host.messages.len(), 1);
        assert!(
            host.messages[0]
                .plain()
                .contains("Item you right clicked me with")
        );
        assert_eq!(host.game.players.get(1).unwrap().slots, before);
        assert!(host.calls.is_empty() && host.drops.is_empty() && host.tasks.is_empty());
    }
}

#[test]
fn multiblock_craft_workbenches_edit_the_template_then_gate_original_and_route_replacement() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(3);
    for (machine, recipe) in shaped_recipes() {
        for (reply, research) in [
            (None, true),
            (Some(edited.clone()), false),
            (Some(edited.clone()), true),
        ] {
            let cancelled = reply.is_none();
            let mut host = CraftHost::new("minecraft:oak_log", reply);
            if !research {
                host.remove_research(recipe.research.id);
            }
            let is_enhanced = matches!(machine, Machine::Crafting);
            let count = if is_enhanced { 1 } else { 3 };
            let slots = recipe
                .inputs
                .map(|kind| kind.and_then(|kind| kind.stack(&host, count)));
            host.dispenser(CAULDRON, slots.to_vec());
            let mut proposed = recipe
                .output
                .kind
                .stack(&host, recipe.output.count)
                .unwrap();
            proposed.set_count(64 - proposed.count()).unwrap();
            let edited_slot = Some(decorated(&host, 61, &components));
            host.chest(FIRST, vec![Some(proposed.clone())]);
            host.chest(SECOND, vec![edited_slot.clone()]);
            let delayed = host.activate_dispenser(machine);
            assert_eq!(host.calls.len(), 1);
            assert_eq!(host.calls[0].0["multiblock"], machine.paper_id());
            assert_eq!(host.calls[0].0["position"], json!(AT));
            assert_eq!(
                host.calls[0].0["input"],
                json!(recipe.inputs.map(|kind| kind.map(|kind| {
                    crate::item_action::stack_value(&host, &kind.stack(&host, 1).unwrap()).unwrap()
                }))),
            );
            assert_eq!(
                host.calls[0].1,
                crate::item_action::stack_value(
                    &host,
                    &recipe
                        .output
                        .kind
                        .stack(&host, recipe.output.count)
                        .unwrap(),
                )
                .unwrap(),
            );
            assert_eq!(host.dispenser_at_event.as_deref(), Some(slots.as_slice()));
            assert_eq!(host.slots(FIRST), [Some(proposed)]);
            assert!(host.drops.is_empty());
            if cancelled || !research {
                assert_eq!(host.slots(CAULDRON), slots);
                assert_eq!(host.slots(SECOND), [edited_slot]);
                assert_eq!(host.messages.len(), usize::from(!research));
                assert!(host.tasks.is_empty() && host.sounds.is_empty());
                continue;
            }
            if is_enhanced {
                assert_eq!(
                    host.slots(CAULDRON)[0],
                    Some(host.stock("minecraft:bucket", 1))
                );
                assert!(host.tasks.is_empty());
            } else {
                assert_eq!(
                    host.slots(CAULDRON),
                    slots.map(|stack| stack.and_then(|stack| stack.shrink(1)))
                );
                assert_eq!(host.slots(SECOND), [edited_slot]);
                let &(delay, id) = host.tasks.last().unwrap();
                assert_eq!(delay, 60);
                delayed.scheduled_task(
                    &mut host,
                    &ScheduledTaskEvent {
                        id,
                        owner: "slimefun",
                        token: 0,
                    },
                );
            }
            assert_eq!(
                host.slots(SECOND),
                [Some(decorated(&host, 64, &components))]
            );
            assert!(host.messages.is_empty() && host.drops.is_empty());
        }
    }
}

#[test]
fn multiblock_craft_delayed_workbenches_drop_only_the_edited_overflow_after_inventory_changes() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(3);
    for (machine, recipe) in shaped_recipes().into_iter().skip(1) {
        let mut host = CraftHost::new("minecraft:oak_log", Some(edited.clone()));
        let slots = recipe
            .inputs
            .map(|kind| kind.and_then(|kind| kind.stack(&host, 1)));
        host.dispenser(CAULDRON, slots.to_vec());
        let delayed = host.activate_dispenser(machine);
        assert_eq!(host.calls.len(), 1);
        assert_eq!(host.slots(CAULDRON), vec![None; 9]);
        assert!(host.drops.is_empty());
        let mut filled = vec![Some(host.stock("minecraft:flint", 64)); 9];
        filled[0] = Some(decorated(&host, 63, &components));
        host.inventory(CAULDRON, filled);
        let &(delay, id) = host.tasks.last().unwrap();
        assert_eq!(delay, 60);
        delayed.scheduled_task(
            &mut host,
            &ScheduledTaskEvent {
                id,
                owner: "slimefun",
                token: 0,
            },
        );
        assert_eq!(
            host.slots(CAULDRON)[0],
            Some(decorated(&host, 64, &components))
        );
        assert_eq!(host.drops.len(), 1);
        assert_eq!(host.drops[0].1, decorated(&host, 2, &components));
    }
}

#[test]
fn multiblock_craft_immediate_dispensers_keep_the_preselected_output_inventory() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(3);
    for (machine, recipe) in [
        (Machine::Grinding, GRINDING[0]),
        (Machine::Juicing, JUICING[0]),
        (Machine::Crushing, CRUSHING[1]),
    ] {
        let mut host = CraftHost::new("minecraft:oak_log", Some(edited.clone()));
        let slots = loaded_dispenser(&host, recipe);
        let proposal = original_output(&host, recipe);
        host.dispenser(CAULDRON, slots.clone());
        let expected = if matches!(machine, Machine::Juicing) {
            host.chest(FIRST, vec![None]);
            host.game
                .level
                .block_entity(FIRST)
                .items
                .as_mut()
                .unwrap()
                .limit = 2;
            vec![Some(decorated(&host, 2, &components))]
        } else {
            let mut chest_probe = proposal.clone();
            chest_probe.set_count(64 - proposal.count()).unwrap();
            host.chest(
                FIRST,
                vec![
                    Some(chest_probe.clone()),
                    Some(decorated(&host, 63, &components)),
                ],
            );
            vec![Some(chest_probe), Some(decorated(&host, 64, &components))]
        };
        host.chest(SECOND, vec![None]);
        host.activate_dispenser(machine);
        assert_eq!(host.calls.len(), 1);
        assert_eq!(host.calls[0].0["multiblock"], machine.paper_id());
        assert_eq!(host.calls[0].0["position"], json!(AT));
        assert_eq!(
            host.calls[0].0["input"],
            json!([crate::item_action::stack_value(&host, slots[0].as_ref().unwrap()).unwrap()])
        );
        assert_eq!(
            host.calls[0].1,
            crate::item_action::stack_value(&host, &proposal).unwrap()
        );
        assert_eq!(host.dispenser_at_event, Some(slots));
        assert_eq!(host.slots(CAULDRON)[0], recipe.input.kind.stack(&host, 1));
        assert_eq!(host.slots(FIRST), expected);
        assert_eq!(host.slots(SECOND), [None]);
        assert!(host.drops.is_empty() && host.tasks.is_empty() && host.messages.is_empty());
    }
}

#[test]
fn compressor_makes_steel_plate_without_its_output_research() {
    use crate::items::{STEEL_INGOT, STEEL_PLATE};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for compressor_unlocked in [false, true] {
        let mut host = CraftHost::new("minecraft:oak_log", None);
        if !compressor_unlocked {
            host.remove_research("compressor_and_carbon");
        }
        let topic = crate::recipes::output_research(STEEL_PLATE).unwrap();
        assert_eq!(topic.id, "steel_plate");
        assert!(!crate::research::can_use(
            &host,
            host.player(1).unwrap(),
            topic
        ));
        let plate = STEEL_PLATE.stack(&host, 1).unwrap();
        host.response = crate::item_action::stack_value(&host, &plate);
        let mut slots = vec![None; 9];
        slots[0] = STEEL_INGOT.stack(&host, 8);
        host.dispenser(CAULDRON, slots.clone());
        host.chest(FIRST, vec![None]);
        let delayed = host.activate_dispenser(Machine::Compressing);
        assert_eq!(host.slots(FIRST), [None]);
        if !compressor_unlocked {
            assert_eq!(host.slots(CAULDRON), slots);
            assert!(host.calls.is_empty() && host.tasks.is_empty());
            assert_eq!(host.messages.len(), 1);
            continue;
        }
        assert_eq!(host.calls.len(), 1);
        assert_eq!(
            host.calls[0].1,
            crate::item_action::stack_value(&host, &plate).unwrap()
        );
        assert!(host.slots(CAULDRON)[0].is_none());
        let &(delay, id) = host.tasks.last().unwrap();
        assert_eq!(delay, 60);
        delayed.scheduled_task(
            &mut host,
            &ScheduledTaskEvent {
                id,
                owner: "slimefun",
                token: 0,
            },
        );
        assert_eq!(host.slots(FIRST), [Some(plate)]);
        assert!(host.messages.is_empty() && host.drops.is_empty());
    }
}

#[test]
fn crusher_rechecks_carbon_research_on_the_original_result() {
    use crate::items::{CARBON, COMPRESSED_CARBON};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for carbon_unlocked in [false, true] {
        let (edited, components) = replacement(2);
        let mut host = CraftHost::new("minecraft:oak_log", Some(edited));
        if !carbon_unlocked {
            host.remove_research("compressor_and_carbon");
        }
        let mut slots = vec![None; 9];
        slots[0] = COMPRESSED_CARBON.stack(&host, 1);
        host.dispenser(CAULDRON, slots.clone());
        host.chest(FIRST, vec![None]);
        host.activate_dispenser(Machine::Crushing);
        assert_eq!(host.calls.len(), 1);
        let carbon = CARBON.stack(&host, 4).unwrap();
        assert_eq!(
            host.calls[0].1,
            crate::item_action::stack_value(&host, &carbon).unwrap()
        );
        if carbon_unlocked {
            assert!(host.slots(CAULDRON)[0].is_none());
            assert_eq!(host.slots(FIRST), [Some(decorated(&host, 2, &components))]);
            assert!(host.messages.is_empty());
        } else {
            assert_eq!(host.slots(CAULDRON), slots);
            assert_eq!(host.slots(FIRST), [None]);
            assert_eq!(host.messages.len(), 1);
            assert!(host.messages[0].plain().contains("You will need to unlock"));
        }
    }
}

#[test]
fn multiblock_craft_ore_crusher_checks_the_original_results_research_after_the_event() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let recipe = *CRUSHING
        .iter()
        .find(|recipe| recipe.input.kind.id() == "minecraft:magma_block")
        .unwrap();
    let mut host = CraftHost::new("minecraft:oak_log", Some(replacement(2).0));
    let slots = loaded_dispenser(&host, recipe);
    host.dispenser(CAULDRON, slots.clone());
    host.chest(FIRST, vec![None]);
    host.activate_dispenser(Machine::Crushing);
    assert_eq!(host.calls.len(), 1);
    assert_eq!(host.dispenser_at_event, Some(slots.clone()));
    assert_eq!(host.slots(CAULDRON), slots);
    assert_eq!(host.slots(FIRST), [None]);
    assert_eq!(host.messages.len(), 1);
    let notice = host.messages[0].plain();
    assert!(notice.contains("You will need to unlock"), "{notice}");
    assert!(!notice.contains("%item%"));
    assert!(host.sounds.is_empty() && host.tasks.is_empty() && host.drops.is_empty());
}

#[test]
fn multiblock_craft_ore_crusher_checks_the_original_results_permission_after_the_event() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let recipe = *CRUSHING
        .iter()
        .find(|recipe| recipe.input.kind.id() == "minecraft:magma_block")
        .unwrap();
    let guide = crate::guide::Guide::default();
    let rules = format!(
        "[item-permissions.{}]\npermission = \"test.original_output\"",
        recipe.output.kind.id(),
    );
    guide.item_permissions.configure(&rules.parse().unwrap());
    for response in [None, Some(replacement(2).0)] {
        let accepted = response.is_some();
        let mut host = CraftHost::new("minecraft:oak_log", response);
        let slots = loaded_dispenser(&host, recipe);
        host.dispenser(CAULDRON, slots.clone());
        host.chest(FIRST, vec![None]);
        host.activate_dispenser_with_guide(Machine::Crushing, Settings::default(), &guide);
        assert_eq!(host.calls.len(), 1);
        assert_eq!(host.permission_queries.get(), usize::from(accepted));
        assert_eq!(host.slots(CAULDRON), slots);
        assert_eq!(host.slots(FIRST), [None]);
        if accepted {
            assert_eq!(
                host.messages,
                [guide.prefixed_message("&4You do not have the required permission to do this")],
            );
        } else {
            assert!(host.messages.is_empty());
        }
    }
}

#[test]
fn multiblock_craft_removes_earlier_matching_stacks_before_the_matched_recipe_slot() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let recipe = CRUSHING[1];
    let mut host = CraftHost::new("minecraft:oak_log", Some(replacement(2).0));
    let mut slots = loaded_dispenser(&host, recipe);
    slots[1] = slots[0].clone();
    slots[0] = recipe.input.kind.stack(&host, 2);
    host.dispenser(CAULDRON, slots.clone());
    host.chest(FIRST, vec![None]);
    host.activate_dispenser(Machine::Crushing);
    assert_eq!(
        host.calls[0].0["input"][0],
        json!({"id": "minecraft:cobblestone", "count": 9}),
    );
    assert_eq!(host.dispenser_at_event, Some(slots));
    assert_eq!(host.slots(CAULDRON)[0], None);
    assert_eq!(host.slots(CAULDRON)[1], recipe.input.kind.stack(&host, 3));
}

#[test]
fn multiblock_craft_dispensers_report_an_original_capacity_refusal_after_the_event() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(2);
    for (locked, reply, events, messages) in [
        (false, Some(edited.clone()), 1, 1),
        (false, None, 1, 0),
        (true, Some(edited.clone()), 0, 1),
    ] {
        let recipe = GRINDING[0];
        let mut host = CraftHost::new("minecraft:oak_log", reply);
        let slots = loaded_dispenser(&host, recipe);
        host.dispenser(CAULDRON, slots.clone());
        host.locked = locked;
        let room_for_replacement = Some(decorated(&host, 60, &components));
        host.chest(FIRST, vec![room_for_replacement.clone()]);
        host.activate_dispenser(Machine::Grinding);
        assert_eq!(host.calls.len(), events);
        assert_eq!(host.messages.len(), messages);
        if !locked && messages > 0 {
            assert!(
                host.messages[0]
                    .plain()
                    .contains("my inventory is too full")
            );
        }
        assert_eq!(host.slots(CAULDRON), slots);
        assert_eq!(host.slots(FIRST), [room_for_replacement]);
        assert!(host.drops.is_empty() && host.tasks.is_empty() && host.sounds.is_empty());
    }
}

#[test]
fn multiblock_craft_delayed_dispensers_reselect_with_the_replacement_and_drop_overflow() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(3);
    for (machine, recipe, dispenser) in [
        (Machine::Compressing, COMPRESSING[1], CAULDRON),
        (Machine::Pressing, PRESSING[0], [4, 66, 9]),
    ] {
        for (cancelled, output_chest_accepts, cancel_spawn) in [
            (true, false, false),
            (false, true, false),
            (false, false, false),
            (false, false, true),
        ] {
            let mut host =
                CraftHost::new("minecraft:oak_log", (!cancelled).then_some(edited.clone()));
            host.cancel_spawn = cancel_spawn;
            let mut slots = loaded_dispenser(&host, recipe);
            slots[1] = Some(decorated(&host, 63, &components));
            host.dispenser(dispenser, slots.clone());
            let [x, y, z] = dispenser;
            let before = [x, y, z - 1];
            let after = [x + 1, y, z];
            let mut original = original_output(&host, recipe);
            original.set_count(63).unwrap();
            host.chest(before, vec![Some(original.clone())]);
            host.chest(
                after,
                vec![Some(decorated(
                    &host,
                    if output_chest_accepts { 61 } else { 64 },
                    &components,
                ))],
            );
            let delayed = host.activate_dispenser(machine);
            assert_eq!(host.calls.len(), 1);
            assert_eq!(host.dispenser_at_event, Some(slots.clone()));
            assert!(
                host.drops.is_empty() && host.messages.is_empty() && host.spawn_calls.is_empty()
            );
            assert_eq!(host.slots(before), [Some(original.clone())]);
            if cancelled {
                assert!(host.tasks.is_empty());
                assert_eq!(host.slots(dispenser), slots);
                continue;
            }
            assert_eq!(host.slots(dispenser)[0], recipe.input.kind.stack(&host, 1));
            assert_eq!(
                host.slots(dispenser)[1],
                Some(decorated(&host, 63, &components))
            );
            let &(delay, id) = host.tasks.last().unwrap();
            assert_eq!(delay, 60);
            let task_count = host.tasks.len();
            delayed.scheduled_task(
                &mut host,
                &ScheduledTaskEvent {
                    id,
                    owner: "slimefun",
                    token: 0,
                },
            );
            assert_eq!(host.slots(before), [Some(original)]);
            assert_eq!(host.slots(after), [Some(decorated(&host, 64, &components))]);
            assert_eq!(host.tasks.len(), task_count);
            if output_chest_accepts {
                assert!(host.drops.is_empty() && host.spawn_calls.is_empty());
                assert_eq!(
                    host.slots(dispenser)[1],
                    Some(decorated(&host, 63, &components))
                );
            } else {
                assert_eq!(
                    host.slots(dispenser)[1],
                    Some(decorated(&host, 64, &components))
                );
                let [(context, proposed)] = host.spawn_calls.as_slice() else {
                    panic!("expected one overflow action");
                };
                assert_eq!(
                    *context,
                    json!({"reason":"MULTIBLOCK_MACHINE_OVERFLOW","player":null})
                );
                assert_eq!(proposed["position"], json!(dispenser.map(f64::from)));
                assert_eq!(proposed["item"]["count"], 2);
                if cancel_spawn {
                    assert!(host.drops.is_empty());
                } else {
                    assert_eq!(host.drops.len(), 1);
                    assert_eq!(host.drops[0].1, decorated(&host, 2, &components));
                }
            }
        }
    }
}

#[test]
fn item_spawn_edits_dimension_position_and_stack_then_drops_once_at_destination() {
    use crate::item_spawn::{Reason, drop_item, tick};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    let source = host.active_level;
    let destination = host.nether();
    let item = host.stock("minecraft:oak_log", 1);
    let destination_position = [10.75, 70.5, -3.125];
    host.spawn_response = Some(
        json!({
            "dimension":"minecraft:the_nether","position":destination_position,
            "item":{"id":"minecraft:diamond","count":2}
        })
        .to_string(),
    );
    let mut expected_rng = host.random.clone();
    assert_eq!(
        drop_item(&mut host, source, AT, item, Reason::EasterEgg, None),
        Ok(())
    );
    assert_eq!(
        host.spawn_calls[0].0,
        json!({"reason":"EASTER_EGG_OPENED","player":null})
    );
    tick(&mut host, source);
    host.active_level = destination;
    host.level_loaded = false;
    tick(&mut host, destination);
    assert!(host.drops.is_empty());
    assert_eq!(
        host.random.clone().next_double(),
        expected_rng.clone().next_double()
    );
    host.level_loaded = true;
    tick(&mut host, destination);
    tick(&mut host, destination);
    let mut expected =
        destination_position.map(|axis| axis + expected_rng.next_double() * 0.5 - 0.25);
    expected[1] -= 0.125;
    assert_eq!(
        host.drops,
        [(expected, host.stock("minecraft:diamond", 2), 10)]
    );
    assert_eq!(host.spawn_calls.len(), 1);
}

fn queue_diamond(host: &mut CraftHost) {
    let source = host.game.level.level();
    let saved = host.active_level;
    host.active_level = source;
    host.spawn_response = Some(
        json!({
            "dimension": "minecraft:the_nether", "position": AT,
            "item": {"id":"minecraft:diamond", "count":2}
        })
        .to_string(),
    );
    let item = host.stock("minecraft:oak_log", 1);
    crate::item_spawn::drop_item(
        host,
        source,
        AT,
        item,
        crate::item_spawn::Reason::CargoOverflow,
        None,
    )
    .unwrap();
    host.active_level = saved;
}

#[test]
fn queued_drops_survive_refusal_and_reload_without_replaying_edits() {
    use crate::item_spawn::tick;
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for deferred in [false, true] {
        let mut host = CraftHost::new("minecraft:oak_log", None);
        queue_diamond(&mut host);
        let destination = host.nether();
        host.active_level = destination;
        host.level_loaded = true;
        host.reject_entity = !deferred;
        host.reject_at_commit = deferred;
        host.tick_time = Some(12);
        tick(&mut host, destination);
        assert!(host.drops.is_empty());
        assert_eq!(host.spawn_attempts, 1);
        host.game.attachments = mod_api::Attachments::from_nbt(host.game.attachments.to_nbt());
        host.reject_entity = false;
        host.reject_at_commit = false;
        host.cancel_spawn = true;
        host.tick_time = Some(13);
        tick(&mut host, destination);
        assert_eq!(host.spawn_attempts, 1);
        host.tick_time = Some(20);
        tick(&mut host, destination);
        host.game.attachments = mod_api::Attachments::from_nbt(host.game.attachments.to_nbt());
        host.tick_time = Some(40);
        tick(&mut host, destination);
        assert_eq!(
            host.drops,
            [(AT.map(f64::from), host.stock("minecraft:diamond", 2), 10)]
        );
        assert_eq!(host.spawn_attempts, 2);
        assert_eq!(host.spawn_calls.len(), 1);
    }
}

#[test]
fn queued_drops_preserve_same_world_appends_during_join() {
    use crate::item_spawn::tick;
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    queue_diamond(&mut host);
    let destination = host.nether();
    host.active_level = destination;
    host.level_loaded = true;
    host.spawn_callback = Some(queue_diamond);
    tick(&mut host, destination);
    assert_eq!(host.drops.len(), 1);
    host.game.attachments = mod_api::Attachments::from_nbt(host.game.attachments.to_nbt());
    tick(&mut host, destination);
    tick(&mut host, destination);
    assert_eq!(host.drops.len(), 2);
    assert_eq!(host.drops[0], host.drops[1]);
    assert_eq!(host.spawn_calls.len(), 2);
}

#[test]
fn queued_drops_keep_unresolved_stacks_without_blocking_later_rows() {
    use crate::item_spawn::tick;
    fn rows(data: &mut Compound) -> &mut Vec<Tag> {
        let Tag::List(rows) = data
            .get_mut(&"slimefun".into())
            .unwrap()
            .get_mut("item_spawn_pending")
            .unwrap()
            .get_mut("value")
            .unwrap()
            .get_mut("minecraft:the_nether")
            .unwrap()
        else {
            panic!("missing queue")
        };
        rows
    }
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    queue_diamond(&mut host);
    let destination = host.nether();
    host.active_level = destination;
    let mut saved = host.game.attachments.to_nbt();
    let mut unknown = rows(&mut saved)[0].clone();
    *unknown.get_mut("item").unwrap().get_mut("id").unwrap() = Tag::String("other:missing".into());
    rows(&mut saved).insert(0, unknown.clone());
    host.game.attachments = mod_api::Attachments::from_nbt(saved);
    tick(&mut host, destination);
    tick(&mut host, destination);
    assert_eq!(host.drops.len(), 1);
    assert_eq!(
        rows(&mut host.game.attachments.to_nbt()).as_slice(),
        [unknown]
    );
}

#[test]
fn queued_drops_wait_until_the_outer_transaction_closes() {
    use crate::item_spawn::tick;
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    queue_diamond(&mut host);
    let destination = host.nether();
    host.active_level = destination;
    host.level_loaded = true;
    host.transaction(|host, _| {
        tick(host, destination);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(host.spawn_attempts, 0);
    tick(&mut host, destination);
    assert_eq!(host.drops.len(), 1);
}

#[test]
fn rejected_edited_spawn_does_not_draw_randomness_and_cargo_is_exact() {
    use crate::item_spawn::{Reason, drop_item};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    let level = host.active_level;
    let player = host.game.player(1).unwrap();
    let item = host.stock("minecraft:oak_log", 1);
    let expected_rng = host.random.clone().next_double();
    for response in [
        "bad JSON".into(),
        json!({"dimension":"missing:world","position":AT,"item":{"id":"minecraft:diamond","count":2}}).to_string(),
        json!({"dimension":"minecraft:overworld","position":AT,"item":{"id":"minecraft:air","count":2}}).to_string(),
    ] {
        host.spawn_response = Some(response);
        assert_eq!(drop_item(&mut host, level, AT, item.clone(), Reason::ChristmasPresent, Some(player)), Ok(()));
    }
    assert!(host.drops.is_empty());
    assert_eq!(host.random.clone().next_double(), expected_rng);
    assert_eq!(
        host.spawn_calls[0].0,
        json!({"reason":"CHRISTMAS_PRESENT_OPENED","player":crate::pm_profile::uuid_string(player.uuid())})
    );
    host.spawn_response = None;
    assert_eq!(
        drop_item(
            &mut host,
            level,
            AT,
            item.clone(),
            Reason::CargoOverflow,
            None
        ),
        Ok(())
    );
    assert_eq!(
        host.spawn_calls.last().unwrap().0,
        json!({"reason":"CARGO_OVERFLOW","player":null})
    );
    assert_eq!(host.drops, [(AT.map(f64::from), item, 10)]);
    assert_eq!(host.random.next_double(), expected_rng);
}

#[test]
fn multiblock_craft_washer_dispatches_only_the_pulverized_path_used_by_paper() {
    use crate::items::{PULVERIZED_ORE, SIFTED_ORE};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(3);
    for (input, count, dispatched) in [
        (PULVERIZED_ORE, 1, true),
        (SIFTED_ORE, 1, false),
        (crate::items::Kind::Vanilla("minecraft:sand"), 2, false),
    ] {
        for cancelled in [false, true] {
            let reply = (!cancelled).then_some(edited.clone());
            let mut host = CraftHost::new("minecraft:oak_log", reply);
            let mut slots = vec![None; 9];
            slots[0] = input.stack(&host, count + 1);
            host.dispenser(CAULDRON, slots.clone());
            host.chest(FIRST, vec![None; 2]);
            host.activate_dispenser(Machine::Washing);
            assert_eq!(host.calls.len(), usize::from(dispatched));
            if dispatched {
                assert_eq!(host.calls[0].0["multiblock"], "ORE_WASHER");
                assert_eq!(host.calls[0].0["input"][0]["count"], count + 1);
                assert_eq!(host.dispenser_at_event, Some(slots.clone()));
            }
            if dispatched && cancelled {
                assert_eq!(host.slots(CAULDRON), slots);
                assert_eq!(host.slots(FIRST), [None, None]);
                assert!(host.sounds.is_empty());
            } else {
                assert_eq!(host.slots(CAULDRON)[0], input.stack(&host, 1));
                let output = host.slots(FIRST)[0].as_ref().unwrap();
                if dispatched {
                    assert_eq!(*output, decorated(&host, 3, &components));
                } else {
                    assert_ne!(output.item().id(&host), "minecraft:diamond");
                }
            }
        }
    }
}

#[test]
fn washer_reuses_the_last_sifted_ore_slot_only_after_output_admission() {
    use crate::items::{SIFTED_ORE, STONE_CHUNK};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for has_room in [false, true] {
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let mut slots = vec![Some(host.stock("minecraft:diamond", 64)); 9];
        slots[0] = SIFTED_ORE.stack(&host, 1);
        if has_room {
            slots[8] = None;
        }
        host.dispenser(CAULDRON, slots.clone());
        host.activate_dispenser(Machine::Washing);
        let result = host.slots(CAULDRON);
        if has_room {
            assert!(
                WASHER_DUSTS
                    .iter()
                    .any(|dust| result[0] == dust.stack(&host, 1))
            );
            assert_eq!(result[1..8], slots[1..8]);
            assert_eq!(result[8], STONE_CHUNK.stack(&host, 1));
            assert_eq!(host.dispenser_debits, [(0, 1)]);
        } else {
            assert_eq!(result, slots);
            assert!(host.dispenser_debits.is_empty());
            assert_eq!(host.messages.len(), 1);
        }
        assert!(host.calls.is_empty() && host.drops.is_empty());
    }
}

#[test]
fn washer_only_allows_a_chest_without_empty_slots_in_legacy_mode() {
    use crate::items::{SIFTED_ORE, STONE_CHUNK};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for legacy in [false, true] {
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let mut slots = vec![Some(host.stock("minecraft:diamond", 64)); 9];
        slots[0] = SIFTED_ORE.stack(&host, 1);
        host.dispenser(CAULDRON, slots.clone());
        let mut chest: Vec<_> = WASHER_DUSTS
            .iter()
            .map(|dust| dust.stack(&host, 1))
            .collect();
        chest.push(STONE_CHUNK.stack(&host, 1));
        host.chest(FIRST, chest.clone());
        host.activate_dispenser_with(
            Machine::Washing,
            Settings {
                legacy_ore_washer: legacy,
                ..Settings::default()
            },
        );
        if legacy {
            assert_eq!(host.slots(CAULDRON)[0], None);
            let result = host.slots(FIRST);
            assert_eq!(result[WASHER_DUSTS.len()], STONE_CHUNK.stack(&host, 2));
            let dusts = &result[..WASHER_DUSTS.len()];
            assert_eq!(
                dusts
                    .iter()
                    .flatten()
                    .filter(|stack| stack.count() == 2)
                    .count(),
                1
            );
        } else {
            assert_eq!(host.slots(CAULDRON), slots);
            assert_eq!(host.slots(FIRST), chest);
        }
    }
}

#[test]
fn washer_pays_sand_from_the_first_matching_stack_and_rolls_back_a_failed_debit() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for refuse_second in [false, true] {
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let mut slots = vec![None; 9];
        slots[0] = Some(host.stock("minecraft:sand", 1));
        slots[2] = Some(host.stock("minecraft:sand", 2));
        host.dispenser(CAULDRON, slots.clone());
        host.chest(FIRST, vec![None]);
        host.refuse_debit_slot = refuse_second.then_some(2);
        host.activate_dispenser(Machine::Washing);
        assert_eq!(host.dispenser_debits, [(0, 1), (2, 1)]);
        if refuse_second {
            assert_eq!(host.slots(CAULDRON), slots);
            assert_eq!(host.slots(FIRST), [None]);
            assert!(host.sounds.is_empty());
        } else {
            assert_eq!(host.slots(CAULDRON)[0], None);
            assert_eq!(host.slots(CAULDRON)[2], slots[0]);
            assert_eq!(host.slots(FIRST), [crate::items::SALT.stack(&host, 1)]);
        }
        assert!(host.calls.is_empty() && host.drops.is_empty());
    }
}

#[test]
fn a_numbered_backpack_cannot_merge_with_a_blank_template_in_the_output_chest() {
    use crate::backpacks::{BackpackId, BackpackStore, GlobalBackpacks};
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", None);
    let recipe = crate::recipes::crafting()
        .find(|recipe| recipe.output.kind.id() == "MEDIUM_BACKPACK")
        .unwrap();
    let player = host.game.players.get_mut(1).unwrap();
    let Tag::Compound(researches) = player
        .persistent_data
        .get_mut(&"PlayerPersisted".into())
        .unwrap()
    else {
        panic!("missing research data");
    };
    researches.insert(
        format!("slimefun:{}", recipe.research.id).as_str().into(),
        Tag::Byte(1),
    );
    let inputs = recipe
        .inputs
        .map(|kind| kind.map(|kind| kind.stack(&host, 1).unwrap()));
    let template = recipe.output.kind.stack(&host, 1).unwrap();
    host.response = crate::item_action::stack_value(&host, &template);
    host.dispenser(CAULDRON, inputs.to_vec());
    host.chest(SECOND, vec![Some(template.clone())]);
    let id = BackpackId {
        owner: 1,
        number: 0,
    };
    host.activate_dispenser(Machine::Crafting);
    assert_eq!(host.slots(SECOND), [Some(template)]);
    assert!(host.drops.is_empty());
    assert!(GlobalBackpacks.load(&mut host, id).unwrap().is_none());
    assert_eq!(host.slots(CAULDRON), inputs);

    host.inventory(SECOND, vec![None]);
    host.activate_dispenser(Machine::Crafting);
    assert!(host.slots(CAULDRON).iter().all(Option::is_none));
    assert!(host.slots(SECOND)[0].is_some());
    assert!(GlobalBackpacks.load(&mut host, id).unwrap().is_some());
}

#[test]
fn workbenches_preserve_inputs_of_borrowed_packs_when_either_player_is_synchronized() {
    use crate::backpacks::{
        BackpackId, BackpackStore, GlobalBackpacks, assign_item_id, stage_snapshot_bag,
    };

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (machine, result, size) in [
        (Machine::Crafting, "MEDIUM_BACKPACK", 9),
        (Machine::MagicCrafting { table: AT }, "BOUND_BACKPACK", 36),
    ] {
        for (actor_sync, owner_sync, handover, allowed) in [
            (false, false, false, true),
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
        ] {
            let mut host = CraftHost::new("minecraft:oak_log", None);
            let recipe = crate::recipes::crafting()
                .chain(crate::recipes::magic_crafting())
                .find(|recipe| recipe.output.kind.id() == result)
                .unwrap();
            let player = host.game.players.get_mut(1).unwrap();
            let Tag::Compound(researches) = player
                .persistent_data
                .get_mut(&"PlayerPersisted".into())
                .unwrap()
            else {
                panic!("missing research data");
            };
            researches.insert(
                format!("slimefun:{}", recipe.research.id).as_str().into(),
                Tag::Byte(1),
            );
            let id = BackpackId {
                owner: 42,
                number: 1,
            };
            let record =
                stage_snapshot_bag(&host, id.number, std::iter::repeat_n(&[][..], size), |_| {
                    None
                })
                .unwrap();
            (&mut host as &mut dyn ServerHost)
                .transaction(|host, tx| GlobalBackpacks.save(host, tx, id, record))
                .unwrap();
            let section = Identifier::parse("slimefun:profile").unwrap();
            if actor_sync {
                host.game
                    .transfer_profiles
                    .insert((1, section.clone()), (20, Vec::new()));
            }
            if owner_sync {
                host.game
                    .transfer_profiles
                    .insert((42, section), (21, Vec::new()));
            }
            if handover {
                host.game.frozen_player_handovers.insert(1, 22);
            }
            let mut slots = recipe
                .inputs
                .map(|kind| kind.map(|kind| kind.stack(&host, 1).unwrap()));
            assign_item_id(slots[4].as_mut().unwrap(), id).unwrap();
            let output = recipe
                .output
                .kind
                .stack(&host, recipe.output.count)
                .unwrap();
            host.response = crate::item_action::stack_value(&host, &output);
            host.dispenser(CAULDRON, slots.to_vec());
            host.chest(SECOND, vec![None; 9]);
            host.activate_dispenser(machine);
            if allowed {
                assert!(host.slots(CAULDRON).iter().all(Option::is_none));
            } else {
                assert_eq!(host.slots(CAULDRON), slots);
                assert!(host.slots(SECOND).iter().all(Option::is_none));
                assert!(host.tasks.is_empty());
            }
        }
    }
}

#[test]
fn multiblock_craft_smelteries_keep_original_output_admission_and_fire_rules() {
    use crate::items::IRON_DUST;

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(3);
    let heat = [4, 62, 9];
    for (makeshift, cancelled) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut host = CraftHost::new("minecraft:oak_log", (!cancelled).then_some(edited.clone()));
        let mut slots = vec![None; 9];
        slots[4] = IRON_DUST.stack(&host, 2);
        host.dispenser(CAULDRON, slots.clone());
        host.fire = Some(heat);
        let original = host.stock("minecraft:iron_ingot", 63);
        host.chest(
            FIRST,
            vec![
                Some(original.clone()),
                Some(decorated(&host, 63, &components)),
            ],
        );
        host.chest(SECOND, vec![None]);
        let machine = Machine::Smelting { heat, makeshift };
        host.activate_dispenser_with(
            machine,
            Settings {
                fire_breaking_chance: 0,
                ..Settings::default()
            },
        );
        assert_eq!(host.calls.len(), 1);
        assert_eq!(host.calls[0].0["multiblock"], machine.paper_id());
        assert_eq!(
            host.calls[0].0["input"],
            json!([
                crate::item_action::stack_value(&host, &IRON_DUST.stack(&host, 1).unwrap())
                    .unwrap()
            ])
        );
        assert_eq!(
            host.calls[0].1,
            json!({"id": "minecraft:iron_ingot", "count": 1})
        );
        assert_eq!(host.dispenser_at_event, Some(slots.clone()));
        assert_eq!(host.fire, (cancelled || !makeshift).then_some(heat));
        assert_eq!(host.slots(SECOND), [None]);
        if cancelled {
            assert_eq!(host.slots(CAULDRON), slots);
            assert_eq!(
                host.slots(FIRST),
                [Some(original), Some(decorated(&host, 63, &components))]
            );
            assert!(host.sounds.is_empty());
        } else {
            assert_eq!(host.slots(CAULDRON)[4], IRON_DUST.stack(&host, 1));
            assert_eq!(
                host.slots(FIRST),
                [Some(original), Some(decorated(&host, 64, &components))]
            );
            assert_eq!(host.sounds, ["minecraft:block.lava.pop"]);
        }
    }
}

#[test]
fn multiblock_craft_smeltery_preserves_duplicate_and_empty_recipe_template_entries() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = CraftHost::new("minecraft:oak_log", Some(replacement(2).0));
    let mut slots = vec![None; 9];
    slots[0] = Some(host.stock("minecraft:sugar", 1));
    host.dispenser(CAULDRON, slots);
    host.chest(FIRST, vec![None]);
    host.activate_dispenser_with(
        Machine::Smelting {
            heat: [4, 62, 9],
            makeshift: false,
        },
        Settings {
            fire_breaking_chance: 0,
            ..Settings::default()
        },
    );
    let input = host.calls[0].0["input"].as_array().unwrap();
    assert_eq!(input.len(), 9);
    let sugar = json!({"id": "minecraft:sugar", "count": 1});
    assert_eq!(&input[..2], &[sugar.clone(), sugar]);
    assert!(input[2..].iter().all(Value::is_null));
    assert!(host.slots(CAULDRON)[0].is_none());
    assert_eq!(host.dispenser_debits, [(0, 1)]);
    let (_, components) = replacement(2);
    assert_eq!(host.slots(FIRST), [Some(decorated(&host, 2, &components))]);
}

#[test]
fn multiblock_craft_smeltery_uses_paper_priority_and_pays_in_recipe_order() {
    use crate::items::{
        COPPER_INGOT, DAMASCUS_STEEL_INGOT, Kind, NICKEL_INGOT, RAW_CARBONADO, TIN_INGOT,
    };
    use crate::network_recipes::SYNTHETIC_SAPPHIRE;

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let iron = Kind::Vanilla("minecraft:iron_ingot");
    let recipe = |output| {
        crate::recipes::paper_smeltery_recipes()
            .iter()
            .copied()
            .find(|recipe| recipe.output.kind == output)
            .unwrap()
    };
    let (edited, components) = replacement(2);
    for (makeshift, winner, other) in [
        (false, SYNTHETIC_SAPPHIRE, DAMASCUS_STEEL_INGOT),
        (false, RAW_CARBONADO, NICKEL_INGOT),
        (false, iron, COPPER_INGOT),
        (true, iron, COPPER_INGOT),
        (true, COPPER_INGOT, TIN_INGOT),
    ] {
        let selected = recipe(winner);
        let alternative = recipe(other);
        let input_count = selected.inputs.len() + alternative.inputs.len();
        let failed_write = (selected.inputs.len() > 1).then(|| (Some(edited.clone()), true));
        for (response, refuse_payment) in [(None, false), (Some(edited.clone()), false)]
            .into_iter()
            .chain(failed_write)
        {
            let cancelled = response.is_none();
            let mut host = CraftHost::new("minecraft:oak_log", response);
            for output in [winner, other] {
                if let Some(research) = crate::recipes::output_research(output) {
                    host.saved_research().insert(
                        format!("slimefun:{}", research.id).as_str().into(),
                        Tag::Byte(1),
                    );
                }
            }
            let mut slots = vec![None; 9];
            for (index, input) in selected.inputs.iter().chain(alternative.inputs).enumerate() {
                slots[input_count - 1 - index] = input.kind.stack(&host, 1);
            }
            host.dispenser(CAULDRON, slots.clone());
            host.chest(FIRST, vec![None]);
            if refuse_payment {
                host.refuse_debit_slot = Some(input_count - 2);
            }
            let heat = [4, 62, 9];
            host.fire = Some(heat);
            host.activate_dispenser_with(
                Machine::Smelting { heat, makeshift },
                Settings {
                    fire_breaking_chance: 0,
                    ..Settings::default()
                },
            );
            assert_eq!(host.calls.len(), 1);
            assert_eq!(host.dispenser_at_event.as_deref(), Some(slots.as_slice()));
            let mut expected_input: Vec<_> = selected
                .inputs
                .iter()
                .map(|input| {
                    crate::item_action::stack_value(&host, &input.kind.stack(&host, 1).unwrap())
                        .unwrap()
                })
                .collect();
            if !makeshift && winner != iron {
                expected_input.resize(9, Value::Null);
            }
            assert_eq!(host.calls[0].0["input"], json!(expected_input));
            assert_eq!(
                host.calls[0].1,
                crate::item_action::stack_value(&host, &winner.stack(&host, 1).unwrap()).unwrap()
            );
            if cancelled || refuse_payment {
                assert_eq!(host.slots(CAULDRON), slots);
                assert_eq!(host.slots(FIRST), [None]);
                assert_eq!(host.fire, Some(heat));
                assert!(host.sounds.is_empty());
                if cancelled {
                    assert!(host.dispenser_debits.is_empty());
                    assert!(host.messages.is_empty());
                } else {
                    assert_eq!(
                        host.dispenser_debits,
                        [(input_count - 1, 1), (input_count - 2, 1)]
                    );
                    assert_eq!(host.messages.len(), 1);
                }
            } else {
                let mut expected_debits = Vec::new();
                for slot in (alternative.inputs.len()..input_count).rev() {
                    expected_debits.push((slot, 1));
                    slots[slot] = None;
                }
                assert_eq!(host.dispenser_debits, expected_debits);
                assert_eq!(host.slots(CAULDRON), slots);
                assert_eq!(host.slots(FIRST), [Some(decorated(&host, 2, &components))]);
                assert_eq!(host.fire, (!makeshift).then_some(heat));
            }
        }
    }
}

#[test]
fn multiblock_craft_hot_chocolate_returns_the_original_milks_glass_bottle() {
    use crate::items::{CHRISTMAS_CHOCOLATE_MILK, CHRISTMAS_HOT_CHOCOLATE};

    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (edited, components) = replacement(2);
    for response in [None, Some(edited.clone())] {
        let cancelled = response.is_none();
        let mut host = CraftHost::new("minecraft:oak_log", response);
        let template = CHRISTMAS_CHOCOLATE_MILK.stack(&host, 1).unwrap();
        let mut milk = template.clone();
        milk.apply_components(&Compound::from([
            ("minecraft:max_damage".into(), Tag::Int(10)),
            ("minecraft:max_stack_size".into(), Tag::Int(1)),
        ]))
        .unwrap();
        milk.set_damage(2);
        let mut slots = vec![None; 9];
        slots[7] = Some(milk.clone());
        host.dispenser(CAULDRON, slots.clone());
        host.chest(FIRST, vec![None]);
        let heat = [4, 62, 9];
        host.fire = Some(heat);
        host.activate_dispenser_with(
            Machine::Smelting {
                heat,
                makeshift: false,
            },
            Settings {
                fire_breaking_chance: 0,
                ..Settings::default()
            },
        );
        assert_eq!(host.dispenser_at_event.as_deref(), Some(slots.as_slice()));
        assert_eq!(
            host.calls[0].0["input"][0],
            crate::item_action::stack_value(&host, &template).unwrap()
        );
        assert_eq!(
            host.calls[0].1,
            crate::item_action::stack_value(
                &host,
                &CHRISTMAS_HOT_CHOCOLATE.stack(&host, 1).unwrap()
            )
            .unwrap()
        );
        if cancelled {
            assert_eq!(host.slots(CAULDRON), slots);
            assert_eq!(host.slots(FIRST), [None]);
            assert!(host.dispenser_debits.is_empty());
        } else {
            let bottle = host.slots(CAULDRON)[7].as_ref().unwrap();
            assert_eq!(bottle.item().id(&host), "minecraft:glass_bottle");
            assert_eq!(bottle.count(), 1);
            assert_eq!(bottle.damage_component(), Some(2));
            let patch = bottle.components().unwrap().as_nbt();
            let old = milk.components().unwrap().as_nbt();
            assert!(patch.get(&"minecraft:potion_contents".into()).is_none());
            for key in [
                "minecraft:custom_name",
                "minecraft:lore",
                "minecraft:custom_data",
            ] {
                assert!(old.get(&key.into()).is_some());
                assert_eq!(patch.get(&key.into()), old.get(&key.into()));
            }
            assert_eq!(host.slots(FIRST), [Some(decorated(&host, 2, &components))]);
            assert_eq!(host.dispenser_debits, [(7, 1)]);
        }
    }
}

#[test]
fn multiblock_reload_skips_disabled_recipes_before_debit_and_keeps_item_registration() {
    // Reload is global. Run the inventory under its own server configuration.
    const CHILD: &str = "SLIMEFUN_MACHINE_RELOAD_TEST";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "hand_machine::craft_tests::multiblock_reload_skips_disabled_recipes_before_debit_and_keeps_item_registration"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && log.contains("1 passed"),
            "{log}{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let config = "item-settings.STONE_CHUNK.enabled = false
                  item-settings.CARBON_CHUNK.enabled = false
                  item-settings.IRON_DUST.enabled = false";
    for disabled in [false, true, false] {
        crate::availability::configure(&if disabled { config } else { "" }.parse().unwrap());
        // A disabled display ingredient must be skipped even with a full stack
        // in the first slot. The next recipe costs eight flint.
        let mut host = CraftHost::new("minecraft:oak_log", Some(replacement(1).0));
        let mut slots = vec![None; 9];
        slots[0] = crate::items::STONE_CHUNK.stack(&host, 4);
        slots[1] = Some(host.stock("minecraft:flint", 8));
        host.dispenser(CAULDRON, slots.clone());
        host.chest(FIRST, vec![None]);
        host.activate_dispenser(Machine::Compressing);
        slots[usize::from(disabled)] = None;
        assert_eq!(host.slots(CAULDRON), slots);
        let describe = |id| crate::describe_recipe(id, Settings::default());
        let cobble = describe("minecraft:cobblestone");
        assert_eq!(
            cobble.iter().any(|s| s.contains("4 × STONE_CHUNK")),
            !disabled
        );
        assert!(cobble.iter().any(|s| s.contains("8 × minecraft:flint")));
        assert_eq!(
            describe("minecraft:iron_ingot")
                .iter()
                .any(|s| s.contains("IRON_DUST")),
            !disabled
        );

        // SlimefunItem.load adds this recipe via the output. Existing carbon
        // chunks can still be processed even if the item itself was disabled.
        let mut host = CraftHost::new("minecraft:oak_log", Some(replacement(1).0));
        let mut slots = vec![None; 9];
        slots[0] = PRESSING[0].input.kind.stack(&host, 1);
        host.dispenser(CAULDRON, slots);
        host.activate_dispenser(Machine::Pressing);
        assert_eq!(host.calls.len(), 1);
        assert!(host.slots(CAULDRON)[0].is_none());
    }
}

#[test]
fn enhanced_table_matches_a_legacy_motor_without_accepting_retitled_or_foreign_heads() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let recipe = crate::recipes::crafting()
        .find(|recipe| recipe.output.kind.id() == "ENHANCED_AUTO_CRAFTER")
        .unwrap();
    let motor = recipe
        .inputs
        .iter()
        .position(|cell| cell.is_some_and(|kind| kind.id() == "CRAFTING_MOTOR"))
        .unwrap();
    for mode in ["legacy", "retitled", "foreign"] {
        let mut host = CraftHost::new("minecraft:oak_log", Some(replacement(1).0));
        let mut slots = recipe
            .inputs
            .map(|cell| cell.and_then(|kind| kind.stack(&host, 1)));
        let mut stack = recipe.inputs[motor]
            .unwrap()
            .guide_stack(&host, 1, crate::guide::Language::ENGLISH)
            .unwrap();
        let mut parts = stack.components().unwrap().as_nbt().clone();
        parts.remove(&"minecraft:custom_data".into());
        match mode {
            "retitled" => {
                parts.insert("minecraft:custom_name".into(), Tag::String("Other".into()));
            }
            "foreign" => {
                parts.insert(
                    "minecraft:custom_data".into(),
                    crate::items::paper_item_data("BATTERY"),
                );
            }
            _ => {}
        }
        stack.set_components(parts).unwrap();
        slots[motor] = Some(stack);
        host.dispenser(CAULDRON, slots.to_vec());
        host.activate_dispenser(Machine::Crafting);
        assert_eq!(host.calls.len(), usize::from(mode == "legacy"), "{mode}");
        if mode != "legacy" {
            assert_eq!(host.slots(CAULDRON), slots);
        }
    }
}
