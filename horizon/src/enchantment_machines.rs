// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{ComponentId, Compound, Host, Identifier, ItemResource, ItemStack, ServerHost, Tag};
use serde_json::{Value, json};

use crate::{
    advanced_processing::{Family, Machine, Plan},
    items::{
        CARBONADO, ELECTRIC_MOTOR, Kind, LEAD_INGOT, REINFORCED_PLATE, SYNTHETIC_DIAMOND, item,
    },
    network_recipes::{BIG_CAPACITOR, BLISTERING_INGOT_3, HARDENED_GLASS},
    recipes::{CraftingRecipe, Research, Stack},
};

#[path = "enchantment_settings.rs"]
mod settings;

use settings::{MachineRules, Rules};
pub(crate) use settings::{configure, default_config};

pub(crate) fn allows_enchanting(stack: &ItemStack) -> bool {
    settings::with_rules(|rules| rules.allows_item(stack, Family::AutoEnchanter))
}

item!(
    AUTO_ENCHANTER,
    "enchanting_table",
    "Auto Enchanter",
    "dark_purple",
    None,
    None
);
item!(
    AUTO_ENCHANTER_2,
    "enchanting_table",
    "Auto Enchanter - II",
    "dark_purple",
    None,
    None
);
item!(
    AUTO_DISENCHANTER,
    "enchanting_table",
    "Auto Disenchanter",
    "dark_purple",
    None,
    None
);
item!(
    AUTO_DISENCHANTER_2,
    "enchanting_table",
    "Auto Disenchanter - II",
    "dark_purple",
    None,
    None
);
item!(
    WITHER_PROOF_OBSIDIAN,
    "obsidian",
    "Wither-Proof Obsidian",
    "dark_purple",
    None,
    None
);
item!(
    WITHER_PROOF_GLASS,
    "purple_stained_glass",
    "Wither-Proof Glass",
    "dark_purple",
    None,
    None
);

const ENCHANTING: Research = Research {
    id: "auto_enchanting",
    name: "Automatic Enchanting and Disenchanting",
    cost: 24,
};
const ADVANCED_ENCHANTING: Research = Research {
    id: "medium_tier_auto_enchanting",
    name: "Fast Automatic Enchanting and Disenchanting",
    cost: 48,
};
const WITHER_PROOF: Research = Research {
    id: "wither_proof_obsidian",
    name: "Wither-Proof Obsidian",
    cost: 21,
};
const GLASS_PROTECTION: Research = Research {
    id: "wither_proof_glass",
    name: "Wither-Proof Glass",
    cost: 20,
};
pub(crate) const RESEARCHES: &[Research] = &[
    ENCHANTING,
    ADVANCED_ENCHANTING,
    WITHER_PROOF,
    GLASS_PROTECTION,
];

const fn machine(item: Kind, title: &'static str, family: Family, advanced: bool) -> Machine {
    let (capacity, cost, speed, research) = if advanced {
        (1024, 24, 3, &ADVANCED_ENCHANTING)
    } else {
        (128, 9, 1, &ENCHANTING)
    };
    Machine {
        item,
        title,
        family,
        capacity,
        cost,
        speed,
        research,
    }
}

pub(crate) const MACHINES: &[Machine] = &[
    machine(
        AUTO_ENCHANTER,
        "Auto Enchanter",
        Family::AutoEnchanter,
        false,
    ),
    machine(
        AUTO_ENCHANTER_2,
        "Auto Enchanter - II",
        Family::AutoEnchanter,
        true,
    ),
    machine(
        AUTO_DISENCHANTER,
        "Auto Disenchanter",
        Family::AutoDisenchanter,
        false,
    ),
    machine(
        AUTO_DISENCHANTER_2,
        "Auto Disenchanter - II",
        Family::AutoDisenchanter,
        true,
    ),
];

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    fn line(parts: &[(&str, &str)]) -> Tag {
        Tag::compound([
            ("text", Tag::String("".into())),
            ("italic", Tag::Byte(0)),
            (
                "extra",
                Tag::List(
                    parts
                        .iter()
                        .map(|&(text, color)| crate::items::text(text, color, false))
                        .collect(),
                ),
            ),
        ])
    }

    let empty = Tag::String("".into());
    let lore = if id == HARDENED_GLASS.id() {
        vec![empty, line(&[("Withstands Explosions", "white")])]
    } else if id == WITHER_PROOF_OBSIDIAN.id() || id == WITHER_PROOF_GLASS.id() {
        vec![
            empty,
            line(&[("Withstands Explosions", "white")]),
            line(&[("Withstands Wither Bosses", "white")]),
        ]
    } else {
        let Some(machine) = MACHINES.iter().find(|machine| machine.item.id() == id) else {
            return;
        };
        let tier = if machine.speed == 1 {
            ("Medium Machine", "green")
        } else {
            let name = machine.title.strip_suffix(" - II").unwrap_or(machine.title);
            components.insert(
                "minecraft:custom_name".into(),
                line(&[(name, "dark_purple"), (" - ", "gray"), ("II", "yellow")]),
            );
            ("End-Game Machine", "dark_red")
        };
        vec![
            empty,
            line(&[tier]),
            line(&[
                ("⇨ ", "dark_gray"),
                ("⚡ ", "aqua"),
                ("Speed: ", "gray"),
                (&format!("{}.0x", machine.speed), "aqua"),
            ]),
            line(&[
                ("⇨ ", "dark_gray"),
                ("⚡ ", "yellow"),
                (&format!("{} J/s", machine.cost * 2), "gray"),
            ]),
        ]
    };
    components.insert("minecraft:lore".into(), Tag::List(lore));
}

