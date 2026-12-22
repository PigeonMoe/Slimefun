// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    Compound, EquipmentSlot, GameMode, Identifier, ItemStack, LivingRef, PlayerRef, ServerHost,
    SoundSource, Tag, Text,
};

use crate::{
    armor_forge::{ENDER_BOOTS, ENDER_CHESTPLATE, ENDER_HELMET, ENDER_LEGGINGS},
    items::{ENDER_LUMP_2, Kind, item, text},
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

item!(
    MAGIC_EYE_OF_ENDER,
    "ender_eye",
    "Magic Eye of Ender",
    "gold",
    None,
    None
);

pub(crate) const RESEARCH: Research = Research {
    id: "magic_eye_of_ender",
    name: "Magic Eye of Ender",
    cost: 4,
};

const PEARL: Kind = Kind::Vanilla("minecraft:ender_pearl");
const ARMOR: [(EquipmentSlot, Kind); 4] = [
    (EquipmentSlot::Head, ENDER_HELMET),
    (EquipmentSlot::Chest, ENDER_CHESTPLATE),
    (EquipmentSlot::Legs, ENDER_LEGGINGS),
    (EquipmentSlot::Feet, ENDER_BOOTS),
];

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        Some(ENDER_LUMP_2),
        Some(PEARL),
        Some(ENDER_LUMP_2),
        Some(PEARL),
        Some(Kind::Vanilla("minecraft:ender_eye")),
        Some(PEARL),
        Some(ENDER_LUMP_2),
        Some(PEARL),
        Some(ENDER_LUMP_2),
    ],
    output: Stack {
        kind: MAGIC_EYE_OF_ENDER,
        count: 1,
    },
    research: &RESEARCH,
};

pub(crate) fn decorate(id: &str, data: &mut Compound) {
    if id != MAGIC_EYE_OF_ENDER.id() {
        return;
    }
    let mut title = text("Magic Eye of Ender", "gold", false);
    if let Tag::Compound(style) = &mut title {
        style.insert("bold".into(), Tag::Byte(1));
    }
    data.insert("minecraft:custom_name".into(), title);
    let mut requirement = text("Requires full Ender Armor", "dark_red", false);
    if let Tag::Compound(style) = &mut requirement {
        style.insert("bold".into(), Tag::Byte(1));
    }
    let instruction = Tag::compound([
        ("text", Tag::String("".into())),
        ("italic", Tag::Byte(0)),
        (
            "extra",
            Tag::List(vec![
                text("Right Click", "yellow", false),
                text(" to shoot an Ender Pearl", "gray", false),
            ]),
        ),
    ]);
    data.insert(
        "minecraft:lore".into(),
        Tag::List(vec![requirement, Tag::String("".into()), instruction]),
    );
}

fn has_full_armor(
    host: &dyn ServerHost,
    mut equipped: impl FnMut(EquipmentSlot) -> Option<ItemStack>,
) -> bool {
    // MagicEyeOfEnder checks isItemSimilar(..., true), unlike the boots'
    // independent damage listener which requires a registered Slimefun ID.
    ARMOR.into_iter().all(|(slot, kind)| {
        let Some(mut stack) = equipped(slot) else {
            return false;
        };
        if kind.matches_ingredient(host, &stack) {
            return true;
        }
        // Early Horizon templates styled blank separators gray. Convert
        // only those exact separators on this copy, keeping IDs intact.
        let Some(Tag::List(lines)) = stack
            .components()
            .and_then(|patch| patch.as_nbt().get(&"minecraft:lore".into()))
        else {
            return false;
        };
        let gray = text("", "gray", false);
        if !lines.contains(&gray) {
            return false;
        }
        let mut lines = lines.clone();
        for line in &mut lines {
            if *line == gray {
                *line = Tag::String("".into());
            }
        }
        stack
            .apply_components(&Compound::from([(
                "minecraft:lore".into(),
                Tag::List(lines),
            )]))
            .is_ok()
            && kind.matches_ingredient(host, &stack)
    })
}

pub(crate) fn use_held(host: &mut dyn ServerHost, player: PlayerRef, stack: &ItemStack) -> bool {
    if !MAGIC_EYE_OF_ENDER.matches(host, stack) {
        return false;
    }
    if !matches!(
        player.game_mode(host),
        Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure)
    ) {
        return false;
    }
    if !research::can_use(host, player, &RESEARCH) {
        let _ = player.tell(
            host,
            Text::literal("Unlock Magic Eye of Ender with /sf research magic_eye_of_ender."),
        );
        return true;
    }
    shoot(host, player);
    true
}

