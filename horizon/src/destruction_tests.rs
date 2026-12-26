// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    __private::{
        ModPhase, PhaseOwner,
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::block_key,
    },
    AttachmentStore, Attachments, Backend, BackendMut, BackendMutRef, BackendRef, BlockEntityRef,
    BlockKey, BlockState, BlockStateRecord, BlockUpdateFlags, Compound, DimensionKey, EntityRef,
    Flow, Hooks, Host, HostTransaction, Identifier, ItemKey, ItemStack, LegacyRandom, LevelRef,
    LevelWriteError, ServerHost, StackWriteError, Tag, Transaction, TransactionLifecycle,
    TransactionSeal,
    prelude::{
        BlockEntitiesHost, BlockStatesHost, ConfigHost, EntitiesHost, ItemsHost, KeysBackend,
        KeysHost, LevelsBackend, LevelsBackendMut, LevelsClientBackend, ModStateHost,
        ModStateServerHost,
    },
    testing::FakeHost,
};

use crate::{factory, inventory_destruction, item_spawn, network_runtime, networks::Component};

const POS: [i32; 3] = [7, 64, -4];
const DIM: &str = "minecraft:overworld";
const DEVICES: [&str; 3] = [
    "ELECTRIC_FURNACE",
    "CARGO_NODE_INPUT",
    "CARGO_NODE_OUTPUT_ADVANCED",
];

// Keep the real transaction journal, saved marker and inventory. Only block
// replacement and the entity join decision are controlled by the test.
struct BreakHost {
    game: FakeHost,
    carrier: &'static str,
    removed: bool,
    refuse_removal: bool,
    refuse_spawn: Option<usize>,
    attempts: usize,
    drops: Vec<ItemStack>,
    now: i64,
}

impl Host for BreakHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for BreakHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for BreakHost {}
impl BackendMut for BreakHost {}
mod_api::impl_host_areas!(
    BreakHost,
    except(
        block_entities,
        block_states,
        config,
        items,
        keys,
        entities,
        mod_state
    )
);
mod_api::impl_server_host_areas!(BreakHost, except(mod_state));
mod_api::impl_backend_areas!(BreakHost, except(keys, levels));
mod_api::impl_backend_mut_areas!(BreakHost, except(levels));

impl ModStateHost for BreakHost {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for BreakHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }
    fn transaction_lifecycle(&self) -> TransactionLifecycle {
        self.game.transaction_lifecycle()
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }
}
impl ItemsHost for BreakHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, key: ItemKey) -> Option<u32> {
        self.game.max_stack_size(key)
    }
    fn item_default_component(&self, key: ItemKey, component: &str) -> Option<Tag> {
        self.game.item_default_component(key, component)
    }
}
impl BlockStatesHost for BreakHost {
    fn block_state_id(&self, id: &str) -> Option<BlockState> {
        (id == "minecraft:air").then(|| BlockStateRecord::new(block_key(0), 0).into())
    }
}
impl BlockEntitiesHost for BreakHost {
    fn block_entity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
        if self.removed {
            return None;
        }
        self.game.block_entity(level, pos)
    }
    fn block_entity_saved_attachment(
        &self,
        _: BlockEntityRef,
        namespace: &str,
        name: &str,
    ) -> Option<Compound> {
        assert!(!self.removed);
        self.game
            .attachments
            .persisted_value(namespace, name)
            .ok()?
            .cloned()
    }
}
impl ConfigHost for BreakHost {
    fn dimension(&self) -> &'static str {
        DIM
    }
}
impl EntitiesHost for BreakHost {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        (dimension == DIM).then(|| self.game.level.level())
    }
}
impl KeysHost for BreakHost {
    fn block_key(&self, id: &str) -> Option<BlockKey> {
        (id == self.carrier).then(|| block_key(1))
    }
}
impl KeysBackend for BreakHost {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
    fn block_key_id(&self, key: BlockKey) -> String {
        if key == block_key(0) {
            "minecraft:air".into()
        } else {
            self.carrier.into()
        }
    }
}
impl LevelsClientBackend for BreakHost {}
impl LevelsBackend for BreakHost {
    fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
        Some(DIM.into())
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_is_loaded(&self, level: LevelRef, pos: [i32; 3]) -> bool {
        self.level_in_place(level) && pos == POS
    }
    fn level_block(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockKey> {
        self.level_is_loaded(level, pos)
            .then(|| block_key(if self.removed { 0 } else { 1 }))
    }
    fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        Some(BlockStateRecord::new(self.level_block(level, pos)?, 0).into())
    }
    fn level_game_time(&self, _: LevelRef) -> Option<i64> {
        Some(self.now)
    }
    fn level_height(&self, _: LevelRef) -> Option<(i32, i32)> {
        Some((-64, 384))
    }
    fn level_random(&self, _: LevelRef) -> Option<LegacyRandom> {
        None
    }
}
impl LevelsBackendMut for BreakHost {
    fn level_set_block(
        &mut self,
        level: LevelRef,
        pos: [i32; 3],
        state: BlockState,
        _: BlockUpdateFlags,
    ) -> Result<bool, LevelWriteError> {
        assert!(self.level_is_loaded(level, pos) && !self.removed);
        assert_eq!(state.block(), block_key(0));
        self.removed = !self.refuse_removal;
        Ok(self.removed)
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
        assert!(self.removed && self.level_in_place(level));
        assert!(self.transaction_current().is_none());
        assert_eq!([x, y + 0.125, z], POS.map(f64::from));
        assert_eq!(delay, 10);
        self.attempts += 1;
        if self.refuse_spawn == Some(self.attempts) {
            return Ok(None);
        }
        self.drops.push(stack);
        Ok(Some(EntityRef::new(level.epoch(), self.attempts as u32)))
    }
}

