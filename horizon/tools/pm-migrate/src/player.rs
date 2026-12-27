// SPDX-License-Identifier: GPL-3.0-only
//! Translate Bukkit's 41 slots to Horizon's inventory and equipment, retaining the
//! rest of the destination character. Only accept a current, UUID-bound base file.
use crate::Result;
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use horizon_core::{
    nbt::{self, Compound, Limits, NamedTag, Tag},
    text::parse_java_uuid,
    version::DATA_VERSION,
};
use horizon_items::{
    equipment::*,
    husksync_inventory::NativePlayerItems,
    item_nbt::item_to_nbt_with_items,
    items::{ItemStack, Items},
};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

pub fn load(path: &Path) -> Result<(NamedTag, Vec<u8>)> {
    let max = Limits::saved().max_stored_bytes();
    if !path.symlink_metadata()?.is_file() {
        return Err("expected a regular player file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err("compressed player file exceeds limit".into());
    }
    Ok((read_gzip(&bytes, Limits::saved())?, bytes))
}

fn read_gzip(bytes: &[u8], limits: Limits) -> Result<NamedTag> {
    let max = limits.max_bytes;
    let mut gzip = GzDecoder::new(bytes);
    let mut raw = Vec::new();
    gzip.by_ref().take(max as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > max || !gzip.into_inner().is_empty() {
        return Err("oversized or trailing gzip data".into());
    }
    let (named, used) = nbt::read_named_strict(&raw, limits)?;
    if used != raw.len() {
        return Err("unexpected trailing NBT".into());
    }
    Ok(named)
}

// Mirror the host saved-item checks without reserializing the original SFP1 bytes.
pub fn validate_bag_item(bytes: &[u8], items: &Items) -> Result<()> {
    let Tag::Compound(mut input) = read_gzip(
        bytes,
        Limits {
            max_bytes: 16 << 20,
            ..Limits::default()
        },
    )?
    .tag
    else {
        return Err("expected an item compound".into());
    };
    let Some(Tag::Int(version)) = input.remove(&"DataVersion".into()) else {
        return Err("missing item version".into());
    };
    if !(0..=DATA_VERSION).contains(&version)
        || input.contains_key(&"count".into()) && input.contains_key(&"Count".into())
    {
        return Err("invalid item version or ambiguous count".into());
    }
    let count = match input
        .get(&"count".into())
        .or_else(|| input.get(&"Count".into()))
    {
        None => 1,
        Some(Tag::Byte(v)) => i32::from(*v),
        Some(Tag::Short(v)) => i32::from(*v),
        Some(Tag::Int(v)) => *v,
        _ => return Err("invalid item count".into()),
    };
    let fixed = horizon_world::datafix::upgrade_item_stack(version, input)
        .map_err(|_| "item upgrade failed")?;
    if !(1..=99).contains(&count)
        || fixed
            .get(&"components".into())
            .is_some_and(|v| !matches!(v, Tag::Compound(_)))
    {
        return Err("invalid count or components".into());
    }
    let stack = horizon_items::item_nbt::item_from_nbt(&Tag::Compound(fixed))
        .ok_or("invalid saved item")?;
    if stack.count != count as u32
        || stack.item.as_ref() == "minecraft:air"
        || items.get(&stack.item).is_none()
    {
        return Err("unavailable item or changed count".into());
    }
    // Match backpacks::allowed_contents on the upgraded stack. Both item and
    // component names may omit "minecraft:" in the original Paper NBT.
    if stack
        .item
        .strip_prefix("minecraft:")
        .is_some_and(|name| name == "shulker_box" || name.ends_with("_shulker_box"))
    {
        return Err(format!("prohibited shulker box: {}", stack.item).into());
    }
    // Slimefun's storage_backpack_id follows the PDC marker, regardless of
    // the carrier. ENDER_BACKPACK merely opens the player's ender chest.
    if let Some(Tag::String(id)) = stack
        .custom_data()
        .and_then(|data| data.get(&"PublicBukkitValues".into()))
        .and_then(|values| values.get("slimefun:slimefun_item"))
        && let Ok(id) = id.to_string()
        && matches!(
            id.as_str(),
            "SMALL_BACKPACK"
                | "MEDIUM_BACKPACK"
                | "LARGE_BACKPACK"
                | "WOVEN_BACKPACK"
                | "GILDED_BACKPACK"
                | "RADIANT_BACKPACK"
                | "BOUND_BACKPACK"
                | "RESTORED_BACKPACK"
                | "COOLER"
        )
    {
        return Err(format!("prohibited nested Slimefun backpack: {id}").into());
    }
    Ok(())
}

pub fn store(path: &Path, named: &NamedTag) -> Result<()> {
    let bytes = nbt::write_named_strict(named, Limits::saved())?;
    let mut gzip = GzEncoder::new(fs::File::create_new(path)?, Compression::default());
    gzip.write_all(&bytes)?;
    gzip.finish()?;
    if load(path)?.0 != *named {
        return Err("player file read-back mismatch".into());
    }
    Ok(())
}

pub fn check<'a>(named: &'a mut NamedTag, owner: &str) -> Result<&'a mut Compound> {
    let uuid = parse_java_uuid(owner).ok_or("invalid player UUID")?;
    let ints = [96, 64, 32, 0]
        .map(|shift: u32| (uuid >> shift) as i32)
        .to_vec();
    let Tag::Compound(tag) = &mut named.tag else {
        return Err("missing player compound".into());
    };
    if tag.get(&"DataVersion".into()) != Some(&Tag::Int(DATA_VERSION))
        || tag.get(&"UUID".into()) != Some(&Tag::IntArray(ints))
    {
        return Err("target player UUID or DataVersion mismatch".into());
    }
    if ["horizon:retained_cursor", "horizon:retained_inputs"]
        .iter()
        .any(|k| tag.contains_key(&(*k).into()))
    {
        return Err("player has retained inventory from a previous session".into());
    }
    if let Some(markers) = tag.get(&"HorizonTransferProfiles".into()) {
        if !matches!(markers, Tag::Compound(_)) || markers.get("slimefun:profile").is_some() {
            return Err("destination has a committed or invalid transfer profile".into());
        }
    }
    // Keep the same handover barriers as the live plugin. Local repairs
    // reinsert a stack into the original slot on login, paid research resumes,
    // and an administrator's reset suppresses all subsequent legacy unlocks.
    if let Some(data) = tag.get(&"NeoForgeData".into()) {
        if !matches!(data, Tag::Compound(_)) {
            return Err("invalid destination NeoForgeData".into());
        }
        if let Some(persisted) = data.get("PlayerPersisted") {
            if !matches!(persisted, Tag::Compound(_)) {
                return Err("invalid destination PlayerPersisted".into());
            }
            for field in [
                "slimefun:sync_profile_replaced",
                "slimefun:sync_research_projection",
                "slimefun:local_research_projection",
                "slimefun:pending_anvil_repairs",
                "slimefun:pending_research",
                "slimefun:skip_legacy_research_import",
            ] {
                if persisted.get(field).is_some() {
                    return Err(format!("destination has conflicting local state: {field}").into());
                }
            }
        }
    }
    Ok(tag)
}

