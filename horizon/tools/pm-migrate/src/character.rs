// SPDX-License-Identifier: GPL-3.0-only

//! Full character mode. Inventory, the PM envelope health and player records
//! are handled separately. No destination field changes until validation succeeds.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

use horizon_client_core::{
    nbt_value::{float, string, text},
    potions,
};
use horizon_core::{
    identifier::Identifier,
    nbt::{self, Compound, Limits, NamedTag, Tag},
};
use horizon_items::{
    husksync_effects_and_attributes::HuskAttribute, husksync_packed::PackedSnapshot,
};
use horizon_world::attributes::{Modifier, Operation, Packed, entity::Catalog};

const MAX_HEALTH: &str = "minecraft:max_health";
const OPERATIONS: [&str; 3] = ["add_value", "add_multiplied_base", "add_multiplied_total"];

/// Replace the effect list, overlay attributes by ID (including the entire
/// modifier list), and merge BukkitValues. The Slimefun character fields
/// below follow the snapshot even when a cleared value is absent.
pub fn apply(
    tag: &mut Compound,
    snapshot: &PackedSnapshot,
    resource_root: &Path,
) -> Result<(), String> {
    let vitals = snapshot.startup_vitals().map_err(|e| e.to_string())?;
    let health = vitals.health.health as f32;
    if vitals.health.is_health_scaled {
        return Err("Bukkit health display scaling cannot be represented in player NBT".into());
    }
    if health <= 0.0 || f64::from(health) != vitals.health.health {
        return Err("health must be positive and exactly representable as a player float".into());
    }
    let food = vitals.hunger;
    if !(0..=20).contains(&food.food_level)
        || !(0.0..=food.food_level as f32).contains(&food.saturation)
        || !(0.0..=40.0).contains(&food.exhaustion)
    {
        return Err("invalid player food level, saturation or exhaustion".into());
    }
    let effects = effects(snapshot)?;
    let incoming = snapshot
        .startup_effects_and_attributes()
        .map_err(|e| e.to_string())?;
    let catalog = horizon_world::json_file::read(&resource_root.join("attributes.json"))
        .and_then(|json| Catalog::from_json(&json))
        .map_err(|e| e.to_string())?;
    let attributes = attributes(tag, incoming.attributes, catalog, health)?;
    let bukkit = bukkit_values(tag, snapshot)?;

    // Check the patch with the strict disk codec before changing the player.
    // player::store separately verifies the complete, merged file on read-back.
    let xp = vitals.experience;
    let mut staged = Compound::from([
        ("Health".into(), Tag::Float(health.to_bits())),
        ("foodLevel".into(), Tag::Int(food.food_level)),
        (
            "foodSaturationLevel".into(),
            Tag::Float(food.saturation.to_bits()),
        ),
        (
            "foodExhaustionLevel".into(),
            Tag::Float(food.exhaustion.to_bits()),
        ),
        ("XpLevel".into(), Tag::Int(xp.exp_level)),
        ("XpTotal".into(), Tag::Int(xp.total_experience)),
        ("XpP".into(), Tag::Float(xp.exp_progress.to_bits())),
    ]);
    for (key, list) in [("active_effects", effects), ("attributes", attributes)] {
        if !list.is_empty() {
            staged.insert(key.into(), Tag::List(list));
        }
    }
    retire_local_overrides(tag, &mut staged)?;
    if !bukkit.is_empty() || tag.contains_key(&"BukkitValues".into()) {
        staged.insert("BukkitValues".into(), Tag::Compound(bukkit));
    }
    let root = NamedTag {
        name: Default::default(),
        tag: Tag::Compound(staged),
    };
    let bytes = nbt::write_named_strict(&root, Limits::saved()).map_err(|e| e.to_string())?;
    if nbt::read_named_strict(&bytes, Limits::saved())
        .map_err(|e| e.to_string())?
        .0
        != root
    {
        return Err("character data would change on native NBT read-back".into());
    }
    let Tag::Compound(staged) = root.tag else {
        unreachable!()
    };
    tag.remove(&"active_effects".into());
    tag.extend(staged);
    Ok(())
}

