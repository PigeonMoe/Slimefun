// SPDX-License-Identifier: GPL-3.0-only

use std::{
    cell::OnceCell,
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, Mutex},
};

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, BlockDropsEvent, BlockEntityRef,
    BlockItemPlacePreEvent, Compound, ConfigFileError, ConfigPath, Flow, Holder, HostSide,
    HostTransaction, Identifier, InteractionResult, InventoryMarkerHolder,
    InventoryTransferEndpoint, ItemKey, ItemPart, ItemStack, LevelHost, LevelRef, LightLayer,
    OnBlockPlacedByEvent, SavedBlock, SavedBlockAttachment, ServerHost, Tag, UseOnEvent,
};

use crate::{
    factory::{
        animal_machines, assemblers, crop_growth, experience_collector, fluid_pump, reactors,
        tree_growth,
    },
    geo_deposits, geology,
    gps_transport::{GPS_TELEPORTER_PYLON, PYLON_CARRIERS},
    guide::Guide,
    items::{Kind, decorative_head, item_id, network_item},
    machine::Settings,
    networks::Component,
    random::Rolls,
    storage::{coordinates, encoded_dimension},
};

#[path = "network_energy_store.rs"]
mod energy_store;
#[cfg(test)]
pub(crate) use energy_store::tests::EnergyHost;
#[path = "cargo_menu.rs"]
mod cargo_menu;
#[path = "cargo_topology.rs"]
mod cargo_topology;
#[cfg(test)]
pub(crate) use cargo_topology::with_cargo_check;
pub(crate) use cargo_topology::{
    cargo_item_move, cargo_stack_move, paper_control_text, paper_model_data, paper_text,
    same_text as same_paper_text, similar as paper_item_similar, unwrap_list_item,
};
#[path = "network_discovery.rs"]
mod network_discovery;
#[path = "network_paper_order.rs"]
mod network_paper_order;
#[path = "network_saved_nodes.rs"]
mod network_saved_nodes;
#[path = "network_visuals.rs"]
mod network_visuals;
#[path = "plain_network.rs"]
mod plain_network;
#[path = "trash.rs"]
pub(crate) mod trash;

pub(crate) use energy_store::{
    MenuSnapshot, clear_removals as clear_energy_removals, discard_here as discard_saved_energy,
    flush_retired as flush_retired_energy, flush_retired_before_drops as flush_energy_before_drops,
    has_authoritative_menu, observe_removed as observe_energy_removal,
};
pub(crate) use cargo_menu::{menu_click, menu_closed, register as register_cargo, use_node};
use cargo_topology::{CargoSettings, FILTER_SLOTS};
use network_discovery::{Discovery, Order};
use network_saved_nodes::SavedNetworkNodes;
use network_visuals::Status;
pub(crate) use network_visuals::paper_hologram_id;
pub(crate) use plain_network::{
    CARRIERS as PLAIN_CARRIERS, NODES as PLAIN_NODES, dimension as dimension_name,
    is_carrier as is_plain_carrier, observe_plain_change,
};

type Position = [i32; 3];
type Nodes = BTreeMap<Position, Node>;

#[derive(Clone, Default)]
struct BlockData {
    id: String,
    charge: u32,
    energy_generation: i64,
    energy_revision: i64,
    cargo: Option<CargoSettings>,
    cargo_visualizer_disabled: bool,
    reactor_production: bool,
    stored_experience: i32,
    owner: Option<u128>,
    elevator_floor: Option<String>,
}

impl BlockData {
    fn rename_floor(&mut self, owner: u128, name: &str) -> bool {
        if self.owner != Some(owner) {
            return false;
        }
        self.elevator_floor = Some(name.to_owned());
        true
    }
}

// Marker presence binds a registration to the actual block entity. Replacing
// a head or detector removes that marker even if the replacement is identical.
static NETWORK_STATE: AttachmentType<BlockData> = AttachmentType {
    namespace: "slimefun",
    name: "network_state",
    default: BlockData::default,
    codec: Some(AttachmentCodec {
        encode: |value| {
            let charge = i32::try_from(value.charge).map_err(|_| AttachmentError::Decode)?;
            let mut data = Compound::from([
                ("id".into(), Tag::String(value.id.as_str().into())),
                ("charge".into(), Tag::Int(charge)),
            ]);
            if value.energy_generation != 0 {
                data.insert("energy_generation".into(), Tag::Long(value.energy_generation));
            }
            if value.energy_revision != 0 {
                data.insert("energy_revision".into(), Tag::Long(value.energy_revision));
            }
            if let Some(cargo) = &value.cargo {
                data.insert("cargo".into(), Tag::Compound(cargo.save()));
            }
            if value.cargo_visualizer_disabled {
                data.insert("visualizer_disabled".into(), Tag::Byte(1));
            }
            if value.reactor_production {
                data.insert("reactor_production".into(), Tag::Byte(1));
            }
            if value.stored_experience != 0 {
                data.insert("stored_exp".into(), Tag::Int(value.stored_experience));
            }
            if let Some(owner) = value.owner {
                data.insert(
                    "owner".into(),
                    Tag::String(format!("{owner:032x}").as_str().into()),
                );
            }
            if let Some(floor) = &value.elevator_floor {
                data.insert("floor".into(), Tag::String(floor.as_str().into()));
            }
            Ok(data)
        },
        decode: |data| {
            let id = saved_id(data).ok_or(AttachmentError::Decode)?;
            let Some(Tag::Int(charge)) = data.get(&"charge".into()) else {
                return Err(AttachmentError::Decode);
            };
            Ok(BlockData {
                id,
                charge: u32::try_from(*charge).map_err(|_| AttachmentError::Decode)?,
                energy_generation: match data.get(&"energy_generation".into()) {
                    None => 0,
                    Some(Tag::Long(n)) if *n >= 0 => *n,
                    _ => return Err(AttachmentError::Decode),
                },
                energy_revision: match data.get(&"energy_revision".into()) {
                    None => 0,
                    Some(Tag::Long(n)) if *n >= 0 => *n,
                    _ => return Err(AttachmentError::Decode),
                },
                cargo: match data.get(&"cargo".into()) {
                    None => None,
                    Some(Tag::Compound(cargo)) => Some(CargoSettings::load(cargo)?),
                    _ => return Err(AttachmentError::Decode),
                },
                cargo_visualizer_disabled: matches!(
                    data.get(&"visualizer_disabled".into()),
                    Some(Tag::Byte(1))
                ),
                reactor_production: matches!(
                    data.get(&"reactor_production".into()),
                    Some(Tag::Byte(1))
                ),
                stored_experience: match data.get(&"stored_exp".into()) {
                    None => 0,
                    Some(Tag::Int(points)) => *points,
                    _ => return Err(AttachmentError::Decode),
                },
                owner: match data.get(&"owner".into()) {
                    None => None,
                    Some(Tag::String(owner)) => Some(
                        parse_uuid(&owner.to_string().map_err(|_| AttachmentError::Decode)?)
                            .ok_or(AttachmentError::Decode)?,
                    ),
                    _ => return Err(AttachmentError::Decode),
                },
                elevator_floor: match data.get(&"floor".into()) {
                    None => None,
                    Some(Tag::String(floor)) => {
                        Some(floor.to_string().map_err(|_| AttachmentError::Decode)?)
                    }
                    _ => return Err(AttachmentError::Decode),
                },
            })
        },
    }),
    copy_on_death: false,
    sync: false,
};

fn saved_id(data: &Compound) -> Option<String> {
    let id = read_id(data)?;
    Component::for_item(&id)?;
    Some(id)
}

fn read_id(data: &Compound) -> Option<String> {
    let Tag::String(value) = data.get(&"id".into())? else {
        return None;
    };
    value.to_string().ok()
}

pub(crate) fn stock_inventory_marker(
    material: &str,
    read: impl FnOnce(&str, &str) -> Option<Compound>,
) -> bool {
    read(NETWORK_STATE.namespace, NETWORK_STATE.name)
        .as_ref()
        .and_then(read_id)
        .as_deref()
        .and_then(Component::for_item)
        .is_some_and(|component| {
            matches!(
                component,
                Component::AndroidInterface
                    | Component::IgnitionChamber
                    | Component::EnhancedFurnace
                    | Component::InfusedHopper
            ) && accepts_carrier(component, material)
        })
}

pub(crate) enum NetworkBreak {
    CargoFilters(Compound),
    RemoveStatus,
    NoItems,
}

pub(crate) fn network_break_marker(
    material: &str,
    read: impl FnOnce(&str, &str) -> Option<Compound>,
) -> Option<NetworkBreak> {
    let data = read(NETWORK_STATE.namespace, NETWORK_STATE.name)?;
    let id = read_id(&data)?;
    let component = Component::for_item(&id)?;
    if !accepts_carrier(component, material) {
        return None;
    }
    match component {
        Component::CargoInput | Component::CargoOutput { advanced: true } => {
            Some(NetworkBreak::CargoFilters(data))
        }
        Component::CargoManager | Component::EnergyRegulator => Some(NetworkBreak::RemoveStatus),
        Component::CargoConnector
        | Component::CargoOutput { advanced: false }
        | Component::EnergyConnector
        | Component::Capacitor(_)
        | Component::SolarGenerator { .. }
        | Component::TrashCan
        | Component::IngredientHead
        | Component::DecorativeHead
        | Component::GeoScanner
        | Component::GpsControlPanel
        | Component::GpsEmergencyTransmitter => Some(NetworkBreak::NoItems),
        _ if crate::auto_crafter::is_machine(&id) => Some(NetworkBreak::NoItems),
        _ => None,
    }
}

pub(crate) fn plain_break_without_shell(material: &str, id: Option<&str>) -> bool {
    id.and_then(Component::for_item).is_some_and(|component| {
        matches!(
            component,
            Component::ManualCrucible
                | Component::ManualComposter
                | Component::DecorativeGold
                | Component::GpsDevice(_)
        ) && accepts_carrier(component, material)
    })
}

pub(crate) fn remove_network_status(host: &mut dyn ServerHost, level: LevelRef, pos: Position) {
    network_visuals::remove_status(host, level, pos);
}

// Drops cannot represent an unknown registry key or an invalid component patch.
// Check the raw attachment before destruction, even when the typed codec failed.
// Replaying the import receipt afterwards would duplicate already removed items.
pub(crate) fn protect_cargo_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    drops: crate::inventory_destruction::Drops,
) -> bool {
    let Some(entity) = host.block_entity(level, pos) else {
        return false;
    };
    let Some(data) =
        host.block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)
    else {
        return false;
    };
    if !data.contains_key(&"cargo".into())
        || !read_id(&data)
            .as_deref()
            .and_then(Component::for_item)
            .is_some_and(has_filter_slots)
        || !level.block(host, pos).is_some_and(|key| key.id(host) == "minecraft:player_wall_head")
    {
        return false;
    }
    cargo_filter_items(&data, |id| cargo_topology::item_key(host, id))
        .is_none_or(|items| !items.is_empty() && !drops.can_return(host, level))
}

// Never return just the readable portion of a damaged menu. Recheck the
// current marker at removal time, even after a successful explosion preflight.
pub(crate) fn cargo_filter_items(
    data: &Compound,
    key: impl Fn(&str) -> Option<ItemKey>,
) -> Option<Vec<ItemStack>> {
    let Some(saved) = data.get(&"cargo".into()) else {
        return Some(Vec::new());
    };
    let Tag::Compound(saved) = saved else {
        return None;
    };
    let cargo = CargoSettings::load(saved).ok()?;
    FILTER_SLOTS
        .iter()
        .filter_map(|slot| cargo.filters.get(slot))
        .map(|sample| cargo_topology::read_filter(sample, &key))
        .collect()
}

pub(crate) fn enhanced_furnace(
    host: &dyn mod_api::Host,
    entity: mod_api::BlockEntityRef,
) -> Option<crate::enhanced_furnaces::Furnace> {
    let data =
        host.block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)?;
    crate::enhanced_furnaces::by_id(&saved_id(&data)?)
}

pub(crate) fn parse_uuid(value: &str) -> Option<u128> {
    let owned;
    let clean = if value.len() == 36
        && [8, 13, 18, 23]
            .into_iter()
            .all(|index| value.as_bytes()[index] == b'-')
    {
        owned = value.replace('-', "");
        owned.as_str()
    } else {
        value
    };
    (clean.len() == 32 && clean.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u128::from_str_radix(clean, 16).ok())
        .flatten()
}

pub(crate) fn read_stack(
    data: &Compound,
    key: impl FnOnce(&str) -> Option<ItemKey>,
) -> Option<ItemStack> {
    let (Some(Tag::String(id)), Some(Tag::Int(count))) =
        (data.get(&"id".into()), data.get(&"count".into()))
    else {
        return None;
    };
    if !(1..=99).contains(count) {
        return None;
    }
    let mut stack = ItemStack::new(key(&id.to_string().ok()?)?, *count as u32)?;
    if let Some(Tag::Compound(components)) = data.get(&"components".into()) {
        stack.set_components(components.clone()).ok()?;
    }
    Some(stack)
}

pub(crate) struct NetworkPlacement {
    pub(crate) networks: Arc<Mutex<Networks>>,
    pub(crate) guide: Arc<crate::guide::Guide>,
}

pub(crate) const PLACEMENT_CARRIERS: &[&str] = &[
    "minecraft:player_head",
    "minecraft:daylight_detector",
    "minecraft:furnace",
    "minecraft:hopper",
    "minecraft:smoker",
    "minecraft:enchanting_table",
    "minecraft:dropper",
    "minecraft:dispenser",
];

pub(crate) fn placeable_item(id: &str) -> Option<Kind> {
    Component::for_item(id)?;
    network_item(id)
}

