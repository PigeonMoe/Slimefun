// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    Flow, Host, Identifier, ItemStack, LivingEntityUseItemFinishEvent,
    LivingEntityUseItemStartEvent, ServerHost, Tag, Text,
};

use crate::{
    advanced_processing::{Family, Machine, Plan},
    heated_pressure::HEATED_PRESSURE_CHAMBER,
    items::{
        ALUMINUM_BRASS_INGOT, ALUMINUM_INGOT, CARBON, CARBON_CHUNK, CARBONADO, COMPRESSED_CARBON,
        ELECTRIC_MOTOR, ELECTRO_MAGNET, HEATING_COIL, HeadTexture, Kind, RAW_CARBONADO,
        REINFORCED_ALLOY_INGOT, SILVER_INGOT, SYNTHETIC_DIAMOND, item,
    },
    network_recipes::MEDIUM_CAPACITOR,
    recipes::{CraftingRecipe, Research, Stack},
};

item!(
    CARBON_PRESS,
    "black_stained_glass",
    "Carbon Press",
    "red",
    None,
    None
);
item!(
    CARBON_PRESS_2,
    "black_stained_glass",
    "Carbon Press - II",
    "red",
    None,
    None
);
item!(
    CARBON_PRESS_3,
    "black_stained_glass",
    "Carbon Press - III",
    "red",
    None,
    None
);
item!(
    FREEZER,
    "light_blue_stained_glass",
    "Freezer",
    "aqua",
    None,
    None
);
item!(
    FREEZER_2,
    "light_blue_stained_glass",
    "Freezer (II)",
    "aqua",
    None,
    None
);
item!(
    FREEZER_3,
    "light_blue_stained_glass",
    "Freezer (III)",
    "aqua",
    None,
    None
);
item!(AUTO_DRIER, "smoker", "Auto Drier", "gold", None, None);
item!(BEEF_JERKY, "cooked_beef", "Beef Jerky", "gold", None, None);
item!(
    PORK_JERKY,
    "cooked_porkchop",
    "Pork Jerky",
    "gold",
    None,
    None
);
item!(
    CHICKEN_JERKY,
    "cooked_chicken",
    "Chicken Jerky",
    "gold",
    None,
    None
);
item!(
    MUTTON_JERKY,
    "cooked_mutton",
    "Mutton Jerky",
    "gold",
    None,
    None
);
item!(
    RABBIT_JERKY,
    "cooked_rabbit",
    "Rabbit Jerky",
    "gold",
    None,
    None
);
item!(FISH_JERKY, "cooked_cod", "Fish Jerky", "gold", None, None);
item!(
    COOLING_UNIT,
    "player_head",
    "Cooling Unit",
    "aqua",
    None,
    Some(HeadTexture {
        profile: [1841106021, -168742009, -1734244900, 776181976],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzc1NGJhZDg2Yzk5ZGY3ODBjODg5YTEwOThmNzc2NDhlYWQ3Mzg1Y2MxZGRiMDkzZGE1YTdkOGM0YzJhZTU0ZCJ9fX0="
    })
);
// Paper's saved ID has retained this spelling.
item!(
    REACTOR_COLLANT_CELL,
    "player_head",
    "Reactor Coolant Cell",
    "aqua",
    None,
    Some(HeadTexture {
        profile: [1366973696, 2138782559, -1502215589, 1161661665],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2RlNDA3M2JlNDBjYjNkZWIzMTBhMGJlOTU5YjRjYWM2OGU4MjUzNzI3MjhmYWZiNmMyOTczZTRlN2MzMyJ9fX0="
    })
);

