// SPDX-License-Identifier: GPL-3.0-only

//! Stage the two player JSON files and the recipe book for an offline world.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use horizon_core::{
    identifier::Identifier,
    nbt::{Compound, Tag},
};
use horizon_items::{husksync_packed::PackedSnapshot, husksync_records::HuskStatistics};
use horizon_world::WORLD_DATA_VERSION;
use serde_json::{Value, json};

const LIMIT: usize = 64 << 20;

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > LIMIT {
        return Err(format!("{} exceeds 64 MiB", path.display()));
    }
    let doc: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if !doc.is_object() {
        return Err(format!("{}: expected a JSON object", path.display()));
    }
    Ok(Some(doc))
}

fn existing(path: &Path) -> Result<Value, String> {
    let Some(doc) = read_json(path)? else {
        return Ok(json!({"DataVersion": WORLD_DATA_VERSION}));
    };
    if doc["DataVersion"].as_i64() != Some(i64::from(WORLD_DATA_VERSION)) {
        return Err(format!(
            "{}: expected DataVersion {WORLD_DATA_VERSION}",
            path.display()
        ));
    }
    Ok(doc)
}

fn resource(root: &Path, kind: &str, id: &Identifier) -> Result<PathBuf, String> {
    if matches!(id.namespace(), "" | "." | "..")
        || id.path().split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err(format!("invalid {kind} path: {id}"));
    }
    Ok(root
        .join("data")
        .join(id.namespace())
        .join(kind)
        .join(format!("{}.json", id.path())))
}

fn recipe_book(tag: &Compound, recipes: &BTreeSet<String>, root: &Path) -> Result<Tag, String> {
    let mut book = match tag.get(&"recipeBook".into()) {
        Some(Tag::Compound(book)) => book.clone(),
        Some(_) => return Err("invalid recipeBook compound".into()),
        None => Compound::new(),
    };
    // Horizon only reads the book if both lists exist. Keep display state and custom settings.
    let mut known = BTreeSet::new();
    for field in ["recipes", "toBeDisplayed"] {
        let Tag::List(entries) = book
            .entry(field.into())
            .or_insert_with(|| Tag::List(vec![]))
        else {
            return Err(format!("invalid recipeBook.{field}"));
        };
        for entry in entries {
            let Tag::String(name) = entry else {
                return Err(format!("invalid recipeBook.{field} entry"));
            };
            let name = name.to_string().map_err(|_| "invalid recipe encoding")?;
            let id = Identifier::parse(&name).map_err(|_| format!("invalid recipe: {name}"))?;
            if field == "recipes" {
                known.insert(id.to_string());
            }
        }
    }
    for name in recipes {
        let id =
            Identifier::parse_namespaced(name).ok_or_else(|| format!("invalid recipe: {name}"))?;
        let path = resource(root, "recipe", &id)?;
        if !path.is_file() {
            return Err(format!("unknown recipe: {name} ({})", path.display()));
        }
        known.insert(name.clone());
    }
    book.insert(
        "recipes".into(),
        Tag::List(
            known
                .iter()
                .map(|s| Tag::String(s.as_str().into()))
                .collect(),
        ),
    );
    Ok(Tag::Compound(book))
}

// The HuskSync Bukkit adapter uses mine_block etc. Older snapshots can store
// the equivalent vanilla names instead. Never silently discard a type, a
// negative count, or a pair of aliases that collapse to the same counter.
fn overlay_stats(mut source: HuskStatistics, doc: &mut Value) -> Result<(), String> {
    let mut expected = source.generic.len();
    for (groups, aliases) in [
        (&mut source.blocks, &[("mined", "mine_block")][..]),
        (
            &mut source.items,
            &[
                ("broken", "break_item"),
                ("crafted", "craft_item"),
                ("dropped", "drop"),
                ("picked_up", "pickup"),
                ("used", "use_item"),
            ][..],
        ),
        (
            &mut source.entities,
            &[("killed", "kill_entity"), ("killed_by", "entity_killed_by")][..],
        ),
    ] {
        for (key, counters) in std::mem::take(groups) {
            let key = key.strip_prefix("minecraft:").unwrap_or(&key);
            let (_, paper) = aliases
                .iter()
                .find(|(native, paper)| key == *native || key == *paper)
                .ok_or_else(|| format!("unknown statistic group: {key}"))?;
            expected += counters.len();
            groups.entry((*paper).into()).or_default().extend(counters);
        }
    }
    let mut converted = BTreeMap::new();
    source.overlay_native(&mut converted, |_, id| {
        Identifier::parse_namespaced(id).is_some()
    });
    if converted.values().map(BTreeMap::len).sum::<usize>() != expected {
        return Err("invalid, negative or conflicting statistic counters".into());
    }
    let stats = doc
        .as_object_mut()
        .unwrap()
        .entry("stats")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("invalid stats object")?;
    for (group, counters) in converted {
        let values = stats
            .entry(group)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("invalid statistic group")?;
        for (key, count) in counters {
            values.insert(key, count.into());
        }
    }
    Ok(())
}

