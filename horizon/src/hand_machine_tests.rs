// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::block_key,
    },
    AttachmentStore, BackendMutRef, BackendRef, BlockKey, BlockSide, BlockState, BlockStateRecord,
    Compound, DimensionKey, EntityRef, ItemKey, LegacyRandom, RegistryEntry, ScheduleError,
    ScheduledTaskEvent, StackWriteError, Tag, TaskId, Transaction, TransactionSeal,
    prelude::{
        ConfigHost, ItemsBackend, ItemsBackendMut, ItemsHost, ItemsServerHost, KeysBackend,
        KeysHost, LevelsBackend, LevelsBackendMut, ModStateHost, ModStateServerHost,
        PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersClientBackendMut,
        PlayersHost,
    },
    testing::FakeHost,
};
use serde_json::{Value, json};

const AT: [i32; 3] = [4, 64, 9];
const CAULDRON: [i32; 3] = [4, 63, 9];
const FIRST: [i32; 3] = [4, 63, 8];
const SECOND: [i32; 3] = [5, 63, 9];
const SAW_CHEST: [i32; 3] = [5, 64, 9];

struct CraftHost {
    game: FakeHost,
    response: Option<Value>,
    calls: Vec<(Value, Value, u32)>,
    chests: Vec<[i32; 3]>,
    drops: Vec<([f64; 3], ItemStack, u32)>,
    tasks: Vec<(u32, TaskId)>,
    sounds: Vec<String>,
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
mod_api::impl_host_areas!(CraftHost, except(config, items, keys, mod_state, players));
mod_api::impl_server_host_areas!(CraftHost, except(items, mod_state));
mod_api::impl_backend_areas!(CraftHost, except(items, keys, levels, players));
mod_api::impl_backend_mut_areas!(CraftHost, except(items, levels, players));
impl PlayersBackendMut for CraftHost {}
impl PlayersClientBackendMut for CraftHost {}
impl PlayersClientBackend for CraftHost {}

impl ConfigHost for CraftHost {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl ItemsHost for CraftHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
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
impl PlayersBackend for CraftHost {
    fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
        Some(self.game_mode)
    }

    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        player.persistent_data(&self.game)
    }
}
impl LevelsBackend for CraftHost {
    fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
        Some("minecraft:overworld".into())
    }

    fn level_in_place(&self, level: LevelRef) -> bool {
        level == self.game.level.level()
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
    fn edit_mod_action(&mut self, topic: &str, context: &str, proposed: &str) -> Option<String> {
        assert_eq!(topic, "slimefun:multiblock_craft");
        assert!(self.tasks.is_empty() && self.drops.is_empty() && self.sounds.is_empty());
        self.calls.push((
            serde_json::from_str(context).unwrap(),
            serde_json::from_str(proposed).unwrap(),
            self.held().count(),
        ));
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
    fn new(input: &str, response: Option<Value>) -> Self {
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
                ]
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
                [TABLE_SAW.id, AUTOMATED_PANNING_MACHINE.id]
                    .map(|id| (format!("slimefun:{id}").as_str().into(), Tag::Byte(1)))
                    .into(),
            ),
        );
        Self {
            game,
            response,
            calls: Vec::new(),
            chests: Vec::new(),
            drops: Vec::new(),
            tasks: Vec::new(),
            sounds: Vec::new(),
            game_mode: GameMode::Survival,
            random: LegacyRandom::new(7264),
        }
    }

    fn held(&self) -> &ItemStack {
        self.game.players.get(1).unwrap().main_hand().unwrap()
    }

    fn stock(&self, id: &str, count: u32) -> ItemStack {
        ItemStack::new(
            self.item_key(&Identifier::parse(id).unwrap()).unwrap(),
            count,
        )
        .unwrap()
    }

    fn chest(&mut self, pos: [i32; 3], slots: Vec<Option<ItemStack>>) {
        let level = self.game.level.level();
        self.chests.push(pos);
        let capacity = slots.len();
        self.game
            .level
            .block_entity(pos)
            .with_items(capacity)
            .items
            .as_mut()
            .unwrap()
            .slots = slots;
        assert!(output_chest::restore_paper_marker(self, level, pos));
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
