// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, BlockDropsEvent, BlockEntityRef, Compound,
    Holder, Host, HostSide, HostTransaction, InteractionResult, ItemPart, ItemStack, LevelHost,
    LevelRef, OnBlockPlacedByEvent, ServerHost, Tag, Text, UseOnEvent,
};

use crate::{
    advanced_processing::{Family, Machine, Plan, plan},
    items::{
        BILLON_INGOT, DAMASCUS_STEEL_INGOT, ELECTRIC_MOTOR, ELECTRO_MAGNET, HARDENED_METAL_INGOT,
        HeadTexture, Kind, REINFORCED_ALLOY_INGOT, SALT, SILVER_INGOT, SMALL_CAPACITOR, TIN_INGOT,
        item,
    },
    medical::HEAVY_CREAM,
    network_recipes::MEDIUM_CAPACITOR,
    recipes::{CraftingRecipe, INGREDIENTS_AND_CHEESE, Research, Stack},
    research,
};

const EMPTY_CAN_SKIN: HeadTexture = HeadTexture {
    profile: [-1830501148, -700106553, -1775432466, -858511153],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzk0ZGE5N2YwODBlMzk1Yjg0MmM0Y2M4MmE4NDA4MjNkNGRiZDhjYTY4OGEyMDY4NTNlNTc4M2U0YmZkYzAxMiJ9fX0=",
};
const FILLED_CAN_SKIN: HeadTexture = HeadTexture {
    profile: [-964490542, -627163557, -1928828027, 1840099870],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2I0MzllM2Y1YWNiZWU5YmU0YzQyNTkyODlkNmQ5ZjM1YzYzNWZmYTY2MTExNDY4N2IzZWE2ZGRhOGM3OSJ9fX0=",
};

item!(
    CAN,
    "player_head",
    "Tin Can",
    "white",
    None,
    Some(EMPTY_CAN_SKIN)
);
item!(
    CHEESE,
    "player_head",
    "Cheese",
    "white",
    None,
    Some(HeadTexture {
        profile: [1572421042, 286602775, -1346730702, -80625394],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvMzRmZWJiYzE1ZDFkNGNjNjJiZWRjNWQ3YTJiNmYwZjQ2Y2Q1YjA2OTZhODg0ZGU3NWUyODllMzVjYmI1M2EwIn19fQ==",
    })
);
item!(
    BUTTER,
    "player_head",
    "Butter",
    "white",
    None,
    Some(HeadTexture {
        profile: [-1901572948, -172215052, -1347621804, 527753420],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvYjY2YjE5ZjdkNjM1ZDAzNDczODkxZGYzMzAxN2M1NDkzNjMyMDlhOGY2MzI4YTg1NDJjMjEzZDA4NTI1ZSJ9fX0=",
    })
);
item!(
    FOOD_FABRICATOR,
    "green_stained_glass",
    "Food Fabricator",
    "red",
    None,
    None
);
item!(
    FOOD_FABRICATOR_2,
    "green_stained_glass",
    "Food Fabricator (II)",
    "red",
    None,
    None
);
item!(
    FOOD_COMPOSTER,
    "green_terracotta",
    "Food Composter",
    "red",
    None,
    None
);
item!(
    FOOD_COMPOSTER_2,
    "green_terracotta",
    "Food Composter (II)",
    "red",
    None,
    None
);

#[derive(Clone, Copy)]
pub(crate) struct Produce {
    pub crop: Kind,
    pub food: Kind,
    pub fertilizer: Kind,
    content: &'static str,
}

macro_rules! produce {
    ($item:literal, $food:ident, $fertilizer:ident, $label:literal) => {{
        item!(
            $food,
            "player_head",
            "Organic Food",
            "green",
            None,
            Some(FILLED_CAN_SKIN)
        );
        item!(
            $fertilizer,
            "player_head",
            "Organic Fertilizer",
            "green",
            None,
            Some(FILLED_CAN_SKIN)
        );
        Produce {
            crop: Kind::Vanilla(concat!("minecraft:", $item)),
            food: $food,
            fertilizer: $fertilizer,
            content: $label,
        }
    }};
}

pub(crate) const WHEAT: Produce = produce!("wheat", ORGANIC_FOOD_WHEAT, FERTILIZER_WHEAT, "Wheat");