#[mod_api::horizon_part]
impl ItemPart for NetworkPlacement {
    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        if let HostSide::Server(server) = &host
            && [
                crate::thermal_machines::COOLING_UNIT,
                crate::thermal_machines::REACTOR_COLLANT_CELL,
                crate::heated_pressure::URANIUM,
                crate::heated_pressure::PLUTONIUM,
                crate::heated_pressure::BOOSTED_URANIUM,
                crate::heated_pressure::NETHER_ICE,
                crate::heated_pressure::ENRICHED_NETHER_ICE,
                crate::heated_pressure::NETHER_ICE_COOLANT_CELL,
                reactors::NEPTUNIUM,
                crate::network_recipes::ANDROID_MEMORY_CORE,
                crate::network_recipes::CARGO_MOTOR,
                crate::infused::INFUSED_MAGNET,
                crate::elemental_staves::LAVA_CRYSTAL,
                crate::portable_crafter::PORTABLE_CRAFTER,
                crate::tape_measure::TAPE_MEASURE,
                trash::PORTABLE_DUSTBIN,
            ]
            .iter()
            .any(|item| item.matches(*server, event.stack))
        {
            return Some(InteractionResult::Fail);
        }
        if let HostSide::Server(host) = host {
            if let Some(player) = host.player(event.player) {
                if self.guide.refuses_stack_use(host, player, event.stack) {
                    return Some(InteractionResult::Fail);
                }
            } else if crate::availability::stack_denial(host.dimension(), event.stack).is_some() {
                return Some(InteractionResult::Fail);
            }
            if crate::items::GOLD_24K_BLOCK.matches(host, event.stack)
                && !host.player(event.player).is_some_and(|player| {
                    crate::research::can_use(host, player, &crate::recipes::GOLDEN_CITY)
                })
            {
                return Some(InteractionResult::Fail);
            }
            if let Some((_, research)) = item_id(event.stack).as_deref().and_then(decorative_head)
                && !host.player(event.player).is_some_and(|player| {
                    crate::research::can_use(host, player, research)
                })
            {
                return Some(InteractionResult::Fail);
            }
            if geology::GPS_EMERGENCY_TRANSMITTER.matches(host, event.stack)
                && !host.player(event.player).is_some_and(|player| {
                    crate::research::can_use(host, player, &geology::EMERGENCY_WAYPOINT)
                })
            {
                return Some(InteractionResult::Fail);
            }
            if (event.face != [0, 1, 0]
                && item_id(event.stack)
                    .is_some_and(|id| crate::android_program::mode(&id).is_some()))
                || crate::crucible::refuses_placement(host, event)
                || crate::composter::refuses_placement(host, event)
                || crate::auto_crafter::refuses_placement(host, event)
                || crate::elevator::refuses_placement(host, event)
                || cargo_topology::deny_unresearched_node(&self.guide, host, event)
            {
                return Some(InteractionResult::Fail);
            }
        }
        None
    }

    fn block_item_place_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut BlockItemPlacePreEvent<'_>,
    ) -> Flow {
        if self.guide.refuses_stack_use(host, event.player, event.stack)
            || cargo_topology::deny_cargo_placement(&self.guide, host, event)
        {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn on_block_placed_by(&self, host: &mut dyn ServerHost, event: &mut OnBlockPlacedByEvent<'_>) {
        let Some(player) = event.placer else {
            return;
        };
        let Some(id) = item_id(event.stack) else {
            return;
        };
        if crate::availability::use_denial(host.dimension(), &id).is_some()
            || !network_item(&id).is_some_and(|item| item.matches(host, event.stack))
        {
            return;
        }
        let Some(level) = host.level(host.dimension()) else {
            return;
        };
        let Ok((node, mut data)) = imported(&id, &toml::Table::new()) else {
            return;
        };
        if matches!(node.component, Component::GpsTransmitter { .. })
            || crate::gps_transport::needs_owner(&id)
            || id == experience_collector::XP_COLLECTOR.id()
        {
            data.owner = Some(player.uuid());
        }
        if let Some(cargo) = &mut data.cargo {
            cargo.owner = Some(player.uuid());
            cargo.set_blacklist(!node.filters_items());
            cargo.set_lore(node.filters_items());
        }
        let android = node.component == Component::Android;
        let placed_status = match node.component {
            Component::EnergyRegulator => Some(Status::EnergyConnecting),
            _ if id == geology::GEO_MINER.id() => Some(Status::GeoIdle),
            _ => None,
        };
        let mut replaced_geo = false;
        let placed = host.transaction(|host, _| {
            if android && !crate::android_machine::init(host, level, event.pos, player) {
                return Err("Could not initialize the Programmable Android.".to_owned());
            }
            let mut networks = self.networks.lock().unwrap();
            if placed_status.is_none()
                && let Some(dimension) = level.dimension().id(host)
            {
                replaced_geo = networks.nodes(host, &dimension).is_ok_and(|nodes| {
                    nodes
                        .get(&event.pos)
                        .is_some_and(|node| node.id == geology::GEO_MINER.id())
                });
            }
            networks.register(host, level, event.pos, node, data, Registration::Placement)
        });
        if placed.is_ok() && (placed_status.is_some() || replaced_geo) {
            network_visuals::placement(host, level, event.pos, placed_status);
        }
    }
}

pub(crate) fn restore_drop(
    level: &dyn LevelHost,
    event: &mut BlockDropsEvent<'_>,
    shell: crate::block_drops::Shell,
) {
    if let Some((id, marker)) = plain_network::take_drop(level, event) {
        if id == GPS_TELEPORTER_PYLON.id() {
            if shell != crate::block_drops::Shell::Omit
                && let Some(carrier) = level.state_block(event.state)
            {
                crate::rainbow::placed::drop_colored_block(
                    level, event, GPS_TELEPORTER_PYLON, carrier, shell,
                );
            }
            return;
        }
        if let Some(item) = network_item(&id) {
            let shell = if shell == crate::block_drops::Shell::Existing {
                crate::block_drops::Shell::Create
            } else {
                shell
            };
            shell.restore(level, event, item);
        }
        crate::factory::restore_plain_drops(level, event, &marker);
        return;
    }
    let Some(entity) = event.block_entity else {
        return;
    };
    let Some(data) =
        level.block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)
    else {
        return;
    };
    let Some(id) = saved_id(&data) else {
        return;
    };
    let Some(item) = network_item(&id) else {
        return;
    };
    shell.restore(level, event, item);
    if Component::for_item(&id).is_some_and(has_filter_slots) {
        let pos = [
            f64::from(event.pos.x) + 0.5,
            f64::from(event.pos.y) + 0.5,
            f64::from(event.pos.z) + 0.5,
        ];
        event.drops.extend(
            cargo_filter_items(&data, |name| level.item_key_by_name(name))
                .unwrap_or_default()
                .into_iter()
                .map(|stack| mod_api::ItemDrop::new(stack, pos, [0.0, 0.2, 0.0], 10)),
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Node {
    id: String,
    component: Component,
    channel: u8,
    passes_unfiltered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Network {
    Energy,
    Cargo,
    Independent,
}

fn has_filter_slots(component: Component) -> bool {
    matches!(
        component,
        Component::CargoInput | Component::CargoOutput { advanced: true }
    )
}

impl Node {
    fn filters_items(&self) -> bool {
        has_filter_slots(self.component)
    }

    fn cargo_settings(
        &self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
    ) -> CargoSettings {
        block_data(host, level, pos)
            .and_then(|data| data.cargo)
            .unwrap_or_else(|| CargoSettings::legacy(self.channel, self.passes_unfiltered))
    }

    fn family(&self) -> Network {
        self.component.family()
    }

    fn regulator(&self) -> bool {
        matches!(
            self.component,
            Component::EnergyRegulator | Component::CargoManager
        )
    }

    fn relays(&self) -> bool {
        self.regulator()
            || matches!(
                self.component,
                Component::EnergyConnector | Component::Capacitor(_) | Component::CargoConnector
            )
    }

    fn accepts_block(&self, host: &dyn ServerHost, level: LevelRef, pos: Position) -> bool {
        let Some(actual) = level.block_state(host, pos).map(|state| state.block()) else {
            return false;
        };
        accepts_carrier(self.component, &actual.id(host))
    }
}

fn accepts_carrier(component: Component, actual: &str) -> bool {
    let expected = match component {
        Component::ManualCrucible | Component::ManualComposter => {
            return crate::crucible::carrier(actual);
        }
        Component::GpsDevice(kind) if kind == GPS_TELEPORTER_PYLON => PYLON_CARRIERS,
        Component::GpsDevice(kind) => return actual == kind.material(),
        Component::Android => return actual == crate::android_machine::DEVICE,
        Component::AndroidInterface => return actual == "minecraft:dispenser",
        Component::IgnitionChamber => return actual == crate::items::IGNITION_CHAMBER.material(),
        Component::EnhancedFurnace => return actual == "minecraft:furnace",
        Component::InfusedHopper => return actual == "minecraft:hopper",
        Component::ReactorPort => return actual == reactors::REACTOR_ACCESS_PORT.material(),
        Component::DecorativeGold => return actual == "minecraft:gold_block",
        Component::BlastResistant(kind) => return actual == kind.material(),
        Component::SolarGenerator { .. } => ["minecraft:daylight_detector"; 2],
        Component::ElectricMachine { carrier, .. } | Component::FuelGenerator { carrier, .. } => {
            if carrier == "minecraft:player_head" {
                ["minecraft:player_head", "minecraft:player_wall_head"]
            } else {
                [carrier; 2]
            }
        }
        Component::CargoInput | Component::CargoOutput { .. } => ["minecraft:player_wall_head"; 2],
        _ => ["minecraft:player_head", "minecraft:player_wall_head"],
    };
    expected.contains(&actual)
}

#[derive(Default)]
pub(crate) struct MachineRecipes {
    pub fuels: crate::fuel_generators::TagFuels,
    pub android: crate::android_machine::Recipes,
    pub furnaces: crate::factory::FurnaceRecipes,
}

enum Registration<'a> {
    Placement,
    Paper,
    PaperMachine {
        id: &'a str,
        metadata: &'a toml::Table,
        inventory: Option<Compound>,
    },
}

#[derive(Default)]
pub(crate) struct Networks {
    levels: BTreeMap<String, Arc<Nodes>>,
    menus: BTreeMap<u128, cargo_menu::Session>,
    discoveries: BTreeMap<String, Discovery>,
    cargo_tick: Option<u64>,
    cargo_dispatches: BTreeMap<String, Vec<CargoDispatch>>,
    cold_energy: BTreeMap<String, energy_store::ColdScan>,
    // Different region ticks may share a dimension but not a saved-read budget.
    cold_reactors: BTreeMap<String, BTreeMap<Position, Position>>,
    cargo_relays: BTreeMap<String, SavedNetworkNodes>,
    solar_sources: BTreeMap<String, SavedNetworkNodes>,
    gps_signals: BTreeMap<String, BTreeMap<Position, (u128, u32)>>,
    assembler_phases: BTreeMap<&'static str, assemblers::TickerPhase>,
    pylon_phase: crate::rainbow::placed::Phase,
    machine_recipes: Arc<MachineRecipes>,
}

struct CargoDispatch {
    tick: u64,
    level: LevelRef,
    root: Position,
    manager: BlockEntityRef,
    round: i64,
    plan: cargo_topology::Plan,
}

impl CargoDispatch {
    // A reloaded terminal can reconnect, but the level and the manager
    // that scheduled this transfer must still be the original instances.
    fn is_current(
        &self,
        networks: &Mutex<Networks>,
        host: &mut dyn ServerHost,
        level: LevelRef,
        dimension: &str,
    ) -> bool {
        level == self.level
            && host.block_entity(level, self.root) == Some(self.manager)
            && block_data(host, level, self.root).is_some_and(|data| data.id == "CARGO_MANAGER")
            && networks
                .lock()
                .unwrap()
                .cargo_cursors((dimension, self.root))
                .is_some()
    }
}

pub(crate) fn energy_or_cargo_device(id: &str) -> bool {
    Component::for_item(id).is_some_and(|component| {
        component.family() != Network::Independent
            || matches!(component, Component::ReactorPort | Component::TrashCan)
    })
}

impl Component {
    fn family(self) -> Network {
        match self {
            Component::EnergyRegulator
            | Component::EnergyConnector
            | Component::Capacitor(_)
            | Component::ElectricMachine { .. }
            | Component::GpsTransmitter { .. }
            | Component::FuelGenerator { .. }
            | Component::SolarGenerator { .. } => Network::Energy,
            Component::GeoScanner
            | Component::GpsControlPanel
            | Component::GpsEmergencyTransmitter
            | Component::GpsDevice(_)
            | Component::Android
            | Component::AndroidInterface
            | Component::TrashCan
            | Component::ManualCrucible
            | Component::ManualComposter
            | Component::IgnitionChamber
            | Component::IngredientHead
            | Component::DecorativeHead
            | Component::EnhancedFurnace
            | Component::InfusedHopper
            | Component::DuctTape
            | Component::DecorativeGold
            | Component::BlastResistant(_)
            | Component::ReactorPort => Network::Independent,
            _ => Network::Cargo,
        }
    }
}

impl Networks {
    pub(crate) fn register_machine_recipes(&mut self, host: &dyn mod_api::Host) -> Arc<MachineRecipes> {
        self.machine_recipes = Arc::new(MachineRecipes {
            fuels: crate::fuel_generators::TagFuels::register(host),
            android: crate::android_machine::Recipes::register(host),
            furnaces: crate::factory::FurnaceRecipes::register(host),
        });
        self.machine_recipes.clone()
    }

    pub(crate) fn gps_network(&self, player: u128) -> Vec<(String, Position, i64)> {
        self.gps_signals
            .iter()
            .flat_map(|(dimension, signals)| {
                let nodes = self.levels.get(dimension);
                signals.iter().filter_map(move |(&pos, &(owner, signal))| {
                    if owner != player {
                        return None;
                    }
                    // The paid signal is clamped below Y=0. Look up the actual
                    // model in this dimension's node index, even for cold chunks.
                    let display = if pos[1] < 0 {
                        nodes
                            .and_then(|nodes| nodes.get(&pos))
                            .and_then(|node| geology::transmitter(&node.id))
                            .filter(|spec| spec.strength(pos[1]) == signal)
                            .map_or(i64::from(signal), |spec| spec.display_strength(pos[1]))
                    } else {
                        i64::from(signal)
                    };
                    Some((dimension.clone(), pos, display))
                })
            })
            .collect()
    }

    pub(crate) fn gps_complexity(&self, player: u128) -> u32 {
        self.gps_signals
            .values()
            .flat_map(BTreeMap::values)
            .filter_map(|&(owner, signal)| (owner == player).then_some(signal))
            .fold(0u32, u32::saturating_add)
    }

    fn nodes(&mut self, host: &dyn ServerHost, dimension: &str) -> Result<Arc<Nodes>, String> {
        if let Some(nodes) = self.levels.get(dimension) {
            return Ok(nodes.clone());
        }
        let nodes = Arc::new(load(host, dimension)?);
        self.levels.insert(dimension.to_owned(), nodes.clone());
        Ok(nodes)
    }

    pub(crate) fn clear(&mut self) {
        self.levels.clear();
        self.menus.clear();
        self.discoveries.clear();
        self.cargo_tick = None;
        self.cargo_dispatches.clear();
        self.cold_energy.clear();
        self.cold_reactors.clear();
        self.cargo_relays.clear();
        self.solar_sources.clear();
        self.gps_signals.clear();
        self.assembler_phases.clear();
        self.pylon_phase = crate::rainbow::placed::Phase::default();
        self.machine_recipes = Arc::default();
        plain_network::clear();
        reactors::clear_deferred();
    }

    pub(crate) fn unload_level(&mut self, dimension: &str) {
        self.discoveries.remove(dimension);
        self.cargo_dispatches.remove(dimension);
        self.cold_energy.remove(dimension);
        self.cold_reactors.remove(dimension);
        self.cargo_relays.remove(dimension);
        self.solar_sources.remove(dimension);
        self.gps_signals.remove(dimension);
    }

    fn forget_gps_signal(&mut self, dimension: &str, pos: Position) {
        if let Some(signals) = self.gps_signals.get_mut(dimension) {
            signals.remove(&pos);
        }
    }

    pub(crate) fn begin_tick(&mut self, running_tick: Option<u64>) {
        self.cargo_tick = running_tick;
    }

    fn take_ready_cargo(&mut self, dimension: &str) -> Vec<CargoDispatch> {
        let (Some(tick), Some(pending)) =
            (self.cargo_tick, self.cargo_dispatches.get_mut(dimension))
        else {
            return Vec::new();
        };
        let count = pending.partition_point(|dispatch| dispatch.tick < tick);
        let ready = pending.drain(..count).collect();
        if pending.is_empty() {
            self.cargo_dispatches.remove(dimension);
        }
        ready
    }

    pub(crate) fn invalidate_saved_network_column(&mut self, dimension: &str, column: [i32; 2]) {
        if let Some(pending) = self.cargo_dispatches.get_mut(dimension) {
            for dispatch in pending {
                dispatch.plan.column_loaded(column);
            }
        }
        for nodes in [
            self.cargo_relays.get_mut(dimension),
            self.solar_sources.get_mut(dimension),
        ]
        .into_iter()
        .flatten()
        {
            nodes.forget_column(column);
        }
    }

    fn assembler_due(&mut self, assembler: &assemblers::Assembler, round: i64) -> bool {
        self.assembler_phases
            .entry(assembler.item.id())
            .or_default()
            .due(round)
    }

    fn cargo_cursors(
        &mut self,
        (dimension, root): (&str, Position),
    ) -> Option<&mut BTreeMap<Position, usize>> {
        self.discoveries.get_mut(dimension)?.cargo_cursors(root)
    }

    fn cargo_filter(
        &mut self,
        (dimension, root): (&str, Position),
        pos: Position,
        block: mod_api::BlockEntityRef,
        imported_paper: bool,
        snapshot: impl FnOnce() -> Option<cargo_topology::Filter>,
    ) -> Option<Arc<cargo_topology::Filter>> {
        self.discoveries.get_mut(dimension)?.cargo_filter(
            root,
            pos,
            block,
            imported_paper,
            snapshot,
        )
    }

    fn invalidate_cargo_configuration(
        &mut self,
        dimension: &str,
        pos: Position,
        block: mod_api::BlockEntityRef,
    ) {
        if let Some(discovery) = self.discoveries.get_mut(dimension) {
            discovery.invalidate_cargo_configuration(pos, block);
        }
    }

    pub(crate) fn registered_at(
        &mut self,
        host: &dyn ServerHost,
        dimension: &str,
        pos: Position,
    ) -> Result<bool, String> {
        Ok(self.nodes(host, dimension)?.contains_key(&pos))
    }

    pub(crate) fn installed_menu(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        expected_id: Option<&str>,
    ) -> Result<(String, Component), String> {
        let error =
            "An inventory-only Paper archive requires a matching, registered Slimefun block.";
        if !level.in_place(host) {
            return Err(error.into());
        }
        let dimension = level
            .dimension()
            .id(host)
            .ok_or("Unknown Horizon dimension.")?;
        let nodes = self.nodes(host, &dimension)?;
        let node = nodes
            .get(&pos)
            .filter(|node| {
                expected_id.is_none_or(|id| node.id == id) && node.accepts_block(host, level, pos)
            })
            .ok_or(error)?;
        if block_data(host, level, pos).is_none_or(|data| data.id != node.id) {
            return Err(error.into());
        }
        Ok((node.id.clone(), node.component))
    }

    #[cfg(test)]
    pub(crate) fn bind_fixture_node(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        id: &str,
        metadata: &toml::Table,
        marked: bool,
    ) {
        let (node, mut data) = imported(id, metadata).unwrap();
        let dimension = match level.dimension() {
            mod_api::DimensionKey::OVERWORLD => "minecraft:overworld".to_owned(),
            dimension => dimension.id(host).unwrap(),
        };
        if marked {
            if energy_store::tracked(node.component, &node.id) {
                energy_store::create(host, &energy_store::key(&dimension, pos), &mut data).unwrap();
            }
            write_data(host, level, pos, data).unwrap();
        }
        Arc::make_mut(self.levels.entry(dimension).or_default()).insert(pos, node);
    }

    pub(crate) fn restore_machine(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        id: &str,
        metadata: &toml::Table,
        inventory: Option<Compound>,
    ) -> Result<(), String> {
        let (node, data) = paper_node(id, metadata)?;
        self.register(
            host,
            level,
            pos,
            node,
            data,
            Registration::PaperMachine {
                id,
                metadata,
                inventory,
            },
        )
    }

    pub(crate) fn restore(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        id: &str,
        metadata: &toml::Table,
        row: &toml::Table,
    ) -> Result<String, String> {
        let (node, mut data) = paper_node(id, metadata)?;
        let saved_menu = if row.contains_key("paper_inventory")
            && (data.cargo.is_some()
                || matches!(node.component, Component::Android | Component::TrashCan))
        {
            crate::storage::validate_block_inventory_preset(row, id)?;
            let items = crate::storage::decode_menu_slots(host, row, id)?;
            if !level.in_place(host) {
                return Err(
                    "Load the matching Paper network block in the active dimension.".into(),
                );
            }
            let Some(receipt) =
                prepare_network_receipt(host, pos, row, id, node.component, &items)?
            else {
                return Ok(format!(
                    "The Paper inventory for {id} was already restored."
                ));
            };
            Some((receipt, items))
        } else {
            None
        };
        if crate::auto_crafter::is_machine(id) {
            host.transaction(|host, _| {
                crate::auto_crafter::restore_paper(host, level, pos, id, row)?;
                self.register(host, level, pos, node, data, Registration::Paper)
            })?;
        } else if saved_menu.is_some() || node.component == Component::Android {
            host.transaction(|host, _| {
                let items = if let Some((receipt, items)) = saved_menu {
                    receipt.save(host)?;
                    Some(items)
                } else {
                    None
                };
                match (node.component, items) {
                    (Component::Android, items) => {
                        if !node.accepts_block(host, level, pos) {
                            return Err("Load the original Paper Android head first.".to_owned());
                        }
                        crate::android_machine::restore_paper(host, pos, metadata, items)?;
                    }
                    (Component::TrashCan, Some(items)) => trash::restore_items(host, pos, items)?,
                    (_, Some(items)) => {
                        let cargo = data.cargo.as_mut().ok_or("The cargo menu has no saved settings.")?;
                        cargo.filters = paper_cargo_filters(host, node.component, items)?;
                        cargo.imported_paper = true;
                    }
                    _ => {}
                }
                self.register(host, level, pos, node, data, Registration::Paper)
            })?;
        } else {
            self.register(host, level, pos, node, data, Registration::Paper)?;
        }
        Ok(format!("Restored the Slimefun network node {id}."))
    }

    fn register(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        node: Node,
        data: BlockData,
        registration: Registration<'_>,
    ) -> Result<(), String> {
        let import = !matches!(registration, Registration::Placement);
        if !level.in_place(host) || !node.accepts_block(host, level, pos) {
            return Err("Load the matching Paper network block in the active dimension.".into());
        }
        let component = node.component;
        let network_part = node.family() != Network::Independent;
        if is_plain_node(component) {
            plain_network::prepare_placement(host, level, pos)
                .map_err(|_| "The block's previous machine state could not be cleared.")?;
        }
        let dimension = level
            .dimension()
            .id(host)
            .ok_or("Unknown Horizon dimension.")?;
        let old = read_registration_marker(host, pos, component)?;
        if old.as_ref().is_some_and(|old| old.id != data.id) {
            return Err("A different Slimefun network node is registered there.".into());
        }
        let fresh_energy = old.is_none() && energy_store::tracked(component, &node.id);
        let fresh_regulator = node.regulator() && old.is_none();
        let fresh_cargo_node = old.is_none() && matches!(component, Component::CargoInput | Component::CargoOutput { .. });
        let current = self.nodes(host, &dimension)?;
        let saved_node = current.get(&pos);
        let node = saved_node
            .filter(|saved| old.is_some() && saved.id == node.id)
            .cloned()
            .unwrap_or(node);
        let marker = merge_import(old, data, &node, import)?;
        let next = (saved_node != Some(&node)).then(|| {
            let mut next = (*current).clone();
            next.insert(pos, node);
            next
        });
        host.transaction(|host, _| {
            if let Some(mut marker) = marker {
                if fresh_energy {
                    energy_store::create(host, &energy_store::key(&dimension, pos), &mut marker)
                        .map_err(|_| "The world could not initialize this energy node.")?;
                } else if energy_store::tracked(component, &marker.id) {
                    energy_store::reconcile(host, &energy_store::key(&dimension, pos), &mut marker)
                        .map_err(|_| "The existing energy balance could not be read.")?;
                }
                if let Component::Capacitor(capacity) = component {
                    set_capacitor_profile(host, level, pos, marker.charge, capacity);
                }
                if fresh_energy {
                    write_marker(host, pos, marker)
                } else {
                    write_data(host, level, pos, marker)
                }
                .map_err(|_| "The block entity could not store its Slimefun network marker.")?;
            }
            // World files and the in-memory network are outside the attachment
            // transaction. Finish every fallible menu write before publishing either.
            if let Registration::PaperMachine {
                id,
                metadata,
                inventory,
            } = registration
            {
                crate::factory::restore_paper_assembler_controls(host, level, pos, id, metadata)?;
                if let Some(inventory) = inventory {
                    crate::factory::restore_paper_inventory(host, level, pos, id, inventory)?;
                }
            }
            if let Some(next) = &next {
                save(host, &dimension, next)?;
            }
            Ok::<_, String>(())
        })?;
        if fresh_energy {
            // A new installation at the same position may belong to a different player.
            self.forget_gps_signal(&dimension, pos);
            energy_store::placed(&energy_store::key(&dimension, pos));
            if let Some(scan) = self.cold_energy.get_mut(&dimension) {
                scan.forget(pos);
            }
        }
        let saved_nodes = if network_saved_nodes::cargo_member(component) {
            self.cargo_relays.get_mut(&dimension)
        } else if generates_at_night(component) {
            self.solar_sources.get_mut(&dimension)
        } else {
            None
        };
        if let Some(saved_nodes) = saved_nodes {
            saved_nodes.forget(pos);
        }
        if fresh_cargo_node && let Some(pending) = self.cargo_dispatches.get_mut(&dimension) {
            for dispatch in pending {
                dispatch.plan.retire(pos);
            }
        }
        if let Some(discovery) = self.discoveries.get_mut(&dimension) {
            if fresh_cargo_node {
                // A replacement can retain its predecessor's classification until the next scan.
                discovery.forget_cargo_target(pos);
            }
            if fresh_regulator {
                discovery.retire_regulator(pos);
            }
            if next.is_some() && network_part {
                discovery.placed(pos);
            }
        }
        if let Some(next) = next {
            self.levels.insert(dimension, Arc::new(next));
        }
        Ok(())
    }
}

/// Paper saves some buttons in the same list as real items. Only the exact
/// controls recognized by the corresponding importer can be left out.
pub(crate) fn prepare_network_receipt(
    host: &mut dyn ServerHost,
    pos: Position,
    row: &toml::Table,
    id: &str,
    component: Component,
    items: &BTreeMap<u32, ItemStack>,
) -> Result<Option<crate::storage::PreparedMenuReceipt>, String> {
    let controls: Vec<_> = items
        .iter()
        .filter_map(|(&slot, stack)| {
            paper_menu_button(host, id, component, slot, stack).then_some(slot)
        })
        .collect();
    crate::storage::prepare_receipt(host, pos, row, id, &controls)
}

pub(crate) fn paper_menu_button(
    host: &dyn ServerHost,
    id: &str,
    component: Component,
    slot: u32,
    stack: &ItemStack,
) -> bool {
    match component {
        Component::Android => crate::android_machine::is_paper_control(host, slot, stack),
        Component::CargoInput | Component::CargoOutput { .. } => {
            cargo_menu::paper_control(host, component, slot, stack)
        }
        _ => crate::factory::ElectricMachine::for_item(id)
            .is_some_and(|machine| machine.paper_control(host, slot, stack)),
    }
}

fn paper_cargo_filters(
    host: &dyn ServerHost,
    component: Component,
    items: BTreeMap<u32, ItemStack>,
) -> Result<BTreeMap<usize, Compound>, String> {
    let filtered = matches!(
        component,
        Component::CargoInput | Component::CargoOutput { advanced: true }
    );
    let mut filters = BTreeMap::new();
    for (slot, item) in items {
        if filtered && FILTER_SLOTS.contains(&(slot as usize)) {
            let saved = item
                .to_nbt(host)
                .ok_or("Paper cargo filter item has no item registry id.")?;
            filters.insert(slot as usize, saved);
        } else if !cargo_menu::paper_control(host, component, slot, &item) {
            return Err(format!("Unexpected Paper cargo inventory slot {slot}."));
        }
    }
    Ok(filters)
}

pub(crate) fn restore_installed_menu(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    component: Component,
    items: BTreeMap<u32, ItemStack>,
) -> Result<(), String> {
    match component {
        Component::ElectricMachine { .. }
        | Component::FuelGenerator { .. }
        | Component::ReactorPort => {
            let prepared = crate::factory::prepare_paper_inventory(host, level, pos, id, items)?;
            crate::factory::restore_paper_inventory(host, level, pos, id, prepared)
        }
        Component::Android => {
            crate::android_machine::restore_installed_inventory(host, level, pos, items)
        }
        Component::TrashCan => trash::restore_items(host, pos, items),
        Component::CargoInput | Component::CargoOutput { .. } => {
            let filters = paper_cargo_filters(host, component, items)?;
            let mut data =
                block_data(host, level, pos).ok_or("Could not read the existing cargo node.")?;
            let cargo = data
                .cargo
                .as_mut()
                .ok_or("The existing cargo node has no saved settings.")?;
            if cargo.import_filters(filters)? {
                write_data(host, level, pos, data)
                    .map_err(|_| "Could not save the Paper cargo filters.")?;
            }
            Ok(())
        }
        _ => Err("This inventory-only Paper menu preset is unsupported.".into()),
    }
}

fn read_registration_marker(
    host: &mut dyn ServerHost,
    pos: Position,
    component: Component,
) -> Result<Option<BlockData>, &'static str> {
    if is_plain_node(component) {
        plain_network::read_persisted_checked(host, pos)
    } else {
        NETWORK_STATE.get_existing(host, Holder::BlockEntity(pos))
    }
    .map_err(|_| "The existing Slimefun network marker could not be read.")
}

fn merge_import(
    old: Option<BlockData>,
    paper: BlockData,
    node: &Node,
    import: bool,
) -> Result<Option<BlockData>, &'static str> {
    let Some(mut old) = old else {
        return Ok(Some(paper));
    };
    if !import {
        return Ok(None);
    }
    let restore_owner = old.owner.is_none() && paper.owner.is_some();
    if restore_owner {
        old.owner = paper.owner;
        if old.elevator_floor.is_none() {
            old.elevator_floor = paper.elevator_floor;
        }
    }
    let restore_cargo = if let Some(paper) = paper.cargo {
        old.cargo
            .get_or_insert_with(|| CargoSettings::legacy(node.channel, node.passes_unfiltered))
            .merge_paper(paper)?
    } else {
        false
    };
    Ok((restore_owner || restore_cargo).then_some(old))
}

fn paper_node(id: &str, metadata: &toml::Table) -> Result<(Node, BlockData), &'static str> {
    let (node, data) = imported(id, metadata)?;
    if (matches!(node.component, Component::GpsTransmitter { .. })
        || crate::gps_transport::needs_owner(id))
        && data.owner.is_none()
    {
        return Err("The Paper GPS device is missing a valid owner UUID.");
    }
    Ok((node, data))
}

