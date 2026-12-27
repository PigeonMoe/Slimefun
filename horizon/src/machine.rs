// SPDX-License-Identifier: GPL-3.0-only

use std::ops::Range;

use mod_api::{
    BlockUpdateFlags, Host, HostTransaction, ItemPlace, ItemResource, ItemStack, LevelRef,
    PlayerRef, ServerHost, SoundSource, Text, Transaction,
};

use crate::backpacks;
use crate::compressor::DelayedCrafts;
use crate::item_action::{edit_output, stack_value};
use crate::items::{Kind, OUTPUT_CHEST, SIFTED_ORE, STONE_CHUNK};
use crate::lifeskills::Production;
use crate::output_chest;
use crate::random::Rolls;
use crate::recipes::{
    COMPRESSING, CRUSHING, DOUBLING, GRINDING, JUICER, JUICING, MAKESHIFT_SMELTERY,
    ORE_WASHER, PRESSING, PRESSURE_CHAMBER, SMELTERY, SmeltingRecipe, Stack, WASHER_DUSTS, WASHING,
    crafting, output_research, paper_smeltery_recipes,
};
use crate::research;

#[derive(Clone, Copy)]
pub(crate) enum Machine {
    Grinding,
    Crafting,
    MagicCrafting { table: [i32; 3] },
    ArmorCrafting,
    Crushing,
    Compressing,
    Pressing,
    Juicing,
    Washing,
    Smelting { heat: [i32; 3], makeshift: bool },
}

#[derive(Clone, Copy)]
pub(crate) struct Dispenser {
    pub level: LevelRef,
    pub position: [i32; 3],
}

#[derive(Clone, Copy)]
pub(crate) struct Settings {
    pub book_binder: crate::book_binder::Rules,
    pub wind_power: u32,
    pub jerky_saturation: crate::thermal_machines::JerkySaturation,
    pub infused: crate::infused::Settings,
    pub double_ores: bool,
    pub legacy_ore_washer: bool,
    pub legacy_dust_washer: bool,
    pub legacy_ore_grinder: bool,
    pub pan_weights: crate::gold_pan::Weights,
    pub gold_pan_override_output_limit: [bool; 3],
    pub freezer_use_vanilla_ratios: [bool; 3],
    pub fire_breaking_chance: u32,
    pub drop_from_golems: bool,
    pub drop_excess_command_items: bool,
    pub drop_block_creative: bool,
    pub golem_drop_chance: u32,
    pub solar_night_in_other_dimensions: bool,
    pub cargo_visualizer: bool,
    pub cargo_tick_delay: u32,
    pub cargo_delete_excess_items: bool,
    pub block_ticker_delay: u32,
    pub network_discovery_budget: u32,
    pub produce_collector_range: u8,
    pub android_generators: crate::android_mining::GeneratorMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            book_binder: crate::book_binder::Rules::default(),
            wind_power: crate::elemental_staves::DEFAULT_WIND_POWER,
            jerky_saturation: crate::thermal_machines::JerkySaturation::default(),
            infused: crate::infused::Settings::default(),
            double_ores: true,
            legacy_ore_washer: false,
            legacy_dust_washer: false,
            legacy_ore_grinder: true,
            pan_weights: crate::gold_pan::Weights::default(),
            gold_pan_override_output_limit: [false; 3],
            freezer_use_vanilla_ratios: [false; 3],
            fire_breaking_chance: 34,
            drop_from_golems: true,
            drop_excess_command_items: false,
            drop_block_creative: true,
            golem_drop_chance: 75,
            solar_night_in_other_dimensions: false,
            cargo_visualizer: true,
            cargo_tick_delay: 0,
            cargo_delete_excess_items: false,
            block_ticker_delay: 10,
            network_discovery_budget: 200,
            produce_collector_range: crate::factory::produce_collector::DEFAULT_RANGE,
            android_generators: crate::android_mining::GeneratorMode::default(),
        }
    }
}

impl Settings {
    pub(crate) fn panel_report(self) -> Vec<String> {
        let state = |flag| if flag { "开启" } else { "关闭" };
        vec![
            format!(
                "机器计时 {}，间隔 {} 刻，双倍矿石 {}，输出箱 {}，研究 {}",
                state(crate::ticker_policy::Tickers::current().enabled()),
                self.block_ticker_delay,
                state(self.double_ores),
                state(crate::output_chest::globally_enabled()),
                state(crate::research::policy::enabled()),
            ),
            format!(
                "网络上限 {}，货运延迟 {}，网络可视化 {}，清除多余物品 {}",
                self.network_discovery_budget,
                self.cargo_tick_delay,
                state(self.cargo_visualizer),
                state(self.cargo_delete_excess_items),
            ),
        ]
    }

    pub(crate) fn update_networks(&mut self, config: Option<&toml::Value>) {
        let defaults = Self::default();
        let option = |setting| config.and_then(|section| section.get(setting));
        self.network_discovery_budget = option("max-size")
            .and_then(toml::Value::as_integer)
            .and_then(|value| u32::try_from(value.max(1)).ok())
            .unwrap_or(defaults.network_discovery_budget);
        self.cargo_visualizer = option("enable-visualizer")
            .and_then(toml::Value::as_bool)
            .unwrap_or(defaults.cargo_visualizer);
        self.cargo_tick_delay = option("cargo-ticker-delay")
            .and_then(toml::Value::as_integer)
            .and_then(|value| u32::try_from(value.max(0)).ok())
            .unwrap_or(defaults.cargo_tick_delay);
        self.cargo_delete_excess_items = option("delete-excess-items")
            .and_then(toml::Value::as_bool)
            .unwrap_or(defaults.cargo_delete_excess_items);
    }
}

impl Dispenser {
    fn place(self, slot: usize) -> ItemPlace {
        ItemPlace::BlockEntity {
            level: self.level,
            pos: self.position,
            side: None,
            slot,
        }
    }

    fn slots(self, host: &mut dyn ServerHost) -> [Option<ItemStack>; 9] {
        std::array::from_fn(|slot| self.place(slot).stack(host))
    }

    pub(crate) fn paper_output_inventory(
        self,
        host: &mut dyn ServerHost,
        stack: &ItemStack,
        dispenser_available: bool,
    ) -> Option<([i32; 3], usize)> {
        output_chest::paper_output_chest(host, self.level, self.position, Some(stack))
            .or_else(|| {
                if !dispenser_available {
                    return None;
                }
                output_chest::paper_fitting_slots(host, self.level, self.position, Some(stack))
                    .map(|slots| (self.position, slots))
            })
    }
}