// The Fabricator and Composter register the same crops in the same order.
pub(crate) const PRODUCE: &[Produce] = &[
    WHEAT,
    produce!("carrot", ORGANIC_FOOD_CARROT, FERTILIZER_CARROT, "Carrots"),
    produce!("potato", ORGANIC_FOOD_POTATO, FERTILIZER_POTATO, "Potatoes"),
    produce!("wheat_seeds", ORGANIC_FOOD_SEEDS, FERTILIZER_SEEDS, "Seeds"),
    produce!(
        "beetroot",
        ORGANIC_FOOD_BEETROOT,
        FERTILIZER_BEETROOT,
        "Beetroot"
    ),
    produce!("melon_slice", ORGANIC_FOOD_MELON, FERTILIZER_MELON, "Melon"),
    produce!("apple", ORGANIC_FOOD_APPLE, FERTILIZER_APPLE, "Apple"),
    produce!(
        "dried_kelp",
        ORGANIC_FOOD_KELP,
        FERTILIZER_KELP,
        "Dried Kelp"
    ),
    produce!(
        "cocoa_beans",
        ORGANIC_FOOD_COCOA,
        FERTILIZER_COCOA,
        "Cocoa Beans"
    ),
    produce!(
        "sweet_berries",
        ORGANIC_FOOD_SWEET_BERRIES,
        FERTILIZER_SWEET_BERRIES,
        "Sweet Berries"
    ),
    produce!(
        "seagrass",
        ORGANIC_FOOD_SEAGRASS,
        FERTILIZER_SEAGRASS,
        "Seagrass"
    ),
];

pub(crate) fn lore(id: &str) -> Option<Tag> {
    if !id.starts_with("ORGANIC_FOOD_") && !id.starts_with("FERTILIZER_") {
        return None;
    }
    let variant = PRODUCE
        .iter()
        .find(|row| row.food.id() == id || row.fertilizer.id() == id)?;
    let content = if id == "FERTILIZER_COCOA" {
        "Cocoa beans"
    } else {
        variant.content
    };
    Some(Tag::List(vec![Tag::compound([
        ("text", Tag::String("Content: ".into())),
        ("color", Tag::String("gray".into())),
        ("italic", Tag::Byte(0)),
        (
            "extra",
            Tag::List(vec![Tag::compound([
                ("text", Tag::String(content.into())),
                ("color", Tag::String("blue".into())),
            ])]),
        ),
    ])]))
}

pub(crate) fn product(id: &str) -> Option<(Kind, &'static Research)> {
    if id.starts_with("ORGANIC_FOOD_") {
        PRODUCE
            .iter()
            .find(|produce| produce.food.id() == id)
            .map(|produce| (produce.food, &ORGANIC_FOOD))
    } else if id.starts_with("FERTILIZER_") {
        PRODUCE
            .iter()
            .find(|produce| produce.fertilizer.id() == id)
            .map(|produce| (produce.fertilizer, &ORGANIC_FERTILIZER))
    } else {
        None
    }
}

static PLACED_PRODUCE: AttachmentType<String> = AttachmentType {
    namespace: "slimefun",
    name: "placed_produce",
    default: String::new,
    codec: Some(AttachmentCodec {
        encode: |id| {
            Ok(Compound::from([(
                "id".into(),
                Tag::String(id.as_str().into()),
            )]))
        },
        decode: |data| {
            saved_product(data)
                .map(|kind| kind.id().to_owned())
                .ok_or(AttachmentError::Decode)
        },
    }),
    copy_on_death: false,
    sync: false,
};

fn saved_product(data: &Compound) -> Option<Kind> {
    let Tag::String(id) = data.get(&"id".into())? else {
        return None;
    };
    product(&id.to_string().ok()?).map(|(kind, _)| kind)
}

pub(crate) fn is_placed_product(id: &str) -> bool {
    product(id).is_some()
}

// A Block Placer has no acting player. Its original item identifies the
// product, while an imported skull must still pass paper_marker_needed.
pub(crate) fn place_product(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    stack: &ItemStack,
) -> bool {
    let Some((kind, _)) = crate::items::item_id(stack).as_deref().and_then(product) else {
        return false;
    };
    kind.matches(host, stack)
        && level.in_place(host)
        && level
            .block(host, pos)
            .is_some_and(|block| block.id(host) == kind.material())
        && PLACED_PRODUCE
            .set(host, Holder::BlockEntity(pos), kind.id().to_owned())
            .is_ok()
}

