// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::{elemental_staves, hologram_projector::colored_label};
use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf},
    BackendMutRef, BackendRef, BlockKey, EntityRef, Identifier, ModEntry, PlayerDataRefusal,
    PlayerFood, Registrar, RegistrationContext, Text, TextFormError, TransactionSeal,
    prelude::{
        EntitiesBackend, EntitiesBackendMut, ItemsBackendMut, ItemsHost, KeysBackend,
        LevelsBackend, LevelsBackendMut, ModStateServerHost, PlayersBackend, PlayersBackendMut,
        PlayersClientBackend, PlayersHost,
    },
    testing::{FakeHost, FakeJournal},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

const TARGET: [i32; 3] = [3, 65, 8];

struct Blocks(Arc<OnceLock<(BlockKey, BlockKey)>>);

#[mod_api::__subscriptions]
impl mod_api::Hooks for Blocks {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        self.0
            .set((
                registrar.block_key("minecraft:air"),
                registrar.block_key("minecraft:stone"),
            ))
            .unwrap();
    }
}

#[derive(Clone, Copy)]
enum Join {
    Invalid,
    Veto,
    Admit,
    ChangeHand,
    ChangeStorage,
    ChangeFood,
}

#[derive(Default)]
struct GiftLog {
    fireworks: u32,
    contexts: Vec<serde_json::Value>,
    drops: Vec<([f64; 3], ItemStack)>,
}

struct CastHost {
    game: FakeHost,
    air: BlockKey,
    stone: BlockKey,
    player: PlayerRef,
    slots: BTreeMap<u32, ItemStack>,
    journal: FakeJournal<BTreeMap<u32, ItemStack>>,
    mode: GameMode,
    refused_slot: Option<u32>,
    hidden_slot: Option<u32>,
    veto_strike: bool,
    breaks: usize,
    drop_attempts: usize,
    join: Join,
    deferred: Option<(EntityRef, ItemStack)>,
    live: Option<(EntityRef, ItemStack)>,
    discarded: usize,
    root_closing: bool,
    food: i32,
    allowed: bool,
    queries: std::cell::RefCell<Vec<[i32; 3]>>,
    strikes: Vec<[f64; 3]>,
    language: &'static str,
    fire_ticks: Option<i32>,
    messages: Vec<Text>,
    multi_tool_researched: bool,
    sneaking: bool,
    ender_opens: usize,
    scroll_box: std::cell::Cell<Option<[[f64; 3]; 2]>>,
    gifts: Option<GiftLog>,
}

impl Host for CastHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for CastHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
mod_api::impl_host_areas!(CastHost, except(items));
mod_api::impl_server_host_areas!(CastHost, except(mod_state, entities, players));
impl mod_api::prelude::PlayersServerHost for CastHost {
    fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
        (player == self.player).then(|| !self.slots.contains_key(&slot))
    }
}
mod_api::impl_backend_areas!(CastHost, except(entities, keys, levels, players));
mod_api::impl_backend_mut_areas!(CastHost, except(entities, items, levels, players));
impl mod_api::Backend for CastHost {}
impl mod_api::BackendMut for CastHost {}
impl PlayersClientBackend for CastHost {}

impl mod_api::prelude::EntitiesServerHost for CastHost {
    fn summon(&mut self, _: &str, kind: &str, _: [f64; 3], _: Compound) -> Option<u32> {
        let log = self.gifts.as_mut()?;
        assert_eq!(kind, "minecraft:firework_rocket");
        log.fireworks += 1;
        Some(200 + log.fireworks)
    }
}

