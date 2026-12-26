// SPDX-License-Identifier: GPL-3.0-only

#[path = "ancient_altar/paper_projection.rs"]
mod paper_projection;

#[cfg(test)]
#[path = "ancient_altar/restore_tests.rs"]
mod restore_tests;

pub(crate) use paper_projection::{PickupGuard, keep_until_restore as is_paper_probe};

pub(crate) fn item_expire(event: &mut mod_api::ItemExpireEvent<'_>) {
    if event.extra_life <= 0 && paper_projection::keep_until_restore(event.stack) {
        event.extra_life = 6000;
    }
}

use std::sync::{
    OnceLock,
    atomic::{AtomicI32, Ordering},
};

use mod_api::{
    AttachmentCodec, AttachmentType, BlockDropsEvent, BlockPart, BlockUpdateFlags,
    CanDropFromExplosionEvent, Compound, EntityUuid, GameMode, Hand, Holder, Host, HostSide,
    HostTransaction, ITEMS, InteractionResult, ItemDrop, ItemPart, ItemPlace, ItemResource,
    ItemStack, LevelHost, LevelRef, OnBlockExplodedEvent, OnBlockPlacedByEvent,
    OnMobBlockBreakEvent, ParticleKey, ParticleOptions, PlayerRef, Registrar, ServerHost,
    SoundSource, Tag, Text, UseOnEvent,
};

use crate::{
    backpacks::{ESSENCE_OF_AFTERLIFE, NECROMANCY, NECROTIC_SKULL},
    item_action::edit_output,
    item_spawn::{Reason, approved_drop, position_tag, read_position},
    items::{
        ENDER_LUMP_3, GOLD_8K, Kind, MAGIC_LUMP_1, MAGIC_LUMP_2, MAGIC_LUMP_3,
        REINFORCED_ALLOY_INGOT, item, text,
    },
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

pub(crate) const ALTAR_RESEARCH: Research = Research {
    id: "ancient_altar",
    name: "Ancient Altar",
    cost: 15,
};
pub(crate) const RUNES_RESEARCH: Research = Research {
    id: "ancient_runes",
    name: "Elemental Runes",
    cost: 15,
};

item!(
    ANCIENT_ALTAR,
    "enchanting_table",
    "Ancient Altar",
    "light_purple",
    None,
    None
);
item!(
    ANCIENT_PEDESTAL,
    "dispenser",
    "Ancient Pedestal",
    "light_purple",
    None,
    None
);
item!(
    BLANK_RUNE,
    "firework_star",
    "Blank Rune",
    "dark_gray",
    None,
    None
);
item!(
    ANCIENT_RUNE_AIR,
    "firework_star",
    "Ancient Rune [Air]",
    "gray",
    None,
    None
);
item!(
    ANCIENT_RUNE_EARTH,
    "firework_star",
    "Ancient Rune [Earth]",
    "gray",
    None,
    None
);
item!(
    ANCIENT_RUNE_FIRE,
    "firework_star",
    "Ancient Rune [Fire]",
    "gray",
    None,
    None
);
pub(crate) const SYNTHETIC_SHULKERS: Research = Research {
    id: "shulker_shell",
    name: "Synthetic Shulkers",
    cost: 30,
};
item!(
    SYNTHETIC_SHULKER_SHELL,
    "shulker_shell",
    "Synthetic Shulker Shell",
    "light_purple",
    None,
    None
);
item!(
    ANCIENT_RUNE_WATER,
    "firework_star",
    "Ancient Rune [Water]",
    "gray",
    None,
    None
);

macro_rules! vanilla {
    ($id:literal) => {
        Kind::Vanilla(concat!("minecraft:", $id))
    };
}

pub(crate) const MAGIC_CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            Some(vanilla!("obsidian")),
            Some(GOLD_8K),
            Some(vanilla!("obsidian")),
            None,
            Some(vanilla!("stone")),
            None,
            Some(vanilla!("obsidian")),
            Some(GOLD_8K),
            Some(vanilla!("obsidian")),
        ],
        output: Stack {
            kind: ANCIENT_PEDESTAL,
            count: 4,
        },
        research: &ALTAR_RESEARCH,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(vanilla!("enchanting_table")),
            None,
            Some(MAGIC_LUMP_3),
            Some(GOLD_8K),
            Some(MAGIC_LUMP_3),
            Some(vanilla!("obsidian")),
            Some(GOLD_8K),
            Some(vanilla!("obsidian")),
        ],
        output: Stack {
            kind: ANCIENT_ALTAR,
            count: 1,
        },
        research: &ALTAR_RESEARCH,
    },
];

const TRIDENT_RESEARCH: Research = Research {
    id: "trident",
    name: "Trident",
    cost: 20,
};
const TOTEM_RESEARCH: Research = Research {
    id: "totem_of_undying",
    name: "Totem of Undying",
    cost: 36,
};

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    altar_recipe(
        [
            vanilla!("stone"),
            MAGIC_LUMP_1,
            vanilla!("stone"),
            MAGIC_LUMP_1,
            vanilla!("obsidian"),
            MAGIC_LUMP_1,
            vanilla!("stone"),
            MAGIC_LUMP_1,
            vanilla!("stone"),
        ],
        BLANK_RUNE,
        1,
        &RUNES_RESEARCH,
    ),
    altar_recipe(
        [
            vanilla!("feather"),
            MAGIC_LUMP_1,
            vanilla!("feather"),
            vanilla!("ghast_tear"),
            BLANK_RUNE,
            vanilla!("ghast_tear"),
            vanilla!("feather"),
            MAGIC_LUMP_1,
            vanilla!("feather"),
        ],
        ANCIENT_RUNE_AIR,
        4,
        &RUNES_RESEARCH,
    ),
    altar_recipe(
        [
            vanilla!("dirt"),
            MAGIC_LUMP_1,
            vanilla!("stone"),
            vanilla!("obsidian"),
            BLANK_RUNE,
            vanilla!("obsidian"),
            vanilla!("stone"),
            MAGIC_LUMP_1,
            vanilla!("dirt"),
        ],
        ANCIENT_RUNE_EARTH,
        4,
        &RUNES_RESEARCH,
    ),
    altar_recipe(
        [
            vanilla!("fire_charge"),
            MAGIC_LUMP_2,
            vanilla!("fire_charge"),
            vanilla!("blaze_powder"),
            ANCIENT_RUNE_EARTH,
            vanilla!("flint_and_steel"),
            vanilla!("fire_charge"),
            MAGIC_LUMP_2,
            vanilla!("fire_charge"),
        ],
        ANCIENT_RUNE_FIRE,
        4,
        &RUNES_RESEARCH,
    ),
    altar_recipe(
        [
            vanilla!("salmon"),
            MAGIC_LUMP_2,
            vanilla!("water_bucket"),
            vanilla!("sand"),
            BLANK_RUNE,
            vanilla!("sand"),
            vanilla!("water_bucket"),
            MAGIC_LUMP_2,
            vanilla!("cod"),
        ],
        ANCIENT_RUNE_WATER,
        4,
        &RUNES_RESEARCH,
    ),
    altar_recipe(
        [
            ENDER_LUMP_3,
            ANCIENT_RUNE_AIR,
            ENDER_LUMP_3,
            ANCIENT_RUNE_EARTH,
            NECROTIC_SKULL,
            ANCIENT_RUNE_FIRE,
            ENDER_LUMP_3,
            ANCIENT_RUNE_WATER,
            ENDER_LUMP_3,
        ],
        ESSENCE_OF_AFTERLIFE,
        1,
        &NECROMANCY,
    ),
    altar_recipe(
        [
            ENDER_LUMP_3,
            crate::armor_forge::ANCIENT_RUNE_ENDER,
            ENDER_LUMP_3,
            crate::items::REINFORCED_PLATE,
            vanilla!("turtle_helmet"),
            crate::items::REINFORCED_PLATE,
            ENDER_LUMP_3,
            crate::armor_forge::ANCIENT_RUNE_ENDER,
            ENDER_LUMP_3,
        ],
        SYNTHETIC_SHULKER_SHELL,
        1,
        &SYNTHETIC_SHULKERS,
    ),
    altar_recipe(
        [
            crate::armor_forge::ELYTRA_SCALE,
            ANCIENT_RUNE_AIR,
            crate::armor_forge::ELYTRA_SCALE,
            ANCIENT_RUNE_AIR,
            vanilla!("leather_chestplate"),
            ANCIENT_RUNE_AIR,
            crate::armor_forge::ELYTRA_SCALE,
            ANCIENT_RUNE_AIR,
            crate::armor_forge::ELYTRA_SCALE,
        ],
        vanilla!("elytra"),
        1,
        &crate::armor_forge::ELYTRA,
    ),
    altar_recipe(
        [
            vanilla!("nautilus_shell"),
            REINFORCED_ALLOY_INGOT,
            vanilla!("nautilus_shell"),
            crate::elemental_staves::STAFF_ELEMENTAL_WATER,
            vanilla!("diamond_sword"),
            crate::elemental_staves::STAFF_ELEMENTAL_WATER,
            MAGIC_LUMP_3,
            vanilla!("nether_star"),
            MAGIC_LUMP_3,
        ],
        vanilla!("trident"),
        1,
        &TRIDENT_RESEARCH,
    ),
    altar_recipe(
        [
            ESSENCE_OF_AFTERLIFE,
            vanilla!("emerald_block"),
            ESSENCE_OF_AFTERLIFE,
            MAGIC_LUMP_3,
            crate::talismans::COMMON_TALISMAN,
            MAGIC_LUMP_3,
            ESSENCE_OF_AFTERLIFE,
            vanilla!("emerald_block"),
            ESSENCE_OF_AFTERLIFE,
        ],
        vanilla!("totem_of_undying"),
        1,
        &TOTEM_RESEARCH,
    ),
    crate::infused::ALTAR,
    crate::spawner_repair::ALTAR,
    crate::storm_staff::ALTAR,
    crate::infernal_bonemeal::ALTAR,
    crate::enchantment_rune::CRAFTING[0],
    crate::enchantment_rune::CRAFTING[1],
    crate::villager_rune::ALTAR,
    altar_recipe(
        [
            MAGIC_LUMP_3,
            ESSENCE_OF_AFTERLIFE,
            MAGIC_LUMP_3,
            ENDER_LUMP_3,
            crate::armor_forge::ANCIENT_RUNE_ENDER,
            ENDER_LUMP_3,
            MAGIC_LUMP_3,
            ESSENCE_OF_AFTERLIFE,
            MAGIC_LUMP_3,
        ],
        crate::soulbound_rune::ANCIENT_RUNE_SOULBOUND,
        1,
        &crate::soulbound_rune::RESEARCH,
    ),
];

const fn altar_recipe(
    [a, b, c, d, e, f, g, h, i]: [Kind; 9],
    kind: Kind,
    count: u32,
    research: &'static Research,
) -> CraftingRecipe {
    CraftingRecipe {
        inputs: [
            Some(a),
            Some(b),
            Some(c),
            Some(d),
            Some(e),
            Some(f),
            Some(g),
            Some(h),
            Some(i),
        ],
        output: Stack { kind, count },
        research,
    }
}

const PEDESTAL_PATTERN: [usize; 8] = [0, 1, 2, 5, 8, 7, 6, 3];
const PEDESTAL_OFFSETS: [[i32; 2]; 8] = [
    [2, -2],
    [3, 0],
    [2, 2],
    [0, 3],
    [-2, 2],
    [-3, 0],
    [-2, -2],
    [0, -3],
];

const DEVICE: AttachmentType<Compound> = attachment("ancient_altar_device");
const RITUALS: AttachmentType<Compound> = attachment("ancient_altar_rituals");
const DISPLAYS: AttachmentType<Compound> = attachment("ancient_pedestal_displays");
const REDIRECTS: AttachmentType<Compound> = attachment("ancient_pedestal_redirects");

const fn attachment(name: &'static str) -> AttachmentType<Compound> {
    AttachmentType {
        namespace: "slimefun",
        name,
        default: Compound::new,
        codec: Some(AttachmentCodec {
            encode: |value| Ok(value.clone()),
            decode: |value| Ok(value.clone()),
        }),
        copy_on_death: false,
        sync: false,
    }
}

type Pos = [i32; 3];
const START_DELAY: i64 = 10;
const DEFAULT_STEP_DELAY: i32 = 8;
const FINISH_STAGE: i32 = 36;
static STEP_DELAY: AtomicI32 = AtomicI32::new(DEFAULT_STEP_DELAY);
static RITUAL_PARTICLES: OnceLock<[ParticleKey; 4]> = OnceLock::new();

pub(crate) fn configure(delay: Option<i32>) {
    STEP_DELAY.store(delay.unwrap_or(DEFAULT_STEP_DELAY), Ordering::Relaxed);
}

fn pedestal_positions([x, y, z]: Pos) -> impl Iterator<Item = Pos> {
    PEDESTAL_OFFSETS
        .into_iter()
        .filter_map(move |[dx, dz]| Some([x.checked_add(dx)?, y, z.checked_add(dz)?]))
}