const TABLE: Kind = Kind::Vanilla("minecraft:enchanting_table");
const ANVIL: Kind = Kind::Vanilla("minecraft:anvil");
const OBSIDIAN: Kind = Kind::Vanilla("minecraft:obsidian");
const REDSTONE: Kind = Kind::Vanilla("minecraft:redstone");
const BOOK: Kind = Kind::Vanilla("minecraft:book");
const ENCHANTED_BOOK: Kind = Kind::Vanilla("minecraft:enchanted_book");

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            Some(LEAD_INGOT),
            Some(OBSIDIAN),
            Some(LEAD_INGOT),
            Some(OBSIDIAN),
            Some(HARDENED_GLASS),
            Some(OBSIDIAN),
            Some(LEAD_INGOT),
            Some(OBSIDIAN),
            Some(LEAD_INGOT),
        ],
        output: Stack {
            kind: WITHER_PROOF_OBSIDIAN,
            count: 4,
        },
        research: &WITHER_PROOF,
    },
    CraftingRecipe {
        inputs: [
            Some(LEAD_INGOT),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(LEAD_INGOT),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(HARDENED_GLASS),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(LEAD_INGOT),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(LEAD_INGOT),
        ],
        output: Stack {
            kind: WITHER_PROOF_GLASS,
            count: 4,
        },
        research: &GLASS_PROTECTION,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(TABLE),
            None,
            Some(CARBONADO),
            Some(ELECTRIC_MOTOR),
            Some(CARBONADO),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(WITHER_PROOF_OBSIDIAN),
        ],
        output: Stack {
            kind: AUTO_ENCHANTER,
            count: 1,
        },
        research: &ENCHANTING,
    },
    CraftingRecipe {
        inputs: [
            Some(REINFORCED_PLATE),
            Some(BIG_CAPACITOR),
            Some(REINFORCED_PLATE),
            Some(BLISTERING_INGOT_3),
            Some(AUTO_ENCHANTER),
            Some(BLISTERING_INGOT_3),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(SYNTHETIC_DIAMOND),
            Some(WITHER_PROOF_OBSIDIAN),
        ],
        output: Stack {
            kind: AUTO_ENCHANTER_2,
            count: 1,
        },
        research: &ADVANCED_ENCHANTING,
    },
    CraftingRecipe {
        inputs: [
            Some(REDSTONE),
            Some(ANVIL),
            Some(REDSTONE),
            Some(CARBONADO),
            Some(AUTO_ENCHANTER),
            Some(CARBONADO),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(WITHER_PROOF_OBSIDIAN),
        ],
        output: Stack {
            kind: AUTO_DISENCHANTER,
            count: 1,
        },
        research: &ENCHANTING,
    },
    CraftingRecipe {
        inputs: [
            Some(REINFORCED_PLATE),
            Some(ANVIL),
            Some(REINFORCED_PLATE),
            Some(BLISTERING_INGOT_3),
            Some(AUTO_DISENCHANTER),
            Some(BLISTERING_INGOT_3),
            Some(WITHER_PROOF_OBSIDIAN),
            Some(BIG_CAPACITOR),
            Some(WITHER_PROOF_OBSIDIAN),
        ],
        output: Stack {
            kind: AUTO_DISENCHANTER_2,
            count: 1,
        },
        research: &ADVANCED_ENCHANTING,
    },
];

const DIRECT: &str = "minecraft:enchantments";
pub(crate) const STORED: &str = "minecraft:stored_enchantments";
const REPAIR_COST: &str = "minecraft:repair_cost";

fn component(host: &dyn Host, stack: &ItemStack, id: &str) -> Option<Tag> {
    ItemResource::of(stack).value(host, &ComponentId::new(id)?)
}

pub(crate) fn levels(host: &dyn Host, stack: &ItemStack, component_id: &str) -> Option<Compound> {
    let raw = match component(host, stack, component_id) {
        Some(Tag::Compound(raw)) => raw,
        None => return Some(Compound::new()),
        _ => return None,
    };
    // Bukkit compares Enchantment keys, not the spelling in the stack patch.
    // Match Horizon's item_data::read_levels, including pre-1.21.5 saves.
    let entries = match raw.get(&"levels".into()) {
        Some(Tag::Compound(inner)) => inner,
        _ => &raw,
    };
    let mut levels = Compound::new();
    for (key, value) in entries {
        let Some(amount) = level(value) else {
            continue;
        };
        let id = key.to_string().ok()?;
        let id = Identifier::parse(&id).map_or(id, |key| key.to_string());
        // Horizon's level_in reads the first match. Aliases must not count as
        // additional transfers or survive on a disenchanted item.
        levels.entry(id.as_str().into()).or_insert(Tag::Int(amount));
    }
    Some(levels)
}

