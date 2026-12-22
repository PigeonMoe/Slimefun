// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    BlockEntityRef, Compound, Host, ItemStack, LevelRef, MenuClickedEvent, MenuClosedEvent,
    MenuReplace, MenuSlotPlace, PlayerRef, ServerHost, SoundSource, Tag, Text,
};

use crate::{
    geology::{GPS_SETUP, GPS_TRANSMITTER},
    gps_waypoints::{self, Location, MAX_PLAYER_WAYPOINTS, Waypoint},
    guide::{Guide, Language},
    hologram_projector::{colored_label, colored_lore},
    items::{
        ADVANCED_CIRCUIT_BOARD, ALUMINUM_BRASS_INGOT, COBALT_INGOT, ELECTRO_MAGNET, HeadTexture,
        Kind, item, text,
    },
    network_runtime::Networks,
    recipes::{CraftingRecipe, Stack},
};

type Position = [i32; 3];
pub(crate) const VISIBLE: [usize; 21] = [
    19, 20, 21, 22, 23, 24, 25, 28, 29, 30, 31, 32, 33, 34, 37, 38, 39, 40, 41, 42, 43,
];

const CONTROL_TEXTURE: HeadTexture = HeadTexture {
    profile: [592909255, 967260779, -1631022274, -772334848],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvZGRjZmJhNThmYWYxZjY0ODQ3ODg0MTExODIyYjY0YWZhMjFkN2ZjNjJkNDQ4MWYxNGYzZjNiY2I2MzMwIn19fQ==",
};
const OVERWORLD: HeadTexture = HeadTexture {
    profile: [2063506241, 1753561799, -1523982575, 787528304],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2M5Yzg4ODFlNDI5MTVhOWQyOWJiNjFhMTZmYjI2ZDA1OTkxMzIwNGQyNjVkZjViNDM5YjNkNzkyYWNkNTYifX19",
};
const NETHER: HeadTexture = HeadTexture {
    profile: [-2007415551, 1599158715, -1779532905, 1534035434],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2Q4MzU3MWZmNTg5ZjFhNTliYjAyYjgwODAwZmM3MzYxMTZlMjdjM2RjZjllZmViZWRlOGNmMWZkZGUifX19",
};
const END: HeadTexture = HeadTexture {
    profile: [-1404923294, 737820577, -1753257125, -141042882],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2M2Y2FjNTliMmFhZTQ4OWFhMDY4N2I1ZDgwMmIyNTU1ZWIxNGE0MGJkNjJiMjFlYjExNmZhNTY5Y2RiNzU2In19fQ==",
};
const DEATH: HeadTexture = HeadTexture {
    profile: [-466508919, -1212858844, -1368932872, -1793809221],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzFhZTM4NTVmOTUyY2Q0YTAzYzE0OGE5NDZlM2Y4MTJhNTk1NWFkMzVjYmNiNTI2MjdlYTRhY2Q0N2QzMDgxIn19fQ==",
};

item!(
    GPS_CONTROL_PANEL,
    "player_head",
    "GPS Control Panel",
    "aqua",
    None,
    Some(CONTROL_TEXTURE)
);

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        None,
        None,
        Some(ELECTRO_MAGNET),
        Some(COBALT_INGOT),
        Some(ADVANCED_CIRCUIT_BOARD),
        Some(COBALT_INGOT),
        Some(ALUMINUM_BRASS_INGOT),
        Some(ALUMINUM_BRASS_INGOT),
        Some(ALUMINUM_BRASS_INGOT),
    ],
    output: Stack {
        kind: GPS_CONTROL_PANEL,
        count: 1,
    },
    research: &GPS_SETUP,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Transmitters,
    Waypoints,
}

#[derive(Clone, Copy)]
struct Anchor {
    level: LevelRef,
    pos: Position,
    entity: BlockEntityRef,
}

#[derive(Clone)]
struct View {
    window: i32,
    anchor: Anchor,
    tab: Tab,
    entries: BTreeMap<usize, (String, Waypoint)>,
}

#[derive(Default)]
pub(crate) struct Controls {
    views: Mutex<BTreeMap<u128, View>>,
}