fn pedestals(altar: Pos) -> Option<[Pos; 8]> {
    let mut positions = pedestal_positions(altar);
    let mut result = [[0; 3]; 8];
    for block in &mut result {
        *block = positions.next()?;
    }
    Some(result)
}

fn id(data: &Compound) -> Option<Kind> {
    let Tag::String(id) = data.get(&"id".into())? else {
        return None;
    };
    let id = id.to_string().ok()?;
    paper_device(&id)
}

pub(crate) fn paper_device(id: &str) -> Option<Kind> {
    [ANCIENT_ALTAR, ANCIENT_PEDESTAL]
        .into_iter()
        .find(|kind| kind.id() == id)
}

fn paper_ingredient(
    host: &dyn ServerHost,
    kind: Kind,
    row: &toml::Table,
) -> Result<Option<ItemStack>, String> {
    if row
        .get("metadata")
        .and_then(toml::Value::as_table)
        .is_some_and(|metadata| metadata.contains_key("item"))
    {
        return Err("Paper does not specify an ItemStack encoding for the altar metadata item field. The original metadata remains archived.".into());
    }
    if !row.contains_key("paper_inventory") {
        return Ok(None);
    }
    crate::storage::validate_inventory_preset(row, kind.id())?;
    let items = crate::storage::decode_archived_slots(host, row, 1)?;
    match items.into_values().next() {
        Some(item) if kind == ANCIENT_PEDESTAL && item.count() == 1 => Ok(Some(item)),
        Some(_) => Err("An Ancient Pedestal archive can contain only one item. The original inventory remains archived.".into()),
        None => Ok(None),
    }
}

pub(crate) fn restore_paper(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    kind: Kind,
    row: &toml::Table,
) -> Result<String, String> {
    if !level.in_place(host)
        || !level
            .block_state(host, pos)
            .is_some_and(|state| host.block_key(kind.material()) == Some(state.block()))
    {
        return Err(format!(
            "Load the original {} carrier in the active dimension first.",
            kind.id()
        ));
    }
    let entity = host
        .block_entity(level, pos)
        .ok_or("The Paper altar carrier has no loaded block entity.")?;
    let holder = Holder::BlockEntity(pos);
    let archived = paper_ingredient(host, kind, row)?;
    let has_menu = row.contains_key("paper_inventory");
    let existing = DEVICE
        .get_existing(host, holder)
        .map_err(|_| "Could not read the loaded altar marker.")?;
    if let Some(saved) = &existing {
        if id(saved) != Some(kind) {
            return Err("This carrier already has a different or damaged altar marker.".into());
        }
        if !has_menu {
            return Ok(format!("{} is already restored.", kind.id()));
        }
    }
    if ["network_state", "block_placer"].into_iter().any(|name| {
        host.block_entity_saved_attachment(entity, "slimefun", name)
            .is_some()
    }) {
        return Err("This carrier already belongs to a different Slimefun device.".into());
    }
    let projection = if kind == ANCIENT_PEDESTAL {
        let storage = level
            .capability(host, &ITEMS, pos, None)
            .ok_or("The Paper pedestal has no loaded dispenser inventory.")?;
        if (0..storage.size(host)).any(|slot| storage.amount(host, slot) != 0) {
            return Err("The pedestal carrier's vanilla dispenser still contains items.".into());
        }
        let projection = paper_projection::find(host, level, pos)?;
        if projection.is_some() && has_menu {
            return Err("Both a pedestal inventory archive and a live Paper projection exist. The archive and entities remain in place.".into());
        }
        projection
    } else {
        None
    };
    // Only the chunk receipt survives picking up the offering and replacing
    // the dispenser. A pre-existing marker by itself cannot identify a menu.
    let receipt = if has_menu {
        let Some(receipt) = crate::storage::prepare_menu_receipt(host, pos, row, kind.id())? else {
            return Ok(format!(
                "The Paper inventory for {} was already restored.",
                kind.id()
            ));
        };
        if existing.is_some() {
            return Err(format!(
                "The installed {} has no matching Paper inventory receipt. Its contents were left unchanged.",
                kind.id()
            ));
        }
        Some(receipt)
    } else {
        None
    };
    let item = projection
        .as_ref()
        .map(|projection| &projection.ingredient)
        .or(archived.as_ref());
    let mut marker = Compound::from([("id".into(), Tag::String(kind.id().into()))]);
    let has_item = item.is_some();
    if let Some(item) = item {
        let saved = item
            .to_nbt(host)
            .ok_or("Could not encode the original pedestal item.")?;
        marker.insert("item".into(), Tag::Compound(saved));
    }
    host.transaction(|host, _| {
        if let Some(receipt) = receipt {
            receipt.save(host)?;
        }
        DEVICE
            .set(host, holder, marker)
            .map_err(|_| "Could not save the Paper altar marker.")?;
        if has_item {
            watch_display(host, pos)?;
        }
        if let Some(projection) = projection
            && (!projection.item.discard(host) || !projection.stand.discard(host))
        {
            return Err(
                "The original Paper projection changed during restore. Nothing was moved.".into(),
            );
        }
        Ok::<_, String>(())
    })?;
    Ok(format!("Restored the Paper {}.", kind.id()))
}

fn device(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) -> Option<(Kind, Compound)> {
    host.block_entity(level, pos)?;
    let data = DEVICE.get_existing(host, Holder::BlockEntity(pos)).ok()??;
    let kind = id(&data)?;
    let block = level.block_state(host, pos)?.block();
    (host.block_key(kind.material()) == Some(block)).then_some((kind, data))
}

// Decoding for pickup, crafting and destruction must agree. In particular,
// falling back to a plain item on a damaged component patch loses its identity.
fn saved_stack(
    nbt: &Compound,
    key: impl FnOnce(&str) -> Option<mod_api::ItemKey>,
) -> Option<ItemStack> {
    if !matches!(nbt.get(&"components".into()), None | Some(Tag::Compound(_))) {
        return None;
    }
    crate::network_runtime::read_stack(nbt, |id| match id {
        "air" | "minecraft:air" => None,
        _ => key(id),
    })
}

fn ritual_stack(host: &dyn Host, nbt: &Compound) -> Option<ItemStack> {
    let stack = saved_stack(nbt, |id| {
        host.item_key(&mod_api::Identifier::parse(id).ok()?)
    })?;
    (stack.count() <= crate::items::stack_limit(host, &stack)).then_some(stack)
}

fn ingredient(host: &dyn Host, pedestal: &Compound) -> Option<ItemStack> {
    let Tag::Compound(nbt) = pedestal.get(&"item".into())? else {
        return None;
    };
    ritual_stack(host, nbt)
}

pub(crate) fn marked(host: &dyn Host, entity: mod_api::BlockEntityRef) -> bool {
    host.block_entity_saved_attachment(entity, DEVICE.namespace, DEVICE.name)
        .is_some()
}

pub(crate) fn live_kind(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) -> Option<Kind> {
    device(host, level, pos).map(|(kind, _)| kind)
}

fn saved_pedestal(host: &dyn Host, level: LevelRef, pos: Pos) -> Option<Compound> {
    if !level
        .block_state(host, pos)
        .is_some_and(|state| host.block_key(ANCIENT_PEDESTAL.material()) == Some(state.block()))
    {
        return None;
    }
    host.block_entity_identity(level, pos)
        .and_then(|entity| {
            host.block_entity_saved_attachment(entity, DEVICE.namespace, DEVICE.name)
        })
        .filter(|marker| id(marker) == Some(ANCIENT_PEDESTAL))
}

pub(crate) fn is_pedestal(host: &dyn Host, level: LevelRef, pos: Pos) -> bool {
    saved_pedestal(host, level, pos).is_some()
}

pub(crate) fn protect_offering(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    drops: crate::inventory_destruction::Drops,
) -> bool {
    saved_pedestal(host, level, pos).is_some_and(|marker| {
        marker.contains_key(&"item".into())
            && (ingredient(host, &marker).is_none() || !drops.can_return(host, level))
    })
}

pub(crate) fn denies_placement(host: &dyn Host, level: LevelRef, pos: mod_api::BlockPos) -> bool {
    pos.y
        .checked_sub(1)
        .is_some_and(|below| is_pedestal(host, level, [pos.x, below, pos.z]))
}

pub(crate) fn enchanted_hit_particle() -> Option<ParticleKey> {
    RITUAL_PARTICLES.get().map(|particles| particles[3])
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let _ = RITUAL_PARTICLES.set(
        [
            "minecraft:witch",
            "minecraft:firework",
            "minecraft:enchant",
            "minecraft:enchanted_hit",
        ]
        .map(|id| registrar.particle_key(id)),
    );
    for kind in [ANCIENT_ALTAR, ANCIENT_PEDESTAL] {
        let item = registrar.item_key(kind.material());
        registrar.item_part(item, Placement(kind));
        let block = registrar.block_key(kind.material());
        registrar.block_part(block, Destruction(kind));
    }
}

struct Destruction(Kind);

#[mod_api::horizon_part]
impl BlockPart for Destruction {
    fn can_drop_from_explosion(
        &self,
        level: &dyn LevelHost,
        event: &mut CanDropFromExplosionEvent<'_>,
    ) -> Option<bool> {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let entity = level.block_entity_at(pos)?;
        let marker = level.block_entity_saved_attachment(entity, DEVICE.namespace, DEVICE.name)?;
        (id(&marker) == Some(self.0)).then_some(false)
    }

    fn on_block_exploded(&self, host: &mut dyn ServerHost, event: &mut OnBlockExplodedEvent<'_>) {
        if let Some(level) = host.level(event.explosion.dimension) {
            break_marked_device(host, level, [event.pos.x, event.pos.y, event.pos.z]);
        }
    }

    fn on_mob_block_break(&self, host: &mut dyn ServerHost, event: &mut OnMobBlockBreakEvent<'_>) {
        if matches!(event.kind, "minecraft:wither" | "minecraft:wither_skull")
            && let Some(level) = host.level(host.dimension())
        {
            break_marked_device(host, level, [event.pos.x, event.pos.y, event.pos.z]);
        }
    }
}

pub(crate) fn break_marked_device(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) -> bool {
    let Some((kind, marker)) = device(host, level, pos) else {
        return false;
    };
    // Once recognized, even a failed return must suppress the tool's fallback break.
    let Some(air) = host.block_state_id("minecraft:air") else {
        return true;
    };
    // Paper removes the carrier from the blast and returns the projected
    // ingredient after replacing the pedestal. Read it while its marker exists.
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    let remove = |host: &mut dyn ServerHost| level.set_block(host, pos, air, flags) == Ok(true);
    let removed = if kind == ANCIENT_PEDESTAL && marker.contains_key(&"item".into()) {
        let Some(stack) = ingredient(host, &marker) else {
            return true;
        };
        crate::item_spawn::return_offering(host, level, pos, stack, remove)
    } else {
        remove(host)
    };
    if !removed {
        return true;
    }
    if kind == ANCIENT_PEDESTAL
        && let Some(dimension) = level.dimension().id(host)
    {
        let (uuid, _) = display_uuid(&dimension, pos);
        if let Some(entity) = host.entity_by_uuid(uuid)
            && host.display(entity).is_some()
        {
            let _ = entity.discard(host);
        }
    }
    true
}

struct Placement(Kind);

#[mod_api::horizon_part]
impl ItemPart for Placement {
    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else {
            return None;
        };
        if !self.0.matches(host, event.stack) {
            return None;
        }
        let player = host.player(event.player)?;
        if research::can_use(host, player, &ALTAR_RESEARCH) {
            return None;
        }
        tell(
            host,
            player,
            "Unlock the Ancient Altar with /sf research ancient_altar.",
        );
        Some(InteractionResult::Fail)
    }

    fn on_block_placed_by(&self, host: &mut dyn ServerHost, event: &mut OnBlockPlacedByEvent<'_>) {
        if let Some(player) = event.placer
            && self.0.matches(host, event.stack)
            && research::can_use(host, player, &ALTAR_RESEARCH)
        {
            let marker = Compound::from([("id".into(), Tag::String(self.0.id().into()))]);
            let _ = DEVICE.set(host, Holder::BlockEntity(event.pos), marker);
        }
    }
}

pub(crate) fn restore_drops(
    level: &dyn LevelHost,
    event: &mut BlockDropsEvent<'_>,
    shell: crate::block_drops::Shell,
) {
    let Some(marker) = event.block_entity.and_then(|entity| {
        level.block_entity_saved_attachment(entity, DEVICE.namespace, DEVICE.name)
    }) else {
        return;
    };
    let Some(kind) = id(&marker) else { return };
    shell.restore(level, event, kind);
    // A spawn listener can replace the single offering with a validated stack.
    // Paper drops that entire stack when the pedestal is broken.
    if kind == ANCIENT_PEDESTAL
        && let Some(Tag::Compound(item)) = marker.get(&"item".into())
        && let Some(stack) = saved_stack(item, |id| level.item_key_by_name(id))
    {
        let pos = [event.pos.x, event.pos.y, event.pos.z].map(|axis| f64::from(axis) + 0.5);
        event
            .drops
            .push(ItemDrop::new(stack, pos, [0.0, 0.2, 0.0], 10));
    }
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, message: &str) {
    let _ = player.tell(host, Text::literal(message));
}

