// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Mutex;

use mod_api::{
    __private::{
        ModPhase, PhaseOwner,
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::block_key,
    },
    AttachmentStore, Backend, BackendMut, BackendMutRef, BackendRef, BlockEntityError,
    BlockEntityRef, BlockKey, BlockSide, BlockState, BlockStateRecord, BlockUpdateFlags,
    BreakBlockEvent, ChunkRef, Compound, DimensionKey, DispenserSelectedEvent, EntityRef,
    ExplodeError, ExplosionDestroyError, ExplosionInteraction, ExplosionSettings, Flow, GameMode,
    Host, Identifier, ItemKey, ItemPlace, ItemStack, LegacyRandom, LevelRef, LevelWriteError,
    PlayerRef, RegistryEntry, ScheduleError, ScheduledTaskEvent, ServerHost, SoundSource,
    StackWriteError, Tag, TaskId, Transaction, TransactionSeal,
    prelude::{
        BlockEntitiesBackend, BlockEntitiesBackendMut, BlockEntitiesHost, BlockStatesHost,
        ConfigHost, EntitiesBackend, EntitiesHost, ItemsBackend, ItemsBackendMut, ItemsHost,
        ItemsServerHost, KeysBackend, KeysHost, LevelsBackend, LevelsBackendMut, LevelsHost,
        ModStateHost, ModStateServerHost, PlayersBackend, PlayersBackendMut, PlayersClientBackend,
        PlayersHost, TagsHost,
    },
    testing::FakeHost,
};
use serde_json::{Value, json};

use crate::{
    block_placer::Placers,
    explosive_tools::{EXPLOSIVE_PICKAXE, ExplosiveTools, RESEARCH},
    geo_deposits::{self, Resource},
    random::Rolls,
    spawner_repair::REINFORCED_SPAWNER,
};

const WORLD: &str = "minecraft:overworld";
const PRIMARY: [i32; 3] = [12, 64, 12];
const AFTER_EDIT: [i32; 3] = [18, 64, 12];
const FIRST: [i32; 3] = [11, 64, 12];
const SECOND: [i32; 3] = [13, 64, 12];
const LOCKED: [i32; 3] = [12, 64, 13];
const SOURCE: [i32; 3] = [4, 64, 9];
const TARGET: [i32; 3] = [5, 64, 9];
const MATERIALS: [&str; 6] = [
    "minecraft:air",
    "minecraft:stone",
    "minecraft:gold_block",
    "minecraft:dispenser",
    "minecraft:spawner",
    "minecraft:dirt",
];

struct EventHost {
    game: FakeHost,
    reply: Option<Value>,
    reply_unchanged: bool,
    events: Vec<(String, Value, Value)>,
    trace: Vec<&'static str>,
    broken: Vec<[i32; 3]>,
    original_material: &'static str,
    placed_material: Option<String>,
    spawner_data: Option<Compound>,
}

impl EventHost {
    fn new(reply: Option<Value>) -> Self {
        mod_api::__private::initialize().unwrap();
        let mut game = FakeHost::new();
        game.registries
            .resolve_items(
                [
                    EXPLOSIVE_PICKAXE.material(),
                    "minecraft:diamond_shovel",
                    "minecraft:diamond_axe",
                    "minecraft:netherite_pickaxe",
                    "minecraft:netherite_shovel",
                    "minecraft:netherite_axe",
                    MATERIALS[1],
                    MATERIALS[2],
                    MATERIALS[4],
                ]
                .map(|item| Identifier::parse(item).unwrap()),
            )
            .unwrap();
        Self {
            game,
            reply,
            reply_unchanged: false,
            events: Vec::new(),
            trace: Vec::new(),
            broken: Vec::new(),
            original_material: MATERIALS[1],
            placed_material: None,
            spawner_data: None,
        }
    }

    fn stock(&self, material: &str, count: u32) -> ItemStack {
        let key = self
            .item_key(&Identifier::parse(material).unwrap())
            .unwrap();
        ItemStack::new(key, count).unwrap()
    }

    fn source_items(&self) -> &[Option<ItemStack>] {
        &self
            .game
            .level
            .block_entity_at(SOURCE)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots
    }
}

use crate::item_action::with_large_components;

