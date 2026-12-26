// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{ComponentId, ItemResource, ItemStack, ServerHost, Tag};

use crate::{
    advanced_processing::{Family, Machine, Plan},
    items::{
        ALUMINUM_DUST, ELECTRIC_MOTOR, HEATING_COIL, HeadTexture, Kind, REINFORCED_ALLOY_INGOT,
        STEEL_PLATE, item, text,
    },
    recipes::{CraftingRecipe, Research, Stack},
};

item!(AUTO_ANVIL, "iron_block", "Auto Anvil", "gray", None, None);
item!(
    AUTO_ANVIL_2,
    "iron_block",
    "Auto Anvil Mk.II",
    "gray",
    None,
    None
);
item!(
    DUCT_TAPE,
    "player_head",
    "Duct Tape",
    "dark_gray",
    None,
    Some(HeadTexture {
        profile: [1438171070, -750505663, -1845435093, 737968155],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvYjJmYWFjZWFiNjM4NGZmZjVlZDI0YmI0NGE0YWYyZjU4NGViMTM4MjcyOWVjZDkzYTUzNjlhY2ZkNjY1NCJ9fX0=",
    })
);

const REPAIRING: Research = Research {
    id: "auto_anvil",
    name: "Automatic Anvil",
    cost: 34,
};
const DUCT_TAPE_RESEARCH: Research = Research {
    id: "duct_tape",
    name: "Duct Tape",
    cost: 14,
};
pub(crate) const RESEARCHES: &[Research] = &[REPAIRING, DUCT_TAPE_RESEARCH];

pub(crate) const MACHINES: &[Machine] = &[
    Machine {
        item: AUTO_ANVIL,
        title: "Auto Anvil",
        family: Family::AutoAnvil,
        capacity: 128,
        cost: 12,
        speed: 1,
        research: &REPAIRING,
    },
    Machine {
        item: AUTO_ANVIL_2,
        title: "Auto Anvil Mk.II",
        family: Family::AutoAnvil,
        capacity: 256,
        cost: 16,
        speed: 1,
        research: &REPAIRING,
    },
];

const ANVIL: Kind = Kind::Vanilla("minecraft:anvil");
const IRON_BLOCK: Kind = Kind::Vanilla("minecraft:iron_block");
const SLIME: Kind = Kind::Vanilla("minecraft:slime_ball");
const WHITE_WOOL: Kind = Kind::Vanilla("minecraft:white_wool");
const PAPER: Kind = Kind::Vanilla("minecraft:paper");

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            Some(ALUMINUM_DUST),
            Some(ALUMINUM_DUST),
            Some(ALUMINUM_DUST),
            Some(SLIME),
            Some(WHITE_WOOL),
            Some(SLIME),
            Some(PAPER),
            Some(PAPER),
            Some(PAPER),
        ],
        output: Stack {
            kind: DUCT_TAPE,
            count: 2,
        },
        research: &DUCT_TAPE_RESEARCH,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(ANVIL),
            None,
            Some(REINFORCED_ALLOY_INGOT),
            Some(ELECTRIC_MOTOR),
            Some(REINFORCED_ALLOY_INGOT),
            Some(IRON_BLOCK),
            Some(IRON_BLOCK),
            Some(IRON_BLOCK),
        ],
        output: Stack {
            kind: AUTO_ANVIL,
            count: 1,
        },
        research: &REPAIRING,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(AUTO_ANVIL),
            None,
            Some(STEEL_PLATE),
            Some(HEATING_COIL),
            Some(STEEL_PLATE),
            Some(IRON_BLOCK),
            Some(IRON_BLOCK),
            Some(IRON_BLOCK),
        ],
        output: Stack {
            kind: AUTO_ANVIL_2,
            count: 1,
        },
        research: &REPAIRING,
    },
];

pub(crate) fn lore(id: &str) -> Option<Tag> {
    let empty = Tag::String("".into());
    if id == DUCT_TAPE.id() {
        return Some(Tag::List(vec![
            empty,
            text("You can repair Items using this", "white", false),
            text("in an Auto-Anvil", "white", false),
        ]));
    }
    let machine = MACHINES.iter().find(|machine| machine.item.id() == id)?;
    let (tier, color, percent) = if id == AUTO_ANVIL.id() {
        ("Advanced Machine", "gold", 10)
    } else {
        ("End-Game Machine", "dark_red", 25)
    };
    let power = Tag::compound([
        ("text", Tag::String("".into())),
        ("italic", Tag::Byte(0)),
        (
            "extra",
            Tag::List(vec![
                text("⇨ ", "dark_gray", false),
                text("⚡ ", "yellow", false),
                text(&format!("{} J/s", machine.cost * 2), "gray", false),
            ]),
        ),
    ]);
    let factor = Tag::compound([
        ("text", Tag::String("".into())),
        ("italic", Tag::Byte(0)),
        (
            "extra",
            Tag::List(vec![
                text("⇨ ", "dark_gray", false),
                text(&format!("Repair Factor: {percent}%"), "gray", false),
            ]),
        ),
    ]);
    Some(Tag::List(vec![
        empty,
        text(tier, color, false),
        factor,
        power,
    ]))
}

