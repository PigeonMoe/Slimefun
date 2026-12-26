// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{Host, ItemStack, Tag};

use crate::{
    advanced_processing::{Family, Machine},
    items::{BATTERY, ELECTRO_MAGNET, Kind, SMALL_CAPACITOR, item, item_id},
    recipes::{CraftingRecipe, Research, Stack},
};

const CUSTOM_DATA: &str = "minecraft:custom_data";
const PUBLIC_VALUES: &str = "PublicBukkitValues";
const CHARGE_KEY: &str = "slimefun:item_charge";
const LORE: &str = "minecraft:lore";
const CHARGE_PREFIX: &str = "§8⇨ §e⚡ §7";

const CAPACITY: u32 = 128;
pub(crate) const COST: u32 = 10;

item!(
    CHARGING_BENCH,
    "crafting_table",
    "Charging Bench",
    "gold",
    None,
    None
);

pub(crate) const RESEARCH: Research = Research {
    id: "charging_bench",
    name: "Charging Bench",
    cost: 8,
};

pub(crate) const MACHINE: Machine = Machine {
    item: CHARGING_BENCH,
    title: "Charging Bench",
    family: Family::ChargingBench,
    capacity: CAPACITY,
    cost: COST,
    speed: 1,
    research: &RESEARCH,
};

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        None,
        Some(ELECTRO_MAGNET),
        None,
        Some(BATTERY),
        Some(Kind::Vanilla("minecraft:crafting_table")),
        Some(BATTERY),
        None,
        Some(SMALL_CAPACITOR),
        None,
    ],
    output: Stack {
        kind: CHARGING_BENCH,
        count: 1,
    },
    research: &RESEARCH,
};

const TELEPORTER_CAPACITY: f32 = 50.0;

fn rechargeable(id: &str) -> Option<(&'static str, f32)> {
    Some(match id {
        "PORTABLE_TELEPORTER" => ("minecraft:compass", TELEPORTER_CAPACITY),
        _ => {
            return crate::jet_boots::charge_spec(id)
                .or_else(|| crate::jetpack::charge_spec(id))
                .or_else(|| crate::multi_tool::charge_spec(id));
        }
    })
}

/// PortableTeleporter.getMaxItemCharge applies its own limit to a multi-tool.
pub(crate) fn pay_teleport(host: &dyn Host, stack: &ItemStack, cost: u32) -> Option<ItemStack> {
    if cost == 0 || cost as f32 > TELEPORTER_CAPACITY {
        return None;
    }
    match update_charge(host, stack, Change::Teleport(cost as f32))? {
        Action::Charge(stack) => Some(stack),
        _ => None,
    }
}

pub(crate) enum Action {
    Charge(ItemStack),
    ReturnFull,
    ReturnOther,
}

fn number(text: &str) -> Option<f32> {
    if !text
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    text.parse::<f32>().ok().filter(|value| value.is_finite())
}

fn legacy_color(tag: &Tag) -> Option<char> {
    let Tag::String(color) = tag else { return None };
    let color = color.to_string().ok()?;
    let rgb = color
        .strip_prefix('#')
        .filter(|digits| digits.len() == 6)
        .and_then(|digits| u32::from_str_radix(digits, 16).ok());
    [
        ("dark_gray", 0x555555, '8'),
        ("yellow", 0xffff55, 'e'),
        ("gray", 0xaaaaaa, '7'),
        ("red", 0xff5555, 'c'),
    ]
    .into_iter()
    .find_map(|(name, value, code)| (color == name || rgb == Some(value)).then_some(code))
}

