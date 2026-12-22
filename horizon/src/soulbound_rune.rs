// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    Compound, ExplosionCalculator, ExplosionInteraction, ExplosionSettings, Host, HostTransaction,
    ItemEntityRef, ItemStack, ItemTossEvent, LevelRef, PlayerRef, RandomSource, ScheduledTaskEvent,
    ServerHost, SoundSource, Tag, TaskId,
};

use crate::{
    availability,
    enchantment_rune::{self, ANCIENT_RUNE_ENCHANTMENT},
    guide::Guide,
    items::{Kind, item, item_id, text},
    network_runtime::unwrap_list_item,
    random::Rolls,
    recipes::Research,
};

item!(
    ANCIENT_RUNE_SOULBOUND,
    "firework_star",
    "Ancient Rune [Soulbound]",
    "gray",
    None,
    None
);
pub(crate) const RESEARCH: Research = Research {
    id: "soulbound_rune",
    name: "Soulbound Rune",
    cost: 60,
};

const MARKER: &str = "slimefun:soulbound";
const RANGE: f64 = 1.5;
const FAILED: &str = "soulbound-rune.fail";
const SUCCEEDED: &str = "soulbound-rune.success";

#[derive(Default)]
pub(crate) struct Rituals {
    queue: Mutex<Queue>,
    rolls: Rolls,
}

#[derive(Default)]
struct Queue {
    pending: BTreeMap<TaskId, Ritual>,
    ready: Vec<Ritual>,
}

struct Ritual {
    level: LevelRef,
    player: u128,
    rune: ItemEntityRef,
    kind: Rune,
    stage: Stage,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Rune {
    Soulbound,
    Enchantment,
}

impl Rune {
    // SlimefunItem.isItem checks the saved item ID, including on custom
    // carriers. Use the same identity at toss, target search and commit.
    fn from_stack(stack: &ItemStack) -> Option<Self> {
        let id = item_id(stack)?;
        [Self::Soulbound, Self::Enchantment]
            .into_iter()
            .find(|rune| rune.kind().id() == id)
    }

    fn for_toss(
        _host: &dyn Host,
        stack: &ItemStack,
        denial: impl FnOnce(&str) -> Option<availability::Denied>,
    ) -> Result<Option<Self>, availability::Denied> {
        let rune = Self::from_stack(stack);
        match rune.and_then(|kind| denial(kind.kind().id())) {
            Some(denied) => Err(denied),
            None => Ok(rune),
        }
    }

    fn kind(self) -> Kind {
        match self {
            Self::Soulbound => ANCIENT_RUNE_SOULBOUND,
            Self::Enchantment => ANCIENT_RUNE_ENCHANTMENT,
        }
    }

    // Both Paper drop handlers call canUse once, before scheduling the search.
    // A rejected toss is still an ordinary dropped item, never a pending ritual.
    fn authorize_toss(
        host: &mut dyn ServerHost,
        owner: u128,
        stack: &ItemStack,
        guide: &Guide,
    ) -> Option<(Self, PlayerRef)> {
        let result = Self::for_toss(host, stack, |id| {
            availability::use_denial(host.dimension(), id)
        });
        let kind = match result {
            Ok(Some(kind)) => kind,
            Ok(None) => return None,
            Err(denied) => {
                if let Some(player) = host.player(owner) {
                    guide.tell_use_message(host, player, denied.message_key());
                }
                return None;
            }
        };
        let player = host.player(owner)?;
        let id = kind.kind().id();
        if guide.refuses_item_permission(host, player, id)
            || guide.refuses_item_research(host, player, id)
        {
            return None;
        }
        Some((kind, player))
    }

    fn accepts(
        self,
        host: &dyn Host,
        stack: &ItemStack,
        pickup_delay: impl FnOnce() -> Option<i32>,
    ) -> bool {
        if Self::from_stack(stack) == Some(self) {
            return false;
        }
        match self {
            Self::Soulbound => {
                pickup_delay().is_some_and(|delay| delay <= 0)
                    && !bound_when(host, stack, availability::globally_enabled)
            }
            Self::Enchantment => true,
        }
    }
}

enum Stage {
    Search,
    Bind {
        origin: [f64; 3],
        target: ItemEntityRef,
        original: ItemStack,
        result: Option<ItemStack>,
    },
}

impl Stage {
    fn delay(&self) -> u32 {
        match self {
            Self::Search => 20,
            Self::Bind { .. } => 10,
        }
    }
}

impl Rituals {
    pub(crate) fn tossed(&self, host: &mut dyn ServerHost, event: &ItemTossEvent, guide: &Guide) {
        let Some(stack) = event.item.stack(host) else {
            return;
        };
        let Some((kind, player)) = Rune::authorize_toss(host, event.player, &stack, guide) else {
            return;
        };
        let Some(level) = player.entity().level(host) else {
            return;
        };
        self.schedule(
            host,
            Ritual {
                level,
                player: event.player,
                rune: event.item,
                kind,
                stage: Stage::Search,
            },
        );
    }