pub(crate) fn level(tag: &Tag) -> Option<i32> {
    let number = match tag {
        Tag::Byte(value) => i32::from(*value),
        Tag::Short(value) => i32::from(*value),
        Tag::Int(value) => *value,
        Tag::Long(value) => *value as i32,
        Tag::Float(value) => f32::from_bits(*value) as i32,
        Tag::Double(value) => f64::from_bits(*value) as i32,
        _ => return None,
    };
    (1..=255).contains(&number).then_some(number)
}

fn book_slot(host: &dyn Host, inputs: [&ItemStack; 2], book_kind: Kind) -> Option<usize> {
    // Paper checks the actual material even if the book has custom metadata.
    let book = host.item_key(&Identifier::parse(book_kind.material()).ok()?)?;
    match inputs.map(|stack| stack.item() == book) {
        [true, false] => Some(0),
        [false, true] => Some(1),
        _ => None,
    }
}

type Attempt<T> = Option<Result<T, i32>>;

fn select_levels(
    incoming: Compound,
    rules: &MachineRules,
    viewed: bool,
    applies: impl Fn(&str) -> bool,
) -> Attempt<Compound> {
    let mut selected = Compound::new();
    for (id, raw) in incoming {
        if !applies(&id.to_string().ok()?) {
            continue;
        }
        let amount = level(&raw)?;
        if let Some(limit) = rules.level_limit().filter(|limit| amount > *limit) {
            if viewed {
                return Some(Err(limit));
            }
        } else {
            selected.insert(id, Tag::Int(amount));
        }
    }
    Some(Ok(selected))
}

fn enchant(
    host: &dyn Host,
    target: &ItemStack,
    book: &ItemStack,
    rules: &MachineRules,
    viewed: bool,
) -> Attempt<(Vec<ItemStack>, u32)> {
    let mut applied = levels(host, target, DIRECT)?;
    let incoming = levels(host, book, STORED)?;
    let mut selected = match select_levels(incoming, rules, viewed, |id| {
        host.enchantment_supports(id, target.item())
    })? {
        Ok(selected) => selected,
        Err(limit) => return Some(Err(limit)),
    };
    if !rules.override_levels {
        selected.retain(|id, amount| {
            applied.get(id).and_then(level).unwrap_or(0) < level(amount).unwrap_or(0)
        });
    }
    let transfers = u32::try_from(selected.len()).ok()?;
    if transfers == 0 {
        return None;
    }
    if let Some(limit) = rules.count_limit() {
        // Paper's ItemMeta.hasEnchant checks the book's direct enchantments.
        // Its stored enchantments supply the transfers counted separately here.
        let book_enchantments = levels(host, book, DIRECT)?;
        let overlap = applied
            .keys()
            .filter(|id| book_enchantments.contains_key(*id))
            .count();
        if selected.len() + overlap > limit {
            return None;
        }
    }
    // Paper uses unsafe Bukkit writes after the material and configured limits
    // check, including for mutually exclusive or over-vanilla-level enchantments.
    applied.extend(selected);
    let item = ItemResource::of(target)
        .with_component(host, &ComponentId::new(DIRECT)?, Tag::Compound(applied))
        .ok()?
        .to_stack(1)?;
    Some(Ok((vec![item, BOOK.stack(host, 1)?], transfers)))
}

fn disenchant(
    host: &dyn Host,
    target: &ItemStack,
    rules: &MachineRules,
    viewed: bool,
) -> Attempt<(Vec<ItemStack>, u32)> {
    let mut applied = levels(host, target, DIRECT)?;
    let selected = match select_levels(applied.clone(), rules, viewed, |_| true)? {
        Ok(selected) => selected,
        Err(limit) => return Some(Err(limit)),
    };
    let transfers = u32::try_from(selected.len()).ok()?;
    if transfers == 0
        || rules
            .count_limit()
            .is_some_and(|limit| selected.len() > limit)
    {
        return None;
    }
    applied.retain(|id, _| !selected.contains_key(id));

    let mut book = ENCHANTED_BOOK.stack(host, 1)?;
    let mut book_patch = Compound::from([(STORED.into(), Tag::Compound(selected))]);
    let repair = ComponentId::new(REPAIR_COST)?;
    if let Some(cost @ Tag::Int(cost_ticks)) = ItemResource::of(target).value(host, &repair)
        && cost_ticks > 0
    {
        book_patch.insert(REPAIR_COST.into(), cost);
    }
    book.apply_components(&book_patch).ok()?;

    let defaults = ItemStack::new(target.item(), 1)?;
    let mut clean = ItemResource::of(target).to_stack(1)?;
    if applied.is_empty() {
        clear_component(host, &mut clean, &defaults, DIRECT)?;
    } else {
        clean = ItemResource::of(&clean)
            .with_component(host, &ComponentId::new(DIRECT)?, Tag::Compound(applied))
            .ok()?
            .to_stack(1)?;
    }
    clear_component(host, &mut clean, &defaults, REPAIR_COST)?;
    Some(Ok((vec![clean, book], transfers)))
}

