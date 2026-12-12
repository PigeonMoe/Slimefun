// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::machine::{Dispenser, Machine, Settings};
use crate::recipes::{
    COMPRESSING, CRUSHING, GRINDING, JUICER, JUICING, PRESSING, PRESSURE_CHAMBER, SingleRecipe,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::{block_key, dimension_key},
    },
    AttachmentStore, BackendMutRef, BackendRef, BlockEntityRef, BlockKey, BlockSide, BlockState,
    BlockStateRecord, Compound, DimensionKey, EntityRef, ItemKey, LegacyRandom, RandomSource,
    RegistryEntry, ScheduleError, ScheduledTaskEvent, StackWriteError, Tag, TaskId, TextFormError,
    Transaction, TransactionSeal,
    prelude::{
        BlockEntitiesBackend, BlockEntitiesHost, ConfigHost, EntitiesHost, ItemsBackend,
        ItemsBackendMut, ItemsHost, ItemsServerHost, KeysBackend, KeysHost, LevelsBackend,
        LevelsBackendMut, LevelsHost, ModStateHost, ModStateServerHost, PlayersBackend,
        PlayersBackendMut, PlayersClientBackend, PlayersClientBackendMut, PlayersHost, PlayersServerHost,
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
    game: FakeHost,
    response: Option<Value>,
    calls: Vec<(Value, Value, u32)>,
    spawn_calls: Vec<(Value, Value)>,
    cancel_spawn: bool,
    spawn_response: Option<String>,
    pub(crate) auxiliary_response: Option<Option<String>>,
    pub(crate) auxiliary_actions: Vec<(String, Value, Value)>,
    pub(crate) notifications: Vec<(String, Value)>,
    pub(crate) reject_entity: bool,
    pub(crate) active_level: LevelRef,
    pub(crate) level_loaded: bool,
    chests: Vec<[i32; 3]>,
    dispenser: Option<[i32; 3]>,
    dispenser_at_event: Option<Vec<Option<ItemStack>>>,
    locked: bool,
    pub(crate) drops: Vec<([f64; 3], ItemStack, u32)>,
    tasks: Vec<(u32, TaskId)>,
    sounds: Vec<String>,
    messages: Vec<Text>,
    game_mode: GameMode,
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
        config,
        entities,
        items,
        keys,
        levels,
        mod_state,
        players
    )
);
mod_api::impl_server_host_areas!(CraftHost, except(items, mod_state, players));
mod_api::impl_backend_areas!(
    CraftHost,
    except(block_entities, items, keys, levels, players)
);
mod_api::impl_backend_mut_areas!(CraftHost, except(items, levels, players));
impl PlayersBackendMut for CraftHost {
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
impl ItemsHost for CraftHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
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
}
impl PlayersHost for CraftHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for CraftHost {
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

impl PlayersBackend for CraftHost {
    fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
        Some(self.game_mode)
    }

    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        player.persistent_data(&self.game)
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
        (self.level_in_place(level) && self.chests.contains(&pos))
            .then(|| BlockStateRecord::new(block_key(0), 0).into())
    }

    fn level_game_time(&self, _: LevelRef) -> Option<i64> {
        None
    }

    fn level_random(&self, _: LevelRef) -> Option<LegacyRandom> {
        Some(self.random.clone())
    }
}
impl LevelsBackendMut for CraftHost {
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
        if self.reject_entity {
            return Ok(None);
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
        self.game.container_extract(at, slot, max, tx)
    }

    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        ItemsBackendMut::game_stack(&mut self.game, place)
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
        ) {
            self.auxiliary_actions.push((
                topic.to_owned(),
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposed).unwrap(),
            ));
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
                    "minecraft:oak_log",
                    "minecraft:oak_planks",
                    "minecraft:diamond",
                    "minecraft:gravel",
                    "minecraft:flint",
                    "minecraft:magma_block",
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
                .chain(
                    crate::recipes::crafting()
                        .chain(crate::recipes::magic_crafting())
                        .filter(|recipe| {
                            matches!(
                                recipe.output.kind.id(),
                                "MEDIUM_BACKPACK" | "BOUND_BACKPACK"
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
                ]
                .map(|id| (format!("slimefun:{id}").as_str().into(), Tag::Byte(1)))
                .into(),
            ),
        );
        let active_level = game.level.level();
        Self {
            game,
            response,
            calls: Vec::new(),
            spawn_calls: Vec::new(),
            cancel_spawn: false,
            spawn_response: None,
            auxiliary_response: None,
            auxiliary_actions: Vec::new(),
            notifications: Vec::new(),
            reject_entity: false,
            active_level,
            level_loaded: true,
            chests: Vec::new(),
            dispenser: None,
            dispenser_at_event: None,
            locked: false,
            drops: Vec::new(),
            tasks: Vec::new(),
            sounds: Vec::new(),
            messages: Vec::new(),
            game_mode: GameMode::Survival,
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
            Settings::default(),
            &Rolls::default(),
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
    assert!(host.sounds.is_empty() && host.tasks.is_empty() && host.drops.is_empty());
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
            let record = stage_snapshot_bag(
                &host, id.number, std::iter::repeat_n(&[][..], size), |_| None,
            ).unwrap();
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