impl ItemsHost for CastHost {
    fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, id: mod_api::ItemKey) -> Option<u32> {
        self.game.max_stack_size(id)
    }
}
impl KeysBackend for CastHost {
    fn block_key_id(&self, key: BlockKey) -> String {
        if key == self.air {
            "minecraft:air".into()
        } else {
            assert_eq!(key, self.stone);
            "minecraft:stone".into()
        }
    }
    fn item_key_id(&self, key: mod_api::ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl mod_api::prelude::LevelsClientBackend for CastHost {}

impl LevelsBackend for CastHost {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.gifts.is_some() && level == self.game.level.level()
    }
    fn dimension_key_id(&self, _: mod_api::DimensionKey) -> Option<String> {
        Some("minecraft:overworld".into())
    }
    fn level_loaded_chunks(&self, _: LevelRef) -> Option<Vec<mod_api::ChunkRef>> {
        Some(Vec::new())
    }
    fn level_entities_in(
        &self,
        _: LevelRef,
        min: [f64; 3],
        max: [f64; 3],
    ) -> Option<Vec<EntityRef>> {
        self.scroll_box.set(Some([min, max]));
        Some(vec![self.player.entity()])
    }
    fn level_online_players(&self, _: LevelRef) -> Option<Vec<PlayerRef>> {
        Some(Vec::new())
    }
    fn level_random(&self, _: LevelRef) -> Option<mod_api::LegacyRandom> {
        None
    }
    fn level_height(&self, _: LevelRef) -> Option<(i32, i32)> {
        Some((-64, 384))
    }
    fn level_block(&self, _: LevelRef, pos: [i32; 3]) -> Option<BlockKey> {
        Some(if pos == TARGET { self.stone } else { self.air })
    }
    fn level_is_loaded(&self, _: LevelRef, pos: [i32; 3]) -> bool {
        pos == TARGET
    }
    fn level_allow_player_attack_at(
        &self,
        level: LevelRef,
        player: PlayerRef,
        pos: [i32; 3],
    ) -> bool {
        assert_eq!((level, player), (self.game.level.level(), self.player));
        self.queries.borrow_mut().push(pos);
        self.allowed
    }
}
impl EntitiesBackend for CastHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
    fn entity_bounding_box(&self, _: EntityRef) -> Option<[[f64; 3]; 2]> {
        Some([[3., 64., 6.], [4., 66., 7.]])
    }
    fn entity_is_shift_key_down(&self, _: EntityRef) -> Option<bool> {
        Some(self.sneaking)
    }
    fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
        Some([3.5, 64.0, 6.5])
    }
    fn entity_eye_position(&self, _: EntityRef) -> Option<[f64; 3]> {
        Some([3.5, 65.6, 6.5])
    }
    fn entity_rotation(&self, _: EntityRef) -> Option<[f32; 2]> {
        Some([0.0, 0.0])
    }
}
impl PlayersBackend for CastHost {
    fn player_level(&self, _: PlayerRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
    fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
        Some(self.mode)
    }
    fn player_food(&self, _: PlayerRef) -> Option<PlayerFood> {
        Some(
            mod_api::__private::built::PlayerFood {
                level: self.food,
                saturation: 0.0,
                exhaustion: 0.0,
            }
            .into(),
        )
    }
    fn player_selected_slot(&self, _: PlayerRef) -> Option<usize> {
        Some(0)
    }
    fn player_inventory_slots(&self, _: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
        Some(
            self.slots
                .clone()
                .into_iter()
                .filter(|(slot, _)| self.hidden_slot != Some(*slot))
                .collect(),
        )
    }
    fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
        Some(Compound::from([(
            "PlayerPersisted".into(),
            Tag::compound([
                ("slimefun:storm_staff", Tag::Byte(i8::from(!self.multi_tool_researched))),
                ("slimefun:wind_staff", Tag::Byte(1)),
                ("slimefun:water_staff", Tag::Byte(i8::from(!self.multi_tool_researched))),
                ("slimefun:multitools", Tag::Byte(i8::from(self.multi_tool_researched))),
                ("slimefun:language", Tag::String(self.language.into())),
            ]),
        )]))
    }
}
impl PlayersBackendMut for CastHost {
    fn player_open_ender_chest(&mut self, _: PlayerRef) -> bool {
        self.ender_opens += 1;
        true
    }

    fn player_set_food_level(&mut self, _: PlayerRef, level: i32) -> bool {
        self.food = level;
        true
    }
    fn player_set_inventory_slot(
        &mut self,
        _: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        if self.refused_slot == Some(slot) {
            return Err(PlayerDataRefusal::Stale);
        }
        if let Some(stack) = stack {
            self.slots.insert(slot, stack);
        } else {
            self.slots.remove(&slot);
        }
        Ok(())
    }
    fn player_play_sound(
        &mut self,
        _: PlayerRef,
        sound: &str,
        _: SoundSource,
        _: f32,
        _: f32,
    ) -> bool {
        if sound == "minecraft:entity.enderman.teleport" {
            assert!(self.ender_opens > 0);
            return true;
        }
        assert_eq!(sound, "minecraft:entity.item.break");
        self.breaks += 1;
        true
    }
    fn player_tell(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
        self.messages.push(text);
        Ok(true)
    }
}
impl ItemsBackendMut for CastHost {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        let ItemPlace::PlayerHand { player, hand } = place else {
            panic!("expected the clicked hand");
        };
        assert_eq!(*player, self.player.uuid());
        let slot = match hand {
            Hand::Main => 0,
            Hand::Off => 40,
        };
        self.slots.get(&slot).cloned()
    }
    fn game_extract(
        &mut self,
        place: &ItemPlace,
        resource: &mod_api::ItemResource,
        amount: u32,
        _: &mod_api::Transaction,
    ) -> Result<u32, mod_api::StackWriteError> {
        let ItemPlace::PlayerHand { player, hand } = place else {
            panic!("expected a tool in the clicked hand");
        };
        assert_eq!(*player, self.player.uuid());
        let slot = match hand {
            Hand::Main => 0,
            Hand::Off => 40,
        };
        let Some(held) = self
            .slots
            .get(&slot)
            .filter(|stack| resource.matches(stack))
        else {
            return Ok(0);
        };
        assert_eq!((held.count(), amount), (1, 1));
        self.slots.remove(&slot);
        Ok(1)
    }
}
impl CastHost {
    fn join_drop(&mut self, entity: EntityRef, stack: ItemStack) -> Option<EntityRef> {
        match self.join {
            Join::Invalid | Join::Veto => return None,
            Join::Admit => (),
            Join::ChangeHand => {
                self.slots.remove(&0);
            }
            Join::ChangeStorage => {
                self.slots.remove(&7);
            }
            Join::ChangeFood => self.food = 1,
        }
        assert!(self.live.replace((entity, stack)).is_none());
        Some(entity)
    }
}