fn sound(host: &mut dyn ServerHost, level: LevelRef, pos: Pos, id: &str, volume: f32, pitch: f32) {
    let _ = level.play_sound(
        host,
        id,
        pos.map(|v| f64::from(v) + 0.5),
        SoundSource::Blocks,
        volume,
        pitch,
    );
}

// Preview storage without allowing PlayerSlot.insert to spill items at the
// player's feet. Recheck the actual insertion after the join callbacks.
fn pedestal_overflow(host: &mut dyn ServerHost, player: PlayerRef, item: &ItemStack) -> u32 {
    let resource = ItemResource::of(item);
    let limit = crate::items::stack_limit(host, item);
    let mut left = item.count();
    for slot in 0..36 {
        let place = ItemPlace::PlayerSlot {
            player: player.uuid(),
            slot,
        };
        let space = match place.stack(host) {
            None if host.player_inventory_slot_empty(player, slot as u32) == Some(true) => limit,
            Some(other) if resource.matches(&other) => limit.saturating_sub(other.count()),
            _ => 0,
        };
        left = left.saturating_sub(space);
        if left == 0 {
            break;
        }
    }
    left
}

fn hand(player: PlayerRef) -> ItemPlace {
    ItemPlace::PlayerHand {
        player: player.uuid(),
        hand: Hand::Main,
    }
}

fn use_pedestal(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Pos,
    mut marker: Compound,
    use_item: bool,
) -> Result<(), &'static str> {
    let slot = "item".into();
    if marker.contains_key(&slot) {
        let item = ingredient(host, &marker).ok_or("The saved pedestal item is damaged.")?;
        if host.player_frozen_handover(player.uuid()).is_some() {
            return Err("The player's inventory is unavailable.");
        }
        let overflow = pedestal_overflow(host, player, &item);
        let expected = item.count() - overflow;
        let spawned = if let Some(rest) = item.clone().shrink(expected) {
            let [x, y, z] = pos.map(f64::from);
            Some(
                crate::item_spawn::confirmed_return(host, level, [x, y + 1.0, z], rest)
                    .ok_or("The pedestal could not return its item.")?,
            )
        } else {
            None
        };
        let taken = host.transaction(|host, tx| {
            if spawned.is_some()
                && locked(&dimension_rituals(&rituals(host)?, host.dimension())?, pos)?
            {
                return Err("This Ancient Altar or Pedestal is in use.");
            }
            if host.player_frozen_handover(player.uuid()).is_some()
                || host.player(player.uuid()) != Some(player)
                || DEVICE
                    .get_existing(host, Holder::BlockEntity(pos))
                    .ok()
                    .flatten()
                    .as_ref()
                    != Some(&marker)
            {
                return Err("The pedestal or player is unavailable.");
            }
            let inserted =
                crate::item_clicks::insert_storage(host, tx, player, &item, item.count());
            if inserted != expected {
                return Err("The player's inventory changed.");
            }
            marker.remove(&slot);
            marker.remove(&"projection_id".into());
            DEVICE
                .set(host, Holder::BlockEntity(pos), marker)
                .map_err(|_| "The pedestal inventory is unavailable.")
        });
        if let Err(error) = taken {
            if let Some(entity) = spawned {
                let _ = entity.discard(host);
            }
            return Err(error);
        }
        let _ = player.play_sound(
            host,
            "minecraft:entity.item.pickup",
            SoundSource::Players,
            1.0,
            1.0,
        );
        return Ok(());
    }
    let held = hand(player);
    let Some(mut stack) = use_item.then(|| held.stack(host)).flatten() else {
        return Ok(());
    };
    let above = [
        pos[0],
        pos[1].checked_add(1).ok_or("Invalid pedestal height.")?,
        pos[2],
    ];
    let is_air = level.block_state(host, above).is_some_and(|state| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .iter()
            .any(|id| host.block_key(id) == Some(state.block()))
    });
    if !is_air {
        guide.tell_use_message(host, player, "machines.ANCIENT_PEDESTAL.obstructed");
        return Ok(());
    }
    stack
        .set_count(1)
        .map_err(|_| "The pedestal item could not be read.")?;
    let creative = player.game_mode(host) == Some(GameMode::Creative);
    let placed = host.transaction(|host, tx| {
        if !creative && held.extract(host, tx, &ItemResource::of(&stack), 1) != 1 {
            return Err("The item in the player's hand changed.");
        }
        let origin = pedestal_display_position(pos);
        let Some((destination, position, stack)) = approved_drop(
            host,
            level,
            origin,
            stack,
            Reason::AncientPedestal,
            Some(player),
        ) else {
            // Paper has already consumed the item before dispatching the event.
            return Ok(false);
        };
        let saved = stack
            .to_nbt(host)
            .ok_or("The pedestal item could not be saved.")?;
        marker.remove(&"projection_id".into());
        if level == destination && position == origin {
            watch_display(host, pos)?;
        } else {
            let source = level
                .dimension()
                .id(host)
                .ok_or("The pedestal world is unavailable.")?;
            let target = destination
                .dimension()
                .id(host)
                .ok_or("The display world is unavailable.")?;
            let id = track_redirect(host, &source, pos, &target, position, &saved)?;
            marker.insert("projection_id".into(), Tag::String(id.as_str().into()));
        }
        marker.insert(slot, Tag::Compound(saved));
        DEVICE
            .set(host, Holder::BlockEntity(pos), marker)
            .map_err(|_| "The pedestal inventory is unavailable.")?;
        Ok(true)
    })?;
    if placed {
        sound(host, level, pos, "minecraft:entity.item.pickup", 0.5, 0.5);
    }
    Ok(())
}

struct Ritual {
    altar: Pos,
    creator: Option<u128>,
    finish_approved: bool,
    due: i64,
    stage: i32,
    step_delay: i32,
    ring: [Compound; 8],
    output: Compound,
}

impl Ritual {
    fn from_nbt(data: &Compound) -> Option<Self> {
        let (
            Some(Tag::IntArray(altar)),
            Some(Tag::Long(due)),
            Some(Tag::Int(stage)),
            Some(Tag::List(ring)),
            Some(Tag::Compound(output)),
        ) = (
            data.get(&"altar".into()),
            data.get(&"due".into()),
            data.get(&"stage".into()),
            data.get(&"ring".into()),
            data.get(&"output".into()),
        )
        else {
            return None;
        };
        if !(0..=FINISH_STAGE).contains(stage) {
            return None;
        }
        let step_delay = match data.get(&"step_delay".into()) {
            None => DEFAULT_STEP_DELAY,
            Some(Tag::Int(delay)) if *delay >= 0 => *delay,
            _ => return None,
        };
        let ring: Vec<_> = ring
            .iter()
            .map(|tag| match tag {
                Tag::Compound(item) => Some(item.clone()),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let creator = match data.get(&"creator".into()) {
            Some(Tag::String(id)) => {
                Some(crate::network_runtime::parse_uuid(&id.to_string().ok()?)?)
            }
            None => None,
            _ => return None,
        };
        Some(Self {
            altar: altar.as_slice().try_into().ok()?,
            creator,
            finish_approved: data.get(&"finish_approved".into()) == Some(&Tag::Byte(1)),
            due: *due,
            stage: *stage,
            step_delay,
            ring: ring.try_into().ok()?,
            output: output.clone(),
        })
    }

    fn into_nbt(self) -> Compound {
        let mut data = Compound::from([
            ("altar".into(), Tag::IntArray(self.altar.to_vec().into())),
            ("due".into(), Tag::Long(self.due)),
            ("stage".into(), Tag::Int(self.stage)),
            ("step_delay".into(), Tag::Int(self.step_delay)),
            (
                "ring".into(),
                Tag::List(self.ring.into_iter().map(Tag::Compound).collect()),
            ),
            ("output".into(), Tag::Compound(self.output)),
        ]);
        if let Some(creator) = self.creator {
            let id = crate::pm_profile::uuid_string(creator);
            data.insert("creator".into(), Tag::String(id.as_str().into()));
        }
        if self.finish_approved {
            data.insert("finish_approved".into(), Tag::Byte(1));
        }
        data
    }
}

fn rituals(host: &mut dyn ServerHost) -> Result<Compound, &'static str> {
    RITUALS
        .get_existing(host, Holder::Server)
        .map(|data| data.unwrap_or_default())
        .map_err(|_| "The Ancient Altar save is unavailable.")
}

fn dimension_rituals(records: &Compound, dimension: &str) -> Result<Compound, &'static str> {
    match records.get(&dimension.into()) {
        None => Ok(Compound::new()),
        Some(Tag::Compound(rituals)) => Ok(rituals.clone()),
        Some(_) => Err("The Ancient Altar save in this dimension is damaged."),
    }
}

fn ritual_key([x, y, z]: Pos) -> String {
    format!("{x},{y},{z}")
}

fn key_position(key: &str) -> Option<Pos> {
    let mut coords = key.split(',').map(|coord| coord.parse().ok());
    let pos = [coords.next()??, coords.next()??, coords.next()??];
    coords.next().is_none().then_some(pos)
}

fn overlaps_ritual(
    records: &Compound,
    pos: Pos,
    ring: &[Pos],
    owner: Option<&str>,
) -> Result<bool, &'static str> {
    let overlaps = |block| block == pos || ring.contains(&block);
    for (key, value) in records {
        let key = key.to_string().ok();
        if owner.is_some() && key.as_deref() == owner {
            continue;
        }
        // Either coordinate can survive a damaged save. Protect both if they
        // disagree. Without either, no block in this dimension is provably free.
        let keyed = key.as_deref().and_then(key_position);
        let saved = match value.get("altar") {
            Some(Tag::IntArray(coords)) => coords.as_slice().try_into().ok(),
            _ => None,
        };
        let first = keyed
            .or(saved)
            .ok_or("The Ancient Altar ritual is damaged.")?;
        for center in std::iter::once(first).chain(saved.filter(|&p| p != first)) {
            if overlaps(center) || pedestal_positions(center).any(overlaps) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn locked(records: &Compound, pos: Pos) -> Result<bool, &'static str> {
    overlaps_ritual(records, pos, &[], None)
}

fn start_ritual(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    altar: Pos,
    use_item: bool,
    mut all: Compound,
    mut active: Compound,
) -> Result<(), &'static str> {
    if !research::can_use(host, player, &ALTAR_RESEARCH) {
        return Err("Unlock the Ancient Altar with /sf research ancient_altar.");
    }
    // AncientAltarListener checks the structure before the catalyst and
    // counts real pedestal blocks even if no offering has been placed yet.
    let ring = pedestals(altar).ok_or("Invalid Ancient Altar position.")?;
    if overlaps_ritual(&active, altar, &ring, None)? {
        return Err("An Ancient Pedestal is in use.");
    }
    let mut markers = Vec::with_capacity(8);
    for pos in ring {
        if let Some((kind, marker)) = device(host, level, pos)
            && kind == ANCIENT_PEDESTAL
        {
            markers.push(marker);
        }
    }
    if markers.len() != ring.len() {
        let message = guide
            .player_language(host, player)
            .command_message("machines.ANCIENT_ALTAR.not-enough-pedestals")
            .replace("%pedestals%", &markers.len().to_string());
        let _ = player.tell(host, guide.prefixed_message(&message));
        return Ok(());
    }
    let held = hand(player);
    let Some(catalyst) = use_item.then(|| held.stack(host)).flatten() else {
        guide.tell_use_message(host, player, "machines.ANCIENT_ALTAR.unknown-catalyst");
        return Ok(());
    };
    let items: Option<[ItemStack; 8]> = markers
        .iter()
        .map(|marker| ingredient(host, marker))
        .collect::<Option<Vec<_>>>()
        .and_then(|items| items.try_into().ok());
    let Some((items, recipe)) = items
        .and_then(|items| ritual_recipe(host, &catalyst, &items).map(|recipe| (items, recipe)))
    else {
        guide.tell_use_message(host, player, "machines.ANCIENT_ALTAR.unknown-recipe");
        return Ok(());
    };
    let dimension = host.dimension();
    if matches!(recipe.output.kind, Kind::Slimefun(_))
        && guide.refuses_item_use(host, player, dimension, recipe.output.kind.id())
    {
        return Ok(());
    }
    // Paper checks the output's Slimefun PDC. VanillaItem outputs do not carry it.
    if matches!(recipe.output.kind, Kind::Slimefun(_))
        && !recipe.research.id.is_empty()
        && !research::can_use(host, player, recipe.research)
    {
        return Err(match recipe.research.id {
            "essence_of_afterlife" => "Unlock Necromancy with /sf research essence_of_afterlife.",
            "special_runes" => "Unlock Purple Runes with /sf research special_runes.",
            "infernal_bonemeal" => "Unlock Infernal Bonemeal with /sf research infernal_bonemeal.",
            "rainbow_blocks" => "Unlock Rainbow Blocks with /sf research rainbow_blocks.",
            "repaired_spawner" => "Unlock Repairing Spawners with /sf research repaired_spawner.",
            _ => "Unlock Elemental Runes with /sf research ancient_runes.",
        });
    }
    let output = if recipe.output.kind == crate::spawner_repair::REINFORCED_SPAWNER {
        let Some(repaired) = crate::spawner_repair::repair(host, &catalyst) else {
            guide.tell_use_message(host, player, "machines.ANCIENT_ALTAR.unknown-catalyst");
            return Ok(());
        };
        Some(repaired)
    } else {
        recipe.output.kind.stack(host, recipe.output.count)
    }
    .and_then(|stack| stack.to_nbt(host))
    .ok_or("The ritual output could not be saved.")?;
    let saved: Vec<_> = items
        .iter()
        .map(|stack| stack.to_nbt(host))
        .collect::<Option<_>>()
        .ok_or("A pedestal item could not be saved.")?;
    let now = level
        .game_time(host)
        .ok_or("The Ancient Altar is not loaded.")?;
    let ritual = Ritual {
        altar,
        creator: Some(player.uuid()),
        finish_approved: false,
        due: now.saturating_add(START_DELAY),
        stage: 0,
        step_delay: STEP_DELAY.load(Ordering::Relaxed),
        ring: saved.try_into().map_err(|_| "Incomplete pedestal ring.")?,
        output,
    };
    active.insert(
        ritual_key(altar).as_str().into(),
        Tag::Compound(ritual.into_nbt()),
    );
    let dimension = host.dimension().to_owned();
    let creative = player.game_mode(host) == Some(GameMode::Creative);
    host.transaction(|host, tx| {
        if !creative && held.extract(host, tx, &ItemResource::of(&catalyst), 1) != 1 {
            return Err("The catalyst in the player's hand changed.");
        }
        if rituals(host)? != all {
            return Err("The Ancient Altar rituals changed.");
        }
        all.insert(dimension.as_str().into(), Tag::Compound(active));
        RITUALS
            .set(host, Holder::Server, all)
            .map_err(|_| "Could not save the Ancient Altar ritual.")
    })?;
    sound(
        host,
        level,
        altar,
        "minecraft:entity.illusioner.prepare_mirror",
        1.0,
        1.0,
    );
    Ok(())
}