fn obtained(ms: i64) -> Result<String, String> {
    let t = time::OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .map_err(|_| "invalid advancement timestamp")?;
    if !(1..=9999).contains(&t.year()) {
        return Err("invalid advancement year".into());
    }
    Ok(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} +0000",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    ))
}

fn completed(definition: &Value, got: &Value) -> Result<bool, String> {
    let criteria = definition["criteria"]
        .as_object()
        .filter(|m| !m.is_empty())
        .ok_or("missing advancement criteria")?;
    let Some(requirements) = definition.get("requirements") else {
        return Ok(criteria.keys().all(|key| got.get(key).is_some()));
    };
    let groups: Vec<Vec<String>> = serde_json::from_value(requirements.clone())
        .map_err(|e| format!("invalid advancement requirements: {e}"))?;
    if groups.iter().flatten().collect::<BTreeSet<_>>() != criteria.keys().collect() {
        return Err("advancement requirements do not match criteria".into());
    }
    Ok(groups
        .iter()
        .all(|group| group.iter().any(|key| got.get(key).is_some())))
}

pub fn apply(
    tag: &mut Compound,
    snapshot: &PackedSnapshot,
    recipes: &BTreeSet<String>,
    resource_root: &Path,
    world: &Path,
    output: &Path,
    owner: &str,
) -> Result<(), String> {
    let source = snapshot.player_records(LIMIT).map_err(|e| e.to_string())?;
    let book = recipe_book(tag, recipes, resource_root)?;
    let relative = |kind: &str| {
        Path::new("players")
            .join(kind)
            .join(format!("{owner}.json"))
    };
    let stats_path = relative("stats");
    let adv_path = relative("advancements");
    let mut stats = existing(&world.join(&stats_path))?;
    let mut progress = existing(&world.join(&adv_path))?;
    overlay_stats(source.statistics, &mut stats)?;
    for (id, earned) in source.advancements {
        let path = resource(resource_root, "advancement", &id)?;
        let entry = progress
            .as_object_mut()
            .unwrap()
            .entry(id.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| format!("invalid advancement: {id}"))?;
        let got = entry.entry("criteria").or_insert_with(|| json!({}));
        let criteria = got
            .as_object_mut()
            .ok_or_else(|| format!("invalid criteria for {id}"))?;
        for (key, timestamp) in earned {
            criteria.insert(key, obtained(timestamp)?.into());
        }
        // Horizon recomputes completion from criteria. Keep unknown pack
        // advancements intact, including any previously recorded done flag.
        if let Some(definition) = read_json(&path)? {
            let done = completed(&definition, got).map_err(|e| format!("{id}: {e}"))?;
            entry.insert("done".into(), done.into());
        } else {
            entry.entry("done").or_insert(false.into());
        }
    }
    // The caller owns the staging directory. Never overwrite an existing file.
    for (path, doc) in [(stats_path, stats), (adv_path, progress)] {
        let bytes = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err(format!("{} exceeds 64 MiB", path.display()));
        }
        let dest = output.join(path);
        fs::create_dir_all(dest.parent().unwrap())
            .and_then(|_| fs::File::create_new(&dest)?.write_all(&bytes))
            .map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    tag.insert("recipeBook".into(), book);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_items::husksync_packed::{BukkitMinecraftVersion, PackedCompression, PackedLimits};

    const OWNER: &str = "60093724-28b0-4769-a72b-382a9f922d35";

    fn sample() -> PackedSnapshot {
        let data = json!({
            "format_version": 5, "id": OWNER, "pinned": false, "minecraft_version": "26.4.1",
            "platform_type": "bukkit", "server_name": "fixture", "timestamp": "2026-11-23T00:00:00Z",
            "save_cause": "API", "data": {
                "husksync:persistent_data": "{}",
                "husksync:advancements": json!([
                    {"key":"minecraft:story/root", "completed_criteria":{"new": -1}},
                    {"key":"addon:legacy", "completed_criteria":{"x": 0}}
                ]).to_string(),
                "husksync:statistics": json!({
                    "generic":{"play_one_minute": 33}, "blocks":{"mine_block":{"stone":4}},
                    "items":{"used":{"stone_pickaxe":1}}, "entities":{"minecraft:kill_entity":{"zombie":3}}
                }).to_string()
            }
        });
        PackedSnapshot::decode(
            data.to_string().as_bytes(),
            PackedCompression::Json,
            BukkitMinecraftVersion::V26_4_1,
            PackedLimits {
                max_payload_bytes: LIMIT,
                max_json_bytes: LIMIT,
            },
        )
        .unwrap()
    }

    fn file(root: &Path, name: &str, doc: Value) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, doc.to_string()).unwrap();
    }

    #[test]
    fn merges_native_files_without_removing_local_progress_or_recipe_settings() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let output = root.join("stage");
        let stats = format!("players/stats/{OWNER}.json");
        let adv = format!("players/advancements/{OWNER}.json");
        file(
            root,
            &stats,
            json!({"DataVersion":WORLD_DATA_VERSION,"stats":{"minecraft:custom":{
            "minecraft:play_time":1, "minecraft:jump":8}}}),
        );
        file(
            root,
            &adv,
            json!({"DataVersion":WORLD_DATA_VERSION,"minecraft:story/root":{
            "criteria":{"local":"1970-01-01 00:00:00 +0000"},"done":false}}),
        );
        file(
            root,
            "data/minecraft/advancement/story/root.json",
            json!({
            "criteria":{"new":{},"alt":{},"local":{}},"requirements":[["local"],["new","alt"]]}),
        );
        file(root, "data/minecraft/recipe/stick.json", json!({}));
        let mut tag = Compound::from([(
            "recipeBook".into(),
            Tag::compound([
                (
                    "recipes",
                    Tag::List(vec![Tag::String("addon:local".into())]),
                ),
                ("isGuiOpen", Tag::Byte(1)),
            ]),
        )]);
        apply(
            &mut tag,
            &sample(),
            &BTreeSet::from(["minecraft:stick".into()]),
            root,
            root,
            &output,
            OWNER,
        )
        .unwrap();
        let data = existing(&output.join(&stats)).unwrap();
        assert_eq!(
            data["stats"]["minecraft:custom"],
            json!({"minecraft:play_time":33,"minecraft:jump":8})
        );
        assert_eq!(
            data["stats"]["minecraft:used"]["minecraft:stone_pickaxe"],
            1
        );
        assert_eq!(data["stats"]["minecraft:mined"]["minecraft:stone"], 4);
        assert_eq!(data["stats"]["minecraft:killed"]["minecraft:zombie"], 3);
        assert_eq!(
            existing(&root.join(stats)).unwrap()["stats"]["minecraft:custom"]["minecraft:play_time"],
            1
        );
        let data = existing(&output.join(adv)).unwrap();
        assert_eq!(data["minecraft:story/root"]["done"], true);
        assert_eq!(
            data["minecraft:story/root"]["criteria"]["new"],
            "1969-12-31 23:59:59 +0000"
        );
        assert_eq!(
            data["addon:legacy"]["criteria"]["x"],
            "1970-01-01 00:00:00 +0000"
        );
        let book = &tag[&"recipeBook".into()];
        assert_eq!(
            book.get("recipes"),
            Some(&Tag::List(vec![
                Tag::String("addon:local".into()),
                Tag::String("minecraft:stick".into())
            ]))
        );
        assert_eq!(book.get("toBeDisplayed"), Some(&Tag::List(vec![])));
        assert_eq!(book.get("isGuiOpen"), Some(&Tag::Byte(1)));
    }

    #[test]
    fn rejects_unavailable_recipes_and_wrong_version_before_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let output = root.join("stage");
        let mut tag = Compound::new();
        for name in ["minecraft:missing", "minecraft:../recipe/stick", "..:stick"] {
            assert!(
                apply(
                    &mut tag,
                    &sample(),
                    &BTreeSet::from([name.into()]),
                    root,
                    root,
                    &output,
                    OWNER
                )
                .is_err()
            );
        }
        file(
            root,
            &format!("players/advancements/{OWNER}.json"),
            json!({"DataVersion":1}),
        );
        assert!(
            apply(
                &mut tag,
                &sample(),
                &BTreeSet::new(),
                root,
                root,
                &output,
                OWNER
            )
            .unwrap_err()
            .contains("DataVersion")
        );
        assert!(tag.is_empty() && !output.exists());
    }

    #[test]
    fn conflicting_aliases_and_unknown_stat_groups_do_not_disappear() {
        let mut stats = HuskStatistics::default();
        stats.generic.insert("play_time".into(), 1);
        stats.generic.insert("play_one_minute".into(), 2);
        assert!(overlay_stats(stats, &mut json!({})).is_err());
        let mut stats = HuskStatistics::default();
        stats
            .blocks
            .insert("unknown".into(), BTreeMap::from([("stone".into(), 1)]));
        assert!(overlay_stats(stats, &mut json!({})).is_err());
    }
}