// Inventory-bearing network devices and organic products can share the same
// vanilla skull. Only an absent Paper identity may fall back to BlockStorage.
pub(crate) fn matching_paper_skull(id: &str, skull: &Compound) -> Result<bool, &'static str> {
    let paper = match skull.get(&"PublicBukkitValues".into()) {
        Some(Tag::Compound(data)) => data.get(&"slimefun:slimefun_block".into()),
        None => None,
        Some(_) => return Err("The Paper skull's persistent block data is malformed."),
    };
    if let Some(value) = paper {
        let Tag::String(value) = value else {
            return Err("The Paper skull's Slimefun block ID is malformed.");
        };
        if value.to_string().ok().as_deref() != Some(id) {
            return Err("The Paper skull's Slimefun block ID does not match the archived record.");
        }
    }
    Ok(paper.is_some())
}

fn paper_marker_needed(
    id: &str,
    skull: &Compound,
    native: Option<&Compound>,
) -> Result<bool, &'static str> {
    let identified = matching_paper_skull(id, skull)?;
    if let Some(native) = native {
        if saved_product(native).is_some_and(|kind| kind.id() == id) {
            return Ok(false);
        }
        return Err("The skull already has a different saved Slimefun product identity.");
    }
    if !identified {
        return Err(
            "The skull lacks a Paper block ID. For a confirmed blank Block Placer product only, use /sf storage restore-placed-product <dimension> <x> <y> <z> <product>.",
        );
    }
    Ok(true)
}

fn validate_paper_product_archive(row: &toml::Table) -> Result<(), &'static str> {
    if row.contains_key("paper_inventory")
        || row.contains_key("paper_items")
        || !matches!(
            row.get("inventory_slots"),
            None | Some(toml::Value::Integer(0))
        )
    {
        return Err(
            "Organic Food and Fertilizer have no menu. The Paper inventory remains archived.",
        );
    }
    Ok(())
}

// The snapshot API also returns None when the saved envelope is damaged.
// Do not overwrite an attachment that still exists but cannot be inspected.
pub(crate) fn checked_product_marker(
    host: &mut dyn ServerHost,
    pos: [i32; 3],
    entity: BlockEntityRef,
) -> Result<Option<Compound>, &'static str> {
    let marker =
        host.block_entity_saved_attachment(entity, PLACED_PRODUCE.namespace, PLACED_PRODUCE.name);
    if marker.is_none()
        && PLACED_PRODUCE
            .has(host, Holder::BlockEntity(pos))
            .map_err(|_| "Could not check the saved product marker.")?
    {
        return Err("The saved product marker could not be read.");
    }
    Ok(marker)
}

// BlockPlacer.placeSlimefunBlock only sets the material and writes the ID
// to BlockStorage. There is no PDC in this specific Paper placement path.
// Never infer this origin from an arbitrary blank head in a batch import.
pub(crate) fn restore_placed_product(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    id: &str,
    row: &toml::Table,
) -> Result<String, String> {
    if !is_placed_product(id)
        || row.len() != 2
        || crate::storage::coordinates(row) != Some(pos)
        || !row
            .get("metadata")
            .and_then(toml::Value::as_table)
            .is_some_and(|metadata| {
                metadata.len() == 1 && metadata.get("id").and_then(toml::Value::as_str) == Some(id)
            })
    {
        return Err(
            "A Block Placer product requires a single Paper ID with no extra data or menu.".into(),
        );
    }
    host.transaction(|host, _| {
        if !level.in_place(host)
            || !level.is_loaded(host, pos)
            || !level.block(host, pos).is_some_and(|block| block.id(host) == "minecraft:player_head")
        {
            return Err("Load the original standing player head in the active dimension first.".into());
        }
        let entity = host.block_entity(level, pos).ok_or("The original skull is unavailable.")?;
        let data = entity.data(host).ok_or("Could not read the original skull.")?;
        if !(data.is_empty()
            || (data.len() == 1
                && matches!(data.get(&"components".into()), Some(Tag::Compound(parts)) if parts.is_empty())))
        {
            return Err("Only a blank Block Placer head can be confirmed. The existing skull has saved data.".into());
        }
        check_other_devices(host, level, pos)?;
        let native = checked_product_marker(host, pos, entity)?;
        if let Some(marker) = &native
            && (marker.len() != 1 || saved_product(marker).is_none_or(|kind| kind.id() != id))
        {
            return Err("The skull already carries a different Slimefun product identity.".into());
        }
        if !crate::storage::record_placed_product(host, pos, id, native.is_some())? {
            return Ok(format!("{id} was already restored."));
        }
        save_product(host, pos, id)
    })
}

