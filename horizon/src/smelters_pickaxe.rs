// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    BlockDropsEvent, BlockState, BreakBlockEvent, Compound, Flow, GameMode, Hand,
    Host, ItemDrop, ItemKey, ItemPlace, ItemStack, LevelRef,
    PlayerDestroyedBlockEvent, PlayerRef, ScheduledTaskEvent, ServerHost, SoundSource, Tag, TaskId,
    Text,
};

use crate::{
    elemental_staves::LAVA_CRYSTAL,
    items::{FERROSILICON, item, item_id, text},
    network_runtime,
    ore_tools::{Wear, apply_wear, roll_wear, tool_slot},
    random::Rolls,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

item!(
    SMELTERS_PICKAXE,
    "diamond_pickaxe",
    "Smelter's Pickaxe",
    "gold",
    None,
    None
);

pub(crate) const RESEARCH: Research = Research {
    id: "smelters_pickaxe",
    name: "Smelters Pickaxe",
    cost: 17,
};

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        Some(LAVA_CRYSTAL),
        Some(LAVA_CRYSTAL),
        Some(LAVA_CRYSTAL),
        None,
        Some(FERROSILICON),
        None,
        None,
        Some(FERROSILICON),
        None,
    ],
    output: Stack {
        kind: SMELTERS_PICKAXE,
        count: 1,
    },
    research: &RESEARCH,
};

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    if id != SMELTERS_PICKAXE.id() {
        return;
    }
    let mut enchant = text("Auto-Smelting", "red", false);
    if let Tag::Compound(style) = &mut enchant {
        style.insert("bold".into(), Tag::Byte(1));
    }
    components.insert(
        "minecraft:lore".into(),
        Tag::List(vec![
            enchant,
            Tag::String("".into()),
            text("Works with Fortune", "dark_blue", false),
        ]),
    );
}

// Paper tags for Smelter's, Vein Mining and Seeker all include the three ore groups and ancient debris.
pub(crate) fn ore(id: &str) -> bool {
    let Some(id) = id.strip_prefix("minecraft:") else {
        return false;
    };
    match id {
        "nether_gold_ore" | "nether_quartz_ore" | "ancient_debris" => true,
        _ => matches!(
            id.strip_prefix("deepslate_").unwrap_or(id),
            "coal_ore"
                | "iron_ore"
                | "copper_ore"
                | "gold_ore"
                | "redstone_ore"
                | "emerald_ore"
                | "lapis_ore"
                | "diamond_ore"
        ),
    }
}

pub(crate) fn enchantment(_host: &dyn Host, tool: &ItemStack, enchantment: &str) -> u32 {
    // BlockListener uses ItemMeta, so only the tool's direct enchantments count.
    // Horizon accepts integral NBT levels 1..=255 and defaults bare IDs to minecraft.
    // Like horizon-items::read_levels, unwrap pre-1.21.5 stacks before the SDK read.
    let mut legacy;
    let tool = if let Some(patch) = tool.components().map(|data| data.as_nbt())
        && !patch.contains_key(&"!minecraft:enchantments".into())
        && let Some(Tag::Compound(levels)) = patch
            .get(&"minecraft:enchantments".into())
            .and_then(|value| value.get("levels"))
    {
        legacy = ItemStack::of(tool.item());
        let patch = Compound::from([(
            "minecraft:enchantments".into(),
            Tag::Compound(levels.clone()),
        )]);
        if legacy.set_components(patch).is_err() {
            return 0;
        }
        &legacy
    } else {
        tool
    };
    let bare = enchantment.strip_prefix("minecraft:");
    tool.enchantments()
        .into_iter()
        .find(|(id, _)| id == enchantment || Some(id.as_str()) == bare)
        .map_or(0, |(_, level)| level)
}

pub(crate) fn fortune_amount(
    fortune: u32,
    silk: bool,
    block: &str,
    mut draw: impl FnMut(u32) -> u32,
) -> u32 {
    if fortune == 0 || silk {
        return 1;
    }
    let rolls = draw(fortune.saturating_add(2)).saturating_sub(1).max(1) + 1;
    if block == "minecraft:lapis_ore" {
        (4 + draw(5)) * rolls
    } else {
        rolls
    }
}