pub(crate) fn shoot(host: &mut dyn ServerHost, player: PlayerRef) {
    let living = LivingRef::new(player.entity());
    if !has_full_armor(host, |slot| living.equipment(host, slot)) {
        return;
    }
    let Some(pearl) = PEARL.stack(host, 1) else {
        return;
    };
    let kind = Identifier::parse(PEARL.id()).expect("vanilla ender pearl identifier");
    // Paper CraftLivingEntity.launchProjectile(EnderPearl) calls shootFromRotation
    // with the player's angles, no pitch offset, power 1.5 and inaccuracy 1.
    let _ = host.spawn_projectile_from_rotation(living, &kind, &pearl, 0.0, 1.5, 1.0);
    let _ = player.play_sound(
        host,
        "minecraft:entity.enderman.teleport",
        SoundSource::Players,
        1.0,
        1.0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::testing::FakeHost;

    #[test]
    fn magic_eye_keeps_the_paper_recipe_and_exact_research() {
        assert_eq!(
            CRAFTING.inputs.map(|kind| kind.unwrap().id()),
            [
                "ENDER_LUMP_2",
                "minecraft:ender_pearl",
                "ENDER_LUMP_2",
                "minecraft:ender_pearl",
                "minecraft:ender_eye",
                "minecraft:ender_pearl",
                "ENDER_LUMP_2",
                "minecraft:ender_pearl",
                "ENDER_LUMP_2",
            ]
        );
        assert_eq!(
            (CRAFTING.research.id, CRAFTING.research.cost),
            ("magic_eye_of_ender", 4)
        );
        assert_eq!(
            (CRAFTING.output.kind, CRAFTING.output.count),
            (MAGIC_EYE_OF_ENDER, 1)
        );
    }

    #[test]
    fn each_equipment_slot_requires_authentic_slimefun_ender_armor() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(ARMOR.map(|(_, kind)| Identifier::parse(kind.material()).unwrap()))
            .unwrap();
        let real = |slot| {
            ARMOR
                .iter()
                .find(|(candidate, _)| *candidate == slot)?
                .1
                .stack(&host, 1)
        };
        assert!(has_full_armor(&host, real));
        for (missing, kind) in ARMOR {
            assert!(!has_full_armor(&host, |slot| if slot == missing {
                None
            } else {
                real(slot)
            }));
            assert!(!has_full_armor(&host, |slot| if slot == missing {
                Kind::Vanilla(kind.material()).stack(&host, 1)
            } else {
                real(slot)
            }));
        }
    }

    #[test]
    fn magic_eye_accepts_legacy_ender_armor_only_with_papers_name_lore_and_model() {
        use crate::hologram_projector::colored_lore;
        use mod_api::__private::{ModPhase, PhaseOwner, initialize};

        initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(ARMOR.map(|(_, kind)| Identifier::parse(kind.material()).unwrap()))
            .unwrap();

        // SlimefunItems.java legacy data, independent of the Horizon templates.
        let legacy = |slot| {
            let (material, name) = match slot {
                EquipmentSlot::Head => (ENDER_HELMET, "&5&lEnder Helmet"),
                EquipmentSlot::Chest => (ENDER_CHESTPLATE, "&5&lEnder Chestplate"),
                EquipmentSlot::Legs => (ENDER_LEGGINGS, "&5&lEnder Leggings"),
                EquipmentSlot::Feet => (ENDER_BOOTS, "&5&lEnder Boots"),
                _ => return None,
            };
            let mut stack = Kind::Vanilla(material.material()).stack(&host, 1)?;
            let mut lore = vec![
                colored_lore(""),
                colored_lore("&a&oSometimes its here, sometimes there!"),
            ];
            if slot == EquipmentSlot::Feet {
                lore.extend([colored_lore(""), colored_lore("&9+ No Enderpearl Damage")]);
            }
            stack
                .set_components(Compound::from([
                    ("minecraft:custom_name".into(), colored_lore(name)),
                    ("minecraft:lore".into(), Tag::List(lore)),
                    (
                        "minecraft:custom_data".into(),
                        Tag::compound([(
                            "PublicBukkitValues",
                            Tag::compound([("other:marker", Tag::Byte(1))]),
                        )]),
                    ),
                ]))
                .unwrap();
            Some(stack)
        };
        assert!(has_full_armor(&host, legacy));

        let mixed = |boots: &ItemStack| {
            has_full_armor(&host, |slot| {
                if slot == EquipmentSlot::Feet {
                    return Some(boots.clone());
                }
                ARMOR
                    .iter()
                    .find(|(candidate, _)| *candidate == slot)?
                    .1
                    .stack(&host, 1)
            })
        };
        let mut boots = legacy(EquipmentSlot::Feet).unwrap();
        boots.set_damage(13);
        boots
            .apply_components(&Compound::from([(
                "minecraft:trim".into(),
                Tag::compound([
                    ("pattern", Tag::String("minecraft:coast".into())),
                    ("material", Tag::String("minecraft:gold".into())),
                ]),
            )]))
            .unwrap();
        assert!(mixed(&boots));
        assert!(crate::items::item_id(&boots).is_none());

        let mut parts = boots.components().unwrap().as_nbt().clone();
        let Some(Tag::List(lines)) = parts.get_mut(&"minecraft:lore".into()) else {
            panic!()
        };
        lines[0] = text("", "gray", false);
        lines[2] = text("", "gray", false);
        boots.set_components(parts).unwrap();
        assert!(mixed(&boots));
        for (key, value) in [
            ("minecraft:custom_name", colored_lore("&5Ender Boots")),
            ("minecraft:lore", Tag::List(Vec::new())),
            (
                "minecraft:lore",
                Tag::List(vec![colored_lore("&9+ No Enderpearl Damage")]),
            ),
            (
                "minecraft:custom_model_data",
                Tag::compound([("floats", Tag::List(vec![Tag::Float(1.0f32.to_bits())]))]),
            ),
            (
                "minecraft:custom_data",
                crate::items::paper_item_data("FARMER_SHOES"),
            ),
        ] {
            let mut invalid = boots.clone();
            invalid
                .apply_components(&Compound::from([(key.into(), value)]))
                .unwrap();
            assert!(!mixed(&invalid), "accepted mismatched {key}");
        }
    }
}