impl EntitiesBackendMut for CastHost {
    fn entity_set_remaining_fire_ticks(&mut self, entity: EntityRef, ticks: i32) -> bool {
        assert_eq!(entity, self.player.entity());
        let Some(current) = self.fire_ticks.as_mut() else {
            return false;
        };
        *current = ticks;
        true
    }

    fn entity_discard(&mut self, entity: EntityRef) -> bool {
        assert_eq!(self.journal.depth(), 0);
        assert_eq!(self.live.take().unwrap().0, entity);
        self.discarded += 1;
        true
    }
}

impl LevelsBackendMut for CastHost {
    fn level_spawn_item(
        &mut self,
        level: LevelRef,
        x: f64,
        y: f64,
        z: f64,
        stack: ItemStack,
        delay: u32,
    ) -> Result<Option<EntityRef>, mod_api::StackWriteError> {
        if let Some(log) = &mut self.gifts {
            assert_eq!(delay, 10);
            log.drops.push(([x, y, z], stack));
            return Ok(Some(EntityRef::new(level.epoch(), 400)));
        }
        self.drop_attempts += 1;
        assert_eq!([x, y, z], [3.5, 63.875, 6.5]);
        assert_eq!((stack.count(), remaining(&stack), delay), (1, 7, 10));
        if matches!(self.join, Join::Invalid) {
            return Ok(None);
        }
        let entity = EntityRef::new(level.epoch(), 90 + self.drop_attempts as u32);
        // Like Horizon, a transaction returns a reserved handle even when
        // the eventual entity_join_level listener will reject this item.
        if self.journal.depth() != 0 {
            self.deferred = Some((entity, stack));
            return Ok(Some(entity));
        }
        Ok(self.join_drop(entity, stack))
    }
    fn level_strike_lightning(&mut self, _: LevelRef, at: [f64; 3], visual_only: bool) -> bool {
        assert!(!visual_only);
        if self.veto_strike {
            return false;
        }
        self.strikes.push(at);
        true
    }
}
impl ModStateServerHost for CastHost {
    fn edit_mod_action(&mut self, topic: &str, context: &str, proposed: &str) -> Option<String> {
        let log = self.gifts.as_mut()?;
        assert_eq!(topic, "slimefun:item_spawn");
        log.contexts.push(serde_json::from_str(context).unwrap());
        Some(proposed.to_owned())
    }
    fn transaction_lifecycle(&self) -> mod_api::TransactionLifecycle {
        if self.root_closing {
            mod_api::TransactionLifecycle::RootClosing
        } else if self.journal.depth() > 0 {
            mod_api::TransactionLifecycle::Open
        } else {
            mod_api::TransactionLifecycle::None
        }
    }
    fn transaction_open(&mut self) -> TransactionSeal {
        self.journal.open(self.slots.clone())
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        if let Some(slots) = self.journal.close(seal, commit) {
            self.slots = slots;
            self.deferred = None;
        } else if self.journal.depth() == 0
            && let Some((entity, stack)) = self.deferred.take()
        {
            let _ = self.join_drop(entity, stack);
        }
    }
}