fn furnace_output(
    host: &dyn Host,
    recipes: &[mod_api::Recipe],
    input: &ItemStack,
) -> Option<ItemKey> {
    let id = input.item().id(host);
    recipes.iter().find_map(|recipe| {
        let [ingredient] = recipe.ingredients.as_slice() else {
            return None;
        };
        // Paper's MaterialChoice compares materials, not the source stack's metadata.
        let matches = if ingredient.custom.is_none()
            && ingredient.children.is_none()
            && ingredient.rule.is_none()
        {
            ingredient.items.contains(&id)
        } else {
            ingredient.test(host, input)
        };
        if !matches {
            return None;
        }
        recipe.results.first().map(ItemStack::item)
    })
}

fn change_drop_type(source: &ItemStack, item: ItemKey, count: u32) -> Option<ItemStack> {
    let mut stack = ItemStack::new(item, count)?;
    if let Some(components) = source.components() {
        stack.apply_components(components.as_nbt()).ok()?;
    }
    if let Some(damage) = source.damage_component() {
        stack.set_damage(damage);
    }
    Some(stack)
}

fn prepare_drops(
    host: &dyn Host,
    inputs: &[ItemStack],
    amount: u32,
) -> Option<(Vec<ItemStack>, usize)> {
    let recipes = host.recipes_of_type("minecraft:smelting");
    let mut outputs = Vec::new();
    let mut flares = 0;
    for input in inputs {
        let smelted = furnace_output(host, &recipes, input);
        flares += usize::from(smelted.is_some());
        let item = smelted.unwrap_or_else(|| input.item());
        let limit = host.max_stack_size(item)?.max(1);
        let mut remaining = amount;
        while remaining > 0 {
            let count = remaining.min(limit);
            outputs.push(change_drop_type(input, item, count)?);
            remaining -= count;
        }
    }
    Some((outputs, flares))
}

type Address = (u128, String, [i32; 3]);

struct Prepared {
    state: BlockState,
    tool: ItemStack,
    drops: Vec<ItemStack>,
    flares: usize,
}

struct Ready {
    state: BlockState,
    drops: Vec<ItemStack>,
}

#[derive(Default)]
struct Pending {
    ready: BTreeMap<Address, Ready>,
    prepared: BTreeMap<Address, Prepared>,
}

#[derive(Default)]
pub(crate) struct SmeltersPickaxes {
    pending: Mutex<Pending>,
    worn_out: Mutex<BTreeMap<TaskId, (PlayerRef, ItemPlace, ItemStack)>>,
}

fn held_pickaxe(host: &mut dyn ServerHost, player: PlayerRef) -> Option<ItemStack> {
    let place = ItemPlace::PlayerHand {
        player: player.uuid(),
        hand: Hand::Main,
    };
    place
        .stack(host)
        .filter(|stack| SMELTERS_PICKAXE.matches_tool(host, stack))
}

impl SmeltersPickaxes {
    pub(crate) fn prepare(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        event: &BreakBlockEvent<'_>,
        rolls: &Rolls,
    ) -> Flow {
        let Some(tool) = held_pickaxe(host, player) else {
            return Flow::Continue;
        };
        let Some(dimension) = level.dimension().id(host) else {
            return Flow::Continue;
        };
        let address = (player.uuid(), dimension, event.pos);
        self.pending.lock().unwrap().prepared.remove(&address);
        if player.is_fake(host) == Some(true) {
            return Flow::Continue;
        }
        if !research::can_use(host, player, &RESEARCH) {
            let _ = player.tell(
                host,
                Text::literal("Unlock Smelters Pickaxe with /sf research smelters_pickaxe."),
            );
            return Flow::Cancel;
        }
        let block = event.state.block().id(host);
        if !ore(&block) || network_runtime::has_block_marker(host, level, event.pos) {
            return Flow::Continue;
        }
        let amount = fortune_amount(
            enchantment(host, &tool, "minecraft:fortune"),
            enchantment(host, &tool, "minecraft:silk_touch") > 0,
            &block,
            |bound| rolls.next(host, level, bound).unwrap_or(0),
        );
        let Some(raw) = level
            .block_drops(host, event.pos, Some(&tool), None)
            .ok()
            .flatten()
        else {
            return Flow::Continue;
        };
        let Some((drops, flares)) = prepare_drops(host, &raw, amount) else {
            return Flow::Continue;
        };
        self.pending.lock().unwrap().prepared.insert(
            address,
            Prepared {
                state: event.state,
                tool,
                drops,
                flares,
            },
        );
        Flow::Continue
    }

