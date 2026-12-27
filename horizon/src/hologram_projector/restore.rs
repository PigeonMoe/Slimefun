// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::HostTransaction;

const CONFLICT: &str =
    "Conflicting armor stand at the Paper projection. Check the original world and archive.";
const RETRY: &str = "Wait for the projector chunk and its entities to finish loading, then retry.";
const ALREADY: &str = "This Hologram Projector is already restored.";
const WRONG_UUID: &str = "The specified UUID does not match the original Paper projection.";

fn from_archive(row: &toml::Table, tick: i64) -> Result<Projector, &'static str> {
    let metadata = row
        .get("metadata")
        .and_then(toml::Value::as_table)
        .ok_or("The Paper Hologram Projector is missing metadata.")?;
    let owner = metadata
        .get("owner")
        .and_then(toml::Value::as_str)
        .and_then(network_runtime::parse_uuid)
        .ok_or("The Paper Hologram Projector has no valid owner.")?;
    let label = match metadata.get("text") {
        None => DEFAULT_LABEL,
        Some(value) => value.as_str().ok_or("Invalid Paper projector text.")?,
    };
    let offset = match metadata.get("offset") {
        None => DEFAULT_OFFSET,
        Some(value) => {
            let number = value
                .as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|n| n.is_finite() && n.abs() <= 30_000_000.0)
                .ok_or("Invalid Paper projector offset.")?;
            (number * 100.0).round() as i64
        }
    };
    Ok(Projector::new(owner, label.into(), offset, tick))
}

// A visible name alone is insufficient: Entity.getName can fall back to a
// type name, and a component with a click event may render the same letters.
fn literal(value: &Tag, depth: usize) -> bool {
    if depth >= 32 {
        return false;
    }
    match value {
        Tag::String(_) => true,
        Tag::List(parts) => parts.iter().all(|part| literal(part, depth + 1)),
        Tag::Compound(fields) => {
            fields.contains_key(&"text".into())
                && fields
                    .iter()
                    .all(|(key, part)| match key.to_string().as_deref() {
                        Ok("text" | "color") => matches!(part, Tag::String(_)),
                        Ok("italic" | "bold" | "obfuscated" | "underlined" | "strikethrough") => {
                            matches!(part, Tag::Byte(0 | 1))
                        }
                        Ok("extra") => matches!(part, Tag::List(_)) && literal(part, depth + 1),
                        _ => false,
                    })
        }
        _ => false,
    }
}

fn empty_marker(data: &Compound) -> bool {
    [
        "Invisible",
        "Silent",
        "NoGravity",
        "Marker",
        "CustomNameVisible",
    ]
    .iter()
    .all(|&flag| data.get(&flag.into()) == Some(&Tag::Byte(1)))
        && [
            "equipment",
            "ArmorItems",
            "HandItems",
            "Passengers",
            "Leash",
            "leash",
            "PublicBukkitValues",
            "horizon:attachments",
        ]
        .iter()
        .all(|&key| !data.contains_key(&key.into()))
        && ["Small", "ShowArms"]
            .iter()
            .all(|&key| matches!(data.get(&key.into()), None | Some(Tag::Byte(0))))
        && matches!(data.get(&"DisabledSlots".into()), None | Some(Tag::Int(0)))
        && data
            .get(&"Pose".into())
            .is_none_or(|pose| matches!(pose, Tag::Compound(parts) if parts.is_empty()))
        && data
            .get(&"CustomName".into())
            .is_some_and(|name| literal(name, 0))
}

#[derive(Default)]
struct Projections {
    // dev.94 could create its own copy next to the original untagged stand.
    native: Option<EntityRef>,
    bound: Option<(EntityRef, bool)>,
    unmarked: Option<(EntityRef, u128)>,
}

fn candidates(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    record: &Projector,
) -> Result<Projections, &'static str> {
    let desired = record.location(pos);
    let title = plain_label(&record.label);
    let anchor = tag(pos);
    let mut found = Projections::default();
    for entity in level.all_entities(host).ok_or(RETRY)? {
        if !entity
            .kind(host)
            .is_some_and(|kind| kind.id(host) == "minecraft:armor_stand")
        {
            continue;
        }
        let here = entity.position(host).ok_or(RETRY)?;
        let tags = entity.tags(host).ok_or(RETRY)?;
        let native = tags.contains(&anchor);
        let exact = here
            .into_iter()
            .zip(desired)
            .all(|(a, b)| (a - b).abs() <= 1e-6);
        // Java searches within squared distance 0.4. A near match must
        // prevent a duplicate, but is not proof that the stand belongs here.
        if !native && !near_projection(here, desired) {
            continue;
        }
        let title_matches = entity.name(host).ok_or(RETRY)? == title;
        if !native && !exact && !title_matches {
            continue;
        }
        if !exact
            || !title_matches
            || !projection_stand(host, entity)
            || entity.custom_name_visible(host) != Some(true)
            || entity.is_passenger(host) != Some(false)
            || entity.is_vehicle(host) != Some(false)
            || tags.len() != usize::from(native)
        {
            return Err(CONFLICT);
        }
        // Reading NBT may allocate a UUID. Only accept the identity that
        // existed before the inspection.
        let known = entity.known_uuid(host);
        let data = entity.nbt(host).ok_or(RETRY)?;
        if !empty_marker(&data) {
            return Err(CONFLICT);
        }
        let protected = entity.permanently_invulnerable(host).ok_or(RETRY)?;
        match data.get(&"BukkitValues".into()) {
            Some(Tag::Compound(values))
                if values.len() == 1 && network_runtime::paper_hologram_id(values, pos) =>
            {
                // HologramsService marks its stand but does not set NoBasePlate.
                if (native && !protected) || found.bound.replace((entity, native)).is_some() {
                    return Err(CONFLICT);
                }
            }
            None if data.get(&"NoBasePlate".into()) == Some(&Tag::Byte(1)) => {
                if native {
                    if !protected || found.native.replace(entity).is_some() {
                        return Err(CONFLICT);
                    }
                } else {
                    let uuid = known.ok_or(RETRY)?;
                    if protected || found.unmarked.replace((entity, uuid)).is_some() {
                        return Err(CONFLICT);
                    }
                }
            }
            _ => return Err(CONFLICT),
        }
    }
    if found.bound.is_some() && (found.native.is_some() || found.unmarked.is_some()) {
        return Err(CONFLICT);
    }
    Ok(found)
}