fn check_other_devices(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
) -> Result<(), &'static str> {
    if crate::network_runtime::has_network_attachment(host, pos)?
        || crate::network_runtime::has_block_marker(host, level, pos)
    {
        return Err("The skull already carries another Slimefun block identity.");
    }
    Ok(())
}

pub(crate) fn restore_paper(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    id: &str,
    row: &toml::Table,
) -> Result<String, String> {
    let (kind, _) = product(id).ok_or("Unknown Organic Food or Fertilizer variant.")?;
    validate_paper_product_archive(row)?;
    if !level.in_place(host) || !level.is_loaded(host, pos) {
        return Err("Load the Paper organic product skull in the active dimension first.".into());
    }
    if !level.block(host, pos).is_some_and(|block| {
        matches!(
            block.id(host).as_str(),
            "minecraft:player_head" | "minecraft:player_wall_head"
        )
    }) {
        return Err("The archived organic product needs its existing player skull.".into());
    }
    let entity = host
        .block_entity(level, pos)
        .ok_or("The existing skull data is unavailable.")?;
    let data = entity
        .data(host)
        .ok_or("The existing skull data could not be read.")?;
    let native = checked_product_marker(host, pos, entity)?;
    let needs_marker = paper_marker_needed(kind.id(), &data, native.as_ref())?;
    check_other_devices(host, level, pos)?;
    if !needs_marker {
        return Ok(format!("{id} was already restored."));
    }
    save_product(host, pos, id)
}

fn save_product(host: &mut dyn ServerHost, pos: [i32; 3], id: &str) -> Result<String, String> {
    PLACED_PRODUCE
        .set(host, Holder::BlockEntity(pos), id.to_owned())
        .map_err(|error| format!("Could not save the Paper organic product identity: {error:?}"))?;
    Ok(format!(
        "Restored {id} without replacing the existing skull."
    ))
}

pub(crate) struct Placement;

#[mod_api::horizon_part]
impl ItemPart for Placement {
    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        let id = crate::items::item_id(event.stack)?;
        if id == CAN.id() {
            return Some(InteractionResult::Fail);
        }
        let (kind, unlock) = product(&id)?;
        let HostSide::Server(host) = host else {
            return None;
        };
        let player = host.player(event.player)?;
        if kind.matches(host, event.stack) && !research::can_use(host, player, unlock) {
            let message = format!("Unlock {} with /sf research {}.", unlock.name, unlock.id);
            let _ = player.tell(host, Text::literal(message));
            return Some(InteractionResult::Fail);
        }
        None
    }

    fn on_block_placed_by(&self, host: &mut dyn ServerHost, event: &mut OnBlockPlacedByEvent<'_>) {
        if let Some(player) = event.placer
            && let Some(id) = crate::items::item_id(event.stack)
            && let Some((kind, unlock)) = product(&id)
            && kind.matches(host, event.stack)
            && research::can_use(host, player, unlock)
        {
            let _ = PLACED_PRODUCE.set(host, Holder::BlockEntity(event.pos), id);
        }
    }
}

fn placed(level: &dyn LevelHost, entity: BlockEntityRef) -> Option<Kind> {
    level
        .block_entity_saved_attachment(entity, PLACED_PRODUCE.namespace, PLACED_PRODUCE.name)
        .as_ref()
        .and_then(saved_product)
}

pub(crate) fn marked(level: &dyn LevelHost, entity: BlockEntityRef) -> bool {
    placed(level, entity).is_some()
}

pub(crate) fn live_marker(host: &dyn Host, entity: BlockEntityRef) -> bool {
    live_kind(host, entity).is_some()
}

pub(crate) fn live_kind(host: &dyn Host, entity: BlockEntityRef) -> Option<Kind> {
    host.block_entity_saved_attachment(entity, PLACED_PRODUCE.namespace, PLACED_PRODUCE.name)
        .as_ref()
        .and_then(saved_product)
}

pub(crate) fn has_saved_marker(read: impl FnOnce(&str, &str) -> Option<Compound>) -> bool {
    read(PLACED_PRODUCE.namespace, PLACED_PRODUCE.name)
        .as_ref()
        .and_then(saved_product)
        .is_some()
}

