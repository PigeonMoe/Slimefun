// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    BlockState, BlockUpdateFlags, Flow, Hand, Host, HostBlockStates, ItemPlace, ItemStack,
    LevelRef, PlayerDestroyedBlockEvent, PlayerRef, ServerHost, SoundSource, Tag, Text,
};

use crate::{
    advanced_processing::SYNTHETIC_EMERALD,
    android_machine::{self, Position},
    android_woodcutting::connected_logs,
    items::{GILDED_IRON, SYNTHETIC_DIAMOND, item},
    network_runtime,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

item!(LUMBER_AXE, "diamond_axe", "Lumber Axe", "gold", None, None);

pub(crate) fn lore() -> Tag {
    Tag::List(vec![crate::items::text(
        "Cuts down the whole Tree...",
        "green",
        true,
    )])
}

pub(crate) const RESEARCH: Research = Research {
    id: "lumber_axe",
    name: "Lumber Axe",
    cost: 21,
};

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        Some(SYNTHETIC_DIAMOND),
        Some(SYNTHETIC_DIAMOND),
        None,
        Some(SYNTHETIC_EMERALD),
        Some(GILDED_IRON),
        None,
        None,
        Some(GILDED_IRON),
        None,
    ],
    output: Stack {
        kind: LUMBER_AXE,
        count: 1,
    },
    research: &RESEARCH,
};

const MAX_BROKEN: usize = 100;
const MAX_STRIPPED: usize = 20;

fn held_axe(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    ItemPlace::PlayerHand {
        player: player.uuid(),
        hand: Hand::Main,
    }
    .stack(host)
    .is_some_and(|stack| LUMBER_AXE.matches_tool(host, &stack))
}

fn unlocked(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    if research::can_use(host, player, &RESEARCH) {
        return true;
    }
    let _ = player.tell(
        host,
        Text::literal("Unlock Lumber Axe with /sf research lumber_axe."),
    );
    false
}

pub(crate) fn allow_break(host: &mut dyn ServerHost, player: PlayerRef) -> Flow {
    if player.is_fake(host) == Some(true) || !held_axe(host, player) || unlocked(host, player) {
        Flow::Continue
    } else {
        Flow::Cancel
    }
}

fn log(host: &dyn Host, state: BlockState) -> bool {
    host.block_in_tag(state.block(), "minecraft:logs") == Some(true)
}

fn stripped_id(material: &str) -> Option<String> {
    let name = material.strip_prefix("minecraft:")?;
    if name.starts_with("stripped_") {
        return None;
    }
    Some(format!("minecraft:stripped_{name}"))
}

fn can_change(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Position,
) -> bool {
    android_machine::inside_border(host, level, pos)
        && !network_runtime::has_block_marker(host, level, pos)
        && level.allow_device_breaking(host, player.uuid(), pos)
}

pub(crate) fn destroyed(host: &mut dyn ServerHost, event: &PlayerDestroyedBlockEvent) {
    if !log(host, event.state) {
        return;
    }
    let Some(player) = host.players().acting_player() else {
        return;
    };
    if player.is_fake(host) == Some(true)
        || player.entity().is_shift_key_down(host) == Some(true)
        || !held_axe(host, player)
    {
        return;
    }
    let Some(level) = player.level(host) else {
        return;
    };
    let Some(tool) = LUMBER_AXE.stack(host, 1) else {
        return;
    };
    // The initiating block is already removed. It still counts toward Paper's limit.
    let logs = connected_logs(event.pos, MAX_BROKEN, |pos| {
        pos == event.pos
            || level
                .block_state(host, pos)
                .is_some_and(|state| log(host, state))
    });
    for pos in logs.into_iter().skip(1) {
        let Some(old) = level
            .block_state(host, pos)
            .filter(|&state| log(host, state))
        else {
            continue;
        };
        if !can_change(host, player, level, pos) {
            continue;
        }
        let Ok(Some(drops)) = level.block_drops(host, pos, Some(&tool), None) else {
            continue;
        };
        // Protected removal already plays the block break effect.
        crate::ore_tools::break_with_drops(host, player, level, pos, old, drops);
    }
}