pub(crate) fn next(
    host: &dyn ServerHost,
    machine: &Machine,
    inputs: &[Option<ItemStack>],
) -> Option<Plan> {
    let [Some(first), Some(second)] = inputs else {
        return None;
    };
    let items = [first, second];
    let divisor = match machine.item {
        AUTO_ANVIL => 10,
        AUTO_ANVIL_2 => 4,
        _ => return None,
    };

    let damage_id = ComponentId::new("minecraft:damage")?;
    for (slot, item) in items.into_iter().enumerate() {
        // Bukkit's Material.getMaxDurability uses the material's prototype.
        let Some(maximum) = host.max_damage(item.item()).filter(|&value| value != 0) else {
            continue;
        };
        // Damageable.getDamage reads the effective damage, including the
        // prototype value unless this stack explicitly removed it.
        let resource = ItemResource::of(item);
        let damage = crate::items::effective_damage(host, &resource)?;
        if damage == 0 {
            continue;
        }
        let tape = items[1 - slot];
        // AutoAnvil checks isItemSimilar(..., true, false). Recognize an
        // intact pre-PDC template, but never a renamed or conflicting head.
        if !DUCT_TAPE.matches_ingredient(host, tape) {
            return None;
        }
        let damage = damage.saturating_sub(maximum / divisor);
        // Elide a redundant override, but keep zero when clearing it would
        // bring back damage from a customized equipment prototype.
        let repaired = if damage == 0
            && host
                .item_default_component(item.item(), damage_id.as_str())
                .is_none()
        {
            resource.without_component(host, &damage_id)
        } else {
            resource
                .with_component(host, &damage_id, Tag::Int(i32::try_from(damage).ok()?))
                .ok()?
        }
        .to_stack(1)?;
        return Some(Plan {
            registered: None,
            // AutoAnvil's MachineRecipe lists tape first regardless of the menu layout.
            consumed: vec![(1 - slot, tape.clone(), 1), (slot, item.clone(), 1)],
            outputs: vec![repaired],
            work_ticks: 60,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Compound, Identifier, testing::FakeHost};

    #[test]
    fn anvil_ingredients_keep_tape_first_and_debit_the_original_slots() {
        let mut host = FakeHost::new();
        let tool_id = "minecraft:shears";
        host.registries
            .resolve_items([tool_id, DUCT_TAPE.material()].map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host.registries
            .item_component(tool_id, "minecraft:max_damage", Tag::Int(238));
        let mut tool = Kind::Vanilla(tool_id).stack(&host, 1).unwrap();
        tool.set_damage(60);
        let tape = DUCT_TAPE.stack(&host, 5).unwrap();
        for machine in MACHINES {
            for tape_slot in 0..2 {
                let mut inputs = [None, None];
                inputs[tape_slot] = Some(tape.clone());
                inputs[1 - tape_slot] = Some(tool.clone());
                let plan = next(&host, machine, &inputs).unwrap();
                assert_eq!(
                    plan.consumed,
                    [
                        (tape_slot, tape.clone(), 1),
                        (1 - tape_slot, tool.clone(), 1)
                    ]
                );
                for (slot, original, amount) in plan.consumed {
                    assert_eq!(inputs[slot].as_ref(), Some(&original));
                    assert_eq!(
                        original.count() - amount,
                        if slot == tape_slot { 4 } else { 0 }
                    );
                }
                assert_eq!(plan.outputs.len(), 1);
                assert_eq!(plan.outputs[0].item(), tool.item());
                assert_eq!(plan.outputs[0].count(), 1);
            }
        }
    }

    #[test]
    fn anvil_repairs_inherited_damage_and_preserves_an_explicit_zero_across_saves() {
        let mut host = FakeHost::new();
        let tool = "minecraft:shears";
        host.registries
            .resolve_items([tool, DUCT_TAPE.material()].map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host.registries
            .item_component(tool, "minecraft:max_damage", Tag::Int(238))
            .item_component(tool, "minecraft:damage", Tag::Long(35));
        let mut shears = Kind::Vanilla(tool).stack(&host, 1).unwrap();
        let data = Compound::from([(
            "minecraft:custom_name".into(),
            Tag::String("Clipper".into()),
        )]);
        shears.set_components(data.clone()).unwrap();
        let tape = DUCT_TAPE.stack(&host, 3).unwrap();
        let repair = |machine, tool| next(&host, machine, &[Some(tool), Some(tape.clone())]);
        let partly = repair(&MACHINES[0], shears.clone()).unwrap();
        assert_eq!(partly.outputs[0].damage_component(), Some(12));
        for mut damaged in [shears.clone(), partly.outputs[0].clone()] {
            let plan = repair(&MACHINES[1], damaged.clone()).unwrap();
            assert_eq!(
                plan.consumed,
                [(1, tape.clone(), 1), (0, damaged.clone(), 1)]
            );
            let fixed =
                ItemStack::from_nbt(&host, &plan.outputs[0].to_nbt(&host).unwrap()).unwrap();
            assert_eq!(fixed.damage_component(), Some(0));
            assert_eq!(fixed.components().unwrap().as_nbt(), &data);
            assert!(repair(&MACHINES[0], fixed).is_none());
            damaged.clear_damage();
            assert!(repair(&MACHINES[1], damaged).is_none());
        }
        shears.set_damage(58);
        let exact = repair(&MACHINES[0], shears).unwrap();
        assert_eq!(exact.outputs[0].damage_component(), None);
    }

    #[test]
    fn auto_anvil_repairs_with_legacy_tape_but_rejects_partial_or_conflicting_heads() {
        let mut host = FakeHost::new();
        let tool_id = "minecraft:shears";
        host.registries
            .resolve_items([tool_id, DUCT_TAPE.material()].map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host.registries
            .item_component(tool_id, "minecraft:max_damage", Tag::Int(238));
        let mut tool = Kind::Vanilla(tool_id).stack(&host, 1).unwrap();
        tool.set_damage(60);
        let stock = DUCT_TAPE
            .guide_stack(&host, 3, crate::guide::Language::ENGLISH)
            .unwrap();
        let mut legacy = stock.components().unwrap().as_nbt().clone();
        legacy.remove(&"minecraft:custom_data".into());
        let head = |parts| {
            let mut tape = ItemStack::new(stock.item(), 3).unwrap();
            tape.set_components(parts).unwrap();
            tape
        };
        let tape = head(legacy.clone());
        assert!(crate::items::item_id(&tape).is_none());
        for (machine, remaining) in MACHINES.iter().zip([37, 1]) {
            let inputs = [Some(tool.clone()), Some(tape.clone())];
            let plan = next(&host, machine, &inputs).unwrap();
            assert_eq!(plan.consumed, [(1, tape.clone(), 1), (0, tool.clone(), 1)]);
            assert_eq!(plan.outputs[0].damage_component(), Some(remaining));
            let mut wrong_id = legacy.clone();
            wrong_id.insert(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("CARGO_MOTOR"),
            );
            let mut missing_lore = legacy.clone();
            missing_lore.remove(&"minecraft:lore".into());
            let mut model = legacy.clone();
            model.insert("minecraft:custom_model_data".into(), Tag::Int(17));
            for invalid in [wrong_id, missing_lore, model] {
                assert!(next(&host, machine, &[Some(head(invalid)), Some(tool.clone())]).is_none());
            }
        }
    }

    #[test]
    fn repair_uses_paper_material_durability_and_keeps_item_components() {
        let mut host = FakeHost::new();
        let materials = [
            "minecraft:diamond_pickaxe",
            "minecraft:shears",
            "minecraft:player_head",
        ];
        host.registries
            .resolve_items(materials.map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host.registries
            .item_component(materials[0], "minecraft:max_damage", Tag::Int(1561))
            .item_component(materials[1], "minecraft:max_damage", Tag::Int(238));
        let tape = DUCT_TAPE.stack(&host, 16).unwrap();
        let components = Compound::from([
            ("minecraft:repair_cost".into(), Tag::Int(17)),
            (
                "minecraft:unbreakable".into(),
                Tag::Compound(Compound::new()),
            ),
            (
                "minecraft:enchantments".into(),
                Tag::compound([("minecraft:mending", Tag::Int(1))]),
            ),
        ]);
        for (material, repairs) in [
            (materials[0], [Some(45), None]),
            (materials[1], [Some(178), Some(142)]),
        ] {
            let tool = Kind::Vanilla(material).stack(&host, 1).unwrap();
            let mut damaged = tool.clone();
            damaged.set_damage(201);
            damaged.apply_components(&components).unwrap();
            for (machine, damage) in MACHINES.iter().zip(repairs) {
                let inputs = [Some(tape.clone()), Some(damaged.clone())];
                let plan = next(&host, machine, &inputs).unwrap();
                assert_eq!(plan.work_ticks, 60);
                assert_eq!(
                    plan.consumed,
                    [(0, tape.clone(), 1), (1, damaged.clone(), 1)]
                );
                assert_eq!(plan.outputs[0].damage_component(), damage);
                assert_eq!(plan.outputs[0].components().unwrap().as_nbt(), &components);
            }
            assert!(next(&host, &MACHINES[0], &[Some(tool), Some(tape.clone())]).is_none());
        }
        let vanilla_head = Kind::Vanilla("minecraft:player_head")
            .stack(&host, 1)
            .unwrap();
        assert!(!DUCT_TAPE.matches(&host, &vanilla_head));
    }
}