pub(crate) fn restore_drop(
    level: &dyn LevelHost,
    event: &mut BlockDropsEvent<'_>,
    shell: crate::block_drops::Shell,
) {
    if let Some(kind) = event.block_entity.and_then(|entity| placed(level, entity)) {
        shell.restore(level, event, kind);
    }
}

pub(crate) const FIRST_AID: Research = Research {
    id: "first_aid",
    name: "First Aid",
    cost: 2,
};
const ORGANIC_FOOD: Research = Research {
    id: "organic_food",
    name: "Organic Food",
    cost: 25,
};
const ORGANIC_FERTILIZER: Research = Research {
    id: "organic_fertilizer",
    name: "Organic Fertilizer",
    cost: 36,
};
const BETTER_FABRICATION: Research = Research {
    id: "better_food_fabricator",
    name: "Upgraded Food Fabrication",
    cost: 28,
};

pub(crate) const RESEARCHES: &[Research] = &[
    FIRST_AID,
    ORGANIC_FOOD,
    ORGANIC_FERTILIZER,
    BETTER_FABRICATION,
];

pub(crate) const MACHINES: &[Machine] = &[
    Machine {
        item: FOOD_FABRICATOR,
        title: "Food Fabricator",
        family: Family::FoodFabricator,
        capacity: 256,
        cost: 7,
        speed: 1,
        research: &ORGANIC_FOOD,
    },
    Machine {
        item: FOOD_FABRICATOR_2,
        title: "Food Fabricator (II)",
        family: Family::FoodFabricator,
        capacity: 512,
        cost: 24,
        speed: 6,
        research: &BETTER_FABRICATION,
    },
    Machine {
        item: FOOD_COMPOSTER,
        title: "Food Composter",
        family: Family::FoodComposter,
        capacity: 256,
        cost: 8,
        speed: 1,
        research: &ORGANIC_FERTILIZER,
    },
    Machine {
        item: FOOD_COMPOSTER_2,
        title: "Food Composter (II)",
        family: Family::FoodComposter,
        capacity: 512,
        cost: 26,
        speed: 10,
        research: &BETTER_FABRICATION,
    },
];

const fn stack(kind: Kind, count: u32) -> Stack {
    Stack { kind, count }
}

