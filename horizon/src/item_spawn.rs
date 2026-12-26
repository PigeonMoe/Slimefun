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
    enqueue(host, level, position, item, reason.natural()).map(|_| ())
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

fn pending(host: &mut dyn ServerHost, level: LevelRef) -> Result<(String, Compound), ()> {
    let dimension = level.dimension().id(host).ok_or(())?;
    let all = PENDING
        .get_existing(host, Holder::Server)
        .map_err(|_| ())?
        .unwrap_or_default();
    // NBT lists must be homogeneous. Preserve unresolved compounds, but never
    // append a compound to an incompatible list or overwrite malformed data.
    if let Some(entry) = all.get(&dimension.as_str().into())
        && !matches!(entry, Tag::List(rows) if rows.iter().all(|row| matches!(row, Tag::Compound(_))))
    {
        return Err(());
    }
    Ok((dimension, all))
}

fn enqueue(
    host: &mut dyn ServerHost,
    level: LevelRef,
    position: [f64; 3],
    item: ItemStack,
    natural: bool,
) -> Result<usize, ()> {
    let (dimension, mut all) = pending(host, level)?;
    let entry = all
        .entry(dimension.as_str().into())
        .or_insert_with(|| Tag::List(Vec::new()));
    let Tag::List(drops) = entry else {
        return Err(());
    };
    let index = drops.len();
    drops.push(Tag::compound([
        ("position", position_tag(position)),
        ("item", Tag::Compound(item.to_nbt(host).ok_or(())?)),
        ("natural", Tag::Byte(i8::from(natural))),
    ]));
    PENDING.set(host, Holder::Server, all).map_err(|_| ())?;
    Ok(index)
}

fn outside_transaction(host: &dyn ServerHost) -> bool {
    matches!(
        host.transaction_lifecycle(),
        mod_api::TransactionLifecycle::None
    )
}

pub(crate) fn can_return_offering(host: &mut dyn ServerHost, level: LevelRef) -> bool {
    outside_transaction(host) && pending(host, level).is_ok()
}

/// The placement event already approved this stack. Reserve its return in the
/// server journal before removing the pedestal, and abort the reservation if
/// removal fails. Ordinary block writes cannot be undone by an outer rollback.
pub(crate) fn return_offering(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    item: ItemStack,
    remove: impl FnOnce(&mut dyn ServerHost) -> bool,
) -> bool {
    if !outside_transaction(host) {
        return false;
    }
    let Ok(index) = host.transaction(|host, _| {
        let index = enqueue(host, level, pos.map(f64::from), item, false)?;
        remove(host).then_some(index).ok_or(())
    }) else {
        return false;
    };
    // Do not drain unrelated drops or identify an offering by stack equality.
    deliver(host, level, Some(index));
    true
}

// A spawn inside a transaction only reserves an id. Join listeners can still
// veto it at commit, so a producer must not relinquish its item on that id.
pub(crate) fn confirmed_return(
    host: &mut dyn ServerHost,
    level: LevelRef,
    [x, y, z]: [f64; 3],
    item: ItemStack,
) -> Option<mod_api::EntityRef> {
    if !outside_transaction(host) {
        return None;
    }
    level.spawn_item(host, x, y, z, item, 10).ok().flatten()
}

fn queued_item(
    host: &dyn mod_api::Host,
    level: LevelRef,
    row: &Tag,
) -> Option<([f64; 3], ItemStack, bool)> {
    let Tag::Compound(data) = row else {
        return None;
    };
    if data.contains_key(&"retry".into()) && level.game_time(host).is_some_and(|now| now % 20 != 0)
    {
        return None;
    }
    let position = read_position(data.get(&"position".into())?)?;
    if !valid_destination(host, level, position)
        || !level.is_loaded(host, position.map(|axis| axis.floor() as i32))
    {
        return None;
    }
    let Tag::Compound(item) = data.get(&"item".into())? else {
        return None;
    };
    let Tag::Byte(natural) = data.get(&"natural".into())? else {
        return None;
    };
    Some((position, ItemStack::from_nbt(host, item)?, *natural != 0))
}

pub(crate) fn tick(host: &mut dyn ServerHost, level: LevelRef) {
    deliver(host, level, None);
}