fn clear_component(
    host: &dyn Host,
    stack: &mut ItemStack,
    defaults: &ItemStack,
    id: &str,
) -> Option<()> {
    let has_nonempty_default = match host.item_default_component(stack.item(), id) {
        Some(Tag::Compound(levels)) => !levels.is_empty(),
        Some(Tag::Int(cost)) => cost > 0,
        _ => false,
    };
    if has_nonempty_default {
        *stack = ItemResource::of(stack)
            .without_component(host, &ComponentId::new(id)?)
            .to_stack(1)?;
    } else {
        stack.copy_component_from(defaults, id);
    }
    Some(())
}

fn recipe_kind(machine: &Machine) -> Option<(Kind, u32)> {
    match machine.family {
        Family::AutoEnchanter => Some((ENCHANTED_BOOK, 75)),
        Family::AutoDisenchanter => Some((BOOK, 90)),
        _ => None,
    }
}

fn evaluate(
    host: &dyn Host,
    machine: &Machine,
    inputs: &[Option<ItemStack>],
    config: &Rules,
    viewed: bool,
) -> Attempt<Plan> {
    let rules = config.machine(machine)?;
    let (book_kind, _) = recipe_kind(machine)?;
    let [Some(first), Some(second)] = inputs else {
        return None;
    };
    let slots = [first, second];
    let book = book_slot(host, slots, book_kind)?;
    let target = slots[1 - book];
    if !config.allows_item(target, machine.family) || !rules.accepts_lore(host, target) {
        return None;
    }
    plan(
        host,
        machine,
        slots,
        (1 - book, target, slots[book]),
        rules,
        viewed,
    )
}

// Both the physical debits and the listener-edited snapshots follow the
// MachineRecipe input order, which differs between the two machines.
fn recipe_order<T>(family: Family, target: T, book: T) -> [T; 2] {
    match family {
        Family::AutoEnchanter => [target, book],
        Family::AutoDisenchanter => [book, target],
        _ => unreachable!("checked by recipe_kind"),
    }
}

fn plan(
    host: &dyn Host,
    machine: &Machine,
    slots: [&ItemStack; 2],
    (target_slot, target, book): (usize, &ItemStack, &ItemStack),
    rules: &MachineRules,
    viewed: bool,
) -> Attempt<Plan> {
    let (_, seconds) = recipe_kind(machine)?;
    let attempt = match machine.family {
        Family::AutoEnchanter => enchant(host, target, book, rules, viewed),
        Family::AutoDisenchanter => disenchant(host, target, rules, viewed),
        _ => return None,
    }?;
    let (outputs, transfers) = match attempt {
        Ok(outputs) => outputs,
        Err(limit) => return Some(Err(limit)),
    };
    // MachineRecipe takes seconds and converts them into two Slimefun ticks per second.
    let work_ticks = (seconds.checked_mul(transfers)? / machine.speed).checked_mul(2)?;
    i32::try_from(work_ticks).ok()?;
    Some(Ok(Plan {
        registered: None,
        consumed: recipe_order(machine.family, target_slot, 1 - target_slot)
            .into_iter()
            .map(|slot| (slot, slots[slot].clone(), 1))
            .collect(),
        outputs,
        work_ticks,
    }))
}

/// Only the live recipe search fires events. The plan debits the original
/// slots, while the completion event receives the accepted recipe ingredients.
pub(crate) fn live_plan(
    host: &mut dyn ServerHost,
    machine: &Machine,
    dimension: &str,
    position: [i32; 3],
    menu_slots: [usize; 2],
    inputs: &[Option<ItemStack>; 2],
    viewed: bool,
) -> Option<(Plan, [ItemStack; 2])> {
    use crate::item_action::{edit_output, stack_value, validated_stack};

    let (kind, _) = recipe_kind(machine)?;
    let book_key = host.item_key(&Identifier::parse(kind.material()).ok()?)?;
    // Paper inspects the opposite slot first for enchanting, the current one
    // for disenchanting. It asks listeners before checking for a matching book.
    let (order, topic) = match machine.family {
        Family::AutoEnchanter => ([1, 0], "slimefun:auto_enchant"),
        Family::AutoDisenchanter => ([0, 1], "slimefun:auto_disenchant"),
        _ => return None,
    };
    for index in order {
        let Some(original) = inputs[index].as_ref() else {
            continue;
        };
        if original.item() == book_key
            || !settings::with_rules(|config| {
                config.allows_item(original, machine.family)
                    && config
                        .machine(machine)
                        .is_some_and(|rules| rules.accepts_lore(host, original))
            })
        {
            continue;
        }
        let context = json!({
            "dimension": dimension, "position": position, "machine": machine.item.id(),
            "target_slot": menu_slots[index], "book_slot": menu_slots[1 - index],
        });
        let mut target = edit_output(host, topic, context.clone(), Some(original))??;
        let Some(book) = inputs[1 - index]
            .as_ref()
            .filter(|item| item.item() == book_key)
        else {
            continue;
        };
        let mut material = book.clone();
        if machine.family == Family::AutoEnchanter {
            let proposed = json!({
                "item": stack_value(host, &target)?,
                "enchanted_book": stack_value(host, book)?,
            });
            let reply = host.edit_mod_action(
                "slimefun:async_auto_enchanter_process",
                &context.to_string(),
                &proposed.to_string(),
            )?;
            let edited: Value = serde_json::from_str(&reply).ok()?;
            if edited.get("item")? != &proposed["item"] {
                target = validated_stack(host, &edited["item"])?;
            }
            if edited.get("enchanted_book")? != &proposed["enchanted_book"] {
                material = validated_stack(host, &edited["enchanted_book"])?;
                if material.item() != book_key {
                    return None;
                }
            }
        }
        // Extract the real inputs in the factory transaction. Listener edits
        // affect the recipe only and cannot replace unrelated stacked items.
        let slots = [inputs[0].as_ref()?, inputs[1].as_ref()?];
        let operation = settings::with_rules(|config| {
            plan(
                host,
                machine,
                slots,
                (index, &target, &material),
                config.machine(machine)?,
                viewed,
            )?
            .ok()
        })?;
        target.set_count(1).ok()?;
        material.set_count(1).ok()?;
        return Some((operation, recipe_order(machine.family, target, material)));
    }
    None
}

