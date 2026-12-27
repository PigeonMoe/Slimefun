// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

use mod_api::{
    GameMode, Hand, Host, HostTransaction, ItemPlace, ItemStack, LevelRef, MenuClickedEvent,
    MenuClosedEvent, MenuReplace, MenuSlotPlace, ParticleKey, ParticleOptions, PlayerRef,
    PlayerTeleportStatus, Registrar, ServerHost, SoundSource, Text,
};

use crate::{
    elevator::on_plate,
    factory::charging_bench,
    geology::{GPS_TRANSMITTER, GPS_TRANSMITTER_3},
    gps_controls::{self, GPS_CONTROL_PANEL, VISIBLE, WaypointPage},
    gps_waypoints::{self, Location},
    guide::{Guide, Language},
    hologram_projector::colored_label,
    items::{
        BILLON_INGOT, COBALT_INGOT, ELECTRO_MAGNET, HEATING_COIL, Kind, LEAD_INGOT,
        REINFORCED_ALLOY_INGOT, REINFORCED_PLATE, ZINC_INGOT, item,
    },
    network_recipes::{BLISTERING_INGOT_3, MEDIUM_CAPACITOR},
    network_runtime::{self, Networks},
    player_sync,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

type Position = [i32; 3];

item!(
    GPS_TELEPORTER_PYLON,
    "purple_stained_glass",
    "GPS Teleporter Pylon",
    "dark_purple",
    None,
    None
);
item!(
    GPS_TELEPORTATION_MATRIX,
    "iron_block",
    "GPS Teleporter Matrix",
    "aqua",
    None,
    None
);
item!(
    GPS_ACTIVATION_DEVICE_SHARED,
    "stone_pressure_plate",
    "GPS Activation Device (Shared)",
    "white",
    None,
    None
);
item!(
    GPS_ACTIVATION_DEVICE_PERSONAL,
    "stone_pressure_plate",
    "GPS Activation Device (Personal)",
    "white",
    None,
    None
);
item!(
    PORTABLE_TELEPORTER,
    "compass",
    "Portable Teleporter",
    "aqua",
    None,
    None
);

pub(crate) const PYLON_CARRIERS: [&str; 2] = [
    "minecraft:cyan_stained_glass",
    GPS_TELEPORTER_PYLON.material(),
];

pub(crate) fn decorate(id: &str, components: &mut mod_api::Compound) {
    if id == GPS_TELEPORTER_PYLON.id() {
        let lore = ["", "&7Teleporter Component"].map(crate::hologram_projector::colored_lore);
        components.insert("minecraft:lore".into(), mod_api::Tag::List(lore.into()));
    }
}
const PLATE_RESEARCH: Research = Research {
    id: "teleporter_activation_plates",
    name: "Teleporter Activation",
    cost: 36,
};
const PORTABLE_RESEARCH: Research = Research {
    id: "portable_teleporter",
    name: "Teleportation from Anywhere",
    cost: 42,
};
const TELEPORTER_RESEARCH: Research = Research {
    id: "teleporter",
    name: "Teleporter Base Components",
    cost: 42,
};
pub(crate) const RESEARCHES: &[Research] =
    &[TELEPORTER_RESEARCH, PLATE_RESEARCH, PORTABLE_RESEARCH];

const GLASS: Kind = Kind::Vanilla("minecraft:glass");
const ALL_TYPES: &[Kind] = &[
    GPS_TELEPORTER_PYLON,
    GPS_TELEPORTATION_MATRIX,
    GPS_ACTIVATION_DEVICE_SHARED,
    GPS_ACTIVATION_DEVICE_PERSONAL,
    crate::elevator::ELEVATOR_PLATE,
    PORTABLE_TELEPORTER,
];
pub(crate) fn item(id: &str) -> Option<Kind> {
    ALL_TYPES.iter().copied().find(|kind| kind.id() == id)
}

pub(crate) fn fixed(id: &str) -> Option<Kind> {
    item(id).filter(|kind| *kind != PORTABLE_TELEPORTER)
}

pub(crate) fn needs_owner(id: &str) -> bool {
    matches!(
        id,
        "GPS_TELEPORTATION_MATRIX" | "GPS_ACTIVATION_DEVICE_PERSONAL" | "ELEVATOR_PLATE"
    )
}

const fn craft(
    kind: Kind,
    count: u32,
    research: &'static Research,
    inputs: [Option<Kind>; 9],
) -> CraftingRecipe {
    CraftingRecipe {
        inputs,
        output: Stack { kind, count },
        research,
    }
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft(
        GPS_TELEPORTER_PYLON,
        8,
        &TELEPORTER_RESEARCH,
        [
            Some(ZINC_INGOT),
            Some(GLASS),
            Some(ZINC_INGOT),
            Some(GLASS),
            Some(HEATING_COIL),
            Some(GLASS),
            Some(ZINC_INGOT),
            Some(GLASS),
            Some(ZINC_INGOT),
        ],
    ),
    craft(
        GPS_TELEPORTATION_MATRIX,
        1,
        &TELEPORTER_RESEARCH,
        [
            Some(GPS_TELEPORTER_PYLON),
            Some(REINFORCED_ALLOY_INGOT),
            Some(GPS_TELEPORTER_PYLON),
            Some(ELECTRO_MAGNET),
            Some(GPS_CONTROL_PANEL),
            Some(ELECTRO_MAGNET),
            Some(GPS_TELEPORTER_PYLON),
            Some(REINFORCED_ALLOY_INGOT),
            Some(GPS_TELEPORTER_PYLON),
        ],
    ),
    craft(
        GPS_ACTIVATION_DEVICE_SHARED,
        1,
        &PLATE_RESEARCH,
        [
            None,
            Some(Kind::Vanilla("minecraft:stone_pressure_plate")),
            None,
            Some(Kind::Vanilla("minecraft:redstone")),
            Some(GPS_TRANSMITTER),
            Some(Kind::Vanilla("minecraft:redstone")),
            Some(BILLON_INGOT),
            Some(BILLON_INGOT),
            Some(BILLON_INGOT),
        ],
    ),
    craft(
        GPS_ACTIVATION_DEVICE_PERSONAL,
        1,
        &PLATE_RESEARCH,
        [
            None,
            Some(LEAD_INGOT),
            None,
            Some(COBALT_INGOT),
            Some(GPS_ACTIVATION_DEVICE_SHARED),
            Some(COBALT_INGOT),
            None,
            Some(LEAD_INGOT),
            None,
        ],
    ),
    craft(
        PORTABLE_TELEPORTER,
        1,
        &PORTABLE_RESEARCH,
        [
            Some(ELECTRO_MAGNET),
            Some(GPS_TRANSMITTER_3),
            Some(ELECTRO_MAGNET),
            Some(REINFORCED_PLATE),
            Some(GPS_TELEPORTATION_MATRIX),
            Some(REINFORCED_PLATE),
            Some(BLISTERING_INGOT_3),
            Some(MEDIUM_CAPACITOR),
            Some(BLISTERING_INGOT_3),
        ],
    ),
];

static PORTAL: OnceLock<ParticleKey> = OnceLock::new();
const INTERVAL: i64 = 10;
const ARRIVAL_TIMEOUT: i64 = 1_200;
const ADMIN_COMPLEXITY: u32 = 999_999_999;

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let _ = PORTAL.set(registrar.particle_key("minecraft:portal"));
}

