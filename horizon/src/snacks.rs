// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    ActiveEffect, Compound, Flow, GameMode, Hand, Host, ItemStack, LivingEntityUseItemFinishEvent,
    LivingEntityUseItemStartEvent, LivingRef, PlayerRef, ScheduledTaskEvent, ServerHost,
    SoundSource, Tag, TaskId, Text,
};

use crate::{
    armor_forge::ELYTRA_SCALE,
    item_clicks::consume_one,
    items::{Kind, SALT, item, item_id, text},
    random::Rolls,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

item!(
    FORTUNE_COOKIE,
    "cookie",
    "Fortune Cookie",
    "gold",
    None,
    None
);
item!(DIET_COOKIE, "cookie", "Diet Cookie", "gold", None, None);
item!(MAGIC_SUGAR, "sugar", "Magic Sugar", "gold", None, None);
item!(
    MONSTER_JERKY,
    "rotten_flesh",
    "Monster Jerky",
    "gold",
    None,
    None
);

const FORTUNE: Research = Research {
    id: "fortune_cookie",
    name: "Fortune Cookie",
    cost: 1,
};
const DIET: Research = Research {
    id: "diet_cookie",
    name: "Diet Cookie",
    cost: 3,
};
const SUGAR: Research = Research {
    id: "magic_sugar",
    name: "Magic Sugar",
    cost: 4,
};
const JERKY: Research = Research {
    id: "monster_jerky",
    name: "Monster Jerky",
    cost: 5,
};

pub(crate) const RESEARCHES: &[&Research] = &[&FORTUNE, &DIET, &SUGAR, &JERKY];

const COOKIE: Option<Kind> = Some(Kind::Vanilla("minecraft:cookie"));
const ROTTEN_FLESH: Kind = Kind::Vanilla("minecraft:rotten_flesh");

const fn craft(row: [Option<Kind>; 3], kind: Kind, research: &'static Research) -> CraftingRecipe {
    CraftingRecipe {
        inputs: [row[0], row[1], row[2], None, None, None, None, None, None],
        output: Stack { kind, count: 1 },
        research,
    }
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft(
        [COOKIE, Some(Kind::Vanilla("minecraft:paper")), None],
        FORTUNE_COOKIE,
        &FORTUNE,
    ),
    craft(
        [
            Some(Kind::Vanilla("minecraft:sugar")),
            Some(Kind::Vanilla("minecraft:redstone")),
            Some(Kind::Vanilla("minecraft:glowstone_dust")),
        ],
        MAGIC_SUGAR,
        &SUGAR,
    ),
    craft(
        [Some(SALT), Some(ROTTEN_FLESH), None],
        MONSTER_JERKY,
        &JERKY,
    ),
];

pub(crate) const DIET_RECIPE: CraftingRecipe =
    craft([COOKIE, Some(ELYTRA_SCALE), None], DIET_COOKIE, &DIET);

const LEVITATION: (&str, i32, i32) = ("minecraft:levitation", 60, 1);
const SPEED: (&str, i32, i32) = ("minecraft:speed", 600, 3);
const SATURATION: (&str, i32, i32) = ("minecraft:saturation", 5, 0);

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    let lore = match id {
        "FORTUNE_COOKIE" => text("Tells you stuff about your Future :o", "green", true),
        "DIET_COOKIE" => Tag::compound([
            ("text", Tag::String("".into())),
            ("italic", Tag::Byte(0)),
            (
                "extra",
                Tag::List(vec![
                    text("A very ", "green", false),
                    text("lightweight ", "green", true),
                    text("cookie.", "green", false),
                ]),
            ),
        ]),
        "MAGIC_SUGAR" => text("Feel the Power of Hermes!", "green", true),
        "MONSTER_JERKY" => text("No longer hungry", "green", true),
        _ => return,
    };
    components.insert(
        "minecraft:lore".into(),
        Tag::List(vec![Tag::String("".into()), lore]),
    );
}