const fn craft(
    output: Stack,
    research: &'static Research,
    inputs: [Option<Kind>; 9],
) -> CraftingRecipe {
    CraftingRecipe {
        output,
        research,
        inputs,
    }
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft(
        stack(CAN, 8),
        &FIRST_AID,
        [
            Some(TIN_INGOT),
            Some(TIN_INGOT),
            Some(TIN_INGOT),
            Some(TIN_INGOT),
            None,
            Some(TIN_INGOT),
            Some(TIN_INGOT),
            Some(TIN_INGOT),
            Some(TIN_INGOT),
        ],
    ),
    craft(
        stack(FOOD_FABRICATOR, 1),
        &ORGANIC_FOOD,
        [
            Some(BILLON_INGOT),
            Some(SILVER_INGOT),
            Some(BILLON_INGOT),
            Some(CAN),
            Some(SMALL_CAPACITOR),
            Some(CAN),
            None,
            Some(ELECTRIC_MOTOR),
            None,
        ],
    ),
    craft(
        stack(FOOD_COMPOSTER, 1),
        &ORGANIC_FERTILIZER,
        [
            Some(DAMASCUS_STEEL_INGOT),
            Some(FOOD_FABRICATOR),
            Some(DAMASCUS_STEEL_INGOT),
            Some(CAN),
            Some(MEDIUM_CAPACITOR),
            Some(CAN),
            None,
            Some(ELECTRIC_MOTOR),
            None,
        ],
    ),
    craft(
        stack(FOOD_FABRICATOR_2, 1),
        &BETTER_FABRICATION,
        [
            Some(HARDENED_METAL_INGOT),
            Some(REINFORCED_ALLOY_INGOT),
            Some(HARDENED_METAL_INGOT),
            Some(ELECTRIC_MOTOR),
            Some(FOOD_FABRICATOR),
            Some(ELECTRIC_MOTOR),
            None,
            Some(ELECTRO_MAGNET),
            None,
        ],
    ),
    craft(
        stack(FOOD_COMPOSTER_2, 1),
        &BETTER_FABRICATION,
        [
            Some(HARDENED_METAL_INGOT),
            Some(REINFORCED_ALLOY_INGOT),
            Some(HARDENED_METAL_INGOT),
            Some(ELECTRIC_MOTOR),
            Some(FOOD_COMPOSTER),
            Some(ELECTRIC_MOTOR),
            None,
            Some(ELECTRO_MAGNET),
            None,
        ],
    ),
    craft(
        stack(CHEESE, 1),
        &INGREDIENTS_AND_CHEESE,
        [
            Some(Kind::Vanilla("minecraft:milk_bucket")),
            Some(SALT),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    ),
    craft(
        stack(BUTTER, 1),
        &INGREDIENTS_AND_CHEESE,
        [Some(HEAVY_CREAM), Some(SALT), None, None, None, None, None, None, None],
    ),
];

pub(crate) fn next(
    host: &dyn ServerHost,
    machine: &Machine,
    inputs: &[Option<ItemStack>],
) -> Option<Plan> {
    match machine.family {
        Family::FoodFabricator => PRODUCE.iter().find_map(|produce| {
            plan(
                host,
                inputs,
                &[stack(CAN, 1), stack(produce.crop, 1)],
                &[stack(produce.food, 2)],
                24 / machine.speed,
            )
        }),
        Family::FoodComposter => PRODUCE.iter().find_map(|produce| {
            plan(
                host,
                inputs,
                &[stack(produce.food, 1)],
                &[stack(produce.fertilizer, 2)],
                60 / machine.speed,
            )
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use mod_api::{Identifier, testing::FakeHost};

    use super::*;

    #[test]
    fn cheese_and_butter_use_the_paper_slots_salt_and_the_original_item_carrier() {
        for (kind, dairy) in [
            (CHEESE, Kind::Vanilla("minecraft:milk_bucket")),
            (BUTTER, HEAVY_CREAM),
        ] {
            let recipe = CRAFTING.iter().find(|recipe| recipe.output.kind == kind).unwrap();
            assert_eq!(recipe.inputs[0..2], [Some(dairy), Some(SALT)]);
            assert!(recipe.inputs[2..].iter().all(Option::is_none));
            assert_eq!(recipe.output.count, 1);
            assert_eq!(recipe.research.id, "ingredients_and_cheese");
            assert_eq!(crate::items::network_item(kind.id()), Some(kind));
            assert_eq!(
                crate::networks::Component::for_item(kind.id()),
                Some(crate::networks::Component::IngredientHead)
            );
            assert_eq!(kind.material(), "minecraft:player_head");
        }
    }

    #[test]
    fn fabricators_and_composters_preserve_all_paper_variants_and_batch_sizes() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                std::iter::once(CAN)
                    .chain(PRODUCE.iter().map(|produce| produce.crop))
                    .map(|item| Identifier::parse(item.material()).unwrap()),
            )
            .unwrap();
        assert_eq!(PRODUCE.len(), 11);
        let fab = crate::advanced_processing::machine("FOOD_FABRICATOR_2").unwrap();
        let comp = crate::advanced_processing::machine("FOOD_COMPOSTER_2").unwrap();
        let can = CAN.stack(&host, 14).unwrap();
        assert_eq!(
            (fab.capacity, fab.cost, comp.capacity, comp.cost),
            (512, 24, 512, 26)
        );

        for produce in PRODUCE {
            let crop = produce.crop.stack(&host, 3);
            assert!(next(&host, fab, &[crop.clone(), None]).is_none());
            let fabricated = next(&host, fab, &[crop, Some(can.clone())]).unwrap();
            assert_eq!(fabricated.work_ticks, 4);
            assert_eq!(
                fabricated
                    .consumed
                    .iter()
                    .map(|(slot, _, count)| (*slot, *count))
                    .collect::<Vec<_>>(),
                [(1, 1), (0, 1)]
            );
            let food = &fabricated.outputs[0];
            assert!(produce.food.matches(&host, food));
            assert_eq!(food.count(), 2);
            let parts = food.components().unwrap().as_nbt();
            assert_eq!(
                parts.get(&"minecraft:custom_name".into()),
                Some(&crate::hologram_projector::colored_lore("&a有机食物")),
            );
            let Some(Tag::List(lines)) = parts.get(&"minecraft:lore".into()) else {
                panic!("missing ingredient description");
            };
            assert!(crate::network_runtime::paper_text(&lines[0]).unwrap().contains("内含"));
            if produce.food == WHEAT.food {
                assert_eq!(
                    lines[0],
                    crate::hologram_projector::colored_lore("&7内含 &9小麦"),
                );
            }
            let composted = next(&host, comp, &[None, Some(food.clone())]).unwrap();
            assert_eq!(composted.work_ticks, 6);
            assert_eq!((composted.consumed[0].0, composted.consumed[0].2), (1, 1));
            assert!(produce.fertilizer.matches(&host, &composted.outputs[0]));
            assert_eq!(composted.outputs[0].count(), 2);
            assert!(next(&host, comp, &[Some(composted.outputs[0].clone()), None]).is_none());
        }
    }

    #[test]
    fn restored_cans_and_food_require_their_original_textures_and_recipe_metadata() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [CAN, WHEAT.crop].map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let fab = crate::advanced_processing::machine("FOOD_FABRICATOR_2").unwrap();
        let comp = crate::advanced_processing::machine("FOOD_COMPOSTER_2").unwrap();
        let legacy = |kind: Kind| {
            let mut stack = kind
                .guide_stack(&host, 3, crate::guide::Language::ENGLISH)
                .unwrap();
            let mut patch = stack.components().unwrap().as_nbt().clone();
            patch.remove(&"minecraft:custom_data".into());
            stack.set_components(patch).unwrap();
            stack
        };
        let can = legacy(CAN);
        let wheat = WHEAT.crop.stack(&host, 2).unwrap();
        let fabricate = |tin| next(&host, fab, &[Some(wheat.clone()), Some(tin)]);
        let run = fabricate(can.clone()).unwrap();
        assert_eq!(run.consumed, [(1, can.clone(), 1), (0, wheat, 1)]);
        assert_eq!(run.outputs, [WHEAT.food.stack(&host, 2).unwrap()]);
        assert_eq!(run.work_ticks, 4);

        // Every filled can uses one skin and display name. The content lore
        // still selects its own fertilizer, even for a late recipe.
        for produce in PRODUCE {
            let food = legacy(produce.food);
            let plan = next(&host, comp, &[None, Some(food.clone())]).unwrap();
            assert_eq!(plan.consumed, [(1, food, 1)]);
            assert_eq!(plan.outputs, [produce.fertilizer.stack(&host, 2).unwrap()]);
            assert_eq!(plan.work_ticks, 6);
        }
        let filled = legacy(WHEAT.food);
        for (kind, input, other) in [(fab, &can, &filled), (comp, &filled, &can)] {
            for case in [
                "renamed",
                "texture",
                "missing",
                "foreign",
                "malformed",
                "model",
            ] {
                let mut changed = input.clone();
                let mut patch = input.components().unwrap().as_nbt().clone();
                match case {
                    "renamed" => {
                        patch.insert("minecraft:custom_name".into(), Tag::String("Other".into()));
                    }
                    "texture" => {
                        let profile = other
                            .components()
                            .unwrap()
                            .as_nbt()
                            .get(&"minecraft:profile".into())
                            .unwrap()
                            .clone();
                        patch.insert("minecraft:profile".into(), profile);
                    }
                    "missing" => {
                        patch.remove(&"minecraft:profile".into());
                    }
                    "foreign" => {
                        patch.insert(
                            "minecraft:custom_data".into(),
                            crate::items::paper_item_data("BATTERY"),
                        );
                    }
                    "malformed" => {
                        patch.insert(
                            "minecraft:custom_data".into(),
                            Tag::compound([(
                                "PublicBukkitValues",
                                Tag::compound([(crate::items::ID_KEY, Tag::Int(42))]),
                            )]),
                        );
                    }
                    _ => {
                        patch.insert("minecraft:custom_model_data".into(), Tag::Int(99));
                    }
                }
                changed.set_components(patch).unwrap();
                assert!(
                    next(&host, kind, &[Some(changed), WHEAT.crop.stack(&host, 1)]).is_none(),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn fabricators_accept_plain_restored_crops_but_not_changed_components() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [CAN, WHEAT.crop].map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component(WHEAT.crop.material(), limit, Tag::Int(64));
        let machine = crate::advanced_processing::machine("FOOD_FABRICATOR").unwrap();
        let mut crop = WHEAT.crop.stack(&host, 4).unwrap();
        let run = |crop| next(&host, machine, &[CAN.stack(&host, 1), Some(crop)]);
        crop.set_components(Compound::from([(limit.into(), Tag::Int(64))]))
            .unwrap();
        let batch = run(crop.clone()).unwrap();
        assert_eq!(batch.consumed[1], (1, crop.clone(), 1));
        assert_eq!(batch.outputs, [WHEAT.food.stack(&host, 2).unwrap()]);
        crop.set_components(Compound::from([(limit.into(), Tag::Int(16))]))
            .unwrap();
        assert!(run(crop).is_none());
    }

    #[test]
    fn the_paper_can_ring_uses_eight_tin_ingots_and_is_not_a_placed_product() {
        let recipe = CRAFTING
            .iter()
            .find(|recipe| recipe.output.kind == CAN)
            .unwrap();
        assert_eq!(CAN.id(), "CAN");
        assert_eq!(recipe.output.count, 8);
        assert_eq!(recipe.research.id, "first_aid");
        for (position, ingredient) in recipe.inputs.iter().enumerate() {
            assert_eq!(*ingredient, (position != 4).then_some(TIN_INGOT));
        }

        let codec = PLACED_PRODUCE.codec.as_ref().unwrap();
        let data = (codec.encode)(&"FERTILIZER_CARROT".into()).unwrap();
        assert_eq!((codec.decode)(&data), Ok("FERTILIZER_CARROT".into()));
        assert!((codec.decode)(&(codec.encode)(&"CAN".into()).unwrap()).is_err());
    }

    #[test]
    fn paper_product_restore_requires_the_exact_skull_block_id() {
        fn skull(marker: Tag) -> Compound {
            Compound::from([
                (
                    "PublicBukkitValues".into(),
                    Tag::compound([("slimefun:slimefun_block", marker)]),
                ),
                (
                    "profile".into(),
                    Tag::compound([("name", Tag::String("shared_skin".into()))]),
                ),
            ])
        }

        let codec = PLACED_PRODUCE.codec.as_ref().unwrap();
        let unmarked = Compound::from([(
            "PublicBukkitValues".into(),
            Tag::compound([(
                "slimefun:slimefun_item",
                Tag::String(WHEAT.food.id().into()),
            )]),
        )]);
        for kind in PRODUCE
            .iter()
            .flat_map(|produce| [produce.food, produce.fertilizer])
        {
            let id = kind.id();
            let data = skull(Tag::String(id.into()));
            let native = (codec.encode)(&id.to_owned()).unwrap();
            assert_eq!(paper_marker_needed(id, &data, None), Ok(true));
            assert_eq!(paper_marker_needed(id, &data, Some(&native)), Ok(false));
            assert_eq!(paper_marker_needed(id, &unmarked, Some(&native)), Ok(false));
            assert!(paper_marker_needed(id, &unmarked, None).is_err());
            let other = if kind == WHEAT.food {
                WHEAT.fertilizer
            } else {
                WHEAT.food
            };
            let wrong = skull(Tag::String(other.id().into()));
            assert!(paper_marker_needed(id, &wrong, Some(&native)).is_err());
            let wrong_native = (codec.encode)(&other.id().to_owned()).unwrap();
            assert!(paper_marker_needed(id, &data, Some(&wrong_native)).is_err());
            assert!(paper_marker_needed(id, &data, Some(&Compound::new())).is_err());
            assert!(paper_marker_needed(id, &skull(Tag::Int(1)), None).is_err());
        }
        assert!(!is_placed_product(CAN.id()));
        assert!(!is_placed_product(CHEESE.id()));
        assert!(!is_placed_product("ORGANIC_FOOD_UNKNOWN"));
    }

    #[test]
    fn paper_product_restore_refuses_unexpected_menu_data() {
        for fields in [
            "paper_inventory = 'world;4;64;6.sfi'\n",
            "paper_items = [{ slot = 0, id = 'minecraft:diamond', count = 1 }]\n",
            "paper_items = []\n",
            "inventory_slots = 1\n",
            "inventory_slots = -1\n",
            "inventory_slots = '0'\n",
        ] {
            let row = format!("{fields}[metadata]\nid = 'ORGANIC_FOOD_WHEAT'")
                .parse()
                .unwrap();
            assert!(validate_paper_product_archive(&row).is_err(), "{fields}");
        }
        for fields in ["", "inventory_slots = 0\n"] {
            let row = format!("{fields}[metadata]\nid = 'FERTILIZER_WHEAT'")
                .parse()
                .unwrap();
            assert_eq!(validate_paper_product_archive(&row), Ok(()));
        }
    }
}