#[derive(Clone, Copy)]
struct Source {
    owner: u128,
    level: LevelRef,
    origin: Position,
    plate: Option<Position>,
    complexity: u32,
}

impl Source {
    fn position(self) -> [f64; 3] {
        let [x, y, z] = self.origin;
        [f64::from(x) + 0.5, f64::from(y) + 2.0, f64::from(z) + 0.5]
    }
}

struct View {
    window: i32,
    source: Source,
    owner_profile: OwnerProfile,
    dimension: String,
    page: WaypointPage,
}

// Paper's PlayerProfile.fromUUID only resolves a READY session under PM-Sync.
// Local waypoints still belong to this server, even for a different visitor.
#[derive(Clone, Copy, PartialEq)]
enum OwnerProfile {
    Local,
    Synced(PlayerRef, u128),
}

impl OwnerProfile {
    fn current(host: &dyn ServerHost, owner: u128) -> Option<Self> {
        if !player_sync::strict() {
            return Some(Self::Local);
        }
        let generation = player_sync::active_generation(host, owner).ok()??;
        Some(Self::Synced(host.player(owner)?, generation))
    }
}

#[derive(Clone)]
struct Journey {
    location: Location,
    world_uuid: Option<u128>,
    origin: LevelRef,
    source: [f64; 3],
    progress: u32,
    step: u32,
    due: i64,
    waiting: bool,
}

pub(crate) struct Transport {
    cost: AtomicU32,
    viewers: Mutex<BTreeMap<u128, View>>,
    journeys: Mutex<BTreeMap<u128, Journey>>,
    activations: Mutex<BTreeMap<(String, u128), Position>>,
    standing: Mutex<BTreeMap<(String, u128), Position>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChargeError {
    ZeroCost,
    Insufficient,
}

impl ChargeError {
    fn message(self, language: Language) -> &'static str {
        match (self, language == Language::CHINESE) {
            (Self::ZeroCost, true) => {
                "&c便携传送器的费用设为 0 J，暂时无法使用。请联系管理员将费用设为 1–50 J。"
            }
            (Self::ZeroCost, false) => {
                "&cThe Portable Teleporter cost is set to 0 J. Ask an administrator to set it to 1–50 J to enable teleportation."
            }
            (Self::Insufficient, true) => "&c便携传送器电量不足，请先充电。",
            (Self::Insufficient, false) => "&cThe Portable Teleporter needs more charge.",
        }
    }
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            cost: AtomicU32::new(10),
            viewers: Mutex::new(BTreeMap::new()),
            journeys: Mutex::new(BTreeMap::new()),
            activations: Mutex::new(BTreeMap::new()),
            standing: Mutex::new(BTreeMap::new()),
        }
    }
}

impl Transport {
    pub fn configure(&self, table: &toml::Table) {
        let cost = table
            .get("portable-teleporter")
            .and_then(toml::Value::as_table)
            .and_then(|table| table.get("teleportation-cost"))
            .and_then(toml::Value::as_integer)
            .filter(|value| (0..=50).contains(value))
            .unwrap_or(10);
        self.cost.store(cost as u32, Ordering::Relaxed);
    }