    pub(crate) fn destroyed(
        &self,
        host: &mut dyn ServerHost,
        event: &PlayerDestroyedBlockEvent,
        rolls: &Rolls,
        drop_block_creative: bool,
    ) {
        if self.pending.lock().unwrap().prepared.is_empty() {
            return;
        }
        let Some(player) = host.players().acting_player() else {
            return;
        };
        let Some(level) = player.entity().level(host) else {
            return;
        };
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        let address = (player.uuid(), dimension, event.pos);
        let plan = self.pending.lock().unwrap().prepared.remove(&address);
        let Some(plan) = plan.filter(|plan| {
            plan.state == event.state && held_pickaxe(host, player).as_ref() == Some(&plan.tool)
        }) else {
            return;
        };
        let creative = player.game_mode(host) == Some(GameMode::Creative);
        self.extra_wear(host, player, level, &plan.tool, creative, rolls);
        for _ in 0..plan.flares {
            let _ = level.level_event(host, 2004, event.pos, 1);
        }
        if (!creative || drop_block_creative) && !plan.drops.is_empty() {
            self.pending.lock().unwrap().ready.insert(
                address,
                Ready {
                    state: plan.state,
                    drops: plan.drops,
                },
            );
        }
    }

    fn extra_wear(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        tool: &ItemStack,
        creative: bool,
        rolls: &Rolls,
    ) {
        let Some(wear) = roll_wear(host, level, tool, rolls) else {
            return;
        };
        let Some(slot) = tool_slot(host, player, Hand::Main) else {
            return;
        };
        if !creative && matches!(wear, Wear::Break) {
            // Harvest and XP calculation still need the tool. Pin the original
            // slot so switching to an identical pick cannot break the new one.
            if let Ok(task) = host.schedule_task(0, 0) {
                self.worn_out
                    .lock()
                    .unwrap()
                    .insert(task, (player, slot, tool.clone()));
            }
            return;
        }
        let _ = apply_wear(host, player, &slot, tool, wear, SoundSource::Players);
    }

    pub(crate) fn drop_items(&self, event: &mut BlockDropsEvent<'_>) {
        let Some(uuid) = event.breaker else {
            return;
        };
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let address = (
            uuid,
            network_runtime::dimension_name(&event.dimension).into(),
            pos,
        );
        let plan = self.pending.lock().unwrap().ready.remove(&address);
        let Some(plan) = plan.filter(|plan| plan.state == event.state) else {
            return;
        };
        if !event
            .tool
            .is_some_and(|tool| item_id(tool).as_deref() == Some(SMELTERS_PICKAXE.id()))
        {
            return;
        }
        let mut previous = std::mem::take(event.drops).into_iter();
        for stack in plan.drops {
            if let Some(mut drop) = previous.next() {
                drop.stack = stack;
                event.drops.push(drop);
            } else {
                let at = pos.map(|axis| f64::from(axis) + 0.5);
                event
                    .drops
                    .push(ItemDrop::new(stack, at, [0.0, 0.2, 0.0], 10));
            }
        }
    }

    pub(crate) fn due(&self, host: &mut dyn ServerHost, event: &ScheduledTaskEvent<'_>) {
        if event.owner != "slimefun" {
            return;
        }
        let entry = self.worn_out.lock().unwrap().remove(&event.id);
        if let Some((player, slot, tool)) = entry
            && host.player(player.uuid()) == Some(player)
        {
            let _ = apply_wear(
                host,
                player,
                &slot,
                &tool,
                Wear::Break,
                SoundSource::Players,
            );
        }
    }

    pub(crate) fn begin_tick(&self) {
        *self.pending.lock().unwrap() = Pending::default();
    }

