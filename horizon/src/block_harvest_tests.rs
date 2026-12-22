// SPDX-License-Identifier: GPL-3.0-only

use std::sync::{Arc, OnceLock};

use mod_api::{
    __private::{self, game::BackendRefOf, part_tests},
    AttachmentStore, Backend, BackendRef, BlockEntityRef, BlockKey, BlockPos, BlockState,
    BlockStateRecord, Compound, DimensionKey, Host, HostSide, ItemKey, ItemStack, LevelHost,
    LevelRef, ModEntry, PlayerRef, ServerHost, Tag, TransactionSeal,
    prelude::{
        BlockEntitiesHost, KeysBackend, LevelsBackend, LevelsClientBackend, ModStateHost,
        ModStateServerHost, PlayersBackend, PlayersClientBackend, ServicesServerHost, TagsHost,
    },
    testing::FakeHost,
};

use crate::{Slimefun, items::item_id, network_runtime::Networks};

const POS: [i32; 3] = [143, 64, 97];
const UUID: u128 = 0x1_0000_0015;
const ENTITY: u32 = 17;
const FURNACE: &str = "minecraft:furnace";

// Register the real Slimefun block parts and a second plugin with the final
// harvest decision. These registry tables are process-wide, so isolate them.
struct Veto(Arc<OnceLock<[ItemKey; 2]>>);

#[mod_api::__subscriptions]
impl mod_api::Hooks for Veto {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        self.0
            .set([FURNACE, "minecraft:iron_ingot"].map(|name| registrar.item_key(name)))
            .unwrap();
    }

    fn player_harvest_check(&self, _: HostSide<'_>, event: &mut mod_api::PlayerHarvestCheckEvent) {
        event.can_harvest = false;
    }
}

struct World {
    game: FakeHost,
    block: BlockKey,
    items: [ItemKey; 2],
}

impl Host for World {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for World {}
impl Backend for World {}
mod_api::impl_host_areas!(World, except(block_entities, mod_state, tags));
mod_api::impl_server_host_areas!(World, except(mod_state, services));
mod_api::impl_backend_areas!(World, except(keys, levels, players));

impl ServicesServerHost for World {
    fn players(&self) -> &dyn mod_api::Players {
        &self.game.players
    }
}
impl PlayersClientBackend for World {}
impl PlayersBackend for World {
    fn player_level(&self, player: PlayerRef) -> Option<LevelRef> {
        self.game.player_level(player)
    }
    fn player_is_creative(&self, player: PlayerRef) -> Option<bool> {
        self.game.player_is_creative(player)
    }
}
impl KeysBackend for World {
    fn block_key_id(&self, block: BlockKey) -> String {
        assert_eq!(block, self.block);
        FURNACE.into()
    }
}
impl LevelsClientBackend for World {}
impl LevelsBackend for World {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
        Some("minecraft:overworld".into())
    }
    fn level_block(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockKey> {
        self.game.block_entity(level, pos).map(|_| self.block)
    }
    fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        Some(BlockStateRecord::new(self.level_block(level, pos)?, 0).into())
    }
}
impl BlockEntitiesHost for World {
    fn block_entity_saved_attachment(
        &self,
        _: BlockEntityRef,
        _: &str,
        _: &str,
    ) -> Option<Compound> {
        None
    }
    fn block_entity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
}
impl TagsHost for World {
    fn block_in_tag(&self, _: BlockKey, _: &str) -> Option<bool> {
        Some(false)
    }
}
impl ModStateHost for World {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for World {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }
}

// The engine supplies the old block entity's attachments during block_drops.
impl LevelHost for World {
    fn state_block(&self, _: BlockState) -> Option<&str> {
        Some(FURNACE)
    }
    fn item_key_by_name(&self, name: &str) -> Option<ItemKey> {
        match name {
            FURNACE => Some(self.items[0]),
            "minecraft:iron_ingot" => Some(self.items[1]),
            _ => None,
        }
    }
    fn block_entity_saved_attachment(
        &self,
        _: BlockEntityRef,
        namespace: &str,
        name: &str,
    ) -> Option<Compound> {
        match (namespace, name) {
            ("slimefun", "network_state") => Some(Compound::from([(
                "id".into(),
                Tag::String("ELECTRIC_FURNACE".into()),
            )])),
            ("slimefun", "electric_furnace") => Some(Compound::from([(
                "24".into(),
                Tag::compound([
                    ("id", Tag::String("minecraft:iron_ingot".into())),
                    ("count", Tag::Int(3)),
                ]),
            )])),
            _ => None,
        }
    }
}

fn with_furnace(test: impl FnOnce(&mut World, BlockState)) {
    if !crate::player_sync::isolated_test() {
        return;
    }
    let keys = Arc::new(OnceLock::new());
    let mods: mod_api::Mods = vec![
        ModEntry::new("slimefun", Box::new(Slimefun::default())),
        ModEntry::new("other", Box::new(Veto(keys.clone()))),
    ]
    .into();
    __private::install(mods.clone());
    part_tests::install_parts_fixture(&mods).unwrap();
    __private::mark_game_thread();
    let _phase = __private::PhaseOwner::scope(__private::ModPhase::World);
    let block = part_tests::block_key(FURNACE);
    let mut host = World {
        game: FakeHost::new(),
        block,
        items: *keys.get().unwrap(),
    };
    host.game.join(UUID, ENTITY);
    host.game.players.acting = Some(UUID);
    host.game.level.block_entity(POS);
    test(&mut host, BlockStateRecord::new(block, 0).into());
}

