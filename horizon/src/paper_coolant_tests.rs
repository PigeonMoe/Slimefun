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

// The Paper fixtures are independent of the Horizon guide. SlimefunItems
// specifies a colored name and no lore. CustomHeads derives the UUID from
// the URL passed by SlimefunItemStack, even if Bukkit later upgrades the URL.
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