    fn schedule(&self, host: &mut dyn ServerHost, ritual: Ritual) {
        if let Ok(id) = host.schedule_task(ritual.stage.delay(), 0) {
            self.queue.lock().unwrap().pending.insert(id, ritual);
        }
    }

    pub(crate) fn due(
        &self,
        host: &mut dyn ServerHost,
        event: &ScheduledTaskEvent<'_>,
        guide: &Guide,
    ) {
        if event.owner != "slimefun" {
            return;
        }
        let ritual = self.queue.lock().unwrap().pending.remove(&event.id);
        if let Some(ritual) = ritual {
            if ritual.level.in_place(host) {
                self.advance(host, ritual, guide);
            } else {
                self.queue.lock().unwrap().ready.push(ritual);
            }
        }
    }

    pub(crate) fn tick(&self, host: &mut dyn ServerHost, level: LevelRef, guide: &Guide) {
        let ready: Vec<_> = self
            .queue
            .lock()
            .unwrap()
            .ready
            .extract_if(.., |ritual| ritual.level == level)
            .collect();
        for ritual in ready {
            self.advance(host, ritual, guide);
        }
    }

    fn advance(&self, host: &mut dyn ServerHost, ritual: Ritual, guide: &Guide) {
        if let Some(ritual) = ritual.advance(host, &self.rolls, guide) {
            self.schedule(host, ritual);
        }
    }

    pub(crate) fn unload(&self, host: &mut dyn ServerHost, dimension: &str) {
        let cancelled = {
            let mut queue = self.queue.lock().unwrap();
            let still_open =
                |ritual: &Ritual| ritual.level.dimension().id(host).as_deref() != Some(dimension);
            queue.ready.retain(still_open);
            queue
                .pending
                .extract_if(.., |_, ritual| !still_open(ritual))
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        for id in cancelled {
            host.cancel_task(id);
        }
    }

    pub(crate) fn clear(&self) {
        *self.queue.lock().unwrap() = Queue::default();
        self.rolls.clear();
    }
}

impl Ritual {
    fn advance(mut self, host: &mut dyn ServerHost, rolls: &Rolls, guide: &Guide) -> Option<Self> {
        match self.stage {
            Stage::Search => {
                if !self.live_rune(host) {
                    return None;
                }
                let origin = self.rune.entity().position(host)?;
                let (target, original) = nearby_item(host, self.level, origin, self.kind)?;
                let output = match self.kind {
                    Rune::Soulbound => (original.count() == 1).then_some(None).ok_or(FAILED),
                    Rune::Enchantment => {
                        enchantment_rune::apply(host, self.level, &original, rolls)
                            .map(Some)
                            .map_err(enchantment_rune::Failure::message_key)
                    }
                };
                let result = match output {
                    Ok(output) => output,
                    Err(message) => {
                        tell(host, self.player, guide, message);
                        return None;
                    }
                };
                self.level.strike_lightning(host, origin, true);
                self.stage = Stage::Bind {
                    origin,
                    target,
                    original,
                    result,
                };
                Some(self)
            }
            Stage::Bind {
                origin,
                target,
                ref original,
                ref result,
            } => {
                let soulbound;
                let output = match result {
                    Some(chosen) => Some(chosen),
                    None => {
                        soulbound = mark(original);
                        soulbound.as_ref()
                    }
                };
                if output.is_some_and(|output| {
                    self.replace_items(host, origin, target, original, output)
                }) {
                    let message = match self.kind {
                        Rune::Soulbound => {
                            self.soulbound_fx(host, origin);
                            SUCCEEDED
                        }
                        Rune::Enchantment => {
                            enchantment_rune::finish_fx(host, self.level, origin);
                            enchantment_rune::SUCCESS
                        }
                    };
                    tell(host, self.player, guide, message);
                } else if self.kind == Rune::Soulbound {
                    tell(host, self.player, guide, FAILED);
                }
                None
            }
        }
    }

