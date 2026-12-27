// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use horizon_core::nbt::{NamedTag, Tag};
use std::fmt::Write;

const OWNER: &str = "8c0e7dd0-005e-48a5-9d49-28afb237bc91";
const SFP: &[u8] = include_bytes!(concat!(
    env!("SLIMEFUN_TOOLS"),
    "/paper-storage-export/fixtures/paper-26.2-profile.sfp1"
));
macro_rules! sample {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("HORIZON_SOURCE"),
            "/crates/horizon-items/tests/fixtures/husksync/",
            $name
        ))
    };
}
const JSON: &[u8] = sample!("husk-26.2.json");
const SNAPPY: &[u8] = sample!("husk-26.2.snappy");

fn tsv(husk: &[u8]) -> String {
    with_profile(husk, SFP)
}
fn with_profile(husk: &[u8], profile: &[u8]) -> String {
    let mut blob = b"PMS\x02".to_vec();
    blob.extend(16.0f64.to_be_bytes());
    blob.extend(b"\0\0\0\x01\0\x0fminecraft:stick\0\0\0\x02");
    blob.extend(b"\0\x05other\0\0\0\x01\x05\0\x08slimefun");
    blob.extend((profile.len() as u32).to_be_bytes());
    blob.extend(profile);
    blob.extend((husk.len() as u32).to_be_bytes());
    blob.extend(husk);
    blob.extend(Sha256::digest(&blob));
    let mut line = format!("{OWNER}\t17\t");
    for byte in blob {
        write!(line, "{byte:02X}").unwrap();
    }
    line.push('\n');
    line
}

fn full() -> Value {
    let mut doc: Value = serde_json::from_slice(JSON).unwrap();
    let records: Value = serde_json::from_slice(sample!("husk-records-26.2.json")).unwrap();
    for (k, v) in records["data"].as_object().unwrap() {
        doc["data"][k] = v.clone();
    }
    for (key, val) in [
        (
            "health",
            json!({"health":15.5,"health_scale":20.0,"is_health_scaled":false}),
        ),
        (
            "hunger",
            json!({"food_level":17,"saturation":3.5,"exhaustion":0.25}),
        ),
        (
            "experience",
            json!({"total_experience":42,"exp_level":4,"exp_progress":0.25}),
        ),
        (
            "potion_effects",
            json!([{"type":"minecraft:speed","amplifier":1,"duration":50,"is_ambient":true,"show_particles":false,"has_icon":true}]),
        ),
        (
            "attributes",
            json!({"attributes":[{"name":"minecraft:max_health","baseValue":20.0,"modifiers":[]}]}),
        ),
    ] {
        doc["data"][format!("husksync:{key}")] = Value::String(val.to_string());
    }
    doc
}

fn base() -> NamedTag {
    let uuid = u128::from_str_radix(&OWNER.replace('-', ""), 16).unwrap();
    NamedTag {
        name: Default::default(),
        tag: Tag::compound([
            (
                "UUID",
                Tag::IntArray([96, 64, 32, 0].map(|n: u32| (uuid >> n) as i32).to_vec()),
            ),
            ("DataVersion", Tag::Int(5141)),
            ("XpLevel", Tag::Int(99)),
            ("Dimension", Tag::String("minecraft:the_end".into())),
            (
                "equipment",
                Tag::compound([
                    ("chest", Tag::Compound(Default::default())),
                    ("body", Tag::compound([("test", Tag::Int(1))])),
                ]),
            ),
            ("Inventory", Tag::List(vec![])),
            ("EnderItems", Tag::List(vec![])),
        ]),
    }
}