    fn debit_portable(&self, host: &dyn Host, stack: &ItemStack) -> Result<ItemStack, ChargeError> {
        let cost = self.cost.load(Ordering::Relaxed);
        // PortableTeleporter's setting accepts zero, but Rechargeable.removeItemCharge
        // requires a positive amount before the GUI can open.
        if cost == 0 {
            return Err(ChargeError::ZeroCost);
        }
        charging_bench::pay_teleport(host, stack, cost).ok_or(ChargeError::Insufficient)
    }

    fn active(&self, uuid: u128) -> bool {
        self.journeys.lock().unwrap().contains_key(&uuid)
            || self.viewers.lock().unwrap().contains_key(&uuid)
    }

    pub fn use_portable(
        &self,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        hand: Hand,
        guide: &Guide,
    ) -> bool {
        let held = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        let Some(stack) = held
            .stack(host)
            .filter(|stack| PORTABLE_TELEPORTER.matches(host, stack))
        else {
            return false;
        };
        self.activate_portable(networks, host, player, hand, &stack, guide);
        true
    }

    // Callers have verified the compass or paid for the selected multi-tool
    // mode. The second payment always applies to that exact held stack.
    pub(crate) fn activate_portable(
        &self,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        hand: Hand,
        stack: &ItemStack,
        guide: &Guide,
    ) {
        let via_tool = crate::multi_tool::is_tool(host, stack);
        let held = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        // A second use cannot open a new teleporter while this player's
        // menu or journey is active. Do not charge for that rejected use.
        if self.active(player.uuid()) {
            return;
        }
        if !via_tool && !research::can_use(host, player, &PORTABLE_RESEARCH) {
            tell(
                host,
                player,
                "Unlock Teleportation from Anywhere to use the Portable Teleporter.",
            );
            return;
        }
        let Some(level) = player.entity().level(host) else {
            return;
        };
        let Some([x, y, z]) = player.entity().block_position(host) else {
            return;
        };
        let replacement = match self.debit_portable(host, stack) {
            Ok(stack) => stack,
            Err(_) if via_tool => return,
            Err(error) => {
                let message = error.message(guide.player_language(host, player));
                let _ = player.tell(host, guide.prefixed_message(message));
                return;
            }
        };
        let paid = host.transaction(|host, tx| {
            // A creative hand supplies items without losing the original.
            // Paper edits the held stack in place, including its shared charge.
            let mut matched = false;
            if !held.edit(host, tx, |live| {
                if live == stack {
                    live.copy_component_from(&replacement, "minecraft:custom_data");
                    live.copy_component_from(&replacement, "minecraft:lore");
                    matched = true;
                }
            }) || !matched
            {
                return Err(());
            }
            Ok(())
        });
        if paid.is_ok() {
            // Paper takes the charge before opening a portable menu.
            let complexity = networks.lock().unwrap().gps_complexity(player.uuid());
            self.open(
                guide,
                host,
                player,
                Source {
                    level,
                    owner: player.uuid(),
                    origin: [x, y.saturating_sub(1), z],
                    plate: None,
                    complexity,
                },
                0,
            );
        }
    }

    pub fn step(&self, dimension: &str, player: u128, pos: Position) {
        let key = (dimension.to_owned(), player);
        if self.standing.lock().unwrap().get(&key) == Some(&pos) {
            return;
        }
        self.activations.lock().unwrap().entry(key).or_insert(pos);
    }

