// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    Compound, Hand, Host, HostTransaction, ItemPlace, ItemStack, PlayerRef, ServerHost, Tag,
};

use crate::{
    factory::charging_bench,
    guide::Guide,
    hologram_projector::colored_lore,
    items::{
        BILLON_INGOT, CARBONADO, DAMASCUS_STEEL_INGOT, DURALUMIN_INGOT, Kind,
        REINFORCED_ALLOY_INGOT, SMALL_CAPACITOR, SOLDER_INGOT, STEEL_INGOT, item, item_id,
    },
    jet_boots::CARBONADO_TOOLS,
    network_recipes::{LARGE_CAPACITOR, MEDIUM_CAPACITOR},
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

pub(crate) const USE_COST: f32 = 0.3;
const CUSTOM_DATA: &str = "minecraft:custom_data";
const PUBLIC_VALUES: &str = "PublicBukkitValues";
const MODE_KEY: &str = "slimefun:multitool_mode";
const LORE: &str = "minecraft:lore";
const MODE_LINE: &str = "§8⇨ §7Mode: ";

pub(crate) const RESEARCH: Research = Research {
    id: "multitools",
    name: "Multi Tools",
    cost: 18,
};

struct Tier {
    item: Kind,
    level: &'static str,
    material: &'static str,
    capacity: f32,
    recipe: CraftingRecipe,
}

item!(
    DURALUMIN_MULTI_TOOL,
    "shears",
    "Multi Tool",
    "blue",
    None,
    None
);
item!(
    SOLDER_MULTI_TOOL,
    "shears",
    "Multi Tool",
    "blue",
    None,
    None
);
item!(
    BILLON_MULTI_TOOL,
    "shears",
    "Multi Tool",
    "blue",
    None,
    None
);
item!(STEEL_MULTI_TOOL, "shears", "Multi Tool", "blue", None, None);
item!(
    DAMASCUS_STEEL_MULTI_TOOL,
    "shears",
    "Multi Tool",
    "blue",
    None,
    None
);
item!(
    REINFORCED_ALLOY_MULTI_TOOL,
    "shears",
    "Multi Tool",
    "blue",
    None,
    None
);
item!(
    CARBONADO_MULTI_TOOL,
    "shears",
    "Multi Tool",
    "blue",
    None,
    None
);

const fn tier(
    item: Kind,
    level: &'static str,
    material: &'static str,
    capacity: f32,
    ingot: Kind,
    capacitor: Kind,
    research: &'static Research,
) -> Tier {
    Tier {
        item,
        level,
        material,
        capacity,
        recipe: CraftingRecipe {
            inputs: [
                Some(ingot),
                None,
                Some(ingot),
                Some(ingot),
                Some(capacitor),
                Some(ingot),
                None,
                Some(ingot),
                None,
            ],
            output: Stack {
                kind: item,
                count: 1,
            },
            research,
        },
    }
}

const TIERS: [Tier; 7] = [
    tier(
        DURALUMIN_MULTI_TOOL,
        "I",
        "Duralumin",
        20.0,
        DURALUMIN_INGOT,
        SMALL_CAPACITOR,
        &RESEARCH,
    ),
    tier(
        SOLDER_MULTI_TOOL,
        "II",
        "Solder",
        30.0,
        SOLDER_INGOT,
        SMALL_CAPACITOR,
        &RESEARCH,
    ),
    tier(
        BILLON_MULTI_TOOL,
        "III",
        "Billon",
        40.0,
        BILLON_INGOT,
        SMALL_CAPACITOR,
        &RESEARCH,
    ),
    tier(
        STEEL_MULTI_TOOL,
        "IV",
        "Steel",
        50.0,
        STEEL_INGOT,
        SMALL_CAPACITOR,
        &RESEARCH,
    ),
    tier(
        DAMASCUS_STEEL_MULTI_TOOL,
        "V",
        "Damascus Steel",
        60.0,
        DAMASCUS_STEEL_INGOT,
        SMALL_CAPACITOR,
        &RESEARCH,
    ),
    tier(
        REINFORCED_ALLOY_MULTI_TOOL,
        "VI",
        "Reinforced Alloy",
        75.0,
        REINFORCED_ALLOY_INGOT,
        MEDIUM_CAPACITOR,
        &RESEARCH,
    ),
    tier(
        CARBONADO_MULTI_TOOL,
        "VII",
        "Carbonado",
        100.0,
        CARBONADO,
        LARGE_CAPACITOR,
        &CARBONADO_TOOLS,
    ),
];

pub(crate) fn recipes() -> impl Iterator<Item = &'static CraftingRecipe> {
    TIERS.iter().map(|tier| &tier.recipe)
}