fn spawner_with_species(host: &EventHost, species: &str, count: u32) -> ItemStack {
    let mut stack = REINFORCED_SPAWNER.stack(host, count).unwrap();
    stack
        .apply_components(&Compound::from([(
            "minecraft:lore".into(),
            Tag::List(vec![Tag::String(
                format!("Type: {species}").as_str().into(),
            )]),
        )]))
        .unwrap();
    stack
}

impl Host for EventHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for EventHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for EventHost {}
impl BackendMut for EventHost {}
mod_api::impl_host_areas!(
    EventHost,
    except(
        block_entities,
        block_states,
        config,
        entities,
        items,
        keys,
        levels,
        mod_state,
        players,
        tags
    )
);
mod_api::impl_server_host_areas!(EventHost, except(items, mod_state));
mod_api::impl_backend_areas!(
    EventHost,
    except(block_entities, entities, items, keys, levels, players)
);
mod_api::impl_backend_mut_areas!(EventHost, except(block_entities, items, levels, players));

impl ConfigHost for EventHost {
    fn dimension(&self) -> &'static str {
        WORLD
    }
}
impl EntitiesHost for EventHost {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        self.game.level(dimension)
    }
}
impl EntitiesBackend for EventHost {
    fn entity_is_shift_key_down(&self, _: EntityRef) -> Option<bool> {
        Some(false)
    }
}
impl LevelsHost for EventHost {
    fn chunk(&self, level: LevelRef, pos: [i32; 2]) -> Option<ChunkRef> {
        Some(ChunkRef::new(level, pos))
    }
}
impl BlockEntitiesHost for EventHost {
    fn block_entity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
    fn block_entity_saved_attachment(
        &self,
        entity: BlockEntityRef,
        namespace: &str,
        name: &str,
    ) -> Option<Compound> {
        (self.game.block_entity(self.game.level.level(), SOURCE) == Some(entity)
            && namespace == "slimefun"
            && name == "block_placer")
            .then(|| {
                Compound::from([(
                    "owner".into(),
                    Tag::String("00000000000000000000000000000001".into()),
                )])
            })
    }
}
impl BlockEntitiesBackend for EventHost {
    fn block_entity_data(&self, entity: BlockEntityRef) -> Option<Compound> {
        assert_eq!(
            entity,
            self.block_entity(self.game.level.level(), TARGET).unwrap()
        );
        self.spawner_data.clone()
    }
}
impl BlockEntitiesBackendMut for EventHost {
    fn block_entity_merge_data(
        &mut self,
        entity: BlockEntityRef,
        data: Compound,
    ) -> Result<bool, BlockEntityError> {
        assert_eq!(
            entity,
            self.block_entity(self.game.level.level(), TARGET).unwrap()
        );
        assert_eq!(self.trace.last(), Some(&"placed"));
        self.spawner_data = Some(data);
        Ok(true)
    }
}
impl KeysHost for EventHost {
    fn block_key(&self, id: &str) -> Option<BlockKey> {
        MATERIALS
            .iter()
            .position(|&name| name == id)
            .map(|id| block_key(id as u32))
    }
    fn registry_entry(&self, registry: &str, id: &str) -> Option<RegistryEntry> {
        assert_eq!(registry, "minecraft:entity_type");
        Some(RegistryEntry::new(
            Identifier::parse(registry).ok()?,
            Identifier::parse(id).ok()?,
        ))
    }
}
impl KeysBackend for EventHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
    fn block_key_id(&self, key: BlockKey) -> String {
        MATERIALS
            .iter()
            .find(|id| self.block_key(id) == Some(key))
            .unwrap()
            .to_string()
    }
}
impl BlockStatesHost for EventHost {
    fn item_block(&self, item: ItemKey) -> Option<BlockKey> {
        self.block_key(&item.id(self))
    }
    fn block_state_default(&self, block: BlockKey) -> Option<BlockState> {
        Some(BlockStateRecord::new(block, 0).into())
    }
}
impl TagsHost for EventHost {
    fn block_in_tag(&self, _: BlockKey, _: &str) -> Option<bool> {
        Some(false)
    }
}
impl PlayersHost for EventHost {
    fn player(&self, id: u128) -> Option<PlayerRef> {
        self.game.player(id)
    }
}
impl PlayersClientBackend for EventHost {}
impl PlayersBackend for EventHost {
    fn player_selected_slot(&self, player: PlayerRef) -> Option<usize> {
        self.game.player_selected_slot(player)
    }
    fn player_is_fake(&self, _: PlayerRef) -> Option<bool> {
        Some(false)
    }
    fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
        Some(GameMode::Survival)
    }
    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        self.game.player_persistent_data(player)
    }
}
impl PlayersBackendMut for EventHost {
    fn player_tell(
        &mut self,
        _: PlayerRef,
        _: mod_api::Text,
    ) -> Result<bool, mod_api::TextFormError> {
        self.trace.push("message");
        Ok(true)
    }