pub(crate) fn use_at(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Pos,
    use_item: bool,
) -> bool {
    let Some((kind, marker)) = device(host, level, pos) else {
        return false;
    };
    let dimension = host.dimension();
    if guide.refuses_item_use(host, player, dimension, kind.id()) {
        return true;
    }
    let activate = |host: &mut dyn ServerHost| {
        let all = rituals(host)?;
        let active = dimension_rituals(&all, host.dimension())?;
        if locked(&active, pos)? {
            return Err("This Ancient Altar or Pedestal is in use.");
        }
        if kind == ANCIENT_ALTAR {
            start_ritual(guide, host, player, level, pos, use_item, all, active)
        } else {
            use_pedestal(guide, host, player, level, pos, marker, use_item)
        }
    };
    if let Err(message) = activate(host) {
        tell(host, player, message);
    }
    true
}

fn checked_pedestal(stage: i32) -> Option<usize> {
    (stage % 4 == 0 && (4..=32).contains(&stage)).then(|| (stage / 4 - 1) as usize)
}

fn pedestal_display_position([x, y, z]: Pos) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y) + 1.2, f64::from(z) + 0.5]
}

fn display_uuid(dimension: &str, position: Pos) -> (EntityUuid, [i32; 4]) {
    let bytes = dimension
        .bytes()
        .chain(position.into_iter().flat_map(i32::to_be_bytes));
    let hash = |offset: u64| {
        bytes.clone().fold(offset, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        })
    };
    let id =
        (u128::from(hash(0xcbf2_9ce4_8422_2325)) << 64) | u128::from(hash(0xa68e_91c7_3c25_1a9b));
    let words = [96, 64, 32, 0].map(|shift| (id >> shift) as i32);
    (EntityUuid(id), words)
}

fn watch_display(host: &mut dyn ServerHost, pos: Pos) -> Result<(), &'static str> {
    let dimension = host.dimension().to_owned();
    let mut records = DISPLAYS
        .get_existing(host, Holder::Server)
        .map_err(|_| "The pedestal display save is unavailable.")?
        .unwrap_or_default();
    let dimension_key = dimension.as_str().into();
    let entry = records
        .entry(dimension_key)
        .or_insert_with(|| Tag::Compound(Compound::new()));
    let Tag::Compound(positions) = entry else {
        return Err("The pedestal display save is damaged.");
    };
    let [x, y, z] = pos;
    positions.insert(
        format!("{x},{y},{z}").as_str().into(),
        Tag::IntArray(pos.to_vec().into()),
    );
    DISPLAYS
        .set(host, Holder::Server, records)
        .map_err(|_| "The pedestal display could not be saved.")
}

fn spawn_display(
    host: &mut dyn ServerHost,
    dimension: &str,
    position: [f64; 3],
    uuid: [i32; 4],
    item: Compound,
) {
    let nbt = Compound::from([
        ("UUID".into(), Tag::IntArray(uuid.to_vec().into())),
        ("item".into(), Tag::Compound(item)),
        ("item_display".into(), Tag::String("ground".into())),
        ("billboard".into(), Tag::String("vertical".into())),
        ("Invulnerable".into(), Tag::Byte(1)),
    ]);
    let _ = host.summon(dimension, "minecraft:item_display", position, nbt);
}

fn track_redirect(
    host: &mut dyn ServerHost,
    source: &str,
    pos: Pos,
    target: &str,
    position: [f64; 3],
    item: &Compound,
) -> Result<String, &'static str> {
    let error = "The redirected pedestal display could not be saved.";
    let [x, y, z] = position.map(f64::to_bits);
    let identity = format!("{source}/{target}/{x:x}/{y:x}/{z:x}");
    let (uuid, words) = display_uuid(&identity, pos);
    let id = crate::pm_profile::uuid_string(uuid.0);
    let record = Tag::compound([
        ("source", Tag::String(source.into())),
        ("block", Tag::IntArray(pos.to_vec().into())),
        ("dimension", Tag::String(target.into())),
        ("position", position_tag(position)),
        ("uuid", Tag::IntArray(words.to_vec().into())),
        ("item", Tag::Compound(item.clone())),
    ]);
    let mut redirects = REDIRECTS
        .get_existing(host, Holder::Server)
        .map_err(|_| error)?
        .unwrap_or_default();
    redirects.insert(id.as_str().into(), record);
    REDIRECTS
        .set(host, Holder::Server, redirects)
        .map_err(|_| error)?;
    Ok(id)
}

fn update_redirects(host: &mut dyn ServerHost, level: LevelRef, dimension: &str) {
    let Ok(Some(mut redirects)) = REDIRECTS.get_existing(host, Holder::Server) else {
        return;
    };
    let mut changed = false;
    redirects.retain(|id, record| {
        let Tag::Compound(record) = record else {
            return true;
        };
        let Some(Tag::String(source)) = record.get(&"source".into()) else {
            return true;
        };
        let Some(Tag::IntArray(block)) = record.get(&"block".into()) else {
            return true;
        };
        let Ok(block) = Pos::try_from(block.as_slice()) else {
            return true;
        };
        // Only the source level can read the pedestal. The destination level
        // consumes this record after discarding the no-longer-wanted display.
        if source.to_string().is_ok_and(|source| source == dimension)
            && level.is_loaded(host, block)
        {
            let wanted = device(host, level, block).is_some_and(|(kind, marker)| {
                kind == ANCIENT_PEDESTAL
                    && marker.contains_key(&"item".into())
                    && marker.get(&"projection_id".into()) == Some(&Tag::String(id.clone()))
            });
            if !wanted {
                changed |= record.remove(&"item".into()).is_some();
            }
        }
        let (Some(Tag::String(destination)), Some(position), Some(Tag::IntArray(words))) = (
            record.get(&"dimension".into()),
            record.get(&"position".into()).and_then(read_position),
            record.get(&"uuid".into()),
        ) else {
            return true;
        };
        let Ok(words) = <[i32; 4]>::try_from(words.as_slice()) else {
            return true;
        };
        if !destination
            .to_string()
            .is_ok_and(|destination| destination == dimension)
            || !level.is_loaded(host, position.map(|axis| axis.floor() as i32))
        {
            return true;
        }
        let uuid = EntityUuid(
            words
                .into_iter()
                .fold(0u128, |bits, word| (bits << 32) | u128::from(word as u32)),
        );
        let live = host
            .entity_by_uuid(uuid)
            .and_then(|entity| host.display(entity).map(|display| (entity, display)));
        if let Some(Tag::Compound(item)) = record.get(&"item".into()) {
            if let Some((_, display)) = live {
                let item = ItemStack::from_nbt(host, item);
                if item.is_some() && display.item(host) != item {
                    let _ = display.set_item(host, item);
                }
            } else {
                spawn_display(host, dimension, position, words, item.clone());
            }
            return true;
        }
        let removed = live.is_none_or(|(entity, _)| entity.discard(host));
        changed |= removed;
        !removed
    });
    if changed {
        let _ = REDIRECTS.set(host, Holder::Server, redirects);
    }
}

fn update_displays(host: &mut dyn ServerHost, level: LevelRef, dimension: &str) {
    let Ok(Some(mut records)) = DISPLAYS.get_existing(host, Holder::Server) else {
        return;
    };
    let dimension_key = dimension.into();
    let Some(Tag::Compound(positions)) = records.get_mut(&dimension_key) else {
        return;
    };
    let mut removed = Vec::new();
    for (key, value) in positions.iter() {
        let Tag::IntArray(position) = value else {
            continue;
        };
        let Ok(pos) = <Pos>::try_from(position.as_slice()) else {
            continue;
        };
        if !level.is_loaded(host, pos) {
            continue;
        }
        let (uuid, words) = display_uuid(dimension, pos);
        let live = host
            .entity_by_uuid(uuid)
            .and_then(|entity| host.display(entity).map(|display| (entity, display)));
        let desired = device(host, level, pos)
            .filter(|(kind, marker)| {
                *kind == ANCIENT_PEDESTAL && !marker.contains_key(&"projection_id".into())
            })
            .and_then(|(_, marker)| ingredient(host, &marker));
        match (live, desired) {
            (None, Some(item)) => {
                if let Some(saved) = item.to_nbt(host) {
                    spawn_display(
                        host,
                        dimension,
                        pedestal_display_position(pos),
                        words,
                        saved,
                    );
                }
            }
            (Some((_, display)), Some(item)) => {
                if display.item(host).as_ref() != Some(&item) {
                    let _ = display.set_item(host, Some(item));
                }
            }
            (Some((entity, _)), None) => {
                if entity.discard(host) {
                    removed.push(key.clone());
                }
            }
            (None, None) => removed.push(key.clone()),
        }
    }
    if !removed.is_empty() {
        for key in removed {
            positions.remove(&key);
        }
        if positions.is_empty() {
            records.remove(&dimension_key);
        }
        let _ = DISPLAYS.set(host, Holder::Server, records);
    }
}

pub(crate) fn tick(host: &mut dyn ServerHost, level: LevelRef) {
    let Some(now) = level.game_time(host).filter(|_| level.in_place(host)) else {
        return;
    };
    let Some(dimension) = level.dimension().id(host) else {
        return;
    };
    if now.rem_euclid(5) == 0 {
        update_displays(host, level, &dimension);
        update_redirects(host, level, &dimension);
    }
    let Ok(all) = rituals(host) else { return };
    let Ok(active) = dimension_rituals(&all, &dimension) else {
        return;
    };
    for (key, value) in &active {
        let Tag::Compound(record) = value else {
            continue;
        };
        let Some(ritual) = Ritual::from_nbt(record) else {
            continue;
        };
        let altar = ritual.altar;
        if ritual.due > now || !level.is_loaded(host, altar) {
            continue;
        }
        let Some(ring) = pedestals(altar) else {
            continue;
        };
        let owner = ritual_key(altar);
        if key.to_string().ok().as_deref() != Some(&owner) {
            continue;
        }
        let dimension_key = dimension.as_str().into();
        // Craft and spawn listeners can change a different entry sharing a
        // pedestal. Recheck the row and its exclusive claim before committing.
        let current = |rows: &Compound| {
            rows.get(key) == Some(value)
                && matches!(overlaps_ritual(rows, altar, &ring, Some(&owner)), Ok(false))
        };
        let save = |host: &mut dyn ServerHost, next: Option<Ritual>| {
            let mut all = rituals(host).map_err(|_| ())?;
            let Some(Tag::Compound(active)) = all.get_mut(&dimension_key) else {
                return Err(());
            };
            if !current(active) {
                return Err(());
            }
            match next {
                Some(next) => active.insert(key.clone(), Tag::Compound(next.into_nbt())),
                None => active.remove(key),
            };
            if active.is_empty() {
                all.remove(&dimension_key);
            }
            RITUALS.set(host, Holder::Server, all).map_err(|_| ())
        };
        if ritual.stage == FINISH_STAGE {
            // A transactional spawn is only a reservation until the root
            // commits. Obtain the join decision before releasing the locks.
            let Ok(latest) = rituals(host) else { return };
            if !matches!(latest.get(&dimension_key), Some(Tag::Compound(rows)) if current(rows)) {
                continue;
            }
            let Ok((next, effect)) = advance(host, level, ritual, now) else {
                continue;
            };
            if save(host, next).is_ok() {
                effect.play(host, level);
            } else if let Effect::Finish(_, spawned) = effect {
                let _ = spawned.discard(host);
            }
        } else if current(&active) {
            let _ = host
                .transaction(|host, _| {
                    let (next, effect) = advance(host, level, ritual, now)?;
                    save(host, next)?;
                    Ok::<_, ()>(effect)
                })
                .map(|effect| effect.play(host, level));
        }
    }
}