fn tool(id: &str) -> Option<&'static Tier> {
    TIERS.iter().find(|tier| tier.item.id() == id)
}

fn held_tool(host: &dyn Host, item: &ItemStack) -> Option<&'static Tier> {
    tool(&item_id(item)?).filter(|tier| tier.item.matches(host, item))
}

pub(crate) fn is_tool(host: &dyn Host, item: &ItemStack) -> bool {
    held_tool(host, item).is_some()
}

/// A menu belongs to the physical tool and slot, even when that slot
/// delegates to an action configured on a different tier.
pub(crate) fn tool_binding(host: &dyn Host, stack: &ItemStack) -> Option<(&'static str, usize)> {
    let tier = held_tool(host, stack)?;
    let index = mode_index(stack);
    (index < mode_count(tier)).then_some((tier.item.id(), index))
}

pub(crate) fn charge_spec(id: &str) -> Option<(&'static str, f32)> {
    let tier = tool(id)?;
    Some((tier.item.material(), tier.capacity))
}

// SlimefunItems makes all seven tools unbreakable. Restore the missing
// component on earlier Horizon tools when they are next updated in place.
pub(crate) fn ensure_unbreakable(patch: &mut Compound) {
    if !patch.contains_key(&"!minecraft:unbreakable".into()) {
        patch
            .entry("minecraft:unbreakable".into())
            .or_insert_with(|| Tag::Compound(Compound::new()));
    }
}

pub(crate) fn decorate(id: &str, patch: &mut Compound) {
    let Some(tier) = tool(id) else { return };
    ensure_unbreakable(patch);
    patch.insert(
        "minecraft:custom_name".into(),
        colored_lore(&format!("&9Multi Tool &7- &e{}", tier.level)),
    );
    patch.insert(
        LORE.into(),
        Tag::List(vec![
            Tag::String("".into()),
            colored_lore(&format!("&8⇨ &7Material: &b{}", tier.material)),
            colored_lore(&format!("&8⇨ &e⚡ &70 / {} J", tier.capacity as u32)),
            Tag::String("".into()),
            colored_lore("&eRight Click&7 to use"),
            colored_lore("&eCrouch & Right Click&7 to switch modes"),
        ]),
    );
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    Crafter,
    Eye,
    Wind,
    Grapple,
    GoldPan,
    NetherPan,
    Water,
    Storm,
    Scanner,
    Dustbin,
    EnderBackpack,
    Multimeter,
    Marker,
    SeismicAxe,
    Teleporter,
    TapeMeasure,
    Seeker,
    ClimbingPick,
    Teleposition,
    Rag,
    Bandage,
    Splint,
    Vitamins,
    MagicSugar,
    InfernalBonemeal,
    Flask,
    ChristmasPresent,
    EasterEgg,
    LumberAxe,
    Tome,
    Backpack {
        id: &'static str,
        name: &'static str,
    },
    Registered {
        id: &'static str,
        name: &'static str,
    },
}

// Custom targets use the same saved slots. They never extend the default cycle.
const MODES: [Mode; 6] = [
    Mode::Crafter,
    Mode::Eye,
    Mode::Wind,
    Mode::Grapple,
    Mode::GoldPan,
    Mode::NetherPan,
];

impl Mode {
    fn configured(id: &str) -> Option<Self> {
        let mode = MODES
            .into_iter()
            .chain([
                Self::Water,
                Self::Storm,
                Self::Scanner,
                Self::Dustbin,
                Self::EnderBackpack,
                Self::Multimeter,
                Self::Marker,
                Self::SeismicAxe,
                Self::Teleporter,
                Self::TapeMeasure,
                Self::Seeker,
                Self::ClimbingPick,
                Self::Teleposition,
                Self::Rag,
                Self::Bandage,
                Self::Splint,
                Self::Vitamins,
                Self::MagicSugar,
                Self::InfernalBonemeal,
                Self::Flask,
                Self::ChristmasPresent,
                Self::EasterEgg,
                Self::LumberAxe,
                Self::Tome,
            ])
            .find(|mode| mode.item_id() == id);
        mode.or_else(|| {
            let (id, name) = crate::guide::stock_identity(id)?;
            Some(if crate::backpacks::storage_backpack_id(id) {
                Self::Backpack { id, name }
            } else {
                Self::Registered { id, name }
            })
        })
    }