fn sugar_exempt(block: &str) -> bool {
    matches!(block, "minecraft:dispenser" | "minecraft:enchanting_table")
}

pub(crate) fn use_sugar(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    stack: &ItemStack,
    clicked: Option<[i32; 3]>,
) -> bool {
    if !MAGIC_SUGAR.matches(host, stack) {
        return false;
    }
    let Some(mode @ (GameMode::Survival | GameMode::Adventure | GameMode::Creative)) =
        player.game_mode(host)
    else {
        return false;
    };
    if !allowed(host, player, &SUGAR) {
        return true;
    }
    apply_sugar(host, player, hand, stack, clicked, mode);
    true
}

pub(crate) fn use_multi_tool_sugar(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    paid: &ItemStack,
    clicked: Option<[i32; 3]>,
) {
    if let Some(mode) = player.game_mode(host)
        && mode != GameMode::Spectator
        && crate::multi_tool::is_tool(host, paid)
    {
        apply_sugar(host, player, hand, paid, clicked, mode);
    }
}

fn apply_sugar(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    stack: &ItemStack,
    clicked: Option<[i32; 3]>,
    mode: GameMode,
) {
    if let Some(pos) = clicked {
        let target = player
            .entity()
            .level(host)
            .and_then(|level| level.block(host, pos));
        // An unreadable block may still be an altar. Suppress the air-use
        // continuation without spending its offering.
        if target.is_none_or(|block| sugar_exempt(&block.id(host))) {
            return;
        }
    }
    let Some(speed) = snack_effect(host, SPEED) else {
        return;
    };
    if mode != GameMode::Creative && !consume_one(host, player, hand, stack) {
        return;
    }
    play_eating_sound(host, player);
    let _ = LivingRef::new(player.entity()).add_effect(host, &speed);
}

fn food(host: &dyn Host, stack: &ItemStack) -> Option<(Kind, &'static Research)> {
    let (kind, research) = match item_id(stack)?.as_str() {
        "FORTUNE_COOKIE" => (FORTUNE_COOKIE, &FORTUNE),
        "DIET_COOKIE" => (DIET_COOKIE, &DIET),
        "MONSTER_JERKY" => (MONSTER_JERKY, &JERKY),
        _ => return None,
    };
    kind.matches(host, stack).then_some((kind, research))
}

fn allowed(host: &mut dyn ServerHost, player: PlayerRef, research: &'static Research) -> bool {
    if research::can_use(host, player, research) {
        return true;
    }
    let _ = player.tell(
        host,
        Text::literal(format!(
            "Unlock {} with /sf research {}.",
            research.name, research.id
        )),
    );
    false
}

pub(crate) fn start(host: &mut dyn ServerHost, event: &LivingEntityUseItemStartEvent<'_>) -> Flow {
    if event.entity.is_none()
        && let Some((_, research)) = food(host, event.stack)
        && let Some(player) = host.players().acting_player()
        && !allowed(host, player, research)
    {
        return Flow::Cancel;
    }
    Flow::Continue
}

#[derive(Default)]
pub(crate) struct Snacks {
    pending: Mutex<BTreeMap<TaskId, PlayerRef>>,
}