    pub(crate) fn clear(&self) {
        self.begin_tick();
        self.worn_out.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Kind;
    use mod_api::{Identifier, Ingredient, Recipe, testing::FakeHost};
    use std::sync::Arc;

    #[test]
    fn delayed_smelter_break_stays_in_the_original_slot_when_a_matching_tool_is_selected() {
        use mod_api::prelude::PlayersHost;
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for replace in [false, true] {
            let mut host = crate::tests::click_world();
            let tasks = SmeltersPickaxes::default();
            let player = host.player(1).unwrap();
            let level = host.game.level.level();
            host.game.registries.item_component(
                SMELTERS_PICKAXE.material(),
                "minecraft:max_damage",
                Tag::Int(1561),
            );
            let mut tool = SMELTERS_PICKAXE.stack(&host, 1).unwrap();
            tool.set_damage(1561);
            let data = host.game.players.get_mut(1).unwrap();
            data.selected_slot = 5;
            data.slots.insert(5, tool.clone());
            data.slots.insert(6, tool.clone());
            tasks.extra_wear(&mut host, player, level, &tool, false, &Rolls::default());
            assert_eq!(host.tasks, 1);
            let data = host.game.players.get_mut(1).unwrap();
            assert_eq!(data.slots[&5], tool);
            data.selected_slot = 6;
            let mut newer = tool.clone();
            newer.set_damage(9);
            if replace {
                data.slots.insert(5, newer.clone());
            }
            for _ in 0..2 {
                tasks.due(
                    &mut host,
                    &ScheduledTaskEvent {
                        id: TaskId(1),
                        owner: "slimefun",
                        token: 0,
                    },
                );
            }
            let slots = &host.game.players.get(1).unwrap().slots;
            assert_eq!(slots[&6], tool);
            assert_eq!(slots.get(&5), replace.then_some(&newer));
            assert_eq!(host.breaks, usize::from(!replace));
        }
    }

    #[test]
    fn exact_paper_recipe_and_eligible_ore_families() {
        assert_eq!(
            CRAFTING.inputs.map(|item| item.map_or("", Kind::id)),
            [
                "LAVA_CRYSTAL",
                "LAVA_CRYSTAL",
                "LAVA_CRYSTAL",
                "",
                "FERROSILICON",
                "",
                "",
                "FERROSILICON",
                "",
            ]
        );
        assert_eq!(
            (CRAFTING.output.kind, CRAFTING.output.count),
            (SMELTERS_PICKAXE, 1)
        );
        assert_eq!((RESEARCH.id, RESEARCH.cost), ("smelters_pickaxe", 17));
        for material in [
            "coal", "iron", "copper", "gold", "redstone", "emerald", "lapis", "diamond",
        ] {
            assert!(ore(&format!("minecraft:{material}_ore")));
            assert!(ore(&format!("minecraft:deepslate_{material}_ore")));
        }
        for material in ["ancient_debris", "nether_quartz_ore", "nether_gold_ore"] {
            assert!(ore(&format!("minecraft:{material}")));
        }
        for material in [
            "minecraft:deepslate_nether_gold_ore",
            "minecraft:raw_iron_block",
            "example:iron_ore",
            "minecraft:glowstone",
        ] {
            assert!(!ore(material));
        }
    }

    #[test]
    fn fortune_uses_paper_extra_roll_and_only_stone_lapis_has_the_lapis_factor() {
        for (fortune, silk) in [(0, false), (3, true)] {
            assert_eq!(
                fortune_amount(fortune, silk, "minecraft:lapis_ore", |_| panic!(
                    "no fortune draw"
                )),
                1
            );
        }
        assert_eq!(fortune_amount(3, false, "minecraft:iron_ore", |_| 0), 2);
        assert_eq!(
            fortune_amount(3, false, "minecraft:deepslate_lapis_ore", |_| 4),
            4
        );
        let mut samples = [4, 2].into_iter();
        assert_eq!(
            fortune_amount(3, false, "minecraft:lapis_ore", |_| samples.next().unwrap()),
            24
        );
        assert!(samples.next().is_none());
    }

    fn enchanted_tool(levels: Tag) -> (FakeHost, ItemStack) {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(SMELTERS_PICKAXE.material()).unwrap()])
            .unwrap();
        let mut tool = SMELTERS_PICKAXE.stack(&host, 1).unwrap();
        tool.apply_components(&Compound::from([("minecraft:enchantments".into(), levels)]))
            .unwrap();
        (host, tool)
    }

    #[test]
    fn mining_tools_use_integral_fortune_and_silk_touch_before_rolling_drops() {
        for level in [Tag::Byte(3), Tag::Short(3), Tag::Int(3), Tag::Long(3)] {
            let (host, tool) = enchanted_tool(Tag::compound([("minecraft:fortune", level)]));
            let fortune = enchantment(&host, &tool, "minecraft:fortune");
            assert_eq!(
                fortune_amount(fortune, false, "minecraft:iron_ore", |bound| {
                    assert_eq!(bound, 5);
                    bound - 1
                }),
                4
            );
        }
        let (host, tool) = enchanted_tool(Tag::compound([
            ("fortune", Tag::Short(3)),
            ("minecraft:silk_touch", Tag::Byte(1)),
            ("minecraft:unbreaking", Tag::Long(2)),
            ("efficiency", Tag::Int(5)),
        ]));
        let fortune = enchantment(&host, &tool, "minecraft:fortune");
        let silk = enchantment(&host, &tool, "minecraft:silk_touch") > 0;
        assert_eq!(fortune, 3);
        assert!(silk);
        assert_eq!(enchantment(&host, &tool, "minecraft:unbreaking"), 2);
        assert_eq!(enchantment(&host, &tool, "minecraft:efficiency"), 5);
        assert_eq!(
            fortune_amount(fortune, silk, "minecraft:lapis_ore", |_| {
                panic!("silk touch skips both fortune rolls")
            }),
            1
        );
    }

    #[test]
    fn invalid_fortune_never_grants_level_255_or_suppresses_valid_enchantments() {
        for level in [
            Tag::Int(256),
            Tag::Int(i32::MAX),
            Tag::Long(i64::MAX),
            Tag::Short(-1),
            Tag::Byte(0),
            Tag::Float(2.0_f32.to_bits()),
        ] {
            let (host, tool) = enchanted_tool(Tag::compound([
                ("minecraft:fortune", level),
                ("other:fortune", Tag::Int(4)),
                ("minecraft:efficiency", Tag::Int(255)),
            ]));
            let fortune = enchantment(&host, &tool, "minecraft:fortune");
            assert_eq!(
                fortune_amount(fortune, false, "minecraft:lapis_ore", |_| {
                    panic!("an invalid entry cannot grant bonus drops")
                }),
                1
            );
            assert_eq!(enchantment(&host, &tool, "minecraft:efficiency"), 255);
        }
    }

    #[test]
    fn mining_tools_read_legacy_levels_without_reviving_removed_or_stored_enchants() {
        let levels = Tag::compound([("fortune", Tag::Short(3))]);
        let (host, mut tool) = enchanted_tool(Tag::compound([("levels", levels.clone())]));
        assert_eq!(enchantment(&host, &tool, "minecraft:fortune"), 3);
        let mut patch = tool.components().unwrap().as_nbt().clone();
        patch.insert("minecraft:stored_enchantments".into(), levels);
        patch.insert(
            "!minecraft:enchantments".into(),
            Tag::Compound(Compound::new()),
        );
        tool.set_components(patch).unwrap();
        assert_eq!(enchantment(&host, &tool, "minecraft:fortune"), 0);
    }

    #[test]
    fn changing_type_keeps_the_source_components_not_the_furnace_result_stack() {
        let mut host = FakeHost::new();
        let raw = Kind::Vanilla("minecraft:raw_iron");
        let ingot = Kind::Vanilla("minecraft:iron_ingot");
        host.registries
            .resolve_items(
                [raw.material(), ingot.material()].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let mut source = raw.stack(&host, 7).unwrap();
        source
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("oracle", Tag::Int(3))]),
            )]))
            .unwrap();
        let target = ingot.stack(&host, 1).unwrap().item();
        let mut recipe = Recipe::new(
            "test:smelter_output",
            "minecraft:smelting",
            Arc::new(r#"{"type":"minecraft:smelting"}"#.parse().unwrap()),
        );
        recipe
            .ingredients
            .push(Ingredient::of(vec![raw.material().into()]));
        recipe.results.push(ingot.stack(&host, 4).unwrap());
        let recipes = [recipe];

        assert_eq!(furnace_output(&host, &recipes, &source), Some(target));
        assert_eq!(
            furnace_output(&host, &recipes, &ingot.stack(&host, 1).unwrap()),
            None
        );
        let changed = change_drop_type(&source, target, 2).unwrap();
        assert_eq!((changed.item(), changed.count()), (target, 2));
        assert_eq!(changed.components(), source.components());
    }
}