    pub(super) fn item_id(self) -> &'static str {
        match self {
            Self::Crafter => "PORTABLE_CRAFTER",
            Self::Eye => "MAGIC_EYE_OF_ENDER",
            Self::Wind => "STAFF_ELEMENTAL_WIND",
            Self::Grapple => "GRAPPLING_HOOK",
            Self::GoldPan => "GOLD_PAN",
            Self::NetherPan => "NETHER_GOLD_PAN",
            Self::Water => "STAFF_ELEMENTAL_WATER",
            Self::Storm => "STAFF_ELEMENTAL_STORM",
            Self::Scanner => "PORTABLE_GEO_SCANNER",
            Self::Dustbin => "PORTABLE_DUSTBIN",
            Self::EnderBackpack => "ENDER_BACKPACK",
            Self::Multimeter => "MULTIMETER",
            Self::Marker => "GPS_MARKER_TOOL",
            Self::SeismicAxe => "SEISMIC_AXE",
            Self::Teleporter => "PORTABLE_TELEPORTER",
            Self::TapeMeasure => "TAPE_MEASURE",
            Self::Seeker => "PICKAXE_OF_THE_SEEKER",
            Self::ClimbingPick => "CLIMBING_PICK",
            Self::Teleposition => "SCROLL_OF_DIMENSIONAL_TELEPOSITION",
            Self::Rag => "RAG",
            Self::Bandage => "BANDAGE",
            Self::Splint => "SPLINT",
            Self::Vitamins => "VITAMINS",
            Self::MagicSugar => "MAGIC_SUGAR",
            Self::InfernalBonemeal => "INFERNAL_BONEMEAL",
            Self::Flask => "FLASK_OF_KNOWLEDGE",
            Self::ChristmasPresent => "CHRISTMAS_PRESENT",
            Self::EasterEgg => "EASTER_EGG",
            Self::LumberAxe => "LUMBER_AXE",
            Self::Tome => "TOME_OF_KNOWLEDGE_SHARING",
            Self::Backpack { id, .. } | Self::Registered { id, .. } => id,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Crafter => "Portable Crafter",
            Self::Eye => "Magic Eye of Ender",
            Self::Wind => "Elemental Staff - Wind",
            Self::Grapple => "Grappling Hook",
            Self::GoldPan => "Gold Pan",
            Self::NetherPan => "Nether Gold Pan",
            Self::Water => "Elemental Staff - Water",
            Self::Storm => "Elemental Staff - Storm",
            Self::Scanner => "Portable Geo-Scanner",
            Self::Dustbin => "Portable Dustbin",
            Self::EnderBackpack => "Ender Backpack",
            Self::Multimeter => "Multimeter",
            Self::Marker => "GPS Marker Tool",
            Self::SeismicAxe => "Seismic Axe",
            Self::Teleporter => "Portable Teleporter",
            Self::TapeMeasure => "Tape Measure",
            Self::Seeker => "Pickaxe of the Seeker",
            Self::ClimbingPick => "Climbing Pick",
            Self::Teleposition => "Scroll of Dimensional Teleposition",
            Self::Rag => "Rag",
            Self::Bandage => "Bandage",
            Self::Splint => "Splint",
            Self::Vitamins => "Vitamins",
            Self::MagicSugar => "Magic Sugar",
            Self::InfernalBonemeal => "Infernal Bonemeal",
            Self::Flask => "Flask of Knowledge",
            Self::ChristmasPresent => "Christmas Present",
            Self::EasterEgg => "Easter Egg",
            Self::LumberAxe => "Lumber Axe",
            Self::Tome => "Tome of Knowledge Sharing",
            Self::Backpack { name, .. } | Self::Registered { name, .. } => name,
        }
    }
}

fn mode_index(stack: &ItemStack) -> usize {
    let Some(mode) = stack.components().and_then(|patch| {
        patch
            .as_nbt()
            .get(&CUSTOM_DATA.into())?
            .get(PUBLIC_VALUES)?
            .get(MODE_KEY)
            .cloned()
    }) else {
        return 0;
    };
    match mode {
        Tag::Int(mode) => usize::try_from(mode).unwrap_or(usize::MAX),
        _ => 0,
    }
}

fn mode_count(tier: &Tier) -> usize {
    if tier.item == CARBONADO_MULTI_TOOL {
        6
    } else {
        4
    }
}

