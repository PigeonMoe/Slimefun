// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{Compound, Host, Identifier, ItemStack, Tag};

use crate::{
    advanced_processing::{self, Family},
    factory::{self, dust_to_ingot_recipes, enabled_singles, ore_crushing},
    hologram_projector::colored_lore,
    items::{self, Kind},
    machine::Settings,
    network_runtime::MachineRecipes,
    recipes::{self, SingleRecipe, Stack},
    thermal_machines,
};

mod fuel;
mod resources;

type DisplayItems = Vec<Option<ItemStack>>;

pub(super) fn label(id: &str, language: super::Language) -> &'static str {
    let (key, chinese) = match id {
        "GEO_MINER" => ("miner", "此采矿机可以获得的资源"),
        "GOLD_PAN" | "NETHER_GOLD_PAN" => ("gold-pan", "你可以获得的资源"),
        "CLIMBING_PICK" => ("climbing-pick", "你可以攀爬的平面"),
        _ if fuel::has_fuels(id) => ("generator", "可用的燃料类型"),
        _ => ("machine", "此机器可用的合成配方"),
    };
    if language == super::Language::CHINESE {
        chinese
    } else {
        language.message(&format!("tooltips.recipes.{key}"))
    }
}

pub(super) fn entries(
    host: &dyn Host,
    id: &str,
    settings: Settings,
    registered: Option<&MachineRecipes>,
) -> DisplayItems {
    if let Some(machine) = advanced_processing::machine(id) {
        match machine.family {
            Family::CarbonPress | Family::Freezer | Family::AutoDrier => {
                return thermal(host, machine, settings);
            }
            Family::Smeltery => {
                return if enabled("SMELTERY") {
                    smeltery(host, true)
                } else {
                    Vec::new()
                };
            }
            Family::FoodComposter => {
                let mut items = Vec::new();
                for crop in crate::food_machines::PRODUCE {
                    pair(
                        host,
                        &mut items,
                        stack(crop.food, 1),
                        stack(crop.fertilizer, 2),
                    );
                }
                return items;
            }
            Family::Refinery => {
                return single(
                    host,
                    stack(crate::heated_pressure::BUCKET_OF_OIL, 1),
                    stack(crate::fuel_generators::BUCKET_OF_FUEL, 1),
                );
            }
            // AContainer shows only recipes with one input. These machines have custom
            // findNextRecipe implementations or exclusively have multiple inputs.
            _ => {}
        }
    }
    match id {
        "GRIND_STONE" => singles(host, enabled_singles(recipes::GRINDING.iter().copied())),
        "ORE_CRUSHER" => singles(host, ore_crushing(settings)),
        "COMPRESSOR" => singles(host, enabled_singles(recipes::COMPRESSING.iter().copied())),
        "JUICER" => singles(host, enabled_singles(recipes::JUICING.iter().copied())),
        "PRESSURE_CHAMBER" => singles(host, enabled_singles(recipes::PRESSING.iter().copied())),
        "ORE_WASHER" => ore_washer(host),
        "COMPOSTER" => composter(host),
        "SMELTERY" => smeltery(host, false),
        "MAKESHIFT_SMELTERY" if enabled("SMELTERY") => singles(host, dust_to_ingot_recipes()),
        "ELECTRIC_PRESS" | "ELECTRIC_PRESS_2" => singles(
            host,
            crate::electric_processing::PRESSING
                .iter()
                .map(|recipe| recipe.recipe),
        ),
        "ELECTRIC_INGOT_FACTORY" | "ELECTRIC_INGOT_FACTORY_2" | "ELECTRIC_INGOT_FACTORY_3"
            if enabled("SMELTERY") =>
        {
            singles(host, dust_to_ingot_recipes())
        }
        "ELECTRIC_INGOT_PULVERIZER" => {
            singles(host, factory::ingot_pulverizer_recipes(enabled("SMELTERY")))
        }
        "ELECTRIC_ORE_GRINDER" | "ELECTRIC_ORE_GRINDER_2" | "ELECTRIC_ORE_GRINDER_3" => {
            let mut source: Vec<_> = factory::grinder_recipes(settings).collect();
            if !settings.legacy_ore_grinder {
                source.sort_by_key(|recipe| std::cmp::Reverse(recipe.input.count));
            }
            singles(host, source)
        }
        "ELECTRIC_FURNACE" | "ELECTRIC_FURNACE_2" | "ELECTRIC_FURNACE_3" => registered
            .into_iter()
            .flat_map(|recipes| recipes.furnaces.display_recipes())
            .flat_map(|(input, result)| [ItemStack::new(input, 1), Some(result.clone())])
            .collect(),
        "HEATED_PRESSURE_CHAMBER" | "HEATED_PRESSURE_CHAMBER_2" => singles(
            host,
            crate::heated_pressure::RECIPES.iter().filter_map(|recipe| {
                let [input] = *recipe.inputs else { return None };
                Some(SingleRecipe {
                    input,
                    output: recipe.output,
                    registered_by_output: false,
                })
            }),
        ),
        "OIL_PUMP" => single(
            host,
            vanilla("minecraft:bucket", 1),
            stack(crate::heated_pressure::BUCKET_OF_OIL, 1),
        ),
        "PRODUCE_COLLECTOR" => produce_collector(host),
        _ if fuel::has_fuels(id) => {
            fuel::entries(host, id, registered.map(|recipes| &recipes.fuels))
        }
        _ => resources::entries(host, id, settings),
    }
}