impl Controls {
    pub fn start_waypoint(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        pos: Position,
        face: Position,
    ) {
        if guide.refuses_activation(host, player, crate::geology::GPS_MARKER_TOOL.id()) {
            return;
        }
        match gps_waypoints::load(host, player.uuid()) {
            Ok(waypoints) if waypoints.entries.len() >= MAX_PLAYER_WAYPOINTS => {
                let message = guide
                    .player_language(host, player)
                    .command_message("gps.waypoint.max");
                let _ = player.tell(host, guide.prefixed_message(message));
                return;
            }
            Err(error) => {
                tell(host, player, error);
                return;
            }
            _ => {}
        }
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        let Some([yaw, _]) = player.entity().rotation(host) else {
            return;
        };
        if !face.iter().all(|part| (-1..=1).contains(part))
            || face.iter().map(|part| part.abs()).sum::<i32>() != 1
        {
            return;
        }
        let location = Location {
            dimension,
            position: std::array::from_fn(|axis| f64::from(pos[axis]) + f64::from(face[axis])),
            rotation: [yaw, 0.0],
        };
        guide.prompt(player.uuid(), crate::guide::ChatInput::Waypoint(location));
        let message = guide
            .player_language(host, player)
            .command_message("gps.waypoint.new");
        let _ = player.tell(host, guide.prefixed_message(message));
        let _ = player.play_sound(
            host,
            "minecraft:block.note_block.pling",
            SoundSource::Players,
            0.5,
            1.0,
        );
    }

    pub fn use_panel(
        &self,
        guide: &Guide,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        pos: Position,
    ) -> bool {
        if !crate::network_runtime::gps_panel_at(host, level, pos) {
            return false;
        }
        let Some(entity) = host.block_entity(level, pos) else {
            return true;
        };
        if !guide.refuses_activation(host, player, GPS_CONTROL_PANEL.id()) {
            self.open_panel(
                guide,
                networks,
                host,
                player,
                Anchor { level, pos, entity },
                Tab::Transmitters,
            );
        }
        true
    }

    fn open_panel(
        &self,
        guide: &Guide,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        anchor: Anchor,
        tab: Tab,
    ) {
        let (complexity, signals) = {
            let networks = networks.lock().unwrap();
            let signals = if tab == Tab::Transmitters {
                networks.gps_network(player.uuid())
            } else {
                Vec::new()
            };
            (networks.gps_complexity(player.uuid()), signals)
        };
        let language = guide.player_language(host, player);
        let background = icon(
            host,
            Kind::Vanilla("minecraft:gray_stained_glass_pane"),
            " ",
            &[],
        );
        let mut items = vec![background; 54];
        for slot in VISIBLE {
            items[slot] = None;
        }
        panel_header(host, &mut items, language, tab, complexity);
        let mut entries = BTreeMap::new();
        match tab {
            Tab::Transmitters => {
                for (slot, (dim, [x, y, z], strength)) in VISIBLE.into_iter().zip(signals) {
                    let mut lines = coordinates(language, &dim, [x, y, z].map(f64::from));
                    lines.push(String::new());
                    let (name, signal, ping) = if language == Language::CHINESE {
                        ("&bGPS 发射器", "信号强度", "延迟")
                    } else {
                        ("&bGPS Transmitter", "Signal Strength", "Ping")
                    };
                    lines.push(format!("&8⇨ &7{signal}: &f{strength}"));
                    lines.push(format!("&8⇨ &7{ping}: &f{}ms", latency(y)));
                    items[slot] = panel_icon(host, GPS_TRANSMITTER, name, &lines);
                }
            }
            Tab::Waypoints => match gps_waypoints::load(host, player.uuid()) {
                Ok(points) => {
                    for (slot, (id, point)) in VISIBLE.into_iter().zip(points.entries) {
                        let mut lore = coordinates(
                            language,
                            &point.location.dimension,
                            point.location.position,
                        );
                        lore.push(String::new());
                        lore.push(if language == Language::CHINESE {
                            "&8⇨ &c单击删除".into()
                        } else {
                            "&8⇨ &cClick to delete".into()
                        });
                        items[slot] = waypoint_icon(host, &point, &lore);
                        entries.insert(slot, (id, point));
                    }
                }
                Err(error) => {
                    tell(host, player, error);
                    return;
                }
            },
        }
        let title = colored_label(&format!(
            "&9{}",
            language.command_message("machines.GPS_CONTROL_PANEL.title")
        ));
        if let Ok(Some(window)) = host.open_block_inventory_menu(
            player,
            anchor.entity,
            6,
            title,
            items,
            MenuReplace::CloseFirst,
        ) {
            if player
                .back_mod_menu_slots(host, window, vec![MenuSlotPlace::Decoration; 54])
                .is_err()
            {
                host.close_menu(player.uuid());
                return;
            }
            self.views.lock().unwrap().insert(
                player.uuid(),
                View {
                    window,
                    anchor,
                    tab,
                    entries,
                },
            );
        }
    }