const PRESS: Research = Research {
    id: "carbon_press",
    name: "Carbon Press",
    cost: 28,
};
const BETTER_PRESS: Research = Research {
    id: "better_carbon_press",
    name: "Upgraded Carbon Press",
    cost: 26,
};
const ULTIMATE_PRESS: Research = Research {
    id: "high_tier_carbon_press",
    name: "Ultimate Carbon Press",
    cost: 32,
};
const FREEZING: Research = Research {
    id: "freezer",
    name: "Mr Freeze",
    cost: 20,
};
const BETTER_FREEZING: Research = Research {
    id: "better_freezer",
    name: "Upgraded Freezer",
    cost: 29,
};
const DRYING: Research = Research {
    id: "auto_drier",
    name: "A Dry Day",
    cost: 15,
};
pub(crate) const COOLING: Research = Research {
    id: "cooler",
    name: "Portable Beverages",
    cost: 24,
};
pub(crate) const JERKY: Research = Research {
    id: "meat_jerky",
    name: "Jerkys",
    cost: 2,
};

pub(crate) const RESEARCHES: &[Research] = &[
    PRESS,
    BETTER_PRESS,
    ULTIMATE_PRESS,
    FREEZING,
    BETTER_FREEZING,
    DRYING,
    COOLING,
    JERKY,
];

pub(crate) const MACHINES: &[Machine] = &[
    Machine {
        item: CARBON_PRESS,
        title: "Carbon Press",
        family: Family::CarbonPress,
        capacity: 256,
        cost: 10,
        speed: 1,
        research: &PRESS,
    },
    Machine {
        item: CARBON_PRESS_2,
        title: "Carbon Press - II",
        family: Family::CarbonPress,
        capacity: 512,
        cost: 25,
        speed: 3,
        research: &BETTER_PRESS,
    },
    Machine {
        item: CARBON_PRESS_3,
        title: "Carbon Press - III",
        family: Family::CarbonPress,
        capacity: 512,
        cost: 90,
        speed: 15,
        research: &ULTIMATE_PRESS,
    },
    Machine {
        item: FREEZER,
        title: "Freezer",
        family: Family::Freezer,
        capacity: 256,
        cost: 9,
        speed: 1,
        research: &FREEZING,
    },
    Machine {
        item: FREEZER_2,
        title: "Freezer (II)",
        family: Family::Freezer,
        capacity: 256,
        cost: 15,
        speed: 2,
        research: &BETTER_FREEZING,
    },
    Machine {
        item: FREEZER_3,
        title: "Freezer (III)",
        family: Family::Freezer,
        capacity: 256,
        cost: 21,
        speed: 3,
        research: &BETTER_FREEZING,
    },
    Machine {
        item: AUTO_DRIER,
        title: "Auto Drier",
        family: Family::AutoDrier,
        capacity: 128,
        cost: 5,
        speed: 1,
        research: &DRYING,
    },
];

const fn v(id: &'static str) -> Option<Kind> {
    Some(Kind::Vanilla(id))
}