const fn stack(kind: Kind, count: u32) -> Stack {
    Stack { kind, count }
}

const fn vanilla(id: &'static str, count: u32) -> Stack {
    stack(Kind::Vanilla(id), count)
}

fn item(host: &dyn Host, stack: Stack) -> Option<ItemStack> {
    stack.kind.stack(host, stack.count)
}

fn pair(host: &dyn Host, items: &mut DisplayItems, input: Stack, output: Stack) {
    items.extend([item(host, input), item(host, output)]);
}

fn single(host: &dyn Host, input: Stack, output: Stack) -> DisplayItems {
    vec![item(host, input), item(host, output)]
}

fn singles(host: &dyn Host, recipes: impl IntoIterator<Item = SingleRecipe>) -> DisplayItems {
    recipes
        .into_iter()
        .flat_map(|recipe| [item(host, recipe.input), item(host, recipe.output)])
        .collect()
}

fn kinds_in_tag(host: &dyn Host, tag: &str, count: u32) -> Vec<ItemStack> {
    let tags = host.tags();
    let Some(tag) = Identifier::parse(tag).ok().and_then(|id| tags.key(&id)) else {
        return Vec::new();
    };
    tags.blocks(tag)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|block| host.item_key(&Identifier::parse(&block.id(host)).ok()?))
        .filter_map(|item| ItemStack::new(item, count))
        .collect()
}

fn with_lore(mut item: ItemStack, lore: &[&str]) -> Option<ItemStack> {
    item.apply_components(&Compound::from([(
        "minecraft:lore".into(),
        Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
    )]))
    .ok()?;
    Some(item)
}

fn enabled(id: &str) -> bool {
    crate::availability::globally_enabled(id)
}

fn thermal(
    host: &dyn Host,
    machine: &advanced_processing::Machine,
    settings: Settings,
) -> DisplayItems {
    let use_vanilla_ratios = machine.family == Family::Freezer
        && settings.freezer_use_vanilla_ratios[(machine.speed - 1) as usize];
    let mut items = Vec::new();
    for recipe in thermal_machines::recipes(machine.family, use_vanilla_ratios) {
        let [input] = *recipe.inputs else { continue };
        if let Some(&output) = recipe.outputs.last() {
            pair(host, &mut items, input, output);
        }
    }
    if machine.family == Family::AutoDrier {
        for (tag, count) in [("minecraft:saplings", 2), ("minecraft:leaves", 1)] {
            for input in kinds_in_tag(host, tag, 1) {
                items.extend([Some(input), item(host, vanilla("minecraft:stick", count))]);
            }
        }
    }
    items
}

