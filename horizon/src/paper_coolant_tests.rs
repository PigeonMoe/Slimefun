// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mod_api::{
    Identifier,
    testing::{FakeHost, FakeLevel},
};

fn setup() -> FakeHost {
    let mut host = FakeHost::new();
    host.registries
        .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
        .unwrap();
    host
}

// These fixtures use the hashes in HeadTexture.java and the names in
// SlimefunItems.java. CustomHeads derives the UUID from the URL passed by
// SlimefunItemStack, even if Bukkit later upgrades the URL.
fn cell(host: &FakeHost, spec: &Reactor, scheme: &str) -> ItemStack {
    let (name, color, hash, id) = if spec.coolant == REACTOR_COLLANT_CELL {
        (
            "Reactor Coolant Cell",
            "aqua",
            "de4073be40cb3deb310a0be959b4cac68e825372728fafb6c2973e4e7c33",
            vec![-1931817079, 473906727, -1075265571, 236675418],
        )
    } else {
        (
            "Nether Ice Coolant Cell",
            "gold",
            "8d3cd412555f897016213e5d6c7431b448b9e5644e1b19ec51b5316f35840e0",
            vec![-1068890694, -474271331, -1695215759, -1062439239],
        )
    };
    head(host, scheme, name, color, hash, id)
}

fn head(
    host: &FakeHost,
    scheme: &str,
    name: &str,
    color: &str,
    hash: &str,
    id: Vec<i32>,
) -> ItemStack {
    let url = format!("{scheme}://textures.minecraft.net/texture/{hash}");
    let skin = serde_json::json!({"textures": {"SKIN": {"url": url}}});
    let value = STANDARD.encode(skin.to_string());
    let profile = Tag::compound([
        ("id", Tag::IntArray(id)),
        (
            "properties",
            Tag::List(vec![Tag::compound([
                ("name", Tag::String("textures".into())),
                ("value", Tag::String(value.as_str().into())),
            ])]),
        ),
    ]);
    let mut item = Kind::Vanilla("minecraft:player_head")
        .stack(host, 2)
        .unwrap();
    item.set_components(Compound::from([
        (
            "minecraft:custom_name".into(),
            crate::items::text(name, color, false),
        ),
        ("minecraft:profile".into(), profile),
    ]))
    .unwrap();
    item
}

#[test]
fn paper_oil_and_refined_fuel_start_combustion_and_only_oil_can_be_refined() {
    use crate::{advanced_processing, fuel_generators, machine::Settings};

    let host = setup();
    let generator = fuel_generators::generator("COMBUSTION_REACTOR").unwrap();
    let tags = fuel_generators::TagFuels::default();
    let refinery = advanced_processing::machine("REFINERY").unwrap();
    for scheme in ["http", "https"] {
        let oil = head(
            &host,
            scheme,
            "Bucket of Oil",
            "white",
            "6ce04b41d19ec7927f982a63a94a3d79f78ecec33363051fde0831bfabdbd",
            vec![-498250484, -1785841354, -1193712858, -344988956],
        );
        let refined = head(
            &host,
            scheme,
            "Bucket of Fuel",
            "white",
            "a84ddca766725b8b97413f259c3f7668070f6ae55483a90c8e5525394f9c099",
            vec![-1584510264, -1979367822, -1715173748, -504105527],
        );
        for (input, ticks) in [(&oil, 60), (&refined, 180)] {
            let burn = generator.fuel(&host, &tags, input).unwrap();
            assert_eq!(burn.ticks, ticks);
            assert!(burn.returns_bucket);
        }
        let refine = |item| {
            advanced_processing::next(
                &host,
                refinery,
                &[None, Some(item)],
                Settings::default(),
                false,
            )
        };
        assert!(refine(refined.clone()).is_none());
        let plan = refine(oil.clone()).unwrap();
        assert_eq!(plan.consumed, [(1, oil.clone(), 1)]);
        assert_eq!(
            plan.outputs,
            [fuel_generators::BUCKET_OF_FUEL.stack(&host, 1).unwrap()]
        );
        for (key, value) in [
            (
                "minecraft:custom_data",
                crate::items::paper_item_data("BATTERY"),
            ),
            (
                "minecraft:profile",
                refined.components().unwrap().as_nbt()[&"minecraft:profile".into()].clone(),
            ),
            ("minecraft:custom_name", Tag::String("Renamed".into())),
        ] {
            let mut changed = oil.clone();
            changed
                .apply_components(&Compound::from([(key.into(), value)]))
                .unwrap();
            assert!(generator.fuel(&host, &tags, &changed).is_none());
            assert!(refine(changed).is_none());
        }
    }
}