    pub fn click(
        &self,
        guide: &Guide,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        event: &MenuClickedEvent,
    ) {
        if !menu_action(event) {
            return;
        }
        let Some(view) = self
            .views
            .lock()
            .unwrap()
            .get(&event.uuid)
            .cloned()
            .filter(|view| view.window == event.window)
        else {
            return;
        };
        let Some(player) = host.player(event.uuid) else {
            return;
        };
        let anchor = view.anchor;
        if player.entity().level(host) != Some(anchor.level)
            || host.block_entity(anchor.level, anchor.pos) != Some(anchor.entity)
            || !crate::network_runtime::gps_panel_at(host, anchor.level, anchor.pos)
            || guide.refuses_activation(host, player, GPS_CONTROL_PANEL.id())
        {
            host.close_menu(event.uuid);
            return;
        }

        let tab = match (view.tab, event.slot) {
            (Tab::Transmitters, 6) => Tab::Waypoints,
            (Tab::Waypoints, 2) => Tab::Transmitters,
            (Tab::Waypoints, slot)
                if let Some((id, selected)) = view.entries.get(&(slot as usize)) =>
            {
                let removed = (|| {
                    let mut points = gps_waypoints::load(host, event.uuid)?;
                    if points.entries.get(id) == Some(selected) {
                        points.entries.remove(id);
                        gps_waypoints::save(host, event.uuid, &points)?;
                        let _ = player.play_sound(
                            host,
                            "minecraft:ui.button.click",
                            SoundSource::Master,
                            1.0,
                            1.0,
                        );
                    }
                    Ok::<_, String>(())
                })();
                if let Err(error) = removed {
                    tell(host, player, error);
                }
                Tab::Waypoints
            }
            _ => return,
        };
        self.open_panel(guide, networks, host, player, anchor, tab);
    }

    pub fn close(&self, event: &MenuClosedEvent) {
        let mut views = self.views.lock().unwrap();
        if views
            .get(&event.uuid)
            .is_some_and(|view| view.window == event.window)
        {
            views.remove(&event.uuid);
        }
    }

    pub fn unload(&self, host: &dyn Host, dimension: &str) {
        self.views
            .lock()
            .unwrap()
            .retain(|_, view| view.anchor.level.dimension().id(host).as_deref() != Some(dimension));
    }

    pub fn logout(&self, uuid: u128) {
        self.views.lock().unwrap().remove(&uuid);
    }

    pub fn clear(&self) {
        self.views.lock().unwrap().clear();
    }
}

// ChestMenu treats both ordinary and Shift left/right clicks as button
// activations. A number key, double click or drag must not delete a waypoint.
pub(super) fn menu_action(event: &MenuClickedEvent) -> bool {
    matches!(event.mode, 0 | 1) && matches!(event.button, 0 | 1)
}

fn panel_header(
    host: &dyn Host,
    items: &mut [Option<ItemStack>],
    language: Language,
    tab: Tab,
    complexity: u32,
) {
    let open = [
        String::new(),
        format!("&7⇨ {}", language.message("tooltips.open-itemgroup")),
    ];
    let transmitters = format!(
        "&7{}",
        language.command_message("machines.GPS_CONTROL_PANEL.transmitters")
    );
    items[2] = panel_icon(
        host,
        GPS_TRANSMITTER,
        &transmitters,
        if tab == Tab::Transmitters { &[] } else { &open },
    );
    let status = if complexity > 0 {
        format!("&2&l{}", language.command_message("gps.status-online"))
    } else {
        format!("&4&l{}", language.command_message("gps.status-offline"))
    };
    let (title, state, value) = if language == Language::CHINESE {
        ("&7网络信息", "状态", "复杂度")
    } else {
        ("&7Network Info", "Status", "Complexity")
    };
    items[4] = panel_icon(
        host,
        GPS_CONTROL_PANEL,
        title,
        &[
            String::new(),
            format!("&8⇨ &7{state}: {status}"),
            format!("&8⇨ &7{value}: &f{complexity}"),
        ],
    );
    let waypoints = format!(
        "&7{}",
        language.command_message("machines.GPS_CONTROL_PANEL.waypoints")
    );
    items[6] = colored_head_icon(
        host,
        &OVERWORLD,
        &waypoints,
        if tab == Tab::Waypoints { &[] } else { &open },
    );
}

fn panel_icon(host: &dyn Host, kind: Kind, name: &str, lore: &[String]) -> Option<ItemStack> {
    let mut icon = kind.stack(host, 1)?;
    icon.apply_components(&Compound::from([
        ("minecraft:custom_name".into(), colored_lore(name)),
        (
            "minecraft:lore".into(),
            Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
        ),
    ]))
    .ok()?;
    Some(icon)
}

fn latency(y: i32) -> String {
    if y == 0 {
        return "∞".to_owned();
    }
    let value = format!("{:.2}", 1000.0 / f64::from(y));
    value.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, message: impl Into<String>) {
    let _ = player.tell(host, Text::literal(message.into()));
}

pub(super) fn coordinates(language: Language, dimension: &str, [x, y, z]: [f64; 3]) -> Vec<String> {
    let world = language.geo_tooltip("world");
    vec![
        format!("&8⇨ &7{world}: &f{dimension}"),
        format!("&8⇨ &7X: &f{x:?}"),
        format!("&8⇨ &7Y: &f{y:?}"),
        format!("&8⇨ &7Z: &f{z:?}"),
    ]
}