    pub(crate) fn open_admin(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        owner: u128,
    ) -> Result<(), &'static str> {
        let level = player
            .entity()
            .level(host)
            .ok_or("无法读取你所在的世界。")?;
        let [x, y, z] = player
            .entity()
            .block_position(host)
            .ok_or("无法读取你的当前位置。")?;
        let below = y.checked_sub(1).ok_or("无法读取你的当前位置。")?;
        self.open(
            guide,
            host,
            player,
            Source {
                level,
                owner,
                origin: [x, below, z],
                plate: None,
                complexity: ADMIN_COMPLEXITY,
            },
            0,
        );
        Ok(())
    }

    fn open(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        source: Source,
        requested: usize,
    ) {
        let uuid = player.uuid();
        if self.active(uuid) || (source.owner != uuid && player_sync::blocked(host, uuid)) {
            return;
        }
        let Some(dimension) = source.level.dimension().id(host) else {
            return;
        };
        let Some(owner_profile) = OwnerProfile::current(host, source.owner) else {
            cancelled(guide, host, player);
            return;
        };
        // A synchronized owner's login performs the import before admission.
        // Only standalone servers may initialize an offline target on demand.
        if owner_profile == OwnerProfile::Local
            && let Err(error) = gps_waypoints::import(host, source.owner)
        {
            tell(host, player, error);
            return;
        }
        let points = match gps_waypoints::load(host, source.owner) {
            Ok(waypoints) => waypoints,
            Err(error) => {
                tell(host, player, error);
                return;
            }
        };
        let background = gps_controls::icon(
            host,
            Kind::Vanilla("minecraft:gray_stained_glass_pane"),
            " ",
            &[],
        );
        let mut items = vec![background; 54];
        for slot in VISIBLE {
            items[slot] = None;
        }
        let language = guide.player_language(host, player);
        let header = language.command_message("machines.TELEPORTER.gui.title");
        items[4] = gps_controls::world_icon(host, &format!("&e{header}"));
        let page =
            WaypointPage::render(host, language, &mut items, points, requested, |waypoint| {
                let time = time_steps(
                    source.complexity,
                    source.position(),
                    &dimension,
                    &waypoint.location,
                );
                destination_lore(language, &waypoint.location, time)
            });

        let mut title = Text::literal(if language == Language::CHINESE {
            "传送器"
        } else {
            "Teleporter"
        });
        title.style.color = Some("dark_aqua".into());
        let opened = match source.plate {
            Some(plate) => host.open_inventory_menu_at(
                player,
                source.level,
                plate,
                6,
                title,
                items,
                MenuReplace::CloseFirst,
            ),
            None => host.open_menu(uuid, 6, title, items, MenuReplace::CloseFirst),
        };
        if let Ok(Some(window)) = opened {
            if player
                .back_mod_menu_slots(host, window, vec![MenuSlotPlace::Decoration; 54])
                .is_err()
            {
                host.close_menu(uuid);
                return;
            }
            self.viewers.lock().unwrap().insert(
                uuid,
                View {
                    window,
                    dimension,
                    source,
                    owner_profile,
                    page,
                },
            );
            play(host, player, "minecraft:ui.button.click", 1.0);
        }
    }

    fn take_selection(&self, event: &MenuClickedEvent) -> Option<View> {
        crate::menu_click::classify(event)?;
        let mut viewers = self.viewers.lock().unwrap();
        let view = viewers.get(&event.uuid)?;
        let slot = usize::try_from(event.slot).ok()?;
        if view.window != event.window
            || (view.page.target(slot).is_none() && !view.page.entries.contains_key(&slot))
        {
            return None;
        }
        // Consume the window before closing it. Its close notification can
        // arrive after the next click or even after a new window has opened.
        viewers.remove(&event.uuid)
    }

    pub fn clicked(&self, guide: &Guide, host: &mut dyn ServerHost, event: &MenuClickedEvent) {
        let Some(view) = self.take_selection(event) else {
            return;
        };
        host.close_menu(event.uuid);
        let Some(player) = host.player(event.uuid) else {
            return;
        };
        let source = view.source;
        let position = source.position();
        let Some(now) = source
            .level
            .game_time(host)
            .filter(|_| stays_near(host, player, source.level, position))
        else {
            cancelled(guide, host, player);
            return;
        };
        if let Some(plate) = source.plate
            && self.activate(host, player, source.level, plate, guide)
                != Some((source.owner, source.origin))
        {
            cancelled(guide, host, player);
            return;
        }
        // A menu can outlive its owner's connection or transfer generation.
        if OwnerProfile::current(host, source.owner) != Some(view.owner_profile) {
            cancelled(guide, host, player);
            return;
        }
        let slot = event.slot as usize;
        if let Some(target) = view.page.target(slot) {
            // Keep the original matrix/owner and paid portable activation.
            self.open(guide, host, player, source, target);
            return;
        }
        let Some((id, point, world)) = view.page.entries.get(&slot) else {
            return;
        };
        if !gps_waypoints::load(host, source.owner).is_ok_and(|points| {
            points.entries.get(id) == Some(point) && points.world_uuid(id) == *world
        }) {
            let message = if guide.player_language(host, player) == Language::CHINESE {
                "&c该传送点已更改，请重新打开传送菜单。"
            } else {
                "&cThat GPS waypoint has changed. Reopen the teleporter."
            };
            let _ = player.tell(host, guide.prefixed_message(message));
            return;
        }
        let time = time_steps(
            source.complexity,
            position,
            &view.dimension,
            &point.location,
        );
        let journey = Journey {
            location: point.location.clone(),
            world_uuid: *world,
            origin: source.level,
            source: position,
            progress: 0,
            step: (100 / time).max(1),
            due: now.saturating_add(INTERVAL),
            waiting: false,
        };
        self.journeys.lock().unwrap().insert(event.uuid, journey);
        progress(guide, host, player, source.level, position, 0);
    }

    pub fn tick(
        &self,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        level: LevelRef,
        guide: &Guide,
    ) {
        let Some(now) = level.game_time(host) else {
            return;
        };
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        self.standing
            .lock()
            .unwrap()
            .retain(|(dim, uuid), &mut plate| {
                dim != &dimension
                    || host
                        .player(*uuid)
                        .is_some_and(|player| on_plate(host, player, level, plate))
            });
        let triggers = {
            let mut queued = self.activations.lock().unwrap();
            let triggers: Vec<_> = queued
                .iter()
                .filter_map(|((dim, uuid), &pos)| (dim == &dimension).then_some((*uuid, pos)))
                .collect();
            queued.retain(|(dim, _), _| dim != &dimension);
            triggers
        };
        for (uuid, plate) in triggers {
            let Some(player) = host
                .player(uuid)
                .filter(|player| on_plate(host, *player, level, plate))
            else {
                continue;
            };
            let Some((owner, origin)) = self.activate(host, player, level, plate, guide) else {
                continue;
            };
            self.standing
                .lock()
                .unwrap()
                .insert((dimension.clone(), uuid), plate);
            let complexity = networks.lock().unwrap().gps_complexity(owner);
            self.open(
                guide,
                host,
                player,
                Source {
                    level,
                    owner,
                    origin,
                    plate: Some(plate),
                    complexity,
                },
                0,
            );
        }

        let due: Vec<_> = self
            .journeys
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, journey)| journey.origin == level && journey.due <= now)
            .map(|(&uuid, _)| uuid)
            .collect();
        for uuid in due {
            let Some(mut journey) = self.journeys.lock().unwrap().remove(&uuid) else {
                continue;
            };
            let Some(player) = host.player(uuid) else {
                continue;
            };
            if journey.waiting
                || crate::player_sync::blocked(host, uuid)
                || !stays_near(host, player, journey.origin, journey.source)
            {
                cancelled(guide, host, player);
                continue;
            }
            journey.progress += journey.step;
            if journey.progress < 100 {
                progress(guide, host, player, level, journey.source, journey.progress);
                journey.due = now.saturating_add(INTERVAL);
                self.journeys.lock().unwrap().insert(uuid, journey);
                continue;
            }
            let destination = &journey.location;
            if !gps_waypoints::MountedWorld::get(host, &destination.dimension)
                .is_some_and(|world| world.uuid == journey.world_uuid)
            {
                cancelled(guide, host, player);
                continue;
            }
            match player.teleport_checked(
                host,
                &destination.dimension,
                destination.position,
                Some(destination.rotation),
            ) {
                Ok(PlayerTeleportStatus::Moved) => {
                    arrived(guide, host, player, level, destination.position)
                }
                Ok(PlayerTeleportStatus::Queued) => {
                    journey.waiting = true;
                    journey.due = now.saturating_add(ARRIVAL_TIMEOUT);
                    self.journeys.lock().unwrap().insert(uuid, journey);
                }
                _ => cancelled(guide, host, player),
            }
        }
    }

    fn activate(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        plate: Position,
        guide: &Guide,
    ) -> Option<(u128, Position)> {
        if !matches!(
            player.game_mode(host),
            Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure)
        ) {
            return None;
        }
        let (kind, owner) = network_runtime::gps_device_at(host, level, plate)?;
        if !can_use_device(guide, host, player, kind, owner) {
            return None;
        }
        let [x, y, z] = plate;
        let origin = [x, y.checked_sub(1)?, z];
        let (matrix, owner) = network_runtime::gps_device_at(host, level, origin)?;
        if matrix != GPS_TELEPORTATION_MATRIX {
            return None;
        }
        if !pylons(origin).all(|at| {
            network_runtime::gps_device_at(host, level, at)
                .is_some_and(|(kind, _)| kind == GPS_TELEPORTER_PYLON)
        }) {
            return None;
        }
        Some((owner?, origin))
    }

    pub fn teleported(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        uuid: u128,
        dimension: &str,
        position: [f64; 3],
    ) {
        let mut journeys = self.journeys.lock().unwrap();
        if !journeys.get(&uuid).is_some_and(|journey| {
            journey.waiting
                && journey.location.dimension == dimension
                && journey.location.position == position
        }) {
            return;
        }
        journeys.remove(&uuid);
        drop(journeys);
        if let Some(player) = host.player(uuid)
            && let Some(level) = player.entity().level(host)
        {
            arrived(guide, host, player, level, position);
        }
    }

    pub fn unload(&self, host: &dyn Host, dimension: &str) {
        self.viewers
            .lock()
            .unwrap()
            .retain(|_, view| view.dimension != dimension);
        self.journeys.lock().unwrap().retain(|_, journey| {
            journey.origin.dimension().id(host).as_deref() != Some(dimension)
                && journey.location.dimension != dimension
        });
        self.activations
            .lock()
            .unwrap()
            .retain(|(dim, _), _| dim != dimension);
        self.standing
            .lock()
            .unwrap()
            .retain(|(dim, _), _| dim != dimension);
    }

    pub fn close(&self, event: &MenuClosedEvent) {
        let mut viewers = self.viewers.lock().unwrap();
        if viewers
            .get(&event.uuid)
            .is_some_and(|view| view.window == event.window)
        {
            viewers.remove(&event.uuid);
        }
    }

    pub fn logout(&self, player: u128) {
        self.viewers.lock().unwrap().remove(&player);
        self.journeys.lock().unwrap().remove(&player);
        self.activations
            .lock()
            .unwrap()
            .retain(|(_, uuid), _| *uuid != player);
        self.standing
            .lock()
            .unwrap()
            .retain(|(_, uuid), _| *uuid != player);
    }

    pub fn clear(&self) {
        self.viewers.lock().unwrap().clear();
        self.journeys.lock().unwrap().clear();
        self.activations.lock().unwrap().clear();
        self.standing.lock().unwrap().clear();
    }
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn time_steps(complexity: u32, source: [f64; 3], dimension: &str, destination: &Location) -> u32 {
    if complexity < 100 {
        return 100;
    }
    let squared = if destination.dimension == dimension {
        (distance_squared(source, destination.position) as u32).min(100_000_000)
    } else {
        150_000_000
    };
    // TeleportationManager.getTeleportationTime computes the speed as a Java
    // int. Three powered tier-four transmitters can already wrap the square
    // back to a small positive speed. Negative speeds give the minimum time.
    let Ok(complexity) = i32::try_from(complexity) else {
        // The Horizon network also accepts saturated totals outside Java's range.
        return 1;
    };
    let speed = complexity.wrapping_mul(complexity).wrapping_add(50_000);
    if speed <= 0 {
        return 1;
    }
    (4 * squared / speed as u32).clamp(1, 40)
}