fn imported(id: &str, metadata: &toml::Table) -> Result<(Node, BlockData), &'static str> {
    let component =
        Component::for_item(id).ok_or("This Paper network component is not supported.")?;
    let field = |key| metadata.get(key).and_then(toml::Value::as_str);
    let node = Node {
        id: id.to_owned(),
        component,
        channel: 0,
        passes_unfiltered: true,
    };
    let mut data = BlockData {
        id: id.to_owned(),
        ..BlockData::default()
    };
    match component {
        Component::Capacitor(capacity)
        | Component::ElectricMachine { capacity, .. }
        | Component::GpsTransmitter { capacity }
        | Component::FuelGenerator { capacity, .. } => {
            data.charge = field("energy-charge")
                .unwrap_or("0")
                .parse::<u32>()
                .ok()
                .filter(|charge| *charge <= capacity)
                .ok_or("Stored buffer charge is invalid.")?;
            if reactors::reactor(id).is_some() {
                data.reactor_production = match field("reactor-mode") {
                    Some("PRODUCTION") => true,
                    None | Some("GENERATOR") => false,
                    _ => return Err("Invalid Paper reactor mode."),
                };
            }
            if id == experience_collector::XP_COLLECTOR.id() {
                data.stored_experience = field("stored-exp")
                    .unwrap_or("0")
                    .parse()
                    .map_err(|_| "Invalid Paper stored experience.")?;
                // Legacy archives may omit the placer. Paper records this UUID
                // as metadata and does not use it to control the collector.
                data.owner = field("owner").and_then(parse_uuid);
            }
        }
        Component::CargoInput | Component::CargoOutput { .. } => {
            data.cargo = Some(CargoSettings::from_paper(metadata, node.filters_items())?);
        }
        Component::CargoManager => {
            data.cargo_visualizer_disabled = field("visualizer").is_some();
        }
        _ => {}
    }
    if matches!(component, Component::GpsTransmitter { .. })
        || crate::gps_transport::needs_owner(id)
    {
        data.owner = field("owner")
            .map(|owner| parse_uuid(owner).ok_or("Invalid Paper GPS device owner UUID."))
            .transpose()?;
    }
    if id == crate::elevator::ELEVATOR_PLATE.id() {
        data.elevator_floor = Some(match metadata.get("floor") {
            None => crate::elevator::DEFAULT_FLOOR.to_owned(),
            Some(toml::Value::String(floor)) => floor.clone(),
            Some(_) => return Err("Invalid Paper elevator floor name."),
        });
    }
    Ok((node, data))
}

fn file(dimension: &str) -> ConfigPath {
    ConfigPath::new(&format!("network/{}.toml", encoded_dimension(dimension)))
        .expect("hexadecimal dimension name is a valid path")
}

fn load(host: &dyn ServerHost, dimension: &str) -> Result<Nodes, String> {
    let data = match host.world_data_files().read(&file(dimension)) {
        Ok(bytes) => bytes,
        Err(ConfigFileError::NotFound) => return Ok(Nodes::new()),
        Err(error) => {
            return Err(format!(
                "Slimefun could not read its network registrations: {error}"
            ));
        }
    };
    let table = std::str::from_utf8(&data)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .filter(|table| table.get("format").and_then(toml::Value::as_integer) == Some(1))
        .ok_or("Invalid Slimefun network registrations.")?;
    let records = table
        .get("nodes")
        .and_then(toml::Value::as_array)
        .ok_or("Invalid Slimefun network node list.")?;
    let mut nodes = Nodes::new();
    for value in records {
        let row = value.as_table().ok_or("Invalid Slimefun network node.")?;
        let pos = coordinates(row).ok_or("Invalid Slimefun network node position.")?;
        let id = row
            .get("id")
            .and_then(toml::Value::as_str)
            .ok_or("Missing Slimefun network ID.")?;
        let component = Component::for_item(id).ok_or("Unknown Slimefun network component.")?;
        let channel = row
            .get("channel")
            .and_then(toml::Value::as_integer)
            .filter(|channel| (0..=16).contains(channel))
            .ok_or("Invalid Slimefun network channel.")? as u8;
        let passes_unfiltered = row
            .get("passes_unfiltered")
            .and_then(toml::Value::as_bool)
            .ok_or("Invalid Slimefun cargo filter state.")?;
        if nodes
            .insert(
                pos,
                Node {
                    id: id.to_owned(),
                    component,
                    channel,
                    passes_unfiltered,
                },
            )
            .is_some()
        {
            return Err("Duplicate position in Slimefun network registrations.".into());
        }
    }
    Ok(nodes)
}

fn save(host: &dyn ServerHost, dimension: &str, nodes: &Nodes) -> Result<(), String> {
    let mut text = String::from("format = 1\n");
    for (pos, node) in nodes {
        let _ = writeln!(
            text,
            "\n[[nodes]]\nposition = {pos:?}\nid = {:?}\nchannel = {}\npasses_unfiltered = {}",
            node.id, node.channel, node.passes_unfiltered
        );
    }
    host.world_data_files()
        .write(&file(dimension), text.as_bytes())
        .map_err(|error| format!("Slimefun could not save its network registrations: {error}"))
}

pub(crate) fn protect_fluid_flow(
    level: &dyn LevelHost,
    kind: &str,
    dimension: &mod_api::LevelDimension,
    pos: Position,
) -> bool {
    if kind != "fluid" {
        return false;
    }
    let Some(state) = level.block_state(pos) else {
        return false;
    };
    let Some(material) = level.state_block(state) else {
        return false;
    };
    // Paper's Slimefun tag includes both player heads and Minecraft's saplings.
    let sensitive = match material {
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air" => false,
        "minecraft:player_head" | "minecraft:player_wall_head" => true,
        _ => level.block_in_tag(state.block(), "minecraft:saplings") == Some(true),
    };
    sensitive && protected_block(level, dimension, pos)
}

pub(crate) fn has_slimefun_block(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> bool {
    has_block_marker(host, level, pos)
        || host.block_entity(level, pos).is_some_and(|entity| {
            crate::food_machines::live_marker(host, entity)
                || crate::spawner_repair::live_marker(host, entity)
        })
}

pub(crate) fn protect_piston(level: &dyn LevelHost, event: &mod_api::PistonPreEvent<'_>) -> bool {
    let point = |pos: mod_api::BlockPos| [pos.x, pos.y, pos.z];
    let piston = point(event.piston);
    let protected = |pos| protected_block(level, &event.dimension, pos);
    let step = |pos: Position| std::array::from_fn(|i| pos[i].saturating_add(event.direction[i]));
    protected(piston)
        || event
            .push
            .iter()
            .copied()
            .map(point)
            .any(|pos| protected(pos) || protected(step(pos)))
        || event.destroy.iter().copied().map(point).any(protected)
}

fn protected_block(
    level: &dyn LevelHost,
    dimension: &mod_api::LevelDimension,
    pos: Position,
) -> bool {
    if crate::rainbow::placed::protected(level, dimension, pos) {
        return true;
    }
    let Some(material) = level
        .block_state(pos)
        .and_then(|state| level.state_block(state))
    else {
        return false;
    };
    let id = if is_plain_carrier(material) {
        plain_network::saved_at(level, dimension, pos)
    } else if let Some(entity) = level.block_entity_at(pos) {
        if material == "minecraft:chest" && crate::output_chest::marked(level, entity)
            || matches!(
                material,
                "minecraft:player_head" | "minecraft:player_wall_head"
            ) && crate::food_machines::marked(level, entity)
        {
            return true;
        }
        level
            .block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)
            .as_ref()
            .and_then(saved_id)
    } else {
        None
    };
    id.and_then(|id| Component::for_item(&id))
        .is_some_and(|component| accepts_carrier(component, material))
}

pub(crate) fn observe_gps_change(
    networks: &Mutex<Networks>,
    level: &dyn LevelHost,
    event: &mod_api::BlockChangedEvent,
) {
    let old = level.state_block(event.old);
    if old == level.state_block(event.new)
        || !matches!(
            old,
            Some("minecraft:player_head" | "minecraft:player_wall_head")
        )
    {
        return;
    }
    let dimension = plain_network::dimension(&event.dimension);
    networks
        .lock()
        .unwrap()
        .forget_gps_signal(dimension, [event.pos.x, event.pos.y, event.pos.z]);
}

pub(crate) fn observe_saved_network_change(
    networks: &Mutex<Networks>,
    level: &dyn LevelHost,
    event: &mod_api::BlockChangedEvent,
) {
    let old_block = level.state_block(event.old);
    let detector = match old_block {
        Some("minecraft:player_head" | "minecraft:player_wall_head") => false,
        Some("minecraft:daylight_detector") => true,
        _ => return,
    };
    let dimension = dimension_name(&event.dimension);
    let mut networks = networks.lock().unwrap();
    if !detector && let Some(cursors) = networks.cold_reactors.get_mut(dimension) {
        cursors.remove(&[event.pos.x, event.pos.y, event.pos.z]);
    }
    let saved_nodes = if detector {
        networks.solar_sources.get_mut(dimension)
    } else {
        networks.cargo_relays.get_mut(dimension)
    };
    if let Some(saved_nodes) = saved_nodes {
        saved_nodes.forget([event.pos.x, event.pos.y, event.pos.z]);
    }
}

pub(crate) fn android_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<crate::android_program::Mode> {
    let data = block_data(host, level, pos)?;
    let mode = crate::android_program::mode(&data.id)?;
    (level.block(host, pos)?.id(host) == crate::android_machine::DEVICE).then_some(mode)
}

pub(crate) fn android_interface_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> bool {
    level
        .block(host, pos)
        .is_some_and(|block| block.id(host) == "minecraft:dispenser")
        && block_data(host, level, pos).is_some_and(|data| data.id == id)
}

pub(crate) fn plain_machine_id(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<String> {
    plain_network::read(host, level, pos).map(|marker| marker.id)
}

pub(crate) fn saved_machine_id(
    host: &dyn mod_api::Host,
    level: LevelRef,
    pos: Position,
) -> Option<String> {
    host.block_entity(level, pos)
        .and_then(|entity| {
            host.block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)
        })
        .as_ref()
        .and_then(saved_id)
}

pub(crate) fn saved_android_interface(
    host: &dyn mod_api::Host,
    level: LevelRef,
    pos: Position,
) -> bool {
    matches!(
        saved_machine_id(host, level, pos).as_deref(),
        Some("ANDROID_INTERFACE_ITEMS" | "ANDROID_INTERFACE_FUEL")
    )
}

pub(crate) fn plate_marker(
    level: &dyn LevelHost,
    dimension: &mod_api::LevelDimension,
    pos: Position,
) -> Option<String> {
    plain_network::saved_at(level, dimension, pos)
}