    fn live_rune(&self, host: &dyn Host) -> bool {
        self.rune.entity().level(host) == Some(self.level)
            && self
                .rune
                .stack(host)
                .is_some_and(|stack| Rune::from_stack(&stack) == Some(self.kind))
    }

    fn has_inputs(&self, host: &dyn Host, target: ItemEntityRef, original: &ItemStack) -> bool {
        self.live_rune(host)
            && target.entity().level(host) == Some(self.level)
            && target.stack(host).as_ref() == Some(original)
    }

    fn replace_items(
        &self,
        host: &mut dyn ServerHost,
        origin: [f64; 3],
        target: ItemEntityRef,
        original: &ItemStack,
        output: &ItemStack,
    ) -> bool {
        if !self.has_inputs(host, target, original) {
            return false;
        }
        let Some([x, y, z]) = self.level.with_random(host, |random| {
            let mut at = origin.map(|axis| axis + (random.next_double() * 0.5 - 0.25));
            at[1] -= 0.125; // Bukkit dropItemNaturally subtracts half the dropped item's height.
            at
        }) else {
            return false;
        };

        // Do not consume either input until the replacement has actually passed the join hooks.
        let Ok(Some(spawned)) = self.level.spawn_item(host, x, y, z, output.clone(), 10) else {
            return false;
        };
        let removed: Result<(), ()> = host.transaction(|host, _| {
            if !self.has_inputs(host, target, original)
                || host
                    .item_entity(spawned)
                    .and_then(|item| item.stack(host))
                    .as_ref()
                    != Some(output)
                || !target.entity().discard(host)
                || !self.rune.entity().discard(host)
            {
                return Err(());
            }
            Ok(())
        });
        if removed.is_err() {
            spawned.discard(host);
            return false;
        }
        true
    }

