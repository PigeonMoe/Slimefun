// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use mod_api::{Host, Identifier, ItemStack, ServerHost};

use crate::{
    heated_pressure::{BUCKET_OF_OIL, MAGNESIUM_SALT},
    items::{
        ALUMINUM_BRASS_INGOT, COMPRESSED_CARBON, CORINTHIAN_BRONZE_INGOT, DAMASCUS_STEEL_INGOT,
        DURALUMIN_INGOT, ELECTRIC_MOTOR, GOLD_16K, HARDENED_METAL_INGOT, HEATING_COIL, HeadTexture,
        Kind, NICKEL_INGOT, STEEL_INGOT, item,
    },
    recipes::{CraftingRecipe, Research, Stack},
};

const GENERATOR: HeadTexture = HeadTexture {
    profile: [-1442515976, -1100268200, -1139489874, 993810157],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzkzNDNjZTU4ZGE1NGM3OTkyNGEyYzkzMzFjZmM0MTdmZThjY2JiZWE5YmU0NWE3YWM4NTg2MGE2YzczMCJ9fX0=",
};

item!(
    COAL_GENERATOR,
    "player_head",
    "Coal Generator",
    "red",
    None,
    Some(GENERATOR)
);
item!(
    COAL_GENERATOR_2,
    "player_head",
    "Coal Generator (II)",
    "red",
    None,
    Some(GENERATOR)
);
item!(
    LAVA_GENERATOR,
    "player_head",
    "Lava Generator",
    "dark_red",
    None,
    Some(GENERATOR)
);
item!(
    LAVA_GENERATOR_2,
    "player_head",
    "Lava Generator (II)",
    "dark_red",
    None,
    Some(GENERATOR)
);
item!(
    MAGNESIUM_GENERATOR,
    "player_head",
    "Magnesium-powered Generator",
    "red",
    None,
    Some(GENERATOR)
);
item!(
    COMBUSTION_REACTOR,
    "player_head",
    "Combustion Reactor",
    "red",
    None,
    Some(GENERATOR)
);
item!(
    BIO_REACTOR,
    "lime_terracotta",
    "Bio Reactor",
    "dark_green",
    None,
    None
);
item!(
    STRANGE_NETHER_GOO,
    "purple_dye",
    "Strange Nether Goo",
    "dark_purple",
    None,
    None
);
item!(
    BUCKET_OF_FUEL,
    "player_head",
    "Bucket of Fuel",
    "white",
    None,
    Some(HeadTexture {
        profile: [-2130704526, -216319229, -1462964295, -58088772],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2E4NGRkY2E3NjY3MjViOGI5NzQxM2YyNTljM2Y3NjY4MDcwZjZhZTU1NDgzYTkwYzhlNTUyNTM5NGY5YzA5OSJ9fX0="
    })
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FuelKind {
    Coal,
    Lava,
    Magnesium,
    Bio,
    Combustion,
}

#[derive(Clone, Copy)]
pub(crate) struct Generator {
    pub item: Kind,
    pub title: &'static str,
    pub capacity: u32,
    pub production: u32,
    pub research: &'static Research,
    fuel: FuelKind,
}

pub(crate) fn generator(id: &str) -> Option<&'static Generator> {
    GENERATORS
        .iter()
        .find(|generator| generator.item.id() == id)
}