fn stays_near(host: &dyn Host, player: PlayerRef, level: LevelRef, source: [f64; 3]) -> bool {
    player.entity().level(host) == Some(level)
        && host
            .living(player.entity())
            .and_then(|living| living.health(host))
            .is_some_and(|health| health > 0.0)
        && player
            .entity()
            .position(host)
            .is_some_and(|position| distance_squared(source, position) < 2.0)
}

fn can_use_device(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    kind: Kind,
    owner: Option<u128>,
) -> bool {
    // TeleporterListener checks the stepped-on item's canUse before its
    // hasAccess. The matrix owner supplies the waypoints, not the permission.
    (kind == GPS_ACTIVATION_DEVICE_SHARED || kind == GPS_ACTIVATION_DEVICE_PERSONAL)
        && !guide.refuses_activation(host, player, kind.id())
        && (kind == GPS_ACTIVATION_DEVICE_SHARED || owner == Some(player.uuid()))
}

fn pylons([x, y, z]: Position) -> impl Iterator<Item = Position> {
    (-1..=1).flat_map(move |dx| {
        (-1..=1).filter_map(move |dz| {
            if dx == 0 && dz == 0 {
                return None;
            }
            Some([x.checked_add(dx)?, y, z.checked_add(dz)?])
        })
    })
}

