// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    Compound, GameMode, Hand, Host, HostTransaction, ItemPlace, ItemStack, LevelRef, PlayerRef,
    ServerHost, SoundSource, Tag,
};

use crate::{
    elemental_staves::{STAFF_ELEMENTAL_WATER, STAFF_ELEMENTAL_WIND},
    enchantment_rune::ANCIENT_RUNE_LIGHTNING,
    guide::Guide,
    hologram_projector::colored_lore,
    items::{ENDER_LUMP_3, Kind, item, item_id},
    random::natural_drop_position,
    recipes::{CraftingRecipe, Research, Stack},
    research,
    snacks::MAGIC_SUGAR,
};

item!(
    STAFF_ELEMENTAL_STORM,
    "stick",
    "Elemental Staff - Storm",
    "gold",
    None,
    None
);

pub(super) const RESEARCH: Research = Research {
    id: "storm_staff",
    name: "Storm Staff",
    cost: 30,
};
const LIGHTNING: Option<Kind> = Some(ANCIENT_RUNE_LIGHTNING);
const ENDER: Option<Kind> = Some(ENDER_LUMP_3);

pub(crate) const ALTAR: CraftingRecipe = CraftingRecipe {
    inputs: [
        LIGHTNING,
        ENDER,
        LIGHTNING,
        Some(STAFF_ELEMENTAL_WATER),
        Some(MAGIC_SUGAR),
        Some(STAFF_ELEMENTAL_WIND),
        LIGHTNING,
        ENDER,
        LIGHTNING,
    ],
    output: Stack {
        kind: STAFF_ELEMENTAL_STORM,
        count: 1,
    },
    research: &RESEARCH,
};

const PDC: &str = "slimefun:stormstaff_usage";
const MAX_USES: i32 = 8;

fn uses_line(count: i32, chinese: bool) -> Tag {
    if chinese {
        return colored_lore(&format!("&7剩余可用 &e{count} &7次"));
    }
    let unit = if count > 1 { "Uses" } else { "Use" };
    colored_lore(&format!("&e{count} {unit} &7left"))
}

pub(crate) fn localize_uses(line: &str) -> Option<Tag> {
    let (counter, tail) = line.strip_prefix("§e")?.split_once("§7")?;
    let (count, unit) = counter.trim().split_once(' ')?;
    if tail.trim() != "left" || !matches!(unit.trim(), "Use" | "Uses") {
        return None;
    }
    Some(uses_line(count.parse().ok()?, true))
}

fn is_local_uses(line: &str) -> bool {
    line.strip_prefix("§7剩余可用")
        .and_then(|line| line.trim_start().strip_prefix("§e"))
        .and_then(|line| line.split_once("§7"))
        .is_some_and(|(count, tail)| tail.trim() == "次" && count.trim().parse::<i32>().is_ok())
}

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    if id != STAFF_ELEMENTAL_STORM.id() {
        return;
    }
    components.insert(
        "minecraft:custom_name".into(),
        colored_lore("&6Elemental Staff &7- &8&oStorm"),
    );
    components.insert(
        "minecraft:lore".into(),
        Tag::List(vec![
            colored_lore(""),
            colored_lore("&7Element: &8&oStorm"),
            colored_lore(""),
            colored_lore("&eRight Click&7 to summon a lightning"),
            uses_line(MAX_USES, false),
        ]),
    );
    components.insert(
        "minecraft:enchantments".into(),
        Tag::compound([("minecraft:unbreaking", Tag::Int(1))]),
    );
}

fn remaining(stack: &ItemStack) -> i32 {
    match stack
        .components()
        .and_then(|patch| patch.as_nbt().get(&"minecraft:custom_data".into()))
        .and_then(|custom| custom.get("PublicBukkitValues"))
        .and_then(|values| values.get(PDC))
    {
        Some(Tag::Int(uses)) => *uses,
        _ => MAX_USES,
    }
}