// Paper SlimefunItemSetup declares the per-operation energy and capacity.
const GENERATORS: &[Generator] = &[
    Generator {
        item: COAL_GENERATOR,
        title: "Coal Generator",
        capacity: 64,
        production: 8,
        research: &COAL,
        fuel: FuelKind::Coal,
    },
    Generator {
        item: COAL_GENERATOR_2,
        title: "Coal Generator (II)",
        capacity: 256,
        production: 15,
        research: &IMPROVED,
        fuel: FuelKind::Coal,
    },
    Generator {
        item: LAVA_GENERATOR,
        title: "Lava Generator",
        capacity: 512,
        production: 10,
        research: &LAVA,
        fuel: FuelKind::Lava,
    },
    Generator {
        item: LAVA_GENERATOR_2,
        title: "Lava Generator (II)",
        capacity: 1024,
        production: 20,
        research: &IMPROVED,
        fuel: FuelKind::Lava,
    },
    Generator {
        item: MAGNESIUM_GENERATOR,
        title: "Magnesium-powered Generator",
        capacity: 128,
        production: 18,
        research: &MAGNESIUM,
        fuel: FuelKind::Magnesium,
    },
    Generator {
        item: BIO_REACTOR,
        title: "Bio Reactor",
        capacity: 128,
        production: 4,
        research: &BIO,
        fuel: FuelKind::Bio,
    },
    Generator {
        item: COMBUSTION_REACTOR,
        title: "Combustion Reactor",
        capacity: 256,
        production: 12,
        research: &COMBUSTION,
        fuel: FuelKind::Combustion,
    },
];

#[derive(Clone, Copy)]
enum FuelIngredient {
    Item(Kind),
    BlockTag(&'static str),
    ItemTag(&'static str),
}

type FuelRecipe = (FuelIngredient, u32);

const fn fuel(id: &'static str, seconds: u32) -> FuelRecipe {
    (FuelIngredient::Item(Kind::Vanilla(id)), seconds)
}

// Paper scans its HashSet of MachineFuel identities before checking the input
// slots. Identity order varies by JVM, so use the subclass declaration order
// and Horizon's ordered tag members for a stable recipe priority.
const COAL_FUELS: &[FuelRecipe] = &[
    fuel("minecraft:coal_block", 80),
    fuel("minecraft:blaze_rod", 12),
    fuel("minecraft:dried_kelp_block", 20),
    (FuelIngredient::ItemTag("minecraft:boats"), 5),
    fuel("minecraft:coal", 8),
    fuel("minecraft:charcoal", 8),
    (FuelIngredient::BlockTag("minecraft:logs"), 4),
    (FuelIngredient::BlockTag("minecraft:planks"), 1),
    (FuelIngredient::BlockTag("minecraft:wooden_slabs"), 1),
    (FuelIngredient::BlockTag("minecraft:wooden_buttons"), 1),
    (FuelIngredient::BlockTag("minecraft:wooden_fences"), 1),
    (FuelIngredient::BlockTag("minecraft:wooden_trapdoors"), 3),
    (
        FuelIngredient::BlockTag("minecraft:wooden_pressure_plates"),
        2,
    ),
    (FuelIngredient::BlockTag("minecraft:wooden_doors"), 2),
    (FuelIngredient::BlockTag("minecraft:standing_signs"), 2),
];

const BIO_FUELS: &[FuelRecipe] = &[
    fuel("minecraft:rotten_flesh", 2),
    fuel("minecraft:spider_eye", 2),
    fuel("minecraft:bone", 2),
    fuel("minecraft:string", 2),
    fuel("minecraft:apple", 3),
    fuel("minecraft:melon_slice", 3),
    fuel("minecraft:melon", 27),
    fuel("minecraft:pumpkin", 3),
    fuel("minecraft:pumpkin_seeds", 3),
    fuel("minecraft:melon_seeds", 3),
    fuel("minecraft:wheat", 3),
    fuel("minecraft:wheat_seeds", 3),
    fuel("minecraft:carrot", 3),
    fuel("minecraft:potato", 3),
    fuel("minecraft:sugar_cane", 3),
    fuel("minecraft:nether_wart", 3),
    fuel("minecraft:red_mushroom", 2),
    fuel("minecraft:brown_mushroom", 2),
    fuel("minecraft:vine", 2),
    fuel("minecraft:cactus", 2),
    fuel("minecraft:lily_pad", 2),
    fuel("minecraft:chorus_fruit", 8),
    fuel("minecraft:kelp", 1),
    fuel("minecraft:dried_kelp", 2),
    fuel("minecraft:dried_kelp_block", 20),
    fuel("minecraft:seagrass", 1),
    fuel("minecraft:sea_pickle", 2),
    fuel("minecraft:bamboo", 1),
    fuel("minecraft:sweet_berries", 2),
    fuel("minecraft:cocoa_beans", 2),
    fuel("minecraft:beetroot", 3),
    fuel("minecraft:beetroot_seeds", 3),
    (FuelIngredient::BlockTag("minecraft:small_flowers"), 1),
    fuel("minecraft:honeycomb", 4),
    fuel("minecraft:honeycomb_block", 40),
    fuel("minecraft:shroomlight", 4),
    fuel("minecraft:crimson_fungus", 2),
    fuel("minecraft:warped_fungus", 2),
    (FuelIngredient::Item(STRANGE_NETHER_GOO), 16),
    fuel("minecraft:glow_berries", 2),
    fuel("minecraft:small_dripleaf", 3),
    fuel("minecraft:big_dripleaf", 3),
    fuel("minecraft:glow_lichen", 2),
    fuel("minecraft:spore_blossom", 20),
    (FuelIngredient::BlockTag("minecraft:leaves"), 1),
    (FuelIngredient::BlockTag("minecraft:saplings"), 1),
    (FuelIngredient::BlockTag("minecraft:corals"), 2),
    (FuelIngredient::BlockTag("minecraft:coral_blocks"), 2),
];

const LAVA_FUELS: &[FuelRecipe] = &[fuel("minecraft:lava_bucket", 40)];
const MAGNESIUM_FUELS: &[FuelRecipe] = &[(FuelIngredient::Item(MAGNESIUM_SALT), 20)];
const COMBUSTION_FUELS: &[FuelRecipe] = &[
    (FuelIngredient::Item(BUCKET_OF_OIL), 30),
    (FuelIngredient::Item(BUCKET_OF_FUEL), 90),
];

#[derive(Clone, Copy)]
struct RegisteredFuel {
    order: (usize, usize),
    seconds: u32,
}

type RegisteredTags = BTreeMap<String, Vec<RegisteredFuel>>;

#[derive(Default)]
pub(crate) struct TagFuels {
    coal: RegisteredTags,
    bio: RegisteredTags,
}

impl TagFuels {
    /// Paper registers material fuel templates at generator construction.
    /// A datapack reload changes the tags but leaves those recipes in place.
    pub(crate) fn register(host: &dyn Host) -> Self {
        let tags = host.tags();
        let members = |ingredient| {
            let id = match ingredient {
                FuelIngredient::BlockTag(id) | FuelIngredient::ItemTag(id) => id,
                FuelIngredient::Item(_) => return Vec::new(),
            };
            let id = Identifier::parse(id).expect("valid vanilla tag");
            let Some(key) = tags.key(&id) else {
                return Vec::new();
            };
            match ingredient {
                FuelIngredient::BlockTag(_) => tags
                    .blocks(key)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|block| block.id(host))
                    .collect(),
                FuelIngredient::ItemTag(_) => tags
                    .items(key)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|item| item.id(host))
                    .collect(),
                FuelIngredient::Item(_) => Vec::new(),
            }
        };
        Self {
            coal: tagged_fuels(COAL_FUELS, members),
            bio: tagged_fuels(BIO_FUELS, members),
        }
    }
}