pub(crate) enum Refusal {
    Cancelled,
    Locked,
    Disabled,
    DeniedItem(crate::availability::Denied),
    MissingPermission,
    EmptyGrid,
    InvalidPattern,
    UnknownMaterial,
    MissingResearch(&'static str),
    NoOutputSpace,
    Backpack(String),
    Unavailable,
}

fn authorize_output(
    permissions: &crate::item_permissions::ItemPermissions,
    host: &dyn ServerHost,
    player: PlayerRef,
    kind: crate::items::Kind,
) -> Result<(), Refusal> {
    if let Some(denied) = crate::availability::output_denial(host.dimension(), kind) {
        return Err(Refusal::DeniedItem(denied));
    }
    if matches!(kind, crate::items::Kind::Slimefun(_))
        && permissions.denial(host, player, kind.id()).is_some()
    {
        return Err(Refusal::MissingPermission);
    }
    Ok(())
}

impl Machine {
    pub(crate) fn paper_id(self) -> &'static str {
        match self {
            Self::Grinding => "GRIND_STONE",
            Self::Crafting => "ENHANCED_CRAFTING_TABLE",
            Self::MagicCrafting { .. } => "MAGIC_WORKBENCH",
            Self::ArmorCrafting => "ARMOR_FORGE",
            Self::Crushing => "ORE_CRUSHER",
            Self::Compressing => "COMPRESSOR",
            Self::Pressing => "PRESSURE_CHAMBER",
            Self::Juicing => "JUICER",
            Self::Washing => "ORE_WASHER",
            Self::Smelting { makeshift: true, .. } => "MAKESHIFT_SMELTERY",
            Self::Smelting { makeshift: false, .. } => "SMELTERY",
        }
    }