fn fixture() -> (CastHost, PlayerRef, ItemStack) {
    let stone = Arc::new(OnceLock::new());
    mod_api::__private::part_tests::install_parts_fixture(&[ModEntry::new(
        "storm_fixture",
        Box::new(Blocks(stone.clone())),
    )])
    .unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "stick",
                "shears",
                "potion",
                "apple",
                "pumpkin_pie",
                "cookie",
                "player_head",
                "emerald",
                "cake",
                "rabbit_foot",
                "golden_carrot",
            ]
            .map(|id| Identifier::parse(&format!("minecraft:{id}")).unwrap()),
        )
        .unwrap();
    game.join(13, 13);
    let player = game.player(13).unwrap();
    let staff = STAFF_ELEMENTAL_STORM.stack(&game, 1).unwrap();
    let (air, stone) = *stone.get().unwrap();
    let host = CastHost {
        game,
        air,
        stone,
        player,
        slots: BTreeMap::from([(0, staff.clone())]),
        journal: FakeJournal::default(),
        mode: GameMode::Survival,
        refused_slot: None,
        hidden_slot: None,
        veto_strike: false,
        breaks: 0,
        drop_attempts: 0,
        join: Join::Invalid,
        deferred: None,
        live: None,
        discarded: 0,
        root_closing: false,
        food: 20,
        allowed: true,
        queries: Default::default(),
        strikes: Vec::new(),
        language: "en",
        fire_ticks: Some(40),
        messages: Vec::new(),
        multi_tool_researched: false,
        sneaking: false,
        ender_opens: 0,
        scroll_box: Default::default(),
        gifts: None,
    };
    (host, player, staff)
}

fn cast(host: &mut CastHost, player: PlayerRef, hand: Hand, stack: &ItemStack) -> Option<bool> {
    use_held(host, player, hand, stack, &Guide::default())
}

fn staff_guide() -> Guide {
    let guide = Guide::default();
    let options = toml::from_str::<toml::Value>("chat-prefix = '&6SF &7> '").unwrap();
    guide.configure_languages(Some(&options));
    guide
}

#[test]
fn multi_tool_uses_its_own_research_and_requires_payment_before_extinguishing() {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};

    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let settings = toml::from_str(
        r#"[STEEL_MULTI_TOOL.mode.0]
        item = "STAFF_ELEMENTAL_WATER"
        enabled = false"#,
    )
    .unwrap();
    plugin.multi_tools.configure(Some(&settings));
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.3).unwrap();
    let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
    for (hand, slot) in [(Hand::Main, 0), (Hand::Off, 40)] {
        host.fire_ticks = Some(40);
        host.messages.clear();
        host.slots.insert(slot, charged.clone());
        host.multi_tool_researched = false;
        assert!(plugin.use_multi_tool(&mut host, player, hand, &charged, None));
        assert_eq!(host.slots[&slot], charged);
        host.multi_tool_researched = true;
        host.refused_slot = Some(slot);
        assert!(plugin.use_multi_tool(&mut host, player, hand, &charged, None));
        assert_eq!(host.slots[&slot], charged);
        assert_eq!(host.fire_ticks, Some(40));
        assert!(host.messages.is_empty());
        // The disabled flag is consulted when cycling, not on a saved selection.
        host.refused_slot = None;
        assert!(plugin.use_multi_tool(&mut host, player, hand, &charged, None));
        assert_eq!(host.slots[&slot], paid);
        assert_eq!(host.fire_ticks, Some(0));
        assert_eq!(host.messages.len(), 1);
        host.fire_ticks = Some(40);
        assert!(plugin.use_multi_tool(&mut host, player, hand, &charged, None));
        assert!(plugin.use_multi_tool(&mut host, player, hand, &paid, None));
        assert_eq!(host.fire_ticks, Some(40));
        assert_eq!(host.messages.len(), 1);
    }
}

#[test]
fn multi_tool_changes_modes_for_free_and_keeps_the_saved_slot_through_reconfiguration() {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};

    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let config = |target| {
        toml::from_str(&format!(
            r#"[STEEL_MULTI_TOOL.mode.1]
            enabled = false
            [STEEL_MULTI_TOOL.mode.2]
            item = "{target}""#
        ))
        .unwrap()
    };
    plugin.multi_tools.configure(Some(&config("MISSING_ADDON_ITEM")));
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.3).unwrap();
    host.multi_tool_researched = true;
    host.sneaking = true;
    host.slots.insert(40, charged.clone());
    assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &charged, None));
    assert!(host.messages[0].plain().contains("Unknown"));
    let selected = host.slots[&40].clone();
    let patch = selected.components().unwrap().as_nbt();
    assert_eq!(
        patch[&"minecraft:custom_data".into()]
            .get("PublicBukkitValues")
            .unwrap()
            .get("slimefun:multitool_mode"),
        Some(&Tag::Int(2)),
    );
    host.sneaking = false;
    assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &selected, None));
    assert_eq!(host.slots[&40], selected);
    plugin.multi_tools.configure(Some(&config("STAFF_ELEMENTAL_WATER")));
    let paid = charging_bench::discharge(&host, &selected, 0.3).unwrap();
    assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &selected, None));
    assert_eq!(host.slots[&40], paid);
    assert_eq!(host.fire_ticks, Some(0));
}