fn tagged_fuels(
    recipes: &[FuelRecipe],
    members: impl Fn(FuelIngredient) -> Vec<String>,
) -> RegisteredTags {
    let mut fuels = RegisteredTags::new();
    for (recipe, &(ingredient, seconds)) in recipes.iter().enumerate() {
        for (member, id) in members(ingredient).into_iter().enumerate() {
            fuels.entry(id).or_default().push(RegisteredFuel {
                order: (recipe, member),
                seconds,
            });
        }
    }
    fuels
}

pub(crate) struct Fuel {
    pub ticks: u32,
    pub returns_bucket: bool,
    pub order: (usize, usize),
}

impl Generator {
    pub(crate) fn progress_icon(self) -> &'static str {
        if self.fuel == FuelKind::Bio {
            "minecraft:golden_hoe"
        } else {
            "minecraft:flint_and_steel"
        }
    }

    fn recipes(self) -> &'static [FuelRecipe] {
        match self.fuel {
            FuelKind::Coal => COAL_FUELS,
            FuelKind::Bio => BIO_FUELS,
            FuelKind::Lava => LAVA_FUELS,
            FuelKind::Magnesium => MAGNESIUM_FUELS,
            FuelKind::Combustion => COMBUSTION_FUELS,
        }
    }

    fn fuel_tags(self, tagged: &TagFuels) -> Option<&RegisteredTags> {
        match self.fuel {
            FuelKind::Coal => Some(&tagged.coal),
            FuelKind::Bio => Some(&tagged.bio),
            _ => None,
        }
    }

    pub(crate) fn fuel_inputs(self, host: &dyn Host, tagged: &TagFuels) -> Vec<ItemStack> {
        let mut inputs = Vec::new();
        for (recipe, &(ingredient, _)) in self.recipes().iter().enumerate() {
            if let FuelIngredient::Item(kind) = ingredient
                && let Some(stack) = kind.stack(host, 1)
            {
                inputs.push(((recipe, 0), stack));
            }
        }
        if let Some(tags) = self.fuel_tags(tagged) {
            for (id, recipes) in tags {
                let Some(stack) = Identifier::parse(id)
                    .ok()
                    .and_then(|id| host.item_key(&id))
                    .and_then(|key| ItemStack::new(key, 1))
                else {
                    continue;
                };
                inputs.extend(recipes.iter().map(|fuel| (fuel.order, stack.clone())));
            }
        }
        inputs.sort_unstable_by_key(|(order, _)| *order);
        inputs.into_iter().map(|(_, stack)| stack).collect()
    }

    pub(crate) fn fuel(
        self,
        host: &dyn ServerHost,
        tagged: &TagFuels,
        stack: &ItemStack,
    ) -> Option<Fuel> {
        self.lookup_fuel(host, tagged, stack, |kind| {
            crate::android_machine::matches_fuel(host, kind, stack)
        })
    }

    // FuelOperation(MachineFuel) reports the registered input, even when
    // a renamed or legacy stack paid for it. Tag members register one plain
    // material each, resolved from the match rather than a new tag lookup.
    pub(crate) fn registered_input(
        self,
        host: &dyn Host,
        fuel: &Fuel,
        matched: &ItemStack,
    ) -> Option<ItemStack> {
        match self.recipes().get(fuel.order.0)?.0 {
            FuelIngredient::Item(kind) => kind.stack(host, 1),
            FuelIngredient::BlockTag(_) | FuelIngredient::ItemTag(_) => {
                Some(ItemStack::of(matched.item()))
            }
        }
    }

    // The guide only asks about the registered templates from fuel_inputs.
    // It has no server inventory or legacy item metadata to resolve.
    pub(crate) fn preview_fuel(
        self,
        host: &dyn Host,
        tagged: &TagFuels,
        stack: &ItemStack,
    ) -> Option<Fuel> {
        self.lookup_fuel(host, tagged, stack, |kind| kind.matches(host, stack))
    }

    fn lookup_fuel(
        self,
        host: &dyn Host,
        tagged: &TagFuels,
        stack: &ItemStack,
        matches_item: impl Fn(Kind) -> bool,
    ) -> Option<Fuel> {
        let vanilla = crate::auto_crafter::plain_ingredient(host, stack)
            .then(|| stack.item().id(host));
        // The guide keeps each registration. A burn uses the first match.
        let tagged = self
            .fuel_tags(tagged)
            .and_then(|tags| tags.get(vanilla.as_deref()?))
            .and_then(|recipes| recipes.first().copied());
        let item =
            self.recipes()
                .iter()
                .enumerate()
                .find_map(|(recipe, &(ingredient, seconds))| {
                    let matched = match ingredient {
                        FuelIngredient::Item(Kind::Vanilla(id)) => vanilla.as_deref() == Some(id),
                        FuelIngredient::Item(kind) => matches_item(kind),
                        FuelIngredient::BlockTag(_) | FuelIngredient::ItemTag(_) => false,
                    };
                    matched.then_some(RegisteredFuel {
                        order: (recipe, 0),
                        seconds,
                    })
                });
        let first = [item, tagged]
            .into_iter()
            .flatten()
            .min_by_key(|fuel| fuel.order)?;
        Some(Fuel {
            ticks: first.seconds * 2,
            returns_bucket: matches!(self.fuel, FuelKind::Lava | FuelKind::Combustion),
            order: first.order,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::testing::FakeHost;

    #[test]
    fn restored_plain_fuels_match_in_generators_miners_and_androids() {
        use crate::{android_machine, android_program::Tier, industrial_miner};
        use mod_api::{Compound, Tag};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let cases = [
            ("minecraft:coal", 64, "COAL_GENERATOR", Tier::Solid, 16, 8, 16),
            ("minecraft:lava_bucket", 1, "LAVA_GENERATOR", Tier::Liquid, 80, 96, 200),
        ];
        host.registries
            .resolve_items(cases.iter().map(|case| Identifier::parse(case.0).unwrap()))
            .unwrap();
        let tags = TagFuels::default();
        let limit = "minecraft:max_stack_size";
        for (id, max, machine, tier, generator_ticks, miner_ticks, robot_ticks) in cases {
            host.registries.item_component(id, limit, Tag::Int(max));
            let spec = generator(machine).unwrap();
            let liquid = tier == Tier::Liquid;
            let fuel = Kind::Vanilla(id);
            let plain = fuel.stack(&host, 1).unwrap();
            let check = |stack: &ItemStack, expected: bool| {
                for value in [spec.preview_fuel(&host, &tags, stack), spec.fuel(&host, &tags, stack)] {
                    assert_eq!(
                        value.map(|f| (f.ticks, f.returns_bucket)),
                        expected.then_some((generator_ticks, liquid)), "{id}"
                    );
                }
                assert_eq!(industrial_miner::fuel_value(&host, stack, liquid), expected.then_some(miner_ticks));
                assert_eq!(android_machine::fuel_ticks(&host, tier, stack), expected.then_some(robot_ticks));
                assert_eq!(android_machine::matches_fuel(&host, fuel, stack), expected);
            };
            check(&plain, true);
            let mut saved = plain.clone();
            saved.set_components(Compound::from([(limit.into(), Tag::Int(max))])).unwrap();
            check(&saved, true);
            for (key, value) in [
                (limit, Tag::Int(16)),
                ("minecraft:custom_name", Tag::String("Keepsake".into())),
                ("minecraft:custom_data", crate::items::paper_item_data("BATTERY")),
            ] {
                saved.set_components(Compound::from([(key.into(), value)])).unwrap();
                check(&saved, false);
            }
        }
    }

    #[test]
    fn old_paper_fuels_burn_once_for_their_registered_duration_and_return_only_liquid_buckets() {
        use crate::{factory, network_runtime};
        use mod_api::{Compound, HostTransaction, Tag};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let cases = [
            ("COMBUSTION_REACTOR", BUCKET_OF_OIL, 60, true),
            ("COMBUSTION_REACTOR", BUCKET_OF_FUEL, 180, true),
            ("MAGNESIUM_GENERATOR", MAGNESIUM_SALT, 40, false),
            ("BIO_REACTOR", STRANGE_NETHER_GOO, 32, false),
        ];
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                cases
                    .iter()
                    .map(|(_, kind, _, _)| kind.material())
                    .chain(["minecraft:bucket"])
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        for (index, (machine, kind, ticks, bucket)) in cases.into_iter().enumerate() {
            let spec = generator(machine).unwrap();
            let tags = TagFuels::default();
            let mut stack = kind
                .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
                .unwrap_or_else(|| {
                    panic!("unavailable legacy fixture for {machine} {}", kind.id())
                });
            let mut legacy = stack.components().unwrap().as_nbt().clone();
            legacy.remove(&"minecraft:custom_data".into());
            let mut partial = legacy.clone();
            partial.remove(&"minecraft:profile".into());
            partial.remove(&"minecraft:lore".into());
            let mut foreign = legacy.clone();
            foreign.insert(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("BATTERY"),
            );
            for invalid in [partial, foreign] {
                stack.set_components(invalid).unwrap();
                assert!(spec.fuel(&host, &tags, &stack).is_none());
            }
            stack.set_components(legacy).unwrap();
            let level = host.level.level();
            let pos = [index as i32, 64, 3];
            host.level.set_block(pos, spec.item.material());
            if spec.item.material() == "minecraft:player_head" {
                host.level.block_entity(pos);
            }
            network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                machine,
                &toml::Table::new(),
                true,
            );
            let inventory =
                Compound::from([("20".into(), Tag::Compound(stack.to_nbt(&host).unwrap()))]);
            assert!(
                network_runtime::save_fuel_inventory(&mut host, level, pos, machine, inventory),
                "{machine}"
            );
            let poll = |host: &mut FakeHost, charge| {
                host.transaction(|host, _| {
                    factory::generate(host, level, pos, machine, charge, &tags)
                        .map(|(amount, finished)| (amount, finished.is_some()))
                })
                .unwrap()
            };
            assert_eq!(poll(&mut host, 0), (0, false));
            assert_eq!(poll(&mut host, spec.capacity), (0, false));
            for _ in 0..ticks {
                assert_eq!(poll(&mut host, 0), (spec.production, false), "{machine}");
            }
            let (energy, completed) = host
                .transaction(|host, _| factory::generate(host, level, pos, machine, 0, &tags))
                .unwrap();
            assert_eq!(energy, 0);
            assert_eq!(
                completed.unwrap().ingredients,
                [kind.stack(&host, 1).unwrap()]
            );
            let saved = network_runtime::fuel_menu_snapshot(&mut host, level, pos, machine)
                .unwrap()
                .inventory;
            let slot = |key: &str| match saved.get(&key.into()) {
                Some(Tag::Compound(data)) => Some(ItemStack::from_nbt(&host, data).unwrap()),
                _ => None,
            };
            assert_eq!(slot("20"), stack.shrink(1));
            assert_eq!(
                slot("24"),
                bucket.then(|| Kind::Vanilla("minecraft:bucket").stack(&host, 1).unwrap())
            );
            assert_eq!(slot("25"), None);
        }
    }

    #[test]
    fn first_registered_group_preserves_member_order_and_overlapping_duration() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:spruce_log",
                    "minecraft:oak_log",
                    "minecraft:coal_block",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let tagged = TagFuels {
            coal: tagged_fuels(COAL_FUELS, |ingredient| {
                let members: &[&str] = match ingredient {
                    FuelIngredient::BlockTag("minecraft:logs") => &[
                        "minecraft:spruce_log",
                        "minecraft:oak_log",
                        "minecraft:coal_block",
                    ],
                    FuelIngredient::BlockTag("minecraft:planks") => &["minecraft:oak_log"],
                    _ => &[],
                };
                members.iter().map(|id| (*id).into()).collect()
            }),
            ..TagFuels::default()
        };
        let coal = generator("COAL_GENERATOR_2").unwrap();
        let lookup = |id| {
            let stack = Kind::Vanilla(id).stack(&host, 3).unwrap();
            let fuel = coal.fuel(&host, &tagged, &stack).unwrap();
            assert_eq!(
                coal.registered_input(&host, &fuel, &stack),
                Kind::Vanilla(id).stack(&host, 1)
            );
            fuel
        };
        let (spruce, oak, block) = (
            lookup("minecraft:spruce_log"),
            lookup("minecraft:oak_log"),
            lookup("minecraft:coal_block"),
        );
        assert_eq!((spruce.ticks, oak.ticks, block.ticks), (8, 8, 160));
        assert!(block.order < spruce.order && spruce.order < oak.order);

        // FakeHost's current tags are empty. The guide still lists the
        // original registrations in order, including overlapping entries.
        let display = |tags| {
            coal.fuel_inputs(&host, tags)
                .into_iter()
                .map(|stack| stack.item().id(&host))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            display(&tagged),
            [
                "minecraft:coal_block",
                "minecraft:spruce_log",
                "minecraft:oak_log",
                "minecraft:coal_block",
                "minecraft:oak_log",
            ]
        );
        assert_eq!(
            display(&TagFuels::register(&host)),
            ["minecraft:coal_block"]
        );
    }
}