fn effects(snapshot: &PackedSnapshot) -> Result<Vec<Tag>, String> {
    // The startup helper filters ambient entries and clamps amplifiers. The
    // saved-player codec can preserve ambient effects and all unsigned bytes.
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for effect in snapshot.effects().map_err(|e| e.to_string())? {
        let id = effect.effect_type;
        if Identifier::parse_namespaced(&id).is_none()
            || potions::effect(&id).is_none()
            || !seen.insert(id.clone())
        {
            return Err("unknown or duplicate potion effect".into());
        }
        if effect.duration != -1 && effect.duration <= 0 {
            return Err("invalid potion duration".into());
        }
        let level = u8::try_from(effect.amplifier).map_err(|_| "invalid potion amplifier")?;
        entries.push(Tag::compound([
            ("id", string(&id)),
            ("amplifier", Tag::Byte(level as i8)),
            ("duration", Tag::Int(effect.duration)),
            ("ambient", Tag::Byte(i8::from(effect.is_ambient))),
            ("show_particles", Tag::Byte(i8::from(effect.show_particles))),
            ("show_icon", Tag::Byte(i8::from(effect.has_icon))),
        ]));
    }
    Ok(entries)
}

const PREFERENCES: [&str; 3] = [
    "slimefun:language",
    "slimefun:research_fireworks",
    "slimefun:research_learning_animation",
];
const RADIATION: &str = "slimefun:radiation";

// Paper stores these in BukkitValues. The Horizon plugin consults local
// selections and the saved exposure *before* falling back to those values.
// Only retire overrides for the four fields owned by the incoming character.
// Keep this in the validated patch, so an error cannot change the base.
fn retire_local_overrides(base: &Compound, staged: &mut Compound) -> Result<(), String> {
    for (root, namespace, fields) in [
        ("NeoForgeData", "PlayerPersisted", PREFERENCES.as_slice()),
        ("horizon:attachments", "slimefun", &["radiation"][..]),
    ] {
        let Some(old) = base.get(&root.into()) else {
            continue;
        };
        let Tag::Compound(mut updated) = nbt::clone_tag(old) else {
            return Err(format!("invalid destination {root}"));
        };
        let Some(nested) = updated.get_mut(&namespace.into()) else {
            continue;
        };
        let Tag::Compound(local) = nested else {
            return Err(format!("invalid destination {root}.{namespace}"));
        };
        let original_len = local.len();
        for field in fields {
            local.remove(&(*field).into());
        }
        if local.len() != original_len {
            staged.insert(root.into(), Tag::Compound(updated));
        }
    }
    Ok(())
}

fn check_slimefun_values(values: &Compound) -> Result<(), String> {
    if let Some(v) = values.get(&PREFERENCES[0].into())
        && !matches!(v, Tag::String(_))
    {
        return Err("invalid Slimefun language in BukkitValues".into());
    }
    for key in &PREFERENCES[1..] {
        if let Some(value) = values.get(&(*key).into())
            && !matches!(value, Tag::Byte(0 | 1))
        {
            return Err(format!("invalid {key} in BukkitValues"));
        }
    }
    if let Some(raw) = values.get(&RADIATION.into()) {
        let valid = text(Some(raw)).is_some_and(|s| {
            s.split_once(';').is_some_and(|(level, stamp)| {
                level.parse::<u8>().is_ok_and(|n| n <= 100) && stamp.parse::<i64>().is_ok()
            })
        });
        if !valid {
            return Err("invalid slimefun:radiation in BukkitValues".into());
        }
    }
    Ok(())
}

