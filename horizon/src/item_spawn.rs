// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    AttachmentCodec, AttachmentType, Compound, Holder, HostTransaction, ItemStack, LevelRef,
    PlayerRef, ServerHost, Tag,
};
use serde_json::{Value, json};

use crate::{
    item_action::{stack_value, validated_stack},
    pm_profile::uuid_string,
    random::natural_drop_position,
};

#[derive(Clone, Copy)]
pub(crate) enum Reason {
    GoldPan,
    ChristmasPresent,
    EasterEgg,
    BrokenSpawner,
    MultiblockOverflow,
    CargoOverflow,
    AncientPedestal,
}

impl Reason {
    fn paper_name(self) -> &'static str {
        match self {
            Self::GoldPan => "GOLD_PAN_USE",
            Self::ChristmasPresent => "CHRISTMAS_PRESENT_OPENED",
            Self::EasterEgg => "EASTER_EGG_OPENED",
            Self::BrokenSpawner => "BROKEN_SPAWNER_DROP",
            Self::MultiblockOverflow => "MULTIBLOCK_MACHINE_OVERFLOW",
            Self::CargoOverflow => "CARGO_OVERFLOW",
            Self::AncientPedestal => "ANCIENT_PEDESTAL_PLACE_ITEM",
        }
    }

    fn natural(self) -> bool {
        !matches!(self, Self::CargoOverflow | Self::AncientPedestal)
    }
}

const PENDING: AttachmentType<Compound> = AttachmentType {
    namespace: "slimefun",
    name: "item_spawn_pending",
    default: Compound::new,
    codec: Some(AttachmentCodec {
        encode: |value| Ok(value.clone()),
        decode: |value| Ok(value.clone()),
    }),
    copy_on_death: false,
    sync: false,
};

/// Suppression completes the drop path. An engine spawn refusal remains retryable for
/// producers that keep a deferred output.
pub(crate) fn drop_item(
    host: &mut dyn ServerHost,
    level: LevelRef,
    position: [impl Into<f64>; 3],
    item: ItemStack,
    reason: Reason,
    player: Option<PlayerRef>,
) -> Result<(), ()> {
    let Some((level, position, item)) =
        approved_drop(host, level, position.map(Into::into), item, reason, player)
    else {
        return Ok(());
    };
    if level.in_place(host) {
        return spawn(host, level, position, item, reason.natural());
    }
    enqueue(host, level, position, item, reason.natural())
}

fn spawn(
    host: &mut dyn ServerHost,
    level: LevelRef,
    position: [f64; 3],
    item: ItemStack,
    natural: bool,
) -> Result<(), ()> {
    let [x, y, z] = if natural {
        natural_drop_position(host, level, position)
    } else {
        position
    };
    level
        .spawn_item(host, x, y, z, item, 10)
        .map_err(|_| ())?
        .ok_or(())?;
    Ok(())
}

fn enqueue(
    host: &mut dyn ServerHost,
    level: LevelRef,
    position: [f64; 3],
    item: ItemStack,
    natural: bool,
) -> Result<(), ()> {
    let dimension = level.dimension().id(host).ok_or(())?;
    let mut all = PENDING
        .get_existing(host, Holder::Server)
        .map_err(|_| ())?
        .unwrap_or_default();
    let entry = all
        .entry(dimension.as_str().into())
        .or_insert_with(|| Tag::List(Vec::new()));
    let Tag::List(drops) = entry else {
        return Err(());
    };
    drops.push(Tag::compound([
        ("position", position_tag(position)),
        ("item", Tag::Compound(item.to_nbt(host).ok_or(())?)),
        ("natural", Tag::Byte(i8::from(natural))),
    ]));
    PENDING.set(host, Holder::Server, all).map_err(|_| ())
}

pub(crate) fn tick(host: &mut dyn ServerHost, level: LevelRef) {
    let Some(dimension) = level.dimension().id(host).filter(|_| level.in_place(host)) else {
        return;
    };
    let Ok(Some(mut all)) = PENDING.get_existing(host, Holder::Server) else {
        return;
    };
    let key = dimension.as_str().into();
    if !all.contains_key(&key) {
        return;
    }
    let _: Result<(), ()> = host.transaction(|host, _| {
        let Some(Tag::List(rows)) = all.get_mut(&key) else {
            return Ok(());
        };
        let count = rows.len();
        rows.retain(|row| {
            let Tag::Compound(data) = row else {
                return false;
            };
            let (Some(position), Some(Tag::Compound(item)), Some(Tag::Byte(natural))) = (
                data.get(&"position".into()).and_then(read_position),
                data.get(&"item".into()),
                data.get(&"natural".into()),
            ) else {
                return false;
            };
            if !valid_destination(host, level, position) {
                return false;
            }
            if !level.is_loaded(host, position.map(|axis| axis.floor() as i32)) {
                return true;
            }
            if let Some(item) = ItemStack::from_nbt(host, item) {
                let _ = spawn(host, level, position, item, *natural != 0);
            }
            false
        });
        if rows.len() != count {
            if rows.is_empty() {
                all.remove(&key);
            }
            PENDING.set(host, Holder::Server, all).map_err(|_| ())?;
        }
        Ok(())
    });
}

pub(crate) fn position_tag(position: [f64; 3]) -> Tag {
    Tag::List(position.map(|axis| Tag::Double(axis.to_bits())).into())
}

pub(crate) fn read_position(tag: &Tag) -> Option<[f64; 3]> {
    let Tag::List(axes) = tag else { return None };
    let [Tag::Double(x), Tag::Double(y), Tag::Double(z)] = axes.as_slice() else {
        return None;
    };
    let position = [*x, *y, *z].map(f64::from_bits);
    position
        .iter()
        .all(|axis| axis.is_finite())
        .then_some(position)
}

fn valid_destination(host: &dyn mod_api::Host, level: LevelRef, [x, y, z]: [f64; 3]) -> bool {
    x.abs() < 30_000_000.0
        && z.abs() < 30_000_000.0
        && y.is_finite()
        && level.height(host).is_none_or(|(min, height)| {
            y >= f64::from(min) && y < f64::from(min) + f64::from(height)
        })
}

pub(crate) fn approved_drop(
    host: &mut dyn ServerHost,
    level: LevelRef,
    position: [f64; 3],
    item: ItemStack,
    reason: Reason,
    player: Option<PlayerRef>,
) -> Option<(LevelRef, [f64; 3], ItemStack)> {
    if !position.iter().all(|axis| axis.is_finite()) {
        return None;
    }
    let dimension = level.dimension().id(host)?;
    let item_value = stack_value(host, &item)?;
    let context = json!({
        "reason": reason.paper_name(),
        "player": player.map(|player| uuid_string(player.uuid())),
    });
    let proposed = json!({
        "dimension": dimension,
        "position": position,
        "item": item_value,
    });
    let result = host.edit_mod_action(
        "slimefun:item_spawn",
        &context.to_string(),
        &proposed.to_string(),
    )?;
    let edited: Value = serde_json::from_str(&result).ok()?;
    if edited == proposed {
        return Some((level, position, item));
    }
    let destination = edited.get("dimension")?.as_str()?;
    let level = if destination == dimension {
        level
    } else {
        host.level(destination)?
    };
    let position: [f64; 3] = serde_json::from_value(edited.get("position")?.clone()).ok()?;
    if !valid_destination(host, level, position) {
        return None;
    }
    let edited_item = edited.get("item")?;
    let item = if edited_item == &item_value {
        item
    } else {
        validated_stack(host, edited_item)?
    };
    Some((level, position, item))
}