macro_rules! craft {
    ($item:ident, $research:ident; $($input:expr),+ $(,)?) => {
        CraftingRecipe {
            inputs: [$($input),+],
            output: Stack { kind: $item, count: 1 },
            research: &$research,
        }
    };
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft!(CARBON_PRESS, PRESS;
        Some(CARBON), Some(ELECTRIC_MOTOR), Some(CARBON),
        Some(CARBON), Some(HEATED_PRESSURE_CHAMBER), Some(CARBON),
        Some(HEATING_COIL), Some(CARBONADO), Some(HEATING_COIL)
    ),
    craft!(CARBON_PRESS_2, BETTER_PRESS;
        Some(CARBONADO), Some(ELECTRIC_MOTOR), Some(CARBONADO),
        Some(CARBON), Some(CARBON_PRESS), Some(CARBON),
        Some(HEATING_COIL), Some(ELECTRO_MAGNET), Some(HEATING_COIL)
    ),
    craft!(CARBON_PRESS_3, ULTIMATE_PRESS;
        Some(CARBONADO), Some(ELECTRIC_MOTOR), Some(CARBONADO),
        Some(REINFORCED_ALLOY_INGOT), Some(CARBON_PRESS_2), Some(REINFORCED_ALLOY_INGOT),
        Some(HEATING_COIL), Some(ELECTRO_MAGNET), Some(HEATING_COIL)
    ),
    craft!(FREEZER, FREEZING;
        None, Some(SILVER_INGOT), None,
        Some(ELECTRIC_MOTOR), v("minecraft:packed_ice"), Some(ELECTRIC_MOTOR),
        Some(COOLING_UNIT), Some(MEDIUM_CAPACITOR), Some(COOLING_UNIT)
    ),
    craft!(FREEZER_2, BETTER_FREEZING;
        None, Some(SILVER_INGOT), None,
        Some(ELECTRO_MAGNET), Some(FREEZER), Some(ELECTRO_MAGNET),
        Some(COOLING_UNIT), Some(ALUMINUM_BRASS_INGOT), Some(COOLING_UNIT)
    ),
    craft!(FREEZER_3, BETTER_FREEZING;
        Some(REINFORCED_ALLOY_INGOT), Some(REINFORCED_ALLOY_INGOT), Some(REINFORCED_ALLOY_INGOT),
        Some(ELECTRO_MAGNET), Some(FREEZER_2), Some(ELECTRO_MAGNET),
        Some(COOLING_UNIT), Some(COOLING_UNIT), Some(COOLING_UNIT)
    ),
    craft!(AUTO_DRIER, DRYING;
        None, None, None,
        Some(HEATING_COIL), v("minecraft:smoker"), Some(HEATING_COIL),
        None, v("minecraft:campfire"), None
    ),
    craft!(COOLING_UNIT, COOLING;
        v("minecraft:ice"), v("minecraft:ice"), v("minecraft:ice"),
        Some(ALUMINUM_INGOT), Some(ELECTRIC_MOTOR), Some(ALUMINUM_INGOT),
        v("minecraft:ice"), v("minecraft:ice"), v("minecraft:ice")
    ),
    jerky(BEEF_JERKY, "minecraft:cooked_beef"),
    jerky(PORK_JERKY, "minecraft:cooked_porkchop"),
    jerky(CHICKEN_JERKY, "minecraft:cooked_chicken"),
    jerky(MUTTON_JERKY, "minecraft:cooked_mutton"),
    jerky(RABBIT_JERKY, "minecraft:cooked_rabbit"),
    jerky(FISH_JERKY, "minecraft:cooked_cod"),
];