enum Effect {
    Quiet,
    Stage(Pos, i32),
    Consume(Pos, Pos, i32),
    Abort(Pos),
    Finish(Pos, mod_api::EntityRef),
}

impl Effect {
    fn play(self, host: &mut dyn ServerHost, level: LevelRef) {
        match self {
            Self::Quiet => {}
            Self::Stage(pos, stage) => ritual_particles(host, level, pos, stage),
            Self::Consume(altar, pedestal, stage) => {
                ritual_particles(host, level, altar, stage);
                sound(
                    host,
                    level,
                    pedestal,
                    "minecraft:entity.enderman.teleport",
                    1.0,
                    2.0,
                );
            }
            Self::Abort(pos) => sound(
                host,
                level,
                pos,
                "minecraft:entity.zombie.attack_iron_door",
                1.0,
                1.0,
            ),
            Self::Finish(pos, _) => {
                ritual_particles(host, level, pos, FINISH_STAGE);
                sound(
                    host,
                    level,
                    pos,
                    "minecraft:entity.zombie_villager.cure",
                    1.0,
                    1.0,
                );
            }
        }
    }
}

fn ritual_particles(host: &mut dyn ServerHost, level: LevelRef, altar: Pos, stage: i32) {
    let Some([witch, firework, enchant, hit]) = RITUAL_PARTICLES.get().copied() else {
        return;
    };
    let [x, y, z] = altar.map(|value| f64::from(value) + 0.5);
    level.send_particles(
        host,
        &ParticleOptions::simple(witch),
        None,
        [x, y + 0.8, z],
        [1.2, 0.0, 1.2],
        0.0,
        16,
    );
    level.send_particles(
        host,
        &ParticleOptions::simple(firework),
        None,
        [x, y + 0.8, z],
        [0.2, 0.0, 0.2],
        0.0,
        8,
    );
    let Some(ring) = pedestals(altar) else { return };
    for [x, y, z] in ring.into_iter().take((stage / 4).min(8) as usize) {
        let at = [f64::from(x) + 0.5, f64::from(y) + 1.5, f64::from(z) + 0.5];
        level.send_particles(
            host,
            &ParticleOptions::simple(enchant),
            None,
            at,
            [0.3, 0.2, 0.3],
            0.0,
            16,
        );
        level.send_particles(
            host,
            &ParticleOptions::simple(hit),
            None,
            at,
            [0.3, 0.2, 0.3],
            0.0,
            8,
        );
    }
}

fn advance(
    host: &mut dyn ServerHost,
    level: LevelRef,
    mut ritual: Ritual,
    now: i64,
) -> Result<(Option<Ritual>, Effect), ()> {
    let altar = ritual.altar;
    if ritual.stage == FINISH_STAGE {
        let mut stack = ritual_stack(host, &ritual.output).ok_or(())?;
        if !ritual.finish_approved {
            let context = serde_json::json!({
                "player": ritual.creator.map(crate::pm_profile::uuid_string),
                "dimension": level.dimension().id(host).ok_or(())?,
                "position": altar,
            });
            let Some(Some(edited)) =
                edit_output(host, "slimefun:ancient_altar_craft", context, Some(&stack))
            else {
                // The ritual has consumed its ingredients. Release every lock
                // without producing an item or playing the completion effects.
                return Ok((None, Effect::Quiet));
            };
            stack = edited;
        }
        let [x, y, z] = altar.map(f64::from);
        let position =
            crate::random::natural_drop_position(host, level, [x + 0.5, y + 0.8, z + 0.5]);
        if let Some(spawned) =
            crate::item_spawn::confirmed_return(host, level, position, stack.clone())
        {
            return Ok((None, Effect::Finish(altar, spawned)));
        }
        // Preserve an approved result if delivery cannot happen this tick.
        ritual.finish_approved = true;
        ritual.output = stack.to_nbt(host).ok_or(())?;
        ritual.due = now.saturating_add(1);
        return Ok((Some(ritual), Effect::Quiet));
    }
    let effect = if let Some(index) = checked_pedestal(ritual.stage) {
        let pedestal = pedestals(altar).ok_or(())?[index];
        if !level.is_loaded(host, pedestal) {
            return Err(());
        }
        // A registry reload can invalidate a previously valid recipe. Matching
        // the raw saved marker alone does not mean we can still deliver it.
        // Already consumed ingredients no longer need their item definitions.
        if ritual_stack(host, &ritual.output).is_none()
            || ritual.ring[index..]
                .iter()
                .any(|item| ritual_stack(host, item).is_none())
        {
            return Err(());
        }
        let Some((_, mut marker)) =
            device(host, level, pedestal).filter(|(kind, _)| *kind == ANCIENT_PEDESTAL)
        else {
            return Ok((None, Effect::Abort(altar)));
        };
        let current = marker.remove(&"item".into());
        marker.remove(&"projection_id".into());
        if current != Some(Tag::Compound(ritual.ring[index].clone())) {
            return Ok((None, Effect::Abort(altar)));
        }
        DEVICE
            .set(host, Holder::BlockEntity(pedestal), marker)
            .map_err(|_| ())?;
        Effect::Consume(altar, pedestal, ritual.stage)
    } else {
        Effect::Stage(altar, ritual.stage)
    };
    ritual.stage += 1;
    ritual.due = now.saturating_add(i64::from(ritual.step_delay));
    Ok((Some(ritual), effect))
}