fn container(stacks: &[Option<ItemStack>], items: &Items) -> Result<Tag> {
    let mut list = Vec::new();
    for (index, stack) in stacks.iter().enumerate() {
        if let Some(stack) = stack {
            let Tag::Compound(mut nbt) = item_to_nbt_with_items(stack, items) else {
                return Err("invalid stack tag".into());
            };
            nbt.insert("Slot".into(), Tag::Byte(index as i8));
            list.push(Tag::Compound(nbt));
        }
    }
    Ok(Tag::List(list))
}

pub fn inventory(tag: &mut Compound, native: &NativePlayerItems, items: &Items) -> Result<()> {
    let mut equipment = match tag.remove(&"equipment".into()) {
        Some(Tag::Compound(eq)) => eq,
        None => Compound::new(),
        _ => return Err("invalid destination equipment".into()),
    };
    // Horizon derives main hand from SelectedItemSlot. Body and saddle are separate.
    equipment.remove(&SLOT_NAMES[MAINHAND].into());
    for (ord, stack) in [FEET, LEGS, CHEST, HEAD, OFFHAND]
        .into_iter()
        .zip(&native.inventory[36..])
    {
        let key = SLOT_NAMES[ord].into();
        if let Some(stack) = stack {
            equipment.insert(key, item_to_nbt_with_items(stack, items));
        } else {
            equipment.remove(&key);
        }
    }
    if !equipment.is_empty() || native.inventory[native.held_item_slot as usize].is_some() {
        tag.insert("equipment".into(), Tag::Compound(equipment));
    }
    tag.insert(
        "Inventory".into(),
        container(&native.inventory[..36], items)?,
    );
    tag.insert("EnderItems".into(), container(&native.ender_chest, items)?);
    tag.insert(
        "SelectedItemSlot".into(),
        Tag::Int(native.held_item_slot.into()),
    );
    Ok(())
}

// GlobalBackpacks reads the server attachment before checking an SFP1 archive.
// Inspect the actual level file, never the vanilla guard of a native save.
pub fn backpack_owners(world: &Path) -> Result<std::collections::BTreeSet<String>> {
    use horizon_world::world_storage::{NATIVE_LEVEL, is_native};
    let path = world.join(if is_native(world) {
        NATIVE_LEVEL
    } else {
        "level.dat"
    });
    let root = load(&path)?.0.tag;
    if root.get("Data").and_then(|t| t.get("DataVersion")) != Some(&Tag::Int(DATA_VERSION)) {
        return Err("missing or incompatible level data".into());
    }
    let mut map = &root;
    let mut ids = std::collections::BTreeSet::new();
    for field in [
        "horizon:server_attachments",
        "slimefun",
        "backpacks",
        "value",
    ] {
        let Some(child) = map.get(field) else {
            if field == "value" {
                return Err("missing Slimefun backpack attachment value".into());
            }
            return Ok(ids);
        };
        if !matches!(child, Tag::Compound(_)) {
            return Err("malformed Slimefun backpack attachment".into());
        }
        map = child;
    }
    let Tag::Compound(records) = map else {
        unreachable!()
    };
    for name in records.keys() {
        let name = name
            .to_string()
            .map_err(|_| "invalid backpack identifier")?;
        let (owner, _) = name
            .split_once(['#', '/'])
            .ok_or("malformed backpack owner")?;
        if owner.len() != 32 || !owner.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("malformed backpack UUID".into());
        }
        ids.insert(owner.to_ascii_lowercase());
    }
    Ok(ids)
}