#[test]
fn strict_player_identity_version_and_compression() {
    let mut tag = base();
    assert!(player::check(&mut tag, OWNER).is_ok());
    assert!(player::check(&mut tag, "8c0e7dd0-005e-48a5-9d49-28afb237bc90").is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("player.dat");
    player::store(&path, &tag).unwrap();
    let mut raw = fs::read(&path).unwrap();
    raw.push(0);
    fs::write(&path, raw).unwrap();
    assert!(player::load(&path).is_err());
    for (key, value) in [
        ("DataVersion", Tag::Int(4903)),
        ("horizon:retained_cursor", Tag::Byte(1)),
        ("horizon:retained_inputs", Tag::List(vec![])),
    ] {
        let mut tag = base();
        if let Tag::Compound(map) = &mut tag.tag {
            map.insert(key.into(), value);
        }
        assert!(player::check(&mut tag, OWNER).is_err());
    }
}

#[test]
fn prior_transfers_cannot_shadow_new_plugin_data() {
    for (key, value) in [
        (
            "HorizonTransferProfiles",
            Tag::compound([("slimefun:profile", Tag::Int(1))]),
        ),
        (
            "NeoForgeData",
            Tag::compound([(
                "PlayerPersisted",
                Tag::compound([("slimefun:sync_profile_replaced", Tag::Byte(1))]),
            )]),
        ),
    ] {
        let mut original = base();
        player::check(&mut original, OWNER)
            .unwrap()
            .insert(key.into(), value);
        let mut data = original.clone();
        assert!(player::check(&mut data, OWNER).is_err());
        assert_eq!(data, original);
    }
}

#[test]
fn player_overlay_never_replays_pending_repairs_or_overrides_a_research_reset() {
    for field in [
        "slimefun:sync_research_projection",
        "slimefun:local_research_projection",
        "slimefun:pending_anvil_repairs",
        "slimefun:pending_research",
        "slimefun:skip_legacy_research_import",
    ] {
        let mut original = base();
        let value = if field == "slimefun:skip_legacy_research_import" {
            Tag::Byte(1)
        } else {
            Tag::compound([("job", Tag::Int(42))])
        };
        player::check(&mut original, OWNER).unwrap().insert(
            "NeoForgeData".into(),
            Tag::compound([("PlayerPersisted", Tag::compound([(field, value)]))]),
        );
        let mut data = original.clone();
        let error = player::check(&mut data, OWNER).unwrap_err().to_string();
        assert!(error.contains(field), "{error}");
        assert_eq!(data, original);
    }
    // Prior guide issuance is compatible with merging a fresh profile.
    let mut data = base();
    let guide = Tag::compound([(
        "PlayerPersisted",
        Tag::compound([
            ("slimefun:sync_guide_issued", Tag::Byte(1)),
            ("other:state", Tag::Int(8)),
        ]),
    )]);
    player::check(&mut data, OWNER)
        .unwrap()
        .insert("NeoForgeData".into(), guide.clone());
    assert_eq!(
        player::check(&mut data, OWNER)
            .unwrap()
            .get(&"NeoForgeData".into()),
        Some(&guide)
    );
}

#[test]
fn refuse_even_an_empty_existing_directory() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out");
    let stage = dir.path().join("src");
    fs::create_dir(&output).unwrap();
    fs::create_dir(&stage).unwrap();
    assert!(publish(&stage, &output).is_err());
    assert!(stage.is_dir());
}