#[test]
fn linked_tool_switches_only_the_outer_slot_and_pays_before_the_leaf_runs() {
    use crate::{
        factory::charging_bench,
        multi_tool::{STEEL_MULTI_TOOL, tool_binding},
    };
    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let settings = toml::from_str(
        r#"[STEEL_MULTI_TOOL.mode.1]
        enabled = false
        [STEEL_MULTI_TOOL.mode.2]
        item = "CARBONADO_MULTI_TOOL"
        [CARBONADO_MULTI_TOOL.mode.2]
        enabled = false
        item = "STAFF_ELEMENTAL_WATER""#,
    )
    .unwrap();
    plugin.multi_tools.configure(Some(&settings));
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.6).unwrap();
    host.multi_tool_researched = true;
    host.sneaking = true;
    host.slots.insert(40, charged.clone());
    assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &charged, None));
    let selected = host.slots[&40].clone();
    assert!(host.messages[0].plain().contains("Multi Tool - VII"));
    assert_eq!(
        tool_binding(&host, &selected),
        Some(("STEEL_MULTI_TOOL", 2))
    );
    host.sneaking = false;
    host.refused_slot = Some(40);
    assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &selected, None));
    assert_eq!(host.slots[&40], selected);
    assert_eq!(host.fire_ticks, Some(40));
    host.refused_slot = None;
    assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &selected, None));
    assert_eq!(host.fire_ticks, Some(0));
    let paid = &host.slots[&40];
    assert_eq!(tool_binding(&host, paid), Some(("STEEL_MULTI_TOOL", 2)));
    assert!(charging_bench::discharge(&host, paid, 0.01).is_none());
}

#[test]
fn multi_tool_charges_known_targets_only_and_the_scanner_still_needs_a_gps_network() {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};

    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    host.multi_tool_researched = true;
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.3).unwrap();
    let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
    let hit = Some((TARGET, [0, 1, 0]));
    for (target, block) in [
        ("MISSING_ADDON_ITEM", None),
        ("STEEL_INGOT", None),
        ("PORTABLE_GEO_SCANNER", None),
        ("PORTABLE_GEO_SCANNER", hit),
        ("TAPE_MEASURE", None),
        ("TAPE_MEASURE", hit),
        ("ENDER_BACKPACK", hit),
    ] {
        let settings = toml::from_str(&format!(
            r#"[STEEL_MULTI_TOOL.mode.0]
            item = "{target}""#
        ))
        .unwrap();
        plugin.multi_tools.configure(Some(&settings));
        host.slots.insert(40, charged.clone());
        host.messages.clear();
        assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &charged, block));
        if target == "MISSING_ADDON_ITEM" {
            assert_eq!(host.slots[&40], charged);
        } else {
            assert_eq!(host.slots[&40], paid);
        }
        if target == "PORTABLE_GEO_SCANNER" && block.is_some() {
            assert!(host.messages.iter().any(|line| line.plain().contains("600")));
        } else if target == "TAPE_MEASURE" && block.is_some() {
            assert!(host.messages.iter().any(|line| line.plain().contains("set an anchor")));
        } else {
            assert!(host.messages.is_empty());
        }
        assert_eq!(host.ender_opens, usize::from(target == "ENDER_BACKPACK"));
    }
}

#[test]
fn multi_tool_seasonal_gifts_open_at_the_paper_location_and_consume_the_paid_hand() {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};
    use serde_json::json;

    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    plugin
        .rolls
        .next_from(2, || Some(mod_api::LegacyRandom::new(17)))
        .unwrap();
    host.multi_tool_researched = true;
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.6).unwrap();
    let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
    let hit = Some((TARGET, [0, 0, -1]));
    for (target, clicked, fireworks) in [
        ("CHRISTMAS_PRESENT", None, 0),
        ("CHRISTMAS_PRESENT", hit, 3),
        ("EASTER_EGG", None, 2),
        ("EASTER_EGG", hit, 2),
    ] {
        let settings =
            toml::from_str(&format!("[STEEL_MULTI_TOOL.mode.0]\nitem = \"{target}\"")).unwrap();
        plugin.multi_tools.configure(Some(&settings));
        for (mode, hand, input, other) in [
            (GameMode::Survival, Hand::Off, 40, 0),
            (GameMode::Adventure, Hand::Main, 0, 40),
            (GameMode::Creative, Hand::Main, 0, 40),
        ] {
            host.gifts = Some(GiftLog::default());
            host.mode = mode;
            host.slots.insert(input, charged.clone());
            host.slots.insert(other, charged.clone());
            assert!(plugin.use_multi_tool(&mut host, player, hand, &charged, clicked));
            assert_eq!(host.slots[&other], charged);
            let keep = mode == GameMode::Creative || fireworks == 0;
            assert_eq!(host.slots.get(&input), keep.then_some(&paid));
            let log = host.gifts.take().unwrap();
            assert_eq!(log.fireworks, fireworks);
            if fireworks == 0 {
                assert!(log.contexts.is_empty() && log.drops.is_empty());
                continue;
            }
            let (context, position) = if target == "CHRISTMAS_PRESENT" {
                (
                    json!({"reason":"CHRISTMAS_PRESENT_OPENED","player":crate::pm_profile::uuid_string(player.uuid())}),
                    [3.0, 64.875, 7.0],
                )
            } else {
                (
                    json!({"reason":"EASTER_EGG_OPENED","player":null}),
                    [3.5, 63.875, 6.5],
                )
            };
            assert_eq!(log.contexts, [context]);
            assert_eq!(log.drops.len(), 1);
            assert_eq!(log.drops[0].0, position);
            assert!(log.drops[0].1.count() > 0);
        }
    }
}