fn progress(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    at: [f64; 3],
    progress: u32,
) {
    show(guide, host, player, Status::Progress(progress));
    particles(host, level, at, (progress * 2) as i32);
    play(host, player, "minecraft:block.beacon.ambient", 0.6);
}

fn arrived(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    at: [f64; 3],
) {
    show(guide, host, player, Status::Arrived);
    particles(host, level, [at[0], at[1] + 1.0, at[2]], 200);
    play(host, player, "minecraft:block.beacon.activate", 1.0);
}

fn cancelled(guide: &Guide, host: &mut dyn ServerHost, player: PlayerRef) {
    show(guide, host, player, Status::Cancelled);
}

fn particles(host: &mut dyn ServerHost, level: LevelRef, at: [f64; 3], count: i32) {
    if let Some(&particle) = PORTAL.get() {
        level.send_particles(
            host,
            &ParticleOptions::simple(particle),
            None,
            at,
            [0.2, 0.8, 0.2],
            0.0,
            count,
        );
    }
}

fn destination_lore(language: Language, location: &Location, time: u32) -> Vec<String> {
    let mut lines = vec![String::new()];
    lines.extend(gps_controls::coordinates(
        language,
        &location.dimension,
        location.position,
    ));
    let estimate = language.command_message("machines.TELEPORTER.gui.time");
    let action = language.command_message("machines.TELEPORTER.gui.tooltip");
    lines.push(format!("&8⇨ &7{estimate}: &f{:.1}s", f64::from(time) / 2.0));
    lines.push(String::new());
    lines.push(format!("&8⇨ &c{action}"));
    lines
}

enum Status {
    Progress(u32),
    Arrived,
    Cancelled,
}

impl Status {
    fn title(self, language: Language) -> (Text, Text, [i32; 3]) {
        let (key, subtitle, times) = match self {
            Self::Progress(value) => (
                "machines.TELEPORTER.teleporting",
                format!("&b{value}%"),
                [0, 60, 0],
            ),
            Self::Arrived => (
                "machines.TELEPORTER.teleported",
                "&b100%".into(),
                [20, 60, 20],
            ),
            // Paper deliberately obfuscates the digits instead of reporting 40% progress.
            Self::Cancelled => (
                "machines.TELEPORTER.cancelled",
                "&c&k40&f&c%".into(),
                [20, 60, 20],
            ),
        };
        (
            colored_label(language.command_message(key)),
            colored_label(&subtitle),
            times,
        )
    }
}

fn show(guide: &Guide, host: &mut dyn ServerHost, player: PlayerRef, status: Status) {
    let (title, subtitle, times) = status.title(guide.player_language(host, player));
    let _ = crate::player_title::show(host, player, title, subtitle, times);
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, message: impl Into<String>) {
    let _ = player.tell(host, Text::literal(message.into()));
}