pub(crate) fn waypoint_icon(
    host: &dyn Host,
    waypoint: &Waypoint,
    lore: &[String],
) -> Option<ItemStack> {
    let texture = if waypoint.name.starts_with("player:death ") {
        &DEATH
    } else {
        match waypoint.location.dimension.as_str() {
            "minecraft:the_nether" => &NETHER,
            "minecraft:the_end" => &END,
            _ => &OVERWORLD,
        }
    };
    let name = waypoint.name.replace("player:death ", "");
    colored_head_icon(host, texture, &name, lore)
}

pub(crate) fn world_icon(host: &dyn Host, name: &str) -> Option<ItemStack> {
    colored_head_icon(host, &OVERWORLD, name, &[])
}

fn colored_head_icon(
    host: &dyn Host,
    texture: &HeadTexture,
    name: &str,
    lore: &[String],
) -> Option<ItemStack> {
    let mut icon = Kind::Vanilla("minecraft:player_head").stack(host, 1)?;
    icon.apply_components(&Compound::from([
        ("minecraft:profile".into(), texture.component()),
        ("minecraft:custom_name".into(), colored_lore(name)),
        (
            "minecraft:lore".into(),
            Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
        ),
    ]))
    .ok()?;
    Some(icon)
}

pub(crate) fn head_icon(
    host: &dyn Host,
    texture: &HeadTexture,
    name: &str,
    lore: &[String],
) -> Option<ItemStack> {
    let mut icon = icon(host, Kind::Vanilla("minecraft:player_head"), name, lore)?;
    icon.apply_components(&Compound::from([(
        "minecraft:profile".into(),
        texture.component(),
    )]))
    .ok()?;
    Some(icon)
}

pub(crate) fn icon(host: &dyn Host, kind: Kind, name: &str, lore: &[String]) -> Option<ItemStack> {
    let mut icon = kind.stack(host, 1)?;
    icon.apply_components(&Compound::from([
        ("minecraft:custom_name".into(), text(name, "gray", false)),
        (
            "minecraft:lore".into(),
            Tag::List(lore.iter().map(|line| text(line, "gray", false)).collect()),
        ),
    ]))
    .ok()?;
    Some(icon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network_runtime::paper_text;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn waypoint_heads_keep_their_texture_and_render_paper_labels() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let header = world_icon(&host, "&e你的传送点").unwrap();
        let components = header.components().unwrap().as_nbt();
        assert_eq!(
            components
                .get(&"minecraft:custom_name".into())
                .and_then(paper_text)
                .as_deref(),
            Some("§e你的传送点")
        );
        assert_eq!(
            components.get(&"minecraft:profile".into()),
            Some(&OVERWORLD.component())
        );

        let mut waypoint = Waypoint {
            name: "&b基地 §a港口 &z".into(),
            location: Location {
                dimension: "minecraft:the_nether".into(),
                position: [1.0, 2.0, 3.0],
                rotation: [0.0; 2],
            },
        };
        let lore = ["&8⇨ &7世界：&f下界".into()];
        let icon = waypoint_icon(&host, &waypoint, &lore).unwrap();
        let components = icon.components().unwrap().as_nbt();
        assert_eq!(
            components
                .get(&"minecraft:custom_name".into())
                .and_then(paper_text)
                .as_deref(),
            Some("§b基地 §a港口 &z")
        );
        assert_eq!(
            components
                .get(&"minecraft:lore".into())
                .and_then(paper_text)
                .as_deref(),
            Some("§8⇨ §7世界：§f下界")
        );
        assert_eq!(
            components.get(&"minecraft:profile".into()),
            Some(&NETHER.component())
        );
        assert_eq!(waypoint.name, "&b基地 §a港口 &z");

        waypoint.name = "player:death &4Deathpoint &7(Nov 19, 2026 @ 01:07)".into();
        let icon = waypoint_icon(&host, &waypoint, &[]).unwrap();
        let components = icon.components().unwrap().as_nbt();
        assert_eq!(
            components
                .get(&"minecraft:custom_name".into())
                .and_then(paper_text)
                .as_deref(),
            Some("§4Deathpoint §7(Nov 19, 2026 @ 01:07)")
        );
        assert_eq!(
            components.get(&"minecraft:profile".into()),
            Some(&DEATH.component())
        );

        let literal = head_icon(&host, &OVERWORLD, "&b", &[]).unwrap();
        assert_eq!(
            literal
                .components()
                .unwrap()
                .as_nbt()
                .get(&"minecraft:custom_name".into()),
            Some(&text("&b", "gray", false))
        );
    }
}