fn check_contents(tag: &Tag) {
    assert_eq!(
        tag.get("Dimension"),
        Some(&Tag::String("minecraft:the_end".into()))
    );
    assert_eq!(tag.get("SelectedItemSlot"), Some(&Tag::Int(4)));
    let Some(Tag::List(inv)) = tag.get("Inventory") else {
        panic!()
    };
    assert_eq!(inv.len(), 2);
    let Some(Tag::List(ender)) = tag.get("EnderItems") else {
        panic!()
    };
    assert_eq!(ender.len(), 1);
    for (v, slot, name, n) in [
        (&inv[0], 4, "minecraft:diamond", 3),
        (&inv[1], 32, "minecraft:torch", 17),
        (&ender[0], 26, "minecraft:gold_ingot", 11),
    ] {
        assert_eq!(v.get("Slot"), Some(&Tag::Byte(slot)));
        assert_eq!(v.get("id"), Some(&Tag::String(name.into())));
        assert_eq!(v.get("count"), Some(&Tag::Int(n)));
    }
    let mut value = &inv[0];
    for key in [
        "components",
        "minecraft:custom_data",
        "PublicBukkitValues",
        "oracle:original",
    ] {
        value = value.get(key).unwrap();
    }
    assert_eq!(value, &Tag::String("保留".into()));
    let equipment = tag.get("equipment").unwrap();
    assert!(equipment.get("chest").is_none());
    assert!(equipment.get("legs").is_none());
    assert_eq!(
        equipment.get("body").unwrap().get("test"),
        Some(&Tag::Int(1))
    );
    for (slot, id) in [
        ("feet", "minecraft:iron_boots"),
        ("head", "minecraft:iron_helmet"),
        ("offhand", "minecraft:shield"),
    ] {
        assert_eq!(
            equipment.get(slot).unwrap().get("id"),
            Some(&Tag::String(id.into()))
        );
    }
}

#[test]
#[ignore = "requires HORIZON_TEST_RESOURCES for 26.4.1"]
fn paper_to_horizon_json_snappy_full_and_rollback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let world = dir.path().join("base");
    let file = format!("players/data/{OWNER}.dat");
    fs::create_dir_all(world.join("players/data"))?;
    player::store(&world.join(&file), &base())?;
    player::store(&world.join("level.dat"), &level())?;
    let original = fs::read(world.join(&file))?;
    let t = dir.path().join("rows.tsv");
    let resources = PathBuf::from(env::var_os("HORIZON_TEST_RESOURCES").unwrap());
    let mut import = Import::new(&world, &resources, Codec::Json, false)?;
    let mut expected = None;
    for (name, codec, bytes) in [
        ("json", Codec::Json, JSON),
        ("snappy", Codec::Snappy, SNAPPY),
    ] {
        import.codec = codec;
        let output = dir.path().join(name);
        fs::write(&t, tsv(bytes))?;
        assert_eq!(import.run(&t, &output)?, 1);
        assert!(import.run(&t, &output).is_err());
        let (player, _) = player::load(&output.join("world").join(&file))?;
        check_contents(&player.tag);
        assert_eq!(player.tag.get("XpLevel"), Some(&Tag::Int(99)));
        if let Some(previous) = expected {
            assert_eq!(player, previous);
        }
        expected = Some(player);
        assert_eq!(
            fs::read(
                output
                    .join("world")
                    .join(PROFILE)
                    .join(format!("{}.sfp1", OWNER.replace('-', "")))
            )?,
            SFP
        );
    }
    import.codec = Codec::Json;
    let failure = dir.path().join("failure");
    fs::write(&t, tsv(JSON))?;
    let compact = OWNER.replace('-', "");
    for relative in [
        format!("storage-import/backpacks/{compact}.toml"),
        format!("research-import/{compact}.txt"),
        format!("pm-sync-import/{compact}.sfp1"),
    ] {
        let path = world.join("horizon-mod-data/slimefun").join(relative);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, [])?;
        assert!(
            import
                .run(&t, &failure)
                .unwrap_err()
                .to_string()
                .contains("conflicts")
        );
        assert!(!failure.exists());
        fs::remove_file(path)?;
    }
    // Both checksums are valid, but the item inside backpack 14 is no longer a gzip stream.
    let mut broken = SFP[..SFP.len() - 32].to_vec();
    let gzip = broken
        .windows(3)
        .position(|bytes| bytes == [31, 139, 8])
        .unwrap();
    broken[gzip] = 0;
    broken.extend(Sha256::digest(&broken));
    fs::write(&t, with_profile(JSON, &broken))?;
    assert!(
        import
            .run(&t, &failure)
            .unwrap_err()
            .to_string()
            .contains("backpack 14, slot 7")
    );
    assert!(!failure.exists());
    for bad in [
        String::new(),
        tsv(JSON).repeat(2),
        tsv(JSON) + "invalid\n",
        tsv(SNAPPY),
        tsv(&JSON[..24]),
    ] {
        fs::write(&t, bad)?;
        assert!(import.run(&t, &failure).is_err());
        assert!(!failure.exists());
    }
    import.full = true;
    fs::write(&t, tsv(JSON))?;
    assert!(import.run(&t, &failure).is_err());
    fs::write(&t, tsv(&serde_json::to_vec(&full())?))?;
    assert!(import.run(&t, &world.join("inside")).is_err());
    let out = dir.path().join("full");
    assert_eq!(import.run(&t, &out)?, 1);
    let migrated = out.join("world");
    let tag = player::load(&migrated.join(file.as_str()))?.0.tag;
    check_contents(&tag);
    assert_eq!(tag.get("XpLevel"), Some(&Tag::Int(4)));
    assert_eq!(tag.get("Health"), Some(&Tag::Float(15.5f32.to_bits())));
    assert_eq!(tag.get("foodLevel"), Some(&Tag::Int(17)));
    assert_eq!(
        tag.get("BukkitValues").unwrap().get("fixture:long"),
        Some(&Tag::Long(987654321123))
    );
    assert_eq!(
        tag.get("recipeBook").unwrap().get("recipes"),
        Some(&Tag::List(vec![Tag::String("minecraft:stick".into())]))
    );
    let stats: Value = serde_json::from_slice(&fs::read(
        migrated.join(format!("players/stats/{OWNER}.json")),
    )?)?;
    assert_eq!(stats["stats"]["minecraft:custom"]["minecraft:jump"], 32);
    let adv: Value = serde_json::from_slice(&fs::read(
        migrated.join(format!("players/advancements/{OWNER}.json")),
    )?)?;
    assert_eq!(adv["minecraft:story/mine_stone"]["done"], true);
    let report: Value = serde_json::from_slice(&fs::read(out.join("migration.json"))?)?;
    assert_eq!(
        report["players"][0]["other_pm_sections_not_applied"],
        json!(["other"])
    );
    assert_eq!(report["players"][0]["backpack_occupied"], 1);
    assert_eq!(report["players"][0]["husk_fields_not_applied"], json!([]));
    assert_eq!(fs::read(world.join(file))?, original);
    for entry in fs::read_dir(dir.path())? {
        assert!(
            !entry?
                .file_name()
                .to_string_lossy()
                .starts_with(".pm-stage-")
        );
    }
    Ok(())
}