    fn soulbound_fx(&self, host: &mut dyn ServerHost, origin: [f64; 3]) {
        let _ = self.level.explode(
            host,
            None,
            origin,
            0.0,
            false,
            ExplosionInteraction::None,
            ExplosionSettings {
                calculator: Some(ExplosionCalculator {
                    damages_entities: false,
                    knockback_multiplier: Some(0.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        self.level.play_sound(
            host,
            "minecraft:entity.generic.explode",
            origin,
            SoundSource::Players,
            0.3,
            1.0,
        );
    }
}

fn nearby_item(
    host: &dyn Host,
    level: LevelRef,
    at: [f64; 3],
    rune: Rune,
) -> Option<(ItemEntityRef, ItemStack)> {
    level
        .entities_in(
            host,
            at.map(|axis| axis - RANGE),
            at.map(|axis| axis + RANGE),
        )?
        .into_iter()
        .filter_map(|entity| host.item_entity(entity))
        .find_map(|item| {
            let stack = item.stack(host)?;
            rune.accepts(host, &stack, || item.pickup_delay(host))
                .then_some((item, stack))
        })
}

fn tell(host: &mut dyn ServerHost, player: u128, guide: &Guide, key: &str) {
    if let Some(player) = host.player(player) {
        let language = guide.player_language(host, player);
        let message = guide.prefixed_message(language.command_message(key));
        let _ = player.tell(host, message);
    }
}

pub(crate) fn is_bound(host: &dyn Host, stack: &ItemStack) -> bool {
    bound_when(host, stack, |id| {
        availability::use_denial(host.dimension(), id).is_none()
    })
}

/// AbstractCraftingTable uses the world-independent Soulbound check on both
/// stacks. A native Soulbound Backpack must not acquire a second rune flag.
pub(crate) fn carry_backpack_binding(
    host: &dyn Host,
    source: &ItemStack,
    output: &mut ItemStack,
) -> Result<(), &'static str> {
    if bound_when(host, source, availability::globally_enabled)
        && !bound_when(host, output, availability::globally_enabled)
    {
        *output = mark(output).ok_or("Could not preserve the Soulbound marker.")?;
    }
    Ok(())
}

// SlimefunUtils.isSoulbound(item, world) checks the rune's flag first,
// then native Soulbound items, and finally legacy lore on other items.
// The drop ritual calls the overload without a world. Death uses the
// actual world's restrictions, not the dead player's permission or research.
fn bound_when(host: &dyn Host, stack: &ItemStack, enabled: impl Fn(&str) -> bool) -> bool {
    let Some(components) = stack.components().map(|components| components.as_nbt()) else {
        return false;
    };
    if has_flag(components) && enabled(ANCIENT_RUNE_SOULBOUND.id()) {
        return true;
    }
    if let Some(id) = item_id(stack)
        && (crate::soulbound_gear::keeps_on_death(&id)
            || (id == "BOUND_BACKPACK" && crate::backpacks::keep_on_death(host, stack)))
    {
        return enabled(&id);
    }
    has_lore(components)
}

fn has_flag(components: &Compound) -> bool {
    matches!(
        components
            .get(&"minecraft:custom_data".into())
            .and_then(|custom| custom.get("PublicBukkitValues"))
            .and_then(|values| values.get(MARKER)),
        Some(Tag::Byte(_))
    )
}

fn has_lore(components: &Compound) -> bool {
    let Some(Tag::List(lines)) = components.get(&"minecraft:lore".into()) else {
        return false;
    };
    lines
        .iter()
        .any(|line| is_soulbound_lore(unwrap_list_item(line)))
}

pub(crate) fn is_soulbound_lore(line: &Tag) -> bool {
    match line {
        Tag::String(value) => value.to_string_lossy() == "§7Soulbound",
        Tag::Compound(fields) => {
            let mut literal = String::new();
            gray_literal(fields, false, &mut literal, 0) && literal == "Soulbound"
        }
        _ => false,
    }
}

fn gray_literal(fields: &Compound, mut gray: bool, literal: &mut String, depth: u8) -> bool {
    if depth > 8
        || [
            "italic",
            "bold",
            "underlined",
            "strikethrough",
            "obfuscated",
        ]
        .into_iter()
        .any(|key| matches!(fields.get(&key.into()), Some(Tag::Byte(flag)) if *flag != 0))
    {
        return false;
    }
    if let Some(color) = fields.get(&"color".into()) {
        gray = matches!(color, Tag::String(color) if matches!(color.to_string_lossy().as_str(), "gray" | "#aaaaaa"));
    }
    let Some(Tag::String(body)) = fields.get(&"text".into()) else {
        return false;
    };
    let body = body.to_string_lossy();
    if !body.is_empty() && !gray {
        return false;
    }
    literal.push_str(&body);
    match fields.get(&"extra".into()) {
        None => true,
        Some(Tag::List(children)) => children.iter().all(|child| match unwrap_list_item(child) {
            Tag::Compound(fields) => gray_literal(fields, gray, literal, depth + 1),
            Tag::String(body) if gray => {
                literal.push_str(&body.to_string_lossy());
                true
            }
            _ => false,
        }),
        _ => false,
    }
}

fn mark(stack: &ItemStack) -> Option<ItemStack> {
    let patch = stack.components().map(|components| components.as_nbt());
    if stack.count() != 1 || patch.is_some_and(|data| has_flag(data) || has_lore(data)) {
        return None;
    }
    let mut lore = match patch.and_then(|patch| patch.get(&"minecraft:lore".into())) {
        Some(Tag::List(lines)) => lines.clone(),
        None => Vec::new(),
        Some(_) => return None,
    };
    let mut custom = match patch.and_then(|patch| patch.get(&"minecraft:custom_data".into())) {
        Some(Tag::Compound(data)) => data.clone(),
        None => Compound::new(),
        Some(_) => return None,
    };
    let Tag::Compound(values) = custom
        .entry("PublicBukkitValues".into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return None;
    };
    values.insert(MARKER.into(), Tag::Byte(1));
    lore.push(text("Soulbound", "gray", false));
    let mut result = stack.clone();
    result
        .apply_components(&Compound::from([
            ("minecraft:custom_data".into(), Tag::Compound(custom)),
            ("minecraft:lore".into(), Tag::List(lore)),
        ]))
        .ok()?;
    Some(result)
}

pub(crate) fn lore() -> Tag {
    let highlighted = |first: &str, first_color: &str, rest: Vec<Tag>| {
        Tag::compound([
            ("text", Tag::String(first.into())),
            ("color", Tag::String(first_color.into())),
            ("italic", Tag::Byte(0)),
            ("extra", Tag::List(rest)),
        ])
    };
    Tag::List(vec![
        text("Drop this rune onto a dropped item to", "yellow", false),
        highlighted(
            "bind ",
            "dark_purple",
            vec![text("that item to your soul.", "yellow", false)],
        ),
        Tag::String(" ".into()),
        text("It is advised that you only use this rune", "yellow", false),
        highlighted(
            "on ",
            "yellow",
            vec![
                text("important ", "gold", false),
                text("items.", "yellow", false),
            ],
        ),
        Tag::String(" ".into()),
        text(
            "Items bound to your soul won't drop on death.",
            "yellow",
            false,
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, prelude::ItemsHost, testing::FakeHost};

    fn plain_item(host: &mut FakeHost) -> ItemStack {
        let id = Identifier::parse("minecraft:diamond_pickaxe").unwrap();
        host.registries.resolve_items([id.clone()]).unwrap();
        ItemStack::new(host.item_key(&id).unwrap(), 1).unwrap()
    }

    #[test]
    fn binding_a_vanilla_item_preserves_damage_enchantments_lore_and_other_pdc() {
        let mut host = FakeHost::new();
        let mut item = plain_item(&mut host);
        assert!(!is_bound(&host, &item));
        let old = text("My original lore", "red", false);
        let other = Tag::Int(42);
        item.set_damage(27);
        item.apply_components(&Compound::from([
            (
                "minecraft:custom_name".into(),
                text("Precious Pickaxe", "aqua", false),
            ),
            (
                "minecraft:custom_data".into(),
                Tag::compound([
                    ("my_other_value", Tag::Byte(9)),
                    (
                        "PublicBukkitValues",
                        Tag::compound([("another:marker", other.clone())]),
                    ),
                ]),
            ),
            ("minecraft:lore".into(), Tag::List(vec![old.clone()])),
            (
                "minecraft:enchantments".into(),
                Tag::compound([("minecraft:mending", Tag::Int(1))]),
            ),
        ]))
        .unwrap();
        let bound = mark(&item).unwrap();
        assert_eq!(bound.item(), item.item());
        assert_eq!(bound.damage(), item.damage());
        assert_eq!(bound.count(), item.count());
        assert!(bound_when(&host, &bound, availability::globally_enabled));
        let before = item.components().unwrap().as_nbt();
        let after = bound.components().unwrap().as_nbt();
        for field in ["minecraft:custom_name", "minecraft:enchantments"] {
            assert_eq!(before.get(&field.into()), after.get(&field.into()));
        }
        assert_eq!(
            after.get(&"minecraft:lore".into()),
            Some(&Tag::List(vec![old, text("Soulbound", "gray", false)]))
        );
        let data = after.get(&"minecraft:custom_data".into()).unwrap();
        assert_eq!(data.get("my_other_value"), Some(&Tag::Byte(9)));
        let pdc = data.get("PublicBukkitValues").unwrap();
        assert_eq!(pdc.get("another:marker"), Some(&other));
        assert_eq!(pdc.get(MARKER), Some(&Tag::Byte(1)));
        assert!(!is_bound(&host, &item));
        assert!(mark(&bound).is_none());
    }

    #[test]
    fn historical_paper_recognizes_byte_flags_and_gray_lore_on_plain_items() {
        let mut host = FakeHost::new();
        let base = plain_item(&mut host);
        let with = |key: &str, value: Tag| {
            let mut item = base.clone();
            item.set_components(Compound::from([(key.into(), value)]))
                .unwrap();
            item
        };
        for (line, expected) in [
            (Tag::String("§7Soulbound".into()), true),
            (
                Tag::compound([("", Tag::String("§7Soulbound".into()))]),
                true,
            ),
            (
                Tag::compound([("", Tag::String("§cSoulbound".into()))]),
                false,
            ),
            (
                Tag::compound([
                    ("", Tag::String("§7Soulbound".into())),
                    ("other", Tag::Int(1)),
                ]),
                false,
            ),
            (
                Tag::compound([
                    ("text", Tag::String("Soul".into())),
                    ("color", Tag::String("gray".into())),
                    (
                        "extra",
                        Tag::List(vec![Tag::compound([("", Tag::String("bound".into()))])]),
                    ),
                ]),
                true,
            ),
            (Tag::String("Soulbound".into()), false),
            (text("Soulbound", "red", false), false),
            (
                Tag::compound([
                    ("text", Tag::String("".into())),
                    ("extra", Tag::List(vec![text("Soulbound", "gray", false)])),
                ]),
                true,
            ),
        ] {
            assert_eq!(
                is_bound(&host, &with("minecraft:lore", Tag::List(vec![line]))),
                expected
            );
        }
        let custom_data =
            |tag| Tag::compound([("PublicBukkitValues", Tag::compound([(MARKER, tag)]))]);
        assert!(bound_when(
            &host,
            &with("minecraft:custom_data", custom_data(Tag::Byte(0))),
            availability::globally_enabled
        ));
        assert!(!is_bound(
            &host,
            &with("minecraft:custom_data", custom_data(Tag::Int(1)))
        ));
    }

    #[test]
    fn only_soulbound_waits_for_the_signed_pickup_delay_and_skips_bound_targets() {
        let mut host = FakeHost::new();
        let item = plain_item(&mut host);
        let bound = mark(&item).unwrap();
        for delay in [None, Some(-1), Some(0), Some(1), Some(32767)] {
            assert_eq!(
                Rune::Soulbound.accepts(&host, &item, || delay),
                matches!(delay, Some(-1 | 0))
            );
            assert!(!Rune::Soulbound.accepts(&host, &bound, || delay));
        }
        assert!(Rune::Enchantment.accepts(&host, &bound, || panic!("no pickup check")));
    }

    #[test]
    fn netherite_smithing_preserves_native_soulbinding_in_death_slots_and_rune_search() {
        use crate::{item_permissions::tests::World, soulbound_gear::*};
        use mod_api::{Flow, Hooks, PlayerKeepDeathItemEvent, PlayerRecipeResultEvent};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let upgrades = [
            (SOULBOUND_SWORD, "minecraft:netherite_sword", 0),
            (SOULBOUND_PICKAXE, "minecraft:netherite_pickaxe", 40),
            (SOULBOUND_AXE, "minecraft:netherite_axe", 8),
            (SOULBOUND_SHOVEL, "minecraft:netherite_shovel", 9),
            (SOULBOUND_HOE, "minecraft:netherite_hoe", 35),
            (SOULBOUND_BOOTS, "minecraft:netherite_boots", 36),
            (SOULBOUND_LEGGINGS, "minecraft:netherite_leggings", 37),
            (SOULBOUND_CHESTPLATE, "minecraft:netherite_chestplate", 38),
            (SOULBOUND_HELMET, "minecraft:netherite_helmet", 39),
        ];
        let template = Kind::Vanilla("minecraft:netherite_upgrade_smithing_template");
        let ingot = Kind::Vanilla("minecraft:netherite_ingot");
        let slots: Vec<_> = upgrades
            .iter()
            .flat_map(|&(base, result, _)| [base, Kind::Vanilla(result)])
            .chain([template, ingot])
            .enumerate()
            .map(|(i, kind)| (i as i32, kind))
            .collect();
        let plugin = crate::Slimefun::default();
        let host = World::carrying(&plugin.guide.item_permissions, &slots, vec![]);
        for (base, result, slot) in upgrades {
            let mut diamond = base.stack(&host, 1).unwrap();
            diamond.set_damage(53);
            let mut netherite = Kind::Vanilla(result).stack(&host, 1).unwrap();
            assert!(!is_bound(&host, &netherite));
            netherite
                .apply_components(diamond.components().unwrap().as_nbt())
                .unwrap();
            netherite.set_damage(diamond.damage());
            let inputs = [
                template.stack(&host, 1),
                Some(diamond),
                ingot.stack(&host, 1),
            ];
            assert!(matches!(
                plugin.player_recipe_result(
                    &host,
                    &mut PlayerRecipeResultEvent {
                        player: Some(11),
                        menu: "minecraft:smithing",
                        inputs: &inputs,
                        result: &netherite,
                        cancelled: false,
                    }
                ),
                Flow::Continue
            ));
            assert!(
                matches!(
                    plugin.player_keep_death_item(
                        &host,
                        &mut PlayerKeepDeathItemEvent {
                            player: 11,
                            slot,
                            stack: &netherite,
                            cancelled: false,
                        }
                    ),
                    Flow::Cancel
                ),
                "lost {result} from slot {slot}"
            );
            assert!(!Rune::Soulbound.accepts(&host, &netherite, || Some(0)));
            assert!(!bound_when(&host, &netherite, |id| id != base.id()));
            assert!(bound_when(&host, &netherite, |id| id == base.id()));
        }
    }

    #[test]
    fn upgraded_native_gear_cannot_bypass_a_disabled_world_with_old_soulbound_lore() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:netherite_pickaxe").unwrap()])
            .unwrap();
        let mut stack = Kind::Vanilla("minecraft:netherite_pickaxe")
            .stack(&host, 1)
            .unwrap();
        stack
            .apply_components(&Compound::from([
                (
                    "minecraft:custom_data".into(),
                    crate::items::paper_item_data("SOULBOUND_PICKAXE"),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![text("Soulbound", "gray", false)]),
                ),
            ]))
            .unwrap();
        assert!(!bound_when(&host, &stack, |id| id != "SOULBOUND_PICKAXE"));
        assert!(bound_when(&host, &stack, |id| id == "SOULBOUND_PICKAXE"));
    }

    #[test]
    fn a_custom_rune_carrier_uses_its_paper_id_for_permissions_and_cannot_bind_itself() {
        let mut host = FakeHost::new();
        let plain = plain_item(&mut host);
        for rune in [Rune::Soulbound, Rune::Enchantment] {
            let mut stack = plain.clone();
            stack
                .apply_components(&Compound::from([(
                    "minecraft:custom_data".into(),
                    crate::items::paper_item_data(rune.kind().id()),
                )]))
                .unwrap();
            assert!(matches!(
                Rune::for_toss(&host, &stack, |id| {
                    assert_eq!(id, rune.kind().id());
                    Some(availability::Denied::World)
                }),
                Err(availability::Denied::World)
            ));
            assert!(
                matches!(Rune::for_toss(&host, &stack, |_| None), Ok(Some(actual)) if actual == rune)
            );
            assert!(!rune.accepts(&host, &stack, || Some(0)));
            assert!(rune.accepts(&host, &plain, || Some(0)));
        }
    }

    #[test]
    fn death_checks_the_rune_and_native_items_separately_before_legacy_lore() {
        use crate::soulbound_gear::SOULBOUND_PICKAXE;
        let bag = crate::backpacks::MAGIC_CRAFTING
            .iter()
            .find(|recipe| recipe.output.kind.id() == "BOUND_BACKPACK")
            .unwrap()
            .output
            .kind;
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [SOULBOUND_PICKAXE, bag].map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let flag = Compound::from([(
            "minecraft:custom_data".into(),
            Tag::compound([(
                "PublicBukkitValues",
                Tag::compound([(MARKER, Tag::Byte(0))]),
            )]),
        )]);
        let lore = Compound::from([(
            "minecraft:lore".into(),
            Tag::List(vec![Tag::String("§7Soulbound".into())]),
        )]);
        let mut ordinary = Kind::Vanilla("minecraft:diamond_pickaxe")
            .stack(&host, 1)
            .unwrap();
        ordinary.apply_components(&flag).unwrap();
        let no_rune = |id: &str| id != ANCIENT_RUNE_SOULBOUND.id();
        assert!(!bound_when(&host, &ordinary, no_rune));
        assert!(bound_when(&host, &ordinary, availability::globally_enabled));
        ordinary.apply_components(&lore).unwrap();
        assert!(bound_when(&host, &ordinary, no_rune));
        for kind in [SOULBOUND_PICKAXE, bag] {
            let mut native = kind.stack(&host, 1).unwrap();
            native.apply_components(&lore).unwrap();
            assert!(bound_when(&host, &native, no_rune));
            assert!(!bound_when(&host, &native, |id| id != kind.id()));
            let marked = mark(&kind.stack(&host, 1).unwrap()).unwrap();
            assert!(bound_when(&host, &marked, |id| id == ANCIENT_RUNE_SOULBOUND.id()));
            assert!(!bound_when(&host, &marked, |_| false));
        }
    }

    #[test]
    fn a_native_backpack_upgrade_obeys_its_own_world_rule_when_the_rune_is_enabled() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let make = |id| {
            crate::backpacks::MAGIC_CRAFTING
                .iter()
                .find(|recipe| recipe.output.kind.id() == id)
                .unwrap()
                .output
                .kind
                .stack(&host, 1)
                .unwrap()
        };
        let original = make("BOUND_BACKPACK");
        let mut native = original.clone();
        let source = mark(&crate::backpacks::WOVEN_BACKPACK.stack(&host, 1).unwrap()).unwrap();
        carry_backpack_binding(&host, &source, &mut native).unwrap();
        assert_eq!(native, original);
        assert!(bound_when(&host, &native, |id| id == "BOUND_BACKPACK"));
        assert!(!bound_when(&host, &native, |id| id == ANCIENT_RUNE_SOULBOUND.id()));
    }

    #[test]
    fn both_runes_require_permission_at_toss_and_keep_the_twenty_then_ten_tick_ritual() {
        use crate::item_permissions::tests::World;
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        let restricted: toml::Table = r#"
            [item-permissions.ANCIENT_RUNE_SOULBOUND]
            permission = "test.soulbound"
            [item-permissions.ANCIENT_RUNE_ENCHANTMENT]
            permission = "test.enchantment"
        "#
        .parse()
        .unwrap();
        guide.item_permissions.configure(&restricted);
        let mut host = World::carrying(
            &guide.item_permissions,
            &[(0, ANCIENT_RUNE_SOULBOUND), (1, ANCIENT_RUNE_ENCHANTMENT)],
            vec!["soulbound_rune", "enchantment_rune"],
        );
        for rune in [Rune::Soulbound, Rune::Enchantment] {
            let stack = rune.kind().stack(&host, 3).unwrap();
            assert!(Rune::authorize_toss(&mut host, 11, &stack, &guide).is_none());
            guide.item_permissions.configure(&toml::Table::new());
            let (allowed, _) = Rune::authorize_toss(&mut host, 11, &stack, &guide).unwrap();
            assert!(allowed == rune);
            assert_eq!(Stage::Search.delay(), 20);
            guide.item_permissions.configure(&restricted);
            let binding = Stage::Bind {
                origin: [0.0; 3],
                target: ItemEntityRef::new(mod_api::EntityRef::new(mod_api::WorldEpoch::new(1), 2)),
                original: Kind::Vanilla("minecraft:firework_star")
                    .stack(&host, 1)
                    .unwrap(),
                result: None,
            };
            assert_eq!(binding.delay(), 10);
        }
    }

    #[test]
    fn both_tossed_runes_require_availability_for_their_own_paper_id() {
        let mut host = FakeHost::new();
        let carrier = Identifier::parse("minecraft:firework_star").unwrap();
        host.registries.resolve_items([carrier.clone()]).unwrap();
        for (rune, id) in [
            (Rune::Soulbound, "ANCIENT_RUNE_SOULBOUND"),
            (Rune::Enchantment, "ANCIENT_RUNE_ENCHANTMENT"),
        ] {
            let stack = rune.kind().stack(&host, 1).unwrap();
            for denied in [availability::Denied::Item, availability::Denied::World] {
                let result = Rune::for_toss(&host, &stack, |checked| {
                    assert_eq!(checked, id);
                    Some(denied)
                });
                assert!(matches!(result, Err(reason) if reason == denied));
            }
            assert!(
                matches!(Rune::for_toss(&host, &stack, |_| None), Ok(Some(kind)) if kind == rune)
            );
        }
        let vanilla = ItemStack::new(host.item_key(&carrier).unwrap(), 1).unwrap();
        assert!(matches!(
            Rune::for_toss(&host, &vanilla, |_| panic!(
                "vanilla item checked as a rune"
            )),
            Ok(None)
        ));
    }

    #[test]
    fn the_rune_uses_the_paper_altar_layout_and_research() {
        let recipe = crate::ancient_altar::CRAFTING
            .iter()
            .find(|recipe| recipe.output.kind == ANCIENT_RUNE_SOULBOUND)
            .unwrap();
        assert_eq!(recipe.research.id, "soulbound_rune");
        assert_eq!(recipe.research.cost, 60);
        assert_eq!(recipe.output.count, 1);
        assert_eq!(
            recipe.inputs.map(|input| input.unwrap().id()),
            [
                "MAGIC_LUMP_3",
                "ESSENCE_OF_AFTERLIFE",
                "MAGIC_LUMP_3",
                "ENDER_LUMP_3",
                "ANCIENT_RUNE_ENDER",
                "ENDER_LUMP_3",
                "MAGIC_LUMP_3",
                "ESSENCE_OF_AFTERLIFE",
                "MAGIC_LUMP_3",
            ]
        );
    }
}