fn bukkit_values(tag: &Compound, snapshot: &PackedSnapshot) -> Result<Compound, String> {
    let raw = snapshot
        .data()
        .get("husksync:persistent_data")
        .ok_or("missing husksync:persistent_data")?;
    let (Tag::Compound(mut values), used) =
        nbt::parse_snbt(raw).map_err(|_| "invalid BukkitValues SNBT")?
    else {
        return Err("BukkitValues must be a compound".into());
    };
    if !raw[used..].chars().all(|c| nbt::snbt_whitespace(c as u32)) {
        return Err("trailing BukkitValues data".into());
    }
    // The native SNBT parser accepts duplicate keys (last value wins). Every
    // unquoted colon in a valid SNBT document must still have a matching field.
    let mut quote = None;
    let mut keys = 0;
    let mut bytes = raw.bytes();
    while let Some(byte) = bytes.next() {
        match (quote, byte) {
            (None, b':') => keys += 1,
            (None, b'\'' | b'"') => quote = Some(byte),
            (Some(_), b'\\') => {
                bytes.next();
            }
            (Some(q), b) if b == q => quote = None,
            _ => {}
        }
    }
    fn nested_keys(tag: &Tag) -> usize {
        match tag {
            Tag::Compound(map) => map.len() + map.values().map(nested_keys).sum::<usize>(),
            Tag::List(items) => items.iter().map(nested_keys).sum(),
            _ => 0,
        }
    }
    if keys != values.len() + values.values().map(nested_keys).sum::<usize>() {
        return Err("duplicate BukkitValues key".into());
    }
    check_slimefun_values(&values)?;
    if let Some(existing) = tag.get(&"BukkitValues".into()) {
        let Tag::Compound(existing) = existing else {
            return Err("invalid destination BukkitValues".into());
        };
        for (key, value) in existing {
            // Absence in a full snapshot restores the Paper default. It must
            // not resurrect a cleared language or exposure from the base.
            if PREFERENCES
                .iter()
                .chain([&RADIATION])
                .any(|name| key == &(*name).into())
            {
                continue;
            }
            values
                .entry(key.clone())
                .or_insert_with(|| nbt::clone_tag(value));
        }
    }
    Ok(values)
}

fn attributes(
    tag: &Compound,
    incoming: Vec<HuskAttribute>,
    catalog: Catalog,
    health: f32,
) -> Result<Vec<Tag>, String> {
    let mut entries = BTreeMap::new();
    if let Some(old) = tag.get(&"attributes".into()) {
        let Tag::List(old) = old else {
            return Err("invalid destination attributes".into());
        };
        for entry in old {
            let id = text(entry.get("id")).ok_or("missing destination attribute ID")?;
            if entries.insert(id, nbt::clone_tag(entry)).is_some() {
                return Err("duplicate destination attribute".into());
            }
        }
    }
    let catalog = Arc::new(catalog);
    let mut player = catalog
        .create("minecraft:player")
        .ok_or("missing player attribute catalog")?;
    let max = catalog
        .id(MAX_HEALTH)
        .ok_or("missing max_health attribute")?;
    for attr in incoming {
        let name = attr.name;
        let id = catalog
            .id(&name)
            .filter(|&id| player.has(id))
            .ok_or("unknown player attribute")?;
        if catalog.attribute(id).definition.sanitize(attr.base_value) != attr.base_value {
            return Err(format!("Horizon would clamp the base of {name}"));
        }
        let entry = entries
            .entry(name.clone())
            .or_insert_with(|| Tag::compound([("id", string(&name))]));
        let Tag::Compound(entry) = entry else {
            return Err("invalid destination attribute".into());
        };
        entry.insert("base".into(), Tag::Double(attr.base_value.to_bits()));
        entry.remove(&"modifiers".into());
        let mut modifiers = Vec::new();
        for modifier in attr.modifiers {
            if modifier.equipment_slot != 0
                || !modifier.equipment_slot_group.eq_ignore_ascii_case("any")
                || modifier.uuid.is_some()
            {
                return Err(format!(
                    "cannot preserve equipment slot or legacy UUID on {name} modifier"
                ));
            }
            let op = modifier
                .native_operation()
                .ok_or("unknown attribute operation")?;
            modifiers.push(Tag::compound([
                ("id", string(&modifier.name)),
                ("amount", Tag::Double(modifier.amount.to_bits())),
                ("operation", string(OPERATIONS[op as usize])),
            ]));
        }
        if !modifiers.is_empty() {
            entry.insert("modifiers".into(), Tag::List(modifiers));
        }
    }
    // The loader applies permanent max_health modifiers before reading Health.
    // This also covers a destination-only max_health left intact by the overlay.
    if let Some(entry) = entries.get(MAX_HEALTH) {
        let packed = saved_max_health(entry)?;
        if catalog.attribute(max).definition.sanitize(packed.base) != packed.base {
            return Err("Horizon would clamp destination max_health".into());
        }
        player
            .edit(max, |instance, observer| instance.apply(&packed, observer))
            .ok_or("max_health missing on player")?
            .map_err(|e| e.to_string())?;
    }
    let limit = player.value(max).map_err(|_| "invalid max_health")? as f32;
    if !limit.is_finite() || health > limit {
        return Err("health exceeds the player's effective max_health".into());
    }
    Ok(entries.into_values().collect())
}