// Paper's CraftChatMessage.fromComponent emits each literal node's own
// formatting, including colors on empty nodes and resets before plain text.
fn legacy_component(tag: &Tag, output: &mut String, styled: &mut bool, depth: u32) -> Option<()> {
    if depth > 32 {
        return None;
    }
    let (text, node) = match tag {
        Tag::String(text) => (text, None),
        Tag::List(children) => {
            for child in children {
                legacy_component(child, output, styled, depth + 1)?;
            }
            return Some(());
        }
        Tag::Compound(node) => {
            let Tag::String(text) = node.get(&"text".into())? else {
                return None;
            };
            (text, Some(node))
        }
        _ => return None,
    };
    let text = text.to_string().ok()?;
    if let Some(color) = node.and_then(|node| node.get(&"color".into())) {
        output.push('§');
        output.push(legacy_color(color)?);
        *styled = true;
    } else if !text.is_empty() && *styled {
        output.push_str("§r");
        *styled = false;
    }
    if let Some(node) = node {
        for (flag, code) in [
            ("bold", 'l'),
            ("italic", 'o'),
            ("underlined", 'n'),
            ("strikethrough", 'm'),
            ("obfuscated", 'k'),
        ] {
            match node.get(&flag.into()) {
                None | Some(Tag::Byte(0)) => {}
                Some(Tag::Byte(_)) => {
                    output.push('§');
                    output.push(code);
                    *styled = true;
                }
                Some(_) => return None,
            }
        }
    }
    output.push_str(&text);
    if let Some(extra) = node.and_then(|node| node.get(&"extra".into())) {
        let Tag::List(_) = extra else { return None };
        legacy_component(extra, output, styled, depth + 1)?;
    }
    Some(())
}

// Both ChargeUtils and MultiTool accept an optional red italic prefix.
pub(crate) fn legacy_lore(tag: &Tag) -> Option<String> {
    let mut text = String::new();
    let mut styled = false;
    legacy_component(tag, &mut text, &mut styled, 0)?;
    if text.starts_with("§c§o") {
        text.drain(.."§c§o".len());
    }
    Some(text)
}

fn legacy_charge(tag: &Tag) -> Option<f32> {
    let text = legacy_lore(tag)?;
    let (charge, capacity) = text
        .strip_prefix(CHARGE_PREFIX)?
        .strip_suffix(" J")?
        .split_once(" / ")?;
    number(capacity)?;
    number(charge)
}