type Break = fn(&mut dyn ServerHost, LevelRef, [i32; 3]) -> bool;

fn filled(id: &str) -> (BreakHost, Break, [ItemStack; 3]) {
    fixture(id, true)
}

fn fixture(id: &str, occupied: bool) -> (BreakHost, Break, [ItemStack; 3]) {
    let mut game = FakeHost::new();
    let [ore, ingot] =
        ["minecraft:iron_ore", "minecraft:iron_ingot"].map(|name| Identifier::parse(name).unwrap());
    game.registries
        .resolve_items([ore.clone(), ingot.clone()])
        .unwrap();
    let mut input = ItemStack::new(game.item_key(&ore).unwrap(), 4).unwrap();
    input
        .set_components(Compound::from([(
            "minecraft:custom_data".into(),
            Tag::compound([("batch", Tag::Int(73))]),
        )]))
        .unwrap();
    let output = ItemStack::new(game.item_key(&ingot).unwrap(), 7).unwrap();
    let stacks = [input.clone(), input, output];
    let (carrier, slots, destroy): (_, _, Break) = if id == "ELECTRIC_FURNACE" {
        (
            "minecraft:furnace",
            [19, 20, 25],
            factory::break_marked_machine,
        )
    } else {
        (
            "minecraft:player_wall_head",
            [19, 29, 39],
            inventory_destruction::break_without_shell,
        )
    };
    let level = game.level.level();
    game.level.block_entity(POS);
    network_runtime::Networks::default().bind_fixture_node(
        &mut game,
        level,
        POS,
        id,
        &toml::Table::new(),
        true,
    );
    if occupied {
        network_runtime::restore_installed_menu(
            &mut game,
            level,
            POS,
            id,
            Component::for_item(id).unwrap(),
            slots.into_iter().zip(stacks.iter().cloned()).collect(),
        )
        .unwrap();
    }
    let host = BreakHost {
        game,
        carrier,
        removed: false,
        refuse_removal: false,
        refuse_spawn: None,
        attempts: 0,
        drops: Vec::new(),
        now: 11,
    };
    (host, destroy, stacks)
}

impl BreakHost {
    fn reload(&mut self) {
        self.game.attachments = Attachments::from_nbt(self.game.attachments.to_nbt());
    }
    fn tick(&mut self, now: i64) {
        self.now = now;
        let level = self.game.level.level();
        item_spawn::tick(self, level);
    }
}

#[test]
fn destruction_returns_every_real_slot_once_without_the_shell() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for id in DEVICES {
        let (mut host, destroy, stacks) = filled(id);
        let level = host.game.level.level();
        destroy(&mut host, level, POS);
        assert!(host.removed, "{id}");
        assert_eq!(host.drops, stacks, "{id}");
        host.reload();
        host.tick(20);
        assert_eq!(host.attempts, 3, "{id}");
    }
}

#[test]
fn destruction_retries_only_the_rejected_identical_slot_after_reload() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for id in DEVICES {
        let (mut host, destroy, [first, second, last]) = filled(id);
        let level = host.game.level.level();
        host.refuse_spawn = Some(2);
        destroy(&mut host, level, POS);
        assert!(host.removed, "{id}");
        assert_eq!(host.drops, [first.clone(), last.clone()], "{id}");
        host.reload();
        host.tick(19);
        assert_eq!(host.attempts, 3, "{id}");
        host.tick(20);
        assert_eq!(host.drops, [first, last, second], "{id}");
        host.reload();
        host.tick(40);
        assert_eq!(host.attempts, 4, "{id}");
    }
}