fn used_staff(mut stack: ItemStack, uses: i32) -> Option<ItemStack> {
    let patch = stack.components().map(|patch| patch.as_nbt());
    let mut custom = match patch.and_then(|patch| patch.get(&"minecraft:custom_data".into())) {
        Some(Tag::Compound(custom)) => custom.clone(),
        None => Compound::new(),
        Some(_) => return None,
    };
    let Tag::Compound(values) = custom
        .entry("PublicBukkitValues".into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return None;
    };
    values.insert(PDC.into(), Tag::Int(uses));
    let mut lore = match patch.and_then(|patch| patch.get(&"minecraft:lore".into())) {
        Some(Tag::List(lore)) => lore.clone(),
        None => Vec::new(),
        Some(_) => return None,
    };
    if lore.is_empty() {
        lore.push(uses_line(uses, true));
    } else if let Some((line, chinese)) = lore.iter_mut().find_map(|line| {
        let text = crate::network_runtime::paper_text(line)?;
        if is_local_uses(&text) {
            Some((line, true))
        } else {
            localize_uses(&text).map(|_| (line, false))
        }
    }) {
        *line = uses_line(uses, chinese);
    }
    stack
        .apply_components(&Compound::from([
            ("minecraft:custom_data".into(), Tag::Compound(custom)),
            ("minecraft:lore".into(), Tag::List(lore)),
        ]))
        .ok()?;
    Some(stack)
}

struct Wear {
    replacement: Option<ItemStack>,
    split: Option<SplitReturn>,
}

// LimitedUseItem wears out even in creative. A single worn staff replaces
// the clicked stack, whereas a split staff needs a separate destination.
fn wear(host: &dyn ServerHost, player: PlayerRef, stack: &ItemStack) -> Option<Wear> {
    let uses = remaining(stack);
    let one = stack.clone().split(1);
    let mut wear = Wear {
        replacement: one.remainder,
        split: None,
    };
    if uses != 1 {
        let worn = used_staff(one.taken?, uses.wrapping_sub(1))?;
        if wear.replacement.is_none() {
            wear.replacement = Some(worn);
        } else {
            wear.split = Some(split_return(host, player, worn)?);
        }
    }
    Some(wear)
}

enum SplitReturn {
    Storage(u32, ItemStack),
    Overflow(ItemStack, Vec<(u32, ItemStack)>),
}

fn split_return(
    host: &dyn ServerHost,
    player: PlayerRef,
    mut worn: ItemStack,
) -> Option<SplitReturn> {
    let before = player.inventory_slots(host)?;
    let maximum = match worn
        .components()
        .and_then(|patch| patch.as_nbt().get(&"minecraft:max_stack_size".into()))
    {
        Some(Tag::Int(size)) => u32::try_from(*size).ok()?,
        _ => host.max_stack_size(worn.item())?,
    };
    // Bukkit's storage inventory merges into its first compatible partial stack,
    // then puts the separate worn item in its first empty slot.
    if let Some((slot, existing)) = before
        .iter()
        .filter(|(cell, existing)| {
            *cell < 36 && existing.count() < maximum && existing.is_stackable_with(&worn)
        })
        .min_by_key(|(cell, _)| *cell)
    {
        worn.set_count(existing.count() + 1).ok()?;
        return Some(SplitReturn::Storage(*slot, worn));
    }
    for slot in 0..36 {
        if before.iter().all(|(used, _)| *used != slot)
            && host.player_inventory_slot_empty(player, slot)?
        {
            return Some(SplitReturn::Storage(slot, worn));
        }
    }
    Some(SplitReturn::Overflow(worn, before))
}

fn clicked_slot(host: &dyn Host, player: PlayerRef, hand: Hand) -> Option<u32> {
    match hand {
        Hand::Main => u32::try_from(player.selected_slot(host)?).ok(),
        Hand::Off => Some(40),
    }
}