pub(crate) fn strip(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    held: &ItemStack,
    root: Position,
) -> Flow {
    if !LUMBER_AXE.matches_tool(host, held) {
        return Flow::Continue;
    }
    if !unlocked(host, player) {
        return Flow::Cancel;
    }
    if player.entity().is_shift_key_down(host) != Some(true)
        && let Some(level) = player.level(host)
    {
        strip_connected(host, player, level, root);
    }
    // Vanilla strips the block the player clicked and wears the held axe once.
    Flow::Continue
}

// Paper removes the clicked log from the vein. A multi-tool calls only this
// handler, so the root stays intact when no vanilla axe action follows.
pub(crate) fn strip_connected(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    root: Position,
) {
    let logs = connected_logs(root, MAX_STRIPPED, |pos| {
        level
            .block_state(host, pos)
            .is_some_and(|state| log(host, state) && stripped_id(&state.block().id(host)).is_some())
    });
    for pos in logs.into_iter().skip(1) {
        let Some((old, next)) = stripped_state(host, level, pos) else {
            continue;
        };
        if can_change(host, player, level, pos)
            && level.block_state(host, pos) == Some(old)
            && level.set_block(
                host,
                pos,
                next,
                BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
            ) == Ok(true)
        {
            let _ = level.play_sound(
                host,
                "minecraft:item.axe.strip",
                pos.map(f64::from),
                SoundSource::Master,
                1.0,
                1.0,
            );
        }
    }
}

fn stripped_state(
    host: &dyn Host,
    level: LevelRef,
    pos: Position,
) -> Option<(BlockState, BlockState)> {
    let old = level.block_state(host, pos)?;
    let new_id = stripped_id(&old.block().id(host))?;
    let metadata = host.block_states();
    let axis = old.property(&metadata, "axis").ok()??;
    let new = host
        .block_state_id(&new_id)?
        .with(&metadata, "axis", axis)
        .ok()?;
    Some((old, new))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn recipe_uses_the_paper_magic_workbench_positions() {
        assert_eq!(
            CRAFTING.inputs.map(|entry| entry.map(|kind| kind.id())),
            [
                Some("SYNTHETIC_DIAMOND"),
                Some("SYNTHETIC_DIAMOND"),
                None,
                Some("SYNTHETIC_EMERALD"),
                Some("GILDED_IRON"),
                None,
                None,
                Some("GILDED_IRON"),
                None
            ],
        );
        assert_eq!(CRAFTING.research.cost, 21);
        assert_eq!(CRAFTING.output.kind.material(), "minecraft:diamond_axe");
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:diamond_axe").unwrap()])
            .unwrap();
        let axe = CRAFTING.output.kind.stack(&host, 1).unwrap();
        assert_eq!(
            axe.components()
                .unwrap()
                .as_nbt()
                .get(&"minecraft:lore".into()),
            Some(&Tag::List(vec![crate::hologram_projector::colored_lore(
                "&a&o砍倒整棵树木...",
            )])),
        );
    }

    #[test]
    fn log_limits_include_the_root_and_only_matching_logs_connect() {
        let vertical = |[x, y, z]: Position| x == 0 && z == 0 && (0..110).contains(&y);
        let broken = connected_logs([0, 0, 0], MAX_BROKEN, vertical);
        assert_eq!((broken.len(), broken[99]), (100, [0, 99, 0]));
        let strips = connected_logs([0, 0, 0], MAX_STRIPPED, |pos: Position| {
            vertical(pos) && pos[1] != 3
        });
        assert_eq!(strips, [[0, 0, 0], [0, 1, 0], [0, 2, 0]]);
        assert_eq!(connected_logs([0, 0, 0], MAX_STRIPPED, vertical).len(), 20);
        assert_eq!(
            stripped_id("minecraft:warped_hyphae").as_deref(),
            Some("minecraft:stripped_warped_hyphae")
        );
        assert_eq!(stripped_id("minecraft:stripped_oak_log"), None);
    }
}