fn level() -> NamedTag {
    NamedTag {
        name: Default::default(),
        tag: Tag::compound([(
            "Data",
            Tag::compound([("DataVersion", Tag::Int(DATA_VERSION))]),
        )]),
    }
}

#[test]
fn live_backpack_records_take_precedence_over_archive() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let world = temp.path();
    let mut native = level();
    player::store(&world.join("level.dat"), &native)?;
    assert!(player::backpack_owners(world)?.is_empty());
    let compact = OWNER.replace('-', "");
    let Tag::Compound(ref mut root) = native.tag else {
        unreachable!()
    };
    let mut bag = Tag::compound([(
        format!("{compact}#14").as_str(),
        Tag::Compound(Default::default()),
    )]);
    for k in ["value", "backpacks", "slimefun"] {
        bag = Tag::compound([(k, bag)]);
    }
    root.insert("horizon:server_attachments".into(), bag);
    player::store(&world.join("level.horizon.dat"), &native)?;
    assert_eq!(player::backpack_owners(world)?, BTreeSet::from([compact]));
    Ok(())
}

// Replace the Paper fixture's single occupied slot and refresh the SFP1 checksum.
// with_profile supplies the outer PM-Sync envelope and checksum.
fn with_bag_item(material: &str, component: &str, id: &str) -> Result<Vec<u8>> {
    use flate2::{Compression, read::GzEncoder};
    use horizon_core::nbt::{Limits, write_named_strict};

    let values = Tag::compound([("slimefun:slimefun_item", Tag::String(id.into()))]);
    let custom = Tag::compound([("PublicBukkitValues", values)]);
    let stack = NamedTag {
        name: Default::default(),
        tag: Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("id", Tag::String(material.into())),
            ("count", Tag::Int(1)),
            ("components", Tag::compound([(component, custom)])),
        ]),
    };
    let nbt = write_named_strict(&stack, Limits::saved())?;
    let mut item = Vec::new();
    GzEncoder::new(nbt.as_slice(), Compression::default()).read_to_end(&mut item)?;
    let offset = SFP.windows(3).position(|b| b == [31, 139, 8]).unwrap();
    let size = u32::from_be_bytes(SFP[offset - 4..offset].try_into()?) as usize;
    let mut profile = SFP[..offset - 4].to_vec();
    profile.extend((item.len() as u32).to_be_bytes());
    profile.extend(item);
    profile.extend(&SFP[offset + size..SFP.len() - 32]);
    profile.extend(Sha256::digest(&profile));
    Ok(profile)
}