const fn jerky(item: Kind, meat: &'static str) -> CraftingRecipe {
    CraftingRecipe {
        inputs: [
            Some(crate::items::SALT),
            v(meat),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
        output: Stack {
            kind: item,
            count: 1,
        },
        research: &JERKY,
    }
}

const MEAT_JERKY_ITEMS: [Kind; 6] = [
    BEEF_JERKY,
    PORK_JERKY,
    CHICKEN_JERKY,
    MUTTON_JERKY,
    RABBIT_JERKY,
    FISH_JERKY,
];
const DEFAULT_JERKY_SATURATION: i32 = 6;

pub(crate) fn jerky_lore(id: &str) -> Option<Tag> {
    MEAT_JERKY_ITEMS.iter().any(|jerky| jerky.id() == id).then(|| {
        use crate::hologram_projector::colored_lore;
        Tag::List(vec![colored_lore(""), colored_lore("&fExtra saturating!")])
    })
}

pub(crate) const JERKY_CONFIG: &str = r#"
[items.BEEF_JERKY]
saturation-level = 6

[items.PORK_JERKY]
saturation-level = 6

[items.CHICKEN_JERKY]
saturation-level = 6

[items.MUTTON_JERKY]
saturation-level = 6

[items.RABBIT_JERKY]
saturation-level = 6

[items.FISH_JERKY]
saturation-level = 6
"#;

#[derive(Clone, Copy)]
pub(crate) struct JerkySaturation([i32; MEAT_JERKY_ITEMS.len()]);

impl Default for JerkySaturation {
    fn default() -> Self {
        Self([DEFAULT_JERKY_SATURATION; MEAT_JERKY_ITEMS.len()])
    }
}

impl JerkySaturation {
    pub(crate) fn read_config(&mut self, items: Option<&toml::Value>) {
        for (item, amount) in MEAT_JERKY_ITEMS.into_iter().zip(&mut self.0) {
            let value = items
                .and_then(|items| items.get(item.id()))
                .and_then(|entry| entry.get("saturation-level"))
                .and_then(toml::Value::as_integer)
                .and_then(|amount| i32::try_from(amount).ok());
            *amount = match value {
                Some(value) if value >= 0 => value,
                Some(_) => *amount,
                None => DEFAULT_JERKY_SATURATION,
            };
        }
    }
}

fn jerky_index(host: &dyn Host, stack: &ItemStack) -> Option<usize> {
    MEAT_JERKY_ITEMS
        .into_iter()
        .position(|jerky| jerky.matches(host, stack))
}

fn saturation_after_dried_meat(food: i32, saturation: f32, extra: i32) -> f32 {
    // Paper adds the bonus inside PlayerItemConsumeEvent. The normal meal
    // applies its saturation next and caps it to the new food level.
    (saturation + extra as f32).clamp(0.0, food.max(0) as f32)
}

pub(crate) fn start_eating_jerky(
    host: &mut dyn ServerHost,
    event: &LivingEntityUseItemStartEvent<'_>,
) -> Flow {
    if event.entity.is_none()
        && jerky_index(host, event.stack).is_some()
        && let Some(player) = host.players().acting_player()
        && !crate::research::can_use(host, player, &JERKY)
    {
        let _ = player.tell(
            host,
            Text::literal("Unlock this research with /sf research meat_jerky."),
        );
        return Flow::Cancel;
    }
    Flow::Continue
}

pub(crate) fn finish_eating_jerky(
    host: &mut dyn ServerHost,
    event: &LivingEntityUseItemFinishEvent<'_>,
    saturation: JerkySaturation,
) {
    if event.entity.is_none()
        && let Some(item) = jerky_index(host, event.stack)
        && let Some(player) = host.players().acting_player()
        && let Some(food) = player.food(host)
    {
        let _ = player.set_saturation(
            host,
            saturation_after_dried_meat(food.level, food.saturation, saturation.0[item]),
        );
    }
}

pub(crate) fn item(id: &str) -> Option<Kind> {
    [
        COOLING_UNIT,
        REACTOR_COLLANT_CELL,
        BEEF_JERKY,
        PORK_JERKY,
        CHICKEN_JERKY,
        MUTTON_JERKY,
        RABBIT_JERKY,
        FISH_JERKY,
    ]
    .into_iter()
    .find(|item| item.id() == id)
}

pub(crate) struct Recipe {
    pub seconds: u32,
    pub inputs: &'static [Stack],
    pub outputs: &'static [Stack],
}

const fn s(kind: Kind, count: u32) -> Stack {
    Stack { kind, count }
}

macro_rules! stack {
    ($material:literal, $count:literal) => {
        s(Kind::Vanilla(concat!("minecraft:", $material)), $count)
    };
}

macro_rules! recipe {
    ($seconds:literal; [$($input:expr),+]; [$($output:expr),+]) => {
        Recipe { seconds: $seconds, inputs: &[$($input),+], outputs: &[$($output),+] }
    };
}

const CARBON_RECIPES: &[Recipe] = &[
    recipe!(15; [stack!("charcoal", 4)]; [stack!("coal", 1)]),
    recipe!(20; [stack!("coal", 8)]; [s(CARBON, 1)]),
    recipe!(180; [stack!("coal_block", 8)]; [s(CARBON, 9)]),
    recipe!(30; [s(CARBON, 4)]; [s(COMPRESSED_CARBON, 1)]),
    recipe!(60; [s(CARBON_CHUNK, 1), s(SYNTHETIC_DIAMOND, 1)]; [s(RAW_CARBONADO, 1)]),
    recipe!(60; [s(CARBON_CHUNK, 1)]; [s(SYNTHETIC_DIAMOND, 1)]),
    recipe!(90; [s(RAW_CARBONADO, 1)]; [s(CARBONADO, 1)]),
];

const CONDENSE_FAST: &[Recipe] = &[
    recipe!(4; [stack!("ice", 1)]; [stack!("packed_ice", 1)]),
    recipe!(6; [stack!("packed_ice", 1)]; [stack!("blue_ice", 1)]),
];
const CONDENSE_VANILLA: &[Recipe] = &[
    recipe!(4; [stack!("ice", 9)]; [stack!("packed_ice", 1)]),
    recipe!(6; [stack!("packed_ice", 9)]; [stack!("blue_ice", 1)]),
];
const FREEZER_RECIPES: &[Recipe] = &[
    recipe!(2; [stack!("water_bucket", 1)]; [stack!("bucket", 1), stack!("ice", 1)]),
    recipe!(8; [stack!("lava_bucket", 1)]; [stack!("bucket", 1), stack!("obsidian", 1)]),
    recipe!(8; [stack!("blue_ice", 1)]; [s(REACTOR_COLLANT_CELL, 1)]),
    recipe!(6; [stack!("snow_block", 2)]; [stack!("ice", 1)]),
    recipe!(6; [stack!("magma_cream", 1)]; [stack!("slime_ball", 1)]),
    recipe!(6; [stack!("magma_block", 2)]; [stack!("slime_block", 1)]),
];
const DRIER_RECIPES: &[Recipe] = &[
    recipe!(6; [stack!("rotten_flesh", 1)]; [stack!("leather", 1)]),
    recipe!(6; [stack!("wet_sponge", 1)]; [stack!("sponge", 1)]),
    recipe!(6; [stack!("kelp", 1)]; [stack!("dried_kelp", 1)]),
    recipe!(6; [stack!("potion", 1)]; [stack!("glass_bottle", 1)]),
    recipe!(6; [stack!("splash_potion", 1)]; [stack!("glass_bottle", 1)]),
    recipe!(6; [stack!("lingering_potion", 1)]; [stack!("glass_bottle", 1)]),
    recipe!(6; [stack!("water_bucket", 1)]; [stack!("bucket", 1)]),
    recipe!(6; [stack!("cooked_beef", 1)]; [s(BEEF_JERKY, 1)]),
    recipe!(6; [stack!("cooked_porkchop", 1)]; [s(PORK_JERKY, 1)]),
    recipe!(6; [stack!("cooked_chicken", 1)]; [s(CHICKEN_JERKY, 1)]),
    recipe!(6; [stack!("cooked_mutton", 1)]; [s(MUTTON_JERKY, 1)]),
    recipe!(6; [stack!("cooked_rabbit", 1)]; [s(RABBIT_JERKY, 1)]),
    recipe!(6; [stack!("cooked_cod", 1)]; [s(FISH_JERKY, 1)]),
    recipe!(6; [stack!("cooked_salmon", 1)]; [s(FISH_JERKY, 1)]),
    recipe!(6; [stack!("mud", 1)]; [stack!("clay", 1)]),
];

pub(crate) fn recipes(
    family: Family,
    vanilla_ratios: bool,
) -> impl Iterator<Item = &'static Recipe> {
    let (first, rest) = match family {
        Family::CarbonPress => (CARBON_RECIPES, &[][..]),
        Family::Freezer if vanilla_ratios => (CONDENSE_VANILLA, FREEZER_RECIPES),
        Family::Freezer => (CONDENSE_FAST, FREEZER_RECIPES),
        Family::AutoDrier => (DRIER_RECIPES, &[][..]),
        _ => (&[][..], &[][..]),
    };
    first.iter().chain(rest)
}