#[derive(Clone, Copy)]
struct ModeSetting {
    action: Option<Mode>,
    enabled: bool,
}

fn mode_settings(table: Option<&toml::Value>) -> [ModeSetting; 6] {
    std::array::from_fn(|index| {
        let key = index.to_string();
        let row = table.and_then(|table| table.get(key.as_str()));
        let action = if let Some(id) = row
            .and_then(|row| row.get("item"))
            .and_then(toml::Value::as_str)
        {
            Mode::configured(id)
        } else {
            Some(MODES[index])
        };
        let enabled = row
            .and_then(|row| row.get("enabled"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(true);
        ModeSetting { action, enabled }
    })
}

fn next_index(index: usize, available: &[ModeSetting]) -> usize {
    (1..available.len())
        .map(|offset| (index + offset) % available.len())
        .find(|&next| available[next].enabled)
        .unwrap_or(index)
}

#[derive(Default)]
pub(crate) struct MultiTools {
    modes: Mutex<BTreeMap<&'static str, [ModeSetting; 6]>>,
}

impl MultiTools {
    pub(crate) fn configure(&self, section: Option<&toml::Value>) {
        let configured = TIERS
            .iter()
            .filter_map(|tier| {
                let id = tier.item.id();
                let table = section?.get(id)?.get("mode")?;
                Some((id, mode_settings(Some(table))))
            })
            .collect();
        *self.modes.lock().unwrap() = configured;
    }

    fn modes_for(&self, tier: &Tier) -> [ModeSetting; 6] {
        self.modes
            .lock()
            .unwrap()
            .get(tier.item.id())
            .copied()
            .unwrap_or_else(|| mode_settings(None))
    }

    fn pay_for_action(
        &self,
        host: &dyn Host,
        stack: &ItemStack,
        index: usize,
        mut target: Mode,
        enabled: impl Fn(&str) -> bool,
    ) -> Option<(ItemStack, Option<Mode>)> {
        let mut resolved = None;
        let replacement = charging_bench::pay_tool_chain(host, stack, || {
            // Paper looks up the target before charging and its handler
            // afterwards. Disabled items are registered but have no handlers.
            if !enabled(target.item_id()) {
                return None;
            }
            if let Mode::Registered { id, .. } = target
                && let Some(linked) = tool(id)
            {
                // The event still carries the original stack and mode number.
                // Never redirect slots 4/5 to slot 0 on a four-slot tool.
                if index >= mode_count(linked) {
                    return None;
                }
                target = self.modes_for(linked)[index].action?;
                Some(linked.capacity)
            } else {
                resolved = Some(target);
                None
            }
        })?;
        Some((replacement, resolved))
    }
}

fn with_mode(stack: &ItemStack, index: usize, name: &str) -> Option<ItemStack> {
    let mut components = stack.components()?.as_nbt().clone();
    let Tag::Compound(data) = components.get_mut(&CUSTOM_DATA.into())? else {
        return None;
    };
    let Tag::Compound(values) = data.get_mut(&PUBLIC_VALUES.into())? else {
        return None;
    };
    values.insert(MODE_KEY.into(), Tag::Int(i32::try_from(index).ok()?));
    let replacement = colored_lore(&format!("&8⇨ &7Mode: {name}"));
    let mut lore = match components.remove(&LORE.into()) {
        Some(Tag::List(lore)) => lore,
        Some(_) => return None,
        None => Vec::new(),
    };
    let previous = lore.iter_mut().find(|line| {
        charging_bench::legacy_lore(line).is_some_and(|text| {
            text.strip_prefix(MODE_LINE)
                .is_some_and(|name| !name.is_empty() && !name.contains(['\n', '\r']))
        })
    });
    if let Some(previous) = previous {
        *previous = replacement;
    } else {
        lore.insert(lore.len().min(2), replacement);
    }
    components.remove(&"!minecraft:lore".into());
    components.insert(LORE.into(), Tag::List(lore));
    ensure_unbreakable(&mut components);
    let mut result = stack.clone();
    result.set_components(components).ok()?;
    Some(result)
}

/// Both clicks use the actual selected hand. Crouching switches modes for
/// free; a normal click pays before invoking the selected Paper handler.
impl MultiTools {
    pub(crate) fn use_held(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        hand: Hand,
        clicked: &ItemStack,
        guide: &Guide,
    ) -> Option<(Mode, ItemStack)> {
        let tier = held_tool(host, clicked)?;
        if !research::can_use(host, player, tier.recipe.research) {
            return None;
        }
        let held = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        let stack = held.stack(host).filter(|stack| stack == clicked)?;
        let index = mode_index(&stack);
        if index >= mode_count(tier) {
            return None;
        }
        let modes = self.modes_for(tier);
        let sneaking = player.entity().is_shift_key_down(host)?;
        let (replacement, result) = if sneaking {
            let next = next_index(index, &modes[..mode_count(tier)]);
            let selected = modes[next].action;
            (
                with_mode(&stack, next, selected.map_or("Unknown", Mode::name))?,
                selected,
            )
        } else {
            self.pay_for_action(
                host,
                &stack,
                index,
                modes[index].action?,
                crate::availability::globally_enabled,
            )?
        };
        let slot = match hand {
            Hand::Main => u32::try_from(player.selected_slot(host)?).ok()?,
            Hand::Off => 40,
        };
        host.transaction(|host, _| {
            if held.stack(host).as_ref() != Some(&stack) {
                return Err(());
            }
            player
                .set_inventory_slot(host, slot, Some(replacement.clone()))
                .map_err(|_| ())
        })
        .ok()?;
        if sneaking {
            let message = guide
                .player_language(host, player)
                .command_message("multi-tool.mode-change")
                .replace("%device%", "Multi Tool")
                .replace("%mode%", result.map_or("Unknown", Mode::name));
            let _ = player.tell(host, guide.prefixed_message(&message));
            None
        } else {
            result.map(|action| (action, replacement))
        }
    }
}

pub(crate) fn refuse_shears(host: &mut dyn ServerHost, player: PlayerRef, guide: &Guide) {
    guide.tell_use_message(host, player, "multi-tool.not-shears");
}

pub(crate) fn main_hand_has_tool(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    let hand = ItemPlace::PlayerHand {
        player: player.uuid(),
        hand: Hand::Main,
    };
    hand.stack(host).is_some_and(|stack| is_tool(host, &stack))
}

type PanBreak = (u128, mod_api::LevelRef, [i32; 3]);

std::thread_local! {
    static PAN_BREAK: std::cell::Cell<Option<PanBreak>> = const { std::cell::Cell::new(None) };
}

/// The pan invokes the normal protection check. Only this tool's refusal
/// for ordinary mining should skip its own synthetic break.
pub(crate) struct PanUse(Option<PanBreak>);

impl PanUse {
    pub(crate) fn new(player: PlayerRef, level: mod_api::LevelRef, pos: [i32; 3]) -> Self {
        Self(PAN_BREAK.replace(Some((player.uuid(), level, pos))))
    }
}

impl Drop for PanUse {
    fn drop(&mut self) {
        PAN_BREAK.set(self.0);
    }
}

pub(crate) fn is_pan_break(player: PlayerRef, level: mod_api::LevelRef, pos: [i32; 3]) -> bool {
    PAN_BREAK.get() == Some((player.uuid(), level, pos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, prelude::PlayersHost, testing::FakeHost};

    #[test]
    fn paper_tiers_keep_their_ingredients_capacitors_research_and_exact_modes() {
        let expected = [
            ("DURALUMIN_INGOT", "SMALL_CAPACITOR", 20.0),
            ("SOLDER_INGOT", "SMALL_CAPACITOR", 30.0),
            ("BILLON_INGOT", "SMALL_CAPACITOR", 40.0),
            ("STEEL_INGOT", "SMALL_CAPACITOR", 50.0),
            ("DAMASCUS_STEEL_INGOT", "SMALL_CAPACITOR", 60.0),
            ("REINFORCED_ALLOY_INGOT", "MEDIUM_CAPACITOR", 75.0),
            ("CARBONADO", "LARGE_CAPACITOR", 100.0),
        ];
        for (index, (tier, (ingot, capacitor, capacity))) in TIERS.iter().zip(expected).enumerate()
        {
            assert_eq!(
                tier.recipe.inputs.map(|kind| kind.map_or("", Kind::id)),
                [ingot, "", ingot, ingot, capacitor, ingot, "", ingot, ""]
            );
            assert_eq!(
                charge_spec(tier.item.id()),
                Some(("minecraft:shears", capacity))
            );
            assert_eq!(mode_count(tier), if index == 6 { 6 } else { 4 });
            assert_eq!(
                tier.recipe.research.id,
                if index == 6 {
                    "carbonado_tools"
                } else {
                    "multitools"
                }
            );
        }
        assert_eq!(MODES[3], Mode::Grapple);
    }

    #[test]
    fn custom_modes_resolve_paper_actions_at_their_original_indices() {
        let tools = MultiTools::default();
        for (id, name) in [
            ("STAFF_ELEMENTAL_WATER", "Elemental Staff - Water"),
            ("STAFF_ELEMENTAL_STORM", "Elemental Staff - Storm"),
            ("PORTABLE_GEO_SCANNER", "Portable Geo-Scanner"),
            ("PORTABLE_DUSTBIN", "Portable Dustbin"),
            ("ENDER_BACKPACK", "Ender Backpack"),
            ("MULTIMETER", "Multimeter"),
            ("GPS_MARKER_TOOL", "GPS Marker Tool"),
            ("SEISMIC_AXE", "Seismic Axe"),
            ("PORTABLE_TELEPORTER", "Portable Teleporter"),
            ("TAPE_MEASURE", "Tape Measure"),
            ("PICKAXE_OF_THE_SEEKER", "Pickaxe of the Seeker"),
            ("CLIMBING_PICK", "Climbing Pick"),
            ("SCROLL_OF_DIMENSIONAL_TELEPOSITION", "Scroll of Dimensional Teleposition"),
            ("RAG", "Rag"),
            ("BANDAGE", "Bandage"),
            ("SPLINT", "Splint"),
            ("VITAMINS", "Vitamins"),
            ("MAGIC_SUGAR", "Magic Sugar"),
            ("INFERNAL_BONEMEAL", "Infernal Bonemeal"),
            ("FLASK_OF_KNOWLEDGE", "Flask of Knowledge"),
            ("CHRISTMAS_PRESENT", "Christmas Present"),
            ("EASTER_EGG", "Easter Egg"),
            ("LUMBER_AXE", "Lumber Axe"),
            ("STEEL_INGOT", "Steel Ingot"),
        ] {
            let settings: toml::Value = toml::from_str(&format!(
                r#"
                [STEEL_MULTI_TOOL.mode.0]
                item = "{id}"
                enabled = false
                [STEEL_MULTI_TOOL.mode.1]
                item = "MISSING_ADDON_ITEM"
                "#
            ))
            .unwrap();
            tools.configure(Some(&settings));
            let modes = tools.modes_for(tool("STEEL_MULTI_TOOL").unwrap());
            let selected = modes[0].action.unwrap_or_else(|| panic!("unrecognized {id}"));
            assert_eq!(selected.item_id(), id);
            assert_eq!(selected.name(), name);
            assert_eq!(matches!(selected, Mode::Registered { .. }), id == "STEEL_INGOT");
            assert_eq!(modes[1].action, None);
            assert_eq!(modes[2].action, Some(Mode::Wind));
            assert_eq!(next_index(3, &modes[..4]), 1);
            assert_eq!(tools.modes_for(&TIERS[0])[0].action, Some(Mode::Crafter));
        }
        tools.configure(None);
        assert_eq!(
            tools.modes_for(tool("STEEL_MULTI_TOOL").unwrap())[0].action,
            Some(Mode::Crafter)
        );
    }

    #[test]
    fn storage_modes_identify_the_exact_paper_container_and_keep_ender_chests_separate() {
        assert_eq!(
            Mode::configured("TOME_OF_KNOWLEDGE_SHARING"),
            Some(Mode::Tome)
        );
        assert_eq!(Mode::Tome.name(), "Tome of Knowledge Sharing");
        assert_eq!(
            Mode::configured("ENDER_BACKPACK"),
            Some(Mode::EnderBackpack)
        );
        for (id, name) in [
            ("SMALL_BACKPACK", "Small Backpack"),
            ("MEDIUM_BACKPACK", "Backpack"),
            ("LARGE_BACKPACK", "Large Backpack"),
            ("WOVEN_BACKPACK", "Woven Backpack"),
            ("GILDED_BACKPACK", "Gilded Backpack"),
            ("RADIANT_BACKPACK", "Radiant Backpack"),
            ("RESTORED_BACKPACK", "Restored Backpack"),
            ("BOUND_BACKPACK", "Soulbound Backpack"),
            ("COOLER", "Cooler"),
        ] {
            assert_eq!(Mode::configured(id), Some(Mode::Backpack { id, name }));
        }
    }

    #[test]
    fn linked_tools_preserve_paid_steps_on_capacity_limits_disabled_targets_and_cycles() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:shears").unwrap()])
            .unwrap();
        let tools = MultiTools::default();
        let settings = toml::from_str(
            r#"
            [CARBONADO_MULTI_TOOL.mode.0]
            item = "DURALUMIN_MULTI_TOOL"
            [DURALUMIN_MULTI_TOOL.mode.0]
            item = "TOME_OF_KNOWLEDGE_SHARING"
            [CARBONADO_MULTI_TOOL.mode.1]
            item = "CARBONADO_MULTI_TOOL"
            [CARBONADO_MULTI_TOOL.mode.2]
            item = "BILLON_MULTI_TOOL"
            [BILLON_MULTI_TOOL.mode.2]
            item = "CARBONADO_MULTI_TOOL"
            [CARBONADO_MULTI_TOOL.mode.3]
            item = "SOLDER_MULTI_TOOL"
            [SOLDER_MULTI_TOOL.mode.3]
            item = "MISSING_ADDON_ITEM"
            [CARBONADO_MULTI_TOOL.mode.5]
            item = "DURALUMIN_MULTI_TOOL"
            "#,
        )
        .unwrap();
        tools.configure(Some(&settings));
        let outer = tool("CARBONADO_MULTI_TOOL").unwrap();
        let modes = tools.modes_for(outer);
        let empty = CARBONADO_MULTI_TOOL.stack(&host, 1).unwrap();
        for (slot, charge, disabled, expected, balance, capacity) in [
            (0_usize, 1.0, "", Some(Mode::Tome), 0.4_f32, 20.0),
            (0, 0.6, "", Some(Mode::Tome), 0.0, 20.0),
            (0, 0.59, "", None, 0.29, 100.0),
            (0, 50.0, "", None, 49.7, 100.0),
            (0, 1.0, "DURALUMIN_MULTI_TOOL", None, 0.7, 100.0),
            (0, 1.0, "TOME_OF_KNOWLEDGE_SHARING", None, 0.4, 20.0),
            (1, 100.0, "", None, 0.1, 100.0),
            (2, 1.25, "", None, 0.05, 40.0),
            (3, 1.0, "", None, 0.7, 100.0),
            (5, 1.0, "", None, 0.7, 100.0),
        ] {
            let target = modes[slot].action.unwrap();
            let selected = with_mode(&empty, slot, target.name()).unwrap();
            let stack = charging_bench::recharge(&host, &selected, charge).unwrap();
            let (paid, action) = tools
                .pay_for_action(&host, &stack, slot, target, |id| id != disabled)
                .unwrap();
            assert_eq!(action, expected, "slot {slot}, {charge} J");
            assert_eq!(
                tool_binding(&host, &paid),
                Some(("CARBONADO_MULTI_TOOL", slot))
            );
            let patch = paid.components().unwrap().as_nbt();
            assert_eq!(
                patch[&CUSTOM_DATA.into()]
                    .get(PUBLIC_VALUES)
                    .unwrap()
                    .get("slimefun:item_charge"),
                Some(&Tag::Float(balance.to_bits())),
                "slot {slot}, {charge} J",
            );
            let Tag::List(lore) = &patch[&LORE.into()] else {
                panic!("missing lore")
            };
            assert_eq!(lore[3], charging_bench::charge_lore(balance, capacity));
        }
    }

    #[test]
    fn disabled_modes_are_skipped_and_configured_ids_keep_their_saved_indices() {
        let settings: toml::Table = toml::from_str(
            r#"
            [0]
            item = "GRAPPLING_HOOK"
            [1]
            enabled = false
            [2]
            item = "MISSING_ADDON_ITEM"
        "#,
        )
        .unwrap();
        let modes = mode_settings(Some(&toml::Value::Table(settings)));
        assert_eq!(modes[0].action, Some(Mode::Grapple));
        assert_eq!(modes[2].action, None);
        assert_eq!(next_index(0, &modes[..4]), 2);
        assert_eq!(next_index(3, &modes[..4]), 0);
    }

    #[test]
    fn the_pan_permission_belongs_only_to_its_exact_player_and_block() {
        let mut host = FakeHost::new();
        host.join(1, 10);
        host.join(2, 11);
        let first = host.player(1).unwrap();
        let second = host.player(2).unwrap();
        let level = host.level.level();
        let source = [5, 7, 2];

        {
            let _pan = PanUse::new(first, level, source);
            assert!(is_pan_break(first, level, source));
            assert!(!is_pan_break(first, level, [5, 7, 3]));
            assert!(!is_pan_break(second, level, source));
        }
        assert!(!is_pan_break(first, level, source));
    }

    #[test]
    fn all_tiers_are_unbreakable_and_old_tools_gain_the_flag_on_first_update() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:shears").unwrap()])
            .unwrap();
        let key = "minecraft:unbreakable".into();
        let marker = Tag::Compound(Compound::new());
        for tier in &TIERS {
            let mut stack = tier.item.stack(&host, 1).unwrap();
            let mut patch = stack.components().unwrap().as_nbt().clone();
            assert_eq!(patch.remove(&key), Some(marker.clone()));
            let Tag::List(lines) = &patch[&LORE.into()] else {
                panic!("missing Multi Tool lore");
            };
            assert_eq!(
                charging_bench::legacy_lore(&lines[2]),
                Some(format!("§8⇨ §e⚡ §70 / {} J", tier.capacity as u32))
            );
            stack.set_components(patch).unwrap();
            stack.set_damage(7);
            for updated in [
                with_mode(&stack, 1, Mode::Eye.name()).unwrap(),
                charging_bench::recharge(&host, &stack, USE_COST).unwrap(),
            ] {
                assert_eq!(updated.damage(), 7);
                assert_eq!(updated.components().unwrap().as_nbt()[&key], marker);
            }
        }
    }

    #[test]
    fn switching_modes_only_replaces_the_first_styled_paper_line() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:shears").unwrap()])
            .unwrap();
        let mut stack = CARBONADO_MULTI_TOOL.stack(&host, 1).unwrap();
        let mut patch = stack.components().unwrap().as_nbt().clone();
        let preserved = vec![
            Tag::String("⇨ Mode: Custom".into()),
            colored_lore("&7⇨ &7Mode: Custom"),
            colored_lore("&8⇨ &7Mode: "),
            charging_bench::charge_lore(1.0, 100.0),
        ];
        for previous in [
            None,
            Some(Tag::String("§c§o§8⇨ §7Mode: Portable Crafter".into())),
            Some(colored_lore("&8⇨ &7Mode: Portable Crafter")),
        ] {
            let mut before = preserved.clone();
            let mut expected = preserved.clone();
            let mode = colored_lore("&8⇨ &7Mode: Magic Eye of Ender");
            if let Some(previous) = previous {
                before.push(previous);
                expected.push(mode);
                let duplicate = colored_lore("&8⇨ &7Mode: Duplicate");
                before.push(duplicate.clone());
                expected.push(duplicate);
            } else {
                expected.insert(2, mode);
            }
            patch.insert(LORE.into(), Tag::List(before));
            stack.set_components(patch.clone()).unwrap();
            let updated = with_mode(&stack, 1, Mode::Eye.name()).unwrap();
            assert_eq!(mode_index(&updated), 1);
            assert_eq!(
                updated.components().unwrap().as_nbt()[&LORE.into()],
                Tag::List(expected)
            );
        }
    }

    #[test]
    fn cycling_and_paying_preserves_the_paper_mode_lore_and_charge() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:shears").unwrap()])
            .unwrap();
        let stack = CARBONADO_MULTI_TOOL.stack(&host, 1).unwrap();
        assert_eq!(mode_index(&stack), 0);
        assert!(charging_bench::discharge(&host, &stack, USE_COST).is_none());

        let charged = charging_bench::recharge(&host, &stack, 0.6).unwrap();
        let grappling = with_mode(&charged, 3, Mode::Grapple.name()).unwrap();
        let paid = charging_bench::discharge(&host, &grappling, USE_COST).unwrap();
        assert_eq!(mode_index(&paid), 3);
        assert_eq!(paid.count(), 1);
        let Tag::List(lines) = paid
            .components()
            .unwrap()
            .as_nbt()
            .get(&LORE.into())
            .unwrap()
            .clone()
        else {
            panic!("missing charge and mode lore");
        };
        assert_eq!(lines[2], colored_lore("&8⇨ &7Mode: Grappling Hook"));
        let spent = charging_bench::discharge(&host, &paid, USE_COST).unwrap();
        assert!(charging_bench::discharge(&host, &spent, USE_COST).is_none());
        assert_eq!(
            mode_index(&with_mode(&spent, 5, Mode::NetherPan.name()).unwrap()),
            5
        );
    }
}