impl Snacks {
    pub(crate) fn finish(
        &self,
        guide: &crate::guide::Guide,
        host: &mut dyn ServerHost,
        event: &LivingEntityUseItemFinishEvent<'_>,
        rolls: &Rolls,
    ) {
        if event.entity.is_some() {
            return;
        }
        let Some((item, research)) = food(host, event.stack) else {
            return;
        };
        let Some(player) = host.players().acting_player() else {
            return;
        };
        if !research::can_use(host, player, research) {
            return;
        }
        match item {
            FORTUNE_COOKIE => {
                let fortunes = guide.player_language(host, player).fortunes();
                if !fortunes.is_empty()
                    && let Some(level) = player.entity().level(host)
                    && let Some(index) = rolls.next(host, level, fortunes.len() as u32)
                    && let Some(fortune) = fortunes
                        .get(index as usize)
                        .and_then(serde_json::Value::as_str)
                {
                    let _ = player.tell(host, crate::hologram_projector::colored_label(fortune));
                }
            }
            DIET_COOKIE => {
                guide.tell_use_message(host, player, "diet-cookie");
                play_eating_sound(host, player);
                let living = LivingRef::new(player.entity());
                if let Some(levitation) = snack_effect(host, LEVITATION) {
                    if living.potion_affected(host, levitation.id) {
                        let _ = living.remove_effect(host, levitation.id);
                    }
                    let _ = living.add_effect(host, &levitation);
                }
            }
            MONSTER_JERKY => match host.schedule_task(1, 0) {
                Ok(task) => {
                    self.pending.lock().unwrap().insert(task, player);
                }
                Err(_) => finish_monster_jerky(host, player),
            },
            _ => unreachable!("only recognized snacks reach consumption"),
        }
    }

    pub(crate) fn due(&self, host: &mut dyn ServerHost, event: &ScheduledTaskEvent<'_>) {
        if event.owner != "slimefun" {
            return;
        }
        let player = self.pending.lock().unwrap().remove(&event.id);
        if let Some(player) = player
            && host.player(player.uuid()) == Some(player)
        {
            finish_monster_jerky(host, player);
        }
    }

    pub(crate) fn clear(&self) {
        self.pending.lock().unwrap().clear();
    }
}

fn finish_monster_jerky(host: &mut dyn ServerHost, player: PlayerRef) {
    let living = LivingRef::new(player.entity());
    if let Some(hunger) = host.effect_key("minecraft:hunger")
        && living.potion_affected(host, hunger)
    {
        let _ = living.remove_effect(host, hunger);
    }
    if let Some(saturation) = snack_effect(host, SATURATION) {
        let _ = living.add_effect(host, &saturation);
    }
}

fn snack_effect(
    host: &dyn Host,
    (id, duration, amplifier): (&str, i32, i32),
) -> Option<ActiveEffect> {
    // Bukkit's three-argument PotionEffect constructor defaults to ambient.
    Some(ActiveEffect::new(
        host.effect_key(id)?,
        duration,
        amplifier,
        true,
        true,
        true,
    ))
}

