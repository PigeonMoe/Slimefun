// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::{
        ModPhase, PhaseOwner,
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::block_key,
    },
    Backend, BackendMut, BackendMutRef, BackendRef, BlockEntityRef, BlockKey, BlockSide,
    BlockStateRecord, DimensionKey, ItemKey, LevelWriteError, StackWriteError, Tag,
    TransactionSeal,
    prelude::{
        BlockEntitiesHost, BlockStatesHost, ConfigHost, ItemsBackend, ItemsBackendMut, ItemsHost,
        KeysBackend, KeysHost, LevelsBackend, LevelsBackendMut, LevelsClientBackend, ModStateHost,
        ModStateServerHost,
    },
    testing::FakeHost,
};

const OWNER: u128 = 0x12345678_9876_4321_abcd_123456789abc;
const WORLD: &str = "minecraft:overworld";
const FURNACE: Pos = [15, 64, -5];
const CHEST: Pos = [15, 65, -5];
const ORE: Pos = [16, 63, -5];
const BLOCKS: [&str; 4] = [
    "minecraft:air",
    "minecraft:chest",
    "minecraft:iron_ore",
    "minecraft:stone",
];

// The vein is in the next chunk and always permits breaking. Only the
// permission for the physical chest changes while this owner's job runs.
struct MinerHost {
    game: FakeHost,
    deny: bool,
    checks: usize,
    removed: bool,
}

impl Host for MinerHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for MinerHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for MinerHost {}
impl BackendMut for MinerHost {}
mod_api::impl_host_areas!(
    MinerHost,
    except(block_entities, block_states, config, items, keys, mod_state)
);
mod_api::impl_server_host_areas!(MinerHost, except(mod_state));
mod_api::impl_backend_areas!(MinerHost, except(items, keys, levels));
mod_api::impl_backend_mut_areas!(MinerHost, except(items, levels));

impl ConfigHost for MinerHost {
    fn dimension(&self) -> &'static str {
        WORLD
    }
}
impl BlockEntitiesHost for MinerHost {
    fn block_entity(&self, level: LevelRef, pos: Pos) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl KeysHost for MinerHost {
    fn block_key(&self, id: &str) -> Option<BlockKey> {
        BLOCKS
            .iter()
            .position(|&name| name == id)
            .map(|i| block_key(i as u32))
    }
}
impl KeysBackend for MinerHost {
    fn block_key_id(&self, key: BlockKey) -> String {
        BLOCKS
            .iter()
            .find(|name| self.block_key(name) == Some(key))
            .unwrap()
            .to_string()
    }
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl BlockStatesHost for MinerHost {
    fn block_state_default(&self, block: BlockKey) -> Option<BlockState> {
        Some(BlockStateRecord::new(block, 0).into())
    }
}
impl LevelsClientBackend for MinerHost {}
impl LevelsBackend for MinerHost {
    fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
        Some(WORLD.into())
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_height(&self, _: LevelRef) -> Option<(i32, i32)> {
        Some((-64, 384))
    }
    fn level_block(&self, _: LevelRef, pos: Pos) -> Option<BlockKey> {
        Some(match pos {
            CHEST => block_key(1),
            ORE if !self.removed => block_key(2),
            _ => block_key(0),
        })
    }
    fn level_block_state(&self, level: LevelRef, pos: Pos) -> Option<BlockState> {
        self.block_state_default(self.level_block(level, pos)?)
    }
    fn level_allow_device_breaking(&self, _: LevelRef, owner: u128, pos: Pos) -> bool {
        assert_eq!((owner, pos), (OWNER, ORE));
        true
    }
}
impl LevelsBackendMut for MinerHost {
    fn level_set_block(
        &mut self,
        _: LevelRef,
        pos: Pos,
        state: BlockState,
        _: BlockUpdateFlags,
    ) -> Result<bool, LevelWriteError> {
        assert_eq!((pos, state.block()), (ORE, block_key(0)));
        assert!(!self.removed);
        self.removed = true;
        Ok(true)
    }
    fn level_block_break_effect(
        &mut self,
        _: LevelRef,
        _: Pos,
        _: BlockState,
    ) -> Result<(), LevelWriteError> {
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
        true
    }
}

impl ItemsHost for MinerHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }
    fn item_default_component(&self, key: ItemKey, id: &str) -> Option<Tag> {
        self.game.item_default_component(key, id)
    }
    fn max_stack_size(&self, key: ItemKey) -> Option<u32> {
        self.game.max_stack_size(key)
    }
}
impl ItemsBackend for MinerHost {
    fn container_size(&self, at: BlockSide) -> Option<usize> {
        assert_eq!(at.pos, CHEST);
        self.game.container_size(at)
    }
    fn container_stack(&self, at: BlockSide, slot: usize) -> Option<ItemStack> {
        self.game.container_stack(at, slot)
    }
    fn container_capacity(&self, at: BlockSide, slot: usize, stack: &ItemStack) -> u32 {
        self.game.container_capacity(at, slot, stack)
    }
}
impl ItemsBackendMut for MinerHost {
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
}
impl ModStateHost for MinerHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for MinerHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }
    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
    fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
        assert_eq!(topic, "slimefun:industrial_miner_chest");
        let request: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(request["player"], "12345678-9876-4321-abcd-123456789abc");
        assert_eq!(request["dimension"], WORLD);
        assert_eq!(request["position"], serde_json::json!(CHEST));
        assert!(self.game.transaction_current().is_none());
        self.checks += 1;
        self.deny
    }
}