fn ore_washer(host: &dyn Host) -> DisplayItems {
    let sifted = stack(items::SIFTED_ORE, 1);
    let mut items = vec![];
    for dust in [items::IRON_DUST, items::GOLD_DUST] {
        if enabled(dust.id()) {
            pair(host, &mut items, sifted, stack(dust, 1));
        }
    }
    if enabled(items::SALT.id()) {
        pair(
            host,
            &mut items,
            vanilla("minecraft:sand", 1),
            stack(items::SALT, 1),
        );
    }
    // SlimefunItemSetup registers the potential dusts and stone chunk as menu recipes.
    for result in [
        items::COPPER_DUST,
        items::TIN_DUST,
        items::SILVER_DUST,
        items::LEAD_DUST,
        items::ALUMINUM_DUST,
        items::ZINC_DUST,
        items::MAGNESIUM_DUST,
        items::STONE_CHUNK,
    ] {
        if enabled(result.id()) {
            pair(host, &mut items, sifted, stack(result, 1));
        }
    }
    items.extend(singles(
        host,
        enabled_singles(recipes::WASHING.iter().copied()),
    ));
    items
}

fn composter(host: &dyn Host) -> DisplayItems {
    let mut items = Vec::new();
    for tag in ["minecraft:leaves", "minecraft:saplings"] {
        for input in kinds_in_tag(host, tag, 8) {
            items.extend([Some(input), item(host, vanilla("minecraft:dirt", 1))]);
        }
    }
    for (material, count, result) in crate::composter::MATERIAL_RECIPES {
        pair(
            host,
            &mut items,
            vanilla(material, *count),
            vanilla(result, 1),
        );
    }
    items
}

fn smeltery(host: &dyn Host, electric: bool) -> DisplayItems {
    let other = advanced_processing::registered_smeltery_recipes().filter_map(|recipe| {
        let [input] = *recipe.inputs else { return None };
        Some(SingleRecipe {
            input,
            output: recipe.output,
            registered_by_output: true,
        })
    });
    if electric {
        singles(host, other)
    } else {
        let mut source: Vec<_> = dust_to_ingot_recipes().collect();
        // The vanilla quartz recipe is registered after the gold carats.
        source.extend(other);
        singles(host, source)
    }
}