pub(crate) fn dry_plant(host: &dyn Host, inputs: &[Option<ItemStack>]) -> Option<Plan> {
    // AutoDrier registers a recipe per block material, in tag order. Like
    // AContainer, try recipes before input slots. Item tags can differ.
    let candidates: Vec<_> = inputs
        .iter()
        .enumerate()
        .filter_map(|(slot, input)| {
            let input = input.as_ref()?;
            if !crate::auto_crafter::plain_ingredient(host, input) {
                return None;
            }
            Some((slot, input, host.block_key(&input.item().id(host))?))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let tags = host.tags();
    for (name, output) in [("minecraft:saplings", 2), ("minecraft:leaves", 1)] {
        let Some(blocks) = tags
            .key(&Identifier::parse(name).ok()?)
            .and_then(|key| tags.blocks(key))
        else {
            continue;
        };
        if let Some(&(slot, input, _)) = blocks
            .into_iter()
            .find_map(|block| candidates.iter().find(|(_, _, key)| *key == block))
        {
            return Some(Plan {
                consumed: vec![(slot, input.clone(), 1)],
                registered: Some(vec![ItemStack::of(input.item())]),
                outputs: vec![Kind::Vanilla("minecraft:stick").stack(host, output)?],
                work_ticks: 12,
            });
        }
    }
    None
}

#[cfg(test)]
mod drier_tests {
    use super::*;
    use mod_api::{
        __private::{game::BackendRefOf, parts_installation::block_key},
        Backend, BackendRef, BlockKey, Compound, ItemKey, TagKey, Tags,
        prelude::{ItemsHost, KeysBackend, KeysHost, TagsHost},
        testing::FakeHost,
    };

    const OAK: &str = "minecraft:oak_sapling";
    const BIRCH: &str = "minecraft:birch_sapling";
    const LEAVES: &str = "minecraft:oak_leaves";
    const STONE: &str = "minecraft:stone";
    const STICK: &str = "minecraft:stick";
    const BLOCKS: [&str; 4] = [OAK, BIRCH, LEAVES, STONE];

    struct Plants(FakeHost);
    impl Host for Plants {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl Backend for Plants {}
    mod_api::impl_host_areas!(Plants, except(items, keys, tags));
    mod_api::impl_backend_areas!(Plants, except(keys));
    impl ItemsHost for Plants {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.0.item_key(id)
        }
        fn item_default_component(&self, item: ItemKey, component: &str) -> Option<Tag> {
            self.0.item_default_component(item, component)
        }
    }
    impl KeysBackend for Plants {
        fn item_key_id(&self, key: ItemKey) -> String {
            self.0.item_key_id(key)
        }
    }
    impl KeysHost for Plants {
        fn block_key(&self, id: &str) -> Option<BlockKey> {
            BLOCKS
                .iter()
                .position(|name| *name == id)
                .map(|i| block_key(i as u32))
        }
    }
    impl TagsHost for Plants {
        fn tags(&self) -> &dyn Tags {
            self
        }
    }
    impl Tags for Plants {
        fn key(&self, id: &Identifier) -> Option<TagKey> {
            self.0.tags().key(id)
        }
        fn blocks(&self, tag: TagKey) -> Option<Vec<BlockKey>> {
            match self.0.tags().name(tag)?.to_string().as_str() {
                "minecraft:saplings" => Some(vec![self.block_key(OAK)?, self.block_key(BIRCH)?]),
                "minecraft:leaves" => Some(vec![self.block_key(LEAVES)?]),
                _ => None,
            }
        }
        fn is_in_tag(&self, item: ItemKey, _: TagKey) -> Option<bool> {
            // A data pack changes the item tags independently of the block tags.
            Some(item.id(self) == STONE)
        }
    }

    #[test]
    fn auto_drier_uses_block_recipe_order_and_skips_item_only_or_modified_inputs() {
        let mut host = Plants(FakeHost::new());
        host.0
            .registries
            .resolve_items(
                [OAK, BIRCH, LEAVES, STONE, STICK].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let input = |id| Kind::Vanilla(id).stack(&host, 4).unwrap();
        for (first, second, slot, sticks) in [
            (STONE, LEAVES, 1, 1),
            (LEAVES, BIRCH, 1, 2),
            (BIRCH, OAK, 1, 2),
            (OAK, OAK, 0, 2),
        ] {
            let inputs = [Some(input(first)), Some(input(second))];
            let plan = dry_plant(&host, &inputs).unwrap();
            assert_eq!(plan.work_ticks, 12);
            assert_eq!(
                plan.consumed,
                vec![(slot, inputs[slot].clone().unwrap(), 1)]
            );
            assert_eq!(
                plan.outputs,
                vec![Kind::Vanilla(STICK).stack(&host, sticks).unwrap()]
            );
        }
        let mut named = input(OAK);
        named
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Saved tree".into()),
            )]))
            .unwrap();
        assert!(dry_plant(&host, &[Some(named), Some(input(STONE))]).is_none());
    }
}