fn targeted_block(host: &dyn Host, player: PlayerRef, level: LevelRef) -> Option<[i32; 3]> {
    let entity = player.entity();
    let (bottom, height) = level.height(host)?;
    let mut target = None;
    let [yaw, pitch] = entity.rotation(host)?;
    for pos in crate::seismic_axe::sight_cells(
        entity.eye_position(host)?,
        crate::seismic_axe::direction([yaw, pitch]),
        30.0,
    ) {
        target = Some(pos);
        if pos[1] < bottom || pos[1] >= bottom + height {
            continue;
        }
        let block = level.block(host, pos)?.id(host);
        if !matches!(
            block.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            break;
        }
    }
    target.filter(|&pos| level.is_loaded(host, pos))
}

/// A recognized staff returns whether Paper also canceled the vanilla click.
pub(crate) fn use_held(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    stack: &ItemStack,
    guide: &Guide,
) -> Option<bool> {
    let material = stack.item().id(host);
    let shears = material == "minecraft:shears"
        && item_id(stack).as_deref() == Some(STAFF_ELEMENTAL_STORM.id());
    if !shears && !STAFF_ELEMENTAL_STORM.matches(host, stack) {
        return None;
    }
    let mode = player.game_mode(host)?;
    if mode == GameMode::Spectator {
        return Some(false);
    }
    if !research::can_use(host, player, &RESEARCH) {
        guide.tell_missing_research(host, player, STAFF_ELEMENTAL_STORM.id());
        return Some(true);
    }
    strike(host, player, hand, stack, guide, mode, shears)
}

/// The tool has already paid its charge and checked its own research. Paper
/// targets the same block but returns before food and wear for shears.
pub(crate) fn use_multi_tool(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    stack: &ItemStack,
    guide: &Guide,
) {
    if let Some(mode) = player.game_mode(host)
        && mode != GameMode::Spectator
        && crate::multi_tool::is_tool(host, stack)
    {
        let _ = strike(host, player, hand, stack, guide, mode, true);
    }
}