fn saved_max_health(entry: &Tag) -> Result<Packed, String> {
    let numeric = |field| {
        float(field)
            .filter(|v| v.is_finite())
            .ok_or("invalid max_health value")
    };
    let mut packed = Packed {
        base: numeric(entry.get("base"))?,
        modifiers: vec![],
    };
    if let Some(modifiers) = entry.get("modifiers") {
        let Tag::List(modifiers) = modifiers else {
            return Err("invalid max_health modifiers".into());
        };
        let mut ids = BTreeSet::new();
        for modifier in modifiers {
            let id = text(modifier.get("id")).ok_or("missing max_health modifier ID")?;
            let operation =
                text(modifier.get("operation")).ok_or("missing max_health operation")?;
            let index = OPERATIONS
                .iter()
                .position(|&op| op == operation)
                .ok_or("invalid max_health operation")?;
            let amount = numeric(modifier.get("amount"))?;
            let value =
                Modifier::new(&id, amount, Operation::ALL[index]).map_err(|e| e.to_string())?;
            if !ids.insert(value.id().to_owned()) {
                return Err("duplicate max_health modifier".into());
            }
            packed.modifiers.push(value);
        }
    }
    Ok(packed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_core::version::DATA_VERSION;
    use horizon_items::husksync_packed::{BukkitMinecraftVersion, PackedCompression, PackedLimits};
    use serde_json::{Value, json};

    fn resources() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let bits = |n: f64| format!("{:016x}", n.to_bits());
        let catalog = json!({
            "data_version": DATA_VERSION,
            "attributes": [{"id":MAX_HEALTH, "default":bits(20.0),
                "min":bits(1.0), "max":bits(1024.0), "syncable":true}],
            "entities":{"minecraft:player":{"minecraft:max_health":bits(20.0)}}
        });
        std::fs::write(dir.path().join("attributes.json"), catalog.to_string()).unwrap();
        dir
    }

    fn fields() -> Value {
        json!({
            "health":{"health":16.5,"health_scale":20.0,"is_health_scaled":false},
            "hunger":{"food_level":19,"saturation":2.5,"exhaustion":0.5},
            "experience":{"total_experience":77,"exp_level":5,"exp_progress":0.125},
            "potion_effects":[{"type":"minecraft:speed","amplifier":255,"duration":-1,
                "is_ambient":true,"show_particles":false,"has_icon":true}],
            "attributes":{"attributes":[{"name":MAX_HEALTH,"baseValue":20.0,"modifiers":[]}]}
        })
    }

    fn snapshot(fields: Value) -> PackedSnapshot {
        let mut doc: Value = serde_json::from_str(include_str!(concat!(
            env!("HORIZON_SOURCE"),
            "/crates/horizon-items/tests/fixtures/husksync/husk-records-26.2.json"
        )))
        .unwrap();
        for (key, value) in fields.as_object().unwrap() {
            doc["data"][format!("husksync:{key}")] = Value::String(
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            );
        }
        PackedSnapshot::decode(
            doc.to_string().as_bytes(),
            PackedCompression::Json,
            BukkitMinecraftVersion::V26_4_1,
            PackedLimits {
                max_payload_bytes: 1 << 20,
                max_json_bytes: 1 << 20,
            },
        )
        .unwrap()
    }

    fn destination() -> Compound {
        let Tag::Compound(tag) = nbt::parse_snbt(
            r#"{
            UUID:[I;1,2,3,4], XpSeed:17, Health:10.0f,
            active_effects:[{id:"minecraft:strength",duration:80}],
            attributes:[{id:"minecraft:max_health",base:20.0d,keep:1b,
                modifiers:[{id:"old:penalty",amount:-6.0d,operation:"add_value"}]},
                {id:"other:local",base:99.0d}],
            BukkitValues:{"local:untouched":42,"fixture:long":0}
        }"#,
        )
        .unwrap()
        .0
        else {
            unreachable!()
        };
        tag
    }

    #[test]
    fn overlay_preserves_local_data_and_replaces_stale_modifiers() {
        let mut tag = destination();
        apply(&mut tag, &snapshot(fields()), resources().path()).unwrap();
        let root = Tag::Compound(tag);
        assert_eq!(root.get("UUID"), Some(&Tag::IntArray(vec![1, 2, 3, 4])));
        assert_eq!(root.get("Health"), Some(&Tag::Float(16.5f32.to_bits())));
        assert_eq!(root.get("foodLevel"), Some(&Tag::Int(19)));
        assert_eq!(
            root.get("foodSaturationLevel"),
            Some(&Tag::Float(2.5f32.to_bits()))
        );
        assert_eq!(
            root.get("foodExhaustionLevel"),
            Some(&Tag::Float(0.5f32.to_bits()))
        );
        assert_eq!(root.get("XpLevel"), Some(&Tag::Int(5)));
        assert_eq!(root.get("XpTotal"), Some(&Tag::Int(77)));
        assert_eq!(root.get("XpP"), Some(&Tag::Float(0.125f32.to_bits())));
        assert_eq!(root.get("XpSeed"), Some(&Tag::Int(17)));
        let Some(Tag::List(attrs)) = root.get("attributes") else {
            panic!()
        };
        assert_eq!(attrs[0].get("keep"), Some(&Tag::Byte(1)));
        assert_eq!(attrs[0].get("modifiers"), None);
        assert_eq!(attrs[1].get("id"), Some(&string("other:local")));
        let Some(Tag::List(effects)) = root.get("active_effects") else {
            panic!()
        };
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].get("ambient"), Some(&Tag::Byte(1)));
        assert_eq!(effects[0].get("amplifier"), Some(&Tag::Byte(-1)));
        assert_eq!(effects[0].get("show_particles"), Some(&Tag::Byte(0)));
        let pdc = root.get("BukkitValues").unwrap();
        assert_eq!(pdc.get("local:untouched"), Some(&Tag::Int(42)));
        assert_eq!(pdc.get("fixture:long"), Some(&Tag::Long(987654321123)));
        assert_eq!(
            pdc.get("slimefun:archive").unwrap().get("bytes"),
            Some(&Tag::ByteArray(vec![1, 254]))
        );
    }

    #[test]
    fn health_checks_permanent_modifiers_and_existing_player_maximum() {
        let dir = resources();
        let mut values = fields();
        values["potion_effects"] = json!([]);
        values["attributes"]["attributes"] = json!([]);
        let mut tag = destination();
        assert!(apply(&mut tag, &snapshot(values.clone()), dir.path()).is_err());
        assert_eq!(tag, destination());
        values["attributes"]["attributes"] = json!([{
            "name":MAX_HEALTH, "baseValue":20.0, "modifiers":[
                {"name":"demo:add","operation":0,"amount":4.0},
                {"name":"demo:base","operation":1,"amount":0.25},
                {"name":"demo:total","operation":2,"amount":0.5}]
        }]);
        values["health"]["health"] = json!(45.0);
        apply(&mut tag, &snapshot(values.clone()), dir.path()).unwrap();
        assert!(!tag.contains_key(&"active_effects".into()));
        values["health"]["health"] = json!(45.5);
        assert!(apply(&mut tag, &snapshot(values), dir.path()).is_err());
    }

    #[test]
    fn refuses_lossy_values_without_partial_updates() {
        let dir = resources();
        for (pointer, bad) in [
            ("/health/health", json!(0.0)),
            ("/health/health", json!(15.123456789)),
            ("/health/is_health_scaled", json!(true)),
            ("/hunger/food_level", json!(21)),
            ("/hunger/saturation", json!(20.0)),
            ("/hunger/exhaustion", json!(-1.0)),
            ("/experience/exp_progress", json!(1.1)),
            ("/experience/exp_level", json!(-1)),
            ("/potion_effects/0/type", json!("missing:unknown")),
            ("/potion_effects/0/amplifier", json!(256)),
            ("/potion_effects/0/duration", json!(-2)),
            ("/attributes/attributes/0/baseValue", json!(1025.0)),
            ("/attributes/attributes/0/name", json!("missing:unknown")),
            (
                "/attributes/attributes/0/modifiers",
                json!([{
                    "name":"demo:item","amount":1.0,"operation":0,"equipment_slot_group":"head"
                }]),
            ),
        ] {
            let mut input = fields();
            *input.pointer_mut(pointer).unwrap() = bad;
            let mut tag = destination();
            assert!(
                apply(&mut tag, &snapshot(input), dir.path()).is_err(),
                "{pointer}"
            );
            assert_eq!(tag, destination());
        }
        for bad in ["{} trailing", r#"{"plugin:data":[{key:1,key:2}]}"#] {
            let mut input = fields();
            input["persistent_data"] = json!(bad);
            let mut tag = destination();
            assert!(apply(&mut tag, &snapshot(input), dir.path()).is_err());
            assert_eq!(tag, destination());
        }
    }

    fn with_slimefun_state() -> Compound {
        let mut tag = destination();
        tag.insert(
            "NeoForgeData".into(),
            Tag::compound([
                (
                    "PlayerPersisted",
                    Tag::compound([
                        ("slimefun:language", Tag::String("en".into())),
                        ("slimefun:research_fireworks", Tag::Byte(1)),
                        ("slimefun:research_learning_animation", Tag::Byte(0)),
                        ("slimefun:sync_guide_issued", Tag::Byte(1)),
                        ("other:local", Tag::Int(8)),
                    ]),
                ),
                ("other", Tag::Int(27)),
            ]),
        );
        tag.insert(
            "horizon:attachments".into(),
            Tag::compound([
                (
                    "slimefun",
                    Tag::compound([
                        (
                            "radiation",
                            Tag::compound([
                                ("copy_on_death", Tag::Byte(1)),
                                ("value", Tag::compound([("level", Tag::Byte(81))])),
                            ]),
                        ),
                        ("other", Tag::Int(19)),
                    ]),
                ),
                ("custom", Tag::Int(28)),
            ]),
        );
        let Some(Tag::Compound(old)) = tag.get_mut(&"BukkitValues".into()) else {
            unreachable!()
        };
        old.insert("slimefun:radiation".into(), Tag::String("81;0".into()));
        old.insert("slimefun:language".into(), Tag::String("en".into()));
        old.insert("slimefun:research_fireworks".into(), Tag::Byte(0));
        old.insert("slimefun:research_learning_animation".into(), Tag::Byte(0));
        old.insert("slimefun:other".into(), Tag::Byte(1));
        tag
    }

    #[test]
    fn full_snapshot_supersedes_local_guide_preferences_and_exposure() {
        let mut values = fields();
        values["persistent_data"] = json!(
            r#"{"slimefun:language":"zh-CN","slimefun:research_fireworks":0b,"slimefun:research_learning_animation":1b,"slimefun:radiation":"13;0"}"#
        );
        let mut tag = with_slimefun_state();
        let data = snapshot(values);
        apply(&mut tag, &data, resources().path()).unwrap();
        let first = tag.clone();
        apply(&mut tag, &data, resources().path()).unwrap();
        assert_eq!(tag, first);
        let root = Tag::Compound(tag);
        let neo = root.get("NeoForgeData").unwrap();
        let player = neo.get("PlayerPersisted").unwrap();
        for field in [
            "slimefun:language",
            "slimefun:research_fireworks",
            "slimefun:research_learning_animation",
        ] {
            assert!(player.get(field).is_none(), "local override hides {field}");
        }
        let attachments = root.get("horizon:attachments").unwrap();
        let sf = attachments.get("slimefun").unwrap();
        assert!(sf.get("radiation").is_none());
        let pdc = root.get("BukkitValues").unwrap();
        assert_eq!(
            pdc.get("slimefun:language"),
            Some(&Tag::String("zh-CN".into()))
        );
        assert_eq!(pdc.get("slimefun:research_fireworks"), Some(&Tag::Byte(0)));
        assert_eq!(
            pdc.get("slimefun:research_learning_animation"),
            Some(&Tag::Byte(1))
        );
        assert_eq!(
            pdc.get("slimefun:radiation"),
            Some(&Tag::String("13;0".into()))
        );
        assert_eq!(neo.get("other"), Some(&Tag::Int(27)));
        assert_eq!(
            player.get("slimefun:sync_guide_issued"),
            Some(&Tag::Byte(1))
        );
        assert_eq!(player.get("other:local"), Some(&Tag::Int(8)));
        assert_eq!(sf.get("other"), Some(&Tag::Int(19)));
        assert_eq!(attachments.get("custom"), Some(&Tag::Int(28)));
        assert_eq!(pdc.get("slimefun:other"), Some(&Tag::Byte(1)));
    }

    #[test]
    fn absent_paper_selections_do_not_restore_an_old_language_or_radiation() {
        let mut values = fields();
        values["persistent_data"] = json!("{}");
        let mut tag = with_slimefun_state();
        apply(&mut tag, &snapshot(values), resources().path()).unwrap();
        let root = Tag::Compound(tag);
        let pdc = root.get("BukkitValues").unwrap();
        for key in [
            "slimefun:language",
            "slimefun:research_fireworks",
            "slimefun:research_learning_animation",
            "slimefun:radiation",
        ] {
            assert!(pdc.get(key).is_none(), "restored stale Paper value {key}");
        }
        assert_eq!(pdc.get("local:untouched"), Some(&Tag::Int(42)));
        assert!(
            root.get("NeoForgeData")
                .unwrap()
                .get("PlayerPersisted")
                .unwrap()
                .get("slimefun:language")
                .is_none()
        );
        assert!(
            root.get("horizon:attachments")
                .unwrap()
                .get("slimefun")
                .unwrap()
                .get("radiation")
                .is_none()
        );
    }

    #[test]
    fn damaged_preferences_or_attachment_namespaces_do_not_partially_change_the_character() {
        for bad in [
            r#"{"slimefun:language":8}"#,
            r#"{"slimefun:radiation":"121;0"}"#,
            r#"{"slimefun:radiation":"0;broken"}"#,
            r#"{"slimefun:research_fireworks":1}"#,
            r#"{"slimefun:research_learning_animation":4b}"#,
        ] {
            let mut values = fields();
            values["persistent_data"] = json!(bad);
            let mut tag = with_slimefun_state();
            let original = tag.clone();
            assert!(
                apply(&mut tag, &snapshot(values), resources().path()).is_err(),
                "{bad}"
            );
            assert_eq!(tag, original);
        }
        for (key, broken) in [
            ("horizon:attachments", Tag::Int(0)),
            (
                "horizon:attachments",
                Tag::compound([("slimefun", Tag::Byte(0))]),
            ),
            (
                "NeoForgeData",
                Tag::compound([("PlayerPersisted", Tag::Int(1))]),
            ),
        ] {
            let mut tag = with_slimefun_state();
            tag.insert(key.into(), broken);
            let original = tag.clone();
            assert!(apply(&mut tag, &snapshot(fields()), resources().path()).is_err());
            assert_eq!(tag, original);
        }
    }
}