fn display_number(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

pub(crate) fn charge_lore(current: f32, maximum: f32) -> Tag {
    let amount = format!(
        "{} / {} J",
        display_number(current),
        display_number(maximum)
    );
    Tag::compound([
        ("text", Tag::String("".into())),
        (
            "extra",
            Tag::List(vec![
                Tag::compound([
                    ("text", Tag::String("⇨ ".into())),
                    ("color", Tag::String("dark_gray".into())),
                    ("bold", Tag::Byte(0)),
                    ("italic", Tag::Byte(0)),
                    ("obfuscated", Tag::Byte(0)),
                    ("strikethrough", Tag::Byte(0)),
                    ("underlined", Tag::Byte(0)),
                ]),
                Tag::compound([
                    ("text", Tag::String("⚡ ".into())),
                    ("color", Tag::String("yellow".into())),
                    ("italic", Tag::Byte(0)),
                ]),
                Tag::compound([
                    ("text", Tag::String(amount.as_str().into())),
                    ("color", Tag::String("gray".into())),
                    ("italic", Tag::Byte(0)),
                ]),
            ]),
        ),
    ])
}

pub(crate) fn discharge(host: &dyn Host, stack: &ItemStack, amount: f32) -> Option<ItemStack> {
    if !amount.is_finite() || amount < 0.0 {
        return None;
    }
    match update_charge(host, stack, Change::Remove(amount))? {
        Action::Charge(stack) => Some(stack),
        _ => None,
    }
}

/// After each successful debit the current mode may invoke another tool on
/// the same stack. Only the last successful charge and capacity reach lore.
pub(crate) fn pay_tool_chain(
    host: &dyn Host,
    stack: &ItemStack,
    mut next_capacity: impl FnMut() -> Option<f32>,
) -> Option<ItemStack> {
    match update_charge(host, stack, Change::Tool(&mut next_capacity))? {
        Action::Charge(stack) => Some(stack),
        _ => None,
    }
}

pub(crate) fn action(host: &dyn Host, stack: &ItemStack) -> Option<Action> {
    // Only ChargingBench restricts its input to one item. Equipment and
    // portable devices use Rechargeable on the held stack in place.
    if stack.count() != 1 {
        return None;
    }
    update_charge(host, stack, Change::Add(COST as f32 / 2.0))
}

pub(crate) fn recharge(host: &dyn Host, stack: &ItemStack, amount: f32) -> Option<ItemStack> {
    if !amount.is_finite() || amount <= 0.0 {
        return None;
    }
    match update_charge(host, stack, Change::Add(amount))? {
        Action::Charge(stack) => Some(stack),
        _ => None,
    }
}

pub(crate) fn fully_charge(host: &dyn Host, stack: &ItemStack) -> Option<ItemStack> {
    match update_charge(host, stack, Change::Fill)? {
        Action::Charge(stack) => Some(stack),
        _ => None,
    }
}

enum Change<'a> {
    Add(f32),
    Remove(f32),
    Teleport(f32),
    Tool(&'a mut dyn FnMut() -> Option<f32>),
    Fill,
}

fn rounded_charge(charge: f32) -> f32 {
    ((f64::from(charge) * 100.0).round() / 100.0) as f32
}

fn update_charge(host: &dyn Host, stack: &ItemStack, change: Change<'_>) -> Option<Action> {
    let id = item_id(stack)?;
    let Some((carrier, maximum)) = rechargeable(&id) else {
        return crate::guide::has_stock_item_id(&id).then_some(Action::ReturnOther);
    };
    if stack.item().id(host) != carrier {
        return None;
    }
    let mut maximum = match change {
        Change::Teleport(_)
            if id == "PORTABLE_TELEPORTER" || crate::multi_tool::charge_spec(&id).is_some() =>
        {
            TELEPORTER_CAPACITY
        }
        Change::Teleport(_) => return None,
        Change::Tool(_) if crate::multi_tool::charge_spec(&id).is_none() => return None,
        _ => maximum,
    };
    let mut patch = stack.components()?.as_nbt().clone();
    let mut lines = match patch.remove(&LORE.into()) {
        Some(Tag::List(lines)) => lines,
        Some(_) => return None,
        None => Vec::new(),
    };
    let first = lines
        .iter()
        .enumerate()
        .find_map(|(index, line)| legacy_charge(line).map(|charge| (index, charge)));
    let Tag::Compound(data) = patch.get_mut(&CUSTOM_DATA.into())? else {
        return None;
    };
    let Tag::Compound(values) = data.get_mut(&PUBLIC_VALUES.into())? else {
        return None;
    };
    let charge = if matches!(change, Change::Fill) {
        maximum
    } else {
        let current = match values.get(&CHARGE_KEY.into()) {
            Some(Tag::Float(bits)) => {
                let charge = f32::from_bits(*bits);
                if !charge.is_finite() || charge < 0.0 {
                    return None;
                }
                charge
            }
            None => first.map_or(0.0, |(_, charge)| charge),
            _ => return None,
        };
        match change {
            Change::Remove(amount) | Change::Teleport(amount) => {
                if current < amount {
                    return None;
                }
                current - amount
            }
            Change::Tool(next_capacity) => {
                use crate::multi_tool::USE_COST;
                if current < USE_COST || current - USE_COST > maximum {
                    return None;
                }
                // Every successful step spends 0.30 J from at most 100 J
                // after the first debit, even for self-referential settings.
                // No recursive calls or inventory/NBT rewrites inside the loop.
                let mut balance = rounded_charge(current - USE_COST);
                while let Some(limit) = next_capacity() {
                    if balance < USE_COST || balance - USE_COST > limit {
                        break;
                    }
                    maximum = limit;
                    balance = rounded_charge(balance - USE_COST);
                }
                balance
            }
            Change::Add(_) if current >= maximum => return Some(Action::ReturnFull),
            Change::Add(amount) => (current + amount).min(maximum),
            Change::Fill => unreachable!(),
        }
    };
    // ChargeUtils.setCharge validates the result before rounding. Migrated
    // equipment with an out-of-range balance cannot power a device indefinitely.
    if charge > maximum {
        return None;
    }
    // Paper rounds the f32 charge and writes the same value to PDC and lore.
    let charge = rounded_charge(charge);
    values.insert(CHARGE_KEY.into(), Tag::Float(charge.to_bits()));
    let display = charge_lore(charge, maximum);
    if let Some((index, _)) = first {
        lines[index] = display;
    } else {
        lines.push(display);
    }
    patch.remove(&"!minecraft:lore".into());
    patch.insert(LORE.into(), Tag::List(lines));
    if crate::multi_tool::charge_spec(&id).is_some() {
        crate::multi_tool::ensure_unbreakable(&mut patch);
    }
    let mut result = stack.clone();
    result.set_components(patch).ok()?;
    Some(Action::Charge(result))
}

#[cfg(test)]
mod tests {
    use mod_api::{Compound, Identifier, testing::FakeHost};

    use super::*;

    fn host() -> FakeHost {
        let mut host = FakeHost::new();
        let materials = [
            "minecraft:compass",
            "minecraft:glass_bottle",
            "minecraft:leather_chestplate",
            "minecraft:shears",
            "minecraft:iron_boots",
        ];
        host.registries
            .resolve_items(materials.map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host
    }

    fn paper_stack(
        host: &dyn Host,
        paper_id: &str,
        material: &'static str,
        pdc_charge: Option<f32>,
        lore: Tag,
    ) -> ItemStack {
        let mut stack = Kind::Vanilla(material).stack(host, 1).unwrap();
        let mut data = Compound::from([
            (crate::items::ID_KEY.into(), Tag::String(paper_id.into())),
            ("example:other".into(), Tag::Int(81)),
        ]);
        if let Some(charge) = pdc_charge {
            data.insert(CHARGE_KEY.into(), Tag::Float(charge.to_bits()));
        }
        stack
            .set_components(Compound::from([
                (
                    CUSTOM_DATA.into(),
                    Tag::compound([(PUBLIC_VALUES, Tag::Compound(data))]),
                ),
                (
                    LORE.into(),
                    Tag::List(vec![Tag::String("Other metadata".into()), lore]),
                ),
            ]))
            .unwrap();
        stack
    }

    fn assert_charge(stack: &ItemStack, charge: f32, capacity: f32) {
        let components = stack.components().unwrap().as_nbt();
        let Tag::Compound(data) = &components[&CUSTOM_DATA.into()] else {
            panic!("Missing Paper custom data")
        };
        let Tag::Compound(values) = &data[&PUBLIC_VALUES.into()] else {
            panic!("Missing Paper PDC")
        };
        assert_eq!(values[&CHARGE_KEY.into()], Tag::Float(charge.to_bits()));
        assert_eq!(values[&"example:other".into()], Tag::Int(81));
        assert_eq!(
            components[&LORE.into()],
            Tag::List(vec![
                Tag::String("Other metadata".into()),
                charge_lore(charge, capacity),
            ])
        );
    }

    #[test]
    fn a_stack_of_teleporters_shares_one_charge_value_without_bypassing_the_bench_limit() {
        let host = host();
        let mut devices = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            Some(19.5),
            charge_lore(19.5, 50.0),
        );
        devices.set_count(3).unwrap();
        assert!(action(&host, &devices).is_none());
        let charged = recharge(&host, &devices, 0.5).unwrap();
        assert_eq!(charged.count(), 3);
        assert_charge(&charged, 20.0, 50.0);
        let spent = discharge(&host, &charged, 10.0).unwrap();
        assert_eq!(spent.count(), 3);
        assert_charge(&spent, 10.0, 50.0);
        assert!(action(&host, &spent).is_none());
        assert!(discharge(&host, &spent, 10.1).is_none());
        assert_charge(&devices, 19.5, 50.0);
    }

    #[test]
    fn command_charge_canonicalizes_existing_charge_and_keeps_the_original_components() {
        let host = host();
        let stack = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            Some(50.0),
            charge_lore(1.25, 50.0),
        );
        let charged = fully_charge(&host, &stack).unwrap();
        assert_charge(&charged, 50.0, 50.0);
        assert_eq!(item_id(&charged).as_deref(), Some("PORTABLE_TELEPORTER"));
        let ordinary_compass = Kind::Vanilla("minecraft:compass").stack(&host, 1).unwrap();
        assert!(fully_charge(&host, &ordinary_compass).is_none());
    }

    #[test]
    fn charging_bench_returns_only_registered_non_rechargeables() {
        let host = host();
        let material = "minecraft:glass_bottle";
        let ordinary = Kind::Vanilla(material).stack(&host, 1).unwrap();
        assert!(action(&host, &ordinary).is_none());

        let flask = paper_stack(
            &host,
            "FLASK_OF_KNOWLEDGE",
            material,
            None,
            Tag::String("".into()),
        );
        assert!(matches!(action(&host, &flask), Some(Action::ReturnOther)));
        for id in ["QA_UNREGISTERED_FLASK", "flask_of_knowledge"] {
            let unknown = paper_stack(&host, id, material, None, Tag::String("".into()));
            assert!(action(&host, &unknown).is_none(), "{id}");
        }

        let teleporter = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            Some(10.0),
            charge_lore(10.0, 50.0),
        );
        let Some(Action::Charge(charged)) = action(&host, &teleporter) else {
            panic!("Expected the registered teleporter to charge")
        };
        assert_charge(&charged, 15.0, 50.0);
    }

    #[test]
    fn paper_portable_teleporter_uses_pdc_first_and_stops_at_fifty() {
        let host = host();
        let item = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            Some(47.25),
            charge_lore(1.5, 50.0),
        );
        let Some(Action::Charge(charged)) = action(&host, &item) else {
            panic!("Expected a final charge increment")
        };
        assert_charge(&charged, 50.0, 50.0);
        assert!(matches!(action(&host, &charged), Some(Action::ReturnFull)));
    }

    #[test]
    fn solar_recharge_preserves_fractional_paper_energy_and_stops_at_capacity() {
        let host = host();
        let device = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            Some(49.85),
            charge_lore(0.0, 50.0),
        );
        let first = recharge(&host, &device, 0.1).unwrap();
        assert_charge(&first, 49.95, 50.0);
        let full = recharge(&host, &first, 0.1).unwrap();
        assert_charge(&full, 50.0, 50.0);
        assert!(recharge(&host, &full, 0.1).is_none());
        assert!(recharge(&host, &device, f32::NAN).is_none());
    }

    #[test]
    fn portable_teleporter_debits_paper_charge_once_and_respects_zero_cost() {
        let host = host();
        let stack = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            Some(15.25),
            charge_lore(0.0, 50.0),
        );
        let debited = discharge(&host, &stack, 10.0).unwrap();
        assert_charge(&debited, 5.25, 50.0);
        assert!(discharge(&host, &debited, 10.0).is_none());
        assert_charge(&discharge(&host, &debited, 0.0).unwrap(), 5.25, 50.0);
    }

    #[test]
    fn migrated_equipment_cannot_spend_a_balance_still_above_capacity_before_rounding() {
        let host = host();
        for pdc in [Some(20.081), None] {
            let stack = paper_stack(
                &host,
                "DURALUMIN_JETPACK",
                "minecraft:leather_chestplate",
                pdc,
                charge_lore(20.081, 20.0),
            );
            assert!(discharge(&host, &stack, 0.08).is_none());
            assert!(matches!(action(&host, &stack), Some(Action::ReturnFull)));
            let repaired = fully_charge(&host, &stack).unwrap();
            assert_charge(&repaired, 20.0, 20.0);
            assert_charge(&discharge(&host, &repaired, 0.08).unwrap(), 19.92, 20.0);
            assert_charge(&discharge(&host, &stack, 0.1).unwrap(), 19.98, 20.0);
        }
    }

    #[test]
    fn paper_jetpack_uses_legacy_lore_and_retains_independent_equipment_components() {
        let host = host();
        let mut item = paper_stack(
            &host,
            "DURALUMIN_JETPACK",
            "minecraft:leather_chestplate",
            None,
            Tag::String("§8⇨ §e⚡ §714.75 / 20.0 J".into()),
        );
        item.set_damage(7);
        let Some(Action::Charge(charged)) = action(&host, &item) else {
            panic!("Expected a charge increment")
        };
        assert_charge(&charged, 19.75, 20.0);
        assert_eq!(charged.damage_component(), Some(7));
        let Some(Action::Charge(full)) = action(&host, &charged) else {
            panic!("Expected to finish charging")
        };
        assert_charge(&full, 20.0, 20.0);
    }

    #[test]
    fn charging_recognizes_only_papers_styled_lore_without_replacing_other_descriptions() {
        let host = host();
        let plain = Tag::String("⇨ ⚡ 49 / 50 J".into());
        let wrong_color = crate::hologram_projector::colored_lore("&7⇨ &e⚡ &749 / 50 J");
        let bold_amount = crate::hologram_projector::colored_lore("&8⇨ &e⚡ &7&l49 / 50 J");
        let description = crate::hologram_projector::colored_lore("&7原有描述：剩余电量见底部");
        let mut item = paper_stack(
            &host,
            "PORTABLE_TELEPORTER",
            "minecraft:compass",
            None,
            plain.clone(),
        );
        let mut data = item.components().unwrap().as_nbt().clone();
        let preserved = vec![description, plain, wrong_color, bold_amount];
        let mut expected = preserved.clone();
        expected.push(charge_lore(5.0, 50.0));
        data.insert(LORE.into(), Tag::List(preserved.clone()));
        item.set_components(data.clone()).unwrap();
        let charge = recharge(&host, &item, 5.0).unwrap();
        assert_eq!(
            charge.components().unwrap().as_nbt()[&LORE.into()],
            Tag::List(expected)
        );

        let mut expected = preserved.clone();
        expected.insert(1, charge_lore(19.75, 50.0));
        for genuine in [
            Tag::String("§c§o§8⇨ §e⚡ §714.75 / 50.0 J".into()),
            charge_lore(14.75, 50.0),
            Tag::compound([
                ("text", Tag::String("".into())),
                ("color", Tag::String("#FF5555".into())),
                ("italic", Tag::Byte(1)),
                (
                    "extra",
                    Tag::List(vec![
                        Tag::compound([
                            ("text", Tag::String("⇨ ".into())),
                            ("color", Tag::String("#555555".into())),
                        ]),
                        Tag::compound([
                            ("text", Tag::String("⚡ ".into())),
                            ("color", Tag::String("yellow".into())),
                        ]),
                        Tag::compound([
                            ("text", Tag::String("14.75 / 50.0 J".into())),
                            ("color", Tag::String("gray".into())),
                        ]),
                    ]),
                ),
            ]),
        ] {
            let mut lines = preserved.clone();
            lines.insert(1, genuine);
            data.insert(LORE.into(), Tag::List(lines));
            item.set_components(data.clone()).unwrap();
            let charge = recharge(&host, &item, 5.0).unwrap();
            assert_eq!(
                charge.components().unwrap().as_nbt()[&LORE.into()],
                Tag::List(expected.clone())
            );
        }
    }

    #[test]
    fn paper_multitool_validates_the_real_material_and_is_returned_when_full() {
        let host = host();
        let mut item = paper_stack(
            &host,
            "CARBONADO_MULTI_TOOL",
            "minecraft:shears",
            Some(99.25),
            charge_lore(99.25, 100.0),
        );
        let Some(Action::Charge(full)) = action(&host, &item) else {
            panic!("Expected to finish charging")
        };
        assert_charge(&full, 100.0, 100.0);
        assert!(matches!(action(&host, &full), Some(Action::ReturnFull)));
        item.set_count(2).unwrap();
        assert!(action(&host, &item).is_none());
        let wrong_material = paper_stack(
            &host,
            "CARBONADO_MULTI_TOOL",
            "minecraft:iron_boots",
            None,
            charge_lore(0.0, 100.0),
        );
        assert!(action(&host, &wrong_material).is_none());
        let unmarked = Kind::Vanilla("minecraft:shears").stack(&host, 1).unwrap();
        assert!(action(&host, &unmarked).is_none());
    }
}