#[test]
fn destruction_preserves_the_carrier_and_rolls_back_when_removal_fails() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for id in DEVICES {
        let (mut host, destroy, stacks) = filled(id);
        let level = host.game.level.level();
        let before = host.game.attachments.to_nbt();
        host.refuse_removal = true;
        destroy(&mut host, level, POS);
        host.reload();
        host.tick(20);
        assert!(!host.removed, "{id}");
        assert_eq!(host.attempts, 0, "{id}");
        assert_eq!(host.game.attachments.to_nbt(), before, "{id}");
        host.refuse_removal = false;
        destroy(&mut host, level, POS);
        assert!(host.removed, "{id}");
        assert_eq!(host.drops, stacks, "{id}");
    }
}

#[test]
fn destruction_refuses_to_replace_the_carrier_under_an_outer_transaction() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for id in DEVICES {
        let (mut host, destroy, stacks) = filled(id);
        let level = host.game.level.level();
        let before = host.game.attachments.to_nbt();
        host.transaction(|host, _| {
            destroy(host, level, POS);
            Ok::<_, ()>(())
        })
        .unwrap();
        host.tick(20);
        assert!(!host.removed, "{id}");
        assert_eq!(host.attempts, 0, "{id}");
        assert_eq!(host.game.attachments.to_nbt(), before, "{id}");
        destroy(&mut host, level, POS);
        assert_eq!(host.drops, stacks, "{id}");
    }
}

fn check_damage(host: &mut BreakHost, id: &str, dragon: Flow, ordinary: Flow) {
    let plugin = crate::Slimefun::default();
    let before = host.game.attachments.to_nbt();
    let state = host.game.level.level().block_state(host, POS).unwrap();
    for (kind, expected) in [
        ("minecraft:ender_dragon", dragon),
        ("minecraft:wither", ordinary),
    ] {
        let mut damage = mod_api::LivingDestroyBlockEvent {
            entity: 2,
            kind,
            pos: POS,
            state,
            cancelled: false,
        };
        assert_eq!(
            plugin.living_destroy_block(host, &mut damage),
            expected,
            "{id} {kind}"
        );
    }
    for (source_id, expected) in [
        ("minecraft:ender_dragon", dragon),
        ("minecraft:tnt", ordinary),
        ("minecraft:wither", ordinary),
    ] {
        let mut blocks = vec![POS];
        plugin.explosion_blocks(
            host,
            &mut mod_api::ExplosionBlocksEvent {
                dimension: DIM,
                source_id,
                entity_source: true,
                origin: POS,
                local_second: 0,
                blocks: &mut blocks,
                cancelled: false,
            },
        );
        assert_eq!(
            blocks.contains(&POS),
            expected == Flow::Continue,
            "{id} {source_id}"
        );
    }
    assert_eq!(host.game.attachments.to_nbt(), before, "{id}");
    assert!(!host.removed && host.attempts == 0, "{id}");
}

#[test]
fn dragon_protects_only_occupied_menus_while_wither_and_tnt_can_return_them() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for id in DEVICES {
        let (mut host, _, _) = filled(id);
        check_damage(&mut host, id, Flow::Cancel, Flow::Continue);
        let (mut empty, _, _) = fixture(id, false);
        check_damage(&mut empty, id, Flow::Continue, Flow::Continue);
    }
}

#[test]
fn malformed_return_queue_protects_occupied_menus_but_does_not_block_normal_mining() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for id in DEVICES {
        let (mut host, destroy, _) = filled(id);
        let level = host.game.level.level();
        let mut before = host.game.attachments.to_nbt();
        let Some(Tag::Compound(data)) = before.get_mut(&"slimefun".into()) else {
            panic!("missing network marker");
        };
        data.insert(
            "item_spawn_pending".into(),
            Tag::compound([("value", Tag::compound([(DIM, Tag::Int(1))]))]),
        );
        host.game.attachments = Attachments::from_nbt(before.clone());
        check_damage(&mut host, id, Flow::Cancel, Flow::Cancel);
        assert!(
            inventory_destruction::protected_at(
                &mut host,
                level,
                POS,
                inventory_destruction::Drops::BlockLoot,
            )
            .is_none(),
            "{id}"
        );
        destroy(&mut host, level, POS);
        assert!(!host.removed && host.attempts == 0, "{id}");
        assert_eq!(host.game.attachments.to_nbt(), before, "{id}");
    }
}