    fn player_break_block_naturally(
        &mut self,
        player: PlayerRef,
        pos: [i32; 3],
        _: BlockState,
        tool: Option<&ItemStack>,
    ) -> bool {
        assert_eq!(self.trace.last(), Some(&"edit"));
        assert_ne!(pos, LOCKED);
        assert_eq!(
            tool,
            self.game.players.get(player.uuid()).unwrap().main_hand()
        );
        self.broken.push(pos);
        true
    }
}
impl mod_api::prelude::LevelsClientBackend for EventHost {}

impl LevelsBackend for EventHost {
    fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
        Some(WORLD.into())
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        level == self.game.level.level()
    }
    fn level_block(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockKey> {
        self.level_block_state(level, pos)
            .map(|state| state.block())
    }
    fn level_block_state(&self, _: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        let material = match pos {
            PRIMARY | AFTER_EDIT | FIRST => MATERIALS[1],
            SECOND | LOCKED => MATERIALS[5],
            SOURCE => MATERIALS[3],
            TARGET => self.placed_material.as_deref().unwrap_or(MATERIALS[0]),
            _ => MATERIALS[0],
        };
        self.block_state_default(self.block_key(material)?)
    }
    fn level_world_border(&self, _: LevelRef) -> Option<[f64; 4]> {
        Some([-100.0, -100.0, 100.0, 100.0])
    }
    fn level_allow_device_breaking(&self, _: LevelRef, _: u128, pos: [i32; 3]) -> bool {
        pos != LOCKED
    }
    fn level_allow_device_placement(&self, _: LevelRef, _: u128, _: [i32; 3]) -> bool {
        true
    }
    fn level_biome_at(&self, _: LevelRef, pos: [i32; 3]) -> Option<String> {
        assert_eq!(pos, [-16, 64, 16]);
        Some("minecraft:plains".into())
    }
    fn level_random(&self, _: LevelRef) -> Option<LegacyRandom> {
        Some(LegacyRandom::new(112))
    }
}
impl LevelsBackendMut for EventHost {
    fn level_explode(
        &mut self,
        _: LevelRef,
        _: Option<EntityRef>,
        _: [f64; 3],
        radius: f32,
        _: bool,
        _: ExplosionInteraction,
        _: ExplosionSettings,
    ) -> Result<(), ExplodeError> {
        assert_eq!(radius, 0.0);
        self.trace.push("visual");
        Ok(())
    }
    fn level_play_sound(
        &mut self,
        _: LevelRef,
        _: &str,
        _: [f64; 3],
        _: SoundSource,
        _: f32,
        _: f32,
    ) -> bool {
        self.trace.push("sound");
        true
    }
    fn level_filter_block_explosion(
        &mut self,
        _: LevelRef,
        origin: [i32; 3],
        positions: &[[i32; 3]],
    ) -> Result<Vec<[i32; 3]>, ExplosionDestroyError> {
        assert_eq!(origin, PRIMARY);
        assert_eq!(positions.len(), 26);
        self.trace.push("ordinary explosion");
        Ok(vec![FIRST, SECOND, LOCKED])
    }
    fn level_block_break_effect(
        &mut self,
        _: LevelRef,
        pos: [i32; 3],
        _: BlockState,
    ) -> Result<(), mod_api::LevelWriteError> {
        assert_eq!(pos, TARGET);
        self.trace.push("placement effect");
        Ok(())
    }
    fn level_set_block(
        &mut self,
        _: LevelRef,
        pos: [i32; 3],
        state: BlockState,
        _: BlockUpdateFlags,
    ) -> Result<bool, LevelWriteError> {
        assert_eq!(pos, TARGET);
        let material = state.block().id(self);
        assert_eq!(material, self.original_material);
        assert_eq!(self.source_items()[0].as_ref().unwrap().count(), 2);
        self.trace.push("placed");
        if material == MATERIALS[4] {
            self.game.level.block_entity(TARGET);
        }
        self.placed_material = Some(material);
        Ok(true)
    }
}
impl ItemsHost for EventHost {
    fn max_damage(&self, item: ItemKey) -> Option<u32> {
        self.game.max_damage(item)
    }

    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }
    fn item_default_component(&self, key: ItemKey, component: &str) -> Option<Tag> {
        self.game.item_default_component(key, component)
    }
}
impl ItemsBackend for EventHost {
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
impl ItemsBackendMut for EventHost {
    fn game_edit(
        &mut self,
        place: &ItemPlace,
        resource: &mod_api::ItemResource,
        tx: &Transaction,
    ) -> Result<bool, StackWriteError> {
        self.game.game_edit(place, resource, tx)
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
}
impl ItemsServerHost for EventHost {
    fn scratch_stack(
        &mut self,
        tx: &Transaction,
        _: ItemStack,
    ) -> Result<Option<ItemPlace>, StackWriteError> {
        assert_eq!(self.game.transaction_current().as_ref(), Some(tx));
        Ok(Some(ItemPlace::Scratch(0)))
    }
}
impl ModStateHost for EventHost {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for EventHost {
    fn edit_mod_action(&mut self, topic: &str, context: &str, proposed: &str) -> Option<String> {
        // The host refuses payloads above this limit before invoking listeners.
        if context.len() > 64 * 1024 || proposed.len() > 64 * 1024 {
            return None;
        }
        self.trace.push("edit");
        self.events.push((
            topic.into(),
            serde_json::from_str(context).unwrap(),
            serde_json::from_str(proposed).unwrap(),
        ));
        if self.reply_unchanged {
            Some(proposed.to_owned())
        } else {
            self.reply.as_ref().map(Value::to_string)
        }
    }
    fn schedule_task(&mut self, delay: u32, _: u64) -> Result<TaskId, ScheduleError> {
        assert_eq!(delay, 2);
        self.trace.push("schedule");
        Ok(TaskId(71))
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

#[test]
fn geo_generation_edits_saved_zeros_and_is_only_dispatched_for_new_reserves() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for reply in [Some(json!(0)), Some(json!(i32::MAX)), Some(json!(-1)), None] {
        let mut host = EventHost::new(reply.clone());
        let level = host.game.level.level();
        let resources = [
            Resource::Oil,
            Resource::NetherIce,
            Resource::Uranium,
            Resource::Salt,
        ];
        let result =
            geo_deposits::scan(&mut host, level, [-1, 64, 17], resources, &Rolls::default())
                .unwrap();
        assert_eq!(host.events.len(), 4);
        assert_eq!(
            host.events[1],
            (
                "slimefun:geo_resource_generation".into(),
                json!({
                    "dimension": WORLD, "environment": "NORMAL", "chunk": [-1, 1], "biome": "minecraft:plains",
                    "resource": "slimefun:nether_ice",
                }),
                json!(0)
            )
        );
        for ((_, amount), (_, _, proposed)) in result.iter().zip(&host.events) {
            let expected = reply
                .as_ref()
                .and_then(Value::as_u64)
                .unwrap_or_else(|| proposed.as_u64().unwrap());
            assert_eq!(u64::from(*amount), expected);
        }
        let readback =
            geo_deposits::scan(&mut host, level, [-1, 64, 17], resources, &Rolls::default())
                .unwrap();
        assert_eq!(readback, result);
        assert_eq!(host.events.len(), 4);
    }
}

// Smithing changes the base item but retains its component patch.
fn smith_tool(host: &EventHost, kind: crate::items::Kind, material: &str) -> ItemStack {
    let original = kind.stack(host, 1).unwrap();
    let mut upgraded = host.stock(material, 1);
    upgraded
        .set_components(original.components().unwrap().as_nbt().clone())
        .unwrap();
    upgraded
}

#[test]
fn netherite_explosive_tools_break_only_eligible_blocks_and_wear_the_actual_upgrade() {
    use crate::explosive_tools::EXPLOSIVE_SHOVEL;

    let _phase = PhaseOwner::scope(ModPhase::World);
    for (kind, material, expected) in [
        (
            EXPLOSIVE_PICKAXE,
            "minecraft:netherite_pickaxe",
            &[FIRST, SECOND][..],
        ),
        (
            EXPLOSIVE_SHOVEL,
            "minecraft:netherite_shovel",
            &[SECOND][..],
        ),
    ] {
        let mut host = EventHost::new(None);
        host.reply_unchanged = true;
        host.game
            .registries
            .item_component(kind.material(), "minecraft:max_damage", Tag::Int(1561))
            .item_component(material, "minecraft:max_damage", Tag::Int(2031));
        let mut stack = smith_tool(&host, kind, material);
        stack.set_damage(1600);
        assert!(!kind.matches_ingredient(&host, &stack));
        let data = host.game.join(1, 1);
        data.slots.insert(0, stack.clone());
        data.persistent_data.insert(
            "PlayerPersisted".into(),
            Tag::compound([(format!("slimefun:{}", RESEARCH.id).as_str(), Tag::Byte(1))]),
        );
        let player = host.game.player(1).unwrap();
        let level = host.game.level.level();
        let event = BreakBlockEvent {
            pos: PRIMARY,
            state: host.level_block_state(level, PRIMARY).unwrap(),
            exp_to_drop: &mut None,
            cancelled: false,
        };
        assert_eq!(
            ExplosiveTools::default().on_break(&mut host, player, level, &event, &Rolls::default()),
            Flow::Continue,
        );
        assert_eq!(host.trace, ["visual", "sound", "edit"]);
        assert_eq!(host.events[0].1["tool"], kind.id());
        assert_eq!(host.events[0].1["item_in_hand"]["id"], material);
        assert_eq!(host.broken, expected);
        stack.set_damage(1600 + expected.len() as u32);
        assert_eq!(host.game.players.get(1).unwrap().main_hand(), Some(&stack));
    }
}

#[test]
fn smithing_preserves_six_tool_research_gates_without_accepting_mismatched_materials() {
    use crate::{
        explosive_tools::EXPLOSIVE_SHOVEL,
        lumber_axe::{self, LUMBER_AXE},
        ore_tools::{OreTools, PICKAXE_OF_THE_SEEKER, PICKAXE_OF_VEIN_MINING},
        smelters_pickaxe::{SMELTERS_PICKAXE, SmeltersPickaxes},
    };
    let _phase = PhaseOwner::scope(ModPhase::World);
    let mut host = EventHost::new(None);
    host.game.join(1, 1);
    let player = host.game.player(1).unwrap();
    let level = host.game.level.level();
    let event = BreakBlockEvent {
        pos: PRIMARY,
        state: host.level_block_state(level, PRIMARY).unwrap(),
        exp_to_drop: &mut None,
        cancelled: false,
    };
    let rolls = Rolls::default();
    let guide = crate::guide::Guide::default();
    let ore = OreTools::default();
    let smelters = SmeltersPickaxes::default();
    let explosives = ExplosiveTools::default();
    let pick = "minecraft:netherite_pickaxe";
    let axe = "minecraft:netherite_axe";
    let shovel = "minecraft:netherite_shovel";
    for (kind, upgrade, wrong) in [
        (LUMBER_AXE, axe, pick),
        (PICKAXE_OF_THE_SEEKER, pick, shovel),
        (PICKAXE_OF_VEIN_MINING, pick, axe),
        (SMELTERS_PICKAXE, pick, shovel),
        (EXPLOSIVE_PICKAXE, pick, shovel),
        (EXPLOSIVE_SHOVEL, shovel, pick),
    ] {
        for (stack, valid) in [
            (smith_tool(&host, kind, upgrade), true),
            (smith_tool(&host, kind, wrong), false),
            (host.stock(upgrade, 1), false),
        ] {
            assert!(!kind.matches_ingredient(&host, &stack));
            host.game
                .players
                .get_mut(1)
                .unwrap()
                .slots
                .insert(0, stack.clone());
            let expected = if valid { Flow::Cancel } else { Flow::Continue };
            let flow = if kind == LUMBER_AXE {
                assert_eq!(
                    lumber_axe::strip(&mut host, player, &stack, PRIMARY),
                    expected
                );
                lumber_axe::allow_break(&mut host, player)
            } else if kind == SMELTERS_PICKAXE {
                smelters.prepare(&mut host, player, level, &event, &rolls)
            } else if kind == EXPLOSIVE_PICKAXE || kind == EXPLOSIVE_SHOVEL {
                explosives.on_break(&mut host, player, level, &event, &rolls)
            } else {
                if kind == PICKAXE_OF_THE_SEEKER {
                    assert_eq!(
                        ore.seek(
                            &guide,
                            &mut host,
                            player,
                            mod_api::Hand::Main,
                            &stack,
                            &rolls
                        ),
                        valid
                    );
                }
                ore.on_break(&mut host, player, level, &event, &rolls)
            };
            assert_eq!(flow, expected, "{}", kind.id());
            assert_eq!(host.game.players.get(1).unwrap().main_hand(), Some(&stack));
        }
    }
    assert_eq!(host.trace, ["message"; 8]);
    assert!(host.events.is_empty() && host.broken.is_empty());
}

#[test]
fn explosive_tool_edits_only_additional_breaks_after_the_ordinary_blast() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for (large, unchanged, reply, broken) in [
        (false, false, None, &[][..]),
        (
            false,
            false,
            Some(json!([SECOND, PRIMARY, AFTER_EDIT, LOCKED])),
            &[SECOND, AFTER_EDIT][..],
        ),
        (true, true, None, &[FIRST, SECOND][..]),
        (true, false, None, &[][..]),
        (
            true,
            false,
            Some(json!([SECOND, AFTER_EDIT])),
            &[SECOND, AFTER_EDIT][..],
        ),
    ] {
        let mut host = EventHost::new(reply);
        host.reply_unchanged = unchanged;
        let stack = EXPLOSIVE_PICKAXE.stack(&host, 1).unwrap();
        let stack = if large {
            with_large_components(&host, stack)
        } else {
            stack
        };
        let player = host.game.join(1, 1);
        player.slots.insert(0, stack);
        player.persistent_data.insert(
            "PlayerPersisted".into(),
            Tag::Compound(Compound::from([(
                format!("slimefun:{}", RESEARCH.id).as_str().into(),
                Tag::Byte(1),
            )])),
        );
        let player = host.game.player(1).unwrap();
        let level = host.game.level.level();
        let event = BreakBlockEvent {
            pos: PRIMARY,
            state: host.level_block_state(level, PRIMARY).unwrap(),
            exp_to_drop: &mut None,
            cancelled: false,
        };
        let tool = ExplosiveTools::default();
        tool.configure(
            &"[explosive-pickaxe]\ndamage-on-use = false\ncall-explosion-event = true"
                .parse()
                .unwrap(),
        );
        assert_eq!(
            tool.on_break(&mut host, player, level, &event, &Rolls::default()),
            Flow::Continue
        );
        assert_eq!(
            host.trace,
            ["visual", "sound", "ordinary explosion", "edit"]
        );
        assert_eq!(host.events[0].0, "slimefun:explosive_tool_break_blocks");
        assert_eq!(host.events[0].1["primary"], json!(PRIMARY));
        assert_eq!(host.events[0].2, json!([FIRST, SECOND]));
        let item = &host.events[0].1["item_in_hand"];
        if large {
            assert_eq!(
                item,
                &json!({"id": EXPLOSIVE_PICKAXE.material(), "count": 1, "components_omitted": true})
            );
        } else {
            assert!(item["components_nbt"].is_string());
        }
        assert_eq!(host.broken, broken);
    }
}

#[test]
fn placer_keeps_original_ordinary_item_and_consumes_one_only_after_the_event_and_delay() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for reply in [
        None,
        Some(json!({"id": "minecraft:gold_block", "count": 9})),
    ] {
        let accepted = reply.is_some();
        let mut host = EventHost::new(reply);
        let stack = host.stock(MATERIALS[1], 3);
        host.game
            .level
            .block_entity(SOURCE)
            .with_items(9)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = Some(stack.clone());
        let event = DispenserSelectedEvent {
            dimension: WORLD,
            pos: SOURCE,
            target: TARGET,
            slot: 0,
            stack: &stack,
            viewed: false,
            cancelled: false,
        };
        let placer = Placers::default();
        assert_eq!(placer.selected(&mut host, &event), Flow::Cancel);
        assert_eq!(
            host.events,
            [(
                "slimefun:block_placer_place".into(),
                json!({"dimension": WORLD, "block_placer": SOURCE, "target": TARGET}),
                json!({"id": MATERIALS[1], "count": 1}),
            )]
        );
        assert_eq!(host.source_items()[0], Some(stack));
        assert_eq!(
            host.trace,
            if accepted {
                &["edit", "schedule"][..]
            } else {
                &["edit"][..]
            }
        );
        placer.due(
            &mut host,
            &ScheduledTaskEvent {
                id: TaskId(71),
                owner: "slimefun",
                token: 0,
            },
            &Mutex::default(),
        );
        if accepted {
            assert_eq!(
                host.trace,
                ["edit", "schedule", "placement effect", "placed"]
            );
            assert_eq!(host.source_items()[0], Some(host.stock(MATERIALS[1], 2)));
        } else {
            assert_eq!(host.trace, ["edit"]);
            assert_eq!(host.source_items()[0], Some(host.stock(MATERIALS[1], 3)));
        }
    }
}

#[test]
fn placer_replaces_the_spawner_handlers_species_using_the_edited_item_components() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    let mut host = EventHost::new(None);
    let original = spawner_with_species(&host, "Pig", 3);
    let replacement = spawner_with_species(&host, "Zombie", 1);
    host.reply = crate::item_action::stack_value(&host, &replacement);
    host.original_material = MATERIALS[4];
    host.game
        .level
        .block_entity(SOURCE)
        .with_items(9)
        .items
        .as_mut()
        .unwrap()
        .slots[0] = Some(original.clone());
    let event = DispenserSelectedEvent {
        dimension: WORLD,
        pos: SOURCE,
        target: TARGET,
        slot: 0,
        stack: &original,
        viewed: false,
        cancelled: false,
    };
    let placer = Placers::default();
    assert_eq!(placer.selected(&mut host, &event), Flow::Cancel);
    assert_eq!(host.source_items()[0], Some(original.clone()));
    assert!(host.spawner_data.is_none());
    placer.due(
        &mut host,
        &ScheduledTaskEvent {
            id: TaskId(71),
            owner: "slimefun",
            token: 0,
        },
        &Mutex::default(),
    );
    assert_eq!(host.source_items()[0], original.shrink(1));
    assert_eq!(host.placed_material.as_deref(), Some("minecraft:spawner"));
    assert_eq!(
        host.spawner_data,
        Some(Compound::from([(
            "SpawnData".into(),
            Tag::compound([(
                "entity",
                Tag::compound([("id", Tag::String("minecraft:zombie".into()))])
            )]),
        )]))
    );
}

#[test]
fn placer_dispatches_an_oversized_original_without_losing_its_spawner_species() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for (unchanged, edited_species, reply) in [
        (true, None, None),
        (false, None, None),
        (false, Some("Zombie"), None),
        (
            false,
            None,
            Some(json!({"id": "minecraft:spawner", "count": 2, "components_omitted": true})),
        ),
    ] {
        let mut host = EventHost::new(reply);
        host.reply_unchanged = unchanged;
        let original = with_large_components(&host, spawner_with_species(&host, "Pig", 3));
        if let Some(species) = edited_species {
            host.reply =
                crate::item_action::stack_value(&host, &spawner_with_species(&host, species, 1));
        }
        host.original_material = MATERIALS[4];
        host.game
            .level
            .block_entity(SOURCE)
            .with_items(9)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = Some(original.clone());
        let event = DispenserSelectedEvent {
            dimension: WORLD,
            pos: SOURCE,
            target: TARGET,
            slot: 0,
            stack: &original,
            viewed: false,
            cancelled: false,
        };
        let placer = Placers::default();
        assert_eq!(placer.selected(&mut host, &event), Flow::Cancel);
        assert_eq!(host.events.len(), 1);
        assert_eq!(
            host.events[0].2,
            json!({
                "id": "minecraft:spawner", "count": 1, "components_omitted": true,
            })
        );
        assert_eq!(host.source_items()[0], Some(original.clone()));
        placer.due(
            &mut host,
            &ScheduledTaskEvent {
                id: TaskId(71),
                owner: "slimefun",
                token: 0,
            },
            &Mutex::default(),
        );
        let expected = if unchanged {
            Some("minecraft:pig")
        } else {
            edited_species.map(|_| "minecraft:zombie")
        };
        if let Some(species) = expected {
            assert_eq!(host.source_items()[0], original.shrink(1));
            assert_eq!(host.placed_material.as_deref(), Some("minecraft:spawner"));
            assert_eq!(
                host.spawner_data,
                Some(Compound::from([(
                    "SpawnData".into(),
                    Tag::compound([(
                        "entity",
                        Tag::compound([("id", Tag::String(species.into()))])
                    )]),
                )]))
            );
        } else {
            assert_eq!(host.source_items()[0], Some(original));
            assert!(host.spawner_data.is_none());
            assert_eq!(host.trace, ["edit"]);
        }
    }
}