#[test]
fn multi_tool_seeker_climbing_and_scroll_reuse_actions_with_only_the_tool_researched() {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};
    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    plugin.teleposition_scroll.configure(Some(&toml::from_str("radius = 3").unwrap()));
    host.multi_tool_researched = true;
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.3).unwrap();
    let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
    let near_wall = Some(([3, 64, 7], [0, 0, -1]));
    let far_wall = Some((TARGET, [0, 0, -1]));
    for (target, block, message) in [
        ("PICKAXE_OF_THE_SEEKER", None, Some("nearby ores")),
        ("PICKAXE_OF_THE_SEEKER", near_wall, Some("nearby ores")),
        ("CLIMBING_PICK", None, None),
        ("CLIMBING_PICK", far_wall, None),
        ("CLIMBING_PICK", near_wall, Some("both hands")),
        ("SCROLL_OF_DIMENSIONAL_TELEPOSITION", None, None),
        ("SCROLL_OF_DIMENSIONAL_TELEPOSITION", near_wall, None),
    ] {
        let settings = toml::from_str(&format!(
            r#"[STEEL_MULTI_TOOL.mode.0]
            item = "{target}""#
        ))
        .unwrap();
        plugin.multi_tools.configure(Some(&settings));
        host.slots.insert(40, charged.clone());
        host.messages.clear();
        host.scroll_box.set(None);
        assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &charged, block));
        assert_eq!(host.slots[&40], paid, "{target}");
        if let Some(message) = message {
            assert!(host.messages.iter().any(|line| line.plain().contains(message)), "{target}");
        } else {
            assert!(host.messages.is_empty(), "{target}");
        }
        assert_eq!(
            host.scroll_box.get(),
            (target == "SCROLL_OF_DIMENSIONAL_TELEPOSITION")
                .then_some([[0., 61., 3.], [7., 69., 10.]]),
        );
    }
}

#[test]
fn water_staff_confirms_extinguishing_in_the_player_language_only_after_success() {
    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let guide = staff_guide();
    let water = STAFF_ELEMENTAL_WATER.stack(&host, 1).unwrap();
    host.slots.insert(0, water.clone());
    host.language = "zh-CN";
    assert!(elemental_staves::use_staff(
        &mut host,
        player,
        &water,
        &guide,
        || unreachable!()
    ));
    assert_eq!(host.fire_ticks, Some(0));
    assert_eq!(
        host.messages,
        [colored_label("&6SF &7> &7你灭掉了身上的火")]
    );

    host.fire_ticks = None;
    assert!(elemental_staves::use_staff(
        &mut host,
        player,
        &water,
        &guide,
        || unreachable!()
    ));
    assert_eq!(host.messages.len(), 1);
    assert_eq!(host.slots[&0], water);
    assert_eq!(host.food, 20);
}

#[test]
fn hungry_staves_and_wind_multi_tool_share_the_paper_message_without_spending_food() {
    let (mut host, player, storm) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let guide = staff_guide();
    host.food = 3;
    assert_eq!(
        use_held(&mut host, player, Hand::Main, &storm, &guide),
        Some(false)
    );
    assert!(host.queries.borrow().is_empty());
    assert_eq!(host.slots[&0], storm);
    assert_eq!(host.food, 3);

    let wind = STAFF_ELEMENTAL_WIND.stack(&host, 1).unwrap();
    host.slots.insert(0, wind.clone());
    host.food = 1;
    host.language = "zh-CN";
    assert!(elemental_staves::use_staff(
        &mut host,
        player,
        &wind,
        &guide,
        || unreachable!()
    ));
    elemental_staves::use_wind(&mut host, player, &guide, || unreachable!(), false);
    assert_eq!(host.food, 1);
    assert_eq!(host.slots[&0], wind);
    assert_eq!(
        host.messages,
        [
            colored_label("&6SF &7> &cYou are too hungry to do that!"),
            colored_label("&6SF &7> &c你太饿了, 先吃点东西再试试吧!"),
            colored_label("&6SF &7> &c你太饿了, 先吃点东西再试试吧!"),
        ]
    );
}