const COAL: Research = Research {
    id: "coal_generator",
    name: "Coal Generator",
    cost: 14,
};
const LAVA: Research = Research {
    id: "lava_generator",
    name: "Lava Generator",
    cost: 16,
};
const BIO: Research = Research {
    id: "bio_reactor",
    name: "Bio-Reactor",
    cost: 18,
};
const MAGNESIUM: Research = Research {
    id: "magnesium_generator",
    name: "Power from Magnesium",
    cost: 20,
};
const COMBUSTION: Research = Research {
    id: "combustion_reactor",
    name: "Combustion Reactor",
    cost: 38,
};
const IMPROVED: Research = Research {
    id: "improved_generators",
    name: "Improved Generators",
    cost: 24,
};

pub(crate) const RESEARCHES: &[Research] = &[COAL, LAVA, BIO, MAGNESIUM, COMBUSTION, IMPROVED];

macro_rules! craft {
    ($result:ident, $research:ident; $($input:expr),+ $(,)?) => {
        CraftingRecipe {
            inputs: [$($input),+],
            output: Stack { kind: $result, count: 1 },
            research: &$research,
        }
    };
}

const fn v(id: &'static str) -> Option<Kind> {
    Some(Kind::Vanilla(id))
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft!(COAL_GENERATOR, COAL;
        Some(HEATING_COIL), v("minecraft:furnace"), Some(HEATING_COIL),
        Some(NICKEL_INGOT), Some(ELECTRIC_MOTOR), Some(NICKEL_INGOT),
        None, Some(NICKEL_INGOT), None
    ),
    craft!(COAL_GENERATOR_2, IMPROVED;
        v("minecraft:magma_block"), Some(HEATING_COIL), v("minecraft:magma_block"),
        Some(HARDENED_METAL_INGOT), Some(COAL_GENERATOR), Some(HARDENED_METAL_INGOT),
        None, Some(ELECTRIC_MOTOR), None
    ),
    craft!(BIO_REACTOR, BIO;
        Some(HEATING_COIL), Some(crate::composter::COMPOSTER), Some(HEATING_COIL),
        Some(ALUMINUM_BRASS_INGOT), Some(ELECTRIC_MOTOR), Some(ALUMINUM_BRASS_INGOT),
        None, Some(ALUMINUM_BRASS_INGOT), None
    ),
    craft!(MAGNESIUM_GENERATOR, MAGNESIUM;
        None, Some(ELECTRIC_MOTOR), None,
        Some(COMPRESSED_CARBON), v("minecraft:water_bucket"), Some(COMPRESSED_CARBON),
        Some(DURALUMIN_INGOT), Some(DURALUMIN_INGOT), Some(DURALUMIN_INGOT)
    ),
    craft!(LAVA_GENERATOR, LAVA;
        None, Some(GOLD_16K), None,
        Some(DAMASCUS_STEEL_INGOT), Some(ELECTRIC_MOTOR), Some(DAMASCUS_STEEL_INGOT),
        Some(HEATING_COIL), Some(DAMASCUS_STEEL_INGOT), Some(HEATING_COIL)
    ),
    craft!(LAVA_GENERATOR_2, IMPROVED;
        Some(CORINTHIAN_BRONZE_INGOT), Some(CORINTHIAN_BRONZE_INGOT), Some(CORINTHIAN_BRONZE_INGOT),
        Some(COMPRESSED_CARBON), Some(LAVA_GENERATOR), Some(COMPRESSED_CARBON),
        Some(HEATING_COIL), Some(COMPRESSED_CARBON), Some(HEATING_COIL)
    ),
    craft!(COMBUSTION_REACTOR, COMBUSTION;
        None, Some(STEEL_INGOT), None,
        Some(STEEL_INGOT), Some(ELECTRIC_MOTOR), Some(STEEL_INGOT),
        Some(HEATING_COIL), Some(STEEL_INGOT), Some(HEATING_COIL)
    ),
];
