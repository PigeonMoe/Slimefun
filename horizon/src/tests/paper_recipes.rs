// SPDX-License-Identifier: GPL-3.0-only

use crate::{ancient_altar, armor_forge, items::Kind, rainbow, recipes, soulbound_gear};
use std::collections::BTreeMap;

fn cell(kind: Option<Kind>) -> String {
    match kind {
        None => "-".into(),
        Some(Kind::Potion(potion)) => format!("potion:{potion}"),
        Some(item) => item.id().to_owned(),
    }
}

// The fixture comes from the Java constructors, not the Rust guide or its
// display recipes. Compare station, identity, amount and every occupied or
// empty slot. Other recipes are generated dynamically by the Paper setup.
#[test]
fn paper_nine_slot_recipes_match_the_live_crafting_registries() {
    let mut registry = BTreeMap::new();
    let stations = recipes::crafting()
        .map(|recipe| ("ENHANCED_CRAFTING_TABLE", recipe))
        .chain(recipes::magic_crafting().map(|recipe| ("MAGIC_WORKBENCH", recipe)))
        .chain(
            armor_forge::RECIPES
                .iter()
                .map(|recipe| ("ARMOR_FORGE", recipe)),
        )
        .chain(
            ancient_altar::CRAFTING
                .iter()
                .chain(armor_forge::ALTAR_RECIPES)
                .chain(rainbow::ALTAR_RECIPES)
                .chain(soulbound_gear::ALTAR_RECIPES)
                .map(|recipe| ("ANCIENT_ALTAR", recipe)),
        );
    for (station, recipe) in stations {
        let key = (station, recipe.output.kind.id());
        registry
            .entry(key)
            .or_insert_with(Vec::new)
            .push((recipe.output.count.to_string(), recipe.inputs.map(cell)));
    }
    let mut checked = 0;
    let mut differences = Vec::new();
    for line in include_str!("../../tools/fixtures/paper-recipes.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [station, output, amount, inputs @ ..] = fields.as_slice() else {
            panic!("malformed fixture row {line}");
        };
        assert_eq!(inputs.len(), 9, "{output}");
        let candidates = registry.get(&(*station, *output));
        if !candidates.is_some_and(|rows| {
            rows.iter()
                .any(|(count, grid)| count == amount && grid.as_slice() == inputs)
        }) {
            differences.push(format!("{line} expected, found {candidates:?}"));
        }
        checked += 1;
    }
    assert!(checked >= 424);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

// RecipeType.getRecipeInputList sorts stably by the number of non-empty
// entries. Smelteries and their electric derivatives rely on this order.
#[test]
fn paper_smeltery_priority_quantities_and_repeated_ingredients_match() {
    let mut expected = include_str!("../../tools/fixtures/paper-smelting.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect::<Vec<_>>();
    expected.sort_by_key(|line| std::cmp::Reverse(line.split('\t').count()));
    assert!(expected.len() >= 43);
    let recipes = recipes::paper_smeltery_recipes();
    assert_eq!(recipes.len(), expected.len());
    for (recipe, line) in recipes.iter().zip(expected) {
        let output = recipe.output;
        let mut fields = line.split('\t');
        assert_eq!(fields.next(), Some("SMELTERY"));
        assert_eq!(fields.next(), Some(output.kind.id()), "priority of {line}");
        assert_eq!(fields.next().unwrap().parse::<u32>().unwrap(), output.count);
        let actual = recipe
            .inputs
            .iter()
            .map(|stack| {
                assert_eq!(stack.count, 1, "{line}");
                stack.kind.id()
            })
            .collect::<Vec<_>>();
        assert_eq!(fields.collect::<Vec<_>>(), actual, "{line}");
    }
}