    pub fn at(host: &dyn Host, level: LevelRef, clicked: [i32; 3]) -> Option<(Self, Dispenser)> {
        let [x, y, z] = clicked;
        let block = level.block_state(host, clicked)?.block().id(host);
        if block == "minecraft:crafting_table"
            && let Some(position) = magic_dispenser(clicked, |point, material| {
                has_block(host, level, point, material)
            })
        {
            return Some((
                Self::MagicCrafting { table: clicked },
                Dispenser { level, position },
            ));
        }
        if block == "minecraft:cauldron"
            && let Some(dispenser) = pressure_chamber_at(host, level, clicked)
        {
            return Some((Self::Pressing, dispenser));
        }
        let below = [x, y.checked_sub(1)?, z];
        let wooden_fence = is_wooden_fence(host, &block);
        let dispenser = host.block_key("minecraft:dispenser")?;
        if wooden_fence && has_block(host, level, below, "minecraft:cauldron") {
            let above = [x, y.checked_add(1)?, z];
            if level
                .block_state(host, above)
                .is_some_and(|state| state.block() == dispenser)
            {
                return Some((
                    Self::Washing,
                    Dispenser {
                        level,
                        position: above,
                    },
                ));
            }
        }
        if level.block_state(host, below)?.block() != dispenser {
            return None;
        }

        let machine = match block.as_str() {
            "minecraft:crafting_table" => Self::Crafting,
            "minecraft:anvil" => Self::ArmorCrafting,
            "minecraft:nether_brick_fence"
                if y.checked_add(1)
                    .is_some_and(|top| has_block(host, level, [x, top, z], "minecraft:glass")) =>
            {
                Self::Juicing
            }
            _ if wooden_fence || block == "minecraft:nether_brick_fence" => {
                let heat = [x, y.checked_sub(2)?, z];
                let bricks = if wooden_fence {
                    "minecraft:bricks"
                } else {
                    "minecraft:nether_bricks"
                };
                let heat_block = level
                    .block_state(host, heat)
                    .map(|state| state.block().id(host));
                if matches!(
                    heat_block.as_deref(),
                    Some("minecraft:fire" | "minecraft:soul_fire")
                ) && opposite_blocks(host, level, below, &[bricks])
                {
                    Self::Smelting {
                        heat,
                        makeshift: wooden_fence,
                    }
                } else if wooden_fence {
                    Self::Grinding
                } else if opposite_blocks(host, level, below, &["minecraft:piston"]) {
                    Self::Compressing
                } else if opposite_blocks(host, level, below, &["minecraft:iron_bars"]) {
                    Self::Crushing
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        Some((
            machine,
            Dispenser {
                level,
                position: below,
            },
        ))
    }

    pub fn activate(
        self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        dispenser: Dispenser,
        clicked: [i32; 3],
        delayed_crafts: &DelayedCrafts,
        settings: Settings,
        rolls: &Rolls,
        guide: &crate::guide::Guide,
    ) {
        let dimension = host.dimension();
        if guide.refuses_item_use(host, player, dimension, self.paper_id()) {
            return;
        }
        let outcome = self.process(
            host, player, dispenser, clicked, delayed_crafts, settings, rolls, &guide.item_permissions,
        );

        let key = match outcome {
            Ok(())
                if matches!(
                    self,
                    Self::Compressing
                        | Self::Pressing
                        | Self::MagicCrafting { .. }
                        | Self::ArmorCrafting
                ) =>
            {
                return;
            }
            Ok(()) => {
                let sound = match self {
                    Self::Washing | Self::Juicing => "minecraft:entity.player.splash",
                    Self::Smelting { heat, makeshift } => {
                        if makeshift
                            || (rolls
                                .next(host, dispenser.level, 100)
                                .is_some_and(|roll| roll < settings.fire_breaking_chance)
                                && !crate::ignition_chamber::retain_fire(
                                    host, player, dispenser, guide,
                                ))
                        {
                            exhaust_fire(host, dispenser.level, heat);
                        }
                        "minecraft:block.lava.pop"
                    }
                    _ => "minecraft:block.wooden_button.click_on",
                };
                dispenser.level.play_sound(
                    host,
                    sound,
                    clicked.map(|axis| f64::from(axis) + 0.5),
                    SoundSource::Blocks,
                    1.0,
                    1.0,
                );
                if matches!(self, Self::Juicing) {
                    let _ = dispenser.level.play_sound(
                        host,
                        "minecraft:block.grass.break",
                        clicked.map(|axis| f64::from(axis) + 0.5),
                        SoundSource::Blocks,
                        1.0,
                        1.0,
                    );
                }
                return;
            }
            Err(Refusal::Cancelled) => return,
            Err(Refusal::MissingResearch(id)) => {
                return guide.tell_missing_research(host, player, id);
            }
            Err(Refusal::DeniedItem(denied)) => denied.message_key(),
            Err(Refusal::MissingPermission) => "no-permission",
            Err(Refusal::EmptyGrid) => "machines.inventory-empty",
            Err(Refusal::InvalidPattern) => "machines.pattern-not-found",
            Err(Refusal::UnknownMaterial) => "machines.unknown-material",
            Err(Refusal::NoOutputSpace) => "machines.full-inventory",
            Err(Refusal::Disabled) => "disabled-in-world",
            Err(Refusal::Locked) => {
                let _ = player.tell(host, Text::literal("The dispenser is locked."));
                return;
            }
            Err(Refusal::Backpack(message)) => {
                let _ = player.tell(host, Text::literal(message));
                return;
            }
            Err(Refusal::Unavailable) => {
                let _ = player.tell(
                    host,
                    Text::literal("Slimefun could not change this dispenser."),
                );
                return;
            }
        };
        guide.tell_use_message(host, player, key);
    }

    fn process(
        self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        dispenser: Dispenser,
        clicked: [i32; 3],
        delayed_crafts: &DelayedCrafts,
        settings: Settings,
        rolls: &Rolls,
        permissions: &crate::item_permissions::ItemPermissions,
    ) -> Result<(), Refusal> {
        let required = match self {
            Self::Pressing => Some(&PRESSURE_CHAMBER),
            Self::Juicing => Some(&JUICER),
            Self::Washing => Some(&ORE_WASHER),
            Self::ArmorCrafting => Some(&crate::armor_forge::FORGE_RESEARCH),
            Self::Smelting {
                makeshift: true, ..
            } => Some(&MAKESHIFT_SMELTERY),
            Self::Smelting {
                makeshift: false, ..
            } => Some(&SMELTERY),
            _ => None,
        };
        if let Some(research) = required
            && !research::can_use(host, player, research)
        {
            return Err(Refusal::MissingResearch(self.paper_id()));
        }
        let holder = host
            .block_entity(dispenser.level, dispenser.position)
            .ok_or(Refusal::Unavailable)?;
        if holder.lock(host).is_some() {
            return Err(Refusal::Locked);
        }

        let mut production = None;
        let mut numbered_craft = None;
        let result = host.transaction(|host, tx| {
            let slots = dispenser.slots(host);
            match self {
                Self::Grinding
                | Self::Crushing
                | Self::Compressing
                | Self::Pressing
                | Self::Juicing => {
                    let no_bonus: &[_] = &[];
                    let (base, bonus) = match self {
                        Self::Grinding => (GRINDING, no_bonus),
                        Self::Crushing => (CRUSHING, DOUBLING),
                        Self::Compressing => (COMPRESSING, no_bonus),
                        Self::Pressing => (PRESSING, no_bonus),
                        Self::Juicing => (JUICING, no_bonus),
                        _ => unreachable!(),
                    };
                    for input in slots.iter().flatten() {
                        let candidates = base.iter().map(|recipe| (recipe, 1)).chain(
                            bonus
                                .iter()
                                .map(|recipe| (recipe, 1 + u32::from(settings.double_ores))),
                        );
                        let Some((recipe, multiplier)) =
                            candidates.into_iter().find(|(recipe, _)| {
                                input.count() >= recipe.input.count
                                    && recipe.input.kind.matches_ingredient(host, input)
                                    && recipe.enabled()
                            })
                        else {
                            continue;
                        };
                        let output = Stack {
                            count: recipe.output.count * multiplier,
                            ..recipe.output
                        };
                        let original = output
                            .kind
                            .stack(host, output.count)
                            .ok_or(Refusal::Unavailable)?;
                        // These machines choose their destination before publishing the event,
                        // including when no inventory can accept the original result.
                        let inventory = dispenser.paper_output_inventory(host, &original, true);
                        let Some(Some(stack)) = edit_multiblock_output(
                            host,
                            player,
                            dispenser.level,
                            self.paper_id(),
                            clicked,
                            [Some(input)],
                            Some(&original),
                        ) else {
                            return Err(Refusal::Cancelled);
                        };
                        if matches!(self, Self::Crushing) {
                            authorize_output(permissions, host, player, output.kind)?;
                            if let Some(research) = output_research(output.kind)
                                && !research::can_use(host, player, research)
                            {
                                return Err(Refusal::MissingResearch(output.kind.id()));
                            }
                        }
                        let consumption = if matches!(self, Self::Grinding) {
                            1
                        } else {
                            recipe.input.count
                        };
                        let (destination, destination_slots) =
                            inventory.ok_or(Refusal::NoOutputSpace)?;
                        consume_recipe_input(host, tx, dispenser, &slots, input, consumption)?;
                        if matches!(self, Self::Compressing | Self::Pressing) {
                            return if matches!(self, Self::Pressing) {
                                let [x, y, z] = dispenser.position;
                                delayed_crafts.queue_pressure_chamber(
                                    host,
                                    player,
                                    holder,
                                    dispenser,
                                    [x, y - 2, z],
                                    stack,
                                )
                            } else {
                                delayed_crafts
                                    .queue_compressor(host, player, holder, dispenser, stack)
                            };
                        }

                        // Like Bukkit's immediate addItem calls, keep what fits in the
                        // preselected inventory and discard the remainder.
                        let left = deposit_into(
                            host,
                            tx,
                            dispenser.level,
                            destination,
                            0..destination_slots,
                            &stack,
                            stack.count(),
                        );
                        production = stack.shrink(left)
                            .and_then(|result| Production::for_stack(self, player, &result));
                        return Ok(());
                    }
                    Err(Refusal::UnknownMaterial)
                }
                Self::Washing => {
                    for item in slots.iter().flatten() {
                        let (original, amount, stone, dispatch) = if SIFTED_ORE.matches_ingredient(host, item)
                        {
                            let index = rolls
                                .next(host, dispenser.level, WASHER_DUSTS.len() as u32)
                                .ok_or(Refusal::Unavailable)?;
                            let dust = WASHER_DUSTS[index as usize]
                                .stack(host, 1)
                                .ok_or(Refusal::Unavailable)?;
                            let stone = STONE_CHUNK.stack(host, 1).ok_or(Refusal::Unavailable)?;
                            (dust, 1, Some(stone), false)
                        } else if let Some(recipe) = WASHING.iter().find(|recipe| {
                            item.count() >= recipe.input.count
                                && recipe.input.kind.matches_ingredient(host, item)
                        }) {
                            let output = recipe
                                .output
                                .kind
                                .stack(host, recipe.output.count)
                                .ok_or(Refusal::Unavailable)?;
                            // Paper only publishes the pulverized ore event.
                            let dispatch = recipe.input.kind == crate::items::PULVERIZED_ORE;
                            (output, recipe.input.count, None, dispatch)
                        } else {
                            continue;
                        };

                        // Paper probes with DEBUG_FISH in non-legacy mode to require
                        // an empty slot before removing any sifted ore.
                        let inventory = if stone.is_some() && !settings.legacy_ore_washer {
                            output_chest::paper_output_chest(
                                host,
                                dispenser.level,
                                dispenser.position,
                                None,
                            )
                            .or_else(|| {
                                slots
                                    .iter()
                                    .any(Option::is_none)
                                    .then_some((dispenser.position, slots.len()))
                            })
                        } else {
                            dispenser.paper_output_inventory(host, &original, true)
                        };
                        let output = if dispatch {
                            let Some(Some(stack)) = edit_multiblock_output(
                                host,
                                player,
                                dispenser.level,
                                self.paper_id(),
                                clicked,
                                [Some(item)],
                                Some(&original),
                            ) else {
                                return Err(Refusal::Cancelled);
                            };
                            stack
                        } else {
                            original
                        };
                        let (destination, size) = inventory.ok_or(Refusal::NoOutputSpace)?;
                        // removeItem pays from the earliest alike stack. A newly
                        // vacated slot can now take the dust or its stone by-product.
                        consume_recipe_input(host, tx, dispenser, &slots, item, amount)?;
                        let left = deposit_into(
                            host,
                            tx,
                            dispenser.level,
                            destination,
                            0..size,
                            &output,
                            output.count(),
                        );
                        if left != 0 && !dispatch {
                            return Err(Refusal::NoOutputSpace);
                        }
                        if let Some(stone) = stone {
                            // Paper keeps both outputs in the selected inventory, even
                            // when no space remains for the optional by-product.
                            let _ = deposit_into(
                                host,
                                tx,
                                dispenser.level,
                                destination,
                                0..size,
                                &stone,
                                stone.count(),
                            );
                        }
                        return Ok(());
                    }
                    Err(Refusal::UnknownMaterial)
                }
                Self::Smelting { makeshift, .. } => {
                    let recipe = paper_smeltery_recipes()
                        .iter()
                        .copied()
                        .filter(|recipe| !makeshift || makeshift_recipe(recipe))
                        .find(|recipe| recipe.enabled() && matches_smelting_inputs(host, &slots, recipe))
                        .ok_or(Refusal::UnknownMaterial)?;
                    let original = recipe
                        .output
                        .kind
                        .stack(host, recipe.output.count)
                        .ok_or(Refusal::Unavailable)?;
                    let mut input = recipe
                        .inputs
                        .iter()
                        .map(|ingredient| ingredient.kind.stack(host, ingredient.count).map(Some))
                        .collect::<Option<Vec<_>>>()
                        .ok_or(Refusal::Unavailable)?;
                    // The default iron conversion and the makeshift recipes are
                    // registered as one-element arrays. Registered full recipes use nine.
                    if !makeshift && recipe.output.kind != Kind::Vanilla("minecraft:iron_ingot") {
                        input.resize(9, None);
                    }
                    let Some(Some(stack)) = edit_multiblock_output(
                        host,
                        player,
                        dispenser.level,
                        self.paper_id(),
                        clicked,
                        input.iter().map(Option::as_ref),
                        Some(&original),
                    ) else {
                        return Err(Refusal::Cancelled);
                    };
                    authorize_output(permissions, host, player, recipe.output.kind)?;
                    if let Some(research) = output_research(recipe.output.kind)
                        && !research::can_use(host, player, research)
                    {
                        return Err(Refusal::MissingResearch(recipe.output.kind.id()));
                    }
                    let (destination, destination_slots) = dispenser
                        .paper_output_inventory(host, &original, true)
                        .ok_or(Refusal::NoOutputSpace)?;
                    pay_smelting_inputs(host, tx, dispenser, slots, recipe)?;
                    let _ = deposit_into(
                        host,
                        tx,
                        dispenser.level,
                        destination,
                        0..destination_slots,
                        &stack,
                        stack.count(),
                    );
                    Ok(())
                }
                Self::Crafting | Self::MagicCrafting { .. } | Self::ArmorCrafting => {
                    let tickers = crate::ticker_policy::Tickers::current();
                    let matches_inputs = |recipe: &&crate::recipes::CraftingRecipe| {
                        crate::availability::recipe_registered(tickers, recipe.output.kind)
                            && recipe.inputs.iter().zip(&slots).all(|(input, actual)| {
                                match (input, actual) {
                                    (None, None) => true,
                                    (Some(input), Some(actual)) => input.matches_ingredient(host, actual),
                                    _ => false,
                                }
                            })
                    };
                    let recipe = match self {
                        Self::MagicCrafting { .. } => {
                            crate::recipes::magic_crafting().find(matches_inputs)
                        }
                        Self::ArmorCrafting => {
                            crate::armor_forge::RECIPES.iter().find(matches_inputs)
                        }
                        _ => crafting().find(matches_inputs),
                    }
                    .ok_or_else(|| {
                        // Report the grid that failed to match, before any callback can change it.
                        if slots.iter().all(Option::is_none) {
                            Refusal::EmptyGrid
                        } else {
                            Refusal::InvalidPattern
                        }
                    })?;
                    let original = recipe
                        .output
                        .kind
                        .stack(host, recipe.output.count)
                        .ok_or(Refusal::Unavailable)?;
                    let input = recipe
                        .inputs
                        .iter()
                        .map(|kind| match kind {
                            Some(kind) => kind.stack(host, 1).map(Some),
                            None => Some(None),
                        })
                        .collect::<Option<Vec<_>>>()
                        .ok_or(Refusal::Unavailable)?;
                    let Some(Some(mut output)) = edit_multiblock_output(
                        host,
                        player,
                        dispenser.level,
                        self.paper_id(),
                        clicked,
                        input.iter().map(Option::as_ref),
                        Some(&original),
                    ) else {
                        return Err(Refusal::Cancelled);
                    };
                    authorize_output(permissions, host, player, recipe.output.kind)?;
                    if recipe.output.kind == OUTPUT_CHEST
                        && !output_chest::enabled(host.dimension())
                    {
                        return Err(Refusal::Disabled);
                    }
                    let untagged_forge_output = matches!(self, Self::ArmorCrafting)
                        && matches!(recipe.output.kind, crate::items::Kind::Vanilla(_));
                    if !untagged_forge_output
                        && !recipe.research.id.is_empty()
                        && !research::can_use(host, player, recipe.research)
                    {
                        return Err(Refusal::MissingResearch(recipe.output.kind.id()));
                    }
                    if !matches!(self, Self::ArmorCrafting) {
                        backpacks::check_workbench(host, player, &slots)
                            .map_err(Refusal::Backpack)?;
                    }
                    let (destination, destination_slots) = match output_chest::paper_output_chest(
                        host,
                        dispenser.level,
                        dispenser.position,
                        Some(&output),
                    ) {
                        Some(destination) => destination,
                        None if shaped_dispenser_fits(host, &slots, &output)? => {
                            (dispenser.position, slots.len())
                        }
                        None => return Err(Refusal::NoOutputSpace),
                    };
                    if !matches!(self, Self::ArmorCrafting) {
                        numbered_craft =
                            backpacks::prepare_craft(host, tx, player, &slots, &mut output)
                                .map_err(Refusal::Backpack)?;
                    }
                    pay_crafting_inputs(
                        host,
                        tx,
                        dispenser,
                        &slots,
                        !matches!(self, Self::MagicCrafting { .. }),
                    )?;
                    if matches!(self, Self::MagicCrafting { .. } | Self::ArmorCrafting) {
                        return match self {
                            Self::MagicCrafting { table } => delayed_crafts.queue_magic_crafting(
                                host, player, holder, dispenser, table, output,
                            ),
                            Self::ArmorCrafting => delayed_crafts
                                .queue_armor_forge(host, player, holder, dispenser, output),
                            _ => unreachable!(),
                        };
                    }
                    let left = deposit_into(
                        host,
                        tx,
                        dispenser.level,
                        destination,
                        0..destination_slots,
                        &output,
                        output.count(),
                    );
                    // A fit check used the blank template. The numbered
                    // result may not stack there once the ID is attached.
                    if left != 0 && numbered_craft.is_some() {
                        return Err(Refusal::NoOutputSpace);
                    }
                    production = output
                        .shrink(left)
                        .and_then(|result| Production::for_stack(self, player, &result));
                    Ok(())
                }
            }
        });
        if result.is_ok() {
            if let Some(craft) = numbered_craft {
                craft.complete(host);
            }
            if let Some(production) = production {
                production.complete(host);
            }
        }
        result
    }
}

pub(crate) fn edit_multiblock_output<'a>(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    machine: &str,
    position: [i32; 3],
    input: impl IntoIterator<Item = Option<&'a ItemStack>>,
    proposed: Option<&ItemStack>,
) -> Option<Option<ItemStack>> {
    let input = input.into_iter().map(|item| match item {
        Some(stack) => stack_value(host, stack),
        None => Some(serde_json::Value::Null),
    }).collect::<Option<Vec<_>>>()?;
    let context = serde_json::json!({
        "player": crate::pm_profile::uuid_string(player.uuid()),
        "dimension": level.dimension().id(host)?,
        "multiblock": machine,
        "position": position,
        "input": input,
    });
    edit_output(host, "slimefun:multiblock_craft", context, proposed)
}

fn magic_dispenser(
    [x, y, z]: [i32; 3],
    mut at: impl FnMut([i32; 3], &str) -> bool,
) -> Option<[i32; 3]> {
    let mut first = None;
    for (offset_x, offset_z) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
        let input = [x.checked_add(offset_x)?, y, z.checked_add(offset_z)?];
        let bookshelf = [x.checked_sub(offset_x)?, y, z.checked_sub(offset_z)?];
        if at(input, "minecraft:dispenser") {
            first.get_or_insert(input);
            if at(bookshelf, "minecraft:bookshelf") {
                return first;
            }
        }
    }
    None
}

pub(crate) fn multiblock_interaction_cancelled(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    machine: &str,
    position: [i32; 3],
    face: [i32; 3],
) -> bool {
    let Some(dimension) = level.dimension().id(host) else {
        return true;
    };
    let payload = serde_json::json!({
        "player": crate::pm_profile::uuid_string(player.uuid()),
        "dimension": dimension,
        "multiblock": machine,
        "position": position,
        "face": face,
    });
    host.mod_action_cancelled("slimefun:multiblock_interact", &payload.to_string())
}

pub(crate) fn has_block(host: &dyn Host, level: LevelRef, pos: [i32; 3], name: &str) -> bool {
    level
        .block_state(host, pos)
        .is_some_and(|state| Some(state.block()) == host.block_key(name))
}

fn pressure_chamber_at(host: &dyn Host, level: LevelRef, [x, y, z]: [i32; 3]) -> Option<Dispenser> {
    let glass = [x, y.checked_add(1)?, z];
    let dispenser = [x, y.checked_add(2)?, z];
    let center_matches = has_block(host, level, glass, "minecraft:glass")
        && has_block(host, level, dispenser, "minecraft:dispenser");
    let sides_match = [0, 2].into_iter().any(|axis| {
        [
            ([x, y, z], "minecraft:piston"),
            (glass, "minecraft:piston"),
            (dispenser, "minecraft:smooth_stone_slab"),
        ]
        .into_iter()
        .all(|(pos, name)| opposite_on_axis(host, level, pos, axis, &[name]))
    });
    (center_matches && sides_match).then_some(Dispenser {
        level,
        position: dispenser,
    })
}

fn exhaust_fire(host: &mut dyn ServerHost, level: LevelRef, pos: [i32; 3]) {
    let current = level
        .block_state(host, pos)
        .map(|state| state.block().id(host));
    if matches!(
        current.as_deref(),
        Some("minecraft:fire" | "minecraft:soul_fire")
    ) && let Some(air) = host.block_state_id("minecraft:air")
    {
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let _ = level.set_block(host, pos, air, flags);
    }
}

pub(crate) fn makeshift_recipe(recipe: &SmeltingRecipe) -> bool {
    matches!(recipe.inputs, [input] if input.kind.id().ends_with("_DUST"))
}

fn matches_smelting_inputs(
    host: &dyn ServerHost,
    slots: &[Option<ItemStack>; 9],
    recipe: &SmeltingRecipe,
) -> bool {
    recipe
        .inputs
        .iter()
        .copied()
        .all(|ingredient| smelting_slot(host, slots, ingredient).is_some())
}

fn smelting_slot(
    host: &dyn ServerHost,
    slots: &[Option<ItemStack>; 9],
    ingredient: Stack,
) -> Option<usize> {
    slots.iter().position(|item| {
        item.as_ref().is_some_and(|item| {
            item.count() >= ingredient.count && ingredient.kind.matches_ingredient(host, item)
        })
    })
}

fn pay_smelting_inputs(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    dispenser: Dispenser,
    mut slots: [Option<ItemStack>; 9],
    recipe: &SmeltingRecipe,
) -> Result<(), Refusal> {
    // Paper checks all entries against the original inventory, then attempts
    // each payment against the updated first matching slot. A duplicate entry
    // can already have been consumed. Actual host write failures still roll back.
    for ingredient in recipe.inputs.iter().copied() {
        let Some(slot) = smelting_slot(host, &slots, ingredient) else {
            continue;
        };
        let item = slots[slot].take().ok_or(Refusal::Unavailable)?;
        let place = dispenser.place(slot);
        slots[slot] = if let Some(container) = smelting_container(host, &item)? {
            replace_crafting_container(host, tx, place, &item, &container)?;
            Some(container)
        } else {
            consume(host, tx, &place, &item, ingredient.count)?;
            item.shrink(ingredient.count)
        };
    }
    Ok(())
}

fn smelting_container(host: &dyn Host, item: &ItemStack) -> Result<Option<ItemStack>, Refusal> {
    let material = item.item().id(host);
    let Some(kind) = crate::recipes::crafting_container(&material) else {
        return Ok(None);
    };
    let mut container = kind.stack(host, 1).ok_or(Refusal::Unavailable)?;
    if let Some(components) = item.components() {
        // CraftItemStack.setType retains shared item metadata and removes the
        // old potion-specific contents when turning the milk into a bottle.
        let mut components = components.as_nbt().clone();
        components.remove(&"minecraft:potion_contents".into());
        components.remove(&"!minecraft:potion_contents".into());
        container
            .set_components(components)
            .map_err(|_| Refusal::Unavailable)?;
    }
    if let Some(damage) = item.damage_component() {
        container.set_damage(damage);
    }
    Ok(Some(container))
}

fn is_wooden_fence(host: &dyn Host, block: &str) -> bool {
    host.registry_entry("minecraft:block", block)
        .and_then(|entry| host.registry_entry_in_tag(&entry, "minecraft:wooden_fences"))
        .unwrap_or(block == "minecraft:oak_fence")
}

pub(crate) fn opposite_blocks(
    host: &dyn Host,
    level: LevelRef,
    center: [i32; 3],
    supported: &[&str],
) -> bool {
    [0, 2]
        .into_iter()
        .any(|axis| opposite_on_axis(host, level, center, axis, supported))
}

fn opposite_on_axis(
    host: &dyn Host,
    level: LevelRef,
    center: [i32; 3],
    axis: usize,
    supported: &[&str],
) -> bool {
    [-1, 1].into_iter().all(|delta| {
        let mut pos = center;
        let Some(offset) = pos[axis].checked_add(delta) else {
            return false;
        };
        pos[axis] = offset;
        level
            .block_state(host, pos)
            .is_some_and(|state| supported.contains(&state.block().id(host).as_str()))
    })
}

fn shaped_dispenser_fits(
    host: &dyn ServerHost,
    slots: &[Option<ItemStack>; 9],
    output: &ItemStack,
) -> Result<bool, Refusal> {
    let mut fit = output_chest::PaperFit::new(output);
    let limit = crate::factory::max_stack(host, &ItemResource::of(output));
    for item in slots {
        // Paper's virtual dispenser simulates container returns for all three
        // workbenches. The Magic Workbench does not return them when it pays.
        let remainder = match item {
            Some(item) => match crate::recipes::crafting_container(&item.item().id(host)) {
                Some(container) => Some(container.stack(host, 1).ok_or(Refusal::Unavailable)?),
                None => item.clone().shrink(1),
            },
            None => None,
        };
        let amount = remainder.as_ref().map_or(0, ItemStack::count);
        let current_limit = remainder.as_ref().map_or(0, |stack| {
            crate::factory::max_stack(host, &ItemResource::of(stack))
        });
        if fit.add_slot(host, remainder.as_ref(), amount, current_limit, limit) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn pay_crafting_inputs(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    dispenser: Dispenser,
    slots: &[Option<ItemStack>; 9],
    return_containers: bool,
) -> Result<(), Refusal> {
    for (slot, item) in slots.iter().enumerate() {
        let Some(item) = item else {
            continue;
        };
        let place = dispenser.place(slot);
        if return_containers
            && let Some(container) = crate::recipes::crafting_container(&item.item().id(host))
        {
            let stack = container.stack(host, 1).ok_or(Refusal::Unavailable)?;
            replace_crafting_container(host, tx, place, item, &stack)?;
        } else {
            consume(host, tx, &place, item, 1)?;
        }
    }
    Ok(())
}

fn replace_crafting_container(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    place: ItemPlace,
    original: &ItemStack,
    container: &ItemStack,
) -> Result<(), Refusal> {
    consume(host, tx, &place, original, original.count())?;
    if ItemPlace::Strict(Box::new(place)).insert(host, tx, &ItemResource::of(container), 1) == 1 {
        Ok(())
    } else {
        Err(Refusal::NoOutputSpace)
    }
}

fn consume(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    place: &ItemPlace,
    stack: &ItemStack,
    count: u32,
) -> Result<(), Refusal> {
    (place.extract(host, tx, &ItemResource::of(stack), count) == count)
        .then_some(())
        .ok_or(Refusal::Unavailable)
}

fn consume_recipe_input(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    dispenser: Dispenser,
    slots: &[Option<ItemStack>; 9],
    input: &ItemStack,
    mut count: u32,
) -> Result<(), Refusal> {
    let resource = ItemResource::of(input);
    // CraftInventory.removeItem starts at the first alike stack, even
    // when a later slot was the first one large enough for the recipe.
    for (index, item) in slots.iter().enumerate() {
        let Some(item) = item.as_ref().filter(|item| resource.matches(item)) else {
            continue;
        };
        let taken = count.min(item.count());
        consume(host, tx, &dispenser.place(index), item, taken)?;
        count -= taken;
        if count == 0 {
            return Ok(());
        }
    }
    Err(Refusal::Unavailable)
}

pub(crate) fn deposit_stack(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    dispenser: Dispenser,
    stack: &ItemStack,
    count: u32,
) -> u32 {
    deposit_into(
        host,
        tx,
        dispenser.level,
        dispenser.position,
        0..9,
        stack,
        count,
    )
}

/// The slots of the chest block itself. A combined inventory begins with the
/// right half, and a temporarily unpaired half is exposed on its own.
pub(crate) fn chest_half_slots(size: usize, half: impl FnOnce() -> Option<String>) -> Option<Range<usize>> {
    match size {
        27 => Some(0..27),
        54 => match half()?.as_str() {
            "right" => Some(0..27),
            "left" => Some(27..54),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn deposit_into(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: [i32; 3],
    slot_range: Range<usize>,
    stack: &ItemStack,
    mut count: u32,
) -> u32 {
    let resource = ItemResource::of(stack);
    let place_at = |slot| ItemPlace::BlockEntity {
        level,
        pos,
        side: None,
        slot,
    };
    let slots: Vec<_> = slot_range
        .map(|slot| (slot, place_at(slot).stack(host)))
        .collect();
    let occupied = slots.iter().filter_map(|(index, current)| {
        current
            .as_ref()
            .filter(|&current| resource.matches(current))
            .map(|_| *index)
    });
    let empty = slots
        .iter()
        .filter_map(|(index, stack)| stack.is_none().then_some(*index));

    for index in occupied.chain(empty) {
        let place = ItemPlace::Strict(Box::new(place_at(index)));
        count -= place.insert(host, tx, &resource, count);
        if count == 0 {
            break;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Kind;

    #[test]
    fn panel_report_uses_effective_settings_and_restores_defaults_on_reload() {
        let mut settings = super::Settings {
            double_ores: false,
            block_ticker_delay: 18,
            ..Default::default()
        };
        let networks = "max-size = 0\ncargo-ticker-delay = 4\ndelete-excess-items = true"
            .parse::<toml::Table>()
            .unwrap();
        settings.update_networks(Some(&toml::Value::Table(networks)));
        let report = settings.panel_report();
        assert!(report[0].contains("间隔 18 刻，双倍矿石 关闭"));
        assert_eq!(report[1], "网络上限 1，货运延迟 4，网络可视化 开启，清除多余物品 开启");
        settings.update_networks(None);
        assert_eq!(settings.panel_report()[1], "网络上限 200，货运延迟 0，网络可视化 开启，清除多余物品 关闭");
    }

    #[test]
    fn removing_network_overrides_on_reload_restores_the_paper_defaults() {
        let mut settings = super::Settings::default();
        let patched = r#"[networks]
max-size = 1
enable-visualizer = false
cargo-ticker-delay = 4
delete-excess-items = true
"#
        .parse::<toml::Table>()
        .unwrap();
        settings.update_networks(patched.get("networks"));
        assert_eq!(settings.network_discovery_budget, 1);
        assert!(!settings.cargo_visualizer);
        assert_eq!(settings.cargo_tick_delay, 4);
        assert!(settings.cargo_delete_excess_items);

        let partial = "[networks]\nmax-size = 42\n"
            .parse::<toml::Table>()
            .unwrap();
        settings.update_networks(partial.get("networks"));
        assert_eq!(settings.network_discovery_budget, 42);
        assert!(settings.cargo_visualizer);
        assert_eq!(settings.cargo_tick_delay, 0);
        assert!(!settings.cargo_delete_excess_items);

        settings.update_networks(None);
        assert_eq!(settings.network_discovery_budget, 200);
        assert!(settings.cargo_visualizer);
        assert_eq!(settings.cargo_tick_delay, 0);
        assert!(!settings.cargo_delete_excess_items);
    }

    #[test]
    fn a_magic_workbench_uses_the_first_neighboring_dispenser_after_structure_detection() {
        let table = [0, 64, 0];
        let north = [0, 64, -1];
        let east = [1, 64, 0];
        let south = [0, 64, 1];
        let blocks = |pos: [i32; 3], id: &str| match id {
            "minecraft:dispenser" => pos == east || pos == south,
            "minecraft:bookshelf" => pos == north,
            _ => false,
        };
        assert_eq!(magic_dispenser(table, blocks), Some(east));
        assert_eq!(
            magic_dispenser(table, |pos, id| pos != north && blocks(pos, id)),
            None
        );
    }
    use crate::recipes::{ALLOY_RECIPES, CRAFTING, SMELTING, smelting};
    use mod_api::Identifier;
    use mod_api::testing::FakeHost;

    const POSITION: [i32; 3] = [0, 64, 0];
    const BLAZE_ROD: Kind = Kind::Vanilla("minecraft:blaze_rod");
    const BLAZE_POWDER: Kind = Kind::Vanilla("minecraft:blaze_powder");

    #[test]
    fn caramel_consumes_up_to_two_paper_sugar_and_never_runs_in_electric_smelteries() {
        use crate::items::{CHRISTMAS_CARAMEL, WHEAT_FLOUR};

        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:sugar", "minecraft:brick"].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let recipe = SMELTING
            .iter()
            .find(|recipe| recipe.output.kind == CHRISTMAS_CARAMEL)
            .unwrap();
        let sugar = Kind::Vanilla("minecraft:sugar");
        assert_eq!(recipe.output.count, 4);
        assert_eq!(
            recipe
                .inputs
                .iter()
                .map(|input| (input.kind, input.count))
                .collect::<Vec<_>>(),
            [(sugar, 1), (sugar, 1)]
        );
        let archived_flour = WHEAT_FLOUR.stack(&host, 2);

        let mut slots = [const { None }; 9];
        slots[2] = archived_flour;
        assert!(!matches_smelting_inputs(&host, &slots, recipe));
        let dispenser = Dispenser {
            level: host.level.level(),
            position: POSITION,
        };
        for (first, second, take_first, take_second) in [
            (1, 0, 1, 0),
            (2, 0, 2, 0),
            (3, 0, 2, 0),
            (1, 1, 1, 1),
            (1, 2, 1, 1),
            (2, 1, 2, 0),
        ] {
            slots[0] = (first > 0).then(|| sugar.stack(&host, first).unwrap());
            slots[1] = (second > 0).then(|| sugar.stack(&host, second).unwrap());
            assert!(matches_smelting_inputs(&host, &slots, recipe));
            host.level
                .block_entity(POSITION)
                .with_items(9)
                .items
                .as_mut()
                .unwrap()
                .slots = slots.to_vec();
            let paid = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
                pay_smelting_inputs(host, tx, dispenser, slots.clone(), recipe)
            });
            assert!(paid.is_ok());
            let remaining = dispenser.slots(&mut host);
            for (slot, count) in [first - take_first, second - take_second]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    remaining[slot].as_ref().map(ItemStack::count),
                    (count > 0).then_some(count)
                );
            }
        }

        // Paper's electric machine checks unique matched slots. Both identical
        // ingredients pick the same first slot, so its registered recipe cannot run.
        assert!(
            !crate::advanced_processing::smeltery_recipes()
                .iter()
                .any(|recipe| recipe.output.kind == CHRISTMAS_CARAMEL)
        );
        for machine in ["ELECTRIC_SMELTERY", "ELECTRIC_SMELTERY_2"] {
            let spec = crate::advanced_processing::machine(machine).unwrap();
            assert!(
                crate::advanced_processing::next(
                    &host,
                    spec,
                    &slots[..6],
                    Settings::default(),
                    false
                )
                .is_none()
            );
        }
    }

    #[test]
    fn carbonado_uses_pressure_chamber_diamond_and_full_smeltery() {
        use crate::items::{CARBON_CHUNK, CARBONADO, RAW_CARBONADO, SYNTHETIC_DIAMOND};

        assert_eq!(PRESSING.len(), 2);
        assert_eq!(PRESSING[0].input.kind, CARBON_CHUNK);
        assert_eq!(PRESSING[0].output.kind, SYNTHETIC_DIAMOND);
        assert_eq!(PRESSING[1].input.kind, RAW_CARBONADO);
        assert_eq!(PRESSING[1].output.kind, CARBONADO);

        let raw_recipe = SMELTING
            .iter()
            .find(|recipe| recipe.output.kind == RAW_CARBONADO)
            .unwrap();
        assert!(!makeshift_recipe(raw_recipe));
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:diamond",
                    "minecraft:player_head",
                    "minecraft:glass_pane",
                ]
                .map(|name| Identifier::parse(name).unwrap()),
            )
            .unwrap();
        let mut slots = std::array::from_fn(|_| None);
        slots[0] = Kind::Vanilla("minecraft:diamond").stack(&host, 1);
        slots[1] = CARBON_CHUNK.stack(&host, 1);
        slots[2] = Kind::Vanilla("minecraft:glass_pane").stack(&host, 1);
        assert!(!matches_smelting_inputs(&host, &slots, raw_recipe));
        slots[0] = SYNTHETIC_DIAMOND.stack(&host, 1);
        assert!(matches_smelting_inputs(&host, &slots, raw_recipe));
    }

    #[test]
    fn lead_progression_from_gravel_to_output_chest_has_all_required_recipes() {
        use crate::items::{LEAD_DUST, LEAD_INGOT, OUTPUT_CHEST};
        use crate::recipes::PAN_DROPS;

        assert!(
            PAN_DROPS
                .iter()
                .any(|&(weight, item)| weight == 35 && item == SIFTED_ORE)
        );
        assert_eq!(
            WASHER_DUSTS
                .iter()
                .filter(|&&item| item == LEAD_DUST)
                .count(),
            1
        );

        let recipe = SMELTING
            .iter()
            .find(|recipe| recipe.output.kind == LEAD_INGOT)
            .unwrap();
        assert!(makeshift_recipe(recipe));
        assert!(matches!(recipe.inputs, [input] if input.kind == LEAD_DUST && input.count == 1));

        let chest = CRAFTING
            .iter()
            .find(|recipe| recipe.output.kind == OUTPUT_CHEST)
            .unwrap();
        assert_eq!(
            chest
                .inputs
                .iter()
                .filter(|&&input| input == Some(LEAD_INGOT))
                .count(),
            5
        );
        assert_eq!(chest.research.cost, 20);
    }

    #[test]
    fn makeshift_smeltery_copies_only_single_dust_inputs() {
        let recipes = paper_smeltery_recipes();
        assert_eq!(recipes.len(), ALLOY_RECIPES.len() + smelting().count());
        assert_eq!(
            recipes
                .iter()
                .map(|recipe| recipe.output.kind.id())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            recipes.len()
        );
        assert!(
            recipes
                .windows(2)
                .all(|pair| pair[0].inputs.len() >= pair[1].inputs.len())
        );
        assert_eq!(
            recipes
                .iter()
                .filter(|recipe| makeshift_recipe(recipe))
                .map(|recipe| recipe.output.kind.id())
                .collect::<Vec<_>>(),
            [
                "minecraft:iron_ingot",
                "COPPER_INGOT",
                "TIN_INGOT",
                "SILVER_INGOT",
                "LEAD_INGOT",
                "ALUMINUM_INGOT",
                "ZINC_INGOT",
                "MAGNESIUM_INGOT",
                "GOLD_4K"
            ]
        );
    }

    #[test]
    fn output_merges_before_using_empty_slots() {
        let (mut host, dispenser) = dispenser();
        let powder = BLAZE_POWDER.stack(&host, 62).unwrap();
        set_slot(&mut host, 4, powder);

        let output = BLAZE_POWDER.stack(&host, 4).unwrap();
        let result = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
            (deposit_stack(host, tx, dispenser, &output, 4) == 0)
                .then_some(())
                .ok_or(Refusal::NoOutputSpace)
        });

        assert!(result.is_ok());
        let slots = dispenser.slots(&mut host);
        assert_eq!(slots[4].as_ref().unwrap().count(), 64);
        assert_eq!(slots[0].as_ref().unwrap().count(), 2);
    }