fn started_job(advanced: bool) -> (MinerHost, Job) {
    mod_api::__private::initialize().unwrap();
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:lava_bucket",
                "minecraft:bucket",
                "minecraft:coal",
                "minecraft:raw_iron",
                "minecraft:iron_ore",
            ]
            .map(|name| Identifier::parse(name).unwrap()),
        )
        .unwrap();
    let fuel = if advanced {
        "minecraft:lava_bucket"
    } else {
        "minecraft:coal"
    };
    let stack = Kind::Vanilla(fuel).stack(&game, 1).unwrap();
    let slots = &mut game
        .level
        .block_entity(CHEST)
        .with_items(27)
        .items
        .as_mut()
        .unwrap()
        .slots;
    slots[0] = Some(stack.clone());
    slots[1] = Some(stack);
    let job = Job {
        level: game.level.level(),
        origin: FURNACE,
        pistons: [[14, 65, -5], [16, 65, -5]],
        owner: OWNER,
        advanced,
        columns: Columns::square(ORE, 0),
        chunks: vec![],
        fuel: 0,
        mined: 0,
        tasks: &[(0, Fuel)],
        next: 32,
    };
    (
        MinerHost {
            game,
            deny: false,
            checks: 0,
            removed: false,
        },
        job,
    )
}

impl MinerHost {
    fn slots(&self) -> &[Option<ItemStack>] {
        &self
            .game
            .level
            .block_entity_at(CHEST)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots
    }
}

#[test]
fn warmup_rechecks_the_owner_before_consuming_chest_fuel() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for advanced in [false, true] {
        let (mut host, mut job) = started_job(advanced);
        let before = host.slots().to_vec();
        host.deny = true;
        assert_eq!(
            job.step(&mut host, &Rolls::default(), Rules::default(), 32),
            Err(Stopped::Denied)
        );
        assert_eq!(host.checks, 1);
        assert_eq!(host.slots(), before);
        assert_eq!((job.fuel, job.mined, host.removed), (0, 0, false));
    }
}

#[test]
fn revocation_after_warmup_stops_both_refills_and_prepaid_ore_deposits() {
    let _phase = PhaseOwner::scope(ModPhase::World);
    for advanced in [false, true] {
        for refill in [false, true] {
            for revoked in [true, false] {
                let (mut host, mut job) = started_job(advanced);
                let rolls = Rolls::default();
                job.step(&mut host, &rolls, Rules::default(), 32).unwrap();
                let duration = if advanced { 96 } else { 8 };
                assert_eq!(job.fuel, duration);
                // Skip the piston animation. The next ore either uses prepaid
                // fuel or needs a new fuel item and possibly a bucket return.
                job.tasks = &[(0, Scan)];
                job.next = 87;
                if refill {
                    job.fuel = 0;
                }
                let before = host.slots().to_vec();
                let fuel = job.fuel;
                host.deny = revoked;
                let result = job.step(&mut host, &rolls, Rules::default(), 87);
                if revoked {
                    assert_eq!(result, Err(Stopped::Denied));
                    assert_eq!(host.slots(), before);
                    assert_eq!((job.fuel, job.mined, host.removed), (fuel, 0, false));
                } else {
                    assert_eq!(result, Ok(()));
                    assert_eq!((job.fuel, job.mined, host.removed), (duration - 1, 1, true));
                    let count = |id: &str| {
                        host.slots()
                            .iter()
                            .flatten()
                            .filter(|stack| stack.item().id(&host) == id)
                            .map(ItemStack::count)
                            .sum::<u32>()
                    };
                    assert_eq!(
                        count(if advanced {
                            "minecraft:iron_ore"
                        } else {
                            "minecraft:raw_iron"
                        }),
                        1
                    );
                    assert_eq!(
                        count(if advanced {
                            "minecraft:lava_bucket"
                        } else {
                            "minecraft:coal"
                        }),
                        u32::from(!refill)
                    );
                    assert_eq!(
                        count("minecraft:bucket"),
                        if advanced { 1 + u32::from(refill) } else { 0 }
                    );
                }
                assert_eq!(host.checks, 2);
            }
        }
    }
}
