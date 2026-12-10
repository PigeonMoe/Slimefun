// SPDX-License-Identifier: GPL-3.0-only

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mod_api::{
    Compound, Host, HostTransaction, Identifier, ItemStack, LevelRef, PlayerRef, ServerHost, Tag,
};
use serde_json::{Value, json};

const TOPIC: &str = "slimefun:multiblock_craft";

/// None vetoes the craft. An approved empty output is the panner's AIR result.
pub(crate) fn edit_hand_output(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    machine: &str,
    position: [i32; 3],
    input: &ItemStack,
    proposed: Option<&ItemStack>,
) -> Option<Option<ItemStack>> {
    let context = json!({
        "player": crate::pm_profile::uuid_string(player.uuid()),
        "dimension": level.dimension().id(host)?,
        "multiblock": machine,
        "position": position,
        "input": [stack_value(host, input)?],
    });
    let proposed_value = match proposed {
        Some(stack) => stack_value(host, stack)?,
        None => Value::Null,
    };
    let result = host.edit_mod_action(TOPIC, &context.to_string(), &proposed_value.to_string())?;
    let result = serde_json::from_str(&result).ok()?;
    if result == proposed_value {
        return Some(proposed.cloned());
    }
    match result {
        Value::Null => Some(None),
        value => {
            let stack = stack_from_value(host, &value)?;
            // Use the engine's normal stack-write admission before taking any input.
            host.transaction(|host, tx| {
                host.scratch_stack(tx, stack.clone())
                    .ok()
                    .flatten()
                    .map(|_| ())
                    .ok_or(())
            })
            .ok()?;
            Some(Some(stack))
        }
    }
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