fn ritual_recipe(
    host: &dyn ServerHost,
    catalyst: &ItemStack,
    ring: &[ItemStack; 8],
) -> Option<&'static CraftingRecipe> {
    let tickers = crate::ticker_policy::Tickers::current();
    CRAFTING
        .iter()
        .chain(crate::armor_forge::ALTAR_RECIPES)
        .chain(crate::rainbow::ALTAR_RECIPES)
        .chain(crate::soulbound_gear::ALTAR_RECIPES)
        .find(|recipe| {
            crate::availability::recipe_registered(tickers, recipe.output.kind)
                && recipe.inputs[4].is_some_and(|kind| {
                    // AncientAltarListener ignores the broken spawner's lore because
                    // the drop names the actual mob in place of the template's <Type>.
                    let check_lore = kind != crate::spawner_repair::BROKEN_SPAWNER;
                    kind.matches_recipe_item(host, catalyst, check_lore)
                })
                && (0..8).any(|rotation| {
                    PEDESTAL_PATTERN.iter().enumerate().all(|(offset, &cell)| {
                        recipe.inputs[cell]
                            .is_some_and(|kind| kind.matches_ingredient(host, &ring[(offset + rotation) % 8]))
                    })
                })
        })
}

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    let lore = match id {
        "ANCIENT_PEDESTAL" => &["Part of the Ancient Altar"][..],
        "ANCIENT_ALTAR" => &["Multi-Block Altar for", "magical Crafting Processes"],
        _ => &[],
    };
    if !lore.is_empty() {
        let lines = [Tag::String("".into())]
            .into_iter()
            .chain(lore.iter().map(|line| text(line, "dark_purple", false)))
            .collect();
        components.insert("minecraft:lore".into(), Tag::List(lines));
    }
    if id == "ANCIENT_RUNE_SOULBOUND" {
        components.insert("minecraft:lore".into(), crate::soulbound_rune::lore());
    }
    if id == "ANCIENT_RUNE_ENCHANTMENT" {
        components.insert("minecraft:lore".into(), crate::enchantment_rune::lore());
    }
    if id == "ANCIENT_RUNE_VILLAGERS" {
        components.insert("minecraft:lore".into(), crate::villager_rune::lore());
    }
    let (element, element_color, rgb) = match id {
        "BLANK_RUNE" => ("", "dark_gray", 0),
        "ANCIENT_RUNE_AIR" => ("Air", "aqua", 0x00ffff),
        "ANCIENT_RUNE_EARTH" => ("Earth", "red", 0x702f07),
        "ANCIENT_RUNE_FIRE" => ("Fire", "dark_red", 0xff0000),
        "ANCIENT_RUNE_WATER" => ("Water", "dark_blue", 0x0000ff),
        "ANCIENT_RUNE_ENDER" => ("Ender", "dark_purple", 0x800080),
        "ANCIENT_RUNE_RAINBOW" => ("Rainbow", "light_purple", 0xff00ff),
        "ANCIENT_RUNE_SOULBOUND" => ("Soulbound", "dark_purple", 0x2f0075),
        "ANCIENT_RUNE_LIGHTNING" => ("Lightning", "yellow", 0xffff5f),
        "ANCIENT_RUNE_ENCHANTMENT" => ("Enchantment", "gold", 0xffd919),
        "ANCIENT_RUNE_VILLAGERS" => ("Villagers", "dark_red", 0xa01405),
        _ => return,
    };
    components.insert(
        "minecraft:firework_explosion".into(),
        Tag::compound([
            ("shape", Tag::String("burst".into())),
            ("colors", Tag::IntArray(vec![rgb].into())),
        ]),
    );
    components.insert(
        "minecraft:tooltip_display".into(),
        Tag::compound([(
            "hidden_components",
            Tag::List(vec![Tag::String("minecraft:firework_explosion".into())]),
        )]),
    );
    if !element.is_empty() {
        let bold = |value: &str, color: &str| {
            Tag::compound([
                ("text", Tag::String(value.into())),
                ("color", Tag::String(color.into())),
                ("bold", Tag::Byte(1)),
            ])
        };
        let name = Tag::compound([
            ("text", Tag::String("Ancient Rune ".into())),
            ("color", Tag::String("gray".into())),
            ("italic", Tag::Byte(0)),
            (
                "extra",
                Tag::List(vec![
                    bold("[", "dark_gray"),
                    bold(element, element_color),
                    bold("]", "dark_gray"),
                ]),
            ),
        ]);
        components.insert("minecraft:custom_name".into(), name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn paper_vanilla_altar_recipes_match_and_return_unmarked_items() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                CRAFTING
                    .iter()
                    .filter(|recipe| matches!(recipe.output.kind, Kind::Vanilla(_)))
                    .flat_map(|recipe| {
                        recipe
                            .inputs
                            .into_iter()
                            .flatten()
                            .chain([recipe.output.kind])
                    })
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        for (material, research_id, expected) in [
            (
                "minecraft:elytra",
                "elytra",
                [
                    "ELYTRA_SCALE",
                    "ANCIENT_RUNE_AIR",
                    "ELYTRA_SCALE",
                    "ANCIENT_RUNE_AIR",
                    "minecraft:leather_chestplate",
                    "ANCIENT_RUNE_AIR",
                    "ELYTRA_SCALE",
                    "ANCIENT_RUNE_AIR",
                    "ELYTRA_SCALE",
                ],
            ),
            (
                "minecraft:trident",
                "trident",
                [
                    "minecraft:nautilus_shell",
                    "REINFORCED_ALLOY_INGOT",
                    "minecraft:nautilus_shell",
                    "STAFF_ELEMENTAL_WATER",
                    "minecraft:diamond_sword",
                    "STAFF_ELEMENTAL_WATER",
                    "MAGIC_LUMP_3",
                    "minecraft:nether_star",
                    "MAGIC_LUMP_3",
                ],
            ),
            (
                "minecraft:totem_of_undying",
                "totem_of_undying",
                [
                    "ESSENCE_OF_AFTERLIFE",
                    "minecraft:emerald_block",
                    "ESSENCE_OF_AFTERLIFE",
                    "MAGIC_LUMP_3",
                    "COMMON_TALISMAN",
                    "MAGIC_LUMP_3",
                    "ESSENCE_OF_AFTERLIFE",
                    "minecraft:emerald_block",
                    "ESSENCE_OF_AFTERLIFE",
                ],
            ),
        ] {
            let output = Kind::Vanilla(material);
            let recipe = CRAFTING
                .iter()
                .find(|recipe| recipe.output.kind == output)
                .unwrap();
            let inputs = recipe.inputs.map(Option::unwrap);
            assert_eq!(inputs.map(Kind::id), expected);
            assert_eq!(recipe.research.id, research_id);
            let ring = PEDESTAL_PATTERN.map(|cell| inputs[cell].stack(&host, 1).unwrap());
            let catalyst = inputs[4].stack(&host, 1).unwrap();
            let found = ritual_recipe(&host, &catalyst, &ring).unwrap();
            let reward = found.output.kind.stack(&host, found.output.count).unwrap();
            assert!(output.matches(&host, &reward));
            assert_eq!(reward.count(), 1);
        }
    }

    #[test]
    fn pedestal_overflow_keeps_the_offering_on_delayed_veto_or_inventory_change() {
        use crate::hand_machine::craft_tests::CraftHost;
        use mod_api::prelude::PlayersHost;

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let guide = crate::guide::Guide::default();
        let pos = pedestals([22, 71, -18]).unwrap()[0];
        let holder = Holder::BlockEntity(pos);
        let player = host.player(1).unwrap();
        let level = host.active_level;
        host.game.level.block_entity(pos);
        let offering = host.stock("minecraft:diamond", 2);
        let marker = Compound::from([
            ("id".into(), Tag::String(ANCIENT_PEDESTAL.id().into())),
            (
                "item".into(),
                Tag::Compound(offering.to_nbt(&host).unwrap()),
            ),
        ]);
        DEVICE
            .set(&mut host.game.attachments, holder, marker.clone())
            .unwrap();
        let filler = host.stock("minecraft:oak_log", 64);
        let slots = &mut host.game.players.get_mut(1).unwrap().slots;
        for index in 0..36 {
            slots.insert(index, filler.clone());
        }
        let take = |host: &mut dyn ServerHost| {
            use_pedestal(&guide, host, player, level, pos, marker.clone(), false)
        };
        host.reject_at_commit = true;
        assert!(take(&mut host).is_err());
        host.reject_at_commit = false;
        assert!(host.transaction(|host, _| take(host)).is_err());
        host.spawn_callback = Some(|host| {
            let active = finishing_ritual(host, 800);
            RITUALS
                .set(&mut host.game.attachments, Holder::Server, active)
                .unwrap();
        });
        assert!(take(&mut host).is_err());
        assert!(host.drops.is_empty());
        RITUALS
            .set(&mut host.game.attachments, Holder::Server, Compound::new())
            .unwrap();
        host.spawn_callback = Some(|host| {
            host.game.players.get_mut(1).unwrap().slots.remove(&6);
        });
        assert!(take(&mut host).is_err());
        assert!(host.drops.is_empty());
        assert!(!host.game.players.get(1).unwrap().slots.contains_key(&6));
        assert_eq!(
            DEVICE
                .get_existing(&mut host.game.attachments, holder)
                .unwrap(),
            Some(marker.clone())
        );
        take(&mut host).unwrap();
        assert_eq!(
            host.game.players.get(1).unwrap().slots.get(&6),
            Some(&offering)
        );
        assert!(host.drops.is_empty());
        assert!(take(&mut host).is_err());
    }

    #[test]
    fn pedestal_treats_unlisted_storage_as_full_and_confirms_the_world_drop() {
        use crate::hand_machine::craft_tests::CraftHost;
        use mod_api::prelude::PlayersHost;

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let player = host.player(1).unwrap();
        let level = host.active_level;
        let pos = [-13, 71, 8];
        host.game.level.block_entity(pos);
        let item = host.stock("minecraft:diamond", 2);
        let filler = host.stock("minecraft:oak_log", 64);
        let marker = Compound::from([
            ("id".into(), Tag::String(ANCIENT_PEDESTAL.id().into())),
            ("item".into(), Tag::Compound(item.to_nbt(&host).unwrap())),
        ]);
        DEVICE
            .set(
                &mut host.game.attachments,
                Holder::BlockEntity(pos),
                marker.clone(),
            )
            .unwrap();
        host.hidden_slot = Some(0);
        let p = host.game.players.get_mut(1).unwrap();
        p.slots.extend((0..36).map(|slot| (slot, filler.clone())));
        let full = p.slots.clone();
        let guide = crate::guide::Guide::default();
        host.reject_at_commit = true;
        assert!(
            use_pedestal(&guide, &mut host, player, level, pos, marker.clone(), false).is_err()
        );
        assert!(host.drops.is_empty());
        host.reject_at_commit = false;
        use_pedestal(&guide, &mut host, player, level, pos, marker, false).unwrap();
        assert_eq!(host.drops, [([-13.0, 72.0, 8.0], item, 10)]);
        assert_eq!(host.game.players.get(1).unwrap().slots, full);
    }

    #[test]
    fn pedestal_pickup_merges_storage_before_dropping_only_overflow_and_rolls_back_refusal() {
        use crate::hand_machine::craft_tests::CraftHost;
        use mod_api::prelude::PlayersHost;

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = crate::guide::Guide::default();
        let pos = [-13, 71, 8];
        let holder = Holder::BlockEntity(pos);
        for mode in [GameMode::Creative, GameMode::Survival] {
            let mut host = CraftHost::new("minecraft:oak_log", None);
            host.game_mode = mode;
            let player = host.player(1).unwrap();
            let level = host.active_level;
            host.game.level.block_entity(pos);
            let mut offering = host.stock("minecraft:diamond", 3);
            offering
                .set_components(Compound::from([
                    ("minecraft:max_stack_size".into(), Tag::Int(4)),
                    (
                        "minecraft:custom_name".into(),
                        Tag::String("Keepsake".into()),
                    ),
                ]))
                .unwrap();
            let marker = Compound::from([
                ("id".into(), Tag::String(ANCIENT_PEDESTAL.id().into())),
                (
                    "item".into(),
                    Tag::Compound(offering.to_nbt(&host).unwrap()),
                ),
                ("projection_id".into(), Tag::String("redirect".into())),
            ]);
            DEVICE
                .set(&mut host.game.attachments, holder, marker.clone())
                .unwrap();
            let filler = host.stock("minecraft:oak_log", 64);
            let plain = host.stock("minecraft:diamond", 1);
            let slots = &mut host.game.players.get_mut(1).unwrap().slots;
            for index in 0..36 {
                slots.insert(index, filler.clone());
            }
            slots.insert(1, plain);
            slots.insert(30, offering.clone());
            slots.insert(-106, offering.clone());
            let mut expected = slots.clone();
            let take = |host: &mut CraftHost| {
                let marker = DEVICE
                    .get_existing(&mut host.game.attachments, holder)
                    .unwrap()
                    .unwrap();
                use_pedestal(&guide, host, player, level, pos, marker, false)
            };
            host.reject_entity = true;
            assert!(take(&mut host).is_err());
            host.reject_entity = false;
            host.game.frozen_player_handovers.insert(1, 42);
            assert!(take(&mut host).is_err());
            host.game.frozen_player_handovers.clear();
            assert!(host.drops.is_empty());
            assert_eq!(host.game.players.get(1).unwrap().slots, expected);
            assert_eq!(
                DEVICE
                    .get_existing(&mut host.game.attachments, holder)
                    .unwrap(),
                Some(marker)
            );

            if mode == GameMode::Survival {
                host.game.players.get_mut(1).unwrap().slots.remove(&2);
                expected.insert(2, offering.clone().shrink(1).unwrap());
            }
            take(&mut host).unwrap();
            expected.get_mut(&30).unwrap().set_count(4).unwrap();
            assert_eq!(host.game.players.get(1).unwrap().slots, expected);
            let saved = DEVICE
                .get_existing(&mut host.game.attachments, holder)
                .unwrap()
                .unwrap();
            assert!(!saved.contains_key(&"item".into()));
            assert!(!saved.contains_key(&"projection_id".into()));
            take(&mut host).unwrap();
            if mode == GameMode::Creative {
                assert_eq!(
                    host.drops,
                    [([-13.0, 72.0, 8.0], offering.shrink(1).unwrap(), 10)]
                );
            } else {
                assert!(host.drops.is_empty());
            }
            assert!(host.game.players.get(1).unwrap().given.is_empty());
            assert_eq!(host.game.players.get(1).unwrap().slots, expected);
        }
    }

    #[test]
    fn breaking_a_pedestal_returns_the_full_listener_edited_stack_without_a_creative_shell() {
        use mod_api::{
            __private::{game::block_entity_ref, parts_installation::block_key},
            BlockEntityRef, BlockPos, BlockStateRecord, ItemKey, LevelDimension,
        };

        struct Pedestal(ItemKey, Compound);
        impl LevelHost for Pedestal {
            fn item_key_by_name(&self, id: &str) -> Option<ItemKey> {
                (id == "minecraft:diamond").then_some(self.0)
            }
            fn block_entity_saved_attachment(
                &self,
                _: BlockEntityRef,
                namespace: &str,
                name: &str,
            ) -> Option<Compound> {
                (namespace == DEVICE.namespace && name == DEVICE.name).then(|| self.1.clone())
            }
        }

        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:diamond").unwrap()])
            .unwrap();
        let mut edited = Kind::Vanilla("minecraft:diamond").stack(&host, 3).unwrap();
        edited
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Offering".into()),
            )]))
            .unwrap();
        let marker = Compound::from([
            ("id".into(), Tag::String(ANCIENT_PEDESTAL.id().into())),
            ("item".into(), Tag::Compound(edited.to_nbt(&host).unwrap())),
        ]);
        let level = Pedestal(edited.item(), marker);
        let position = [3, 67, 7];
        let mut drops = Vec::new();
        let mut event = BlockDropsEvent {
            dimension: LevelDimension::Overworld,
            pos: BlockPos::new(3, 67, 7),
            state: BlockStateRecord::new(block_key(0), 0).into(),
            breaker: Some(1),
            breaker_entity: None,
            block_entity: Some(block_entity_ref(host.level.level(), position, 1)),
            tool: None,
            drops: &mut drops,
            experience: 0,
            cancelled: false,
        };
        restore_drops(&level, &mut event, crate::block_drops::Shell::Omit);
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].stack, edited);
    }

    #[test]
    fn paper_marker_archives_distinguish_absent_and_untyped_item_data() {
        let host = FakeHost::new();
        let empty: toml::Table = "[metadata]\nid = 'ANCIENT_PEDESTAL'".parse().unwrap();
        assert!(
            paper_ingredient(&host, ANCIENT_PEDESTAL, &empty)
                .unwrap()
                .is_none()
        );
        let untyped: toml::Table = "[metadata]\nid = 'ANCIENT_PEDESTAL'\nitem = 'opaque'"
            .parse()
            .unwrap();
        assert!(
            paper_ingredient(&host, ANCIENT_PEDESTAL, &untyped)
                .unwrap_err()
                .contains("remains archived")
        );
        let null: toml::Table =
            "null_metadata_keys = ['item']\n[metadata]\nid = 'ANCIENT_PEDESTAL'"
                .parse()
                .unwrap();
        assert!(
            paper_ingredient(&host, ANCIENT_PEDESTAL, &null)
                .unwrap()
                .is_none()
        );
        let wrong: toml::Table = "paper_inventory = ''\ninventory_preset = 'ANCIENT_ALTAR'"
            .parse()
            .unwrap();
        assert!(paper_ingredient(&host, ANCIENT_PEDESTAL, &wrong).is_err());
    }

    #[test]
    fn survival_altar_keeps_all_offerings_on_bad_data_then_repairs_a_legacy_spawner() {
        use crate::spawner_repair::{ALTAR, REINFORCED_SPAWNER};
        use mod_api::prelude::{ConfigHost, PlayersHost};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let mut host = crate::tests::click_world();
        let center = [0, 64, 0];
        let level = host.game.level.level();
        let player = host.player(1).unwrap();
        let ring = pedestals(center).unwrap();
        host.blocks = &[
            ([0, 64, 0], "minecraft:enchanting_table"),
            ([2, 64, -2], "minecraft:dispenser"),
            ([3, 64, 0], "minecraft:dispenser"),
            ([2, 64, 2], "minecraft:dispenser"),
            ([0, 64, 3], "minecraft:dispenser"),
            ([-2, 64, 2], "minecraft:dispenser"),
            ([-3, 64, 0], "minecraft:dispenser"),
            ([-2, 64, -2], "minecraft:dispenser"),
            ([0, 64, -3], "minecraft:dispenser"),
        ];
        let offerings = PEDESTAL_PATTERN.map(|i| ALTAR.inputs[i].unwrap().stack(&host, 1).unwrap());
        for (pos, item) in ring
            .into_iter()
            .zip(&offerings)
            .map(|(p, s)| (p, Some(s)))
            .chain([(center, None)])
        {
            host.game.level.block_entity(pos);
            let kind = if item.is_some() {
                ANCIENT_PEDESTAL
            } else {
                ANCIENT_ALTAR
            };
            let mut data = Compound::from([("id".into(), Tag::String(kind.id().into()))]);
            if let Some(item) = item {
                data.insert("item".into(), Tag::Compound(item.to_nbt(&host).unwrap()));
            }
            let store = host.devices.entry(pos).or_default();
            DEVICE.set(store, Holder::BlockEntity(pos), data).unwrap();
        }

        let unknown = old_spawner(&host, Tag::String("Type: Not A Mob".into()));
        let mut damaged = old_spawner(&host, Tag::String("Type: <Type>".into()));
        let entity = Tag::compound([("id", Tag::Int(42))]);
        let spawn = Tag::compound([("entity", entity)]);
        damaged
            .apply_components(&Compound::from([(
                "minecraft:block_entity_data".into(),
                Tag::compound([("SpawnData", spawn)]),
            )]))
            .unwrap();
        for catalyst in [unknown, damaged] {
            host.game
                .players
                .get_mut(1)
                .unwrap()
                .slots
                .insert(0, catalyst.clone());
            assert!(use_at(
                &plugin.guide,
                &mut host,
                player,
                level,
                center,
                true
            ));
            assert_eq!(
                host.game.players.get(1).unwrap().slots.get(&0),
                Some(&catalyst)
            );
            assert!(rituals(&mut host).unwrap().is_empty());
            assert_eq!(host.handler_messages.len(), 1);
            host.handler_messages.clear();
            for (pos, expected) in ring.into_iter().zip(&offerings) {
                let (_, data) = device(&mut host, level, pos).unwrap();
                assert_eq!(ingredient(&host, &data).as_ref(), Some(expected));
            }
        }

        let legacy = old_spawner(
            &host,
            Tag::compound([("", Tag::String("§7Type: §bCave Spider".into()))]),
        );
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .slots
            .insert(0, legacy);
        assert!(use_at(
            &plugin.guide,
            &mut host,
            player,
            level,
            center,
            true
        ));
        assert!(!host.game.players.get(1).unwrap().slots.contains_key(&0));
        let active = dimension_rituals(&rituals(&mut host).unwrap(), host.dimension()).unwrap();
        assert_eq!(active.len(), 1);
        let Some(Tag::Compound(nbt)) = active.get(&"0,64,0".into()) else {
            panic!("missing ritual")
        };
        let saved = Ritual::from_nbt(nbt).unwrap();
        assert_eq!(saved.creator, Some(player.uuid()));
        for (data, expected) in saved.ring.iter().zip(&offerings) {
            assert_eq!(ItemStack::from_nbt(&host, data).as_ref(), Some(expected));
        }
        let output = ItemStack::from_nbt(&host, &saved.output).unwrap();
        assert!(REINFORCED_SPAWNER.matches(&host, &output));
        assert_eq!(
            species_of(&output).as_deref(),
            Some("minecraft:cave_spider")
        );
    }

    fn old_spawner(host: &dyn Host, line: Tag) -> ItemStack {
        let mut stack = Kind::Vanilla("minecraft:spawner").stack(host, 1).unwrap();
        stack
            .set_components(Compound::from([
                (
                    "minecraft:custom_name".into(),
                    text("Broken Spawner", "red", false),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![
                        line,
                        text(
                            "Fractured, must be repaired in an Ancient Altar",
                            "red",
                            false,
                        ),
                    ]),
                ),
            ]))
            .unwrap();
        stack
    }

    #[test]
    fn altar_accepts_legacy_spawner_types_only_with_the_repair_ring() {
        use crate::spawner_repair::{ALTAR, BROKEN_SPAWNER, REINFORCED_SPAWNER};

        let host = crate::hand_machine::craft_tests::CraftHost::new("minecraft:oak_log", None);
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut ring =
            PEDESTAL_PATTERN.map(|cell| ALTAR.inputs[cell].unwrap().stack(&host, 1).unwrap());
        let old = old_spawner(&host, Tag::String("§7Type: §bCave Spider".into()));
        assert!(!BROKEN_SPAWNER.matches_ingredient(&host, &old));
        let tagged = BROKEN_SPAWNER.stack(&host, 1).unwrap();
        for _ in 0..8 {
            for catalyst in [&old, &tagged] {
                let recipe = ritual_recipe(&host, catalyst, &ring).unwrap();
                assert_eq!(recipe.output.kind, REINFORCED_SPAWNER);
                assert_eq!(recipe.output.count, 1);
            }
            ring.rotate_left(1);
        }
        ring[0] = host.stock("minecraft:diamond", 1);
        assert!(ritual_recipe(&host, &old, &ring).is_none());
    }

    fn repaired_species(
        host: &crate::hand_machine::craft_tests::CraftHost,
        old: &ItemStack,
    ) -> Option<String> {
        use crate::spawner_repair::{REINFORCED_SPAWNER, repair};

        let repaired = repair(host, old)?;
        assert!(REINFORCED_SPAWNER.matches(host, &repaired));
        let saved = repaired.to_nbt(host).unwrap();
        let restored = ItemStack::from_nbt(host, &saved).unwrap();
        species_of(&restored)
    }

    fn species_of(stack: &ItemStack) -> Option<String> {
        let parts = stack.components().unwrap().as_nbt();
        let Some(Tag::String(id)) = parts
            .get(&"minecraft:block_entity_data".into())
            .and_then(|data| data.get("SpawnData"))
            .and_then(|spawn| spawn.get("entity"))
            .and_then(|entity| entity.get("id"))
        else {
            panic!("repaired spawner lost its entity type");
        };
        Some(id.to_string().unwrap())
    }

    #[test]
    fn legacy_spawner_repair_keeps_the_species_from_mixed_nbt_lore() {
        let host = crate::hand_machine::craft_tests::CraftHost::new("minecraft:oak_log", None);
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let line = Tag::String("§7Type: §bCave Spider".into());
        for (line, expected) in [
            (line.clone(), "minecraft:cave_spider"),
            (Tag::compound([("", line)]), "minecraft:cave_spider"),
            (Tag::String("Type: <Type>".into()), "minecraft:pig"),
            (Tag::String("Fractured".into()), "minecraft:pig"),
        ] {
            let old = old_spawner(&host, line);
            assert_eq!(repaired_species(&host, &old).as_deref(), Some(expected));
        }
    }

    #[test]
    fn altar_rejects_invalid_spawner_types_instead_of_repairing_them_as_pigs() {
        use crate::spawner_repair::repair;

        let host = crate::hand_machine::craft_tests::CraftHost::new("minecraft:oak_log", None);
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for line in ["Type: Not A Mob", "Type: Zombie!", "Type: <bad>", "Type: "] {
            let old = old_spawner(&host, Tag::String(line.into()));
            assert!(repair(&host, &old).is_none(), "{line}");
        }
    }

    #[test]
    fn altar_uses_spawn_data_only_when_the_lore_does_not_specify_a_species() {
        let host = crate::hand_machine::craft_tests::CraftHost::new("minecraft:oak_log", None);
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (line, id, expected) in [
            ("Type: <Type>", "zombie", Some("minecraft:zombie")),
            ("Type: Cave Spider", "zombie", Some("minecraft:cave_spider")),
            ("Type: Not A Mob", "zombie", None),
            ("Type: <Type>", "not_a_mob", None),
        ] {
            let mut old = old_spawner(&host, Tag::String(line.into()));
            let entity = Tag::compound([("id", Tag::String(id.into()))]);
            let spawn = Tag::compound([("entity", entity)]);
            old.apply_components(&Compound::from([(
                "minecraft:block_entity_data".into(),
                Tag::compound([("SpawnData", spawn)]),
            )]))
            .unwrap();
            assert_eq!(
                repaired_species(&host, &old).as_deref(),
                expected,
                "{line} / {id}"
            );
        }
    }

    #[test]
    fn altar_distinguishes_malformed_spawn_data_from_an_untyped_spawner() {
        let host = crate::hand_machine::craft_tests::CraftHost::new("minecraft:oak_log", None);
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let untyped = Tag::Compound(Compound::new());
        for (spawn, expected) in [
            (Tag::compound([("entity", untyped)]), Some("minecraft:pig")),
            (
                Tag::compound([("entity", Tag::compound([("id", Tag::Int(42))]))]),
                None,
            ),
            (Tag::compound([("entity", Tag::Byte(0))]), None),
            (Tag::String("zombie".into()), None),
        ] {
            let mut old = old_spawner(&host, Tag::String("Type: <Type>".into()));
            old.apply_components(&Compound::from([(
                "minecraft:block_entity_data".into(),
                Tag::compound([("SpawnData", spawn.clone())]),
            )]))
            .unwrap();
            assert_eq!(
                repaired_species(&host, &old).as_deref(),
                expected,
                "{spawn:?}"
            );
        }
    }

    #[test]
    fn legacy_spawner_match_rejects_conflicting_identity_and_name_only_items() {
        use crate::spawner_repair::ALTAR;

        let host = crate::hand_machine::craft_tests::CraftHost::new("minecraft:oak_log", None);
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let ring = PEDESTAL_PATTERN.map(|cell| ALTAR.inputs[cell].unwrap().stack(&host, 1).unwrap());
        let old = old_spawner(&host, Tag::String("Type: Zombie".into()));
        let parts = old.components().unwrap().as_nbt();
        let mut wrong = host.stock("minecraft:diamond", 1);
        wrong.set_components(parts.clone()).unwrap();
        assert!(ritual_recipe(&host, &wrong, &ring).is_none());
        for (field, value) in [
            ("minecraft:custom_name", text("Spawner", "red", false)),
            ("minecraft:lore", Tag::List(vec![])),
            ("minecraft:custom_model_data", Tag::Int(42)),
            (
                "minecraft:custom_data",
                crate::items::paper_item_data("REINFORCED_SPAWNER"),
            ),
            (
                "minecraft:custom_data",
                Tag::compound([(
                    "PublicBukkitValues",
                    Tag::compound([(crate::items::ID_KEY, Tag::Int(1))]),
                )]),
            ),
        ] {
            let mut wrong = old.clone();
            wrong
                .apply_components(&Compound::from([(field.into(), value)]))
                .unwrap();
            assert!(ritual_recipe(&host, &wrong, &ring).is_none(), "{field}");
        }
        let mut renamed = host.stock("minecraft:spawner", 1);
        renamed
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                text("Broken Spawner", "red", false),
            )]))
            .unwrap();
        assert!(ritual_recipe(&host, &renamed, &ring).is_none());
    }

    #[test]
    fn the_paper_ring_accepts_rotations_but_not_mirrors_or_a_different_catalyst() {
        let mut host = FakeHost::new();
        let essence = CRAFTING
            .iter()
            .find(|recipe| recipe.output.kind == ESSENCE_OF_AFTERLIFE)
            .unwrap();
        host.registries
            .resolve_items(
                essence
                    .inputs
                    .into_iter()
                    .flatten()
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let catalyst = NECROTIC_SKULL.stack(&host, 1).unwrap();
        let ring =
            PEDESTAL_PATTERN.map(|cell| essence.inputs[cell].unwrap().stack(&host, 1).unwrap());
        for turns in 0..8 {
            let rotated = std::array::from_fn(|index| ring[(index + turns) % 8].clone());
            assert_eq!(
                ritual_recipe(&host, &catalyst, &rotated)
                    .unwrap()
                    .output
                    .kind,
                ESSENCE_OF_AFTERLIFE
            );
        }
        let reflected = std::array::from_fn(|index| ring[7 - index].clone());
        assert!(ritual_recipe(&host, &catalyst, &reflected).is_none());
        let wrong = ENDER_LUMP_3.stack(&host, 1).unwrap();
        assert!(ritual_recipe(&host, &wrong, &ring).is_none());
        assert_eq!(pedestals([-32, 64, -8]).unwrap()[0], [-30, 64, -10]);
        assert_eq!(pedestals([-32, 64, -8]).unwrap()[7], [-32, 64, -11]);
        assert!(pedestals([i32::MAX, 64, 0]).is_none());
        assert_eq!(MAGIC_CRAFTING[0].output.count, 4);
        assert_eq!(essence.research.cost, 19);
    }

    #[test]
    fn a_saved_ritual_keeps_the_next_stage_and_locks_exactly_its_nine_positions() {
        let altar = [15, 70, -16];
        let output = Compound::from([("id".into(), Tag::String("minecraft:gunpowder".into()))]);
        let first = Ritual {
            altar,
            creator: Some(32),
            finish_approved: false,
            due: 600,
            stage: 20,
            step_delay: 3,
            ring: std::array::from_fn(|_| Compound::new()),
            output: output.clone(),
        };
        let saved = first.into_nbt();
        let recovered = Ritual::from_nbt(&saved).unwrap();
        assert_eq!(recovered.due, 600);
        assert_eq!(recovered.step_delay, 3);
        assert_eq!(recovered.creator, Some(32));
        assert!(!recovered.finish_approved);
        assert_eq!(recovered.output, output);
        let mut legacy = saved.clone();
        legacy.remove(&"creator".into());
        assert!(Ritual::from_nbt(&legacy).unwrap().creator.is_none());
        assert_eq!(checked_pedestal(recovered.stage), Some(4));
        assert_eq!(
            (0..=FINISH_STAGE)
                .filter_map(checked_pedestal)
                .collect::<Vec<_>>(),
            (0..8).collect::<Vec<_>>()
        );
        let record = Compound::from([("15,70,-16".into(), Tag::Compound(saved))]);
        assert!(locked(&record, altar).unwrap());
        for pedestal in pedestals(altar).unwrap() {
            assert!(locked(&record, pedestal).unwrap());
        }
        assert!(!locked(&record, [15, 71, -16]).unwrap());
        assert_ne!(
            display_uuid("minecraft:overworld", altar).0,
            display_uuid("minecraft:the_nether", altar).0
        );
    }

    #[test]
    fn relocated_pedestal_displays_keep_exact_coordinates_and_distinct_persistent_ids() {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = mod_api::testing::FakeHost::new();
        let block = [1, 65, -4];
        assert_eq!(pedestal_display_position(block), [1.5, 66.2, -3.5]);
        let item = Compound::from([
            ("id".into(), Tag::String("minecraft:diamond".into())),
            ("count".into(), Tag::Int(3)),
        ]);
        let position = [44.25, 82.5, -40.75];
        let save = |host: &mut mod_api::testing::FakeHost, world| {
            track_redirect(host, "minecraft:overworld", block, world, position, &item).unwrap()
        };
        let nether = save(&mut host, "minecraft:the_nether");
        let overworld = save(&mut host, "minecraft:overworld");
        assert_ne!(overworld, nether);
        assert_eq!(save(&mut host, "minecraft:the_nether"), nether);
        let saved = REDIRECTS
            .get_existing(&mut host as &mut dyn ServerHost, Holder::Server)
            .unwrap()
            .unwrap();
        assert_eq!(saved.len(), 2);
        let Tag::Compound(projection) = &saved[&nether.as_str().into()] else {
            panic!("expected a saved projection");
        };
        assert_eq!(
            projection.get(&"source".into()),
            Some(&Tag::String("minecraft:overworld".into()))
        );
        assert_eq!(
            projection.get(&"dimension".into()),
            Some(&Tag::String("minecraft:the_nether".into()))
        );
        assert_eq!(
            projection.get(&"position".into()).and_then(read_position),
            Some(position)
        );
        assert_eq!(projection.get(&"item".into()), Some(&Tag::Compound(item)));
    }

    fn finishing_ritual(host: &crate::hand_machine::craft_tests::CraftHost, due: i64) -> Compound {
        let ritual = Ritual {
            altar: [22, 71, -18],
            creator: Some(42),
            finish_approved: false,
            due,
            stage: FINISH_STAGE,
            step_delay: DEFAULT_STEP_DELAY,
            ring: std::array::from_fn(|_| Compound::new()),
            output: host.stock("minecraft:oak_log", 1).to_nbt(host).unwrap(),
        };
        Compound::from([(
            "minecraft:overworld".into(),
            Tag::compound([("22,71,-18", Tag::Compound(ritual.into_nbt()))]),
        )])
    }

    #[test]
    fn altar_uses_only_readable_pending_stacks_before_spending_the_next_offering() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = crate::tests::click_world();
        host.blocks = &[([3, 64, 0], "minecraft:dispenser")];
        let level = host.game.level.level();
        let pos = [3, 64, 0];
        host.game.level.block_entity(pos);
        let stock = Kind::Vanilla("minecraft:stick")
            .stack(&host, 1)
            .unwrap()
            .to_nbt(&host)
            .unwrap();
        let missing = Compound::from([
            ("id".into(), Tag::String("addon:missing".into())),
            ("count".into(), Tag::Int(1)),
        ]);
        // Stage eight consumes the second offering. The first has already gone.
        for broken in [Some(1), Some(7), Some(8), None] {
            let mut ritual = Ritual {
                altar: [0, 64, 0],
                creator: Some(1),
                finish_approved: false,
                due: 100,
                stage: 8,
                step_delay: 8,
                ring: std::array::from_fn(|_| stock.clone()),
                output: stock.clone(),
            };
            ritual.ring[0] = missing.clone();
            match broken {
                Some(8) => ritual.output = missing.clone(),
                Some(index) => ritual.ring[index] = missing.clone(),
                None => {}
            }
            let marker = Compound::from([
                ("id".into(), Tag::String(ANCIENT_PEDESTAL.id().into())),
                ("item".into(), Tag::Compound(ritual.ring[1].clone())),
            ]);
            let holder = Holder::BlockEntity(pos);
            DEVICE
                .set(host.devices.entry(pos).or_default(), holder, marker.clone())
                .unwrap();
            let saved = Ritual::from_nbt(&ritual.into_nbt()).unwrap();
            let result = advance(&mut host, level, saved, 100);
            let after = DEVICE.get_existing(&mut host, holder).unwrap().unwrap();
            if broken.is_some() {
                assert_eq!(after, marker, "must preserve pedestal, broken = {broken:?}");
                assert!(result.is_err(), "retain the ritual for a retry");
            } else {
                assert!(matches!(result, Ok((Some(_), Effect::Consume(..)))));
                assert!(!after.contains_key(&"item".into()));
            }
        }
    }

    #[test]
    fn altar_tick_keeps_the_approved_result_until_the_item_passes_join() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let saved = finishing_ritual(&host, 601);
        RITUALS
            .set(&mut host.game.attachments, Holder::Server, saved)
            .unwrap();
        host.auxiliary_response = Some(Some(
            serde_json::json!({"id":"minecraft:diamond","count":2}).to_string(),
        ));
        host.tick_time = Some(601);
        host.reject_at_commit = true;
        tick(&mut host, level);
        assert!(host.drops.is_empty());
        let all = rituals(&mut host).unwrap();
        let active = dimension_rituals(&all, "minecraft:overworld").unwrap();
        assert!(locked(&active, [22, 71, -18]).unwrap());
        let Some(Tag::Compound(record)) = active.get(&"22,71,-18".into()) else {
            panic!("join refusal must preserve the edited ritual result");
        };
        let pending = Ritual::from_nbt(record).unwrap();
        assert!(pending.finish_approved);
        assert_eq!(pending.due, 602);
        let diamonds = host.stock("minecraft:diamond", 2);
        assert_eq!(pending.output, diamonds.to_nbt(&host).unwrap());

        host.reject_at_commit = false;
        host.auxiliary_response = Some(None);
        tick(&mut host, level);
        assert!(host.drops.is_empty(), "do not retry before the due tick");
        for now in [602, 603] {
            host.tick_time = Some(now);
            tick(&mut host, level);
        }
        assert!(rituals(&mut host).unwrap().is_empty());
        assert_eq!(host.auxiliary_actions.len(), 1);
        assert_eq!(host.drops.len(), 1);
        assert_eq!(host.drops[0].1, diamonds);
        assert_eq!(host.drops[0].2, 10);
    }

    #[test]
    fn altar_tick_retracts_only_its_drop_if_join_replaces_the_ritual() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let saved = finishing_ritual(&host, 601);
        RITUALS
            .set(&mut host.game.attachments, Holder::Server, saved)
            .unwrap();
        host.tick_time = Some(601);
        let existing = ([2.0, 64.0, 3.0], host.stock("minecraft:diamond", 1), 10);
        host.drops.push(existing.clone());
        host.spawn_callback = Some(|host| {
            let replacement = finishing_ritual(host, 800);
            RITUALS
                .set(&mut host.game.attachments, Holder::Server, replacement)
                .unwrap();
        });
        tick(&mut host, level);
        assert!(host.spawn_callback.is_none());
        assert_eq!(rituals(&mut host).unwrap(), finishing_ritual(&host, 800));
        assert_eq!(host.drops, [existing]);
    }

    #[test]
    fn altar_completion_cancels_quietly_or_retries_an_approved_output_without_dispatching_again() {
        use crate::hand_machine::craft_tests::CraftHost;
        use serde_json::json;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let altar = [22, 71, -18];
        let level = host.active_level;
        let output = host.stock("minecraft:oak_log", 1).to_nbt(&host).unwrap();
        let ritual = || Ritual {
            altar,
            creator: Some(42),
            finish_approved: false,
            due: 600,
            stage: FINISH_STAGE,
            step_delay: STEP_DELAY.load(Ordering::Relaxed),
            ring: std::array::from_fn(|_| Compound::new()),
            output: output.clone(),
        };
        host.auxiliary_response = Some(None);
        assert!(matches!(
            advance(&mut host, level, ritual(), 600),
            Ok((None, Effect::Quiet))
        ));
        assert!(host.drops.is_empty());
        assert_eq!(
            host.auxiliary_actions[0],
            (
                "slimefun:ancient_altar_craft".into(),
                json!({"player":crate::pm_profile::uuid_string(42),"dimension":"minecraft:overworld","position":altar}),
                json!({"id":"minecraft:oak_log","count":1}),
            )
        );
        host.auxiliary_response = Some(Some(
            json!({"id":"minecraft:diamond","count":2}).to_string(),
        ));
        host.reject_entity = true;
        let Ok((Some(pending), Effect::Quiet)) = advance(&mut host, level, ritual(), 600) else {
            panic!("expected a persisted approved result");
        };
        assert_eq!(pending.due, 601);
        let pending = Ritual::from_nbt(&pending.into_nbt()).unwrap();
        assert!(pending.finish_approved);
        host.reject_entity = false;
        host.auxiliary_response = Some(None);
        assert!(matches!(
            advance(&mut host, level, pending, 601),
            Ok((None, Effect::Finish([22, 71, -18], ..)))
        ));
        assert_eq!(host.auxiliary_actions.len(), 2);
        assert_eq!(host.drops.len(), 1);
        assert_eq!(host.drops[0].1, host.stock("minecraft:diamond", 2));
    }

    fn altar_rows(saved: &mut Compound) -> &mut Compound {
        let Tag::Compound(rows) = saved.get_mut(&"minecraft:overworld".into()).unwrap() else {
            unreachable!()
        };
        rows
    }

    #[test]
    fn altar_lock_contains_damaged_rows_without_blocking_distant_rituals() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (key, damaged) in [
            ("0,71,0", Tag::Byte(0)),
            (
                "broken",
                Tag::compound([("altar", Tag::IntArray(vec![0, 71, 0].into()))]),
            ),
        ] {
            let mut host = CraftHost::new("minecraft:oak_log", None);
            let level = host.active_level;
            let mut saved = finishing_ritual(&host, 601);
            let rows = altar_rows(&mut saved);
            rows.insert(key.into(), damaged.clone());
            assert_eq!(locked(rows, [0, 71, 0]), Ok(true));
            assert_eq!(locked(rows, [3, 71, 0]), Ok(true));
            assert_eq!(locked(rows, [6, 71, 0]), Ok(false));
            RITUALS
                .set(&mut host.game.attachments, Holder::Server, saved)
                .unwrap();
            for now in [601, 602] {
                host.tick_time = Some(now);
                tick(&mut host, level);
            }
            assert_eq!(host.auxiliary_actions.len(), 1);
            assert_eq!(host.drops.len(), 1);
            let saved = rituals(&mut host).unwrap();
            assert_eq!(
                dimension_rituals(&saved, "minecraft:overworld").unwrap(),
                Compound::from([(key.into(), damaged)])
            );
        }
        let edge = Compound::from([("2147483647,71,0".into(), Tag::Byte(0))]);
        assert_eq!(locked(&edge, [9, 71, 0]), Ok(false));
        assert_eq!(locked(&edge, [i32::MAX - 3, 71, 0]), Ok(true));
    }

    #[test]
    fn altar_lock_preserves_misplaced_and_overlapping_rituals_on_reload() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for key in ["022,71,-18", "0,71,0", "28,71,-18", "unknown"] {
            let mut host = CraftHost::new("minecraft:oak_log", None);
            let level = host.active_level;
            let mut saved = finishing_ritual(&host, 601);
            let rows = altar_rows(&mut saved);
            let Tag::Compound(mut other) = rows[&"22,71,-18".into()].clone() else {
                unreachable!()
            };
            match key {
                "0,71,0" => {
                    rows.clear();
                    rows.insert(key.into(), Tag::Compound(other));
                    assert_eq!(locked(rows, [3, 71, 0]), Ok(true));
                    assert_eq!(locked(rows, [25, 71, -18]), Ok(true));
                    assert_eq!(locked(rows, [9, 71, 0]), Ok(false));
                }
                "28,71,-18" => {
                    // Two otherwise valid rituals would consume the same pedestal at x=25.
                    other.insert("altar".into(), Tag::IntArray(vec![28, 71, -18].into()));
                    rows.insert(key.into(), Tag::Compound(other));
                }
                "unknown" => {
                    rows.insert(key.into(), Tag::Byte(0));
                    assert!(locked(rows, [9, 71, 0]).is_err());
                }
                _ => {
                    rows.insert(key.into(), Tag::Compound(other));
                }
            }
            RITUALS
                .set(&mut host.game.attachments, Holder::Server, saved.clone())
                .unwrap();
            host.tick_time = Some(601);
            tick(&mut host, level);
            assert_eq!(host.drops.len(), 0, "{key}");
            assert!(host.auxiliary_actions.is_empty(), "{key}");
            assert_eq!(rituals(&mut host).unwrap(), saved, "{key}");
        }
    }

    #[test]
    fn altar_lock_rechecks_shared_pedestals_after_the_spawn_listener() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let saved = finishing_ritual(&host, 601);
        RITUALS
            .set(&mut host.game.attachments, Holder::Server, saved)
            .unwrap();
        host.spawn_callback = Some(|host| {
            let mut saved = rituals(host).unwrap();
            let rows = altar_rows(&mut saved);
            rows.insert("28,71,-18".into(), Tag::Byte(0));
            RITUALS
                .set(&mut host.game.attachments, Holder::Server, saved)
                .unwrap();
        });
        for now in [601, 602] {
            host.tick_time = Some(now);
            tick(&mut host, level);
        }
        assert!(host.spawn_callback.is_none());
        assert_eq!(host.auxiliary_actions.len(), 1);
        assert!(host.drops.is_empty());
        let mut expected = finishing_ritual(&host, 601);
        altar_rows(&mut expected).insert("28,71,-18".into(), Tag::Byte(0));
        assert_eq!(rituals(&mut host).unwrap(), expected);
    }
}