#[test]
fn paper_cans_feed_fabricators_and_shared_textures_keep_each_composter_recipe() {
    use crate::{advanced_processing, food_machines};

    let mut host = FakeHost::new();
    host.registries
        .resolve_items(
            ["minecraft:player_head", "minecraft:wheat"].map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    let can = head(
        &host,
        "http",
        "Tin Can",
        "white",
        "94da97f080e395b842c4cc82a840823d4dbd8ca688a206853e5783e4bfdc012",
        vec![1825413377, -1557053598, -1301295918, 732995074],
    );
    let fab = advanced_processing::machine("FOOD_FABRICATOR").unwrap();
    let wheat = food_machines::WHEAT.crop.stack(&host, 2).unwrap();
    let production =
        food_machines::next(&host, fab, &[Some(can.clone()), Some(wheat.clone())]).unwrap();
    assert_eq!(production.consumed, [(0, can, 1), (1, wheat, 1)]);
    assert_eq!(
        production.outputs,
        [food_machines::WHEAT.food.stack(&host, 2).unwrap()]
    );

    let composter = advanced_processing::machine("FOOD_COMPOSTER").unwrap();
    let filled = head(
        &host,
        "http",
        "Organic Food",
        "green",
        "b439e3f5acbee9be4c4259289d6d9f35c635ffa661114687b3ea6dda8c79",
        vec![-1726703410, 1771319790, -1951466311, -411805135],
    );
    let compost = |food| food_machines::next(&host, composter, &[None, Some(food)]);
    assert!(compost(filled.clone()).is_none());
    // The cans share a skin and a title. Use the actual SlimefunItems.java
    // labels, including the plurals, independently of our generated lore.
    for (crop, content) in [
        ("WHEAT", "Wheat"),
        ("CARROT", "Carrots"),
        ("POTATO", "Potatoes"),
        ("SEEDS", "Seeds"),
        ("BEETROOT", "Beetroot"),
        ("MELON", "Melon"),
        ("APPLE", "Apple"),
        ("SWEET_BERRIES", "Sweet Berries"),
        ("KELP", "Dried Kelp"),
        ("COCOA", "Cocoa Beans"),
        ("SEAGRASS", "Seagrass"),
    ] {
        let mut food = filled.clone();
        food.apply_components(&Compound::from([(
            "minecraft:lore".into(),
            Tag::List(vec![colored_lore(&format!("&7Content: &9{content}"))]),
        )]))
        .unwrap();
        let plan = compost(food.clone()).unwrap();
        assert_eq!(plan.consumed, [(1, food, 1)]);
        assert_eq!(plan.outputs.len(), 1);
        assert_eq!(plan.outputs[0].count(), 2);
        assert_eq!(
            crate::items::item_id(&plan.outputs[0]),
            Some(format!("FERTILIZER_{crop}"))
        );
    }
}

#[test]
fn heated_pressure_accepts_the_two_original_radioactive_heads_with_their_full_lore() {
    let host = setup();
    let mut uranium = head(
        &host,
        "http",
        "Uranium",
        "dark_red",
        "c8b29afa6d6dc923e2e1324bf8192750f7bdbddc689632a2b6c18d9fe7a5e",
        vec![1616759228, -545836638, -1995876566, 587362535],
    );
    let mut plutonium = head(
        &host,
        "http",
        "Plutonium",
        "gray",
        "25cf91b7388665a6d7c1b6026bdb2322c6d278997a44478677cbcc15f76124f",
        vec![-1670581992, -10995982, -1902406724, -1288286764],
    );
    let run = |u: &ItemStack, p: &ItemStack| {
        crate::factory::heated_recipe(&host, &[Some(u.clone()), Some(p.clone())], 1)
    };
    let blank = uranium.clone();
    for (item, level) in [(&mut uranium, "&6HIGH"), (&mut plutonium, "&cVERY HIGH")] {
        item.apply_components(&Compound::from([(
            "minecraft:lore".into(),
            Tag::List(vec![
                Tag::String("".into()),
                colored_lore(&format!("&a☢&7 Radiation level: {level}")),
                colored_lore("&8⇨ &4Hazmat Suit required!"),
            ]),
        )]))
        .unwrap();
    }
    assert!(run(&blank, &plutonium).is_none());
    assert!(run(&plutonium, &plutonium).is_none());
    let recipe = run(&uranium, &plutonium).unwrap();
    assert_eq!(recipe.inputs, [(1, plutonium, 1), (0, uranium, 1)]);
    assert_eq!(recipe.outputs, [BOOSTED_URANIUM.stack(&host, 1).unwrap()]);
}

#[test]
fn paper_coolant_requires_the_original_property_and_item_metadata() {
    let host = setup();
    for (spec, other) in [(&NUCLEAR, &NETHER), (&NETHER, &NUCLEAR)] {
        let original = cell(&host, spec, "http");
        let data = original.components().unwrap().as_nbt();
        let properties = data[&"minecraft:profile".into()].get("properties").unwrap();
        let Tag::List(entries) = properties else {
            unreachable!()
        };
        let Tag::Compound(mut signed) = entries[0].clone() else {
            unreachable!()
        };
        signed.insert("signature".into(), Tag::String("foreign".into()));
        let foreign = cell(&host, other, "http");
        for (key, value) in [
            ("minecraft:custom_name", Tag::String("Renamed".into())),
            (
                "minecraft:lore",
                Tag::List(vec![Tag::String("extra".into())]),
            ),
            ("minecraft:custom_model_data", Tag::Int(123)),
            (
                "minecraft:custom_data",
                crate::items::paper_item_data("BATTERY"),
            ),
            (
                "minecraft:profile",
                foreign.components().unwrap().as_nbt()[&"minecraft:profile".into()].clone(),
            ),
            (
                "minecraft:profile",
                Tag::compound([("properties", entries[0].clone())]),
            ),
            (
                "minecraft:profile",
                Tag::compound([("properties", Tag::List(vec![entries[0].clone(); 2]))]),
            ),
            (
                "minecraft:profile",
                Tag::compound([("properties", Tag::List(vec![Tag::Compound(signed)]))]),
            ),
        ] {
            let mut changed = data.clone();
            changed.insert(key.into(), value);
            let mut item = original.clone();
            item.set_components(changed).unwrap();
            assert!(!matches_fuel(&host, spec.coolant, &item), "{key}");
        }
    }
}

#[test]
fn both_reactors_spend_one_paper_cell_at_the_first_cooling_interval() {
    for spec in [&NUCLEAR, &NETHER] {
        for scheme in ["https", "http"] {
            let mut host = setup();
            let level = host.level.level();
            let pos = [8, 64, 8];
            host.level.block_entity(pos);
            crate::network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                spec.item.id(),
                &toml::Table::new(),
                true,
            );
            let core = storage(level, pos, spec);
            let mut menu = Compound::new();
            Operation {
                fuel_index: 0,
                progress: COOLANT_DURATION - 1,
                missing_water: false,
                pending_water: false,
                last_cold_round: None,
            }
            .store(&mut menu);
            let stack = cell(&host, spec, scheme);
            assert!(!coolant(&host, &stack));
            let slot = COOLANT_SLOTS[0];
            assert!(write_stack(&host, &mut menu, slot, Some(stack.clone())));
            assert!(save(&mut host, core, menu));
            host.level = FakeLevel::new("minecraft:overworld");
            let result = host
                .transaction(|host, _| advance_cold(host, level, pos, spec, 0, 1, 100, None))
                .unwrap()
                .unwrap();
            assert!(!result.melt, "{} {scheme}", spec.item.id());
            assert_eq!(result.energy, spec.generation);
            let after = data_at(&mut host, core).unwrap();
            assert_eq!(stack_in(&host, &after, slot), stack.shrink(1));
            assert_eq!(progress(&after, spec).unwrap().0, COOLANT_DURATION);
        }
    }
}
