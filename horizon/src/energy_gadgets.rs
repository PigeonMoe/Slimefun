// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Mutex;

use mod_api::{ItemStack, LevelRef, LightLayer, PlayerRef, ServerHost, Tag, Text};

use crate::{
    factory::charging_bench,
    hologram_projector::colored_lore,
    items::{
        COPPER_INGOT, ENERGY_CONNECTOR, ENERGY_REGULATOR, GOLD_6K, REDSTONE_ALLOY,
        REINFORCED_ALLOY_INGOT, SOLAR_PANEL, item,
    },
    network_recipes::MEDIUM_CAPACITOR,
    network_runtime,
    networks::Component,
    recipes::{CraftingRecipe, Research, SOLAR_PANEL_AND_HELMET_RESEARCH, Stack},
    research,
};

item!(MULTIMETER, "clock", "Multimeter", "yellow", None, None);
item!(
    SOLAR_HELMET,
    "iron_helmet",
    "Solar Helmet",
    "aqua",
    None,
    None
);

pub(crate) const MULTIMETER_RESEARCH: Research = Research {
    id: "multimeter",
    name: "Power Measurement",
    cost: 10,
};

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            Some(COPPER_INGOT),
            None,
            Some(COPPER_INGOT),
            None,
            Some(REDSTONE_ALLOY),
            None,
            None,
            Some(GOLD_6K),
            None,
        ],
        output: Stack {
            kind: MULTIMETER,
            count: 1,
        },
        research: &MULTIMETER_RESEARCH,
    },
    CraftingRecipe {
        inputs: [
            Some(REINFORCED_ALLOY_INGOT),
            Some(SOLAR_PANEL),
            Some(REINFORCED_ALLOY_INGOT),
            Some(REINFORCED_ALLOY_INGOT),
            None,
            Some(REINFORCED_ALLOY_INGOT),
            Some(MEDIUM_CAPACITOR),
            None,
            Some(MEDIUM_CAPACITOR),
        ],
        output: Stack {
            kind: SOLAR_HELMET,
            count: 1,
        },
        research: &SOLAR_PANEL_AND_HELMET_RESEARCH,
    },
];

pub(crate) fn lore(id: &str) -> Option<Tag> {
    const RANGE: &str = "&7Range: &c6 blocks";

    if id == ENERGY_REGULATOR.id() {
        return Some(Tag::List(vec![
            colored_lore(""),
            colored_lore("&fCore Component of an Energy Network"),
        ]));
    }
    if id == ENERGY_CONNECTOR.id() {
        return Some(Tag::List(
            [
                RANGE,
                "",
                "&fPlace this between machines",
                "&fand generators to connect them",
                "&fto your regulator.",
            ]
            .into_iter()
            .map(colored_lore)
            .collect(),
        ));
    }

    let capacitor_grade = match id {
        "SMALL_CAPACITOR" => Some("&eBasic Capacitor"),
        "MEDIUM_CAPACITOR" => Some("&6Average Capacitor"),
        "BIG_CAPACITOR" => Some("&aMedium Capacitor"),
        "LARGE_CAPACITOR" => Some("&2Good Capacitor"),
        "CARBONADO_EDGED_CAPACITOR" | "ENERGIZED_CAPACITOR" => Some("&4End-Game Capacitor"),
        _ => None,
    };
    if let Some(grade) = capacitor_grade {
        let Component::Capacitor(capacity) = Component::for_item(id)? else {
            return None;
        };
        return Some(Tag::List(vec![
            colored_lore(RANGE),
            colored_lore(""),
            colored_lore(grade),
            colored_lore(&format!("&8⇨ &e⚡ &7{capacity} J Capacity")),
        ]));
    }

    let detail: &[&str] = if id == MULTIMETER.id() {
        &["&fMeasures the Amount of stored", "&fEnergy in a Block"]
    } else if id == SOLAR_HELMET.id() {
        &["&a&oCharges held Items and Armor"]
    } else {
        return None;
    };
    Some(Tag::List(
        std::iter::once("")
            .chain(detail.iter().copied())
            .map(colored_lore)
            .collect(),
    ))
}

pub(crate) fn measure(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: [i32; 3],
    held: &ItemStack,
) -> bool {
    if !MULTIMETER.matches(host, held) || !research::can_use(host, player, &MULTIMETER_RESEARCH) {
        return false;
    }
    show_measurement(guide, host, player, level, pos)
}

pub(crate) fn show_measurement(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: [i32; 3],
) -> bool {
    let Some((stored, capacity)) = network_runtime::energy_buffer(host, level, pos) else {
        return false;
    };
    let language = guide.player_language(host, player);
    let amount = |value: u32| format!("{} J", network_runtime::compact_energy(u64::from(value)));
    let message = language
        .command_message("multimeter")
        .replace("%stored%", &amount(stored))
        .replace("%capacity%", &amount(capacity));
    // Paper displays the meter between blank lines without the chat prefix.
    let _ = player.tell(host, Text::literal(""));
    let _ = player.tell(host, crate::hologram_projector::colored_label(&message));
    let _ = player.tell(host, Text::literal(""));
    true
}