fn play(host: &mut dyn ServerHost, player: PlayerRef, event: &str, pitch: f32) {
    let _ = player.play_sound(host, event, SoundSource::Master, 1.0, pitch);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_permissions::tests::World;
    use mod_api::prelude::PlayersHost;

    impl Transport {
        // The journey fixture supplies a powered network's total without
        // installing and ticking an energy grid.
        pub(crate) fn open_test_network(
            &self,
            guide: &Guide,
            host: &mut dyn ServerHost,
            player: PlayerRef,
            complexity: u32,
        ) {
            let level = player.entity().level(host).unwrap();
            self.open(
                guide,
                host,
                player,
                Source {
                    level,
                    owner: player.uuid(),
                    origin: [0, 63, 0],
                    plate: None,
                    complexity,
                },
                0,
            );
        }
    }

    #[test]
    fn existing_teleporter_menu_or_journey_never_charges_either_hand_again() {
        use mod_api::{Identifier, Tag, testing::FakeHost};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(PORTABLE_TELEPORTER.material()).unwrap()])
            .unwrap();
        let empty = PORTABLE_TELEPORTER.stack(&host, 1).unwrap();
        let charged = charging_bench::fully_charge(&host, &empty).unwrap();
        let inventory = BTreeMap::from([(0, charged.clone()), (-106, charged)]);
        let state = host.join(11, 1);
        state.slots = inventory.clone();
        state.persistent_data.insert(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:portable_teleporter", Tag::Byte(1))]),
        );
        let player = host.player(11).unwrap();
        let guide = Guide::default();
        let transport = Transport::default();
        let networks = Mutex::new(Networks::default());
        let level = host.level.level();
        let check = |host: &mut FakeHost| {
            assert!(transport.active(11));
            assert!(!transport.active(12));
            for hand in [Hand::Main, Hand::Off] {
                assert!(transport.use_portable(&networks, host, player, hand, &guide));
                assert_eq!(host.players.get(11).unwrap().slots, inventory);
            }
        };
        transport.viewers.lock().unwrap().insert(
            11,
            View {
                window: 5,
                owner_profile: OwnerProfile::Local,
                source: Source {
                    owner: 12,
                    level,
                    origin: [0; 3],
                    plate: None,
                    complexity: 100,
                },
                dimension: "minecraft:overworld".into(),
                page: WaypointPage::default(),
            },
        );
        transport.close(&MenuClosedEvent {
            uuid: 11,
            window: 4,
        });
        check(&mut host);
        transport.close(&MenuClosedEvent {
            uuid: 11,
            window: 5,
        });
        assert!(!transport.active(11));
        transport.journeys.lock().unwrap().insert(
            11,
            Journey {
                location: Location {
                    dimension: "minecraft:the_nether".into(),
                    position: [0.0; 3],
                    rotation: [0.0; 2],
                },
                world_uuid: None,
                origin: level,
                source: [0.0; 3],
                progress: 50,
                step: 10,
                due: 100,
                waiting: false,
            },
        );
        check(&mut host);
        transport.logout(11);
        assert!(!transport.active(11));
    }

    #[test]
    fn a_multi_tool_teleport_pays_both_costs_and_validates_the_teleporters_capacity() {
        use crate::multi_tool::{CARBONADO_MULTI_TOOL, DURALUMIN_MULTI_TOOL};
        use mod_api::{Identifier, Tag, testing::FakeHost};

        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:shears").unwrap()])
            .unwrap();
        let transport = Transport::default();
        for (tier, initial, expected) in [
            (DURALUMIN_MULTI_TOOL, 10.29, None),
            (DURALUMIN_MULTI_TOOL, 10.30, Some(0.0_f32)),
            (DURALUMIN_MULTI_TOOL, 20.00, Some(9.7)),
            (CARBONADO_MULTI_TOOL, 60.30, Some(50.0)),
            (CARBONADO_MULTI_TOOL, 60.31, None),
            (CARBONADO_MULTI_TOOL, 100.00, None),
        ] {
            let empty = tier.stack(&host, 1).unwrap();
            let charged = charging_bench::recharge(&host, &empty, initial).unwrap();
            let selected = charging_bench::discharge(&host, &charged, 0.3).unwrap();
            let result = transport.debit_portable(&host, &selected);
            let Some(remaining) = expected else {
                assert_eq!(result, Err(ChargeError::Insufficient), "{initial}");
                continue;
            };
            let paid = result.unwrap();
            assert!(tier.matches(&host, &paid));
            let components = paid.components().unwrap().as_nbt();
            let values = components[&"minecraft:custom_data".into()]
                .get("PublicBukkitValues")
                .unwrap();
            assert_eq!(
                values.get("slimefun:item_charge"),
                Some(&Tag::Float(remaining.to_bits()))
            );
            let Tag::List(lines) = &components[&"minecraft:lore".into()] else {
                panic!()
            };
            assert!(
                lines.contains(&charging_bench::charge_lore(remaining, 50.0)),
                "{initial}"
            );
        }
    }

    #[test]
    fn portable_teleporter_requires_positive_cost_and_preserves_the_configured_charge() {
        use mod_api::{Identifier, Tag, testing::FakeHost};
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(PORTABLE_TELEPORTER.material()).unwrap()])
            .unwrap();
        let empty = PORTABLE_TELEPORTER.stack(&host, 1).unwrap();
        let full = charging_bench::fully_charge(&host, &empty).unwrap();
        let transport = Transport::default();
        let configure = |cost: i32| {
            transport.configure(
                &format!("[portable-teleporter]\nteleportation-cost = {cost}")
                    .parse()
                    .unwrap(),
            );
        };
        configure(0);
        for stack in [&empty, &full] {
            let error = transport.debit_portable(&host, stack).unwrap_err();
            assert_eq!(error, ChargeError::ZeroCost);
            assert!(error.message(Language::CHINESE).contains("管理员"));
            assert!(error.message(Language::ENGLISH).contains("1–50 J"));
        }
        for (cost, remaining) in [(1, 49.0_f32), (17, 33.0), (50, 0.0), (-1, 40.0), (51, 40.0)] {
            configure(cost);
            let paid = transport.debit_portable(&host, &full).unwrap();
            let patch = paid.components().unwrap().as_nbt();
            let values = patch
                .get(&"minecraft:custom_data".into())
                .unwrap()
                .get("PublicBukkitValues")
                .unwrap();
            assert_eq!(
                values.get("slimefun:item_charge"),
                Some(&Tag::Float(remaining.to_bits()))
            );
            assert_eq!(
                transport.debit_portable(&host, &empty),
                Err(ChargeError::Insufficient)
            );
        }
    }

    #[test]
    fn plate_permissions_are_independent_and_the_personal_owner_must_also_qualify() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        let shared = GPS_ACTIVATION_DEVICE_SHARED;
        let personal = GPS_ACTIVATION_DEVICE_PERSONAL;
        let restrict = |kind: Kind| {
            guide.item_permissions.configure(
                &format!(
                    "[item-permissions.{}]\npermission = 'test.teleport'",
                    kind.id()
                )
                .parse()
                .unwrap(),
            );
        };
        restrict(shared);
        let mut host = World::carrying(&guide.item_permissions, &[], vec![PLATE_RESEARCH.id]);
        let player = host.player(11).unwrap();
        let mut allowed = |kind, owner| can_use_device(&guide, &mut host, player, kind, owner);
        assert!(!allowed(shared, None));
        assert!(allowed(personal, Some(11)));
        assert!(!allowed(personal, Some(12)));
        assert!(!allowed(personal, None));
        restrict(personal);
        assert!(!allowed(personal, Some(11)));
        assert!(allowed(shared, None));
        // A matrix or another device cannot act as a plate after a block replacement.
        restrict(GPS_TELEPORTATION_MATRIX);
        assert!(allowed(personal, Some(11)));
        assert!(allowed(shared, Some(12)));
        assert!(!allowed(GPS_TELEPORTATION_MATRIX, Some(11)));
        assert!(!allowed(crate::elevator::ELEVATOR_PLATE, Some(11)));
    }

    #[test]
    fn neither_teleporter_plate_works_without_the_activation_research() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        let mut host = World::carrying(&guide.item_permissions, &[], vec![]);
        let player = host.player(11).unwrap();
        for kind in [GPS_ACTIVATION_DEVICE_SHARED, GPS_ACTIVATION_DEVICE_PERSONAL] {
            assert!(!can_use_device(&guide, &mut host, player, kind, Some(11)));
        }
    }

    #[test]
    fn paper_progress_uses_500_ms_steps_with_distance_and_complexity() {
        let source = [0.0; 3];
        let mut destination = Location {
            dimension: "minecraft:overworld".into(),
            position: [1000.0, 0.0, 0.0],
            rotation: [0.0; 2],
        };
        assert_eq!(
            time_steps(99, source, &destination.dimension, &destination),
            100
        );
        assert_eq!(
            time_steps(100, source, &destination.dimension, &destination),
            40
        );
        assert_eq!(
            time_steps(600, source, &destination.dimension, &destination),
            9
        );
        assert_eq!(
            time_steps(600, source, "minecraft:the_nether", &destination),
            40
        );
        // The square wraps negative first, then crosses zero. The distance
        // cap and the integer division apply separately in each dimension.
        assert_eq!(
            time_steps(46_341, source, "minecraft:the_nether", &destination),
            1
        );
        assert_eq!(
            time_steps(65_536, source, "minecraft:the_nether", &destination),
            40
        );
        assert_eq!(
            time_steps(65_540, source, &destination.dimension, &destination),
            6
        );
        assert_eq!(
            time_steps(65_540, source, "minecraft:the_nether", &destination),
            40
        );
        destination.position = [30.0, 0.0, 0.0];
        assert_eq!(
            time_steps(100, source, &destination.dimension, &destination),
            1
        );
        assert_eq!(
            time_steps(u32::MAX, source, "minecraft:the_end", &destination),
            1
        );
        assert_eq!(
            time_steps(ADMIN_COMPLEXITY, source, "minecraft:the_end", &destination),
            1
        );
    }

    #[test]
    fn the_matrix_needs_each_neighbor_and_personal_checks_its_own_owner() {
        let offsets: Vec<_> = pylons([0, 64, 0]).collect();
        assert_eq!(offsets.len(), 8);
        assert!(!offsets.contains(&[0, 64, 0]));
        assert!(offsets.contains(&[-1, 64, 1]));
        assert!(needs_owner(GPS_TELEPORTATION_MATRIX.id()));
        assert!(needs_owner(GPS_ACTIVATION_DEVICE_PERSONAL.id()));
        assert!(!needs_owner(GPS_ACTIVATION_DEVICE_SHARED.id()));
    }
}