#[test]
#[ignore = "requires HORIZON_TEST_RESOURCES for 26.4.1"]
fn only_restorable_backpack_contents_are_published_in_both_modes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let world = dir.path().join("base");
    fs::create_dir_all(world.join("players/data"))?;
    let file = world.join(format!("players/data/{OWNER}.dat"));
    player::store(&file, &base())?;
    player::store(&world.join("level.dat"), &level())?;
    let original = fs::read(&file)?;
    let resources = PathBuf::from(env::var_os("HORIZON_TEST_RESOURCES").unwrap());
    let mut import = Import::new(&world, &resources, Codec::Json, false)?;
    let input = dir.path().join("rows.tsv");
    let husk = serde_json::to_vec(&full())?;
    let custom = "minecraft:custom_data";
    let mut unexpectedly_accepted = vec![];
    for mode in [false, true] {
        import.full = mode;
        for (material, component, id, allowed) in [
            ("minecraft:player_head", custom, "ENDER_BACKPACK", true),
            ("player_head", custom, "ADDON_BACKPACK", true),
            ("player_head", custom, "small_backpack", true),
            ("shulker_box", custom, "ENDER_BACKPACK", false),
            ("minecraft:red_shulker_box", custom, "OTHER", false),
            ("player_head", "custom_data", "SMALL_BACKPACK", false),
            ("minecraft:player_head", custom, "MEDIUM_BACKPACK", false),
            ("player_head", custom, "LARGE_BACKPACK", false),
            ("player_head", custom, "WOVEN_BACKPACK", false),
            ("player_head", custom, "GILDED_BACKPACK", false),
            ("player_head", custom, "RADIANT_BACKPACK", false),
            ("player_head", custom, "RESTORED_BACKPACK", false),
            ("player_head", custom, "BOUND_BACKPACK", false),
            ("player_head", custom, "COOLER", false),
        ] {
            let profile = with_bag_item(material, component, id)?;
            fs::write(&input, with_profile(&husk, &profile))?;
            let output = dir.path().join(format!("{mode}-{id}-{allowed}"));
            let result = import.run(&input, &output);
            if allowed {
                assert_eq!(result?, 1);
                let path = format!("{}.sfp1", OWNER.replace('-', ""));
                assert_eq!(
                    fs::read(output.join("world").join(PROFILE).join(path))?,
                    profile
                );
            } else {
                let Err(error) = result else {
                    unexpectedly_accepted.push((mode, material, id));
                    continue;
                };
                let error = error.to_string();
                assert!(
                    error.contains("backpack 14, slot 7: prohibited"),
                    "{material} {id}: {error}"
                );
                assert!(!output.exists());
            }
        }
    }
    assert!(
        unexpectedly_accepted.is_empty(),
        "published unrestorable backpacks: {unexpectedly_accepted:?}"
    );
    assert_eq!(fs::read(file)?, original);
    Ok(())
}