#[derive(Clone, Copy)]
struct SolarSettings {
    enabled: bool,
    interval: Option<u64>,
    amount: f32,
}

impl Default for SolarSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            interval: Some(10),
            amount: 0.1,
        }
    }
}

#[derive(Default)]
pub(crate) struct SolarHelmet(Mutex<SolarSettings>);

impl SolarHelmet {
    pub(crate) fn configure(
        &self,
        armor: crate::armor_forge::ArmorOptions,
        table: Option<&toml::Value>,
    ) {
        let mut config = SolarSettings {
            interval: armor.solar_ticks,
            ..SolarSettings::default()
        };
        if let Some(table) = table {
            if let Some(enabled) = table
                .get("enable-armor-effects")
                .and_then(toml::Value::as_bool)
            {
                config.enabled = enabled;
            }
            if let Some(interval) = table
                .get("armor-update-interval")
                .and_then(toml::Value::as_integer)
            {
                config.interval = Some(interval.max(1) as u64);
            }
            let amount = table
                .get("charge-amount")
                .and_then(|n| n.as_float().or_else(|| n.as_integer().map(|n| n as f64)));
            if let Some(amount) = amount
                .filter(|amount| amount.is_finite())
                .map(|n| n.max(0.01) as f32)
            {
                config.amount = amount.min(f32::MAX);
            }
        }
        config.enabled &= armor.enabled;
        *self.0.lock().unwrap() = config;
    }

    pub(crate) fn tick(
        &self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        tick: u64,
        permissions: &crate::item_permissions::ItemPermissions,
    ) {
        let config = *self.0.lock().unwrap();
        if !config.enabled
            || !config
                .interval
                .is_some_and(|interval| tick.is_multiple_of(interval))
            || !level
                .dimension_type(host)
                .is_some_and(|kind| kind.has_skylight && kind.skybox == "overworld")
            || !level.day_time(host).is_some_and(sunlight_hours)
        {
            return;
        }
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        for player in level.online_players(host).unwrap_or_default() {
            if !crate::armor_forge::active_wearer(host, player) {
                continue;
            }
            let Some(slots) = player.inventory_slots(host) else {
                continue;
            };
            let wearing = slots
                .iter()
                .any(|(slot, stack)| *slot == 39 && SOLAR_HELMET.matches(host, stack));
            if !wearing
                || !permissions.allows_worn(
                    host,
                    player,
                    &dimension,
                    SOLAR_HELMET.id(),
                    &SOLAR_PANEL_AND_HELMET_RESEARCH,
                )
            {
                continue;
            }
            let Some(eyes) = player.entity().eye_position(host) else {
                continue;
            };
            if level.brightness(host, LightLayer::Sky, eyes.map(|n| n.floor() as i32)) != Some(15) {
                continue;
            }
            let mainhand = player
                .selected_slot(host)
                .and_then(|n| u32::try_from(n).ok());
            for (slot, stack) in slots
                .into_iter()
                .filter(|(slot, _)| matches!(*slot, 36..=38 | 40) || mainhand == Some(*slot))
            {
                if let Some(charged) = charging_bench::recharge(host, &stack, config.amount) {
                    let _ = player.set_inventory_slot(host, slot, Some(charged));
                }
            }
        }
    }
}

fn sunlight_hours(day: i64) -> bool {
    let time = day.rem_euclid(24_000);
    !(12_300..=23_850).contains(&time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonpositive_armor_intervals_keep_the_solar_helmet_running_each_tick() {
        let helmet = SolarHelmet::default();
        for interval in [0, -1, i32::MIN] {
            let options = toml::from_str(&format!("armor-update-interval = {interval}")).unwrap();
            let armor = crate::armor_forge::ArmorOptions::read(Some(&options));
            helmet.configure(armor, None);
            let config = *helmet.0.lock().unwrap();
            assert!(config.enabled);
            assert_eq!(config.interval, Some(1));
        }
    }

    #[test]
    fn solar_helmet_uses_paper_tick_interval_and_retains_horizon_overrides() {
        let options = toml::from_str("armor-update-interval = 7").unwrap();
        let mut armor = crate::armor_forge::ArmorOptions::read(Some(&options));
        let helmet = SolarHelmet::default();
        helmet.configure(armor, None);
        assert_eq!(helmet.0.lock().unwrap().interval, Some(7));

        let legacy = toml::from_str(
            "armor-update-interval = 4\ncharge-amount = 2\nenable-armor-effects = true",
        )
        .unwrap();
        helmet.configure(armor, Some(&legacy));
        let config = *helmet.0.lock().unwrap();
        assert!(config.enabled);
        assert_eq!((config.interval, config.amount), (Some(4), 2.0));

        armor.enabled = false;
        helmet.configure(armor, Some(&legacy));
        assert!(!helmet.0.lock().unwrap().enabled);
    }

    #[test]
    fn solar_helmet_matches_papers_sunrise_and_sunset_boundaries() {
        for (tick, sunlight) in [
            (0, true),
            (12_299, true),
            (12_300, false),
            (23_850, false),
            (23_851, true),
            (36_300, false),
            (-149, true),
        ] {
            assert_eq!(sunlight_hours(tick), sunlight);
        }
    }
}