#[cfg(test)]
mod jerky_tests {
    use super::*;

    #[test]
    fn dried_meats_keep_the_paper_description_and_localize_it_on_new_stacks() {
        use crate::hologram_projector::colored_lore;
        let mut host = mod_api::testing::FakeHost::new();
        host.registries
            .resolve_items(MEAT_JERKY_ITEMS.map(|kind| Identifier::parse(kind.material()).unwrap()))
            .unwrap();
        let original = Tag::List(vec![colored_lore(""), colored_lore("&fExtra saturating!")]);
        let localized = Tag::List(vec![colored_lore(""), colored_lore("&r横扫饥饿!")]);
        for kind in MEAT_JERKY_ITEMS {
            assert_eq!(jerky_lore(kind.id()), Some(original.clone()));
            let stack = kind.stack(&host, 1).unwrap();
            let components = stack.components().unwrap().as_nbt();
            assert_eq!(components.get(&"minecraft:lore".into()), Some(&localized));
        }
    }

    #[test]
    fn paper_jerky_config_validates_each_meat_and_keeps_the_vanilla_food_cap() {
        let default = JERKY_CONFIG.parse::<toml::Table>().unwrap();
        let mut configured = JerkySaturation::default();
        configured.read_config(default.get("items"));
        assert_eq!(configured.0, [6; 6]);

        let options = r#"
[items.BEEF_JERKY]
saturation-level = 9
[items.PORK_JERKY]
saturation-level = 0
[items.CHICKEN_JERKY]
saturation-level = 15
[items.MUTTON_JERKY]
saturation-level = 2147483647
[items.RABBIT_JERKY]
saturation-level = "bad"
[items.FISH_JERKY]
saturation-level = 2147483648
"#
        .parse::<toml::Table>()
        .unwrap();
        configured.read_config(options.get("items"));
        assert_eq!(configured.0, [9, 0, 15, i32::MAX, 6, 6]);

        // Actual Paper FoodData adds cooked-beef nutrition/saturation after the
        // Slimefun handler; these are the resulting food and saturation.
        assert_eq!(saturation_after_dried_meat(19, 12.8, 6), 18.8);
        assert_eq!(saturation_after_dried_meat(19, 12.8, configured.0[0]), 19.0);
        assert_eq!(saturation_after_dried_meat(20, 20.0, configured.0[0]), 20.0);
        assert_eq!(saturation_after_dried_meat(19, 12.8, configured.0[1]), 12.8);
        assert_eq!(saturation_after_dried_meat(7, 7.0, configured.0[3]), 7.0);

        let reload = "[items.BEEF_JERKY]\nsaturation-level = -1"
            .parse::<toml::Table>()
            .unwrap();
        configured.read_config(reload.get("items"));
        assert_eq!(configured.0, [9, 6, 6, 6, 6, 6]);
    }
}
