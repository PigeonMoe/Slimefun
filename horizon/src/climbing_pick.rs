// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    Compound, GameMode, Hand, ItemPlace, ItemStack, LivingRef, PlayerRef, RightClickBlockEvent,
    ScheduledTaskEvent, ServerHost, Tag, TaskId, Text,
};

use crate::{
    hologram_projector::colored_lore,
    items::{HARDENED_METAL_INGOT, Kind, STEEL_INGOT, item},
    random::Rolls,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

item!(
    CLIMBING_PICK,
    "iron_pickaxe",
    "Climbing Pick",
    "aqua",
    None,
    None
);

pub(crate) const RESEARCH: Research = Research {
    id: "climbing_pick",
    name: "Block Raider",
    cost: 20,
};

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        Some(STEEL_INGOT),
        Some(HARDENED_METAL_INGOT),
        Some(STEEL_INGOT),
        None,
        Some(Kind::Vanilla("minecraft:stick")),
        None,
        None,
        Some(Kind::Vanilla("minecraft:stick")),
        None,
    ],
    output: Stack {
        kind: CLIMBING_PICK,
        count: 1,
    },
    research: &RESEARCH,
};

pub(crate) const DEFAULT_CONFIG: &str =
    "\n[climbing-pick]\ndual-wielding = true\ndamage-on-use = true\n";

const COLORS: &[&str] = &[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

pub(crate) fn default_power(material: &str) -> Option<f64> {
    let material = material.strip_prefix("minecraft:")?;
    match material {
        "ice" | "packed_ice" | "frosted_ice" | "blue_ice" | "terracotta" | "stone" | "granite"
        | "andesite" | "diorite" | "netherrack" | "blackstone" | "basalt" | "calcite"
        | "deepslate" | "dripstone_block" | "smooth_basalt" | "tuff" => Some(1.0),
        "sand" | "red_sand" | "suspicious_sand" | "gravel" | "clay" => Some(0.6),
        other
            if other
                .strip_suffix("_terracotta")
                .is_some_and(|dye| COLORS.contains(&dye)) =>
        {
            Some(1.0)
        }
        other
            if other
                .strip_suffix("_concrete_powder")
                .is_some_and(|dye| COLORS.contains(&dye)) =>
        {
            Some(0.6)
        }
        _ => None,
    }
}

#[derive(Clone)]
struct Settings {
    dual_wielding: bool,
    damage_on_use: bool,
    launch_amounts: BTreeMap<String, f64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dual_wielding: true,
            damage_on_use: true,
            launch_amounts: BTreeMap::new(),
        }
    }
}

impl Settings {
    fn read(table: Option<&toml::Table>) -> Self {
        let mut settings = Self::default();
        let Some(table) = table else {
            return settings;
        };
        if let Some(value) = table.get("dual-wielding").and_then(toml::Value::as_bool) {
            settings.dual_wielding = value;
        }
        if let Some(value) = table.get("damage-on-use").and_then(toml::Value::as_bool) {
            settings.damage_on_use = value;
        }
        if let Some(surfaces) = table.get("launch-amounts").and_then(toml::Value::as_table) {
            for (material, power) in surfaces {
                let material = material.to_ascii_lowercase();
                let material = material.strip_prefix("minecraft:").unwrap_or(&material);
                let key = format!("minecraft:{material}");
                if let Some(power) = power
                    .as_float()
                    .or_else(|| power.as_integer().map(|n| n as f64))
                    && power.is_finite()
                    && power >= 0.0
                    && default_power(&key).is_some()
                {
                    settings.launch_amounts.insert(key, power);
                }
            }
        }
        settings
    }

    fn power(&self, material: &str, efficiency: u32) -> f64 {
        let Some(default) = default_power(material) else {
            return 0.0;
        };
        let power = self
            .launch_amounts
            .get(material)
            .copied()
            .unwrap_or(default);
        if power > 0.0 {
            power + f64::from(efficiency) * 0.125
        } else {
            0.0
        }
    }
}

#[derive(Default)]
pub(crate) struct Climbing {
    settings: Mutex<Settings>,
    cooldown: Mutex<BTreeMap<u128, TaskId>>,
}

impl Climbing {
    pub(crate) fn configure(&self, table: Option<&toml::Table>) {
        *self.settings.lock().unwrap() = Settings::read(table);
    }

    pub(crate) fn use_on(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        event: &RightClickBlockEvent<'_>,
        rolls: &Rolls,
        guide: &crate::guide::Guide,
    ) {
        let Some(tool) = event
            .click
            .stack
            .filter(|stack| CLIMBING_PICK.matches(host, stack))
        else {
            return;
        };
        self.climb(
            host,
            player,
            (event.click.hand, tool),
            (event.click.pos, event.click.hit.face),
            rolls,
            guide,
        );
    }