// These two tool actions both depend on the world's property tables. Keep the
// usual FakeHost inventory and journal, and supply just the logs and wart.
#[cfg(test)]
mod multi_tool_tests {
    use super::*;
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};
    use mod_api::{
        __private::{
            ModPhase, PhaseOwner,
            game::{BackendMutRefOf, BackendRefOf},
            parts_installation::block_key,
        },
        BackendMutRef, BackendRef, BlockEntityRef, BlockKey, BlockStateError, BlockStateRecord,
        Compound, DimensionKey, EntityRef, GameMode, Identifier, ItemKey, ItemResource,
        LevelWriteError, PlayerDataRefusal, StackWriteError, Transaction, TransactionSeal,
        prelude::{
            BlockEntitiesHost, BlockStatesBackend, BlockStatesHost, EntitiesBackend,
            ItemsBackendMut, ItemsHost, KeysBackend, LevelsBackend, LevelsBackendMut,
            LevelsClientBackend, ModStateServerHost, PlayersBackend, PlayersBackendMut,
            PlayersClientBackend, PlayersHost, TagsHost,
        },
        testing::FakeHost,
    };
    use std::collections::BTreeMap;

    const ROOT: Position = [5, 64, 7];
    const ABOVE: Position = [5, 65, 7];
    const PROTECTED: Position = [5, 66, 7];
    const LOG: &str = "minecraft:oak_log";
    const STRIPPED: &str = "minecraft:stripped_oak_log";
    const WART: &str = "minecraft:nether_wart";
    const REDSTONE: &str = "minecraft:redstone_block";
    const BLOCKS: [&str; 4] = [LOG, STRIPPED, WART, REDSTONE];

    fn state(id: &str, ordinal: u16) -> BlockState {
        let index = BLOCKS.iter().position(|&name| name == id).unwrap();
        BlockStateRecord::new(block_key(index as u32), ordinal).into()
    }

    struct Grove {
        game: FakeHost,
        mode: GameMode,
        blocks: BTreeMap<Position, BlockState>,
        refuse_write: bool,
        effects: Vec<(Position, BlockState)>,
    }

    impl Host for Grove {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for Grove {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    mod_api::impl_host_areas!(Grove, except(block_entities, block_states, items, tags));
    mod_api::impl_server_host_areas!(Grove, except(mod_state));
    mod_api::impl_backend_areas!(Grove, except(block_states, entities, keys, levels, players));
    mod_api::impl_backend_mut_areas!(Grove, except(items, levels, players));
    impl mod_api::Backend for Grove {}
    impl mod_api::BackendMut for Grove {}
    impl PlayersClientBackend for Grove {}
    impl LevelsClientBackend for Grove {}
    impl BlockEntitiesHost for Grove {
        fn block_entity(&self, _: LevelRef, _: Position) -> Option<BlockEntityRef> {
            None
        }
    }
    impl ItemsHost for Grove {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.game.item_key(id)
        }
        fn max_stack_size(&self, key: ItemKey) -> Option<u32> {
            self.game.max_stack_size(key)
        }
    }
    impl KeysBackend for Grove {
        fn item_key_id(&self, key: ItemKey) -> String {
            self.game.item_key_id(key)
        }
        fn block_key_id(&self, key: BlockKey) -> String {
            BLOCKS
                .into_iter()
                .find(|id| state(id, 0).block() == key)
                .unwrap()
                .into()
        }
    }
    impl BlockStatesHost for Grove {
        fn block_state_id(&self, id: &str) -> Option<BlockState> {
            Some(state(id, 0))
        }
    }
    impl TagsHost for Grove {
        fn block_in_tag(&self, key: BlockKey, tag: &str) -> Option<bool> {
            assert_eq!(tag, "minecraft:logs");
            Some(matches!(self.block_key_id(key).as_str(), LOG | STRIPPED))
        }
    }
    fn properties(block: BlockKey, name: &str) -> &'static [&'static str] {
        if block == state(WART, 0).block() {
            assert_eq!(name, "age");
            &["0", "1", "2", "3"]
        } else {
            assert_eq!(name, "axis");
            &["y", "x", "z"]
        }
    }
    impl BlockStatesBackend for Grove {
        fn block_metadata_property(
            &self,
            record: BlockStateRecord,
            name: &str,
        ) -> Result<Option<&str>, BlockStateError> {
            let block = BlockState::from(record);
            Ok(Some(
                properties(block.block(), name)[usize::from(block.ordinal())],
            ))
        }
        fn block_metadata_with(
            &self,
            record: BlockStateRecord,
            name: &str,
            value: &str,
        ) -> Result<BlockStateRecord, BlockStateError> {
            let key = BlockState::from(record).block();
            let ordinal = properties(key, name)
                .iter()
                .position(|&s| s == value)
                .unwrap();
            Ok(BlockStateRecord::new(key, ordinal as u16))
        }
    }
    impl EntitiesBackend for Grove {
        fn entity_is_shift_key_down(&self, _: EntityRef) -> Option<bool> {
            Some(false)
        }
    }
    impl PlayersBackend for Grove {
        fn player_level(&self, _: PlayerRef) -> Option<LevelRef> {
            Some(self.game.level.level())
        }
        fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
            Some(self.mode)
        }
        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            Some(Compound::from([(
                "PlayerPersisted".into(),
                Tag::compound([("slimefun:multitools", Tag::Byte(1))]),
            )]))
        }
    }
    impl PlayersBackendMut for Grove {
        fn player_set_inventory_slot(
            &mut self,
            player: PlayerRef,
            slot: u32,
            stack: Option<ItemStack>,
        ) -> Result<(), PlayerDataRefusal> {
            assert_eq!(slot, 40);
            self.game
                .players
                .get_mut(player.uuid())
                .unwrap()
                .slots
                .insert(-106, stack.unwrap());
            Ok(())
        }
    }
    impl ItemsBackendMut for Grove {
        fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
            self.game.game_stack(place)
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
    impl ModStateServerHost for Grove {
        fn transaction_open(&mut self) -> TransactionSeal {
            self.game.transaction_open()
        }
        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            self.game.transaction_close(seal, commit)
        }
        fn transaction_lifecycle(&self) -> mod_api::TransactionLifecycle {
            self.game.transaction_lifecycle()
        }
        fn transaction_current(&self) -> Option<Transaction> {
            self.game.transaction_current()
        }
    }
    impl LevelsBackend for Grove {
        fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
            Some("minecraft:overworld".into())
        }
        fn level_in_place(&self, level: LevelRef) -> bool {
            self.game.level.level() == level
        }
        fn level_block(&self, _: LevelRef, pos: Position) -> Option<BlockKey> {
            Some(self.blocks.get(&pos)?.block())
        }
        fn level_block_state(&self, _: LevelRef, pos: Position) -> Option<BlockState> {
            self.blocks.get(&pos).copied()
        }
        fn level_world_border(&self, _: LevelRef) -> Option<[f64; 4]> {
            Some([-100., -100., 100., 100.])
        }
        fn level_allow_device_breaking(&self, _: LevelRef, owner: u128, pos: Position) -> bool {
            assert_eq!(owner, 1);
            pos != PROTECTED
        }
    }
    impl LevelsBackendMut for Grove {
        fn level_set_block(
            &mut self,
            _: LevelRef,
            pos: Position,
            next: BlockState,
            _: BlockUpdateFlags,
        ) -> Result<bool, LevelWriteError> {
            if self.refuse_write {
                return Ok(false);
            }
            self.blocks.insert(pos, next);
            Ok(true)
        }
        fn level_play_sound(
            &mut self,
            level: LevelRef,
            sound: &str,
            at: [f64; 3],
            source: SoundSource,
            volume: f32,
            pitch: f32,
        ) -> bool {
            self.game
                .level_play_sound(level, sound, at, source, volume, pitch)
        }
        fn level_block_break_effect(
            &mut self,
            _: LevelRef,
            pos: Position,
            material: BlockState,
        ) -> Result<(), LevelWriteError> {
            self.effects.push((pos, material));
            Ok(())
        }
    }

    impl Grove {
        fn new() -> Self {
            mod_api::__private::initialize().unwrap();
            let mut game = FakeHost::new();
            game.registries
                .resolve_items([Identifier::parse("minecraft:shears").unwrap()])
                .unwrap();
            game.join(1, 1);
            Self {
                game,
                mode: GameMode::Survival,
                blocks: BTreeMap::new(),
                refuse_write: false,
                effects: vec![],
            }
        }

        fn click(&mut self, action: &str, consumed: bool) {
            let plugin = crate::Slimefun::default();
            let settings =
                toml::from_str(&format!("[STEEL_MULTI_TOOL.mode.0]\nitem = '{action}'")).unwrap();
            plugin.multi_tools.configure(Some(&settings));
            let player = self.game.player(1).unwrap();
            let empty = STEEL_MULTI_TOOL.stack(self, 1).unwrap();
            let tool = charging_bench::recharge(self, &empty, 0.7).unwrap();
            let paid = charging_bench::discharge(self, &tool, 0.3).unwrap();
            let slots = &mut self.game.players.get_mut(1).unwrap().slots;
            slots.insert(0, tool.clone());
            slots.insert(-106, tool.clone());
            assert!(plugin.use_multi_tool(self, player, Hand::Off, &tool, Some((ROOT, [0, 1, 0]))));
            let slots = &self.game.players.get(1).unwrap().slots;
            assert_eq!(slots.get(&0), Some(&tool));
            assert_eq!(slots.get(&-106), (!consumed).then_some(&paid));
        }
    }

    #[test]
    fn multi_tool_strips_only_permitted_neighbors_and_keeps_axis() {
        let mut host = Grove::new();
        let _phase = PhaseOwner::scope(ModPhase::World);
        host.blocks = BTreeMap::from([
            (ROOT, state(LOG, 0)),
            (ABOVE, state(LOG, 2)),
            (PROTECTED, state(LOG, 1)),
        ]);
        host.click("LUMBER_AXE", false);
        assert_eq!(host.blocks[&ROOT], state(LOG, 0));
        assert_eq!(host.blocks[&ABOVE], state(STRIPPED, 2));
        assert_eq!(host.blocks[&PROTECTED], state(LOG, 1));
        assert_eq!(host.game.sounds.len(), 1);
        assert_eq!(host.game.sounds[0].sound, "minecraft:item.axe.strip");
        assert_eq!(host.game.sounds[0].at, ABOVE.map(f64::from));
    }

    #[test]
    fn multi_tool_bonemeal_only_spends_the_paid_tool_on_successful_survival_growth() {
        let mut host = Grove::new();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for (mode, start, refused, grown, consumed) in [
            (GameMode::Survival, 0, false, true, true),
            (GameMode::Survival, 3, false, false, false),
            (GameMode::Survival, 1, true, false, false),
            (GameMode::Creative, 2, false, true, false),
        ] {
            host.blocks.insert(ROOT, state(WART, start));
            host.refuse_write = refused;
            host.effects.clear();
            host.mode = mode;
            host.click("INFERNAL_BONEMEAL", consumed);
            assert_eq!(
                host.blocks[&ROOT],
                state(WART, if grown { 3 } else { start })
            );
            if grown {
                assert_eq!(host.effects, [(ROOT, state(REDSTONE, 0))]);
            } else {
                assert!(host.effects.is_empty());
            }
        }
    }
}