pub(crate) fn next(
    host: &dyn Host,
    machine: &Machine,
    inputs: &[Option<ItemStack>],
    viewed: bool,
) -> Option<Plan> {
    settings::with_rules(|config| evaluate(host, machine, inputs, config, viewed)?.ok())
}

pub(crate) fn warning(
    host: &dyn Host,
    machine: &Machine,
    inputs: &[Option<ItemStack>],
) -> Option<i32> {
    settings::with_rules(|config| {
        config.machine(machine)?.level_limit()?;
        evaluate(host, machine, inputs, config, true)?.err()
    })
}

pub(crate) fn warning_item(host: &dyn Host, limit: i32) -> Option<ItemStack> {
    let mut barrier = Kind::Vanilla("minecraft:barrier").stack(host, 1)?;
    barrier
        .apply_components(&Compound::from([
            (
                "minecraft:custom_name".into(),
                crate::items::text(" ", "white", false),
            ),
            (
                "minecraft:lore".into(),
                Tag::List(vec![crate::items::text(
                    &format!("Cannot (dis)enchant an enchantment level higher than {limit}!"),
                    "red",
                    false,
                )]),
            ),
        ]))
        .ok()?;
    Some(barrier)
}

#[cfg(test)]
mod tests {
    use mod_api::testing::FakeHost;

    use super::*;

    mod events {
        include!("enchantment_event_tests.rs");
    }

    const SWORD: &str = "minecraft:diamond_sword";