fn mark(host: &mut World) {
    let level = host.game.level.level();
    Networks::default().bind_fixture_node(
        host,
        level,
        POS,
        "ELECTRIC_FURNACE",
        &toml::Table::new(),
        true,
    );
}

// The SDK-only fixture has no game block-state definitions, so its scoped
// dispatch would skip every state. Keep the actual registered part for the
// two block callbacks and send global hooks via the ordinary dispatcher.
static PART: OnceLock<Box<dyn mod_api::BlockPart>> = OnceLock::new();

pub(super) fn registered(carrier: &str, part: impl mod_api::BlockPart) {
    if carrier == FURNACE {
        let _ = PART.set(Box::new(part));
    }
}

fn prepare(host: &mut World, state: BlockState, correct_tool: bool) {
    let mut event = mod_api::OnDestroyedByPlayerEvent {
        player: UUID,
        pos: POS,
        state,
        tool: None,
        will_harvest: correct_tool,
    };
    let replacement = PART
        .get()
        .and_then(|part| part.on_destroyed_by_player(host, &mut event));
    assert_eq!(replacement, None);
}

fn harvest(host: &mut World, state: BlockState) -> bool {
    let mut event = mod_api::CanHarvestBlockEvent {
        player: ENTITY,
        pos: POS,
        state,
        can_harvest: false,
    };
    if let Some(part) = PART.get() {
        part.can_harvest_block(HostSide::Server(host), &mut event);
    }
    event.can_harvest
}

#[test]
fn a_bare_hand_returns_the_electric_furnace_and_its_output_once() {
    with_furnace(|host, state| {
        mark(host);
        let entity = host.game.block_entity(host.game.level.level(), POS);
        prepare(host, state, false);
        assert!(
            !harvest(host, state),
            "dig progress must not consume the pending break"
        );
        host.game.level.remove_block_entity(POS);
        mod_api::dispatch_player_destroyed_block(host, POS, state, None);
        for (player, pos) in [(ENTITY + 1, POS), (ENTITY, [0, 0, 0])] {
            let mut event = mod_api::CanHarvestBlockEvent {
                player,
                pos,
                state,
                can_harvest: false,
            };
            if let Some(part) = PART.get() {
                part.can_harvest_block(HostSide::Server(host), &mut event);
            }
            assert!(!event.can_harvest);
        }
        assert!(harvest(host, state), "the engine would skip block_drops");
        assert!(!harvest(host, state));

        let [furnace, ingot] = host.items;
        let mut drops = vec![mod_api::ItemDrop::new(
            ItemStack::of(furnace),
            [0.0; 3],
            [0.0; 3],
            10,
        )];
        mod_api::dispatch_block_drops(
            host,
            mod_api::calls::BlockDropsCall {
                dimension: mod_api::LevelDimension::Overworld,
                pos: BlockPos::new(POS[0], POS[1], POS[2]),
                state,
                breaker: Some(UUID),
                breaker_entity: None,
                block_entity: entity,
                tool: None,
                drops: &mut drops,
                experience: &mut 0,
                cancel: &mut false,
            },
        );
        assert_eq!(drops.len(), 2);
        assert_eq!(
            item_id(&drops[0].stack).as_deref(),
            Some("ELECTRIC_FURNACE")
        );
        assert_eq!(drops[1].stack, ItemStack::new(ingot, 3).unwrap());
    });
}

#[test]
fn harvest_requires_a_marked_successful_removal_and_respects_later_denial() {
    with_furnace(|host, state| {
        prepare(host, state, false);
        mod_api::dispatch_player_destroyed_block(host, POS, state, None);
        assert!(!harvest(host, state), "ordinary furnace");
        mark(host);
        prepare(host, state, false);
        assert!(!harvest(host, state), "another part refused removal");
        prepare(host, state, true);
        mod_api::dispatch_player_destroyed_block(host, POS, state, None);
        assert!(
            !harvest(host, state),
            "a correct tool was vetoed by another part"
        );
        host.game.players.get_mut(UUID).unwrap().creative = true;
        prepare(host, state, false);
        mod_api::dispatch_player_destroyed_block(host, POS, state, None);
        assert!(!harvest(host, state), "creative has a separate drop rule");
        host.game.players.get_mut(UUID).unwrap().creative = false;
        prepare(host, state, false);
        mod_api::dispatch_player_destroyed_block(host, POS, state, None);
        let mut allowed = harvest(host, state);
        assert!(allowed);
        mod_api::dispatch_player_harvest_check(
            HostSide::Server(host),
            ENTITY,
            POS,
            0,
            &mut allowed,
        );
        assert!(!allowed);
    });
}
