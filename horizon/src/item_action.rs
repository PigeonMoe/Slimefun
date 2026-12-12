// SPDX-License-Identifier: GPL-3.0-only

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mod_api::{Compound, Host, HostTransaction, Identifier, ItemStack, ServerHost, Tag};
use serde_json::{Value, json};

const MAX_DESCRIBED_COMPONENTS: usize = 60 * 1024;

/// None vetoes the action. An approved empty output leaves the action without an item.
pub(crate) fn edit_output(
    host: &mut dyn ServerHost,
    topic: &str,
    context: Value,
    proposed: Option<&ItemStack>,
) -> Option<Option<ItemStack>> {
    let proposed_value = match proposed {
        Some(stack) => stack_value(host, stack)?,
        None => Value::Null,
    };
    let result = host.edit_mod_action(topic, &context.to_string(), &proposed_value.to_string())?;
    let result = serde_json::from_str(&result).ok()?;
    if result == proposed_value {
        return Some(proposed.cloned());
    }
    match result {
        Value::Null => Some(None),
        value => Some(Some(validated_stack(host, &value)?)),
    }
}

pub(crate) fn validated_stack(host: &mut dyn ServerHost, value: &Value) -> Option<ItemStack> {
    let stack = stack_from_value(host, value)?;
    // Use the engine's normal stack-write admission for edited items.
    host.transaction(|host, tx| {
        host.scratch_stack(tx, stack.clone())
            .ok()
            .flatten()
            .map(|_| ())
            .ok_or(())
    })
    .ok()?;
    Some(stack)
}

/// An unchanged bounded proposal keeps the full original stack. To replace it,
/// a listener must return an actual stack rather than an edited description.
pub(crate) fn edit_bounded_stack(
    host: &mut dyn ServerHost,
    topic: &str,
    context: Value,
    original: &ItemStack,
) -> Option<ItemStack> {
    let proposed = described_stack_value(host, original);
    let result = host.edit_mod_action(topic, &context.to_string(), &proposed.to_string())?;
    let result: Value = serde_json::from_str(&result).ok()?;
    if result == proposed {
        return Some(original.clone());
    }
    if result.get("components_omitted").is_some() {
        return None;
    }
    validated_stack(host, &result)
}

pub(crate) fn described_stack_value(host: &dyn Host, stack: &ItemStack) -> Value {
    if let Some(value) = stack_value(host, stack)
        && value["components_nbt"]
            .as_str()
            .is_none_or(|encoded| encoded.len() <= MAX_DESCRIBED_COMPONENTS)
    {
        return value;
    }
    json!({
        "id": stack.item().id(host),
        "count": stack.count(),
        "components_omitted": true,
    })
}

pub(crate) fn stack_value(host: &dyn Host, stack: &ItemStack) -> Option<Value> {
    let mut value = json!({
        "id": stack.item().id(host),
        "count": stack.count(),
    });
    // The network NBT keeps component removals, numeric types, arrays, and damage.
    if let Some(components) = stack.to_nbt(host)?.remove(&"components".into()) {
        value["components_nbt"] =
            Value::String(STANDARD.encode(Vec::<u8>::try_from(&components).ok()?));
    }
    Some(value)
}

fn stack_from_value(host: &dyn Host, value: &Value) -> Option<ItemStack> {
    let id = Identifier::parse(value.get("id")?.as_str()?)
        .ok()?
        .to_string();
    if matches!(
        id.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) {
        return None;
    }
    let count = i32::try_from(value.get("count")?.as_u64()?).ok()?;
    if !(1..=99).contains(&count) {
        return None;
    }
    let mut stack = Compound::from([
        ("id".into(), Tag::String(id.as_str().into())),
        ("count".into(), Tag::Int(count)),
    ]);
    if let Some(components) = value.get("components_nbt") {
        let bytes = STANDARD.decode(components.as_str()?).ok()?;
        let patch = Tag::try_from(bytes.clone()).ok()?;
        if !matches!(patch, Tag::Compound(_)) || Vec::<u8>::try_from(&patch).ok()? != bytes {
            return None;
        }
        stack.insert("components".into(), patch);
    }
    ItemStack::from_nbt(host, &stack)
}

#[cfg(test)]
pub(crate) fn with_large_components(host: &dyn Host, mut stack: ItemStack) -> ItemStack {
    let mut patch = stack
        .components()
        .map(|patch| patch.as_nbt().clone())
        .unwrap_or_default();
    let key = "minecraft:custom_data".into();
    let mut custom = match patch.remove(&key) {
        Some(Tag::Compound(custom)) => custom,
        None => Compound::new(),
        _ => unreachable!("the fixture uses a valid item"),
    };
    custom.insert(
        "long_note".into(),
        Tag::String("a".repeat(50 * 1024).as_str().into()),
    );
    patch.insert(key, Tag::Compound(custom));
    stack.set_components(patch).unwrap();
    let value = crate::item_action::stack_value(host, &stack).unwrap();
    assert!(value.to_string().len() > 64 * 1024);
    stack
}