fn play_eating_sound(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.play_sound(
        host,
        "minecraft:entity.generic.eat",
        SoundSource::Players,
        1.0,
        1.0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        factory::charging_bench,
        medical::{self, BANDAGE, MEDICINE, RAG, SPLINT, VITAMINS},
        multi_tool::STEEL_MULTI_TOOL,
    };
    use mod_api::{
        __private::{
            ModPhase, PhaseOwner,
            game::{BackendMutRefOf, BackendRefOf},
            parts_installation::{block_key, effect_key},
        },
        Backend, BackendMut, BackendMutRef, BackendRef, BlockKey, EffectKey, EntityRef, Identifier,
        ItemKey, ItemPlace, ItemResource, LevelRef, PlayerDataRefusal, ScheduleError,
        StackWriteError, TextFormError, Transaction, TransactionSeal,
        prelude::*,
        testing::FakeHost,
    };

    struct Consumer {
        game: FakeHost,
        mode: GameMode,
        tool_only: bool,
        target: Option<&'static str>,
        effects_available: bool,
        added: Vec<ActiveEffect>,
        removed: Vec<EffectKey>,
        sounds: Vec<String>,
        fire: i32,
        health: f32,
    }

    impl Consumer {
        fn holding(kind: Kind) -> (Self, PlayerRef, ItemStack) {
            let mut game = FakeHost::new();
            // All hosts in one test share the load's once-resolved item table.
            game.registries
                .resolve_items(
                    [
                        MAGIC_SUGAR.material(),
                        DIET_COOKIE.material(),
                        MONSTER_JERKY.material(),
                        RAG.material(), // also BANDAGE
                        SPLINT.material(),
                        VITAMINS.material(),
                        MEDICINE.material(),
                        STEEL_MULTI_TOOL.material(),
                        "minecraft:glass_bottle",
                    ]
                    .map(|id| Identifier::parse(id).unwrap()),
                )
                .unwrap();
            let single = kind == MEDICINE || kind == STEEL_MULTI_TOOL;
            let stack = kind
                .stack(&game, if single { 1 } else { 2 })
                .unwrap_or_else(|| panic!("missing test stack for {}", kind.id()));
            game.join(1, 11).slots.insert(-106, stack.clone());
            game.players.acting = Some(1);
            let player = game.player(1).unwrap();
            (
                Self {
                    game,
                    mode: GameMode::Survival,
                    tool_only: kind == STEEL_MULTI_TOOL,
                    target: None,
                    effects_available: true,
                    added: vec![],
                    removed: vec![],
                    sounds: vec![],
                    fire: 10,
                    health: 12.0,
                },
                player,
                stack,
            )
        }
        fn count(&self) -> u32 {
            self.game
                .players
                .get(1)
                .unwrap()
                .slots
                .get(&-106)
                .unwrap()
                .count()
        }

        fn click_tool(&mut self, action: Kind, consumed: bool) {
            let plugin = crate::Slimefun::default();
            let config = format!("[STEEL_MULTI_TOOL.mode.0]\nitem = '{}'", action.id());
            plugin
                .multi_tools
                .configure(Some(&toml::from_str(&config).unwrap()));
            let player = self.game.player(1).unwrap();
            let empty = STEEL_MULTI_TOOL.stack(self, 1).unwrap();
            let charged = charging_bench::recharge(self, &empty, 1.0).unwrap();
            let paid = charging_bench::discharge(self, &charged, 0.3).unwrap();
            let slots = &mut self.game.players.get_mut(1).unwrap().slots;
            slots.insert(-106, charged.clone());
            slots.insert(0, charged.clone());
            let block = self.target.map(|_| ([1, 64, 1], [0, 1, 0]));
            assert!(plugin.use_multi_tool(self, player, Hand::Off, &charged, block));
            let slots = &self.game.players.get(1).unwrap().slots;
            assert_eq!(slots.get(&0), Some(&charged));
            assert_eq!(
                slots.get(&-106),
                (!consumed).then_some(&paid),
                "{}",
                action.id()
            );
        }
    }
    impl Host for Consumer {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for Consumer {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl Backend for Consumer {}
    impl BackendMut for Consumer {}
    mod_api::impl_host_areas!(Consumer, except(items, keys, mod_state, players));
    mod_api::impl_server_host_areas!(Consumer, except(mod_state, services));
    mod_api::impl_backend_areas!(Consumer, except(entities, keys, levels, living, players));
    mod_api::impl_backend_mut_areas!(Consumer, except(entities, items, living, players));
    impl KeysBackend for Consumer {
        fn item_key_id(&self, key: ItemKey) -> String {
            self.game.item_key_id(key)
        }
        fn block_key_id(&self, key: BlockKey) -> String {
            assert_eq!(key, block_key(0));
            self.target.unwrap().into()
        }
    }
    impl KeysHost for Consumer {
        fn effect_key(&self, id: &str) -> Option<EffectKey> {
            self.effects_available.then(|| {
                effect_key(match id {
                    "minecraft:speed" => 1,
                    "minecraft:instant_health" => 2,
                    "minecraft:levitation" => 3,
                    "minecraft:hunger" => 4,
                    "minecraft:saturation" => 5,
                    "minecraft:poison" => 6,
                    "minecraft:wither" => 7,
                    "minecraft:slowness" => 8,
                    "minecraft:mining_fatigue" => 9,
                    "minecraft:weakness" => 10,
                    "minecraft:nausea" => 11,
                    "minecraft:blindness" => 12,
                    "minecraft:bad_omen" => 13,
                    _ => panic!("unexpected effect {id}"),
                })
            })
        }
    }
    impl ServicesServerHost for Consumer {
        fn players(&self) -> &dyn mod_api::Players {
            &self.game.players
        }
    }
    impl ModStateHost for Consumer {
        fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
            &mut self.game.attachments
        }
    }
    impl ModStateServerHost for Consumer {
        fn transaction_open(&mut self) -> TransactionSeal {
            self.game.transaction_open()
        }
        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            self.game.transaction_close(seal, commit);
        }
        fn transaction_current(&self) -> Option<Transaction> {
            self.game.transaction_current()
        }
        fn schedule_task(&mut self, delay: u32, _: u64) -> Result<TaskId, ScheduleError> {
            assert_eq!(delay, 1);
            Ok(TaskId(12))
        }
    }
    impl PlayersHost for Consumer {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            self.game.player(uuid)
        }
    }
    impl PlayersClientBackend for Consumer {}
    impl PlayersBackend for Consumer {
        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            if self.tool_only {
                return Some(Compound::from([(
                    "PlayerPersisted".into(),
                    Tag::compound([("slimefun:multitools", Tag::Byte(1))]),
                )]));
            }
            Some(Compound::from([(
                "PlayerPersisted".into(),
                Tag::compound([
                    ("slimefun:magic_sugar", Tag::Byte(1)),
                    ("slimefun:diet_cookie", Tag::Byte(1)),
                    ("slimefun:monster_jerky", Tag::Byte(1)),
                    ("slimefun:first_aid", Tag::Byte(1)),
                    ("slimefun:language", Tag::String("en-US".into())),
                ]),
            )]))
        }
        fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
            Some(self.mode)
        }
        fn player_client_language(&self, _: PlayerRef) -> Option<String> {
            Some("en_us".into())
        }
    }
    impl PlayersBackendMut for Consumer {
        fn player_set_inventory_slot(
            &mut self,
            player: PlayerRef,
            slot: u32,
            stack: Option<ItemStack>,
        ) -> Result<(), PlayerDataRefusal> {
            assert_eq!(slot, 40);
            assert!(self.game.transaction_current().is_some());
            self.game
                .players
                .get_mut(player.uuid())
                .unwrap()
                .slots
                .insert(-106, stack.unwrap());
            Ok(())
        }
        fn player_tell(&mut self, _: PlayerRef, _: Text) -> Result<bool, TextFormError> {
            Ok(true)
        }
        fn player_play_sound(
            &mut self,
            _: PlayerRef,
            sound: &str,
            source: SoundSource,
            volume: f32,
            pitch: f32,
        ) -> bool {
            assert_eq!((source, volume, pitch), (SoundSource::Players, 1.0, 1.0));
            self.sounds.push(sound.into());
            true
        }
    }
    impl ItemsHost for Consumer {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.game.item_key(id)
        }
    }
    impl ItemsBackendMut for Consumer {
        fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
            self.game.game_stack(place)
        }
        fn game_extract(
            &mut self,
            place: &ItemPlace,
            item: &ItemResource,
            amount: u32,
            tx: &Transaction,
        ) -> Result<u32, StackWriteError> {
            self.game.game_extract(place, item, amount, tx)
        }
    }
    impl LevelsClientBackend for Consumer {}
    impl LevelsBackend for Consumer {
        fn level_block(&self, _: LevelRef, _: [i32; 3]) -> Option<BlockKey> {
            self.target.map(|_| block_key(0))
        }
    }
    impl EntitiesBackend for Consumer {
        fn entity_is_shift_key_down(&self, _: EntityRef) -> Option<bool> {
            Some(false)
        }
        fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
            Some(self.game.level.level())
        }
        fn entity_block_position(&self, _: EntityRef) -> Option<[i32; 3]> {
            None
        }
        fn entity_fire_ticks(&self, _: EntityRef) -> Option<i32> {
            Some(self.fire)
        }
    }
    impl EntitiesBackendMut for Consumer {
        fn entity_set_remaining_fire_ticks(&mut self, _: EntityRef, ticks: i32) -> bool {
            self.fire = ticks;
            true
        }
    }
    impl LivingClientBackend for Consumer {}
    impl LivingBackend for Consumer {
        fn living_health(&self, _: LivingRef) -> Option<f32> {
            Some(self.health)
        }
        fn living_max_health(&self, _: LivingRef) -> Option<f32> {
            Some(20.0)
        }
        fn living_potion_affected(&self, _: LivingRef, effect: EffectKey) -> bool {
            [3, 4, 6, 12].map(effect_key).contains(&effect)
        }
    }
    impl LivingBackendMut for Consumer {
        fn living_set_health(&mut self, _: LivingRef, health: f32) -> bool {
            self.health = health;
            true
        }
        fn living_add_effect(&mut self, _: LivingRef, effect: &ActiveEffect) -> bool {
            self.added.push(effect.clone());
            true
        }
        fn living_remove_effect(&mut self, _: LivingRef, effect: EffectKey) -> bool {
            self.removed.push(effect);
            true
        }
    }

    #[test]
    fn multi_tool_first_aid_only_consumes_the_paid_hand_when_treatment_is_needed() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for (kind, amplifier) in [(RAG, 0), (BANDAGE, 1), (SPLINT, 0)] {
            for mode in [GameMode::Adventure, GameMode::Creative] {
                let (mut host, _, _) = Consumer::holding(STEEL_MULTI_TOOL);
                host.mode = mode;
                host.health = 20.0;
                host.fire = 0;
                host.click_tool(kind, false);
                assert!(host.sounds.is_empty() && host.added.is_empty());
                host.fire = 15;
                host.click_tool(kind, mode != GameMode::Creative);
                assert_eq!(host.fire, if kind == SPLINT { 15 } else { 0 });
                assert_eq!(
                    host.added,
                    [ActiveEffect::new(
                        effect_key(2),
                        1,
                        amplifier,
                        true,
                        true,
                        true
                    )]
                );
            }
        }
        for mode in [GameMode::Survival, GameMode::Creative] {
            let (mut host, _, _) = Consumer::holding(STEEL_MULTI_TOOL);
            host.mode = mode;
            host.fire = 0;
            host.health = 20.0;
            host.click_tool(VITAMINS, mode != GameMode::Creative);
            assert_eq!(host.health, 20.0);
            assert_eq!(host.removed, [effect_key(6), effect_key(12)]);
        }
    }

    #[test]
    fn multi_tool_sugar_pays_on_altar_clicks_without_consuming_the_tool_or_granting_speed() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for mode in [GameMode::Survival, GameMode::Creative] {
            let (mut host, _, _) = Consumer::holding(STEEL_MULTI_TOOL);
            host.mode = mode;
            for block in ["minecraft:dispenser", "minecraft:enchanting_table"] {
                host.target = Some(block);
                host.click_tool(MAGIC_SUGAR, false);
                assert!(host.added.is_empty() && host.sounds.is_empty());
            }
            for target in [None, Some("minecraft:dropper")] {
                host.target = target;
                host.click_tool(MAGIC_SUGAR, mode != GameMode::Creative);
                assert_eq!(
                    host.added.pop(),
                    Some(ActiveEffect::new(effect_key(1), 600, 3, true, true, true))
                );
                assert_eq!(
                    host.sounds.pop().as_deref(),
                    Some("minecraft:entity.generic.eat")
                );
            }
        }
    }

    #[test]
    fn vitamins_and_medicine_only_remove_active_cures_and_preserve_the_bottle() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for kind in [VITAMINS, MEDICINE] {
            let (mut host, player, stack) = Consumer::holding(kind);
            if kind == VITAMINS {
                host.health = 9.0;
                assert!(medical::use_supply(&mut host, player, Hand::Off, &stack));
                assert_eq!((host.count(), host.health), (1, 17.0));
            } else {
                host.health = 19.0;
                let bottle = Kind::Vanilla("minecraft:glass_bottle")
                    .stack(&host, 1)
                    .unwrap();
                let mut result = Some(bottle.clone());
                let event = LivingEntityUseItemFinishEvent {
                    stack: &stack,
                    hand: Hand::Off,
                    entity: None,
                    duration: 0,
                    result: &mut result,
                };
                medical::finish(&mut host, &event);
                assert_eq!(result, Some(bottle));
                assert_eq!(host.health, 20.0);
            }
            assert_eq!(host.fire, 0);
            assert_eq!(host.removed, [effect_key(6), effect_key(12)]);
            assert!(host.added.is_empty());
        }
    }

    #[test]
    fn magic_sugar_only_spends_the_clicked_stack_after_validating_target_and_speed() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let (mut host, player, stack) = Consumer::holding(MAGIC_SUGAR);
        assert!(use_sugar(
            &mut host,
            player,
            Hand::Off,
            &stack,
            Some([1, 64, 1])
        ));
        assert_eq!(host.count(), 2);
        host.effects_available = false;
        assert!(use_sugar(&mut host, player, Hand::Off, &stack, None));
        assert_eq!(host.count(), 2);
        host.effects_available = true;
        assert!(use_sugar(&mut host, player, Hand::Main, &stack, None));
        assert!(host.sounds.is_empty() && host.added.is_empty());
        for (mode, count) in [(GameMode::Creative, 2), (GameMode::Adventure, 1)] {
            host.mode = mode;
            assert!(use_sugar(&mut host, player, Hand::Off, &stack, None));
            assert_eq!(host.count(), count);
            assert_eq!(
                host.added.pop(),
                Some(ActiveEffect::new(effect_key(1), 600, 3, true, true, true))
            );
            assert_eq!(
                host.sounds.pop().as_deref(),
                Some("minecraft:entity.generic.eat")
            );
        }
    }

    #[test]
    fn first_aid_spends_one_for_ambient_instant_health_and_only_wraps_extinguish() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for (kind, amplifier, fire) in [(RAG, 0, 0), (BANDAGE, 1, 0), (SPLINT, 0, 10)] {
            let (mut host, player, stack) = Consumer::holding(kind);
            host.effects_available = false;
            assert!(medical::use_supply(&mut host, player, Hand::Off, &stack));
            assert_eq!((host.count(), host.fire), (2, 10));
            assert!(host.added.is_empty() && host.sounds.is_empty());
            host.effects_available = true;
            assert!(medical::use_supply(&mut host, player, Hand::Off, &stack));
            assert_eq!((host.count(), host.fire), (1, fire));
            assert_eq!(
                host.added,
                [ActiveEffect::new(
                    effect_key(2),
                    1,
                    amplifier,
                    true,
                    true,
                    true
                )]
            );
        }
    }

    #[test]
    fn diet_cookie_replaces_levitation_and_jerky_cures_hunger_on_the_next_tick() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let snacks = Snacks::default();
        for kind in [DIET_COOKIE, MONSTER_JERKY] {
            let (mut host, _, stack) = Consumer::holding(kind);
            let leftover = kind.stack(&host, 1);
            let mut result = leftover.clone();
            let event = LivingEntityUseItemFinishEvent {
                stack: &stack,
                hand: Hand::Off,
                entity: None,
                duration: 0,
                result: &mut result,
            };
            snacks.finish(
                &crate::guide::Guide::default(),
                &mut host,
                &event,
                &Rolls::default(),
            );
            assert_eq!(result, leftover);
            if kind == DIET_COOKIE {
                assert_eq!(host.removed, [effect_key(3)]);
                assert_eq!(
                    host.added,
                    [ActiveEffect::new(effect_key(3), 60, 1, true, true, true)]
                );
            } else {
                assert!(host.removed.is_empty() && host.added.is_empty());
                let due = ScheduledTaskEvent {
                    id: TaskId(12),
                    owner: "slimefun",
                    token: 0,
                };
                snacks.due(&mut host, &due);
                snacks.due(&mut host, &due);
                assert_eq!(host.removed, [effect_key(4)]);
                assert_eq!(
                    host.added,
                    [ActiveEffect::new(effect_key(5), 5, 0, true, true, true)]
                );
            }
        }
    }

    #[test]
    fn exact_paper_snack_recipes_keep_their_preexisting_prerequisites_and_research() {
        let expected = [
            (
                FORTUNE_COOKIE,
                "fortune_cookie",
                1,
                ["minecraft:cookie", "minecraft:paper", ""],
            ),
            (
                MAGIC_SUGAR,
                "magic_sugar",
                4,
                [
                    "minecraft:sugar",
                    "minecraft:redstone",
                    "minecraft:glowstone_dust",
                ],
            ),
            (
                MONSTER_JERKY,
                "monster_jerky",
                5,
                ["SALT", "minecraft:rotten_flesh", ""],
            ),
            (
                DIET_COOKIE,
                "diet_cookie",
                3,
                ["minecraft:cookie", "ELYTRA_SCALE", ""],
            ),
        ];
        for (recipe, (kind, id, cost, expected)) in
            CRAFTING.iter().chain([&DIET_RECIPE]).zip(expected)
        {
            assert_eq!((recipe.output.kind, recipe.output.count), (kind, 1));
            assert_eq!((recipe.research.id, recipe.research.cost), (id, cost));
            assert_eq!(
                recipe.inputs[..3]
                    .iter()
                    .map(|input| input.map_or("", Kind::id))
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(recipe.inputs[3..].iter().all(Option::is_none));
        }
    }

    #[test]
    fn the_edible_items_keep_vanilla_nutrition_and_leave_no_custom_remainder() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:cookie",
                    "minecraft:rotten_flesh",
                    "minecraft:sugar",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        for (item, required) in [
            (FORTUNE_COOKIE, &FORTUNE),
            (DIET_COOKIE, &DIET),
            (MONSTER_JERKY, &JERKY),
        ] {
            let stack = item.stack(&host, 1).unwrap();
            assert_eq!(
                food(&host, &stack).map(|(_, research)| research.id),
                Some(required.id)
            );
            for component in [
                "minecraft:consumable",
                "minecraft:food",
                "minecraft:use_remainder",
            ] {
                let components = stack.components().unwrap().as_nbt();
                assert!(!components.contains_key(&component.into()));
                assert!(!components.contains_key(&format!("!{component}").as_str().into()));
            }
        }
        assert!(food(&host, &MAGIC_SUGAR.stack(&host, 1).unwrap()).is_none());
        assert!(food(&host, &ROTTEN_FLESH.stack(&host, 1).unwrap()).is_none());
    }

    #[test]
    fn sugar_skips_paper_altar_carriers_and_cookies_use_the_shipped_fortune_catalog() {
        assert!(sugar_exempt("minecraft:dispenser"));
        assert!(sugar_exempt("minecraft:enchanting_table"));
        assert!(!sugar_exempt("minecraft:dropper"));
        assert!(!sugar_exempt("minecraft:crafting_table"));
        let fortunes = crate::guide::Language::ENGLISH.fortunes();
        assert_eq!(fortunes.len(), 14);
        assert!(
            fortunes
                .iter()
                .all(|line| line.as_str().is_some_and(|s| !s.is_empty()))
        );
        assert_eq!(
            fortunes[0],
            "&7Help me, I am trapped in a Fortune Cookie Factory!"
        );
    }
}