fn strike(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    stack: &ItemStack,
    guide: &Guide,
    mode: GameMode,
    shears: bool,
) -> Option<bool> {
    let food = player.food(host)?.level;
    if food < 4 && mode != GameMode::Creative {
        guide.tell_use_message(host, player, "hungry");
        return Some(false);
    }
    let level = player.level(host)?;
    let Some(target) = targeted_block(host, player, level) else {
        return Some(false);
    };
    if !level.allow_player_attack_at(host, player, target) {
        guide.tell_use_message(host, player, "no-pvp");
        return Some(false);
    }
    let place = ItemPlace::PlayerHand {
        player: player.uuid(),
        hand,
    };
    if place.stack(host).as_ref() != Some(stack) {
        return Some(true);
    }
    let Some(slot) = clicked_slot(host, player, hand) else {
        return Some(true);
    };
    let plan = if shears {
        None
    } else {
        let Some(plan) = wear(host, player, stack) else {
            return Some(true);
        };
        Some(plan)
    };
    let split = plan.as_ref().and_then(|wear| wear.split.as_ref());

    // A spawn in a transaction only reserves a handle. Wait for the actual
    // entity-join verdict before charging the player or calling lightning.
    let drop = if let Some(SplitReturn::Overflow(worn, _)) = split {
        let Some(at) = player.entity().position(host) else {
            return Some(true);
        };
        let at = natural_drop_position(host, level, at);
        let Some(drop) = crate::item_spawn::confirmed_return(host, level, at, worn.clone()) else {
            return Some(true);
        };
        Some(drop)
    } else {
        None
    };
    let cast = host.transaction(|host, _| {
        // Join listeners can change the player's hand, storage, or food.
        if place.stack(host).as_ref() != Some(stack)
            || clicked_slot(host, player, hand) != Some(slot)
            || player.level(host) != Some(level)
            || player.game_mode(host) != Some(mode)
            || player.food(host).map(|food| food.level) != Some(food)
        {
            return Err(());
        }
        // An unlisted item may have been removed by a join listener without
        // changing the visible snapshot. The drop must still be necessary.
        if let Some(SplitReturn::Overflow(worn, before)) = split
            && !matches!(
                split_return(host, player, worn.clone()),
                Some(SplitReturn::Overflow(_, after)) if &after == before
            )
        {
            return Err(());
        }
        if let Some(wear) = &plan {
            player
                .set_inventory_slot(host, slot, wear.replacement.clone())
                .map_err(|_| ())?;
            if let Some(SplitReturn::Storage(cell, worn)) = split {
                player
                    .set_inventory_slot(host, *cell, Some(worn.clone()))
                    .map_err(|_| ())?;
            }
        }
        // The Bukkit strike is naturally attributed even for a player who cast it.
        level
            .strike_lightning(host, target.map(f64::from), false)
            .then_some(())
            .ok_or(())
    });
    if cast.is_err() {
        if let Some(drop) = drop {
            let _ = drop.discard(host);
        }
        return Some(true);
    }
    if !shears {
        if mode != GameMode::Creative {
            let _ = player.set_food_level(host, food - 4);
        }
        if remaining(stack) == 1 {
            let _ = player.play_sound(
                host,
                "minecraft:entity.item.break",
                SoundSource::Players,
                1.0,
                1.0,
            );
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn paper_storm_usage_survives_stack_updates_with_localized_and_legacy_lore() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:stick").unwrap()])
            .unwrap();
        let fresh = STAFF_ELEMENTAL_STORM.stack(&host, 1).unwrap();
        assert_eq!(remaining(&fresh), 8);
        let mut imported = fresh.clone();
        imported
            .apply_components(&Compound::from([
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![colored_lore("&bPrevious lore"), uses_line(2, false)]),
                ),
                (
                    "minecraft:custom_data".into(),
                    Tag::compound([
                        ("Witness", Tag::Int(100)),
                        (
                            "PublicBukkitValues",
                            Tag::compound([
                                (PDC, Tag::Int(2)),
                                (
                                    "slimefun:slimefun_item",
                                    Tag::String(STAFF_ELEMENTAL_STORM.id().into()),
                                ),
                            ]),
                        ),
                    ]),
                ),
            ]))
            .unwrap();
        assert_eq!(remaining(&imported), 2);
        let used = used_staff(imported, 1).unwrap();
        assert_eq!(remaining(&used), 1);

        let lore = |stack: &ItemStack| {
            let patch = stack.components().unwrap().as_nbt();
            let Tag::List(lines) = patch.get(&"minecraft:lore".into()).unwrap() else {
                panic!("expected a list");
            };
            lines
                .iter()
                .filter_map(crate::network_runtime::paper_text)
                .collect::<Vec<_>>()
        };
        assert!(
            lore(&used)
                .iter()
                .any(|line| line.contains("§e1 Use §7left"))
        );
        assert!(
            lore(&used)
                .iter()
                .any(|line| line.contains("Previous lore"))
        );
        let values = used.components().unwrap().as_nbt();
        assert_eq!(
            values
                .get(&"minecraft:custom_data".into())
                .unwrap()
                .get("Witness"),
            Some(&Tag::Int(100))
        );
        assert!(
            lore(&used_staff(fresh.clone(), 7).unwrap())
                .iter()
                .any(|line| line.contains("剩余可用 §e7 §7次"))
        );

        // Paper imports can attach the spacer to the following colored run.
        for line in ["&7剩余可用 &e8&7 次", "&e8 Uses&7 left"] {
            let mut imported = fresh.clone();
            let other_line = colored_lore("&b原有记录");
            imported
                .apply_components(&Compound::from([(
                    "minecraft:lore".into(),
                    Tag::List(vec![other_line, colored_lore(line)]),
                )]))
                .unwrap();
            let worn = used_staff(imported, 7).unwrap();
            let expected = if line.contains("剩余可用") {
                "§7剩余可用 §e7 §7次"
            } else {
                "§e7 Uses §7left"
            };
            assert_eq!(lore(&worn), ["§b原有记录", expected]);
            assert_eq!(remaining(&worn), 7);
        }
    }
}

#[cfg(test)]
#[path = "storm_staff_target_tests.rs"]
mod target_tests;