fn adopt(
    host: &mut dyn ServerHost,
    pos: Pos,
    original: EntityRef,
    duplicate: Option<EntityRef>,
) -> Result<(), &'static str> {
    let anchor = tag(pos);
    let protected = original.permanently_invulnerable(host).ok_or(RETRY)?;
    if !original.add_tag(host, &anchor) {
        return Err("Could not bind the original Paper projection.");
    }
    // Tags and protection can be changed immediately by the host. Undo them
    // explicitly on failure. Discard the verified duplicate only as the last step.
    if !protected && !original.set_invulnerable(host, true) {
        original.remove_tag(host, &anchor);
        return Err("Could not protect the original Paper projection.");
    }
    if let Some(copy) = duplicate
        && !copy.remove(host, RemovalReason::Discarded)
    {
        if !protected {
            original.set_invulnerable(host, false);
        }
        original.remove_tag(host, &anchor);
        return Err("Could not retire the previous Horizon projection.");
    }
    Ok(())
}

pub(crate) fn restore_paper(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    row: &toml::Table,
    confirmed: Option<u128>,
) -> Result<String, String> {
    if !level.in_place(host)
        || level
            .block(host, pos)
            .is_none_or(|block| block.id(host) != CARRIER)
    {
        return Err("Load the original quartz slab in the active dimension first.".into());
    }
    let dimension = level.dimension().id(host).ok_or(RETRY)?;
    if level.should_tick_blocks_at(host, pos) != Some(true)
        || RETIRED
            .lock()
            .unwrap()
            .contains_key(&(dimension.clone(), pos))
    {
        return Err(RETRY.into());
    }
    let previous = STATES
        .get_existing(host, Holder::Chunk(chunk(pos)))
        .map_err(|_| RETRY)?;
    let existing = previous
        .as_ref()
        .and_then(|data| data.get(&key(pos).as_str().into()))
        .map(|value| Projector::decode(value).ok_or("The saved projector record is damaged."))
        .transpose()?;
    let record = from_archive(row, level.game_time(host).unwrap_or_default())?;
    if let Some(current) = &existing {
        if current.owner != record.owner {
            return Err("The existing projector has another owner.".into());
        }
        if current.label != record.label || current.offset != record.offset {
            // A later edit wins. In particular, never clear a stand after
            // matching it against the projector's old height and title.
            return if confirmed.is_none() {
                Ok(ALREADY.into())
            } else {
                Err("The projector was edited after import. Kept the current projection.".into())
            };
        }
    }
    let found = candidates(host, level, pos, &record)?;
    if existing.is_none() && (found.native.is_some() || matches!(found.bound, Some((_, true)))) {
        return Err(CONFLICT.into());
    }
    let original = if let Some((entity, uuid)) = found.unmarked {
        match confirmed {
            None => {
                let [x, y, z] = pos;
                let action = if found.native.is_some() {
                    "replace the Horizon copy with"
                } else {
                    "adopt"
                };
                return Err(format!(
                    "Verify the original armor stand before you {action} it. /sf storage restore-projector {dimension} {x} {y} {z} {}",
                    crate::pm_profile::uuid_string(uuid)
                ));
            }
            Some(expected) if expected != uuid => return Err(WRONG_UUID.into()),
            _ => Some(entity),
        }
    } else {
        if let Some(uuid) = confirmed
            && found.native.and_then(|e| e.known_uuid(host)) != Some(uuid)
        {
            return Err(WRONG_UUID.into());
        }
        if found.native.is_some() || matches!(found.bound, Some((_, true))) {
            return Ok(ALREADY.into());
        }
        found.bound.map(|(stand, _)| stand)
    };
    let spawned = host.transaction(|host, _| {
        if existing.is_none() && !save(host, pos, Some(&record)) {
            return Err("Slimefun could not write the projector marker.");
        }
        if let Some(entity) = original {
            adopt(host, pos, entity, found.native)?;
            Ok(None)
        } else {
            let mut properties = projection_properties(pos);
            properties.insert("CustomName".into(), colored_lore(&record.label));
            properties.insert("CustomNameVisible".into(), Tag::Byte(1));
            let entity = host
                .summon(
                    &dimension,
                    "minecraft:armor_stand",
                    record.location(pos),
                    properties,
                )
                .and_then(|id| host.entity(id))
                .ok_or("Could not create the missing Paper projection.")?;
            if entity.set_custom_name(host, Some(colored_label(&record.label))) != Ok(true)
                || !entity.set_custom_name_visible(host, true)
            {
                entity.remove(host, RemovalReason::Discarded);
                return Err("Could not initialize the new projection.");
            }
            Ok(Some(entity))
        }
    })?;
    // A join listener can veto a summon only when the root transaction
    // commits. The saved generation is retained for an ordinary retry.
    if let Some(stand) = spawned
        && host.entity(stand.id()) != Some(stand)
    {
        return Err(
            "The projection was rejected on join. Check entity rules and retry restore-network."
                .into(),
        );
    }
    Ok("Restored the Paper Hologram Projector.".into())
}