    #[test]
    fn failed_output_rolls_back_a_partial_stack_merge() {
        let (mut host, dispenser) = dispenser();
        let filler = BLAZE_ROD.stack(&host, 64).unwrap();
        for slot in 0..9 {
            set_slot(&mut host, slot, filler.clone());
        }
        let powder = BLAZE_POWDER.stack(&host, 63).unwrap();
        set_slot(&mut host, 4, powder);

        let output = BLAZE_POWDER.stack(&host, 4).unwrap();
        let result = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
            (deposit_stack(host, tx, dispenser, &output, 4) == 0)
                .then_some(())
                .ok_or(Refusal::NoOutputSpace)
        });

        assert!(matches!(result, Err(Refusal::NoOutputSpace)));
        let slots = dispenser.slots(&mut host);
        assert_eq!(slots[4].as_ref().unwrap().count(), 63);
        assert_eq!(slots[0].as_ref().unwrap().count(), 64);
    }

    #[test]
    fn shaped_output_preview_requires_one_slot_after_returning_containers() {
        let (host, _) = dispenser();
        let rod = BLAZE_ROD.stack(&host, 64).unwrap();
        let powder = BLAZE_POWDER.stack(&host, 63).unwrap();
        let milk = Kind::Vanilla("minecraft:milk_bucket")
            .stack(&host, 1)
            .unwrap();
        let mut slots = std::array::from_fn(|_| Some(rod.clone()));
        slots[0] = Some(milk);
        slots[1] = Some(powder.clone());
        slots[2] = Some(powder);
        let output = BLAZE_POWDER.stack(&host, 3).unwrap();
        assert!(matches!(shaped_dispenser_fits(&host, &slots, &output), Ok(false)));
        let output = BLAZE_POWDER.stack(&host, 2).unwrap();
        assert!(matches!(shaped_dispenser_fits(&host, &slots, &output), Ok(true)));
    }

    #[test]
    fn enhanced_workbench_returns_the_milk_bucket_without_losing_it_to_a_failed_output() {
        let (mut host, dispenser) = dispenser();
        let milk = Kind::Vanilla("minecraft:milk_bucket");
        let bucket = Kind::Vanilla("minecraft:bucket");
        let milk_stack = milk.stack(&host, 3).unwrap();
        set_slot(&mut host, 0, milk_stack.clone());
        let recipe = crafting()
            .find(|recipe| recipe.output.kind == crate::medical::HEAVY_CREAM)
            .unwrap();
        let input = dispenser.slots(&mut host);
        assert_eq!(recipe.inputs[0], Some(milk));
        let cream = recipe
            .output
            .kind
            .stack(&host, recipe.output.count)
            .unwrap();
        let result = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
            pay_crafting_inputs(host, tx, dispenser, &input, true)?;
            Err::<(), _>(Refusal::NoOutputSpace)
        });
        assert!(matches!(result, Err(Refusal::NoOutputSpace)));
        let restored = dispenser.slots(&mut host);
        assert_eq!(restored[0], Some(milk_stack));
        let result = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
            pay_crafting_inputs(host, tx, dispenser, &input, true)?;
            (deposit_stack(host, tx, dispenser, &cream, cream.count()) == 0)
                .then_some(())
                .ok_or(Refusal::NoOutputSpace)
        });
        assert!(result.is_ok());
        let slots = dispenser.slots(&mut host);
        assert!(bucket.matches(&host, slots[0].as_ref().unwrap()));
        assert_eq!(slots[0].as_ref().unwrap().count(), 1);
        assert_eq!(slots[1], Some(cream));
    }

    fn dispenser() -> (FakeHost, Dispenser) {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    BLAZE_ROD.id(),
                    BLAZE_POWDER.id(),
                    "minecraft:milk_bucket",
                    "minecraft:bucket",
                    "minecraft:snowball",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        host.level.block_entity(POSITION).with_items(9);
        let dispenser = Dispenser {
            level: host.level.level(),
            position: POSITION,
        };
        (host, dispenser)
    }

    fn set_slot(host: &mut FakeHost, slot: usize, stack: ItemStack) {
        host.level
            .block_entity(POSITION)
            .items
            .as_mut()
            .unwrap()
            .slots[slot] = Some(stack);
    }
}