    fn host() -> FakeHost {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    SWORD,
                    "minecraft:book",
                    "minecraft:enchanted_book",
                    "minecraft:barrier",
                    "minecraft:stick",
                ]
                .map(|item| Identifier::parse(item).unwrap()),
            )
            .unwrap();
        for id in [
            "minecraft:sharpness",
            "minecraft:smite",
            "minecraft:vanishing_curse",
        ] {
            host.registries.allow_enchantment(id, SWORD);
        }
        host
    }

    fn item(
        host: &dyn Host,
        kind: Kind,
        component: &str,
        enchantments: &[(&str, i32)],
    ) -> ItemStack {
        let mut item = kind.stack(host, 1).unwrap();
        let values: Compound = enchantments
            .iter()
            .map(|&(id, amount)| (id.into(), Tag::Int(amount)))
            .collect();
        item.set_components(Compound::from([(component.into(), Tag::Compound(values))]))
            .unwrap();
        item
    }

    fn machine(id: &str) -> &'static Machine {
        MACHINES
            .iter()
            .find(|machine| machine.item.id() == id)
            .unwrap()
    }

    fn config(text: &str) -> Rules {
        Rules::read(&text.parse().unwrap(), &Rules::default())
    }

    #[test]
    fn auto_enchanter_compares_short_names_before_consuming_a_book_or_charging_time() {
        let host = host();
        let machine = machine("AUTO_ENCHANTER");
        let rules = Rules::default();
        let sword = item(&host, Kind::Vanilla(SWORD), DIRECT, &[("sharpness", 5)]);
        let lower = item(&host, ENCHANTED_BOOK, STORED, &[("minecraft:sharpness", 3)]);
        let inputs = [Some(sword.clone()), Some(lower)];
        assert!(evaluate(&host, machine, &inputs, &rules, false).is_none());

        let mut book = ENCHANTED_BOOK.stack(&host, 1).unwrap();
        let stored = Tag::compound([
            ("minecraft:sharpness", Tag::Int(3)),
            ("smite", Tag::Long(2)),
            ("vanishing_curse", Tag::Int(256)),
        ]);
        book.set_components(Compound::from([(
            STORED.into(),
            Tag::compound([("levels", stored), ("show_in_tooltip", Tag::Byte(0))]),
        )]))
        .unwrap();
        let inputs = [Some(book.clone()), Some(sword.clone())];
        let plan = evaluate(&host, machine, &inputs, &rules, false)
            .unwrap()
            .unwrap();
        assert_eq!(plan.work_ticks, 150);
        assert_eq!(plan.consumed, [(1, sword, 1), (0, book, 1)]);
        let upgraded = item(
            &host,
            Kind::Vanilla(SWORD),
            DIRECT,
            &[("minecraft:sharpness", 5), ("minecraft:smite", 2)],
        );
        assert_eq!(plan.outputs, [upgraded, BOOK.stack(&host, 1).unwrap()]);
    }

    #[test]
    fn disenchant_transfers_each_saved_enchantment_once_and_keeps_custom_namespaces() {
        let host = host();
        let mut sword = Kind::Vanilla(SWORD).stack(&host, 1).unwrap();
        sword
            .set_components(Compound::from([
                (REPAIR_COST.into(), Tag::Int(9)),
                (
                    DIRECT.into(),
                    Tag::compound([
                        ("minecraft:sharpness", Tag::Short(4)),
                        ("sharpness", Tag::Int(2)),
                        ("custom:sharpness", Tag::Double(3f64.to_bits())),
                        ("smite", Tag::Int(0)),
                    ]),
                ),
            ]))
            .unwrap();
        let inputs = [BOOK.stack(&host, 3), Some(sword.clone())];
        let plan = evaluate(
            &host,
            machine("AUTO_DISENCHANTER_2"),
            &inputs,
            &Rules::default(),
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.work_ticks, 120);
        assert_eq!(
            plan.consumed,
            [(0, BOOK.stack(&host, 3).unwrap(), 1), (1, sword, 1)]
        );
        assert_eq!(
            plan.outputs[0],
            Kind::Vanilla(SWORD).stack(&host, 1).unwrap()
        );
        assert_eq!(
            component(&host, &plan.outputs[1], STORED),
            Some(Tag::compound([
                ("minecraft:sharpness", Tag::Int(4)),
                ("custom:sharpness", Tag::Int(3)),
            ]))
        );
        assert_eq!(
            component(&host, &plan.outputs[1], REPAIR_COST),
            Some(Tag::Int(9))
        );
    }

    #[test]
    fn book_binder_merges_short_and_qualified_ids_only_below_the_level_cap() {
        let mut host = host();
        host.registries
            .register_enchantment("minecraft:sharpness", 5);
        let rules = crate::book_binder::Rules::default();
        let book = |id, amount| item(&host, ENCHANTED_BOOK, STORED, &[(id, amount)]);
        let inputs = |amount| {
            [
                Some(book("sharpness", amount)),
                Some(book("minecraft:sharpness", amount)),
            ]
        };
        let plan = crate::book_binder::next(&host, &inputs(4), rules).unwrap();
        assert_eq!(plan.outputs, [book("minecraft:sharpness", 5)]);
        assert_eq!(plan.work_ticks, 50);
        assert!(crate::book_binder::next(&host, &inputs(5), rules).is_none());
    }

    #[test]
    fn auto_enchanter_tiers_match_paper_overrides_and_lower_level_filtering() {
        let host = host();
        let sword = item(
            &host,
            Kind::Vanilla(SWORD),
            DIRECT,
            &[("minecraft:sharpness", 6)],
        );
        let book = item(
            &host,
            ENCHANTED_BOOK,
            STORED,
            &[("minecraft:sharpness", 4), ("minecraft:smite", 2)],
        );
        let inputs = [Some(book), Some(sword.clone())];
        let one = machine("AUTO_ENCHANTER");
        let two = machine("AUTO_ENCHANTER_2");
        let rules = config(
            r#"
[enchantment-machines.AUTO_ENCHANTER]
override-existing-enchants-lvl = true
[enchantment-machines.AUTO_ENCHANTER_2]
use-max-enchants = true
max-enchants = 2
"#,
        );
        let selected = evaluate(&host, one, &inputs, &rules, false)
            .unwrap()
            .ok()
            .unwrap();
        assert_eq!(selected.work_ticks, 300);
        assert_eq!(
            levels(&host, &selected.outputs[0], DIRECT)
                .unwrap()
                .get(&"minecraft:sharpness".into()),
            Some(&Tag::Int(4))
        );
        let selected = evaluate(&host, two, &inputs, &rules, false)
            .unwrap()
            .ok()
            .unwrap();
        assert_eq!(selected.work_ticks, 50);
        assert_eq!(
            levels(&host, &selected.outputs[0], DIRECT)
                .unwrap()
                .get(&"minecraft:sharpness".into()),
            Some(&Tag::Int(6))
        );
        let equal = [
            Some(sword),
            Some(item(
                &host,
                ENCHANTED_BOOK,
                STORED,
                &[("minecraft:sharpness", 6)],
            )),
        ];
        assert!(evaluate(&host, one, &equal, &Rules::default(), false).is_none());
        assert_eq!(
            evaluate(&host, one, &equal, &rules, false)
                .unwrap()
                .ok()
                .unwrap()
                .work_ticks,
            150
        );
    }

    #[test]
    fn auto_enchanter_count_limit_counts_overlap_with_direct_book_enchantments() {
        let host = host();
        let rules = config(
            r#"
[enchantment-machines.AUTO_ENCHANTER]
use-max-enchants = true
max-enchants = 1
"#,
        );
        let one = machine("AUTO_ENCHANTER");
        let sharpness = "minecraft:sharpness";
        let sword = item(&host, Kind::Vanilla(SWORD), DIRECT, &[(sharpness, 2)]);
        let mut book = item(&host, ENCHANTED_BOOK, STORED, &[(sharpness, 3)]);
        let inputs = [Some(book.clone()), Some(sword.clone())];
        let plan = evaluate(&host, one, &inputs, &rules, false)
            .unwrap()
            .ok()
            .unwrap();
        assert_eq!(plan.work_ticks, 150);
        assert_eq!(
            plan.outputs[0],
            item(&host, Kind::Vanilla(SWORD), DIRECT, &[(sharpness, 3)])
        );
        assert_eq!(plan.outputs[1], BOOK.stack(&host, 1).unwrap());

        book.apply_components(&Compound::from([(
            DIRECT.into(),
            Tag::compound([(sharpness, Tag::Int(1))]),
        )]))
        .unwrap();
        let inputs = [Some(book), Some(sword)];
        assert!(evaluate(&host, one, &inputs, &rules, false).is_none());
    }

    #[test]
    fn both_machine_families_warn_visible_players_and_skip_only_high_levels_when_unattended() {
        let host = host();
        let rules = config(
            r#"
[enchantment-machines.AUTO_ENCHANTER]
use-enchant-level-limit = true
enchant-level-limit = 5
[enchantment-machines.AUTO_DISENCHANTER_2]
use-enchant-level-limit = true
enchant-level-limit = 5
use-max-enchants = true
max-enchants = 1
"#,
        );
        let mixed = [("minecraft:sharpness", 7), ("minecraft:smite", 3)];
        let enchanting = [
            Kind::Vanilla(SWORD).stack(&host, 1),
            Some(item(&host, ENCHANTED_BOOK, STORED, &mixed)),
        ];
        let mut sword = item(&host, Kind::Vanilla(SWORD), DIRECT, &mixed);
        sword
            .apply_components(&Compound::from([(REPAIR_COST.into(), Tag::Int(17))]))
            .unwrap();
        let disenchanting = [BOOK.stack(&host, 1), Some(sword)];
        let enchanter = machine("AUTO_ENCHANTER");
        let disenchanter = machine("AUTO_DISENCHANTER_2");
        for (machine, inputs) in [(enchanter, &enchanting), (disenchanter, &disenchanting)] {
            assert_eq!(
                evaluate(&host, machine, inputs, &rules, true)
                    .unwrap()
                    .err(),
                Some(5)
            );
        }
        let enchants = |stack, component| levels(&host, stack, component).unwrap();
        let applied = evaluate(&host, enchanter, &enchanting, &rules, false)
            .unwrap()
            .ok()
            .unwrap();
        assert_eq!(
            enchants(&applied.outputs[0], DIRECT),
            Compound::from([("minecraft:smite".into(), Tag::Int(3))])
        );
        let removed = evaluate(&host, disenchanter, &disenchanting, &rules, false)
            .unwrap()
            .ok()
            .unwrap();
        assert_eq!(removed.work_ticks, 60);
        assert_eq!(
            enchants(&removed.outputs[0], DIRECT).get(&"minecraft:sharpness".into()),
            Some(&Tag::Int(7))
        );
        assert_eq!(
            enchants(&removed.outputs[1], STORED).get(&"minecraft:smite".into()),
            Some(&Tag::Int(3))
        );
        assert_eq!(
            component(&host, &removed.outputs[1], REPAIR_COST),
            Some(Tag::Int(17))
        );
        assert_eq!(component(&host, &removed.outputs[0], REPAIR_COST), None);
        assert_eq!(
            warning_item(&host, 5).unwrap().item().id(&host),
            "minecraft:barrier"
        );
    }

    #[test]
    fn a_paper_reload_keeps_last_valid_integers_when_values_are_out_of_range() {
        let initial = config(
            r#"
[enchantment-machines.AUTO_ENCHANTER_2]
enchant-level-limit = 8
max-enchants = 0
"#,
        );
        let source = r#"
[enchantment-machines.AUTO_ENCHANTER_2]
use-enchant-level-limit = true
use-max-enchants = true
enchant-level-limit = 32768
max-enchants = -1
"#
        .parse()
        .unwrap();
        let machine = machine("AUTO_ENCHANTER_2");
        let loaded = Rules::read(&source, &initial);
        let rules = loaded.machine(machine).unwrap();
        assert_eq!(
            (rules.level_limit(), rules.count_limit()),
            (Some(8), Some(0))
        );
        let fresh = Rules::read(&source, &Rules::default());
        let defaults = fresh.machine(machine).unwrap();
        assert_eq!(
            (defaults.level_limit(), defaults.count_limit()),
            (Some(10), Some(10))
        );
    }

    #[test]
    fn imported_item_permissions_and_old_rune_settings_resolve_per_flag() {
        let host = host();
        let staff = crate::elemental_staves::STAFF_ELEMENTAL_FIRE
            .stack(&host, 1)
            .unwrap();
        let old = "[items.STAFF_ELEMENTAL_FIRE]\nallow-enchanting = false\n";
        let migrated =
            format!("{old}[item-settings.STAFF_ELEMENTAL_FIRE]\nallow-disenchanting = true");
        let rules = config(&migrated);
        assert!(!rules.allows_item(&staff, Family::AutoEnchanter));
        assert!(rules.allows_item(&staff, Family::AutoDisenchanter));
        let override_rules = config(&format!("{migrated}\nallow-enchanting = true"));
        assert!(override_rules.allows_item(&staff, Family::AutoEnchanter));
        assert!(rules.allows_item(&BOOK.stack(&host, 1).unwrap(), Family::AutoEnchanter));
    }

    #[test]
    fn paper_fire_staff_disenchant_setting_uses_the_saved_item_id() {
        use crate::elemental_staves::STAFF_ELEMENTAL_FIRE;

        let host = host();
        let mut staff = STAFF_ELEMENTAL_FIRE.stack(&host, 1).unwrap();
        let repair = ComponentId::new(REPAIR_COST).unwrap();
        staff
            .apply_components(&Compound::from([(REPAIR_COST.into(), Tag::Int(7))]))
            .unwrap();
        let inputs = [BOOK.stack(&host, 2), Some(staff.clone())];
        let enabled = config("[item-settings.STAFF_ELEMENTAL_FIRE]\nallow-disenchanting = true");
        let legacy = config("[item-settings.STAFF_FIRE]\nallow-disenchanting = true");
        let disabled = config(
            "[item-settings.STAFF_FIRE]\nallow-disenchanting = true\n\
             [item-settings.STAFF_ELEMENTAL_FIRE]\nallow-disenchanting = false",
        );
        assert!(legacy.allows_item(&staff, Family::AutoDisenchanter));
        assert!(!disabled.allows_item(&staff, Family::AutoDisenchanter));
        assert!(!config(&default_config()).allows_item(&staff, Family::AutoDisenchanter));
        for (id, cost, work_ticks) in [
            ("AUTO_DISENCHANTER", 9, 180),
            ("AUTO_DISENCHANTER_2", 24, 60),
        ] {
            let machine = machine(id);
            assert!(evaluate(&host, machine, &inputs, &Rules::default(), false).is_none());
            let plan = evaluate(&host, machine, &inputs, &enabled, false)
                .unwrap()
                .unwrap();
            let [clean, book] = plan.outputs.as_slice() else {
                panic!("Paper outputs the target and the enchanted book");
            };
            assert_eq!(
                plan.consumed,
                [(0, inputs[0].clone().unwrap(), 1), (1, staff.clone(), 1)]
            );
            assert_eq!((machine.cost, plan.work_ticks), (cost, work_ticks));
            assert!(STAFF_ELEMENTAL_FIRE.matches(&host, clean));
            assert!(levels(&host, clean, DIRECT).unwrap().is_empty());
            assert!(matches!(
                ItemResource::of(clean).value(&host, &repair),
                None | Some(Tag::Int(0))
            ));
            assert_eq!(
                ItemResource::of(book).value(&host, &repair),
                Some(Tag::Int(7))
            );
            assert_eq!(
                levels(&host, book, STORED).unwrap(),
                Compound::from([("minecraft:fire_aspect".into(), Tag::Int(5))])
            );
        }
    }

    #[test]
    fn item_allow_flags_and_literal_lore_filters_are_scoped_and_color_sensitive() {
        let host = host();
        let mut sword = item(
            &host,
            Kind::Vanilla(SWORD),
            DIRECT,
            &[("minecraft:sharpness", 3)],
        );
        sword
            .apply_components(&Compound::from([
                (
                    "minecraft:custom_data".into(),
                    Tag::compound([(
                        "PublicBukkitValues",
                        Tag::compound([(crate::items::ID_KEY, Tag::String("TEST_BLADE".into()))]),
                    )]),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![Tag::compound([
                        ("text", Tag::String("Golden ".into())),
                        ("color", Tag::String("gold".into())),
                        (
                            "extra",
                            Tag::List(vec![Tag::compound([
                                ("text", Tag::String("Blade".into())),
                                ("color", Tag::String("red".into())),
                            ])]),
                        ),
                    ])]),
                ),
            ]))
            .unwrap();

        let rules = config(
            r#"
[item-settings.TEST_BLADE]
allow-enchanting = false
allow-disenchanting = true
[enchantment-machines.AUTO_DISENCHANTER_2]
use-ignored-lores = true
ignored-lores = ["&6Golden &cBlade"]
"#,
        );
        assert!(!rules.allows_item(&sword, Family::AutoEnchanter));
        let inputs = [Some(sword), BOOK.stack(&host, 1)];
        assert!(evaluate(&host, machine("AUTO_DISENCHANTER"), &inputs, &rules, false).is_some());
        assert!(
            evaluate(
                &host,
                machine("AUTO_DISENCHANTER_2"),
                &inputs,
                &rules,
                false
            )
            .is_none()
        );
        let rules = config(
            r#"
[item-settings.TEST_BLADE]
allow-enchanting = false
allow-disenchanting = true
[enchantment-machines.AUTO_DISENCHANTER_2]
use-ignored-lores = true
ignored-lores = ["&6Golden &bBlade", "Golden Blade"]
"#,
        );
        assert!(
            evaluate(
                &host,
                machine("AUTO_DISENCHANTER_2"),
                &inputs,
                &rules,
                false
            )
            .is_some()
        );
    }
}