fn deliver(host: &mut dyn ServerHost, level: LevelRef, only: Option<usize>) {
    let Some(dimension) = level.dimension().id(host).filter(|_| level.in_place(host)) else {
        return;
    };
    let Ok(Some(all)) = PENDING.get_existing(host, Holder::Server) else {
        return;
    };
    let key = dimension.as_str().into();
    let Some(Tag::List(rows)) = all.get(&key) else {
        return;
    };
    if rows.is_empty() || !outside_transaction(host) {
        return;
    }
    let selected = match only {
        Some(index) if index < rows.len() => index..index + 1,
        Some(_) => return,
        None => 0..rows.len(),
    };
    let mut retained = Vec::new();
    let mut spawned = Vec::new();
    let mut changed = false;
    for row in &rows[selected.clone()] {
        let Some((mut position, item, natural)) = queued_item(host, level, row) else {
            retained.push(row.clone());
            continue;
        };
        if natural {
            position = natural_drop_position(host, level, position);
        }
        if let Some(entity) = confirmed_return(host, level, position, item) {
            spawned.push(entity);
            changed = true;
        } else if let Tag::Compound(mut data) = row.clone() {
            // Keep the approved payload and throttle repeated engine vetoes.
            changed |= data.insert("retry".into(), Tag::Byte(1)).is_none();
            retained.push(Tag::Compound(data));
        }
    }
    if !changed {
        return;
    }
    // Join callbacks can enqueue additional drops. Only replace the range
    // actually processed, preserving appends and updates to other dimensions.
    let saved = (|| -> Result<(), ()> {
        let mut latest = PENDING
            .get_existing(host, Holder::Server)
            .map_err(|_| ())?
            .ok_or(())?;
        let Some(Tag::List(current)) = latest.get_mut(&key) else {
            return Err(());
        };
        if !current.starts_with(rows) {
            return Err(());
        }
        current.splice(selected, retained);
        if current.is_empty() {
            latest.remove(&key);
        }
        PENDING.set(host, Holder::Server, latest).map_err(|_| ())
    })();
    if saved.is_err() {
        for entity in spawned {
            let _ = entity.discard(host);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand_machine::craft_tests::CraftHost;
    use mod_api::__private::{ModPhase, PhaseOwner};

    const POS: [i32; 3] = [2, 65, -4];

    #[test]
    fn offering_survives_veto_and_reload_without_replaying_placement() {
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let stack = crate::items::STEEL_PLATE.stack(&host, 2).unwrap();
        host.tick_time = Some(11);
        host.reject_entity = true;
        assert!(can_return_offering(&mut host, level));
        assert!(return_offering(
            &mut host,
            level,
            POS,
            stack.clone(),
            |_| true
        ));
        assert!(host.drops.is_empty());
        host.game.attachments = mod_api::Attachments::from_nbt(host.game.attachments.to_nbt());
        host.reject_entity = false;
        host.tick_time = Some(12);
        tick(&mut host, level);
        assert!(host.drops.is_empty());
        host.tick_time = Some(20);
        tick(&mut host, level);
        host.game.attachments = mod_api::Attachments::from_nbt(host.game.attachments.to_nbt());
        host.tick_time = Some(40);
        tick(&mut host, level);
        assert_eq!(host.drops, [(POS.map(f64::from), stack, 10)]);
        assert!(host.spawn_calls.is_empty());
    }

    #[test]
    fn offering_only_delivers_its_own_row_and_preserves_identical_join_appends() {
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let stack = host.stock("minecraft:diamond", 1);
        let previous = host.stock("minecraft:iron_ingot", 3);
        let pos = POS.map(f64::from);
        enqueue(&mut host, level, pos, previous.clone(), false).unwrap();
        enqueue(&mut host, level, pos, stack.clone(), false).unwrap();
        host.spawn_callback = Some(|host| {
            let item = host.stock("minecraft:diamond", 1);
            let level = host.active_level;
            enqueue(host, level, POS.map(f64::from), item, false).unwrap();
        });
        assert!(return_offering(
            &mut host,
            level,
            POS,
            stack.clone(),
            |_| true
        ));
        let diamond = (pos, stack, 10);
        assert_eq!(host.drops, [diamond.clone()]);
        tick(&mut host, level);
        tick(&mut host, level);
        assert_eq!(
            host.drops,
            [
                diamond.clone(),
                (pos, previous, 10),
                diamond.clone(),
                diamond
            ]
        );
        assert!(host.spawn_calls.is_empty());
    }

    #[test]
    fn offering_aborts_on_failed_removal_open_transaction_or_corrupt_queue() {
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let stack = host.stock("minecraft:diamond", 1);
        let initial = host.game.attachments.to_nbt();
        assert!(!return_offering(
            &mut host,
            level,
            POS,
            stack.clone(),
            |_| false
        ));
        host.transaction(|host, _| {
            assert!(!can_return_offering(host, level));
            assert!(!return_offering(
                host,
                level,
                POS,
                stack.clone(),
                |_| panic!()
            ));
            Ok::<_, ()>(())
        })
        .unwrap();
        tick(&mut host, level);
        assert_eq!(host.game.attachments.to_nbt(), initial);
        for bad in [Tag::Byte(0), Tag::List(vec![Tag::Byte(0)])] {
            let queue = Compound::from([("minecraft:overworld".into(), bad)]);
            PENDING
                .set(&mut host.game.attachments, Holder::Server, queue.clone())
                .unwrap();
            assert!(!can_return_offering(&mut host, level));
            assert!(!return_offering(
                &mut host,
                level,
                POS,
                stack.clone(),
                |_| panic!()
            ));
            assert_eq!(
                PENDING.get_existing(&mut host.game.attachments, Holder::Server),
                Ok(Some(queue))
            );
        }
        assert!(host.drops.is_empty() && host.spawn_calls.is_empty());
    }

    #[test]
    fn offering_discards_spawn_if_join_callback_invalidates_queue_snapshot() {
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let stack = host.stock("minecraft:diamond", 1);
        host.spawn_callback = Some(|host| {
            let mut all = PENDING
                .get_existing(&mut host.game.attachments, Holder::Server)
                .unwrap()
                .unwrap();
            let Tag::List(rows) = all.get_mut(&"minecraft:overworld".into()).unwrap() else {
                panic!()
            };
            rows.insert(0, Tag::Compound(Compound::new()));
            PENDING
                .set(&mut host.game.attachments, Holder::Server, all)
                .unwrap();
        });
        assert!(return_offering(
            &mut host,
            level,
            POS,
            stack.clone(),
            |_| true
        ));
        assert!(host.drops.is_empty());
        tick(&mut host, level);
        tick(&mut host, level);
        assert_eq!(host.drops, [(POS.map(f64::from), stack, 10)]);
        assert!(host.spawn_calls.is_empty());
    }
}