#[test]
fn multi_tool_storm_pays_before_the_gate_but_never_spends_hunger_or_staff_uses() {
    use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};

    let (mut host, player, _) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let settings = toml::from_str(
        r#"[STEEL_MULTI_TOOL.mode.0]
        item = "STAFF_ELEMENTAL_STORM""#,
    )
    .unwrap();
    plugin.multi_tools.configure(Some(&settings));
    host.multi_tool_researched = true;
    let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
    let charged = charging_bench::recharge(&host, &empty, 0.3).unwrap();
    let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
    for (mode, food, allowed, veto, checks, strikes) in [
        (GameMode::Survival, 3, true, false, 0, 0),
        (GameMode::Survival, 4, false, false, 1, 0),
        (GameMode::Survival, 4, true, true, 1, 0),
        (GameMode::Survival, 4, true, false, 1, 1),
        (GameMode::Creative, 0, true, false, 1, 1),
    ] {
        host.slots.insert(40, charged.clone());
        host.mode = mode;
        host.food = food;
        host.allowed = allowed;
        host.veto_strike = veto;
        host.queries.borrow_mut().clear();
        host.strikes.clear();
        host.messages.clear();
        let clicked = Some(([0, 64, 0], [0, 1, 0]));
        assert!(plugin.use_multi_tool(&mut host, player, Hand::Off, &charged, clicked));
        assert_eq!(host.slots[&40], paid);
        assert_eq!((host.food, host.breaks), (food, 0));
        assert_eq!(*host.queries.borrow(), vec![TARGET; checks]);
        assert_eq!(host.strikes, vec![TARGET.map(f64::from); strikes]);
        assert_eq!(host.messages.len(), usize::from(!allowed || checks == 0));
    }
}

#[test]
fn a_denied_landing_block_leaves_the_click_hunger_and_staff_untouched() {
    let (mut host, player, staff) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    host.allowed = false;
    let guide = staff_guide();
    assert_eq!(
        use_held(&mut host, player, Hand::Main, &staff, &guide),
        Some(false)
    );
    assert_eq!(
        host.messages,
        [colored_label("&6SF &7> &cYou cannot pvp in here!")]
    );
    assert_eq!(*host.queries.borrow(), [TARGET]);
    assert!(host.strikes.is_empty());
    assert_eq!(
        (host.food, host.slots.get(&0), host.messages.len()),
        (20, Some(&staff), 1)
    );

    host.allowed = true;
    assert_eq!(cast(&mut host, player, Hand::Main, &staff), Some(true));
    assert_eq!(*host.queries.borrow(), [TARGET, TARGET]);
    assert_eq!(host.strikes, [TARGET.map(f64::from)]);
    assert_eq!(
        (
            host.food,
            remaining(host.slots.get(&0).unwrap()),
            host.messages.len()
        ),
        (16, 7, 1)
    );
}

#[test]
fn creative_storm_cast_requires_a_live_hand_and_a_writable_split_destination() {
    let (mut host, player, staff) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    host.mode = GameMode::Creative;
    host.food = 0;
    let pair = STAFF_ELEMENTAL_STORM.stack(&host, 2).unwrap();
    assert_eq!(cast(&mut host, player, Hand::Off, &pair), Some(true));
    assert!(host.strikes.is_empty());
    host.slots.insert(40, pair.clone());
    host.refused_slot = Some(1);
    assert_eq!(cast(&mut host, player, Hand::Off, &pair), Some(true));
    assert!(host.strikes.is_empty());
    assert_eq!(host.slots[&40], pair);
    assert_eq!(host.slots.len(), 2);

    host.refused_slot = None;
    assert_eq!(cast(&mut host, player, Hand::Off, &pair), Some(true));
    assert_eq!(host.strikes, [TARGET.map(f64::from)]);
    assert_eq!(host.food, 0);
    assert_eq!(host.slots[&0], staff);
    assert_eq!(host.slots[&40], staff);
    assert_eq!(host.slots[&1], used_staff(staff, 7).unwrap());
}

#[test]
fn vetoed_storm_strike_preserves_the_last_use_and_break_sound_until_success() {
    let (mut host, player, staff) = fixture();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let last = used_staff(staff, 1).unwrap();
    host.slots.insert(0, last.clone());
    host.veto_strike = true;
    assert_eq!(cast(&mut host, player, Hand::Main, &last), Some(true));
    assert!(host.strikes.is_empty());
    assert_eq!((host.food, host.breaks), (20, 0));
    assert_eq!(host.slots[&0], last);

    host.veto_strike = false;
    assert_eq!(cast(&mut host, player, Hand::Main, &last), Some(true));
    assert_eq!(host.strikes, [TARGET.map(f64::from)]);
    assert_eq!((host.food, host.breaks), (16, 1));
    assert!(host.slots.is_empty());
}