fn produce_collector(host: &dyn Host) -> DisplayItems {
    let mut items = Vec::new();
    for (container, animal, product) in [
        (
            "minecraft:bucket",
            "&f附近需要有&b牛",
            "minecraft:milk_bucket",
        ),
        (
            "minecraft:bucket",
            "&f附近需要有&b山羊",
            "minecraft:milk_bucket",
        ),
        (
            "minecraft:bowl",
            "&f附近需要有&b哞菇",
            "minecraft:mushroom_stew",
        ),
    ] {
        items.extend([
            item(host, vanilla(container, 1)).and_then(|item| with_lore(item, &[animal])),
            item(host, vanilla(product, 1)),
        ]);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::testing::FakeHost;

    #[test]
    fn electric_recipes_share_guide_order_yields_and_disabled_ingredients() {
        // A reload changes global item settings for every player on the server.
        const CHILD: &str = "SLIMEFUN_ELECTRIC_RECIPE_TEST";
        if std::env::var_os(CHILD).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "guide::processing::tests::electric_recipes_share_guide_order_yields_and_disabled_ingredients"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && log.contains("1 passed"),
                "{log}{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        mod_api::__private::initialize().unwrap();
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:coal_ore",
                    "minecraft:coal",
                    "minecraft:raw_gold",
                    "minecraft:glowstone_dust",
                    "minecraft:gunpowder",
                    "minecraft:iron_ingot",
                    "minecraft:quartz_block",
                    "minecraft:firework_star",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        for double_ores in [false, true] {
            let settings = Settings {
                double_ores,
                ..Settings::default()
            };
            let rows = entries(&host, "ELECTRIC_ORE_GRINDER", settings, None);
            let offset = |material: &str| {
                rows.chunks_exact(2)
                    .position(|pair| {
                        pair[0]
                            .as_ref()
                            .is_some_and(|stack| stack.item().id(&host) == material)
                    })
                    .unwrap()
                    * 2
            };
            let coal = offset("minecraft:coal_ore");
            let gold = offset("minecraft:raw_gold");
            assert!(coal < gold);
            assert_eq!(
                rows[coal + 1].as_ref().unwrap().count(),
                1 + u32::from(double_ores)
            );
            assert_eq!(rows[gold + 1].as_ref().unwrap().count(), 1);
        }
        let factory_items = || entries(&host, "ELECTRIC_INGOT_FACTORY", Settings::default(), None);
        let silicon = |machine: &str| {
            let settings = Settings::default();
            let rows = entries(&host, machine, settings, None);
            let shown = rows
                .iter()
                .flatten()
                .any(|stack| items::SILICON.matches(&host, stack));
            let inputs = [Kind::Vanilla("minecraft:quartz_block").stack(&host, 1)];
            let produces = advanced_processing::next(
                &host,
                advanced_processing::machine(machine).unwrap(),
                &inputs,
                settings,
                false,
            )
            .is_some_and(|plan| items::SILICON.matches(&host, &plan.outputs[0]));
            (shown, produces)
        };
        assert_eq!(silicon("ELECTRIC_SMELTERY"), (true, true));
        assert_eq!(silicon("ELECTRIC_SMELTERY_2"), (true, true));
        assert!(items::IRON_DUST.matches(&host, factory_items()[0].as_ref().unwrap()));
        crate::availability::configure(
            &r#"
                item-settings.IRON_DUST.enabled = false
                item-settings.GOLD_DUST.enabled = false
                item-settings.ALUMINUM_INGOT.enabled = false
                item-settings.SILICON.enabled = false
            "#
            .parse()
            .unwrap(),
        );
        assert_eq!(silicon("ELECTRIC_SMELTERY"), (false, false));
        assert_eq!(silicon("ELECTRIC_SMELTERY_2"), (false, false));
        assert_eq!(factory_items().len(), 14);
        assert!(dust_to_ingot_recipes().all(|recipe| recipe.input.kind != items::IRON_DUST));
        assert!(dust_to_ingot_recipes().all(|recipe| recipe.output.kind != items::ALUMINUM_INGOT));
        // The 4K gold recipe is registered by its output. Existing gold dust
        // still smelts when new dust can no longer be made by the crusher.
        assert!(dust_to_ingot_recipes().any(|recipe| recipe.input.kind == items::GOLD_DUST));
        let disabled = [items::IRON_DUST, items::GOLD_DUST];
        assert!(
            factory::grinder_recipes(Settings::default())
                .all(|recipe| !disabled.contains(&recipe.output.kind))
        );
        let reversed: Vec<_> = factory::ingot_pulverizer_recipes(true).collect();
        assert_eq!(reversed.len(), 9);
        // The pulverizer's two independent built-in recipes are still present.
        assert_eq!(
            reversed[0].input.kind,
            Kind::Vanilla("minecraft:gold_ingot")
        );
        assert_eq!(reversed[0].output.kind, items::GOLD_DUST);
    }

    #[test]
    fn freezer_uses_configured_ice_ratios_and_displays_the_frozen_result() {
        mod_api::__private::initialize().unwrap();
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:ice",
                    "minecraft:packed_ice",
                    "minecraft:blue_ice",
                    "minecraft:water_bucket",
                    "minecraft:lava_bucket",
                    "minecraft:obsidian",
                    "minecraft:bucket",
                    "minecraft:player_head",
                    "minecraft:snow_block",
                    "minecraft:magma_cream",
                    "minecraft:magma_block",
                    "minecraft:slime_ball",
                    "minecraft:slime_block",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let settings = Settings {
            freezer_use_vanilla_ratios: [false, true, false],
            ..Settings::default()
        };
        let standard = entries(&host, "FREEZER", settings, None);
        let vanilla = entries(&host, "FREEZER_2", settings, None);
        assert_eq!(standard.len(), 16);
        assert_eq!(standard[0].as_ref().unwrap().count(), 1);
        assert_eq!(vanilla[0].as_ref().unwrap().count(), 9);
        assert_eq!(
            vanilla[4].as_ref().unwrap().item().id(&host),
            "minecraft:water_bucket"
        );
        assert_eq!(
            vanilla[5].as_ref().unwrap().item().id(&host),
            "minecraft:ice"
        );
        assert_eq!(
            vanilla[7].as_ref().unwrap().item().id(&host),
            "minecraft:obsidian"
        );
    }
}