    pub(crate) fn climb(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        (held_hand, tool): (Hand, &ItemStack),
        (pos, face): ([i32; 3], [i32; 3]),
        rolls: &Rolls,
        guide: &crate::guide::Guide,
    ) {
        let entity = player.entity();
        let (Some(level), Some(position)) = (entity.level(host), entity.position(host)) else {
            return;
        };
        if !near_wall(position, pos) {
            return;
        }
        // The caller already checked the multi tool's own research.
        if !crate::multi_tool::is_tool(host, tool) && !research::can_use(host, player, &RESEARCH) {
            let _ = player.tell(
                host,
                Text::literal("Unlock Block Raider with /sf research climbing_pick."),
            );
            return;
        }
        let other_hand = match held_hand {
            Hand::Main => Hand::Off,
            Hand::Off => Hand::Main,
        };
        let settings = self.settings.lock().unwrap().clone();
        let held = |hand| ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        let other = settings
            .dual_wielding
            .then(|| held(other_hand).stack(host))
            .flatten();
        if settings.dual_wielding
            && other
                .as_ref()
                .is_none_or(|item| !CLIMBING_PICK.matches(host, item))
        {
            let message = guide
                .player_language(host, player)
                .command_message("climbing-pick.dual-wielding");
            let _ = player.tell(host, guide.prefixed_message(message));
            return;
        }
        if face[1] != 0 {
            return;
        }
        let Some(state) = level.block_state(host, pos) else {
            return;
        };
        let efficiency = crate::smelters_pickaxe::enchantment(host, tool, "minecraft:efficiency");
        let power = settings.power(&state.block().id(host), efficiency);
        if power <= 0.05 {
            if !settings.dual_wielding || held_hand == Hand::Main {
                let message = guide
                    .player_language(host, player)
                    .command_message("climbing-pick.wrong-material");
                let _ = player.tell(host, guide.prefixed_message(message));
            }
            return;
        }
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        let Some(velocity) =
            self.launch_velocity(host, player.uuid(), &dimension, pos, tool, power)
        else {
            return;
        };
        if !player.set_velocity(host, velocity) {
            return;
        }
        let _ = entity.reset_fall_distance(host);
        let (swing, worn) = match other.as_ref() {
            Some(other) if rolls.next(host, level, 2) == Some(0) => (other_hand, other),
            _ => (held_hand, tool),
        };
        if settings.damage_on_use && player.game_mode(host) != Some(GameMode::Creative) {
            let _ = crate::ore_tools::paper_tool_wear(host, player, level, swing, worn, rolls);
        }
        let _ = level.block_break_effect(host, pos, state);
        let _ = LivingRef::new(entity).swing(host, swing, true);
    }

    fn launch_velocity(
        &self,
        host: &mut dyn ServerHost,
        player: u128,
        dimension: &str,
        position: [i32; 3],
        tool: &ItemStack,
        power: f64,
    ) -> Option<[f64; 3]> {
        {
            let mut cooldown = self.cooldown.lock().unwrap();
            let std::collections::btree_map::Entry::Vacant(slot) = cooldown.entry(player) else {
                return None;
            };
            // Paper starts the four-tick cooldown even if a listener cancels the launch.
            slot.insert(host.schedule_task(4, 0).ok()?);
        }
        let context = serde_json::json!({
            "player": crate::pm_profile::uuid_string(player),
            "dimension": dimension,
            "position": position,
            "pick": CLIMBING_PICK.id(),
            "item": crate::item_action::stack_value(host, tool)?,
        });
        let proposed = serde_json::to_string(&[0.0, power, 0.0]).ok()?;
        let result = host.edit_mod_action(
            "slimefun:climbing_pick_launch",
            &context.to_string(),
            &proposed,
        )?;
        let velocity: [f64; 3] = serde_json::from_str(&result).ok()?;
        velocity
            .iter()
            .all(|axis| axis.is_finite())
            .then_some(velocity)
    }

    pub(crate) fn due(&self, event: &ScheduledTaskEvent<'_>) {
        if event.owner == "slimefun" {
            self.cooldown
                .lock()
                .unwrap()
                .retain(|_, task| *task != event.id);
        }
    }

    pub(crate) fn clear(&self) {
        self.cooldown.lock().unwrap().clear();
    }
}