fn full_inventory(join: Join) -> (CastHost, PlayerRef, ItemStack) {
    let (mut host, player, staff) = fixture();
    let mut pair = staff.clone();
    pair.set_count(2).unwrap();
    host.slots = (0..36).map(|slot| (slot, staff.clone())).collect();
    host.slots.insert(0, pair.clone());
    host.join = join;
    (host, player, pair)
}

#[test]
fn splitting_storm_staff_skips_unlisted_items_and_requires_a_real_overflow_drop() {
    let (mut host, player, pair) = full_inventory(Join::Veto);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    host.hidden_slot = Some(1);
    let full = host.slots.clone();
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.slots, full);
    assert_eq!((host.drop_attempts, host.food), (1, 20));
    assert!(host.strikes.is_empty());
    host.slots.remove(&2);
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.slots[&1], full[&1]);
    assert_eq!(host.slots[&2], used_staff(full[&1].clone(), 7).unwrap());
    assert_eq!((host.drop_attempts, host.food), (1, 16));
}

#[test]
fn storm_drop_is_revoked_if_an_unlisted_slot_empties_during_admission() {
    let (mut host, player, pair) = full_inventory(Join::ChangeStorage);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    host.hidden_slot = Some(7);
    let mut expected = host.slots.clone();
    expected.remove(&7);
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.slots, expected);
    assert_eq!((host.drop_attempts, host.discarded, host.food), (1, 1, 20));
    assert!(host.live.is_none() && host.strikes.is_empty());
}

#[test]
fn a_full_inventory_keeps_the_storm_staff_if_the_worn_drop_is_refused() {
    let (mut host, player, pair) = full_inventory(Join::Invalid);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let initial = host.slots.clone();
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.drop_attempts, 1);
    assert_eq!(host.slots, initial);
    assert!(host.strikes.is_empty());
    assert_eq!(host.food, 20);
}

#[test]
fn storm_staff_requires_real_join_admission_before_spending_a_full_inventory_pair() {
    let (mut host, player, pair) = full_inventory(Join::Veto);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let initial = host.slots.clone();
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.drop_attempts, 1);
    assert_eq!(host.slots, initial);
    assert!(host.live.is_none() && host.deferred.is_none() && host.strikes.is_empty());
    assert_eq!((host.discarded, host.food), (0, 20));

    host.join = Join::Admit;
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.strikes, [TARGET.map(f64::from)]);
    assert_eq!((host.food, host.drop_attempts, host.discarded), (16, 2, 0));
    let fresh = STAFF_ELEMENTAL_STORM.stack(&host, 1).unwrap();
    assert_eq!(host.slots[&0], fresh);
    assert_eq!(host.live.unwrap().1, used_staff(fresh, 7).unwrap());
}

#[test]
fn storm_staff_discards_only_the_admitted_split_after_a_veto_or_join_side_effect() {
    let (mut host, player, pair) = full_inventory(Join::Admit);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let initial = host.slots.clone();
    for (join, veto, refused) in [
        (Join::Admit, true, None),
        (Join::Admit, false, Some(0)),
        (Join::ChangeFood, false, None),
        (Join::ChangeStorage, false, None),
        (Join::ChangeHand, false, None),
    ] {
        host.join = join;
        host.veto_strike = veto;
        host.refused_slot = refused;
        host.slots = initial.clone();
        host.food = 20;
        assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
        let mut expected = initial.clone();
        if matches!(join, Join::ChangeHand) {
            expected.remove(&0);
        }
        if matches!(join, Join::ChangeStorage) {
            expected.remove(&7);
        }
        assert_eq!(host.slots, expected);
        assert_eq!(
            host.food,
            if matches!(join, Join::ChangeFood) {
                1
            } else {
                20
            }
        );
        assert!(host.live.is_none() && host.deferred.is_none() && host.strikes.is_empty());
        assert_eq!(host.discarded, host.drop_attempts);
    }
    assert_eq!(host.discarded, 5);
}

#[test]
fn storm_staff_never_reserves_overflow_inside_an_outer_or_closing_transaction() {
    let (mut host, player, pair) = full_inventory(Join::Admit);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let initial = host.slots.clone();
    let outer = host.transaction_open();
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    host.transaction_close(&outer, true);
    host.root_closing = true;
    assert_eq!(cast(&mut host, player, Hand::Main, &pair), Some(true));
    assert_eq!(host.slots, initial);
    assert!(host.strikes.is_empty() && host.deferred.is_none() && host.live.is_none());
    assert_eq!((host.food, host.drop_attempts), (20, 0));
}