fn elevator_data(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> Option<BlockData> {
    let plate = crate::elevator::ELEVATOR_PLATE;
    if level.block(host, pos)?.id(host) != plate.material() {
        return None;
    }
    let data = block_data(host, level, pos)?;
    (data.id == plate.id()).then_some(data)
}

pub(crate) fn elevator_floor(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<(u128, String)> {
    let data = elevator_data(host, level, pos)?;
    Some((
        data.owner?,
        data.elevator_floor
            .unwrap_or_else(|| crate::elevator::DEFAULT_FLOOR.to_owned()),
    ))
}

pub(crate) fn rename_elevator(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    owner: u128,
    name: &str,
) -> bool {
    let Some(mut data) = elevator_data(host, level, pos) else {
        return false;
    };
    data.rename_floor(owner, name) && write_data(host, level, pos, data).is_ok()
}

pub(crate) fn gps_device_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<(crate::items::Kind, Option<u128>)> {
    let data = block_data(host, level, pos)?;
    let kind = crate::gps_transport::fixed(&data.id)?;
    let carrier = level.block(host, pos)?.id(host);
    accepts_carrier(Component::GpsDevice(kind), &carrier).then_some((kind, data.owner))
}

pub(crate) fn gps_panel_at(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> bool {
    block_data(host, level, pos).is_some_and(|data| data.id == "GPS_CONTROL_PANEL")
        && level
            .block(host, pos)
            .is_some_and(|block| accepts_carrier(Component::GpsControlPanel, &block.id(host)))
}

pub(crate) fn open_scanner(
    guide: &Guide,
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    player: mod_api::PlayerRef,
    level: LevelRef,
    pos: Position,
    portable: bool,
    rolls: &Rolls,
) -> bool {
    let entity = if portable {
        None
    } else {
        if !block_data(host, level, pos).is_some_and(|data| data.id == "GPS_GEO_SCANNER") {
            return false;
        }
        let Some(entity) = host.block_entity(level, pos) else {
            return false;
        };
        Some(entity)
    };
    if geology::can_scan(host, player)
        && (portable || !guide.refuses_device_interaction(host, player, pos, "GPS_GEO_SCANNER"))
    {
        let complexity = networks.lock().unwrap().gps_complexity(player.uuid());
        geology::open_scanner(guide, host, player, level, pos, entity, complexity, rolls);
    }
    true
}

pub(crate) use network_visuals::compact as compact_energy;

pub(crate) fn energy_buffer(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<(u32, u32)> {
    let state = block_data(host, level, pos)?;
    let capacity = match Component::for_item(&state.id)? {
        Component::Capacitor(capacity)
        | Component::ElectricMachine { capacity, .. }
        | Component::GpsTransmitter { capacity }
        | Component::FuelGenerator { capacity, .. } => capacity,
        _ => return None,
    };
    (capacity > 0).then_some((state.charge.min(capacity), capacity))
}

pub(crate) fn debug_energy(id: &str) -> Option<(&'static str, u32)> {
    Some(match Component::for_item(id)? {
        Component::EnergyConnector => ("CONNECTOR", 0),
        Component::Capacitor(capacity) => ("CAPACITOR", capacity),
        Component::FuelGenerator { capacity, .. } => ("GENERATOR", capacity),
        Component::SolarGenerator { .. } => ("GENERATOR", 0),
        Component::ElectricMachine { capacity, .. } | Component::GpsTransmitter { capacity } => ("CONSUMER", capacity),
        _ => return None,
    })
}

pub(crate) fn charge(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> Option<u32> {
    block_data(host, level, pos).map(|data| data.charge)
}

pub(crate) fn factory_identity(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<String> {
    let data = block_data(host, level, pos)?;
    matches!(
        Component::for_item(&data.id),
        Some(
            Component::ElectricMachine { .. }
                | Component::FuelGenerator { .. }
                | Component::ReactorPort
        )
    )
    .then_some(data.id)
}

// Paper looks for an optional port three blocks above the core. Only a
// verified in-bounds core can have a port known to be above the build limit.
fn reactor_port_in_bounds(
    port: Position,
    in_bounds: impl Fn(Position) -> Option<bool>,
) -> Option<bool> {
    let [x, y, z] = port;
    if !in_bounds([x, y.checked_sub(3)?, z])? {
        return None;
    }
    in_bounds(port)
}

fn read_saved_port(
    host: &dyn mod_api::Host,
    level: LevelRef,
    pos: Position,
) -> Result<Option<SavedBlock>, mod_api::SavedBlockReadError> {
    level.saved_block_at(
        host,
        pos,
        SavedBlockAttachment::ChunkEntry(plain_network::key(pos)),
        plain_network::NODES.namespace,
        plain_network::NODES.name,
    )
}

pub(crate) fn can_read_reactor_port(
    host: &dyn mod_api::Host,
    level: LevelRef,
    [x, y, z]: Position,
) -> bool {
    y.checked_add(3)
        .is_some_and(|y| read_saved_port(host, level, [x, y, z]).is_ok())
}

/// Only a verified absence means no port. In particular, a busy column
/// can be retried before the next round spends the saved-read budget.
pub(crate) fn saved_reactor_port(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Result<Option<InventoryTransferEndpoint>, mod_api::SavedBlockReadError> {
    use mod_api::SavedBlockReadError::{InvalidPosition, ReadFailed};
    if !reactor_port_in_bounds(pos, |at| level.in_world_bounds(host, at)).ok_or(InvalidPosition)? {
        return Ok(None);
    }
    let saved = read_saved_port(host, level, pos)?.ok_or(ReadFailed)?;
    let key = energy_store::level_key(host, level, pos).map_err(|_| ReadFailed)?;
    if !energy_store::witness_saved_port(host, &key, &saved).map_err(|_| ReadFailed)? {
        return Ok(None);
    }
    saved_inventory_endpoint(
        pos,
        saved,
        InventoryMarkerHolder::ChunkEntry,
        plain_network::NODES.name,
    )
    .map(Some)
    .ok_or(ReadFailed)
}

pub(crate) fn saved_reactor_endpoint(
    host: &dyn mod_api::Host,
    level: LevelRef,
    pos: Position,
    id: &str,
    generation: i64,
) -> Result<Option<InventoryTransferEndpoint>, mod_api::SavedBlockReadError> {
    let saved = level.saved_block_at(
        host,
        pos,
        SavedBlockAttachment::BlockEntity,
        NETWORK_STATE.namespace,
        NETWORK_STATE.name,
    )?;
    Ok(saved.and_then(|saved| reactor_inventory_endpoint(pos, saved, id, generation)))
}

pub(crate) fn reactor_replacement_endpoint(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    generation: i64,
) -> Option<InventoryTransferEndpoint> {
    if !level.is_loaded(host, pos) {
        return saved_reactor_endpoint(host, level, pos, id, generation)
            .ok()
            .flatten();
    }
    if reactor_authority(host, level, pos, id)?.0 != generation {
        return None;
    }
    let entity = host.block_entity(level, pos)?;
    let saved = SavedBlock {
        block: level.block(host, pos)?.id(host),
        attachment: host.block_entity_saved_attachment(
            entity,
            NETWORK_STATE.namespace,
            NETWORK_STATE.name,
        ),
    };
    reactor_inventory_endpoint(pos, saved, id, generation)
}

fn reactor_inventory_endpoint(
    pos: Position,
    saved: SavedBlock,
    id: &str,
    generation: i64,
) -> Option<InventoryTransferEndpoint> {
    let marker = saved.attachment.as_ref()?;
    if saved_id(marker).as_deref() != Some(id)
        || energy_store::counter(marker, "energy_generation").ok()? != generation
        || !accepts_carrier(Component::for_item(id)?, &saved.block)
    {
        return None;
    }
    saved_inventory_endpoint(
        pos,
        saved,
        InventoryMarkerHolder::BlockEntity,
        NETWORK_STATE.name,
    )
}

fn saved_inventory_endpoint(
    position: Position,
    saved: SavedBlock,
    holder: InventoryMarkerHolder,
    attachment_name: &str,
) -> Option<InventoryTransferEndpoint> {
    Some(InventoryTransferEndpoint {
        position,
        carrier: Identifier::parse(&saved.block).ok()?,
        marker: Identifier::from_parts(NETWORK_STATE.namespace, attachment_name).ok()?,
        holder,
        expected: saved.attachment?,
    })
}

/// The 26.4 presence query has no mutable server host. Never create a marker
/// or migrate energy inventory while deciding whether a handler is offered.
fn resident_marker(level: &dyn LevelHost, entity: BlockEntityRef) -> Option<BlockData> {
    let saved = level.block_entity_saved_attachment(
        entity, NETWORK_STATE.namespace, NETWORK_STATE.name,
    )?;
    (NETWORK_STATE.codec.as_ref()?.decode)(&saved).ok()
}

pub(crate) fn saved_factory_identity(
    level: &dyn LevelHost,
    dimension: &str,
    pos: Position,
    material: &str,
) -> Option<String> {
    if is_plain_carrier(material) {
        return plain_network::saved_at_in_dimension(level, dimension, pos);
    }
    level
        .block_entity_saved_attachment(
            level.block_entity_at(pos)?,
            NETWORK_STATE.namespace,
            NETWORK_STATE.name,
        )
        .as_ref()
        .and_then(saved_id)
}

pub(crate) fn manual_crucible_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> bool {
    level
        .block(host, pos)
        .is_some_and(|block| crate::crucible::carrier(&block.id(host)))
        && block_data(host, level, pos).is_some_and(|data| data.id == "CRUCIBLE")
}

pub(crate) fn manual_composter_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<mod_api::BlockState> {
    let state = level.block_state(host, pos)?;
    if !accepts_carrier(Component::ManualComposter, &state.block().id(host)) {
        return None;
    }
    (block_data(host, level, pos)?.id == crate::composter::COMPOSTER.id()).then_some(state)
}

pub(crate) fn blast_resistant_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    direct_wither: bool,
) -> bool {
    let Some(material) = level.block(host, pos).map(|block| block.id(host)) else {
        return false;
    };
    let device_head = !direct_wither
        && matches!(
            material.as_str(),
            "minecraft:player_head" | "minecraft:player_wall_head"
        );
    if !matches!(
        material.as_str(),
        "minecraft:obsidian"
            | "minecraft:purple_stained_glass"
            | "minecraft:light_gray_stained_glass"
    ) && (direct_wither || material != assemblers::IRON_GOLEM_ASSEMBLER.material())
        && !device_head
    {
        return false;
    }
    let data = if device_head {
        block_data(host, level, pos)
    } else {
        plain_network::read(host, level, pos)
    };
    blast_resistant_marker(data, &material, direct_wither)
}

fn blast_resistant_marker(data: Option<BlockData>, material: &str, direct_wither: bool) -> bool {
    let Some(data) = data else {
        return false;
    };
    let Some(component) = Component::for_item(&data.id) else {
        return false;
    };
    // Paper's explosion flag leaves the Wither's direct block change to the game.
    if !direct_wither {
        if matches!(component, Component::Android | Component::GpsTransmitter { .. }) {
            return accepts_carrier(component, material);
        }
        if assemblers::by_id(&data.id).is_some_and(|kind| kind.item.material() == material) {
            return true;
        }
    }
    let Component::BlastResistant(kind) = component else {
        return false;
    };
    material == kind.material()
        && (!direct_wither || kind != crate::network_recipes::HARDENED_GLASS)
}

pub(crate) fn ignition_chamber_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> bool {
    let chamber = crate::items::IGNITION_CHAMBER;
    level
        .block(host, pos)
        .is_some_and(|block| block.id(host) == chamber.material())
        && block_data(host, level, pos).is_some_and(|data| data.id == chamber.id())
}

pub(crate) fn has_network_attachment(
    host: &mut dyn ServerHost,
    pos: Position,
) -> Result<bool, &'static str> {
    NETWORK_STATE
        .has(host, Holder::BlockEntity(pos))
        .map_err(|_| "Could not check the saved network marker.")
}

pub(crate) fn has_block_marker(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> bool {
    crate::rainbow::placed::marked(host, level, pos)
        || block_data(host, level, pos).is_some()
        || host.block_entity(level, pos).is_some_and(|entity| {
            host.block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)
                .is_some()
                || crate::block_placer::marked(host, entity)
                || crate::output_chest::live_marker(host, entity)
                || crate::ancient_altar::marked(host, entity)
        })
        || crate::hologram_projector::marked(host, level, pos)
}

pub(crate) fn placed_id(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<String> {
    block_data(host, level, pos).map(|data| data.id)
}

pub(crate) fn placed_kind(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    carrier: &str,
) -> Option<Kind> {
    let id = placed_id(host, level, pos)?;
    accepts_carrier(Component::for_item(&id)?, carrier).then_some(())?;
    network_item(&id)
}

fn block_data(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> Option<BlockData> {
    read_data(host, level, pos, false)
}

fn read_data(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    sync: bool,
) -> Option<BlockData> {
    if !level.in_place(host) {
        return None;
    }
    let mut data = raw_block_data(host, level, pos)?;
    if let Some(component) =
        Component::for_item(&data.id).filter(|&kind| energy_store::tracked(kind, &data.id))
    {
        let charge = data.charge;
        let name = energy_store::level_key(host, level, pos).ok()?;
        if sync && data.energy_generation == 0 && energy_store::has_authoritative_menu(&data.id) {
            host.transaction(|host, _| {
                let inventory = crate::factory::take_legacy_fuel_inventory(
                    host,
                    level,
                    pos,
                    is_plain_node(component),
                )?;
                energy_store::migrate_fuel_inventory(host, &name, &mut data, inventory)?;
                write_marker(host, pos, data.clone())
            })
            .ok()?;
            return Some(data);
        }
        let action = energy_store::reconcile(host, &name, &mut data).ok()?;
        if sync {
            match action {
                energy_store::Checkpoint::WriteAccount => {
                    energy_store::checkpoint(host, &name, &data).ok()?;
                }
                energy_store::Checkpoint::WriteMarker => {
                    write_marker(host, pos, data.clone()).ok()?;
                    if let Component::Capacitor(capacity) = component
                        && capacitor_tier(data.charge, capacity) != capacitor_tier(charge, capacity)
                    {
                        set_capacitor_profile(host, level, pos, data.charge, capacity);
                    }
                }
                energy_store::Checkpoint::Equal => {}
            }
            energy_store::witness(host, &name, data.energy_generation).ok()?;
        }
    }
    Some(data)
}

fn fuel_account_key(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> Option<String> {
    if !level.in_place(host) {
        return None;
    }
    // Both probes only read a resident column. A regulator must not load a
    // remote generator just to read or spend the fuel in its saved menu.
    if host.block_entity(level, pos).is_some() || level.block_state(host, pos).is_some() {
        let marker = read_data(host, level, pos, true)?;
        if marker.id != id {
            return None;
        }
    }
    energy_store::level_key(host, level, pos).ok()
}

pub(crate) fn fuel_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> Option<Compound> {
    let name = fuel_account_key(host, level, pos, id)?;
    energy_store::fuel_inventory(host, &name, id)
}

pub(crate) fn fuel_menu_snapshot(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> Option<MenuSnapshot> {
    let name = fuel_account_key(host, level, pos, id)?;
    energy_store::menu_snapshot(host, &name, id)
}

pub(crate) fn reactor_account_attachment(
    host: &dyn mod_api::Host,
    level: LevelRef,
    pos: Position,
) -> Option<Identifier> {
    let name = energy_store::level_key(host, level, pos).ok()?;
    Identifier::from_parts(NETWORK_STATE.namespace, &name).ok()
}

pub(crate) fn reactor_authority(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> Option<(i64, bool)> {
    let name = fuel_account_key(host, level, pos, id)?;
    energy_store::reactor_authority(host, &name, id)
}

pub(crate) fn reactor_superseded(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    generation: i64,
) -> bool {
    energy_store::level_key(host, level, pos)
        .is_ok_and(|name| energy_store::reactor_superseded(host, &name, id, generation))
}

pub(crate) fn inspect_fuel_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> Result<Option<Compound>, AttachmentError> {
    let Some(marker) = raw_block_data(host, level, pos) else {
        // A known generator with a damaged marker is not an unbound
        // location. Reading an old local menu could duplicate its contents.
        if saved_machine_id(host, level, pos).is_some() {
            return Err(AttachmentError::Decode);
        }
        return Ok(None);
    };
    if marker.id != id {
        return Err(AttachmentError::Decode);
    }
    if marker.energy_generation == 0 {
        return Ok(None);
    }
    let name = energy_store::level_key(host, level, pos)?;
    energy_store::inspect_fuel_inventory(host, &name, &marker).map(Some)
}

pub(crate) fn save_fuel_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    inventory: Compound,
) -> bool {
    fuel_account_key(host, level, pos, id)
        .is_some_and(|name| energy_store::save_fuel_inventory(host, &name, id, inventory).is_ok())
}

/// `Some(None)` is a migrated generator whose authoritative menu could not be
/// verified. Only legacy blocks may read their old chunk inventory as loot.
pub(crate) fn fuel_inventory_for_block_entity_drops(
    level: &dyn LevelHost,
    event: &BlockDropsEvent<'_>,
    entity: BlockEntityRef,
) -> Option<Option<Compound>> {
    let marker =
        level.block_entity_saved_attachment(entity, NETWORK_STATE.namespace, NETWORK_STATE.name)?;
    fuel_inventory_for_drops(level, event, &marker)
}

pub(crate) fn fuel_inventory_for_drops(
    level: &dyn LevelHost,
    event: &BlockDropsEvent<'_>,
    marker: &Compound,
) -> Option<Option<Compound>> {
    let id = saved_id(marker)?;
    if !energy_store::has_authoritative_menu(&id) {
        return None;
    }
    // The network marker codec omits a zero generation. Before the first
    // migration tick, the block or chunk still owns its original menu.
    if !marker.contains_key(&"energy_generation".into()) {
        return None;
    }
    let Ok(generation) = energy_store::counter(marker, "energy_generation") else {
        return Some(None);
    };
    if generation == 0 {
        return None;
    }
    let pos = [event.pos.x, event.pos.y, event.pos.z];
    let name = energy_store::key(dimension_name(&event.dimension), pos);
    Some(energy_store::fuel_inventory_for_drops(
        level, &name, &id, generation,
    ))
}

fn raw_block_data(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> Option<BlockData> {
    if let Some(carrier) = level
        .block(host, pos)
        .map(|actual| actual.id(host))
        .filter(|actual| is_plain_carrier(actual))
    {
        let data = plain_network::read(host, level, pos)?;
        let port = reactors::REACTOR_ACCESS_PORT;
        (data.id != port.id() || carrier == port.material()).then_some(data)
    } else {
        host.block_entity(level, pos)?;
        NETWORK_STATE.get_existing(host, Holder::BlockEntity(pos)).ok()?
    }
}

fn write_data(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    mut data: BlockData,
) -> Result<(), AttachmentError> {
    if Component::for_item(&data.id)
        .is_some_and(|component| energy_store::tracked(component, &data.id))
    {
        return host.transaction(|host, _| {
            let name = energy_store::level_key(host, level, pos)?;
            energy_store::persist(host, &name, &mut data)?;
            write_marker(host, pos, data)
        });
    }
    write_marker(host, pos, data)
}

fn write_marker(
    host: &mut dyn ServerHost,
    pos: Position,
    data: BlockData,
) -> Result<(), AttachmentError> {
    if Component::for_item(&data.id).is_some_and(is_plain_node) {
        plain_network::write(host, pos, &data)
    } else {
        NETWORK_STATE.set(host, Holder::BlockEntity(pos), data)
    }
}

fn is_plain_node(component: Component) -> bool {
    if matches!(
        component,
        Component::ManualCrucible
            | Component::ManualComposter
            | Component::ReactorPort
            | Component::DecorativeGold
            | Component::BlastResistant(_)
            | Component::GpsDevice(_)
    ) {
        return true;
    }
    matches!(
        component, Component::ElectricMachine { carrier, .. } | Component::FuelGenerator { carrier, .. }
            if is_plain_carrier(carrier)
    )
}

pub(crate) fn reactor_production(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<bool> {
    let state = block_data(host, level, pos)?;
    reactors::reactor(&state.id)?;
    Some(state.reactor_production)
}

pub(crate) fn toggle_reactor_focus(host: &mut dyn ServerHost, level: LevelRef, pos: Position) {
    if let Some(mut state) = block_data(host, level, pos)
        && reactors::reactor(&state.id).is_some()
    {
        state.reactor_production = !state.reactor_production;
        let _ = write_data(host, level, pos, state);
    }
}

pub(crate) fn registered_furnace_output(
    networks: &Mutex<Networks>,
    input: mod_api::ItemKey,
) -> Option<ItemStack> {
    let recipes = networks.lock().unwrap().machine_recipes.clone();
    recipes.furnaces.material_output(input).cloned()
}

pub(crate) fn tick_enhanced_furnaces(
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    profile: &mut crate::timings::Cycle,
) {
    if !crate::ticker_policy::Tickers::current().enabled() {
        return;
    }
    let Ok(nodes) = networks.lock().unwrap().nodes(host, &profile.dimension) else {
        return;
    };
    for (&pos, node) in nodes
        .iter()
        .filter(|(_, node)| node.component == Component::EnhancedFurnace)
    {
        if !crate::availability::globally_enabled(&node.id) || !node.accepts_block(host, level, pos)
        {
            continue;
        }
        let Some(entity) = host.block_entity(level, pos) else {
            continue;
        };
        let Some(furnace) =
            enhanced_furnace(host, entity).filter(|furnace| furnace.item.id() == node.id)
        else {
            continue;
        };
        profile.measure(host, &node.id, pos, |host| furnace.tick(host, entity));
    }
}

pub(crate) fn submit_cargo(
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    delete_excess_items: bool,
    profiler: &crate::timings::Profiler,
) {
    if !level.in_place(host) {
        return;
    }
    let Some(dimension) = level.dimension().id(host) else {
        return;
    };
    let ready = networks.lock().unwrap().take_ready_cargo(&dimension);
    if !crate::availability::globally_enabled("CARGO_MANAGER") {
        return;
    }
    for dispatch in ready {
        if !dispatch.is_current(networks, host, level, &dimension) {
            continue;
        }
        let CargoDispatch {
            root, round, plan, ..
        } = dispatch;
        let mut cycle = crate::timings::Cycle::new(dimension.clone(), round);
        let started = host.server_monotonic_nanos();
        let children = cargo_topology::submit(
            plan,
            networks,
            host,
            level,
            (&dimension, root),
            delete_excess_items,
            &mut cycle,
        );
        cycle.record_parent(host, "CARGO_MANAGER", root, started, children);
        profiler.record_deferred(cycle);
    }
}

// The regulator can reach unloaded energy devices through verified accounts.
// Machine processing and interactive inventories still use the live set.
fn connected_nodes<'a>(
    host: &mut dyn ServerHost,
    level: LevelRef,
    nodes: &'a Nodes,
    active: &BTreeMap<Position, (&'a Node, u32)>,
    mut is_loaded: impl FnMut(&dyn ServerHost, Position) -> bool,
    mut cold: Option<&mut energy_store::ColdCandidates<'a>>,
) -> BTreeMap<Position, (&'a Node, u32)> {
    let mut connected = active.clone();
    for (&pos, node) in nodes.iter() {
        if active.contains_key(&pos) || !energy_store::tracked(node.component, &node.id) {
            continue;
        }
        if is_loaded(host, pos) {
            // An old registration file can outlive a block removed before the last save.
            if !node.accepts_block(host, level, pos)
                || matches!(read_registration_marker(host, pos, node.component), Ok(None))
            {
                let _ = energy_store::discard_missing(host, level, pos, &node.id);
            }
        } else if node.family() != Network::Independent
            && let Ok(name) = energy_store::level_key(host, level, pos)
        {
            if let Some(charge) = energy_store::offline_charge(host, &name, &node.id) {
                connected.insert(pos, (node, charge));
            } else if let Some(cold) = cold.as_deref_mut() {
                cold.push((pos, node, name));
            }
        }
    }
    connected
}

pub(crate) fn tick(
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    settings: Settings,
    rolls: &Rolls,
    butchers: &crate::android_butchery::Butchers,
    profile: Option<&mut crate::timings::Cycle>,
) {
    if !level.in_place(host) {
        return;
    }
    energy_store::flush_retired(host);
    crate::factory::discard_removed_operations(host);
    plain_network::clean_level(host, level);
    reactors::tick_deferred(host, level, rolls);
    let Some(profile) = profile else {
        return;
    };
    let dimension = profile.dimension.clone();
    let (nodes, machine_recipes) = {
        let mut networks = networks.lock().unwrap();
        let Ok(nodes) = networks.nodes(host, &dimension) else {
            return;
        };
        (nodes, networks.machine_recipes.clone())
    };
    let mut live_cargo_channels = Vec::new();
    let active: BTreeMap<_, _> = nodes
        .iter()
        .filter_map(|(&pos, node)| {
            node.accepts_block(host, level, pos)
                .then(|| read_data(host, level, pos, true))
                .flatten()
                .filter(|data| data.id == node.id)
                .map(|data| {
                    if matches!(
                        node.component,
                        Component::CargoInput | Component::CargoOutput { .. }
                    ) {
                        let channel = data.cargo.map_or(node.channel, |cargo| cargo.channel);
                        live_cargo_channels.push((pos, channel));
                    }
                    (pos, (node, data.charge))
                })
        })
        .collect();
    let mut labels = BTreeMap::new();
    for (&pos, &(node, _)) in &active {
        if !crate::availability::globally_enabled(&node.id) {
            continue;
        }
        if node.component == Component::GpsDevice(GPS_TELEPORTER_PYLON)
            && crate::availability::use_denial(&dimension, &node.id).is_none()
        {
            let material = networks
                .lock()
                .unwrap()
                .pylon_phase
                .color(profile.round, &PYLON_CARRIERS);
            profile.measure(host, &node.id, pos, |host| {
                let old = level.block_state(host, pos)?;
                let new = host.block_state_id(material)?;
                crate::rainbow::placed::set_recolored_block(
                    host, level, (dimension.clone(), pos), old, new,
                )
            });
        }
        if node.component == Component::TrashCan {
            profile.measure(host, &node.id, pos, |host| trash::clear(host, pos));
        }
        if node.component == Component::InfusedHopper {
            profile.measure(host, &node.id, pos, |host| {
                crate::infused::tick_hopper(host, level, pos, settings.infused);
            });
        }
        if node.component == Component::Android {
            profile.measure(host, &node.id, pos, |host| {
                if let Some(movement) = crate::android_machine::tick(
                    host,
                    level,
                    pos,
                    &node.id,
                    rolls,
                    settings.android_generators,
                    butchers,
                    &machine_recipes.android,
                ) {
                    move_android(networks, host, level, &dimension, node, movement);
                }
            });
        }
    }
    let mut loaded_chunks = BTreeMap::new();
    let mut cold = Vec::new();
    let scan_saved = crate::availability::globally_enabled("ENERGY_REGULATOR")
        && active
            .values()
            .any(|(node, _)| node.regulator() && node.family() == Network::Energy);
    let mut connected = connected_nodes(
        host,
        level,
        &nodes,
        &active,
        |host, pos| {
            let chunk = [pos[0].div_euclid(16), pos[2].div_euclid(16)];
            *loaded_chunks
                .entry(chunk)
                .or_insert_with(|| level.is_loaded(host, pos))
        },
        scan_saved.then_some(&mut cold),
    );
    if !cold.is_empty() {
        let mut scan = networks
            .lock()
            .unwrap()
            .cold_energy
            .remove(&dimension)
            .unwrap_or_default();
        scan.connect(
            host,
            cold,
            settings.network_discovery_budget,
            &mut connected,
            |host, pos, target, namespace, name| {
                level.saved_block_at(host, pos, target, namespace, name)
            },
        );
        networks
            .lock()
            .unwrap()
            .cold_energy
            .insert(dimension.clone(), scan);
    }
    let world_uuid = level.world_uuid(host);
    let scan_solar = scan_saved
        && uses_saved_solar(&dimension, settings.solar_night_in_other_dimensions, || {
            level.dimension_type(host).map(|kind| kind.id)
        });
    let (groups, world_uuid, cold_channels) = {
        let mut networks = networks.lock().unwrap();
        let scan_cargo = crate::availability::globally_enabled("CARGO_MANAGER")
            && active
                .values()
                .any(|(node, _)| node.component == Component::CargoManager);
        let mut is_loaded = |pos: Position| {
            let column = [pos[0].div_euclid(16), pos[2].div_euclid(16)];
            *loaded_chunks
                .entry(column)
                .or_insert_with(|| level.is_loaded(host, pos))
        };
        let mut read = |pos| {
            level.saved_block_at(
                host,
                pos,
                mod_api::SavedBlockAttachment::BlockEntity,
                NETWORK_STATE.namespace,
                NETWORK_STATE.name,
            )
        };
        let cargo_relays = networks.cargo_relays.entry(dimension.clone()).or_default();
        let cold_channels = cargo_relays.connect(
            &nodes,
            &mut connected,
            if scan_cargo {
                settings.network_discovery_budget
            } else {
                0
            },
            network_saved_nodes::cargo_member,
            &mut is_loaded,
            &mut read,
        );
        cargo_relays.observe_channels(live_cargo_channels);
        if scan_solar {
            networks
                .solar_sources
                .entry(dimension.clone())
                .or_default()
                .connect(
                    &nodes,
                    &mut connected,
                    settings.network_discovery_budget,
                    generates_at_night,
                    is_loaded,
                    read,
                );
        }
        let discovery = networks.discoveries.entry(dimension.clone()).or_default();
        let world_uuid = discovery.set_world_uuid(world_uuid);
        let groups = discovery.discover(&connected, settings.network_discovery_budget, |pos| {
            // A missing tracked entry was retired or could not be verified. Do not
            // let a previously seen but removed node continue participating.
            if nodes.get(&pos).is_some_and(|node| {
                network_saved_nodes::cargo_member(node.component)
                    || scan_solar && generates_at_night(node.component)
                    || energy_store::tracked(node.component, &node.id)
            }) {
                return true;
            }
            let column = [pos[0].div_euclid(16), pos[2].div_euclid(16)];
            *loaded_chunks
                .entry(column)
                .or_insert_with(|| level.is_loaded(host, pos))
        });
        (groups, world_uuid, cold_channels)
    };
    // Key the cursor by the first active regulator in this region. It
    // schedules saved reads only, never a cached authorization or debit.
    let anchor = groups.iter().find_map(|(root, family, _)| {
        (*family == Network::Energy && active.contains_key(root)).then_some(*root)
    });
    let resume = anchor
        .and_then(|root| {
            networks
                .lock()
                .unwrap()
                .cold_reactors
                .get_mut(&dimension)?
                .remove(&root)
        })
        .filter(|at| {
            !active.contains_key(at)
                && groups.iter().any(|(root, family, members)| {
                    *family == Network::Energy && active.contains_key(root) && members.contains(at)
                })
        });
    let mut reactor_round = reactors::ReactorRound::resume(resume);
    for (start, family, group) in groups {
        if !active.contains_key(&start) {
            let conflict = match family {
                Network::Energy => Status::EnergyConflict,
                Network::Cargo => Status::CargoConflict,
                Network::Independent => continue,
            };
            labels.extend(group.into_iter().map(|pos| (pos, Some(conflict))));
            continue;
        }
        let (status, conflict) = match family {
            Network::Energy => {
                let started = host.server_monotonic_nanos();
                let mut generators = 0;
                let status = if group.iter().all(|pos| {
                    connected.get(pos).is_none_or(|(node, _)| node.regulator())
                }) {
                    Some(Status::EnergyEmpty)
                } else {
                    let ordered = {
                        let networks = networks.lock().unwrap();
                        let discovery = &networks.discoveries[&dimension];
                        [Order::Generator, Order::Capacitor, Order::Consumer]
                            .into_iter()
                            .flat_map(|order| discovery.ordered_members(start, order, &group))
                            .collect::<Vec<_>>()
                    };
                    tick_energy(
                        host,
                        level,
                        &dimension,
                        &mut connected,
                        &active,
                        &ordered,
                        settings.solar_night_in_other_dimensions,
                        &machine_recipes.fuels,
                        profile,
                        &mut generators,
                        &mut reactor_round,
                    )
                };
                profile.record_parent(host, &active[&start].0.id, start, started, generators);
                (status, Status::EnergyConflict)
            }
            Network::Cargo => {
                let terminals = group
                    .iter()
                    .copied()
                    .filter(|pos| !connected[pos].0.regulator());
                let status = if terminals.clone().next().is_some() {
                    let due = networks
                        .lock()
                        .unwrap()
                        .discoveries
                        .get_mut(&dimension)
                        .is_some_and(|discovery| {
                            discovery.cargo_due(start, settings.cargo_tick_delay)
                        });
                    if due {
                        if settings.cargo_visualizer
                            && block_data(host, level, start)
                                .is_some_and(|data| !data.cargo_visualizer_disabled)
                        {
                            network_visuals::cargo_particles(
                                host,
                                level,
                                terminals.filter(|pos| active.contains_key(pos)),
                            );
                        }
                        let started = host.server_monotonic_nanos();
                        let ordered = {
                            let networks = networks.lock().unwrap();
                            let discovery = &networks.discoveries[&dimension];
                            (
                                discovery.ordered_members(start, Order::CargoInput, &group),
                                discovery.ordered_members(start, Order::CargoOutput, &group),
                            )
                        };
                        if let Some(manager) = host.block_entity(level, start) {
                            let plan = cargo_topology::plan(
                                host,
                                level,
                                &connected,
                                &cold_channels,
                                (&ordered.0, &ordered.1),
                                world_uuid,
                            );
                            let mut networks = networks.lock().unwrap();
                            if let Some(tick) = networks.cargo_tick {
                                networks
                                    .cargo_dispatches
                                    .entry(dimension.clone())
                                    .or_default()
                                    .push(CargoDispatch {
                                        tick,
                                        level,
                                        root: start,
                                        manager,
                                        round: profile.round,
                                        plan,
                                    });
                            }
                        }
                        profile.record_parent(host, &active[&start].0.id, start, started, 0);
                    }
                    Status::CargoOnline
                } else {
                    Status::CargoEmpty
                };
                (Some(status), Status::CargoConflict)
            }
            Network::Independent => continue,
        };
        labels.insert(start, status);
        for pos in group
            .into_iter()
            .filter(|pos| {
                *pos != start && connected.get(pos).is_some_and(|(node, _)| node.regulator())
            })
        {
            labels.insert(pos, Some(conflict));
        }
    }
    if let (Some(root), Some(next)) = (anchor, reactor_round.next_cold()) {
        networks
            .lock()
            .unwrap()
            .cold_reactors
            .entry(dimension.clone())
            .or_default()
            .insert(root, next);
    }
    reactor_round.finish(host, level);
    for (&pos, &(node, _)) in &active {
        if let Some(spec) = reactors::reactor(&node.id)
            && let Some(cooling) = reactors::cooling_percent(host, level, pos, spec)
        {
            labels.insert(pos, Some(Status::ReactorCooling(cooling)));
        }
    }
    let mut gps_signals = BTreeMap::new();
    let round = profile.round;
    for (&pos, &(node, _)) in &active {
        if !crate::availability::globally_enabled(&node.id) {
            continue;
        }
        if let Component::GpsTransmitter { .. } = node.component
            && let Some(transmitter) = geology::transmitter(&node.id)
            && let Ok(signal) = profile.measure(host, &node.id, pos, |host| {
                host.transaction(|host, _| {
                    let mut data = block_data(host, level, pos).ok_or(())?;
                    let owner = data.owner.ok_or(())?;
                    data.charge = data.charge.checked_sub(transmitter.cost).ok_or(())?;
                    write_data(host, level, pos, data).map_err(|_| ())?;
                    Ok::<_, ()>((owner, transmitter.strength(pos[1])))
                })
            }).0
        {
            gps_signals.insert(pos, signal);
        }
        if let Component::ElectricMachine { .. } = node.component {
            profile.measure(host, &node.id, pos, |host| {
                if let Some(spec) = assemblers::by_id(&node.id) {
                    if !networks.lock().unwrap().assembler_due(spec, round) {
                        return;
                    }
                    let spawn = host.transaction(|host, tx| {
                        let mut data = block_data(host, level, pos).ok_or(())?;
                        data.charge = data.charge.checked_sub(spec.cost).ok_or(())?;
                        let spawn = assemblers::stage(host, tx, level, pos, spec).ok_or(())?;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        Ok::<_, ()>(spawn)
                    });
                    if let Ok(spawn) = spawn {
                        spawn.apply(host, level, pos);
                    }
                    return;
                }
                if let Some(cost) = crate::auto_crafter::operation_cost(&node.id) {
                    let crafted = host.transaction(|host, tx| {
                        let mut data = block_data(host, level, pos).ok_or(())?;
                        data.charge = data.charge.checked_sub(cost).ok_or(())?;
                        let upgrade = crate::auto_crafter::stage(host, tx, level, pos, &node.id)?;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        Ok::<_, ()>(upgrade)
                    });
                    if let Ok(upgrade) = crafted {
                        if let Some(upgrade) = upgrade {
                            upgrade.complete(host);
                        }
                        crate::auto_crafter::complete(host, level, pos);
                    }
                    return;
                }
                if let Some(machine) = animal_machines::machine(&node.id) {
                    let feeding = host.transaction(|host, tx| {
                        let mut data = block_data(host, level, pos).ok_or(())?;
                        data.charge = data.charge.checked_sub(machine.cost).ok_or(())?;
                        let feeding = machine.stage(host, tx, level, pos)?;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        feeding.apply(host)?;
                        Ok::<_, ()>(feeding)
                    });
                    if let Ok(feeding) = feeding {
                        feeding.particles(host, level);
                    }
                    return;
                }
                if let Some(machine) = crop_growth::machine(&node.id) {
                    let growth = host.transaction(|host, tx| {
                        let mut data = block_data(host, level, pos).ok_or(())?;
                        data.charge = data.charge.checked_sub(machine.cost).ok_or(())?;
                        let growth = machine.stage(host, tx, level, pos)?;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        growth.apply(host, level)?;
                        Ok::<_, ()>(growth)
                    });
                    if let Ok(growth) = growth {
                        growth.particles(host, level);
                    }
                    return;
                }
                if node.id == tree_growth::TREE_GROWTH_ACCELERATOR.id() {
                    let target = host.transaction(|host, tx| {
                        let mut data = block_data(host, level, pos).ok_or(())?;
                        data.charge = data.charge.checked_sub(tree_growth::COST).ok_or(())?;
                        let target = tree_growth::stage(host, tx, level, pos).ok_or(())?;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        Ok::<_, ()>(target)
                    });
                    if let Ok(target) = target {
                        tree_growth::grow(host, level, target);
                    }
                    return;
                }
                let geo = node.id == geology::GEO_MINER.id();
                let previous_mining = if geo {
                    crate::factory::geo_mining_resource(host, level, pos)
                } else {
                    None
                };
                let completion = host.transaction(|host, tx| {
                    let mut data = block_data(host, level, pos).ok_or(())?;
                    if node.id == fluid_pump::FLUID_PUMP.id() {
                        data.charge = data.charge.checked_sub(fluid_pump::COST).ok_or(())?;
                        let drain = fluid_pump::stage(host, tx, level, pos, rolls)?;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        return drain
                            .map_or(Ok(()), |drain| drain.apply(host, level))
                            .map(|()| None);
                    }
                    if node.id == experience_collector::XP_COLLECTOR.id() {
                        (data.stored_experience, data.charge) = experience_collector::collect(
                            host,
                            tx,
                            level,
                            pos,
                            data.stored_experience,
                            data.charge,
                        )?;
                        return write_data(host, level, pos, data)
                            .map(|()| None)
                            .map_err(|_| ());
                    }
                    if let Some(outcome) = crate::factory::tick(
                        host,
                        level,
                        settings,
                        rolls,
                        pos,
                        &node.id,
                        data.charge,
                        &machine_recipes.furnaces,
                    ) {
                        data.charge = outcome.charge;
                        write_data(host, level, pos, data).map_err(|_| ())?;
                        return Ok(outcome.completed);
                    }
                    Ok::<_, ()>(None)
                });
                if let Ok(Some(completion)) = completion {
                    completion.publish(host, level, pos, &node.id);
                }
                if geo {
                    // Paper keeps the Mining label through the completion tick.
                    // Read a newly started operation only after the outer transaction.
                    let operation = previous_mining
                        .or_else(|| crate::factory::geo_mining_resource(host, level, pos));
                    let status =
                        Status::geo_miner(operation, || geo_deposits::mining(host, level, pos).ok());
                    labels.insert(pos, Some(status));
                }
            });
        }
    }
    if nodes.values().any(|node| {
        node.regulator()
            || reactors::reactor(&node.id).is_some()
            || node.id == geology::GEO_MINER.id()
    }) {
        network_visuals::reconcile(host, level, &dimension, labels);
    }
    let mut networks = networks.lock().unwrap();
    if let Some(previous) = networks.gps_signals.get(&dimension) {
        network_discovery::retain_unloaded_transmitters(
            previous,
            &mut gps_signals,
            &active,
            &connected,
        );
    }
    if gps_signals.is_empty() {
        networks.gps_signals.remove(&dimension);
    } else {
        networks.gps_signals.insert(dimension, gps_signals);
    }
}

fn move_android(
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    node: &Node,
    movement: crate::android_machine::Movement,
) {
    let crate::android_machine::Movement { from, to, rotation } = movement;
    if !level
        .height(host)
        .is_some_and(|(min, height)| to[1] > min && to[1] < min.saturating_add(height))
        || !level.block(host, to).is_some_and(|block| {
            matches!(
                block.id(host).as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        })
        || !crate::android_machine::inside_border(host, level, to)
    {
        return;
    }
    let Some(head) = host.block_entity(level, from) else {
        return;
    };
    let previous = {
        let mut networks = networks.lock().unwrap();
        let Ok(nodes) = networks.nodes(host, dimension) else {
            return;
        };
        if nodes.get(&from) != Some(node) {
            return;
        }
        let mut next = (*nodes).clone();
        let previous = next.insert(to, node.clone());
        // The head at either position stays discoverable if the world stops during the move.
        if save(host, dimension, &next).is_err() {
            return;
        }
        networks.levels.insert(dimension.to_owned(), Arc::new(next));
        previous
    };
    let moved = head
        .relocate_player_head(host, to, rotation)
        .ok()
        .flatten()
        .is_some();
    let mut networks = networks.lock().unwrap();
    let Ok(nodes) = networks.nodes(host, dimension) else {
        return;
    };
    let mut next = (*nodes).clone();
    if moved {
        next.remove(&from);
    } else if let Some(previous) = previous {
        next.insert(to, previous);
    } else {
        next.remove(&to);
    }
    if save(host, dimension, &next).is_ok() {
        networks.levels.insert(dimension.to_owned(), Arc::new(next));
    }
}

const MAX_NETWORK_POWER: u32 = i32::MAX as u32;

fn add_power(total: u32, amount: u32) -> u32 {
    // Paper's flowSafeAddition saturates at Integer.MAX_VALUE. All network
    // charges are nonnegative, so each contribution can share this bound.
    total.saturating_add(amount).min(MAX_NETWORK_POWER)
}

fn tick_energy(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    active: &mut BTreeMap<Position, (&Node, u32)>,
    loaded: &BTreeMap<Position, (&Node, u32)>,
    group: &[Position],
    solar_night_in_other_dimensions: bool,
    tagged_fuels: &crate::fuel_generators::TagFuels,
    profile: &mut crate::timings::Cycle,
    generator_elapsed: &mut u64,
    reactor_round: &mut reactors::ReactorRound,
) -> Option<Status> {
    let time = level.day_time(host).map(|time| time.rem_euclid(24_000));
    let day = time.is_some_and(|time| !(12_300..=23_850).contains(&time))
        && level.is_raining(host) == Some(false)
        && level.is_thundering(host) == Some(false);
    let normal_environment = OnceCell::new();
    let (status, reactors, completions, updates) = host
        .transaction(|host, tx| {
            let mut available = 0;
            let mut demand = 0;
            let mut effects = Vec::new();
            let mut completions = Vec::new();
            let mut surviving = Vec::with_capacity(group.len());
            for &pos in group {
                let Some(&(node, charge)) = active.get(&pos) else {
                    continue;
                };
                let energy = match node.component {
                    Component::ElectricMachine { capacity, .. }
                    | Component::GpsTransmitter { capacity } => {
                        demand = add_power(demand, capacity.saturating_sub(charge));
                        0
                    }
                    Component::Capacitor(capacity) => charge.min(capacity),
                    Component::FuelGenerator { capacity, .. } => {
                        let (production, elapsed) = profile.measure(host, &node.id, pos, |host| {
                            if let Some(spec) = reactors::reactor(&node.id) {
                                let Some(step) = reactor_round.poll(
                                    host,
                                    tx,
                                    level,
                                    pos,
                                    spec,
                                    charge,
                                    loaded.contains_key(&pos),
                                )?
                                else {
                                    return Ok(None);
                                };
                                let energy = (!step.outcome.melt).then_some(step.outcome.energy);
                                effects.push(step);
                                return Ok(energy);
                            }
                            crate::factory::generate(
                                host,
                                level,
                                pos,
                                &node.id,
                                charge,
                                tagged_fuels,
                            )
                            .map(|(energy, completed)| {
                                if let Some(completed) = completed {
                                    completions.push((pos, node.id.as_str(), completed));
                                }
                                Some(energy)
                            })
                        });
                        *generator_elapsed = generator_elapsed.saturating_add(elapsed);
                        let Some(production) = production? else {
                            continue;
                        };
                        add_power(charge.min(capacity), production)
                    }
                    Component::SolarGenerator {
                        day: sun,
                        night: moon,
                    } => {
                        let (production, elapsed) = profile.measure(host, &node.id, pos, |host| {
                            solar_power(
                                *normal_environment.get_or_init(|| {
                                    solar_uses_daylight(dimension, || {
                                        level.dimension_type(host).map(|kind| kind.id)
                                    })
                                }),
                                day,
                                [sun, moon],
                                solar_night_in_other_dimensions,
                                || level.brightness(host, LightLayer::Sky, pos) == Some(15),
                            )
                        });
                        *generator_elapsed = generator_elapsed.saturating_add(elapsed);
                        production
                    }
                    _ => 0,
                };
                available = add_power(available, energy);
                surviving.push(pos);
            }
            let updates =
                distribute_charge(host, level, dimension, active, loaded, available, &surviving)?;
            Ok::<_, ()>((
                Status::Energy {
                    supply: u64::from(available),
                    demand: u64::from(demand),
                },
                effects,
                completions,
                updates,
            ))
        })
        .ok()?;
    // Later regulators read the same consumer and generator buffers. Publish
    // only after the paired credits and debits have committed together.
    for (pos, charge) in updates {
        if let Some((_, balance)) = active.get_mut(&pos) {
            *balance = charge;
        }
    }
    for step in reactors {
        reactor_round.commit(host, level, step);
    }
    for (pos, machine, completion) in completions {
        completion.publish(host, level, pos, machine);
    }
    Some(status)
}

fn generates_at_night(component: Component) -> bool {
    matches!(component, Component::SolarGenerator { night: 1.., .. })
}

fn uses_saved_solar(
    dimension: &str,
    enabled: bool,
    dimension_type: impl FnOnce() -> Option<String>,
) -> bool {
    // Paper uses night output here without testing either chunk residency or skylight.
    enabled && solar_environment_uses_daylight(dimension, dimension_type) == Some(false)
}

fn solar_uses_daylight(level_id: &str, dimension_type: impl FnOnce() -> Option<String>) -> bool {
    solar_environment_uses_daylight(level_id, dimension_type).unwrap_or(false)
}

fn solar_environment_uses_daylight(
    level_id: &str,
    dimension_type: impl FnOnce() -> Option<String>,
) -> Option<bool> {
    match level_id {
        "minecraft:overworld" => Some(true),
        "minecraft:the_nether" | "minecraft:the_end" => Some(false),
        // Paper's WorldCreator can give a NORMAL world a separate key while using
        // the Overworld dimension type. Horizon retains that type on imported worlds.
        _ => dimension_type().map(|kind| kind == "minecraft:overworld"),
    }
}

fn solar_power(
    normal_environment: bool,
    daytime: bool,
    [sun, moon]: [u32; 2],
    night_in_other_dimensions: bool,
    open_sky: impl FnOnce() -> bool,
) -> u32 {
    if !normal_environment {
        return if night_in_other_dimensions { moon } else { 0 };
    }
    let output = if daytime { sun } else { moon };
    if output != 0 && open_sky() { output } else { 0 }
}

fn capacitor_tier(charge: u32, capacity: u32) -> usize {
    // Paper's boundary values 25%, 50% and 75% retain the lower texture.
    (charge.saturating_mul(4).saturating_sub(1) / capacity).min(3) as usize
}

fn set_capacitor_profile(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    charge: u32,
    capacity: u32,
) {
    let Some(skull) = host.block_entity(level, pos) else {
        return;
    };
    let texture = &crate::network_recipes::CAPACITOR_TEXTURES[capacitor_tier(charge, capacity)];
    let profile = Tag::compound([
        ("id", Tag::IntArray(texture.profile.to_vec())),
        (
            "properties",
            Tag::List(vec![Tag::compound([
                ("name", Tag::String("textures".into())),
                ("value", Tag::String(texture.value.into())),
            ])]),
        ),
    ]);
    let _ = skull.merge_data(host, Compound::from([("profile".into(), profile)]));
}

// Called inside the regulator transaction. A rejected debit rolls back its paired credit.
fn distribute_charge(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    connected: &BTreeMap<Position, (&Node, u32)>,
    loaded: &BTreeMap<Position, (&Node, u32)>,
    available: u32,
    group: &[Position],
) -> Result<Vec<(Position, u32)>, ()> {
    let updates = capacity_updates(available, connected, group);
    for &(pos, stored) in &updates {
        let (node, previous) = connected[&pos];
        if !loaded.contains_key(&pos) {
            energy_store::update_offline(host, &energy_store::key(dimension, pos), &node.id, previous, stored)
                .map_err(|_| ())?;
            continue;
        }
        let mut data = block_data(host, level, pos).ok_or(())?;
        if data.id != node.id || data.charge != previous {
            return Err(());
        }
        if let Component::Capacitor(capacity) = node.component
            && capacitor_tier(data.charge, capacity) != capacitor_tier(stored, capacity)
        {
            set_capacitor_profile(host, level, pos, stored, capacity);
        }
        data.charge = stored;
        write_data(host, level, pos, data).map_err(|_| ())?;
    }
    Ok(updates)
}

fn capacity_updates(
    mut available: u32,
    active: &BTreeMap<Position, (&Node, u32)>,
    group: &[Position],
) -> Vec<(Position, u32)> {
    let mut updates = Vec::new();
    // Existing consumer energy is already in that machine. It does not enter the shared supply.
    for &pos in group {
        let (node, previous) = active[&pos];
        if let Component::ElectricMachine { capacity, .. }
        | Component::GpsTransmitter { capacity } = node.component
        {
            let charge = available.min(capacity.saturating_sub(previous));
            if charge != 0 {
                updates.push((pos, previous + charge));
                available -= charge;
            }
        }
    }
    for &pos in group {
        let (node, previous) = active[&pos];
        if let Component::Capacitor(capacity) = node.component {
            let stored = available.min(capacity);
            available -= stored;
            if stored != previous {
                updates.push((pos, stored));
            }
        }
    }
    // Paper fills generator buffers after capacitors from the same supply.
    for &pos in group {
        let (node, previous) = active[&pos];
        if let Component::FuelGenerator { capacity, .. } = node.component {
            let stored = available.min(capacity);
            available -= stored;
            if stored != previous {
                updates.push((pos, stored));
            }
        }
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn a_cold_reactor_at_the_build_limit_has_no_possible_access_port() {
        for (bottom, height) in [(-64, 384), (0, 256), (32, 128)] {
            let top = bottom + height;
            let check = |core_y| {
                reactor_port_in_bounds([15, core_y + 3, -16], |[x, y, z]| {
                    assert_eq!([x, z], [15, -16]);
                    Some((bottom..top).contains(&y))
                })
            };
            assert_eq!(check(bottom), Some(true));
            assert_eq!(check(top - 4), Some(true));
            for core_y in top - 3..top {
                assert_eq!(check(core_y), Some(false));
            }
            assert_eq!(check(bottom - 1), None);
            assert_eq!(check(top), None);
        }
    }

    #[test]
    fn unknown_bounds_or_an_invalid_core_defer_the_saved_port_check() {
        let port = [1, 320, 2];
        assert_eq!(reactor_port_in_bounds(port, |_| None), None);
        assert_eq!(
            reactor_port_in_bounds(port, |p| (p != port).then_some(true)),
            None
        );
        assert_eq!(reactor_port_in_bounds(port, |_| Some(false)), None);
        assert_eq!(
            reactor_port_in_bounds([1, i32::MIN, 2], |_| unreachable!()),
            None
        );
    }

    #[test]
    fn fluid_flow_protects_paper_stock_markers_and_leaves_ordinary_blocks_to_vanilla() {
        use mod_api::{BlockEntityRef, BlockKey, BlockState, BlockStateRecord, LevelDimension};

        const TARGET: Position = [4, 64, 3];

        struct TargetBlock {
            material: &'static str,
            entity: BlockEntityRef,
            attachment: Option<(&'static str, &'static str)>,
        }

        impl LevelHost for TargetBlock {
            fn block_state(&self, pos: Position) -> Option<BlockState> {
                let key = mod_api::__private::parts_installation::block_key(0);
                (pos == TARGET).then(|| BlockStateRecord::new(key, 0).into())
            }

            fn state_block(&self, _: BlockState) -> Option<&str> {
                Some(self.material)
            }

            fn block_in_tag(&self, _: BlockKey, tag: &str) -> Option<bool> {
                assert_eq!(tag, "minecraft:saplings");
                Some(self.material == "minecraft:oak_sapling")
            }

            fn block_entity_at(&self, pos: Position) -> Option<BlockEntityRef> {
                (pos == TARGET).then_some(self.entity)
            }

            fn block_entity_saved_attachment(
                &self,
                entity: BlockEntityRef,
                namespace: &str,
                key: &str,
            ) -> Option<Compound> {
                let (name, id) = self.attachment?;
                (entity == self.entity && namespace == "slimefun" && key == name)
                    .then(|| Compound::from([("id".into(), Tag::String(id.into()))]))
            }
        }

        let level = FakeHost::new().level.level();
        let entity = mod_api::__private::game::block_entity_ref(level, TARGET, 1);
        let network = |id| Some((NETWORK_STATE.name, id));
        for (material, attachment, protected) in [
            (
                "minecraft:player_wall_head",
                network("CARGO_NODE_INPUT"),
                true,
            ),
            ("minecraft:player_head", network("SMALL_CAPACITOR"), true),
            (
                "minecraft:player_head",
                Some(("placed_produce", "FERTILIZER_CARROT")),
                true,
            ),
            ("minecraft:player_wall_head", None, false),
            ("minecraft:player_head", None, false),
            ("minecraft:oak_sapling", None, false),
            (
                "minecraft:daylight_detector",
                network("SOLAR_GENERATOR"),
                false,
            ),
            ("minecraft:player_head", network("CARGO_NODE_INPUT"), false),
            ("minecraft:player_head", network("not-a-stock-id"), false),
        ] {
            let world = TargetBlock {
                material,
                entity,
                attachment,
            };
            let dimension = LevelDimension::Overworld;
            assert_eq!(
                protect_fluid_flow(&world, "fluid", &dimension, TARGET),
                protected,
                "{material}: {attachment:?}"
            );
            assert!(!protect_fluid_flow(&world, "fire", &dimension, TARGET));
            assert!(!protect_fluid_flow(&world, "growth", &dimension, TARGET));
            assert!(!protect_fluid_flow(&world, "fluid", &dimension, [5, 64, 3]));
        }
    }

    fn node(id: &str) -> Node {
        imported(id, &toml::Table::new()).unwrap().0
    }

    #[test]
    fn assembler_period_is_sixty_device_rounds_shared_by_blocks_of_the_same_type() {
        let mut networks = Networks::default();
        let golem = assemblers::by_id("IRON_GOLEM_ASSEMBLER").unwrap();
        let wither = assemblers::by_id("WITHER_ASSEMBLER").unwrap();
        let mut golem_due_rounds = Vec::new();
        let mut wither_due_rounds = Vec::new();
        for sample in 1..=120 {
            let round = sample * 11;
            let first_golem = networks.assembler_due(golem, round);
            let second_golem = networks.assembler_due(golem, round);
            assert_eq!(first_golem, second_golem);
            if first_golem {
                golem_due_rounds.push(round);
            }
            // The wither assembler is loaded for half of the device rounds.
            if sample % 2 == 0 && networks.assembler_due(wither, round) {
                wither_due_rounds.push(round);
            }
        }
        assert_eq!(golem_due_rounds, [660, 1320]);
        assert_eq!(wither_due_rounds, [1320]);
    }

    #[test]
    fn an_assembler_resumes_its_ticker_after_level_unload_and_resets_on_server_clear() {
        let mut networks = Networks::default();
        let golem = assemblers::by_id("IRON_GOLEM_ASSEMBLER").unwrap();
        for sample in 1..60 {
            assert!(!networks.assembler_due(golem, sample * 11));
        }
        networks.unload_level("minecraft:overworld");
        // No loaded golem assemblers run between these device rounds.
        assert!(networks.assembler_due(golem, 6_611));
        networks.clear();
        assert!(!networks.assembler_due(golem, 6_611));
    }

    #[test]
    fn cargo_blast_filter_items_preserve_exact_slots_counts_and_components() {
        let mut host = FakeHost::new();
        let key = Identifier::parse("minecraft:paper").unwrap();
        host.registries.resolve_items([key.clone()]).unwrap();
        let mut filters = CargoSettings::legacy(0, false);
        let mut expected = Vec::new();
        for (index, slot) in FILTER_SLOTS.into_iter().enumerate() {
            let item = (&host as &dyn ServerHost).item_key(&key).unwrap();
            let mut stack = ItemStack::new(item, index as u32 + 1).unwrap();
            stack
                .set_components(Compound::from([(
                    "minecraft:custom_data".into(),
                    Tag::Compound(Compound::from([("slot".into(), Tag::Int(slot as i32))])),
                )]))
                .unwrap();
            filters.filters.insert(slot, stack.to_nbt(&host).unwrap());
            expected.push(stack);
        }
        let encode = |filters: &CargoSettings| {
            Compound::from([("cargo".into(), Tag::Compound(filters.save()))])
        };
        let resolve =
            |name: &str| (&host as &dyn ServerHost).item_key(&Identifier::parse(name).ok()?);
        assert_eq!(
            cargo_filter_items(&encode(&filters), resolve).unwrap(),
            expected
        );

        // A menu decoration is outside the persisted whitelist and is never refunded.
        filters.filters.insert(15, expected[0].to_nbt(&host).unwrap());
        assert!(cargo_filter_items(&encode(&filters), resolve).is_none());
    }

    #[test]
    fn an_orphan_cargo_menu_recovers_filters_without_replacing_local_settings() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [7, 64, 8];
        let id = "CARGO_NODE_INPUT";
        let metadata: toml::Table = "
            owner = '27959afe-dde4-4b81-b630-87e7f43461a1'
            frequency = '16'
            filter-type = 'whitelist'
            filter-lore = 'true'
            round-robin = 'true'
            smart-fill = 'true'
        "
        .parse()
        .unwrap();
        host.level.block_entity(pos);
        let (node, marker) = imported(id, &metadata).unwrap();
        write_marker(&mut host, pos, marker).unwrap();
        let component = node.component;
        let material = Identifier::parse("minecraft:stone").unwrap();
        host.registries.resolve_items([material.clone()]).unwrap();
        let stack =
            ItemStack::new((&host as &dyn ServerHost).item_key(&material).unwrap(), 1).unwrap();
        let saved = stack.to_nbt(&host).unwrap();
        let mut expected = block_data(&mut host, level, pos).unwrap().cargo.unwrap();
        assert!(
            restore_installed_menu(
                &mut host,
                level,
                pos,
                id,
                component,
                BTreeMap::from([(20, stack.clone()), (22, stack.clone())])
            )
            .is_err()
        );
        assert_eq!(
            block_data(&mut host, level, pos).unwrap().cargo,
            Some(expected.clone())
        );
        restore_installed_menu(
            &mut host,
            level,
            pos,
            id,
            component,
            BTreeMap::from([(20, stack)]),
        )
        .unwrap();
        expected.filters.insert(20, saved);
        expected.imported_paper = true;
        assert_eq!(
            block_data(&mut host, level, pos).unwrap().cargo,
            Some(expected)
        );
    }

    #[test]
    fn decorative_gold_restores_as_a_plain_block_and_cannot_join_energy_or_cargo() {
        let (gold, marker) = imported("GOLD_24K_BLOCK", &toml::Table::new()).unwrap();
        assert!(is_plain_node(gold.component));
        assert!(is_plain_carrier("minecraft:gold_block"));
        assert!(accepts_carrier(gold.component, "minecraft:gold_block"));
        assert!(!accepts_carrier(gold.component, "minecraft:raw_gold_block"));
        assert!(matches!(gold.family(), Network::Independent));
        assert!(!gold.relays());
        let codec = NETWORK_STATE.codec.as_ref().unwrap();
        let attachment = (codec.encode)(&marker).unwrap();
        assert_eq!(saved_id(&attachment).as_deref(), Some("GOLD_24K_BLOCK"));
        assert_eq!((codec.decode)(&attachment).unwrap().id, "GOLD_24K_BLOCK");
    }

    #[test]
    fn cargo_restore_only_fills_missing_state_and_does_not_regenerate_used_filters() {
        let source: toml::Table = "
            owner = '2728cc32-8191-44e7-86c9-2120aa3896c4'
            frequency = '16'
            filter-type = 'whitelist'
            filter-lore = 'true'
            round-robin = 'true'
        "
        .parse()
        .unwrap();
        let (node, mut archived) = imported("CARGO_NODE_INPUT", &source).unwrap();
        let empty = imported(&node.id, &toml::Table::new()).unwrap().1;
        let absent_fields = empty.cargo.as_ref().unwrap();
        assert!(absent_fields.blacklist);
        assert!(!absent_fields.lore);
        let source_options = archived.cargo.as_mut().unwrap();
        assert_eq!(source_options.channel, 16);
        assert!(!source_options.blacklist);
        assert!(source_options.lore);
        assert!(source_options.round_robin);
        source_options.imported_paper = true;
        let filter = Compound::from([("id".into(), Tag::String("minecraft:stone".into()))]);
        source_options.filters.insert(19, filter.clone());

        let mut edited = empty.clone();
        let local = edited.cargo.as_mut().unwrap();
        local.channel = 5;
        local.smart_fill = true;
        local.filters.insert(20, filter);
        assert!(merge_import(Some(edited.clone()), archived.clone(), &node, true).is_err());
        assert_eq!(edited.cargo.as_ref().unwrap().owner, None);
        edited.cargo.as_mut().unwrap().filters.clear();

        let mut restored = merge_import(Some(edited), archived.clone(), &node, true)
            .unwrap()
            .unwrap();
        let settings = restored.cargo.as_ref().unwrap();
        assert_eq!(settings.channel, 5);
        assert!(settings.blacklist && settings.smart_fill);
        assert!(!settings.lore && !settings.round_robin);
        assert_eq!(settings.owner, archived.cargo.as_ref().unwrap().owner);
        assert_eq!(settings.filters.keys().copied().collect::<Vec<_>>(), [19]);
        assert_eq!(CargoSettings::load(&settings.save()).unwrap(), *settings);
        restored.cargo.as_mut().unwrap().filters.clear();
        assert!(merge_import(Some(restored), archived, &node, true).unwrap().is_none());
        assert!(imported(&node.id, &"owner = 'broken'".parse::<toml::Table>().unwrap()).is_err());
    }

    #[test]
    fn paper_experience_collector_owner_survives_reload_and_legacy_backfill() {
        let id = experience_collector::XP_COLLECTOR.id();
        let owner = 0x2728cc32_8191_44e7_86c9_2120aa3896c4;
        let paper_metadata: toml::Table = "
            owner = '2728cc32-8191-44e7-86c9-2120aa3896c4'
            energy-charge = '12'
            stored-exp = '231'
        "
        .parse()
        .unwrap();
        let (node, archived) = imported(id, &paper_metadata).unwrap();
        assert_eq!(
            (archived.owner, archived.charge, archived.stored_experience),
            (Some(owner), 12, 231)
        );
        let codec = NETWORK_STATE.codec.as_ref().unwrap();
        let tag = (codec.encode)(&archived).unwrap();
        assert_eq!(
            tag.get(&"owner".into()),
            Some(&Tag::String("2728cc32819144e786c92120aa3896c4".into()))
        );
        let reloaded = (codec.decode)(&tag).unwrap();
        assert_eq!(
            (reloaded.owner, reloaded.charge, reloaded.stored_experience),
            (Some(owner), 12, 231)
        );

        for legacy_metadata in [toml::Table::new(), "owner = 'broken'".parse().unwrap()] {
            let (_, mut legacy) = imported(id, &legacy_metadata).unwrap();
            assert_eq!(legacy.owner, None);
            legacy.charge = 8;
            legacy.stored_experience = 173;
            let backfilled = merge_import(Some(legacy), archived.clone(), &node, true)
                .unwrap()
                .unwrap();
            assert_eq!(
                (backfilled.owner, backfilled.charge, backfilled.stored_experience),
                (Some(owner), 8, 173)
            );
            let mut placed = backfilled;
            placed.owner = Some(1);
            assert!(
                merge_import(Some(placed), archived.clone(), &node, true)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn restore_reports_a_damaged_network_attachment_before_touching_the_registration() {
        let mut host = FakeHost::new();
        let pos = [12, 66, -7];
        let damaged = Compound::from([(
            "slimefun".into(),
            Tag::compound([(
                "network_state",
                Tag::compound([(
                    "value",
                    Tag::compound([
                        ("id", Tag::String("CARGO_NODE_INPUT".into())),
                        ("charge", Tag::Int(0)),
                        ("cargo", Tag::compound([
                            ("channel", Tag::Int(5)),
                            ("filters", Tag::String("invalid layout".into())),
                        ])),
                    ]),
                )]),
            )]),
        )]);
        host.attachments = mod_api::Attachments::from_nbt(damaged.clone());
        let marker = read_registration_marker(&mut host, pos, Component::CargoInput);
        assert!(matches!(marker, Err("The existing Slimefun network marker could not be read.")));
        assert_eq!(host.attachments.to_nbt(), damaged);

        let damaged = Compound::from([(
            "slimefun".into(),
            Tag::compound([(
                "plain_energy_nodes",
                Tag::compound([(
                    "value",
                    Tag::compound([("12,66,-7", Tag::Int(17))]),
                )]),
            )]),
        )]);
        host.attachments = mod_api::Attachments::from_nbt(damaged.clone());
        let marker = read_registration_marker(&mut host, pos, Component::ManualComposter);
        assert!(marker.is_err());
        assert_eq!(host.attachments.to_nbt(), damaged);
    }

    #[test]
    fn paper_elevator_floor_and_owner_survive_restart_and_only_the_owner_can_rename() {
        use crate::elevator::{DEFAULT_FLOOR, ELEVATOR_PLATE};

        let id = ELEVATOR_PLATE.id();
        let owner = 0x2728_cc32_8191_44e7_86c9_2120_aa38_96c4;
        let paper: toml::Table =
            "owner = '2728cc32-8191-44e7-86c9-2120aa3896c4'\nfloor = '§b旧大厅'"
                .parse()
                .unwrap();
        let (node, data) = imported(id, &paper).unwrap();
        assert!(is_plain_node(node.component));
        assert!(accepts_carrier(node.component, "minecraft:stone_pressure_plate"));
        assert!(crate::gps_transport::needs_owner(id));
        assert_eq!(data.owner, Some(owner));
        assert_eq!(data.elevator_floor.as_deref(), Some("§b旧大厅"));
        assert_eq!(
            imported(id, &toml::Table::new()).unwrap().1.elevator_floor.as_deref(),
            Some(DEFAULT_FLOOR)
        );
        assert!(imported(id, &"floor = 17".parse::<toml::Table>().unwrap()).is_err());

        let pos = [451, -23, -801];
        let mut host = FakeHost::new();
        write_marker(&mut host, pos, data).unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        let mut loaded = plain_network::read_persisted(&mut host, pos).unwrap();
        assert_eq!(loaded.owner, Some(owner));
        assert_eq!(loaded.elevator_floor.as_deref(), Some("§b旧大厅"));
        assert!(!loaded.rename_floor(owner + 1, "Foreign name"));
        assert!(loaded.rename_floor(owner, "&6大厅"));
        write_marker(&mut host, pos, loaded).unwrap();
        let stored = plain_network::read_persisted(&mut host, pos).unwrap();
        assert_eq!(stored.elevator_floor.as_deref(), Some("&6大厅"));
    }

    #[test]
    fn the_paper_composter_restores_its_identity_from_the_saved_chunk_marker() {
        let (node, data) = imported("COMPOSTER", &toml::Table::new()).unwrap();
        assert_eq!(node.component, Component::ManualComposter);
        assert!(is_plain_node(node.component));
        assert!(accepts_carrier(node.component, "minecraft:cauldron"));
        assert!(accepts_carrier(node.component, "minecraft:water_cauldron"));
        assert!(!accepts_carrier(node.component, "minecraft:composter"));

        let mut host = FakeHost::new();
        let position = [-1, 63, 18];
        plain_network::write(&mut host, position, &data).unwrap();
        let saved = host.attachments.to_nbt();
        assert!(!saved.is_empty());

        let mut reopened = FakeHost::new();
        reopened.attachments = mod_api::Attachments::from_nbt(saved);
        let record = plain_network::read_persisted(&mut reopened, position).unwrap();
        assert_eq!(record.id, "COMPOSTER");
        assert!(plain_network::read_persisted(&mut reopened, [0, 63, 18]).is_none());
    }

    #[test]
    fn paper_blast_protection_uses_the_saved_identity_and_distinguishes_wither_attacks() {
        use crate::enchantment_machines::{WITHER_PROOF_GLASS, WITHER_PROOF_OBSIDIAN};
        use crate::network_recipes::HARDENED_GLASS;

        let mut host = FakeHost::new();
        for (x, (kind, wither_proof)) in [
            (HARDENED_GLASS, false),
            (WITHER_PROOF_GLASS, true),
            (WITHER_PROOF_OBSIDIAN, true),
            (assemblers::IRON_GOLEM_ASSEMBLER, false),
            (assemblers::WITHER_ASSEMBLER, false),
        ]
        .into_iter()
        .enumerate()
        {
            let pos = [x as i32, 70, 0];
            assert!(!blast_resistant_marker(None, kind.material(), false));
            let (node, data) = imported(kind.id(), &toml::Table::new()).unwrap();
            assert!(is_plain_node(node.component));
            assert_eq!(network_item(kind.id()), Some(kind));
            write_marker(&mut host, pos, data).unwrap();
            let mut marker = || plain_network::read_persisted(&mut host, pos);
            assert!(blast_resistant_marker(marker(), kind.material(), false));
            assert_eq!(
                blast_resistant_marker(marker(), kind.material(), true),
                wither_proof
            );
            assert!(!blast_resistant_marker(marker(), "minecraft:stone", false));
        }
    }

    #[test]
    fn paper_gps_transmitters_and_androids_survive_explosions_but_not_direct_wither_breaks() {
        let devices = [
            ("GPS_TRANSMITTER", true),
            ("GPS_TRANSMITTER_4", true),
            ("PROGRAMMABLE_ANDROID", false),
            ("PROGRAMMABLE_ANDROID_MINER", false),
        ];
        let mut host = FakeHost::new();
        for (x, (id, wall_head)) in devices.into_iter().enumerate() {
            let pos = [x as i32, 70, 0];
            let material = "minecraft:player_head";
            assert!(!blast_resistant_marker(None, material, false));
            let (node, data) = imported(id, &toml::Table::new()).unwrap();
            assert!(!is_plain_node(node.component));
            host.level.block_entity(pos);
            write_marker(&mut host, pos, data).unwrap();
            let mut marker = || {
                NETWORK_STATE
                    .get_existing(&mut host as &mut dyn ServerHost, Holder::BlockEntity(pos))
                    .unwrap()
            };
            assert!(blast_resistant_marker(marker(), material, false));
            assert!(!blast_resistant_marker(marker(), material, true));
            assert!(!blast_resistant_marker(marker(), "minecraft:stone", false));
            assert_eq!(
                blast_resistant_marker(marker(), "minecraft:player_wall_head", false),
                wall_head,
            );
        }
    }

    #[test]
    fn each_cargo_regulator_skips_its_own_configured_number_of_ticks() {
        let manager = node("CARGO_MANAGER");
        let a = [0, 65, 0];
        let b = [30, 65, 0];
        let active = BTreeMap::from([(a, (&manager, 0)), (b, (&manager, 0))]);
        let mut discovery = Discovery::default();
        assert_eq!(discovery.discover(&active, 200, |_| true).len(), 2);
        assert!(!discovery.cargo_due(a, 2));
        assert!(!discovery.cargo_due(b, 2));
        assert!(!discovery.cargo_due(a, 2));
        assert!(discovery.cargo_due(a, 2));
        assert!(!discovery.cargo_due(b, 2));
        assert!(discovery.cargo_due(b, 0));
        assert!(!discovery.cargo_due(b, 2));
    }

    #[test]
    fn paper_transport_recovers_independent_matrix_and_personal_plate_owners() {
        let id = "aaaa0000-1111-2222-3333-444455556666";
        let metadata = toml::Table::from_iter([("owner".into(), toml::Value::String(id.into()))]);
        let mut host = FakeHost::new();
        for (paper_id, material, position) in [
            ("GPS_TELEPORTATION_MATRIX", "minecraft:iron_block", [-1, 65, 15]),
            (
                "GPS_ACTIVATION_DEVICE_PERSONAL",
                "minecraft:stone_pressure_plate",
                [0, 65, 16],
            ),
        ] {
            let (node, data) = imported(paper_id, &metadata).unwrap();
            assert!(matches!(node.family(), Network::Independent));
            assert!(is_plain_node(node.component));
            assert!(accepts_carrier(node.component, material));
            assert_eq!(data.owner, parse_uuid(id));
            write_marker(&mut host, position, data).unwrap();
        }
        let mut reopened = FakeHost::new();
        reopened.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        for position in [[-1, 65, 15], [0, 65, 16]] {
            let data = plain_network::read_persisted(&mut reopened, position).unwrap();
            assert_eq!(data.owner, parse_uuid(id));
        }
        let (shared, data) = imported("GPS_ACTIVATION_DEVICE_SHARED", &toml::Table::new()).unwrap();
        assert!(is_plain_node(shared.component));
        assert!(accepts_carrier(
            shared.component,
            "minecraft:stone_pressure_plate"
        ));
        assert_eq!(data.owner, None);

        let (pylon, data) = imported(GPS_TELEPORTER_PYLON.id(), &toml::Table::new()).unwrap();
        assert!(matches!(pylon.family(), Network::Independent));
        assert!(is_plain_node(pylon.component));
        for carrier in PYLON_CARRIERS {
            assert!(accepts_carrier(pylon.component, carrier));
        }
        assert!(!accepts_carrier(pylon.component, "minecraft:blue_stained_glass"));
        assert_eq!(data.id, GPS_TELEPORTER_PYLON.id());
        assert_eq!(data.owner, None);
    }

    #[test]
    fn underground_gps_details_show_raw_altitude_without_reducing_network_complexity() {
        let mut networks = Networks::default();
        let world = "minecraft:overworld";
        let other = "minecraft:the_nether";
        let positions = [0, 16, 32, 48].map(|x| [x, -40, 0]);
        let mut indexed = BTreeMap::new();
        let mut paid = BTreeMap::new();
        for (pos, id) in positions.into_iter().zip([
            "GPS_TRANSMITTER",
            "GPS_TRANSMITTER_2",
            "GPS_TRANSMITTER_3",
            "GPS_TRANSMITTER_4",
        ]) {
            indexed.insert(pos, node(id));
            paid.insert(pos, (7, geology::transmitter(id).unwrap().strength(pos[1])));
        }
        indexed.insert([64, -40, 0], node("GPS_TRANSMITTER_4"));
        indexed.insert([80, -40, 0], node("GPS_TRANSMITTER_3"));
        paid.insert([80, -40, 0], (8, 500));
        networks.levels.insert(world.into(), Arc::new(indexed));
        networks.gps_signals.insert(world.into(), paid);
        // A second world can have a different tier at exactly the same position.
        networks.levels.insert(
            other.into(),
            Arc::new(BTreeMap::from([
                (positions[0], node("GPS_TRANSMITTER_2")),
                ([16, 125, 0], node("GPS_TRANSMITTER_2")),
            ])),
        );
        networks.gps_signals.insert(
            other.into(),
            BTreeMap::from([(positions[0], (7, 100)), ([16, 125, 0], (7, 600))]),
        );

        let details = |networks: &Networks, owner| {
            networks
                .gps_network(owner)
                .into_iter()
                .map(|(_, _, value)| value.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(networks.gps_complexity(7), 3400);
        assert_eq!(
            details(&networks, 7),
            ["-40", "-60", "-140", "-460", "-60", "600"]
        );
        assert_eq!(details(&networks, 8), ["-140"]);
        assert_eq!(networks.gps_complexity(8), 500);
        networks.unload_level(world);
        assert_eq!(details(&networks, 7), ["-60", "600"]);
        assert_eq!(networks.gps_complexity(7), 700);
        assert!(details(&networks, 8).is_empty());
    }

    #[test]
    fn gps_import_keeps_the_owner_and_complexity_uses_only_its_powered_transmitters() {
        let metadata: toml::Table =
            "owner = \"00000000-0000-0000-0000-000000000002\"\nenergy-charge = \"3\""
                .parse()
                .unwrap();
        let (_, transmitter) = imported("GPS_TRANSMITTER_2", &metadata).unwrap();
        assert_eq!((transmitter.owner, transmitter.charge), (Some(2), 3));
        let codec = NETWORK_STATE.codec.as_ref().unwrap();
        let round_trip = (codec.decode)(&(codec.encode)(&transmitter).unwrap()).unwrap();
        assert_eq!(round_trip.owner, Some(2));

        let mut networks = Networks::default();
        networks.gps_signals.insert(
            "minecraft:overworld".to_owned(),
            BTreeMap::from([([0, 125, 0], (2, 600)), ([1, 125, 0], (1, 600))]),
        );
        networks.gps_signals.insert(
            "minecraft:the_nether".to_owned(),
            BTreeMap::from([([0, 20, 0], (2, 20))]),
        );
        assert_eq!(networks.gps_complexity(2), 620);
        assert_eq!(networks.gps_complexity(1), 600);
        assert_eq!(networks.gps_complexity(3), 0);
        networks.forget_gps_signal("minecraft:overworld", [0, 125, 0]);
        assert_eq!(networks.gps_complexity(2), 20);
        assert_eq!(networks.gps_complexity(1), 600);
        networks.unload_level("minecraft:overworld");
        assert_eq!(networks.gps_complexity(1), 0);
        assert_eq!(networks.gps_complexity(2), 20);
        networks.clear();
        assert_eq!(networks.gps_complexity(2), 0);
    }

    #[test]
    fn a_paper_network_fills_consumers_then_capacitors_then_generator_buffers() {
        let generator = node("LAVA_GENERATOR_2");
        let machine = node("ELECTRIC_FURNACE");
        let capacitor = node("SMALL_CAPACITOR");
        let active = BTreeMap::from([
            ([0, 70, 0], (&generator, 200)),
            ([1, 70, 0], (&capacitor, 0)),
            ([2, 70, 0], (&machine, 0)),
        ]);
        let group: Vec<_> = active.keys().copied().collect();
        assert_eq!(
            capacity_updates(220, &active, &group),
            vec![([2, 70, 0], 64), ([1, 70, 0], 128), ([0, 70, 0], 28)]
        );
    }

    #[test]
    fn paper_world_uuid_breaks_the_tie_between_two_unpowered_consumers() {
        // Paper 26.2 world metadata and Location order from an OpenJDK 25 oracle.
        let uuid = 0x752d5d2e_80e8_4d64_bc4d_4c60790f6bd4;
        let regulator = node("ENERGY_REGULATOR");
        let generator = node("SOLAR_GENERATOR");
        let machine = node("ELECTRIC_FURNACE");
        let root = [9044, 245, 9121];
        let consumer_a = [9043, 245, 9121];
        let consumer_b = [9045, 245, 9121];
        let active = BTreeMap::from([
            (root, (&regulator, 0)),
            ([9044, 246, 9121], (&generator, 0)),
            (consumer_a, (&machine, 0)),
            (consumer_b, (&machine, 0)),
        ]);
        let mut discovery = Discovery::default();
        discovery.set_world_uuid(Some(uuid));
        let groups = discovery.discover(&active, 200, |_| true);
        let consumers = discovery.ordered_members(root, Order::Consumer, &groups[0].2);
        assert_eq!(consumers, [consumer_b, consumer_a]);
        let Component::SolarGenerator { day, .. } = generator.component else {
            panic!("fixture must use the stock solar generator");
        };
        assert_eq!(day, 2);
        assert_eq!(capacity_updates(day, &active, &consumers), [(consumer_b, 2)]);
    }

    #[test]
    fn paper_network_caps_supply_and_demand_before_charging_consumers() {
        let first_demand = MAX_NETWORK_POWER - 7;
        let second_demand = 16;
        let supply = add_power(MAX_NETWORK_POWER - 11, 99);
        let demand = add_power(first_demand, second_demand);
        assert_eq!(supply, MAX_NETWORK_POWER);
        assert_eq!(demand, MAX_NETWORK_POWER);

        // One large fixture stands in for the other receivers ahead in the net.
        let mut large_receiver = node("GPS_TRANSMITTER_4");
        large_receiver.component = Component::GpsTransmitter {
            capacity: first_demand,
        };
        let small_receiver = node("GPS_TRANSMITTER");
        let first = [2, 70, 0];
        let second = [3, 70, 0];
        let active = BTreeMap::from([(first, (&large_receiver, 0)), (second, (&small_receiver, 0))]);
        assert_eq!(
            capacity_updates(supply, &active, &[first, second]),
            [(first, first_demand), (second, 7)]
        );
    }

    #[test]
    fn paper_network_edges_are_axial_and_terminals_do_not_relay() {
        let manager = node("CARGO_MANAGER");
        let relay = node("CARGO_NODE");
        let input = node("CARGO_NODE_INPUT");
        let output = node("CARGO_NODE_OUTPUT");
        let active = BTreeMap::from([
            ([0, 70, 0], (&manager, 0)),
            ([6, 70, 0], (&relay, 0)),
            ([6, 70, 6], (&input, 0)),
            ([6, 70, 5], (&output, 0)),
            ([6, 70, 12], (&output, 0)),
            ([1, 70, 1], (&output, 0)),
        ]);
        let groups = Discovery::default().discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].1 == Network::Cargo);
        assert_eq!(
            groups[0].2,
            [[0, 70, 0], [6, 70, 0], [6, 70, 5], [6, 70, 6]]
        );
    }

    #[test]
    fn paper_network_discovery_counts_queued_air_and_never_caps_membership() {
        let regulator = node("ENERGY_REGULATOR");
        let connector = node("ENERGY_CONNECTOR");
        let capacitor = node("SMALL_CAPACITOR");
        let root = [0, 70, 0];
        let relay = [1, 70, 0];
        let target = [8, 70, 0];
        let mut active = BTreeMap::from([(root, (&regulator, 0)), (relay, (&connector, 0))]);
        active.insert(target, (&capacitor, 0));
        let mut discovery = Discovery::default();
        for _ in 0..7 {
            assert_eq!(discovery.discover(&active, 1, |_| true)[0].2, [root]);
        }
        assert_eq!(discovery.discover(&active, 1, |_| true)[0].2, [root, relay]);
        active.insert(target, (&capacitor, 17));
        for _ in 0..35 {
            assert_eq!(discovery.discover(&active, 1, |_| true)[0].2, [root, relay]);
        }
        assert_eq!(discovery.discover(&active, 1, |_| true)[0].2, [root, relay, target]);
        active.remove(&relay);
        assert_eq!(discovery.discover(&active, 200, |_| true)[0].2, [root]);
        active.insert(relay, (&connector, 0));
        assert_eq!(discovery.discover(&active, 200, |_| true)[0].2, [root, relay, target]);
    }

    #[test]
    fn capacitor_supply_is_stored_in_capacity_order_without_overflow() {
        let first = node("SMALL_CAPACITOR");
        let second = node("MEDIUM_CAPACITOR");
        let a = [1, 70, 3];
        let b = [3, 70, 3];
        let active = BTreeMap::from([(a, (&first, 120)), (b, (&second, 2))]);
        assert_eq!(
            capacity_updates(142, &active, &[a, b]),
            vec![(a, 128), (b, 14)]
        );
        assert_eq!(
            capacity_updates(MAX_NETWORK_POWER, &active, &[a, b]),
            vec![(a, 128), (b, 512)]
        );
    }

    #[test]
    fn solar_night_option_is_independent_of_sky_light_in_the_other_dimensions() {
        let advanced = [128, 64];
        assert_eq!(solar_power(true, false, [32, 0], true, || panic!()), 0);
        for dimension in ["minecraft:the_nether", "minecraft:the_end", "import:custom"] {
            let normal = solar_uses_daylight(dimension, || Some("import:custom".into()));
            assert!(!normal);
            assert_eq!(solar_power(normal, true, advanced, false, || panic!()), 0);
            assert_eq!(solar_power(normal, true, advanced, true, || panic!()), 64);
            assert_eq!(solar_power(normal, false, advanced, true, || panic!()), 64);
            for day in [2, 8, 32] {
                assert_eq!(solar_power(normal, true, [day, 0], true, || panic!()), 0);
            }
        }
        assert_eq!(solar_power(true, true, advanced, true, || true), 128);
        assert_eq!(solar_power(true, false, advanced, false, || true), 64);
        assert_eq!(solar_power(true, false, advanced, true, || false), 0);
    }

    #[test]
    fn saved_solar_requires_the_setting_and_a_known_non_normal_environment() {
        assert!(!uses_saved_solar("import:unknown", false, || panic!()));
        assert!(!uses_saved_solar("import:unknown", true, || None));
        assert!(!uses_saved_solar("minecraft:overworld", true, || panic!()));
        assert!(!uses_saved_solar("minecraft:the_nether", false, || panic!()));
        assert!(uses_saved_solar("minecraft:the_nether", true, || panic!()));
        assert!(uses_saved_solar("minecraft:the_end", true, || panic!()));
        assert!(!uses_saved_solar("import:normal", true, || {
            Some("minecraft:overworld".into())
        }));
        assert!(uses_saved_solar("import:end", true, || {
            Some("minecraft:the_end".into())
        }));
    }

    #[test]
    fn cold_verified_solar_charges_a_capacitor_without_storing_energy_itself() {
        use mod_api::{SavedBlock, SavedBlockReadError};

        let root = [15, 70, 0];
        let capacitor = [14, 70, 0];
        let solar = [21, 70, 0];
        let lower_tier = [19, 70, 0];
        let (generator, marker) = imported("SOLAR_GENERATOR_4", &toml::Table::new()).unwrap();
        let nodes = BTreeMap::from([
            (root, node("ENERGY_REGULATOR")),
            (capacitor, node("SMALL_CAPACITOR")),
            (solar, generator),
            (lower_tier, node("SOLAR_GENERATOR_3")),
        ]);
        let active = BTreeMap::from([
            (root, (&nodes[&root], 0)),
            (capacitor, (&nodes[&capacitor], 0)),
        ]);
        let mut discovery = Discovery::default();
        let mut sources = SavedNetworkNodes::default();
        let is_loaded = |pos: Position| pos[0] < 16;
        let generators = |discovery: &mut Discovery, connected: &BTreeMap<_, _>| {
            let groups = discovery.discover(connected, 200, |pos| nodes.contains_key(&pos));
            let (start, family, members) = &groups[0];
            assert_eq!(*start, root);
            assert!(*family == Network::Energy);
            discovery.ordered_members(root, Order::Generator, members)
        };
        for (budget, error) in [
            (0, SavedBlockReadError::Busy),
            (1, SavedBlockReadError::Busy),
            (1, SavedBlockReadError::ReadFailed),
        ] {
            let mut connected = active.clone();
            let mut reads = 0;
            sources.connect(
                &nodes, &mut connected, budget, generates_at_night, is_loaded, |pos| {
                    assert_eq!(pos, solar);
                    reads += 1;
                    Err(error)
                },
            );
            assert_eq!(reads, usize::from(budget > 0));
            assert!(generators(&mut discovery, &connected).is_empty());
        }

        let codec = NETWORK_STATE.codec.as_ref().unwrap();
        let mut connected = active.clone();
        sources.connect(
            &nodes, &mut connected, 1, generates_at_night, is_loaded, |pos| {
                assert_eq!(pos, solar);
                Ok(Some(SavedBlock {
                    block: "minecraft:daylight_detector".into(),
                    attachment: Some((codec.encode)(&marker).unwrap()),
                }))
            },
        );
        assert_eq!(generators(&mut discovery, &connected), [solar]);
        for (prior, expected) in [(0, 64), (64, 128), (128, 128)] {
            let mut connected = active.clone();
            connected.get_mut(&capacitor).unwrap().1 = prior;
            sources.connect(
                &nodes, &mut connected, 0, generates_at_night, is_loaded, |_| panic!(),
            );
            let (generator, stored) = connected[&solar];
            assert_eq!(stored, 0);
            let Component::SolarGenerator { day, night } = generator.component else {
                panic!("the connected device should be solar");
            };
            let output = solar_power(false, false, [day, night], true, || panic!());
            let updates = capacity_updates(prior + output, &connected, &[solar, capacitor]);
            if prior == expected {
                assert!(updates.is_empty());
            } else {
                assert_eq!(updates, [(capacitor, expected)]);
            }
        }

        let wrong_marker = imported("SOLAR_GENERATOR_3", &toml::Table::new()).unwrap().1;
        for (block, attachment) in [
            ("minecraft:daylight_detector", None),
            (
                "minecraft:daylight_detector",
                Some((codec.encode)(&wrong_marker).unwrap()),
            ),
            ("minecraft:stone", Some((codec.encode)(&marker).unwrap())),
        ] {
            sources.forget_column([1, 0]);
            let mut connected = active.clone();
            sources.connect(
                &nodes, &mut connected, 1, generates_at_night, is_loaded, |pos| {
                    assert_eq!(pos, solar);
                    Ok(Some(SavedBlock {
                        block: block.into(),
                        attachment: attachment.clone(),
                    }))
                },
            );
            assert!(generators(&mut discovery, &connected).is_empty());
        }
    }

    #[test]
    fn solar_power_in_a_named_overworld_type_uses_its_time_and_sky() {
        let normal = solar_uses_daylight("import:normal", || Some("minecraft:overworld".into()));
        assert!(normal);
        assert!(solar_uses_daylight("minecraft:overworld", || panic!()));
        assert!(!solar_uses_daylight("minecraft:the_nether", || panic!()));
        assert!(!solar_uses_daylight("minecraft:the_end", || panic!()));
        let nether = solar_uses_daylight("import:nether", || Some("minecraft:the_nether".into()));
        assert!(!nether);
        assert!(!solar_uses_daylight("import:unavailable", || None));

        for (sun, moon) in [(2, 0), (8, 0), (32, 0), (128, 64)] {
            for other_dimensions in [false, true] {
                assert_eq!(
                    solar_power(normal, true, [sun, moon], other_dimensions, || true),
                    sun
                );
                assert_eq!(
                    solar_power(normal, false, [sun, moon], other_dimensions, || true),
                    moon
                );
                assert_eq!(
                    solar_power(normal, true, [sun, moon], other_dimensions, || false),
                    0
                );
            }
        }
    }

    #[test]
    fn charge_reaches_machine_buffers_before_remaining_power_returns_to_capacitors() {
        let furnace = node("ELECTRIC_FURNACE");
        let capacitor = node("SMALL_CAPACITOR");
        let powered = [2, 70, 0];
        let stored = [1, 70, 0];
        let active = BTreeMap::from([(stored, (&capacitor, 70)), (powered, (&furnace, 32))]);
        assert_eq!(
            capacity_updates(75, &active, &[stored, powered]),
            vec![(powered, 64), (stored, 43)]
        );
    }

    #[test]
    fn filter_stacks_round_trip_named_material_and_components() {
        let mut host = FakeHost::new();
        let stone = crate::items::Kind::Vanilla("minecraft:stone");
        host.registries
            .resolve_items([Identifier::parse(stone.id()).unwrap()])
            .unwrap();
        let mut stack = stone.stack(&host, 2).unwrap();
        stack
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Marked".into()),
            )]))
            .unwrap();
        assert_eq!(
            read_stack(
                &stack.to_nbt(&host).unwrap(),
                |id| cargo_topology::item_key(&host, id)
            ),
            Some(stack)
        );
    }
}