fn near_wall(player: [f64; 3], block: [i32; 3]) -> bool {
    let distance = player
        .into_iter()
        .zip(block)
        .map(|(player, block)| (player - (f64::from(block) + 0.5)).powi(2))
        .sum::<f64>();
    distance <= 4.4
}

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    if id == CLIMBING_PICK.id() {
        components.insert(
            "minecraft:lore".into(),
            Tag::List(
                [
                    "",
                    "&fAllows you to climb certain surfaces",
                    "&fby right-clicking.",
                    "&fEnchant this pick with Efficiency to",
                    "&fclimb even faster!",
                ]
                .into_iter()
                .map(colored_lore)
                .collect(),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use mod_api::{
        BackendRef, Host, Identifier, ScheduleError, prelude::ModStateServerHost, testing::FakeHost,
    };
    use serde_json::{Value, json};

    struct LaunchHost {
        game: FakeHost,
        response: Option<String>,
        tasks: Vec<TaskId>,
        calls: Vec<(Value, Value)>,
    }

    impl Host for LaunchHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            self.game.backend()
        }
    }
    impl ServerHost for LaunchHost {}
    mod_api::impl_host_areas!(LaunchHost);
    mod_api::impl_server_host_areas!(LaunchHost, except(mod_state));

    impl ModStateServerHost for LaunchHost {
        fn schedule_task(&mut self, delay: u32, token: u64) -> Result<TaskId, ScheduleError> {
            assert_eq!((delay, token), (4, 0));
            let id = TaskId(self.tasks.len() as u64 + 1);
            self.tasks.push(id);
            Ok(id)
        }
        fn edit_mod_action(
            &mut self,
            topic: &str,
            context: &str,
            proposed: &str,
        ) -> Option<String> {
            assert_eq!(topic, "slimefun:climbing_pick_launch");
            assert_eq!(self.tasks.len(), self.calls.len() + 1);
            self.calls.push((
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposed).unwrap(),
            ));
            self.response.clone()
        }
    }

    #[test]
    fn listeners_edit_all_velocity_axes_and_cancel_without_restarting_the_cooldown() {
        mod_api::__private::initialize().unwrap();
        let mut game = FakeHost::new();
        game.registries
            .resolve_items([Identifier::parse("minecraft:iron_pickaxe").unwrap()])
            .unwrap();
        let tool = CLIMBING_PICK.stack(&game, 1).unwrap();
        let mut host = LaunchHost {
            game,
            response: None,
            tasks: Vec::new(),
            calls: Vec::new(),
        };
        let climbing = Climbing::default();
        let launch = |host: &mut LaunchHost| {
            climbing.launch_velocity(host, 31, "minecraft:the_end", [7, 70, -3], &tool, 1.25)
        };

        assert_eq!(launch(&mut host), None);
        let (context, proposed) = &host.calls[0];
        assert_eq!(proposed, &json!([0.0, 1.25, 0.0]));
        assert_eq!(context["player"], crate::pm_profile::uuid_string(31));
        assert_eq!(context["dimension"], "minecraft:the_end");
        assert_eq!(context["position"], json!([7, 70, -3]));
        assert_eq!(context["pick"], "CLIMBING_PICK");
        assert_eq!(
            context["item"],
            crate::item_action::stack_value(&host, &tool).unwrap()
        );
        assert!(context["item"]["components_nbt"].is_string());

        host.response = Some("[-1.5,0.75,2]".into());
        let id = host.tasks[0];
        climbing.due(&ScheduledTaskEvent {
            id,
            owner: "another_mod",
            token: 0,
        });
        assert_eq!(launch(&mut host), None);
        assert_eq!(host.calls.len(), 1);
        climbing.due(&ScheduledTaskEvent {
            id,
            owner: "slimefun",
            token: 0,
        });
        assert_eq!(launch(&mut host), Some([-1.5, 0.75, 2.0]));

        for invalid in ["null", "[1,2]", "[0,1e999,0]"] {
            let id = *host.tasks.last().unwrap();
            climbing.due(&ScheduledTaskEvent {
                id,
                owner: "slimefun",
                token: 0,
            });
            host.response = Some(invalid.into());
            assert_eq!(launch(&mut host), None);
        }
        assert_eq!(host.calls.len(), 5);
    }

    #[test]
    fn paces_match_paper_tags_overrides_and_efficiency() {
        let settings = Settings::read(Some(&toml::from_str::<toml::Table>(
            "dual-wielding = false\ndamage-on-use = false\n[launch-amounts]\nPACKED_ICE = 0.0\nRED_SAND = 0.55\nOAK_LOG = 3.0",
        ).unwrap()));
        assert_eq!(Settings::default().power("minecraft:packed_ice", 2), 1.25);
        assert_eq!(
            Settings::default().power("minecraft:yellow_concrete_powder", 0),
            0.6
        );
        assert_eq!(
            Settings::default().power("minecraft:white_glazed_terracotta", 1),
            0.0
        );
        assert_eq!(
            Settings::default().power("minecraft:suspicious_sand", 0),
            0.6
        );
        assert_eq!(settings.power("minecraft:packed_ice", 5), 0.0);
        assert_eq!(settings.power("minecraft:red_sand", 2), 0.8);
        assert_eq!(settings.power("minecraft:oak_log", 5), 0.0);
        assert!(!settings.dual_wielding && !settings.damage_on_use);
        assert!(near_wall([2.5, 70.0, 0.5], [0, 70, 0]));
        assert!(!near_wall([2.6, 70.0, 0.5], [0, 70, 0]));
    }
}
