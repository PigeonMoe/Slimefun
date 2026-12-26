// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use mod_api::{
    AttachmentCodec, AttachmentForm, AttachmentPolicy, AttachmentType, AttachmentWrite,
    BlockDropsEvent, BlockEntityRef, BlockPart, BlockUpdateFlags, CanDropFromExplosionEvent,
    Compound, Holder, Host, HostTransaction, ITEMS, Identifier, ItemDrop, ItemKey,
    ItemPlace, ItemResource, ItemStack, LevelHost, LevelRef, MenuClosedEvent, MenuReplace,
    MenuSlotPlace, OnBlockExplodedEvent, OnMobBlockBreakEvent, PlayerRef, ResourceHandler,
    ServerHost, Tag, Text, Transaction,
};

use crate::recipes::{
    BETTER_ELECTRIC_FURNACE_RESEARCH, BETTER_HEATED_PRESSURE_CHAMBER_RESEARCH, CRUSHING, DOUBLING,
    ELECTRIC_FURNACES_RESEARCH, ELECTRIC_ORE_GRINDING_RESEARCH, GRINDING,
    HEATED_PRESSURE_CHAMBER_RESEARCH, HIGH_TIER_ELECTRIC_INGOT_MACHINES_RESEARCH,
    MEDIUM_TIER_ELECTRIC_INGOT_MACHINES_RESEARCH, Research, SingleRecipe, Stack, WASHER_DUSTS,
    paper_smeltery_recipes,
};
use crate::{
    advanced_processing,
    electric_processing::{self, Family, MachineSpec},
    fuel_generators::{self, Generator, TagFuels},
    geo_deposits::{self, Mining, Resource},
    geology,
    gold_pan::PANS,
    guide::Guide,
    items::{
        COPPER_DUST, GOLD_DUST, GOLD_PAN, Kind, PULVERIZED_ORE, PURE_ORE_CLUSTER, SALT, SIFTED_ORE,
    },
    machine::{Settings, makeshift_recipe},
    network_runtime,
    operation_events::FinishedOperation,
    random::Rolls,
    research,
};

#[path = "animal_machines.rs"]
pub(crate) mod animal_machines;
#[path = "assemblers.rs"]
pub(crate) mod assemblers;
#[path = "charging_bench.rs"]
pub(crate) mod charging_bench;
#[path = "crop_growth.rs"]
pub(crate) mod crop_growth;
#[path = "experience_collector.rs"]
pub(crate) mod experience_collector;
#[path = "fluid_pump.rs"]
pub(crate) mod fluid_pump;
#[path = "produce_collector.rs"]
pub(crate) mod produce_collector;
#[path = "reactors.rs"]
pub(crate) mod reactors;
#[path = "tree_growth.rs"]
pub(crate) mod tree_growth;

type Position = [i32; 3];
const SLOTS: [&str; 8] = ["19", "20", "24", "25", "10", "11", "28", "29"];
const STANDARD_SLOT_COUNT: usize = 4;
pub(crate) const SMELTERY_INPUT: [usize; 6] = [4, 5, 0, 1, 6, 7];
const INPUT: [usize; 2] = [0, 1];
const OUTPUT: [usize; 2] = [2, 3];
const PENDING: &str = "pending";
const REMAINING: &str = "remaining";
const TOTAL: &str = "total";
const OPERATION_INGREDIENTS: &str = "ingredients";
const OPERATION_MACHINE: &str = "machine_id";
const RETURNS_BUCKET: &str = "returns_bucket";
const FUEL_DISPLAY_REMAINING: &str = "fuel_display_remaining";
const IMPORT: &str = "paper_inventory_import";
const RUNNING: &str = "has_machine_operation";
const OPERATION_GENERATION: &str = "generation";
const OPERATION_FIELDS: [&str; 10] = [
    PENDING,
    REMAINING,
    TOTAL,
    OPERATION_INGREDIENTS,
    OPERATION_MACHINE,
    RETURNS_BUCKET,
    FUEL_DISPLAY_REMAINING,
    reactors::OPERATION,
    reactors::FINAL_WATER,
    reactors::PORT_RESTOCK_ROUND,
];
const MENU_SLOTS: [usize; 8] = [19, 20, 24, 25, 10, 11, 28, 29];
const BACKGROUND: &[usize] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 13, 31, 36, 37, 38, 39, 40, 41, 42, 43, 44,
];
const INPUT_BORDER: &[usize] = &[9, 10, 11, 12, 18, 21, 27, 28, 29, 30];
const OUTPUT_BORDER: &[usize] = &[14, 15, 16, 17, 23, 26, 32, 33, 34, 35];
const SMELTERY_BACKGROUND: &[usize] = &[4, 5, 6, 7, 8, 13, 31, 40, 41, 42, 43, 44];
const SMELTERY_INPUT_BORDER: &[usize] = &[0, 1, 2, 3, 9, 12, 18, 21, 27, 30, 36, 37, 38, 39];

static INVENTORY: AttachmentType<Compound> = AttachmentType {
    namespace: "slimefun",
    name: "electric_furnace",
    default: Compound::new,
    codec: Some(AttachmentCodec {
        encode: |value| Ok(value.clone()),
        decode: |value| Ok(value.clone()),
    }),
    copy_on_death: false,
    sync: false,
};

pub(crate) static PLAIN_INVENTORIES: AttachmentType<Compound> = AttachmentType {
    namespace: "slimefun",
    name: "machine_positions",
    default: Compound::new,
    codec: Some(AttachmentCodec {
        encode: |value| Ok(value.clone()),
        decode: |value| Ok(value.clone()),
    }),
    copy_on_death: false,
    sync: false,
};

#[derive(Clone, Copy)]
struct Storage {
    level: LevelRef,
    pos: Position,
    plain: bool,
    fuel_generator: Option<&'static str>,
}

fn position_key([x, y, z]: Position) -> String {
    format!("{x},{y},{z}")
}

fn chunk_pos([x, _, z]: Position) -> [i32; 2] {
    [x.div_euclid(16), z.div_euclid(16)]
}

#[derive(Clone, Copy)]
pub(crate) struct ElectricMachine {
    id: &'static str,
    carrier: &'static str,
    pub title: &'static str,
    pub cost: u32,
    pub work_ticks: u32,
    research: &'static Research,
    family: RecipeFamily,
    speed: u32,
}

#[derive(Clone, Copy)]
enum RecipeFamily {
    Furnace,
    OreGrinder,
    IngotPulverizer,
    HeatedPressure,
    Processing(&'static MachineSpec),
    Fuel(&'static Generator),
    Advanced(&'static advanced_processing::Machine),
    OilPump,
    GeoMiner,
    FluidPump,
    ExperienceCollector,
    ProduceCollector,
    FeedingMachine,
    Assembler(&'static assemblers::Assembler),
    Reactor(&'static reactors::Reactor),
    ReactorPort,
}

impl RecipeFamily {
    fn menu_refresh_due(self, network_round: bool, regular_refresh: bool) -> bool {
        match self {
            Self::Fuel(_) => network_round,
            _ => regular_refresh,
        }
    }
}

#[derive(Clone, Copy)]
struct Viewer {
    furnace: ElectricMachine,
    storage: Storage,
    entity: Option<BlockEntityRef>,
    window: i32,
    view: ViewState,
}

#[derive(Clone, Copy, PartialEq)]
struct ViewState {
    progress: Option<u32>,
    enchantment_warning: Option<i32>,
    production: bool,
    link: Option<Position>,
    assembler: Option<assemblers::Controls>,
}

impl ViewState {
    fn read(
        host: &mut dyn ServerHost,
        storage: Storage,
        machine: ElectricMachine,
        data: &Compound,
    ) -> Self {
        let mut view = Self {
            progress: displayed_operation(data, machine),
            enchantment_warning: None,
            production: false,
            link: None,
            assembler: matches!(machine.family, RecipeFamily::Assembler(_))
                .then(|| assemblers::Controls::read(data)),
        };
        if view.progress.is_none()
            && let Some(spec) = machine.enchanting()
        {
            let inputs = INPUT.map(|index| stack_in(host, data, index));
            view.enchantment_warning = crate::enchantment_machines::warning(host, spec, &inputs);
        }
        if machine.reactor_menu() {
            view.link = reactors::link(host, storage.level, storage.pos, machine);
            if let RecipeFamily::Reactor(spec) = machine.family {
                view.progress = reactors::progress(data, spec).map(|(progress, _)| progress);
                view.production =
                    network_runtime::reactor_production(host, storage.level, storage.pos)
                        .unwrap_or(false);
            }
        }
        view
    }

    fn items(
        self,
        host: &dyn Host,
        data: &Compound,
        machine: ElectricMachine,
    ) -> Vec<Option<ItemStack>> {
        let mut items = menu_items(host, data, machine);
        if let Some(limit) = self.enchantment_warning
            && let Some(item) = crate::enchantment_machines::warning_item(host, limit)
        {
            items[22] = Some(item);
        }
        if machine.reactor_menu() {
            reactors::decorate_controls(
                host,
                &mut items,
                machine,
                self.production,
                self.link.is_some(),
            );
        }
        items
    }
}

#[derive(Default)]
pub(crate) struct FactoryViewers(Mutex<BTreeMap<u128, Viewer>>);

pub(crate) static VIEWERS: FactoryViewers = FactoryViewers(Mutex::new(BTreeMap::new()));

impl FactoryViewers {
    fn inventory_click(
        host: &mut dyn ServerHost,
        event: &mod_api::MenuClickedEvent,
        viewer: Viewer,
        menu: mod_api::MenuRef,
    ) {
        let Storage { level, pos, .. } = viewer.storage;
        let Some(size) = menu
            .slot_count(host)
            .and_then(|n| n.checked_sub(36))
            .and_then(|n| u32::try_from(n).ok())
        else {
            return;
        };
        let machine = viewer.furnace;
        // These callbacks also run on hosts that dispatch the hotkey or collect
        // event directly. Only the slot that started the click has a handler.
        if matches!(event.mode, 2 | 6)
            && let Ok(slot) = usize::try_from(event.slot)
            && machine.empty_cursor_outputs().any(|output| output == slot)
            && menu.carried(host) != Some(None)
        {
            return;
        }
        let source = |host: &dyn Host, at: u32| {
            let at = at as usize;
            let index = machine.menu_slots().iter().position(|&slot| slot == at)?;
            let block = level.block(host, pos)?;
            if !machine.accepts_carrier(&block.id(host)) {
                return None;
            }
            let expected = machine.backing(block, viewer.storage, viewer.entity, index);
            (menu.slot_backing(host, at) == Some(mod_api::MenuSlotBacking::Place(expected)))
                .then_some(index)
        };
        if matches!(event.mode, 3 | 6) {
            crate::menu_swap::cursor_click(
                host,
                event,
                size,
                None,
                |host, slot| source(host, slot as u32).is_some(),
                |_, _| true,
            );
            return;
        }
        if event.mode == 4 {
            let slot = event.slot as u32;
            if slot >= size || source(host, slot).is_some() {
                crate::menu_swap::throw(host, event, size, None, |_, _| true);
            }
            return;
        }
        crate::menu_swap::quick_swap(host, event, size, None, |host, _, swap| {
            let index = source(host, swap.slot).ok_or(())?;
            let mut data = data_at(host, viewer.storage).ok_or(())?;
            let previous = machine.swap_stack(host, &mut data, index, swap)?;
            save(host, viewer.storage, data)
                .then_some(previous)
                .ok_or(())
        });
    }

    pub fn clicked(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        event: &mod_api::MenuClickedEvent,
    ) {
        let Some(click) = crate::menu_click::classify(event) else {
            return;
        };
        let viewer = self.0.lock().unwrap().get(&event.uuid).copied();
        let Some(viewer) = viewer.filter(|viewer| viewer.window == event.window) else {
            return;
        };
        // Paper routes number keys and F to a button's click handler first.
        // The same slot can be real inventory on a different machine.
        let control = match viewer.furnace.family {
            RecipeFamily::Assembler(_) => matches!(event.slot, 22 | 31),
            RecipeFamily::Reactor(_) => matches!(event.slot, 4 | 49),
            RecipeFamily::ReactorPort => event.slot == 49,
            _ => false,
        };
        if !control && !matches!(event.mode, 2..=4 | 6) {
            return;
        }
        let Some(player) = host.player(event.uuid) else {
            return;
        };
        let Some(menu) = host.menu(event.uuid, event.window) else {
            return;
        };
        let Storage { level, pos, .. } = viewer.storage;
        if player.entity().level(host) != Some(level)
            || network_runtime::factory_identity(host, level, pos).as_deref()
                != Some(viewer.furnace.id)
            || host.block_entity(level, pos) != viewer.entity
            || guide.refuses_activation(host, player, viewer.furnace.id)
        {
            host.close_menu(event.uuid);
            return;
        }
        if host.menu(event.uuid, event.window) != Some(menu) {
            return;
        }
        if !control {
            Self::inventory_click(host, event, viewer, menu);
            return;
        }
        if menu.slot_backing(host, event.slot as usize)
            != Some(mod_api::MenuSlotBacking::Place(MenuSlotPlace::Decoration))
        {
            return;
        }
        if matches!(viewer.furnace.family, RecipeFamily::Assembler(_)) {
            let _ = host.transaction(|host, _| {
                let mut current = data_at(host, viewer.storage).ok_or(())?;
                let next = assemblers::Controls::read(&current)
                    .click(event.slot.into(), i32::from(click.right))
                    .ok_or(())?;
                next.write(&mut current);
                save(host, viewer.storage, current).then_some(()).ok_or(())
            });
        } else if event.slot == 49 {
            if let Some(link) = reactors::link(host, level, pos, viewer.furnace)
                && let Some(id) = network_runtime::factory_identity(host, level, link)
                && !guide.refuses_activation(host, player, &id)
            {
                open(guide, host, player, level, link, None);
            }
        } else if event.slot == 4 && matches!(viewer.furnace.family, RecipeFamily::Reactor(_)) {
            network_runtime::toggle_reactor_focus(host, level, pos);
        }
    }

    pub fn closed(&self, event: &MenuClosedEvent) {
        let mut viewers = self.0.lock().unwrap();
        if viewers
            .get(&event.uuid)
            .is_some_and(|viewer| viewer.window == event.window)
        {
            viewers.remove(&event.uuid);
        }
    }

    pub fn clear(&self) {
        REMOVED_OPERATIONS.lock().unwrap().clear();
        self.0.lock().unwrap().clear();
    }

    pub(crate) fn close_at(&self, host: &mut dyn ServerHost, level: LevelRef, pos: Position) {
        let viewers: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, viewer)| viewer.storage.level == level && viewer.storage.pos == pos)
            .map(|(&uuid, viewer)| (uuid, viewer.window))
            .collect();
        for (uuid, window) in viewers {
            if host.menu(uuid, window).is_some() {
                host.close_menu(uuid);
            }
        }
    }

    fn has_viewer(
        &self,
        host: &mut dyn ServerHost,
        storage: Storage,
        machine: ElectricMachine,
    ) -> bool {
        let viewers: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, viewer)| {
                viewer.storage.level == storage.level
                    && viewer.storage.pos == storage.pos
                    && viewer.furnace.id == machine.id
            })
            .map(|(&uuid, viewer)| (uuid, viewer.window, viewer.entity))
            .collect();
        viewers.into_iter().any(|(uuid, window, entity)| {
            host.block_entity(storage.level, storage.pos) == entity
                && host.menu(uuid, window).is_some()
        })
    }

    pub fn refresh(&self, host: &mut dyn ServerHost, level: LevelRef, network_round: bool) {
        if !level.in_place(host) {
            return;
        }
        let regular_refresh = level.game_time(host).is_some_and(|tick| tick % 10 == 0);
        if !network_round && !regular_refresh {
            return;
        }
        let viewers: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(&uuid, &viewer)| {
                let update = viewer.furnace.family.menu_refresh_due(network_round, regular_refresh);
                (viewer.storage.level == level && (regular_refresh || update))
                    .then_some((uuid, viewer, update))
            })
            .collect();
        for (uuid, viewer, update) in viewers {
            if host.menu(uuid, viewer.window).is_none() {
                self.0.lock().unwrap().remove(&uuid);
                continue;
            }
            let pos = viewer.storage.pos;
            if host.block_entity(level, pos) != viewer.entity
                || network_runtime::factory_identity(host, level, pos).as_deref()
                    != Some(viewer.furnace.id)
            {
                host.close_menu(uuid);
                continue;
            }
            if !update {
                continue;
            }
            let Some(data) = data_at(host, viewer.storage) else {
                continue;
            };
            let view = ViewState::read(host, viewer.storage, viewer.furnace, &data);
            if view == viewer.view {
                continue;
            }
            let items = view.items(host, &data, viewer.furnace);
            if host.menu_set_items(uuid, viewer.window, items).is_ok()
                && let Some(current) = self.0.lock().unwrap().get_mut(&uuid)
                && current.window == viewer.window
            {
                current.view = view;
            }
        }
    }
}

impl ElectricMachine {
    fn enchanting(self) -> Option<&'static advanced_processing::Machine> {
        match self.family {
            RecipeFamily::Advanced(spec)
                if matches!(
                    spec.family,
                    advanced_processing::Family::AutoEnchanter
                        | advanced_processing::Family::AutoDisenchanter
                ) =>
            {
                Some(spec)
            }
            _ => None,
        }
    }

    pub fn for_item(id: &str) -> Option<Self> {
        use RecipeFamily::{Furnace, HeatedPressure, IngotPulverizer, OreGrinder};
        if let Some(assembler) = assemblers::by_id(id) {
            return Some(Self {
                id: assembler.item.id(),
                carrier: assembler.item.material(),
                title: assembler.title,
                cost: assembler.cost,
                work_ticks: 0,
                research: assembler.research,
                family: RecipeFamily::Assembler(assembler),
                speed: 1,
            });
        }
        if let Some(machine) = animal_machines::machine(id) {
            return Some(Self {
                id: machine.item.id(),
                carrier: machine.item.material(),
                title: machine.title,
                cost: machine.cost,
                work_ticks: 0,
                research: machine.research,
                family: RecipeFamily::FeedingMachine,
                speed: 1,
            });
        }
        if let Some(machine) = crop_growth::machine(id) {
            return Some(Self {
                id: machine.item.id(),
                carrier: machine.item.material(),
                title: machine.title,
                cost: machine.cost,
                work_ticks: 0,
                research: machine.research,
                family: RecipeFamily::FeedingMachine,
                speed: 1,
            });
        }
        if id == tree_growth::TREE_GROWTH_ACCELERATOR.id() {
            return Some(Self {
                id: tree_growth::TREE_GROWTH_ACCELERATOR.id(),
                carrier: tree_growth::TREE_GROWTH_ACCELERATOR.material(),
                title: "Tree Growth Accelerator",
                cost: tree_growth::COST,
                work_ticks: 0,
                research: &tree_growth::RESEARCH,
                family: RecipeFamily::FeedingMachine,
                speed: 1,
            });
        }
        if id == produce_collector::PRODUCE_COLLECTOR.id() {
            return Some(Self {
                id: produce_collector::PRODUCE_COLLECTOR.id(),
                carrier: produce_collector::PRODUCE_COLLECTOR.material(),
                title: "Produce Collector",
                cost: produce_collector::COST,
                work_ticks: produce_collector::WORK_TICKS,
                research: &produce_collector::RESEARCH,
                family: RecipeFamily::ProduceCollector,
                speed: 1,
            });
        }
        if id == experience_collector::XP_COLLECTOR.id() {
            return Some(Self {
                id: experience_collector::XP_COLLECTOR.id(),
                carrier: experience_collector::XP_COLLECTOR.material(),
                title: "EXP Collector",
                cost: experience_collector::COST,
                work_ticks: 0,
                research: &experience_collector::RESEARCH,
                family: RecipeFamily::ExperienceCollector,
                speed: 1,
            });
        }
        if let Some(spec) = reactors::reactor(id) {
            return Some(Self {
                id: spec.item.id(),
                carrier: spec.item.material(),
                title: spec.title,
                cost: 0,
                work_ticks: 0,
                research: spec.research,
                family: RecipeFamily::Reactor(spec),
                speed: 1,
            });
        }
        if id == reactors::REACTOR_ACCESS_PORT.id() {
            return Some(Self {
                id: reactors::REACTOR_ACCESS_PORT.id(),
                carrier: reactors::REACTOR_ACCESS_PORT.material(),
                title: "&2Reactor Access Port",
                cost: 0,
                work_ticks: 0,
                research: &reactors::ACCESS_RESEARCH,
                family: RecipeFamily::ReactorPort,
                speed: 1,
            });
        }
        if let Some(spec) = fuel_generators::generator(id) {
            return Some(Self {
                id: spec.item.id(),
                carrier: spec.item.material(),
                title: spec.title,
                cost: 0,
                work_ticks: 0,
                research: spec.research,
                family: RecipeFamily::Fuel(spec),
                speed: 1,
            });
        }
        if id == "OIL_PUMP" {
            return Some(Self {
                id: geology::OIL_PUMP.id(),
                carrier: geology::OIL_PUMP.material(),
                title: "&4Oil Pump",
                cost: geology::PUMP_COST,
                work_ticks: geology::PUMP_WORK_TICKS,
                research: &geology::OIL,
                family: RecipeFamily::OilPump,
                speed: 1,
            });
        }
        if id == geology::GEO_MINER.id() {
            return Some(Self {
                id: geology::GEO_MINER.id(),
                carrier: geology::GEO_MINER.material(),
                title: "GEO Miner",
                cost: geology::MINER_COST,
                work_ticks: geology::MINER_WORK_TICKS,
                research: &geology::MINER,
                family: RecipeFamily::GeoMiner,
                speed: 1,
            });
        }
        if id == fluid_pump::FLUID_PUMP.id() {
            return Some(Self {
                id: fluid_pump::FLUID_PUMP.id(),
                carrier: fluid_pump::FLUID_PUMP.material(),
                title: "Fluid Pump",
                cost: fluid_pump::COST,
                work_ticks: 0,
                research: &fluid_pump::RESEARCH,
                family: RecipeFamily::FluidPump,
                speed: 1,
            });
        }
        if let Some(spec) = advanced_processing::machine(id) {
            return Some(Self {
                id: spec.item.id(),
                carrier: spec.item.material(),
                title: spec.title,
                cost: spec.cost,
                work_ticks: 0,
                research: spec.research,
                family: RecipeFamily::Advanced(spec),
                speed: spec.speed,
            });
        }
        if let Some(spec) = electric_processing::machine(id) {
            return Some(Self {
                id: spec.item.id(),
                carrier: spec.item.material(),
                title: spec.title,
                cost: spec.cost,
                work_ticks: if matches!(spec.family, Family::IngotFactory) {
                    16 / spec.speed
                } else {
                    0
                },
                research: spec.research,
                family: RecipeFamily::Processing(spec),
                speed: spec.speed,
            });
        }
        let item = crate::items::network_item(id)?;
        let id = item.id();
        let (title, cost, work_ticks, research, family) = match id {
            "ELECTRIC_FURNACE" => (
                "Electric Furnace",
                2,
                8,
                &ELECTRIC_FURNACES_RESEARCH,
                Furnace,
            ),
            "ELECTRIC_FURNACE_2" => (
                "Electric Furnace - II",
                3,
                4,
                &BETTER_ELECTRIC_FURNACE_RESEARCH,
                Furnace,
            ),
            "ELECTRIC_FURNACE_3" => (
                "Electric Furnace - III",
                5,
                2,
                &BETTER_ELECTRIC_FURNACE_RESEARCH,
                Furnace,
            ),
            "ELECTRIC_ORE_GRINDER" => (
                "Electric Ore Grinder",
                6,
                8,
                &ELECTRIC_ORE_GRINDING_RESEARCH,
                OreGrinder,
            ),
            "ELECTRIC_ORE_GRINDER_2" => (
                "Electric Ore Grinder (II)",
                15,
                2,
                &MEDIUM_TIER_ELECTRIC_INGOT_MACHINES_RESEARCH,
                OreGrinder,
            ),
            "ELECTRIC_ORE_GRINDER_3" => (
                "Electric Ore Grinder (III)",
                45,
                0,
                &HIGH_TIER_ELECTRIC_INGOT_MACHINES_RESEARCH,
                OreGrinder,
            ),
            "ELECTRIC_INGOT_PULVERIZER" => (
                "Electric Ingot Pulverizer",
                7,
                6,
                &ELECTRIC_ORE_GRINDING_RESEARCH,
                IngotPulverizer,
            ),
            "HEATED_PRESSURE_CHAMBER" => (
                "Heated Pressure Chamber",
                5,
                0,
                &HEATED_PRESSURE_CHAMBER_RESEARCH,
                HeatedPressure,
            ),
            "HEATED_PRESSURE_CHAMBER_2" => (
                "Heated Pressure Chamber - II",
                22,
                0,
                &BETTER_HEATED_PRESSURE_CHAMBER_RESEARCH,
                HeatedPressure,
            ),
            _ => return None,
        };
        // Paper's MachineRecipe doubles recipe seconds, then AContainer divides by speed.
        Some(Self {
            id,
            carrier: item.material(),
            title,
            cost,
            work_ticks,
            research,
            family,
            speed: if id == "HEATED_PRESSURE_CHAMBER_2" {
                5
            } else {
                1
            },
        })
    }

    fn accepts_carrier(self, block: &str) -> bool {
        block == self.carrier
            || (self.carrier == "minecraft:player_head" && block == "minecraft:player_wall_head")
    }

    fn withstands_explosions(self) -> bool {
        // Paper's AbstractEntityAssembler registers a non-explodable block break handler.
        matches!(self.family, RecipeFamily::Assembler(_))
    }

    pub(crate) fn is_smeltery(self) -> bool {
        matches!(self.family, RecipeFamily::Advanced(spec) if spec.family == advanced_processing::Family::Smeltery)
    }

    fn slot_count(self) -> usize {
        self.menu_slots().len()
    }

    fn reactor_menu(self) -> bool {
        matches!(
            self.family,
            RecipeFamily::Reactor(_) | RecipeFamily::ReactorPort
        )
    }

    pub(crate) fn paper_control(self, host: &dyn Host, slot: u32, stack: &ItemStack) -> bool {
        (self.reactor_menu() && reactors::paper_control(host, self, slot, stack))
            || (matches!(self.family, RecipeFamily::Assembler(_))
                && assemblers::paper_control(host, slot, stack))
    }

    fn menu_title(self, guide: &Guide) -> Text {
        match self.family {
            RecipeFamily::Assembler(spec) => assemblers::menu_title(spec),
            RecipeFamily::OilPump => guide.server_item_menu_title(self.id, self.title),
            RecipeFamily::Reactor(_) | RecipeFamily::ReactorPort => {
                crate::hologram_projector::colored_label(self.title)
            }
            _ => Text::literal(self.title),
        }
    }

    fn menu_slots(self) -> &'static [usize] {
        if matches!(self.family, RecipeFamily::Assembler(_)) {
            return assemblers::MENU_SLOTS;
        }
        if matches!(self.family, RecipeFamily::ExperienceCollector) {
            return experience_collector::MENU_SLOTS;
        }
        if self.feeding_menu() {
            return tree_growth::MENU_SLOTS;
        }
        if self.reactor_menu() {
            return reactors::SLOTS;
        }
        if matches!(self.family, RecipeFamily::GeoMiner) {
            return geology::MINER_OUTPUT;
        }
        let count = if self.is_smeltery() {
            SLOTS.len()
        } else {
            STANDARD_SLOT_COUNT
        };
        &MENU_SLOTS[..count]
    }

    fn backing(
        self,
        block: mod_api::BlockKey,
        storage: Storage,
        entity: Option<BlockEntityRef>,
        slot: usize,
    ) -> MenuSlotPlace {
        let allow_insert = self.input_slot(slot);
        match entity {
            Some(entity) => MenuSlotPlace::BlockEntityItems {
                entity,
                slot,
                allow_insert,
            },
            None => MenuSlotPlace::BlockItems {
                level: storage.level,
                pos: storage.pos,
                expected_block: block,
                slot,
                allow_insert,
            },
        }
    }

    fn swap_stack(
        self,
        host: &dyn Host,
        data: &mut Compound,
        index: usize,
        swap: crate::menu_swap::StorageSwap<'_>,
    ) -> Result<Option<ItemStack>, ()> {
        let key = *self.slot_keys().get(index).ok_or(())?;
        let old = checked_slot(host, data, key)?;
        let incoming = swap.checked_incoming(host, old.as_ref())?;
        if let Some(stack) = &incoming
            && (!self.input_slot(index)
                || stack.count() > max_stack(host, &ItemResource::of(stack)))
        {
            return Err(());
        }
        write_slot(host, data, key, incoming)
            .then_some(old)
            .ok_or(())
    }

    // ChestMenuUtils.getDefaultOutputHandler is distinct from the storage's
    // insertion policy. ExpCollector and both reactor menus omit the handler.
    fn empty_cursor_outputs(self) -> impl Iterator<Item = usize> {
        let guarded =
            !self.reactor_menu() && !matches!(self.family, RecipeFamily::ExperienceCollector);
        self.menu_slots()
            .iter()
            .enumerate()
            .filter_map(move |(index, &slot)| (guarded && !self.input_slot(index)).then_some(slot))
    }

    fn input_slot(self, index: usize) -> bool {
        if matches!(self.family, RecipeFamily::Assembler(_)) {
            return index < assemblers::MENU_SLOTS.len();
        }
        if matches!(
            self.family,
            RecipeFamily::ExperienceCollector | RecipeFamily::GeoMiner
        ) {
            return false;
        }
        if self.feeding_menu() {
            return index < tree_growth::MENU_SLOTS.len();
        }
        if self.reactor_menu() {
            return index < 6;
        }
        !OUTPUT.contains(&index)
    }

    fn feeding_menu(self) -> bool {
        matches!(self.family, RecipeFamily::FeedingMachine)
    }

    fn slot_keys(self) -> &'static [&'static str] {
        if matches!(self.family, RecipeFamily::GeoMiner) {
            geology::MINER_SLOT_KEYS
        } else {
            &SLOTS
        }
    }

    fn storage(self, level: LevelRef, pos: Position) -> Storage {
        Storage {
            level,
            pos,
            plain: network_runtime::is_plain_carrier(self.carrier),
            fuel_generator: network_runtime::has_authoritative_menu(self.id).then_some(self.id),
        }
    }
}

const ENTITY_CARRIERS: [&str; 5] = [
    "minecraft:furnace",
    "minecraft:smoker",
    "minecraft:enchanting_table",
    "minecraft:player_head",
    "minecraft:player_wall_head",
];

pub(crate) fn register(registrar: &mut dyn mod_api::Registrar) {
    animal_machines::register(registrar);
    tree_growth::register(registrar);
    for material in ENTITY_CARRIERS
        .into_iter()
        .chain(network_runtime::PLAIN_CARRIERS.iter().copied())
    {
        let block = registrar.block_key(material);
        registrar.block_part(block, MachineDestruction);
        registrar.block_capability_before_game(&ITEMS, &block, move |level, pos, _, _, entity, offer| {
            let plain = network_runtime::is_plain_carrier(material);
            if plain == entity.is_some() {
                return;
            }
            let Some(dimension) = level.dimension_name() else { return };
            let Some(machine) = network_runtime::saved_factory_identity(level, &dimension, pos, material)
                .and_then(|id| placed_machine(&id, material))
            else { return };
            offer.offer(move |_, at| Box::new(MachineInventory {
                storage: machine.storage(at.level, at.pos),
                slot_keys: machine.slot_keys(),
                // A sided lookup must also mask the backing vanilla inventory.
                size: if at.side.is_none() { machine.slot_count() } else { 0 },
            }));
        });
    }
}

pub(crate) fn open(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Position,
    held: Option<&ItemStack>,
) -> bool {
    // Paper leaves the held item to vanilla when a player uses it while sneaking.
    if held.is_some() && player.entity().is_shift_key_down(host) == Some(true) {
        return false;
    }
    let Some(furnace) = network_runtime::factory_identity(host, level, pos)
        .and_then(|id| ElectricMachine::for_item(&id))
    else {
        return false;
    };
    if !research::can_use(host, player, furnace.research) {
        let message = format!(
            "Unlock this research with /sf research {}.",
            furnace.research.id
        );
        let _ = player.tell(host, Text::literal(message));
        return true;
    }
    if guide.refuses_device_interaction(host, player, pos, furnace.id) {
        return true;
    }
    if matches!(furnace.family, RecipeFamily::OilPump) {
        if !Resource::Oil.enabled() {
            let _ = player.tell(
                host,
                Text::literal("The Oil GEO resource has been disabled."),
            );
            return true;
        }
        match geo_deposits::supply(host, level, pos, Resource::Oil) {
            Ok(Some(_)) => {}
            Ok(None) => {
                let language = guide.player_language(host, player);
                let _ = player.tell(host, guide.prefixed_message(language.geo_scan_required()));
                return true;
            }
            Err(message) => {
                let _ = player.tell(host, Text::literal(message));
                return true;
            }
        }
    }
    let storage = furnace.storage(level, pos);
    let Some(data) = data_at(host, storage) else {
        return true;
    };
    let Some(block) = host.block_key(furnace.carrier) else {
        return true;
    };
    let entity = host.block_entity(level, pos);
    let view = ViewState::read(host, storage, furnace, &data);
    let items = view.items(host, &data, furnace);
    let rows = (items.len() / 9) as u8;
    let title = furnace.menu_title(guide);
    let opened = match entity {
        Some(entity) if !storage.plain => host.open_block_inventory_menu(
            player,
            entity,
            rows,
            title,
            items,
            MenuReplace::CloseFirst,
        ),
        None if storage.plain => host.open_inventory_menu_at(
            player,
            level,
            pos,
            rows,
            title,
            items,
            MenuReplace::CloseFirst,
        ),
        _ => return true,
    };
    if let Ok(Some(window)) = opened {
        let mut backing = vec![MenuSlotPlace::Decoration; usize::from(rows) * 9];
        for (slot, &menu_slot) in furnace.menu_slots().iter().enumerate() {
            backing[menu_slot] = furnace.backing(block, storage, entity, slot);
        }
        let outputs: Vec<_> = furnace.empty_cursor_outputs().collect();
        let bound = if outputs.is_empty() {
            player.back_mod_menu_slots(host, window, backing)
        } else {
            player.back_mod_menu_slots_with_empty_cursor(host, window, backing, outputs)
        };
        if bound.is_err() {
            host.close_menu(player.uuid());
        } else {
            VIEWERS.0.lock().unwrap().insert(
                player.uuid(),
                Viewer {
                    furnace,
                    storage,
                    entity,
                    window,
                    view,
                },
            );
        }
    }
    true
}

fn remaining(data: &Compound) -> Option<u32> {
    nonnegative_tick(data, REMAINING)
}

fn nonnegative_tick(data: &Compound, field: &str) -> Option<u32> {
    match data.get(&field.into()) {
        Some(Tag::Int(value @ 0..)) => Some(*value as u32),
        _ => None,
    }
}

fn displayed_operation(data: &Compound, machine: ElectricMachine) -> Option<u32> {
    if matches!(machine.family, RecipeFamily::Fuel(_)) {
        nonnegative_tick(data, FUEL_DISPLAY_REMAINING)
    } else {
        remaining(data)
    }
}

fn menu_items(
    host: &dyn Host,
    data: &Compound,
    furnace: ElectricMachine,
) -> Vec<Option<ItemStack>> {
    if furnace.reactor_menu() {
        return reactors::menu_items(host, data, furnace);
    }
    if let RecipeFamily::Assembler(spec) = furnace.family {
        return assemblers::menu(host, data, spec);
    }
    let small_menu_pane = match furnace.family {
        RecipeFamily::ExperienceCollector => Some("minecraft:purple_stained_glass_pane"),
        RecipeFamily::FeedingMachine => Some("minecraft:cyan_stained_glass_pane"),
        _ => None,
    };
    if let Some(pane) = small_menu_pane {
        let mut items = vec![display_item(host, pane, " "); 27];
        for (index, &slot) in furnace.menu_slots().iter().enumerate() {
            items[slot] = stack_in(host, data, index);
        }
        return items;
    }
    if matches!(furnace.family, RecipeFamily::GeoMiner) {
        let mut items = vec![None; 54];
        for (slots, material) in [
            (geology::MINER_BORDER, "minecraft:gray_stained_glass_pane"),
            (
                geology::MINER_OUTPUT_BORDER,
                "minecraft:orange_stained_glass_pane",
            ),
        ] {
            let pane = display_item(host, material, " ");
            for &slot in slots {
                items[slot] = pane.clone();
            }
        }
        for (&slot, &key) in geology::MINER_OUTPUT.iter().zip(geology::MINER_SLOT_KEYS) {
            items[slot] = read_slot(host, data, key);
        }
        items[4] = progress_item(host, data, furnace);
        return items;
    }
    let mut items = vec![None; 45];
    let (background, input_border) = if furnace.is_smeltery() {
        (SMELTERY_BACKGROUND, SMELTERY_INPUT_BORDER)
    } else {
        (BACKGROUND, INPUT_BORDER)
    };
    for (indices, material) in [
        (background, "minecraft:gray_stained_glass_pane"),
        (input_border, "minecraft:cyan_stained_glass_pane"),
        (OUTPUT_BORDER, "minecraft:orange_stained_glass_pane"),
    ] {
        let pane = display_item(host, material, " ");
        for &index in indices {
            items[index] = pane.clone();
        }
    }
    for (index, &menu_slot) in MENU_SLOTS[..furnace.slot_count()].iter().enumerate() {
        items[menu_slot] = stack_in(host, data, index);
    }
    if matches!(furnace.family, RecipeFamily::FluidPump) {
        items[22] = display_item(host, "minecraft:gray_stained_glass_pane", " ");
        return items;
    }
    items[22] = progress_item(host, data, furnace);
    items
}

fn progress_item(host: &dyn Host, data: &Compound, furnace: ElectricMachine) -> Option<ItemStack> {
    let Some(remaining) = displayed_operation(data, furnace) else {
        return display_item(host, "minecraft:black_stained_glass_pane", " ");
    };
    let total = match data.get(&TOTAL.into()) {
        Some(Tag::Int(total @ 0..)) => *total as u32,
        _ => furnace.work_ticks,
    };
    let displayed_remaining = if matches!(
        furnace.family,
        RecipeFamily::GeoMiner | RecipeFamily::Fuel(_)
    ) {
        remaining
    } else {
        remaining.saturating_add(1).min(total)
    };
    let icon = match furnace.family {
        RecipeFamily::Furnace | RecipeFamily::HeatedPressure => "minecraft:flint_and_steel",
        RecipeFamily::OreGrinder | RecipeFamily::IngotPulverizer => "minecraft:iron_pickaxe",
        RecipeFamily::Processing(spec) => match spec.family {
            Family::Press => "minecraft:iron_hoe",
            Family::GoldPan => "minecraft:diamond_shovel",
            Family::DustWasher => "minecraft:golden_shovel",
            Family::IngotFactory => "minecraft:flint_and_steel",
        },
        RecipeFamily::Fuel(spec) => spec.progress_icon(),
        RecipeFamily::ProduceCollector => "minecraft:shears",
        RecipeFamily::Advanced(spec) => match spec.family {
            advanced_processing::Family::CarbonPress => "minecraft:diamond_pickaxe",
            advanced_processing::Family::Freezer => "minecraft:golden_pickaxe",
            advanced_processing::Family::FoodFabricator
            | advanced_processing::Family::FoodComposter => "minecraft:golden_hoe",
            advanced_processing::Family::AutoBrewer => "minecraft:fishing_rod",
            advanced_processing::Family::AutoAnvil => "minecraft:iron_pickaxe",
            advanced_processing::Family::ChargingBench => "minecraft:golden_pickaxe",
            advanced_processing::Family::AutoEnchanter => "minecraft:golden_chestplate",
            advanced_processing::Family::AutoDisenchanter => "minecraft:diamond_chestplate",
            advanced_processing::Family::BookBinder => "minecraft:iron_chestplate",
            _ => "minecraft:flint_and_steel",
        },
        RecipeFamily::GeoMiner => "minecraft:diamond_pickaxe",
        RecipeFamily::OilPump | RecipeFamily::FluidPump => "minecraft:diamond_shovel",
        RecipeFamily::Reactor(_)
        | RecipeFamily::ReactorPort
        | RecipeFamily::Assembler(_)
        | RecipeFamily::FeedingMachine
        | RecipeFamily::ExperienceCollector => return None,
    };
    paper_progress_item(host, Kind::Vanilla(icon), displayed_remaining, total)
}

fn paper_progress_item(
    host: &dyn Host,
    icon: Kind,
    remaining: u32,
    total: u32,
) -> Option<ItemStack> {
    // Paper's MachineProcessor skips jobs with no duration and no remaining ticks.
    if total == 0 {
        return display_item(host, "minecraft:black_stained_glass_pane", " ");
    }
    let remaining = remaining.min(total);
    let mut item = icon.stack(host, 1)?;
    if let Some(durability) = host.max_damage(item.item()) {
        // Bukkit's ChestMenuUtils divides first, so short jobs use the native durability bar.
        item.set_damage((durability / total) * remaining);
    }
    let percentage = (((total - remaining) as f32 * 100.0) / total as f32).round() as u32;
    let filled = (percentage / 5) as usize;
    let color = match percentage {
        0..=15 => "dark_red",
        16..=31 => "red",
        32..=47 => "gold",
        48..=63 => "yellow",
        64..=79 => "dark_green",
        _ => "green",
    };
    let seconds = remaining / 2;
    let time = if seconds >= 60 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    };
    let mut segments = Vec::with_capacity(2);
    if filled > 0 {
        segments.push(crate::items::text(&":".repeat(filled), color, false));
    }
    segments.push(crate::items::text(
        &format!("{} - {percentage}.0%", ":".repeat(20 - filled)),
        "gray",
        false,
    ));
    let progress = Tag::compound([
        ("text", Tag::String("".into())),
        ("extra", Tag::List(segments)),
    ]);
    item.apply_components(&Compound::from([
        (
            "minecraft:custom_name".into(),
            Tag::compound([
                ("text", Tag::String("".into())),
                ("extra", Tag::List(vec![Tag::String(" ".into())])),
            ]),
        ),
        (
            "minecraft:lore".into(),
            Tag::List(vec![
                progress,
                Tag::String("".into()),
                crate::items::text(&time, "gray", false),
            ]),
        ),
        (
            "minecraft:tooltip_display".into(),
            Tag::compound([(
                "hidden_components",
                Tag::List(vec![Tag::String("minecraft:attribute_modifiers".into())]),
            )]),
        ),
    ]))
    .ok()?;
    Some(item)
}

fn display_item(host: &dyn Host, material: &str, name: &str) -> Option<ItemStack> {
    let key = host.item_key(&Identifier::parse(material).ok()?)?;
    let mut item = ItemStack::new(key, 1)?;
    item.set_components(Compound::from([(
        "minecraft:custom_name".into(),
        Tag::compound([("text", Tag::String(name.into())), ("italic", Tag::Byte(0))]),
    )]))
    .ok()?;
    Some(item)
}

struct MachineDestruction;

#[mod_api::horizon_part]
impl BlockPart for MachineDestruction {
    fn can_drop_from_explosion(
        &self,
        level: &dyn LevelHost,
        event: &mut CanDropFromExplosionEvent<'_>,
    ) -> Option<bool> {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let material = level.state_block(event.state)?;
        let id = network_runtime::saved_factory_identity(
            level,
            event.explosion.dimension,
            pos,
            material,
        )?;
        placed_machine(&id, material)
            .filter(|machine| !machine.withstands_explosions())
            .map(|_| false)
    }

    fn on_block_exploded(&self, host: &mut dyn ServerHost, event: &mut OnBlockExplodedEvent<'_>) {
        if let Some(level) = host.level(event.explosion.dimension) {
            break_marked_machine(host, level, [event.pos.x, event.pos.y, event.pos.z]);
        }
    }

    fn on_mob_block_break(&self, host: &mut dyn ServerHost, event: &mut OnMobBlockBreakEvent<'_>) {
        if matches!(event.kind, "minecraft:wither" | "minecraft:wither_skull")
            && let Some(level) = host.level(host.dimension())
        {
            break_marked_machine(host, level, [event.pos.x, event.pos.y, event.pos.z]);
        }
    }
}

fn placed_machine(id: &str, material: &str) -> Option<ElectricMachine> {
    ElectricMachine::for_item(id).filter(|machine| machine.accepts_carrier(material))
}

// HopperListener tests the source inventory, not the initiator. Check the
// actual carrier before trusting an attachment from a replaced machine.
pub(crate) fn blocks_hopper_input(
    host: &dyn Host,
    level: LevelRef,
    source: Position,
    destination: Position,
) -> bool {
    if !level
        .block(host, source)
        .is_some_and(|block| block.id(host) == "minecraft:hopper")
    {
        return false;
    }
    let Some(block) = level.block(host, destination) else {
        return false;
    };
    let material = block.id(host);
    if !matches!(material.as_str(), "minecraft:furnace" | "minecraft:smoker") {
        return false;
    }
    network_runtime::saved_machine_id(host, level, destination)
        .and_then(|id| placed_machine(&id, &material))
        .is_some_and(|machine| {
            matches!(
                machine.family,
                RecipeFamily::Furnace | RecipeFamily::OreGrinder | RecipeFamily::IngotPulverizer
            ) || matches!(
                machine.id,
                "AUTO_BREWER" | "AUTO_DRIER" | "ELECTRIC_SMELTERY" | "ELECTRIC_SMELTERY_2"
            )
        })
}

fn installed_machine(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<ElectricMachine> {
    let material = level.block(host, pos)?.id(host);
    // Both admission and removal must see the persisted installation. An
    // unavailable energy account must not hide a machine's local inventory.
    let id = if network_runtime::is_plain_carrier(&material) {
        network_runtime::plain_machine_id(host, level, pos)
    } else if ENTITY_CARRIERS.contains(&material.as_str()) {
        network_runtime::saved_machine_id(host, level, pos)
    } else {
        None
    }?;
    placed_machine(&id, &material)
}

// Preflight the same persistent slots that are returned when this machine is
// destroyed. An add-on may be absent for one restart. Its saved items must not
// disappear with the carrier while other slots are still available to players.
fn readable_slots(host: &dyn Host, machine: ElectricMachine, data: &Compound) -> bool {
    machine.slot_keys()[..machine.slot_count()]
        .iter()
        .all(|&key| {
            match data.get(&key.into()) {
                None => true,
                Some(Tag::Compound(stack)) => {
                    // The drop path requires an explicit count. Reject malformed
                    // components too: substituting a plain stack loses its identity.
                    matches!(stack.get(&"count".into()), Some(Tag::Int(1..=99)))
                        && ItemStack::from_nbt(host, stack).is_some()
                }
                Some(_) => false,
            }
        })
}

pub(crate) fn protect_inventory_at(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    drops: crate::inventory_destruction::Drops,
) -> bool {
    let Some(machine) = installed_machine(host, level, pos) else {
        return false;
    };
    let Some(data) = inventory_for_removal(host, machine.storage(level, pos)) else {
        return true;
    };
    !readable_slots(host, machine, &data)
        || (machine.slot_keys()[..machine.slot_count()]
            .iter()
            .any(|&key| data.contains_key(&key.into()))
            && !drops.can_return(host, level))
}

// Both the preflight and removal read the same real slots. Neither should
// migrate fuel menus or need to decode an in-flight operation to return them.
fn inventory_for_removal(host: &mut dyn ServerHost, storage: Storage) -> Option<Compound> {
    let Storage { level, pos, .. } = storage;
    if let Some(id) = storage.fuel_generator
        && let Some(data) = network_runtime::inspect_fuel_inventory(host, level, pos, id).ok()?
    {
        return Some(data);
    }
    if !storage.plain
        && let Some(block) = host.block_entity(level, pos)
        && let Some(data) =
            host.block_entity_saved_attachment(block, INVENTORY.namespace, INVENTORY.name)
    {
        return Some(data);
    }
    legacy_inventory(host, storage)
}

/// Paper removes the machine block from the explosion's loot list, sets it to air,
/// and drops the real slots of its virtual menu. Removing the carrier first also
/// performs any ordinary pre-removal effects of its vanilla block entity.
pub(crate) fn break_marked_machine(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> bool {
    let Some(machine) =
        installed_machine(host, level, pos).filter(|machine| !machine.withstands_explosions())
    else {
        return false;
    };
    // A recognized machine must never fall back to an ordinary tool break
    // if the carrier or its virtual inventory cannot be safely removed.
    let Some(air) = host.block_state_id("minecraft:air") else {
        return true;
    };
    let Some(data) = inventory_for_removal(host, machine.storage(level, pos)) else {
        return true;
    };
    if !readable_slots(host, machine, &data) {
        return true;
    }
    let items = machine_break_items(host, machine, &data);
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    crate::item_spawn::return_inventory(host, level, pos, items, true, |host| {
        level.set_block(host, pos, air, flags) == Ok(true)
    });
    true
}

fn machine_break_items(
    host: &dyn Host,
    machine: ElectricMachine,
    data: &Compound,
) -> Vec<ItemStack> {
    let keys = machine.slot_keys();
    let mut items = Vec::with_capacity(machine.slot_count());
    let add = |index: usize| items.extend(read_slot(host, data, keys[index]));
    if machine.is_smeltery() {
        SMELTERY_INPUT.into_iter().chain(OUTPUT).for_each(add);
    } else {
        (0..machine.slot_count()).for_each(add);
    }
    items
}

pub(crate) fn restore_drops(level: &dyn LevelHost, event: &mut BlockDropsEvent<'_>) {
    let Some(entity) = event.block_entity else {
        return;
    };
    if let Some(inventory) =
        network_runtime::fuel_inventory_for_block_entity_drops(level, event, entity)
    {
        if let Some(inventory) = inventory {
            drop_slots(level, event, &inventory);
        }
        return;
    }
    let Some(saved) =
        level.block_entity_saved_attachment(entity, INVENTORY.namespace, INVENTORY.name)
    else {
        return;
    };
    drop_slots(level, event, &saved);
}

pub(crate) fn restore_plain_drops(
    level: &dyn LevelHost,
    event: &mut BlockDropsEvent<'_>,
    marker: &Compound,
) {
    if let Some(inventory) = network_runtime::fuel_inventory_for_drops(level, event, marker) {
        if let Some(inventory) = inventory {
            drop_slots(level, event, &inventory);
        }
        return;
    }
    let pos = [event.pos.x, event.pos.y, event.pos.z];
    let Some(chunk) = level.chunk_saved_attachment(
        chunk_pos(pos),
        PLAIN_INVENTORIES.namespace,
        PLAIN_INVENTORIES.name,
    ) else {
        return;
    };
    if let Some(Tag::Compound(saved)) = chunk.get(&position_key(pos).as_str().into()) {
        drop_slots(level, event, saved);
    }
}

fn drop_slots(level: &dyn LevelHost, event: &mut BlockDropsEvent<'_>, saved: &Compound) {
    let position = [event.pos.x, event.pos.y, event.pos.z].map(|axis| f64::from(axis) + 0.5);
    for &slot in SLOTS.iter().chain(geology::MINER_SLOT_KEYS) {
        let Some(Tag::Compound(item)) = saved.get(&slot.into()) else {
            continue;
        };
        if let Some(stack) = network_runtime::read_stack(item, |id| level.item_key_by_name(id)) {
            event
                .drops
                .push(ItemDrop::new(stack, position, [0.0, 0.2, 0.0], 10));
        }
    }
}

// On Paper the menu is saved with the block, while MachineProcessor owns its
// operation for the lifetime of the server. A server holder also survives a
// chunk unload. The marker on the original block prevents a replacement at the
// same coordinates from inheriting a discarded machine's operation.
fn operation_key(host: &dyn Host, storage: Storage) -> Option<String> {
    // A level's DimensionKey is interned for this server process. The position
    // and the game's canonical dimension name identify the same Paper block.
    let dimension = storage.level.dimension();
    let name = match dimension {
        mod_api::DimensionKey::OVERWORLD => "minecraft:overworld",
        mod_api::DimensionKey::NETHER => "minecraft:the_nether",
        mod_api::DimensionKey::END => "minecraft:the_end",
        custom => return Some(operation_name(&custom.id(host)?, storage.pos)),
    };
    Some(operation_name(name, storage.pos))
}

fn operation_name(dimension: &str, [x, y, z]: Position) -> String {
    format!("operation/{}/{x}/{y}/{z}", dimension.replace(':', "/"))
}

static REMOVED_OPERATIONS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(crate) fn observe_removed_machine(level: &dyn LevelHost, event: &mod_api::BlockChangedEvent) {
    let old = level.state_block(event.old);
    if old != level.state_block(event.new)
        && matches!(
            old,
            Some(
                "minecraft:furnace"
                    | "minecraft:smoker"
                    | "minecraft:enchanting_table"
                    | "minecraft:player_head"
                    | "minecraft:player_wall_head"
            )
        )
    {
        // The block entity (including its menu) is gone. Plain carriers are already
        // retired by plain_network::clean_level, which calls clear_plain_data.
        let name = operation_name(
            network_runtime::dimension_name(&event.dimension),
            [event.pos.x, event.pos.y, event.pos.z],
        );
        REMOVED_OPERATIONS.lock().unwrap().insert(name);
    }
}

pub(crate) fn discard_removed_operations(host: &mut dyn ServerHost) {
    for name in std::mem::take(&mut *REMOVED_OPERATIONS.lock().unwrap()) {
        let _ = host
            .attachments()
            .discard(Holder::Server, "slimefun", &name, false);
    }
}

pub(crate) fn player_removed_operation(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    carrier: &str,
) {
    let Some(dimension) = level.dimension().id(host) else {
        return;
    };
    let name = operation_name(&dimension, pos);
    let Ok(Some(operation)) = host
        .attachments()
        .decoded(Holder::Server, "slimefun", &name)
    else {
        return;
    };
    let Some(data) = operation.downcast_ref::<Compound>() else {
        return;
    };
    let Some(Tag::String(id)) = data.get(&OPERATION_MACHINE.into()) else {
        return;
    };
    let Some(machine) = id
        .to_string()
        .ok()
        .and_then(|id| ElectricMachine::for_item(&id))
    else {
        return;
    };
    if machine.carrier != carrier
        && !(machine.carrier == "minecraft:player_head" && carrier == "minecraft:player_wall_head")
    {
        return;
    }
    let completed = removed_completion(host, machine, data);
    let refund = (matches!(machine.family, RecipeFamily::GeoMiner)
        && remaining(data).is_some_and(|ticks| ticks > 0))
    .then(|| geo_operation_resource(host, data))
    .flatten();
    let removed = host.transaction(|host, _| {
        host.attachments()
            .discard(Holder::Server, "slimefun", &name, false)
            .map_err(|_| ())?;
        if let Some(resource) = refund {
            geo_deposits::refund_one(host, level, pos, resource)?;
        }
        Ok::<_, ()>(())
    });
    if removed.is_ok()
        && let Some(completed) = completed
    {
        completed.publish(host, level, pos, machine.id);
    }
}

fn removed_completion(
    host: &dyn Host,
    machine: ElectricMachine,
    data: &Compound,
) -> Option<FinishedOperation> {
    if let RecipeFamily::Reactor(spec) = machine.family {
        return reactors::removed_completion(host, spec, data);
    }
    if remaining(data) != Some(0) {
        return None;
    }
    if matches!(machine.family, RecipeFamily::Fuel(_)) {
        return Some(generator_finished(host, data));
    }
    let results = decode_pending(host, data.get(&PENDING.into())?)?;
    Some(machine_finished(
        host,
        data,
        matches!(machine.family, RecipeFamily::GeoMiner),
        results,
    ))
}

fn take_operation(data: &mut Compound) -> Compound {
    OPERATION_FIELDS
        .iter()
        .filter_map(|&name| {
            let key = name.into();
            data.remove(&key).map(|value| (key, value))
        })
        .collect()
}

fn data_at(host: &mut dyn ServerHost, storage: Storage) -> Option<Compound> {
    let mut data = saved_inventory(host, storage)?;
    // Old Horizon versions saved the operation itself. Its input has already
    // been consumed, just as it has in a Paper save made during processing.
    take_operation(&mut data);
    if data.remove(&RUNNING.into()).is_some() {
        let key = operation_key(host, storage)?;
        if let Some(value) = host
            .attachments()
            .decoded(Holder::Server, "slimefun", &key)
            .ok()?
        {
            let mut operation = value.downcast_ref::<Compound>()?.clone();
            if let Some(id) = storage
                .fuel_generator
                .filter(|id| reactors::cold_inventory(id))
            {
                let (generation, _) =
                    network_runtime::reactor_authority(host, storage.level, storage.pos, id)?;
                if operation.remove(&OPERATION_GENERATION.into()) != Some(Tag::Long(generation)) {
                    return Some(data);
                }
            }
            data.extend(operation);
        }
    }
    Some(data)
}

fn saved_inventory(host: &mut dyn ServerHost, storage: Storage) -> Option<Compound> {
    if !storage.level.in_place(host) {
        return None;
    }
    if let Some(id) = storage.fuel_generator {
        return network_runtime::fuel_inventory(host, storage.level, storage.pos, id);
    }
    legacy_inventory(host, storage)
}

fn legacy_inventory(host: &mut dyn ServerHost, storage: Storage) -> Option<Compound> {
    if storage.plain {
        let placements = PLAIN_INVENTORIES
            .get_existing(host, Holder::Chunk(chunk_pos(storage.pos)))
            .ok()?
            .unwrap_or_default();
        return match placements.get(&position_key(storage.pos).as_str().into()) {
            Some(Tag::Compound(data)) => Some(data.clone()),
            Some(_) => None,
            None => Some(Compound::new()),
        };
    }
    INVENTORY
        .get_existing(host, Holder::BlockEntity(storage.pos))
        .ok()
        .map(Option::unwrap_or_default)
}

pub(crate) fn take_legacy_fuel_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    plain: bool,
) -> Result<Compound, mod_api::AttachmentError> {
    if plain {
        let storage = Storage {
            level,
            pos,
            plain,
            fuel_generator: None,
        };
        let mut menu = legacy_inventory(host, storage).ok_or(mod_api::AttachmentError::Decode)?;
        take_operation(&mut menu);
        return save_inventory(host, storage, Compound::new())
            .then_some(menu)
            .ok_or(mod_api::AttachmentError::Decode);
    }
    let holder = Holder::BlockEntity(pos);
    let Some(mut menu) = INVENTORY.get_existing(host, holder)? else {
        return Ok(Compound::new());
    };
    take_operation(&mut menu);
    INVENTORY.remove(host, holder)?;
    Ok(menu)
}

fn save(host: &mut dyn ServerHost, storage: Storage, mut data: Compound) -> bool {
    if !storage.level.in_place(host) {
        return false;
    }
    let Some(key) = operation_key(host, storage) else {
        return false;
    };
    let mut operation = take_operation(&mut data);
    let machine = operation.remove(&OPERATION_MACHINE.into());
    if !operation.is_empty() {
        let id = storage
            .fuel_generator
            .map(|id| Tag::String(id.into()))
            .or(machine);
        if let Some(id) = id {
            operation.insert(OPERATION_MACHINE.into(), id);
        }
    }
    if !operation.is_empty()
        && let Some(id) = storage
            .fuel_generator
            .filter(|id| reactors::cold_inventory(id))
    {
        let Some((generation, _)) =
            network_runtime::reactor_authority(host, storage.level, storage.pos, id)
        else {
            return false;
        };
        operation.insert(OPERATION_GENERATION.into(), Tag::Long(generation));
    }
    let store = host.attachments();
    if operation.is_empty() && matches!(store.holds(Holder::Server, "slimefun", &key), Ok(false)) {
        return save_inventory(host, storage, data);
    }
    host.transaction(|host, _| {
        let store = host.attachments();
        if operation.is_empty() {
            store
                .discard(Holder::Server, "slimefun", &key, false)
                .map_err(|_| ())?;
        } else {
            let form = AttachmentForm {
                encoded: None,
                policy: AttachmentPolicy {
                    copy_on_death: false,
                    sync: false,
                },
                write: AttachmentWrite::Set,
            };
            store
                .store(Holder::Server, "slimefun", &key, Arc::new(operation), form)
                .map_err(|_| ())?;
            data.insert(RUNNING.into(), Tag::Byte(1));
        }
        save_inventory(host, storage, data).then_some(()).ok_or(())
    })
    .is_ok()
}

fn save_inventory(host: &mut dyn ServerHost, storage: Storage, data: Compound) -> bool {
    if !storage.level.in_place(host) {
        return false;
    }
    if let Some(id) = storage.fuel_generator {
        return network_runtime::save_fuel_inventory(host, storage.level, storage.pos, id, data);
    }
    if storage.plain {
        let holder = Holder::Chunk(chunk_pos(storage.pos));
        let Ok(placements) = PLAIN_INVENTORIES.get_existing(host, holder) else {
            return false;
        };
        let mut placements = placements.unwrap_or_default();
        let key = position_key(storage.pos);
        if data.is_empty() {
            if placements.remove(&key.as_str().into()).is_none() {
                return true;
            }
        } else {
            placements.insert(key.as_str().into(), Tag::Compound(data));
        }
        return if placements.is_empty() {
            PLAIN_INVENTORIES.remove(host, holder).is_ok()
        } else {
            PLAIN_INVENTORIES.set(host, holder, placements).is_ok()
        };
    }
    INVENTORY
        .set(host, Holder::BlockEntity(storage.pos), data)
        .is_ok()
}

pub(crate) fn clear_plain_data(host: &mut dyn ServerHost, level: LevelRef, pos: Position) {
    VIEWERS.close_at(host, level, pos);
    let _ = save(
        host,
        Storage {
            level,
            pos,
            plain: true,
            fuel_generator: None,
        },
        Compound::new(),
    );
}

fn stack_in(host: &dyn Host, data: &Compound, index: usize) -> Option<ItemStack> {
    read_slot(host, data, SLOTS.get(index)?)
}

fn read_slot(host: &dyn Host, data: &Compound, key: &str) -> Option<ItemStack> {
    checked_slot(host, data, key).ok().flatten()
}

// An item from an unavailable add-on can become readable again on a later
// server start. Never reserve or overwrite its slot as if it were empty.
fn checked_slot(host: &dyn Host, data: &Compound, key: &str) -> Result<Option<ItemStack>, ()> {
    match data.get(&key.into()) {
        None => Ok(None),
        Some(Tag::Compound(saved)) => ItemStack::from_nbt(host, saved).map(Some).ok_or(()),
        Some(_) => Err(()),
    }
}

fn write_stack(
    host: &dyn Host,
    data: &mut Compound,
    index: usize,
    stack: Option<ItemStack>,
) -> bool {
    write_slot(host, data, SLOTS[index], stack)
}

fn write_slot(host: &dyn Host, data: &mut Compound, key: &str, stack: Option<ItemStack>) -> bool {
    let key = key.into();
    if let Some(stack) = stack {
        let Some(saved) = stack.to_nbt(host) else {
            return false;
        };
        data.insert(key, Tag::Compound(saved));
    } else {
        data.remove(&key);
    }
    true
}

pub(crate) fn max_stack(host: &dyn Host, resource: &ItemResource) -> u32 {
    crate::items::resource_limit(host, resource).unwrap_or(0).min(64)
}

struct MachineInventory {
    storage: Storage,
    slot_keys: &'static [&'static str],
    size: usize,
}

impl ResourceHandler<ItemResource> for MachineInventory {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        self.size
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        (index < self.size).then_some(())?;
        let data = data_at(host, self.storage)?;
        read_slot(host, &data, self.slot_keys[index]).map(|stack| ItemResource::of(&stack))
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        if index >= self.size {
            return 0;
        }
        data_at(host, self.storage)
            .and_then(|data| read_slot(host, &data, self.slot_keys[index]))
            .map_or(0, |stack| stack.count())
    }

    fn capacity(&self, host: &mut dyn ServerHost, index: usize, resource: &ItemResource) -> u32 {
        if index < self.size {
            max_stack(host, resource)
        } else {
            0
        }
    }

    fn insert(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let capacity = self.capacity(host, index, resource);
        if capacity == 0 {
            return 0;
        }
        let Some(mut data) = data_at(host, self.storage) else {
            return 0;
        };
        let held = match checked_slot(host, &data, self.slot_keys[index]) {
            Ok(Some(stack)) if resource.matches(&stack) => stack.count(),
            Ok(None) => 0,
            _ => return 0,
        };
        let accepted = amount.min(capacity.saturating_sub(held));
        if accepted == 0 {
            return 0;
        }
        let Some(stack) = resource.to_stack(held + accepted) else {
            return 0;
        };
        if write_slot(host, &mut data, self.slot_keys[index], Some(stack))
            && save(host, self.storage, data)
        {
            accepted
        } else {
            0
        }
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        if index >= self.size {
            return 0;
        }
        let Some(mut data) = data_at(host, self.storage) else {
            return 0;
        };
        let Some(stack) =
            read_slot(host, &data, self.slot_keys[index]).filter(|stack| resource.matches(stack))
        else {
            return 0;
        };
        let extracted = amount.min(stack.count());
        if extracted > 0
            && write_slot(
                host,
                &mut data,
                self.slot_keys[index],
                stack.shrink(extracted),
            )
            && save(host, self.storage, data)
        {
            extracted
        } else {
            0
        }
    }
}

fn place(level: LevelRef, pos: Position, index: usize) -> ItemPlace {
    ItemPlace::Strict(Box::new(ItemPlace::BlockEntity {
        level,
        pos,
        side: None,
        slot: index,
    }))
}

fn fits(host: &dyn Host, data: &Compound, output: &ItemStack) -> bool {
    let resource = ItemResource::of(output);
    let limit = max_stack(host, &resource);
    OUTPUT.into_iter().any(|index| {
        checked_slot(host, data, SLOTS[index])
            .is_ok_and(|slot| output_space(host, limit, &resource, slot.as_ref()) >= output.count())
    })
}

fn output_space(
    host: &dyn Host,
    limit: u32,
    resource: &ItemResource,
    stack: Option<&ItemStack>,
) -> u32 {
    match stack {
        None => limit,
        Some(stack) if crate::items::same_stack_components(host, resource.as_stack(), stack, &[]) => {
            limit.saturating_sub(stack.count())
        }
        Some(_) => 0,
    }
}

// DirtyChestMenu.pushItem grows the resident stack. Use its exact patch for
// the write, so the strict inventory handler still rejects stale resources.
fn push_output(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    destination: ItemPlace,
    resource: &ItemResource,
    limit: u32,
    left: u32,
    overflow: OutputOverflow,
) -> Result<u32, ()> {
    let resident = destination.stack(host);
    let space = output_space(host, limit, resource, resident.as_ref());
    let requested = left.min(space);
    if requested == 0 {
        return Ok(left);
    }
    let existing = resident.as_ref().map(ItemResource::of);
    let inserted = destination.insert(host, tx, existing.as_ref().unwrap_or(resource), requested);
    // A handler may reserve an undecodable slot or impose a lower cap.
    // Try later slots, except when a short write could be mistaken for
    // ordinary overflow and discarded by the exhausted pump.
    if inserted > requested
        || (inserted < requested && matches!(overflow, OutputOverflow::Discard))
    {
        return Err(());
    }
    Ok(left - inserted)
}

fn fits_all(host: &dyn Host, data: &Compound, outputs: &[ItemStack]) -> bool {
    if let [output] = outputs {
        return fits(host, data, output);
    }
    let mut slots = OUTPUT.map(|index| checked_slot(host, data, SLOTS[index]));
    for output in outputs {
        let resource = ItemResource::of(output);
        let limit = max_stack(host, &resource);
        // Paper's preflight reserves each whole result in the first slot that fits it.
        let Some(slot) = slots
            .iter_mut()
            .flatten()
            .find(|slot| output_space(host, limit, &resource, slot.as_ref()) >= output.count())
        else {
            return false;
        };
        if let Some(current) = slot {
            if current.set_count(current.count() + output.count()).is_err() {
                return false;
            }
        } else {
            *slot = Some(output.clone());
        }
    }
    !outputs.is_empty()
}

struct RecipeRun {
    // Keep recipe order for CraftingOperation.getIngredients(). The virtual
    // slot indices of the six-input smeltery do not even follow menu order.
    inputs: Vec<(usize, ItemStack, u32)>,
    registered: Option<Vec<ItemStack>>,
    outputs: Vec<ItemStack>,
    work_override: Option<u32>,
}

impl RecipeRun {
    fn single(index: usize, input: ItemStack, ingredient: ItemStack, output: ItemStack) -> Self {
        Self {
            inputs: vec![(index, input, ingredient.count())],
            registered: Some(vec![ingredient]),
            outputs: vec![output],
            work_override: None,
        }
    }

    fn quantity(&self) -> u32 {
        self.inputs.iter().map(|(_, _, amount)| amount).sum()
    }

    fn ingredients(&self, host: &dyn Host) -> Option<Tag> {
        if let Some(registered) = &self.registered {
            return encode_pending(host, registered);
        }
        let ingredients = self
            .inputs
            .iter()
            .map(|(_, item, amount)| {
                let mut snapshot = item.clone();
                snapshot.set_count(*amount).ok()?;
                Some(snapshot)
            })
            .collect::<Option<Vec<_>>>()?;
        encode_pending(host, &ingredients)
    }

    fn with_work_ticks(mut self, ticks: u32) -> Self {
        self.work_override = Some(ticks);
        self
    }
}

#[derive(Default)]
pub(crate) struct FurnaceRecipes(Vec<(Arc<[ItemKey]>, ItemStack)>);

impl FurnaceRecipes {
    pub(crate) fn register(host: &dyn Host) -> Self {
        Self::resolve(&host.recipes_of_type("minecraft:smelting"), |ingredient| {
            ingredient.item_keys(host).ok()
        })
    }

    fn resolve(
        recipes: &[mod_api::Recipe],
        mut keys: impl FnMut(&mod_api::Ingredient) -> Option<Arc<[ItemKey]>>,
    ) -> Self {
        Self(
            recipes
                .iter()
                .filter_map(|recipe| {
                    let [ingredient] = recipe.ingredients.as_slice() else {
                        return None;
                    };
                    // Paper registers enumerable MaterialChoice inputs and the exact result.
                    Some((keys(ingredient)?, recipe.results.first()?.clone()))
                })
                .collect(),
        )
    }

    pub(crate) fn display_recipes(&self) -> impl Iterator<Item = (ItemKey, &ItemStack)> {
        self.0.iter().flat_map(|(keys, result)| keys.iter().map(move |&key| (key, result)))
    }

    /// Paper's enhanced furnace tests the vanilla MaterialChoice directly.
    /// A stack's name, other components and count do not change that choice.
    pub(crate) fn material_output(&self, item: ItemKey) -> Option<&ItemStack> {
        self.0
            .iter()
            .find_map(|(keys, output)| keys.contains(&item).then_some(output))
    }

    fn find(&self, host: &dyn Host, inputs: &[Option<ItemStack>; 2]) -> Option<RecipeRun> {
        for (keys, output) in &self.0 {
            // Paper registers one machine recipe per choice, in choice order.
            for &key in keys.iter() {
                for (index, input) in INPUT.into_iter().zip(inputs) {
                    if let Some(input) = input
                        && input.item() == key
                        && crate::auto_crafter::plain_ingredient(host, input)
                    {
                        return Some(RecipeRun::single(
                            index,
                            input.clone(),
                            ItemStack::of(key),
                            output.clone(),
                        ));
                    }
                }
            }
        }
        None
    }
}

// PostSetup copies the filtered multiblock recipes into the electric machines.
pub(crate) fn enabled_singles(
    recipes: impl Iterator<Item = SingleRecipe>,
) -> impl Iterator<Item = SingleRecipe> {
    recipes.filter(SingleRecipe::enabled)
}

pub(crate) fn ore_crushing(settings: Settings) -> impl Iterator<Item = SingleRecipe> {
    let multiplying = || {
        DOUBLING.iter().map(move |recipe| SingleRecipe {
            output: Stack {
                count: recipe.output.count * (1 + u32::from(settings.double_ores)),
                ..recipe.output
            },
            ..*recipe
        })
    };
    // OreCrusher loads its default and tag-era rows before adding SlimefunItemSetup recipes.
    enabled_singles(
        CRUSHING[..18]
            .iter()
            .copied()
            .chain(multiplying().take(8))
            .chain(CRUSHING[18..21].iter().copied())
            .chain(multiplying().skip(8))
            .chain(CRUSHING[21..].iter().copied()),
    )
}

pub(crate) fn grinder_recipes(settings: Settings) -> impl Iterator<Item = SingleRecipe> {
    let grinder_enabled = crate::availability::globally_enabled("GRIND_STONE");
    let crusher_enabled = crate::availability::globally_enabled("ORE_CRUSHER");
    enabled_singles(GRINDING.iter().copied().filter(move |_| grinder_enabled))
        .chain(ore_crushing(settings).filter(move |_| crusher_enabled))
}

pub(crate) fn dust_to_ingot_recipes() -> impl Iterator<Item = SingleRecipe> {
    // PostSetup copies the manual smeltery's registration order. AContainer
    // tries recipes before slots, even when the first output cannot fit.
    paper_smeltery_recipes()
        .iter()
        .filter(|recipe| makeshift_recipe(recipe) && recipe.enabled())
        .map(|recipe| SingleRecipe {
            input: recipe.inputs[0],
            output: recipe.output,
            registered_by_output: recipe.output.kind != Kind::Vanilla("minecraft:iron_ingot"),
        })
}

pub(crate) fn ingot_pulverizer_recipes(post_setup_recipes: bool) -> impl Iterator<Item = SingleRecipe> {
    // Paper registers these two vanilla ingots before installing its smeltery-derived recipes.
    [
        (Kind::Vanilla("minecraft:gold_ingot"), GOLD_DUST),
        (Kind::Vanilla("minecraft:copper_ingot"), COPPER_DUST),
    ]
    .into_iter()
    .map(|(ingot, dust)| SingleRecipe {
        registered_by_output: false,
        input: Stack {
            kind: ingot,
            count: 1,
        },
        output: Stack {
            kind: dust,
            count: 1,
        },
    })
    .chain(
        dust_to_ingot_recipes()
            .filter(move |_| post_setup_recipes)
            .map(|recipe| SingleRecipe {
                input: recipe.output,
                output: recipe.input,
                registered_by_output: recipe.registered_by_output,
            }),
    )
}

fn single_recipe(
    host: &dyn ServerHost,
    inputs: &[Option<ItemStack>; 2],
    recipes: impl Iterator<Item = SingleRecipe>,
    priority_by_amount: bool,
) -> Option<RecipeRun> {
    let mut candidates = recipes.filter_map(|recipe| {
        let (index, input) = INPUT.into_iter().zip(inputs).find_map(|(index, stack)| {
            let stack = stack.as_ref()?;
            (stack.count() >= recipe.input.count
                && advanced_processing::matches_input(host, recipe.input.kind, stack))
                .then_some((index, stack))
        })?;
        Some(RecipeRun::single(
            index,
            input.clone(),
            recipe.input.kind.stack(host, recipe.input.count)?,
            recipe.output.kind.stack(host, recipe.output.count)?,
        ))
    });
    if priority_by_amount {
        candidates.reduce(|first, next| {
            if next.quantity() > first.quantity() {
                next
            } else {
                first
            }
        })
    } else {
        candidates.next()
    }
}

fn heated_recipe(
    host: &dyn ServerHost,
    inputs: &[Option<ItemStack>; 2],
    speed: u32,
) -> Option<RecipeRun> {
    crate::heated_pressure::RECIPES.iter().find_map(|recipe| {
        let plan = advanced_processing::plan(
            host,
            inputs,
            recipe.inputs,
            &[recipe.output],
            recipe.seconds * 2 / speed,
        )?;
        Some(RecipeRun {
            inputs: plan.consumed,
            registered: plan.registered,
            outputs: plan.outputs,
            work_override: Some(plan.work_ticks),
        })
    })
}

fn processing_recipe(
    host: &dyn ServerHost,
    data: &Compound,
    inputs: &[Option<ItemStack>; 2],
    spec: &MachineSpec,
    settings: Settings,
    mut roll: impl FnMut(u32) -> Option<u32>,
) -> Option<RecipeRun> {
    match spec.family {
        Family::Press => electric_processing::PRESSING.iter().find_map(|timed| {
            let planned = single_recipe(host, inputs, std::iter::once(timed.recipe), false)?;
            Some(planned.with_work_ticks(timed.seconds * 2 / spec.speed))
        }),
        Family::IngotFactory => single_recipe(host, inputs, dust_to_ingot_recipes(), false),
        Family::GoldPan => {
            if !settings.gold_pan_override_output_limit[spec.tier - 1] && !free_output(data) {
                return None;
            }
            INPUT.into_iter().zip(inputs).find_map(|(slot, input)| {
                let input = input
                    .as_ref()
                    .filter(|item| crate::auto_crafter::plain_ingredient(host, item))?;
                let material = input.item().id(host);
                let pan = PANS
                    .iter()
                    .find(|pan| pan.target_sound(&material).is_some())?;
                let output = pan
                    .roll_stack(host, &settings.pan_weights, &mut roll)
                    .ok()??;
                let seconds = if pan.item == GOLD_PAN { 3 } else { 4 };
                // ElectricGoldPan builds the recipe from the live input.
                fits(host, data, &output).then(|| RecipeRun {
                    inputs: vec![(slot, input.clone(), 1)],
                    registered: None,
                    outputs: vec![output],
                    work_override: Some((seconds / spec.speed) * 2),
                })
            })
        }
        Family::DustWasher => {
            for (slot, input) in INPUT.into_iter().zip(inputs) {
                let Some(input) = input.as_ref() else {
                    continue;
                };
                let (ingredient, kind) =
                    if advanced_processing::matches_input(host, SIFTED_ORE, input) {
                        if !settings.legacy_dust_washer && !free_output(data) {
                            return None;
                        }
                        (
                            SIFTED_ORE,
                            *WASHER_DUSTS.get(roll(WASHER_DUSTS.len() as u32)? as usize)?,
                        )
                    } else if advanced_processing::matches_input(host, PULVERIZED_ORE, input) {
                        (PULVERIZED_ORE, PURE_ORE_CLUSTER)
                    } else if advanced_processing::matches_input(
                        host,
                        Kind::Vanilla("minecraft:sand"),
                        input,
                    ) {
                        (Kind::Vanilla("minecraft:sand"), SALT)
                    } else {
                        continue;
                    };
                let Some(output) = kind.stack(host, 1) else {
                    continue;
                };
                if fits(host, data, &output) {
                    return Some(
                        RecipeRun::single(slot, input.clone(), ingredient.stack(host, 1)?, output)
                            .with_work_ticks((4 / spec.speed) * 2),
                    );
                }
            }
            None
        }
    }
}

fn free_output(data: &Compound) -> bool {
    OUTPUT
        .into_iter()
        .any(|index| !data.contains_key(&SLOTS[index].into()))
}

fn advanced_run(
    host: &dyn Host,
    data: &Compound,
    layout: &[usize],
    plan: advanced_processing::Plan,
) -> Option<RecipeRun> {
    if !fits_all(host, data, &plan.outputs) {
        return None;
    }
    let mut inputs = plan.consumed;
    for (slot, _, _) in &mut inputs {
        *slot = *layout.get(*slot)?;
    }
    Some(RecipeRun {
        inputs,
        registered: plan.registered,
        outputs: plan.outputs,
        work_override: Some(plan.work_ticks),
    })
}

// Listeners edit the two ingredients before Paper builds its MachineRecipe.
// Save those snapshots for the completion event but debit the real stacks.
fn live_enchantment(
    host: &mut dyn ServerHost,
    data: &Compound,
    spec: &advanced_processing::Machine,
    dimension: &str,
    pos: Position,
    viewed: bool,
) -> Option<(RecipeRun, Tag)> {
    let stored = INPUT.map(|index| stack_in(host, data, index));
    let (plan, ingredients) = crate::enchantment_machines::live_plan(
        host,
        spec,
        dimension,
        pos,
        INPUT.map(|index| MENU_SLOTS[index]),
        &stored,
        viewed,
    )?;
    let run = advanced_run(host, data, &INPUT, plan)?;
    Some((run, encode_pending(host, &ingredients)?))
}

fn find_recipe(
    host: &dyn ServerHost,
    data: &Compound,
    machine: ElectricMachine,
    settings: Settings,
    enchantment_viewed: bool,
    furnace_recipes: &FurnaceRecipes,
    roll: impl FnMut(u32) -> Option<u32>,
) -> Option<RecipeRun> {
    let post_setup_recipes = crate::ticker_policy::Tickers::current().enabled();
    let smeltery_recipes = post_setup_recipes && crate::availability::globally_enabled("SMELTERY");
    // Paper appends recipes only to enabled machines and only loads the manual Smeltery as a source when enabled.
    let requires_smeltery = machine.is_smeltery()
        || matches!(machine.family, RecipeFamily::Processing(spec) if matches!(spec.family, Family::IngotFactory));
    if (!post_setup_recipes && matches!(machine.family, RecipeFamily::OreGrinder))
        || (!smeltery_recipes && requires_smeltery)
    {
        return None;
    }
    if let RecipeFamily::Advanced(spec) = machine.family {
        let layout: &[usize] = if machine.is_smeltery() {
            &SMELTERY_INPUT
        } else {
            &INPUT
        };
        let stored: Vec<_> = layout
            .iter()
            .map(|&index| stack_in(host, data, index))
            .collect();
        let plan = advanced_processing::next(host, spec, &stored, settings, enchantment_viewed)?;
        return advanced_run(host, data, layout, plan);
    }
    let inputs = INPUT.map(|index| stack_in(host, data, index));
    if inputs.iter().all(Option::is_none) {
        return None;
    }
    let run = match machine.family {
        RecipeFamily::Furnace => furnace_recipes.find(host, &inputs),
        RecipeFamily::OreGrinder => single_recipe(
            host,
            &inputs,
            grinder_recipes(settings),
            !settings.legacy_ore_grinder,
        ),
        RecipeFamily::IngotPulverizer => single_recipe(
            host,
            &inputs,
            ingot_pulverizer_recipes(smeltery_recipes),
            false,
        ),
        RecipeFamily::HeatedPressure => heated_recipe(host, &inputs, machine.speed),
        RecipeFamily::Processing(spec) => {
            processing_recipe(host, data, &inputs, spec, settings, roll)
        }
        RecipeFamily::OilPump => single_recipe(
            host,
            &inputs,
            std::iter::once(SingleRecipe {
                registered_by_output: false,
                input: Stack {
                    kind: advanced_processing::EMPTY_BUCKET,
                    count: 1,
                },
                output: Stack {
                    kind: crate::heated_pressure::BUCKET_OF_OIL,
                    count: 1,
                },
            }),
            false,
        ),
        RecipeFamily::Fuel(_)
        | RecipeFamily::Advanced(_)
        | RecipeFamily::FluidPump
        | RecipeFamily::GeoMiner
        | RecipeFamily::ExperienceCollector
        | RecipeFamily::ProduceCollector
        | RecipeFamily::FeedingMachine
        | RecipeFamily::Assembler(_)
        | RecipeFamily::Reactor(_)
        | RecipeFamily::ReactorPort => None,
    }?;
    fits_all(host, data, &run.outputs).then_some(run)
}

fn encode_pending(host: &dyn Host, outputs: &[ItemStack]) -> Option<Tag> {
    if let [output] = outputs {
        return Some(Tag::Compound(output.to_nbt(host)?));
    }
    let stacks = outputs
        .iter()
        .map(|output| output.to_nbt(host).map(Tag::Compound))
        .collect::<Option<_>>()?;
    Some(Tag::List(stacks))
}

fn decode_pending(host: &dyn Host, saved: &Tag) -> Option<Vec<ItemStack>> {
    decode_stacks(host, saved, OUTPUT.len())
}

fn decode_stacks(host: &dyn Host, saved: &Tag, limit: usize) -> Option<Vec<ItemStack>> {
    match saved {
        Tag::Compound(stack) => Some(vec![ItemStack::from_nbt(host, stack)?]),
        Tag::List(stacks) if (1..=limit).contains(&stacks.len()) => stacks
            .iter()
            .map(|tag| match tag {
                Tag::Compound(stack) => ItemStack::from_nbt(host, stack),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

pub(crate) struct MachineTick {
    pub(crate) charge: u32,
    pub(crate) completed: Option<FinishedOperation>,
}

impl MachineTick {
    fn running(charge: u32) -> Self {
        Self {
            charge,
            completed: None,
        }
    }
}

fn machine_finished(
    host: &dyn Host,
    data: &Compound,
    mining: bool,
    results: Vec<ItemStack>,
) -> FinishedOperation {
    FinishedOperation {
        kind: if mining { "geo_mining" } else { "crafting" },
        total_ticks: nonnegative_tick(data, TOTAL),
        ingredients: operation_ingredients(host, data),
        results,
        returns_bucket: false,
    }
}

fn generator_finished(host: &dyn Host, data: &Compound) -> FinishedOperation {
    let returns_bucket = matches!(data.get(&RETURNS_BUCKET.into()), Some(Tag::Byte(1)));
    FinishedOperation {
        kind: "fuel",
        total_ticks: nonnegative_tick(data, TOTAL),
        ingredients: operation_ingredients(host, data),
        results: returns_bucket
            .then(|| Kind::Vanilla("minecraft:bucket").stack(host, 1))
            .flatten()
            .into_iter()
            .collect(),
        returns_bucket,
    }
}

fn operation_ingredients(host: &dyn Host, data: &Compound) -> Vec<ItemStack> {
    data.get(&OPERATION_INGREDIENTS.into())
        .and_then(|saved| decode_stacks(host, saved, SMELTERY_INPUT.len()))
        .unwrap_or_default()
}

/// Runs one Paper machine tick, after power allocation. Caller journals the
/// returned charge with these state writes so a refused debit cannot cook for free.
pub(crate) fn tick(
    host: &mut dyn ServerHost,
    level: LevelRef,
    settings: Settings,
    rolls: &Rolls,
    pos: Position,
    id: &str,
    charge: u32,
    furnace_recipes: &FurnaceRecipes,
) -> Option<MachineTick> {
    let furnace = ElectricMachine::for_item(id)?;
    if matches!(furnace.family, RecipeFamily::OilPump) && !Resource::Oil.enabled() {
        return None;
    }
    let storage = furnace.storage(level, pos);
    let data = data_at(host, storage)?;
    if matches!(furnace.family, RecipeFamily::Advanced(spec) if spec.family == advanced_processing::Family::ChargingBench)
    {
        return charge_items(host, storage, data, charge).map(MachineTick::running);
    }
    if let Some(saved) = data.get(&PENDING.into()) {
        let remaining = remaining(&data)?;
        let mining = matches!(furnace.family, RecipeFamily::GeoMiner);
        let next_charge = pending_charge(furnace, remaining, charge)?;
        if remaining > 0 {
            let mut next = data;
            next.insert(REMAINING.into(), Tag::Int(remaining as i32 - 1));
            return save(host, storage, next).then_some(MachineTick::running(next_charge));
        }
        let indices = if mining {
            0..geology::MINER_OUTPUT.len()
        } else {
            OUTPUT[0]..OUTPUT[1] + 1
        };
        let outputs = decode_pending(host, saved)?;
        let completed = machine_finished(host, &data, mining, outputs);
        return host
            .transaction(|host, tx| {
                for output in &completed.results {
                    let resource = ItemResource::of(output);
                    let limit = max_stack(host, &resource);
                    let mut left = output.count();
                    for index in indices.clone() {
                        left = push_output(
                            host,
                            tx,
                            place(level, pos, index),
                            &resource,
                            limit,
                            left,
                            OutputOverflow::Retry,
                        )?;
                        if left == 0 {
                            break;
                        }
                    }
                    if left != 0 {
                        return Err(());
                    }
                }
                let mut next = data_at(host, storage).ok_or(())?;
                next.remove(&PENDING.into());
                next.remove(&REMAINING.into());
                next.remove(&TOTAL.into());
                next.remove(&OPERATION_INGREDIENTS.into());
                next.remove(&OPERATION_MACHINE.into());
                save(host, storage, next)
                    .then_some(MachineTick {
                        charge: next_charge,
                        completed: Some(completed),
                    })
                    .ok_or(())
            })
            .ok();
    }

    if matches!(furnace.family, RecipeFamily::GeoMiner) {
        let Mining::Available(resource) = geo_deposits::mining(host, level, pos).ok()? else {
            return None;
        };
        let output = resource.item().stack(host, 1)?;
        if !miner_fits(host, &data, &output) {
            return None;
        }
        let pending = encode_pending(host, &[output])?;
        let ticks = i32::try_from(furnace.work_ticks).ok()?;
        return host
            .transaction(|host, _| {
                geo_deposits::reserve_one(host, level, pos, resource)?;
                let mut next = data;
                set_pending(&mut next, furnace.id, pending, ticks);
                save(host, storage, next)
                    .then_some(MachineTick::running(charge))
                    .ok_or(())
            })
            .ok();
    }
    let (run, saved_ingredients) = if let Some(spec) = furnace.enchanting() {
        let viewed = VIEWERS.has_viewer(host, storage, furnace);
        let dimension = level.dimension().id(host)?;
        live_enchantment(host, &data, spec, &dimension, pos, viewed)?
    } else {
        let run = if matches!(furnace.family, RecipeFamily::ProduceCollector) {
            find_produce(host, &data, |recipe| {
                recipe.has_animal(host, level, pos, settings.produce_collector_range)
            })
        } else {
            find_recipe(
                host,
                &data,
                furnace,
                settings,
                false,
                furnace_recipes,
                |bound| rolls.next(host, level, bound),
            )
        }?;
        let ingredients = run.ingredients(host)?;
        (run, ingredients)
    };
    let pumping_oil = matches!(furnace.family, RecipeFamily::OilPump);
    if pumping_oil
        && geo_deposits::supply(host, level, pos, Resource::Oil)
            .ok()?
            .unwrap_or(0)
            == 0
    {
        let (index, bucket, _) = run.inputs.first()?;
        // Paper clears the entire input even when some of these empty buckets will not fit.
        return move_input_to_output(host, level, pos, *index, bucket, OutputOverflow::Discard)
            .then_some(MachineTick::running(charge));
    }
    let saved_result = encode_pending(host, &run.outputs)?;
    let work_ticks = i32::try_from(run.work_override.unwrap_or(furnace.work_ticks)).ok()?;
    host.transaction(|host, tx| {
        if pumping_oil {
            geo_deposits::reserve_one(host, level, pos, Resource::Oil)?;
        }
        for (index, input, amount) in run.inputs {
            if place(level, pos, index).extract(host, tx, &ItemResource::of(&input), amount)
                != amount
            {
                return Err(());
            }
        }
        let mut next = data_at(host, storage).ok_or(())?;
        set_pending(&mut next, furnace.id, saved_result, work_ticks);
        next.insert(OPERATION_INGREDIENTS.into(), saved_ingredients);
        save(host, storage, next)
            .then_some(MachineTick::running(charge))
            .ok_or(())
    })
    .ok()
}

fn pending_charge(machine: ElectricMachine, remaining: u32, charge: u32) -> Option<u32> {
    if remaining == 0 && matches!(machine.family, RecipeFamily::GeoMiner) {
        Some(charge)
    } else {
        charge.checked_sub(machine.cost)
    }
}

fn set_pending(data: &mut Compound, machine: &str, pending: Tag, ticks: i32) {
    data.insert(PENDING.into(), pending);
    data.insert(OPERATION_MACHINE.into(), Tag::String(machine.into()));
    data.insert(REMAINING.into(), Tag::Int(ticks));
    data.insert(TOTAL.into(), Tag::Int(ticks));
}

pub(crate) fn geo_mining_resource(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Option<Resource> {
    let data = data_at(
        host,
        Storage {
            level,
            pos,
            plain: false,
            fuel_generator: None,
        },
    )?;
    geo_operation_resource(host, &data)
}

fn geo_operation_resource(host: &dyn Host, data: &Compound) -> Option<Resource> {
    let results = decode_pending(host, data.get(&PENDING.into())?)?;
    let [result] = results.as_slice() else {
        return None;
    };
    geo_deposits::MINER_RESOURCES
        .into_iter()
        .find(|resource| resource.item().matches(host, result))
}

fn miner_fits(host: &dyn Host, data: &Compound, output: &ItemStack) -> bool {
    let resource = ItemResource::of(output);
    let limit = max_stack(host, &resource);
    geology::MINER_SLOT_KEYS
        .iter()
        .any(|key| {
            checked_slot(host, data, key).is_ok_and(|slot| {
                output_space(host, limit, &resource, slot.as_ref()) >= output.count()
            })
        })
}

fn find_produce(
    host: &dyn ServerHost,
    data: &Compound,
    has_animal: impl Fn(produce_collector::Produce) -> bool,
) -> Option<RecipeRun> {
    for index in INPUT {
        let Some(input) = stack_in(host, data, index) else {
            continue;
        };
        for &recipe in produce_collector::RECIPES {
            if advanced_processing::matches_input(host, recipe.input, &input)
                && let Some(output) = recipe.output.stack(host, 1)
                && fits(host, data, &output)
                && has_animal(recipe)
            {
                return Some(RecipeRun::single(
                    index,
                    input,
                    recipe.input.stack(host, 1)?,
                    output,
                ));
            }
        }
    }
    None
}

fn charge_items(
    host: &mut dyn ServerHost,
    storage: Storage,
    mut data: Compound,
    charge: u32,
) -> Option<u32> {
    let next_charge = charge.checked_sub(charging_bench::COST)?;
    for slot in INPUT {
        let Some(stack) = stack_in(host, &data, slot) else {
            continue;
        };
        match charging_bench::action(host, &stack) {
            Some(charging_bench::Action::Charge(charged)) => {
                return (write_stack(host, &mut data, slot, Some(charged))
                    && save(host, storage, data))
                .then_some(next_charge);
            }
            Some(charging_bench::Action::ReturnFull) => {
                return move_input_to_output(
                    host,
                    storage.level,
                    storage.pos,
                    slot,
                    &stack,
                    OutputOverflow::Retry,
                )
                .then_some(charge);
            }
            Some(charging_bench::Action::ReturnOther) => {
                if move_input_to_output(
                    host,
                    storage.level,
                    storage.pos,
                    slot,
                    &stack,
                    OutputOverflow::Retry,
                ) {
                    data = data_at(host, storage)?;
                }
            }
            None => {}
        }
    }
    None
}

#[derive(Clone, Copy)]
enum OutputOverflow {
    Retry,
    Discard,
}

fn move_input_to_output(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    index: usize,
    stack: &ItemStack,
    overflow: OutputOverflow,
) -> bool {
    let resource = ItemResource::of(stack);
    let discard = matches!(overflow, OutputOverflow::Discard);
    let limit = max_stack(host, &resource);
    if limit == 0 {
        return false;
    }
    host.transaction(|host, tx| {
        let mut left = stack.count();
        for output in OUTPUT {
            left = push_output(
                host,
                tx,
                place(level, pos, output),
                &resource,
                limit,
                left,
                overflow,
            )?;
            if left == 0 {
                break;
            }
        }
        if (left == 0 || discard)
            && place(level, pos, index).extract(host, tx, &resource, stack.count()) == stack.count()
        {
            Ok(())
        } else {
            Err(())
        }
    })
    .is_ok()
}

/// Advance one generator when its regulator polls it. The caller journals
/// both the fuel operation and delivery into the network buffers.
pub(crate) fn generate(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    charge: u32,
    tagged: &TagFuels,
) -> Result<(u32, Option<FinishedOperation>), ()> {
    let machine = ElectricMachine::for_item(id).ok_or(())?;
    let RecipeFamily::Fuel(generator) = machine.family else {
        return Err(());
    };
    let storage = machine.storage(level, pos);
    let mut data = data_at(host, storage).ok_or(())?;
    let mut produced = 0;
    let mut completed = None;
    match remaining(&data) {
        Some(0) => {
            let returns_bucket = matches!(data.get(&RETURNS_BUCKET.into()), Some(Tag::Byte(1)));
            if returns_bucket {
                let bucket = Kind::Vanilla("minecraft:bucket").stack(host, 1).ok_or(())?;
                let limit = max_stack(host, &ItemResource::of(&bucket));
                // A known full inventory finishes the operation on Paper. An
                // unreadable stack is reserved until its item can be loaded.
                let mut retry = false;
                for index in OUTPUT {
                    let Ok(stack) = checked_slot(host, &data, SLOTS[index]) else {
                        retry = true;
                        continue;
                    };
                    // DirtyChestMenu.pushItem grows the resident stack. A
                    // restored bucket can explicitly carry vanilla defaults.
                    let next = match stack {
                        None if limit > 0 => bucket,
                        Some(mut existing)
                            if existing.item() == bucket.item()
                                && existing.count() < limit
                                && crate::auto_crafter::plain_ingredient(host, &existing) =>
                        {
                            existing.grow(1).map_err(|_| ())?;
                            existing
                        }
                        _ => continue,
                    };
                    write_stack(host, &mut data, index, Some(next))
                        .then_some(())
                        .ok_or(())?;
                    retry = false;
                    break;
                }
                if retry {
                    return Ok((0, None));
                }
            }
            completed = Some(generator_finished(host, &data));
            data.remove(&OPERATION_MACHINE.into());
            data.remove(&OPERATION_INGREDIENTS.into());
            data.remove(&RETURNS_BUCKET.into());
            data.remove(&REMAINING.into());
            data.remove(&TOTAL.into());
            data.remove(&FUEL_DISPLAY_REMAINING.into());
        }
        Some(remaining) => {
            let viewed = VIEWERS.has_viewer(host, storage, machine);
            let Some(energy) = advance_fuel(&mut data, generator, remaining, charge, viewed) else {
                return Ok((0, None));
            };
            produced = energy;
        }
        None => {
            // A missing item definition can hide a higher priority fuel.
            // Defer ignition rather than burn the other slot out of order.
            let [Ok(left), Ok(right)] = INPUT.map(|index| checked_slot(host, &data, SLOTS[index]))
            else {
                return Ok((0, None));
            };
            let Some((index, stack, fuel)) = INPUT
                .into_iter()
                .zip([left, right])
                .filter_map(|(index, stack)| {
                    let stack = stack?;
                    let fuel = generator.fuel(host, tagged, &stack)?;
                    Some((index, stack, fuel))
                })
                .min_by_key(|(_, _, fuel)| fuel.order)
            else {
                return Ok((0, None));
            };
            let Some(ingredients) = generator
                .registered_input(host, &fuel, &stack)
                .and_then(|ingredient| encode_pending(host, &[ingredient]))
            else {
                return Ok((0, None));
            };
            data.insert(OPERATION_INGREDIENTS.into(), ingredients);
            write_stack(host, &mut data, index, stack.shrink(1))
                .then_some(())
                .ok_or(())?;
            let ticks = i32::try_from(fuel.ticks).map_err(|_| ())?;
            data.insert(REMAINING.into(), Tag::Int(ticks));
            data.insert(TOTAL.into(), Tag::Int(ticks));
            data.insert(
                RETURNS_BUCKET.into(),
                Tag::Byte(i8::from(fuel.returns_bucket)),
            );
        }
    }
    save(host, storage, data)
        .then_some((produced, completed))
        .ok_or(())
}

fn advance_fuel(
    data: &mut Compound,
    generator: &Generator,
    remaining: u32,
    charge: u32,
    viewed: bool,
) -> Option<u32> {
    // Paper updates the menu only if it is open, before checking room for energy.
    let changed = viewed && nonnegative_tick(data, FUEL_DISPLAY_REMAINING) != Some(remaining);
    if changed {
        data.insert(FUEL_DISPLAY_REMAINING.into(), Tag::Int(remaining as i32));
    }
    if generator.capacity.saturating_sub(charge) < generator.production {
        return changed.then_some(0);
    }
    data.insert(REMAINING.into(), Tag::Int(remaining as i32 - 1));
    Some(generator.production)
}

pub(crate) fn prepare_paper_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    items: BTreeMap<u32, ItemStack>,
) -> Result<Compound, String> {
    let machine = ElectricMachine::for_item(id)
        .filter(|_| level.in_place(host))
        .ok_or("The electric machine is not supported in this level.")?;
    let storage = machine.storage(level, pos);
    let installed = network_runtime::factory_identity(host, level, pos);
    match installed.as_deref() {
        Some(current) if current == id => {}
        Some(_) => return Err("A different electric machine is installed.".into()),
        None => {
            if !level
                .block_state(host, pos)
                .is_some_and(|state| machine.accepts_carrier(&state.block().id(host)))
            {
                return Err("Load the matching Paper machine block first.".into());
            }
            if storage.plain && host.block_entity(level, pos).is_some() {
                return Err(
                    "The machine location is occupied by a different block inventory.".into(),
                );
            }
            if !storage.plain && host.block_entity(level, pos).is_none() {
                return Err("The resident machine block entity is unavailable.".into());
            }
            if id == "REFINERY"
                && level.block_property(host, pos, "extended").as_deref() != Some("false")
            {
                return Err("Load the original, unextended Paper refinery block first.".into());
            }
            if matches!(machine.carrier, "minecraft:furnace" | "minecraft:smoker") {
                if level.block_property(host, pos, "lit").as_deref() != Some("false") {
                    return Err("Load the original, unlit Paper furnace block first.".into());
                }
                let handler = level
                    .capability(host, &ITEMS, pos, None)
                    .ok_or("The resident furnace inventory is unavailable.")?;
                if (0..handler.size(host)).any(|slot| handler.amount(host, slot) != 0) {
                    return Err("The resident vanilla furnace already contains items.".into());
                }
            }
        }
    }
    let restored = prepare_paper_slots(host, machine, items)?;
    let inventory = if let Some(id) = storage.fuel_generator {
        match network_runtime::inspect_fuel_inventory(host, level, pos, id)
            .map_err(|_| "Could not read the generator inventory.")?
        {
            Some(inventory) => Some(inventory),
            None => legacy_inventory(host, storage),
        }
    } else {
        data_at(host, storage)
    };
    check_import(
        &inventory.ok_or("Could not read the electric machine inventory.")?,
        &restored,
    )?;
    Ok(restored)
}

fn prepare_paper_slots(
    host: &dyn Host,
    machine: ElectricMachine,
    items: BTreeMap<u32, ItemStack>,
) -> Result<Compound, String> {
    let mut restored = Compound::new();
    for (paper_slot, stack) in items {
        if machine.paper_control(host, paper_slot, &stack) {
            continue;
        }
        let Some(index) = machine
            .menu_slots()
            .iter()
            .position(|&slot| slot as u32 == paper_slot)
        else {
            return Err(format!(
                "Unexpected electric machine inventory slot {paper_slot}."
            ));
        };
        if stack.count() > max_stack(host, &ItemResource::of(&stack))
            || !write_slot(host, &mut restored, machine.slot_keys()[index], Some(stack))
        {
            return Err(format!("Cannot restore the stack in slot {paper_slot}."));
        }
    }
    Ok(restored)
}

fn check_import(data: &Compound, restored: &Compound) -> Result<bool, String> {
    if let Some(previous) = data.get(&IMPORT.into()) {
        return if previous == &Tag::Compound(restored.clone()) {
            Ok(true)
        } else {
            Err("A different Paper inventory was restored here already.".into())
        };
    }
    if !assemblers::only_controls(data) {
        return Err(
            "The electric machine already holds local inventory or processing state.".into(),
        );
    }
    Ok(false)
}

pub(crate) fn restore_paper_assembler_controls(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    metadata: &toml::Table,
) -> Result<(), String> {
    if assemblers::by_id(id).is_none() {
        return Ok(());
    }
    let controls = assemblers::Controls::from_paper(metadata)?;
    let storage = ElectricMachine::for_item(id)
        .ok_or("Unknown entity assembler.")?
        .storage(level, pos);
    let mut data = data_at(host, storage).ok_or("Could not read the entity assembler.")?;
    if !controls.restore(&mut data) || save(host, storage, data) {
        Ok(())
    } else {
        Err("Could not save the entity assembler controls.".into())
    }
}

pub(crate) fn restore_paper_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
    restored: Compound,
) -> Result<(), String> {
    if network_runtime::factory_identity(host, level, pos).as_deref() != Some(id) {
        return Err("A matching electric machine must be installed first.".into());
    }
    let storage = ElectricMachine::for_item(id)
        .ok_or("Unknown electric machine.")?
        .storage(level, pos);
    let mut data =
        data_at(host, storage).ok_or("Could not read the electric machine inventory.")?;
    if check_import(&data, &restored)? {
        return Ok(());
    }
    data.extend(restored.clone());
    data.insert(IMPORT.into(), Tag::Compound(restored));
    save(host, storage, data)
        .then_some(())
        .ok_or("Could not save the electric machine inventory.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{prelude::ItemsHost, testing::FakeHost};

    #[test]
    fn machine_processor_state_survives_chunk_reload_but_not_a_cold_server_or_rollback() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        for (index, plain, name) in [
            (0, false, PENDING),
            (1, true, reactors::OPERATION),
            (2, true, RETURNS_BUCKET),
        ] {
            let pos = [index, 66, 2];
            host.level.block_entity(pos);
            let storage = Storage {
                level,
                pos,
                plain,
                fuel_generator: None,
            };
            let inventory = Compound::from([
                ("19".into(), Tag::String("untouched inventory".into())),
                (IMPORT.into(), Tag::Compound(Compound::new())),
            ]);
            let mut running = inventory.clone();
            running.insert(name.into(), Tag::Int(4));
            running.insert(REMAINING.into(), Tag::Int(7));
            assert!(save(&mut host, storage, running.clone()));
            let saved = saved_inventory(&mut host, storage).unwrap();
            assert!(!saved.contains_key(&name.into()));
            assert_eq!(saved.get(&RUNNING.into()), Some(&Tag::Byte(1)));
            // Rehydrate only the chunk/BE data while keeping the same server's operation.
            assert!(save_inventory(&mut host, storage, saved.clone()));
            assert_eq!(data_at(&mut host, storage), Some(running.clone()));
            let aborted = host.transaction(|host, _| {
                assert!(save(host, storage, inventory.clone()));
                assert_eq!(data_at(host, storage), Some(inventory.clone()));
                Err::<(), _>(())
            });
            assert!(aborted.is_err());
            assert_eq!(data_at(&mut host, storage), Some(running.clone()));

            // Load an actual serialized attachment snapshot in a fresh server.
            let world_save = host.attachments.to_nbt();
            let mut cold = FakeHost::new();
            cold.level.block_entity(pos);
            cold.attachments.read_saved_over(world_save);
            assert_eq!(data_at(&mut cold, storage), Some(inventory.clone()));
            // Older Horizon snapshots mixed operation fields and persistent inventory.
            assert!(save_inventory(&mut cold, storage, running));
            assert_eq!(data_at(&mut cold, storage), Some(inventory.clone()));
            assert!(save(&mut host, storage, inventory.clone()));
            assert_eq!(saved_inventory(&mut host, storage), Some(inventory));
            let key = operation_key(&host, storage).unwrap();
            assert!(
                !mod_api::AttachmentStore::holds(
                    &mut host.attachments,
                    Holder::Server,
                    "slimefun",
                    &key
                )
                .unwrap()
            );
        }
    }

    #[test]
    fn machine_guard_checks_real_slots_and_never_counts_menu_controls_as_stock() {
        let host = recipe_host(["minecraft:stick"]);
        let valid = Kind::Vanilla("minecraft:stick").stack(&host, 1).unwrap();
        for (id, last, control) in [
            ("AUTO_DRIER", "25", "29"),
            ("ELECTRIC_SMELTERY_2", "29", "22"),
            (
                "GEO_MINER",
                *geology::MINER_SLOT_KEYS.last().unwrap(),
                "background",
            ),
            ("XP_COLLECTOR", "24", "25"),
            ("REACTOR_ACCESS_PORT", "28", "29"),
        ] {
            let machine = ElectricMachine::for_item(id).expect(id);
            let mut data = Compound::from([(control.into(), Tag::String("control".into()))]);
            assert!(readable_slots(&host, machine, &data), "{id}");
            for count in [0, -1, 100] {
                let mut stack = valid.to_nbt(&host).unwrap();
                stack.insert("count".into(), Tag::Int(count));
                data.insert(last.into(), Tag::Compound(stack));
                assert!(!readable_slots(&host, machine, &data), "{id}");
            }
            assert!(write_slot(&host, &mut data, last, Some(valid.clone())));
            assert!(readable_slots(&host, machine, &data), "{id}");
        }
    }

    #[test]
    fn paper_explosions_keep_only_actual_machine_inventory_in_slot_order() {
        let host = recipe_host(["minecraft:stick", "minecraft:diamond"]);
        let mut stored = Compound::new();
        let mut expected = BTreeMap::new();
        for &key in SLOTS.iter().chain(geology::MINER_SLOT_KEYS) {
            let mut item = Kind::Vanilla("minecraft:stick").stack(&host, 3).unwrap();
            item.apply_components(&Compound::from([(
                "minecraft:custom_name".into(),
                Tag::compound([("text", Tag::String(key.into()))]),
            )]))
            .unwrap();
            assert!(write_slot(&host, &mut stored, key, Some(item.clone())));
            expected.insert(key, item);
        }
        let pending = Kind::Vanilla("minecraft:diamond").stack(&host, 1).unwrap();
        stored.insert(
            PENDING.into(),
            Tag::List(vec![Tag::Compound(pending.to_nbt(&host).unwrap())]),
        );
        stored.insert(REMAINING.into(), Tag::Int(5));
        assert!(write_slot(&host, &mut stored, "22", Some(pending)));

        let cases: &[(&str, &[&str])] = &[
            ("AUTO_DRIER", &["19", "20", "24", "25"]),
            (fuel_generators::BIO_REACTOR.id(), &["19", "20", "24", "25"]),
            (
                "ELECTRIC_SMELTERY_2",
                &["10", "11", "19", "20", "28", "29", "24", "25"],
            ),
            ("GEO_MINER", geology::MINER_SLOT_KEYS),
            ("XP_COLLECTOR", &["19", "20", "24"]),
            (
                "TREE_GROWTH_ACCELERATOR",
                &["19", "20", "24", "25", "10", "11", "28"],
            ),
            (
                "NUCLEAR_REACTOR",
                &["19", "20", "24", "25", "10", "11", "28"],
            ),
            (
                "REACTOR_ACCESS_PORT",
                &["19", "20", "24", "25", "10", "11", "28"],
            ),
        ];
        for &(id, keys) in cases {
            let machine = ElectricMachine::for_item(id).expect(id);
            let drops = machine_break_items(&host, machine, &stored);
            assert_eq!(
                drops,
                keys.iter()
                    .map(|key| expected[key].clone())
                    .collect::<Vec<_>>(),
                "{id}"
            );
            assert_eq!(
                machine_break_items(&host, machine, &Compound::new()),
                Vec::new(),
                "{id}"
            );
        }
        assert!(placed_machine("AUTO_DRIER", "minecraft:smoker").is_some());
        assert!(placed_machine("AUTO_DRIER", "minecraft:furnace").is_none());
        assert!(placed_machine("GEO_MINER", "minecraft:player_wall_head").is_some());
        assert!(placed_machine("ENERGY_REGULATOR", "minecraft:player_head").is_none());
        for id in ["IRON_GOLEM_ASSEMBLER", "WITHER_ASSEMBLER"] {
            assert!(
                ElectricMachine::for_item(id)
                    .unwrap()
                    .withstands_explosions()
            );
        }
        assert!(
            !ElectricMachine::for_item("AUTO_DRIER")
                .unwrap()
                .withstands_explosions()
        );
    }

    fn find_recipe(
        host: &dyn ServerHost,
        data: &Compound,
        machine: ElectricMachine,
        settings: Settings,
        enchantment_viewed: bool,
        roll: impl FnMut(u32) -> Option<u32>,
    ) -> Option<RecipeRun> {
        super::find_recipe(
            host,
            data,
            machine,
            settings,
            enchantment_viewed,
            &FurnaceRecipes::default(),
            roll,
        )
    }

    #[test]
    fn refinery_recognizes_an_original_legacy_oil_bucket_without_accepting_other_heads() {
        use crate::heated_pressure::BUCKET_OF_OIL;
        let host = recipe_host(["minecraft:player_head"]);
        let run = |input: ItemStack| {
            let mut data = Compound::new();
            assert!(write_stack(&host, &mut data, INPUT[1], Some(input)));
            test_recipe(
                &host,
                "REFINERY",
                &data,
                Settings::default(),
                |_| unreachable!(),
            )
        };
        let mut oil = BUCKET_OF_OIL
            .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
            .unwrap();
        let mut parts = oil.components().unwrap().as_nbt().clone();
        parts.remove(&"minecraft:custom_data".into());
        oil.set_components(parts.clone()).unwrap();
        let refined = run(oil.clone()).unwrap();
        assert_eq!(refined.inputs, [(INPUT[1], oil.clone(), 1)]);
        assert_eq!(
            refined.outputs,
            [fuel_generators::BUCKET_OF_FUEL.stack(&host, 1).unwrap()]
        );
        assert_eq!(refined.work_override, Some(80));

        let mut wrong_id = oil.clone();
        wrong_id
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("BUCKET_OF_FUEL"),
            )]))
            .unwrap();
        assert!(run(wrong_id).is_none());
        let mut wrong_skin = oil.clone();
        let fuel = fuel_generators::BUCKET_OF_FUEL.stack(&host, 1).unwrap();
        wrong_skin.copy_component_from(&fuel, "minecraft:profile");
        assert!(run(wrong_skin).is_none());
        parts.remove(&"minecraft:profile".into());
        oil.set_components(parts).unwrap();
        assert!(run(oil).is_none());
    }

    #[test]
    fn electric_furnace_and_washer_accept_neutral_patches_and_preserve_the_paid_stack() {
        let mut host = recipe_host(["minecraft:sand", "minecraft:glass", SALT.material()]);
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component("minecraft:sand", limit, Tag::Int(64));
        let mut sand = Kind::Vanilla("minecraft:sand").stack(&host, 7).unwrap();
        let glass = Kind::Vanilla("minecraft:glass").stack(&host, 1).unwrap();
        let recipes = FurnaceRecipes(vec![(Arc::from([sand.item()]), glass.clone())]);
        for (machine, expected) in [
            ("ELECTRIC_FURNACE", glass),
            ("ELECTRIC_DUST_WASHER_2", SALT.stack(&host, 1).unwrap()),
        ] {
            let run = |input: ItemStack| {
                let mut data = Compound::new();
                assert!(write_stack(&host, &mut data, INPUT[0], Some(input)));
                super::find_recipe(
                    &host,
                    &data,
                    ElectricMachine::for_item(machine).unwrap(),
                    Settings::default(),
                    false,
                    &recipes,
                    |_| unreachable!(),
                )
            };
            sand.set_components(Compound::from([(limit.into(), Tag::Int(64))]))
                .unwrap();
            let plan = run(sand.clone()).unwrap();
            assert_eq!(plan.inputs, [(INPUT[0], sand.clone(), 1)]);
            assert_eq!(plan.outputs, [expected]);
            for (name, value) in [
                (limit, Tag::Int(16)),
                ("minecraft:custom_name", Tag::String("Saved sand".into())),
                (
                    "minecraft:custom_data",
                    crate::items::paper_item_data("BATTERY"),
                ),
            ] {
                sand.set_components(Compound::from([(name.into(), value)]))
                    .unwrap();
                assert!(run(sand.clone()).is_none());
            }
        }
    }

    #[test]
    fn electric_furnaces_capture_ordered_recipes_and_exact_outputs_at_registration() {
        let host = recipe_host([
            "minecraft:amethyst_shard",
            "minecraft:lapis_lazuli",
            "minecraft:blue_dye",
            "minecraft:red_dye",
        ]);
        let a = Kind::Vanilla("minecraft:amethyst_shard").stack(&host, 1).unwrap();
        let b = Kind::Vanilla("minecraft:lapis_lazuli").stack(&host, 1).unwrap();
        let mut blue = Kind::Vanilla("minecraft:blue_dye").stack(&host, 2).unwrap();
        let red = Kind::Vanilla("minecraft:red_dye").stack(&host, 1).unwrap();
        let name = Compound::from([(
            "minecraft:custom_name".into(),
            crate::hologram_projector::colored_lore("&9Startup Dye"),
        )]);
        blue.apply_components(&name).unwrap();
        let recipe = |ingredients: &[&str], output: ItemStack| {
            let mut recipe = mod_api::Recipe::new(
                "pigeonprobe:smelt",
                "minecraft:smelting",
                Arc::new(serde_json::Value::Null),
            );
            recipe.ingredients = vec![mod_api::Ingredient::of(
                ingredients.iter().map(|id| (*id).to_owned()).collect(),
            )];
            recipe.results.push(output);
            recipe
        };
        let keys = |ingredient: &mod_api::Ingredient| {
            if ingredient.custom.is_some() {
                return None;
            }
            ingredient
                .order
                .iter()
                .map(|id| host.item_key(&Identifier::parse(id).ok()?))
                .collect::<Option<Vec<_>>>()
                .map(Arc::from)
        };
        // These stand in for the publication events before and after a pack edit.
        let mut data = [
            recipe(&["minecraft:amethyst_shard"], red.clone()),
            recipe(&["minecraft:lapis_lazuli", "minecraft:amethyst_shard"], blue.clone()),
            recipe(&["minecraft:amethyst_shard"], red.clone()),
        ];
        data[0].ingredients[0].custom = Some(("pigeonprobe:exact".into(), Compound::new()));
        let registered = FurnaceRecipes::resolve(&data, keys);
        data[1].results[0] = red.clone();
        let restarted = FurnaceRecipes::resolve(&data, keys);

        let both = [Some(a.clone()), Some(b.clone())];
        let first = registered.find(&host, &both).unwrap();
        assert_eq!(first.inputs, [(INPUT[1], b, 1)]);
        assert_eq!(first.outputs, vec![blue.clone()]);

        let only_shard = [None, Some(a.clone())];
        assert_eq!(
            registered.find(&host, &only_shard).unwrap().outputs,
            vec![blue.clone()]
        );
        assert_eq!(
            restarted.find(&host, &only_shard).unwrap().outputs,
            vec![red]
        );
        let mut renamed = a;
        renamed.apply_components(&name).unwrap();
        assert_eq!(registered.material_output(renamed.item()), Some(&blue));
        assert!(registered.find(&host, &[Some(renamed), None]).is_none());
    }

    #[test]
    fn factory_slots_render_paper_progress_for_enchantment_machines_and_geo() {
        #[rustfmt::skip]
        let cases = [
            ("AUTO_ENCHANTER_2", 22, "minecraft:golden_chestplate", 112, 29, 50, 60, "gold", 8, "40.0%", "15s"),
            ("AUTO_DISENCHANTER_2", 22, "minecraft:diamond_chestplate", 528, 39, 60, 320, "gold", 6, "33.0%", "20s"),
            ("BOOK_BINDER", 22, "minecraft:iron_chestplate", 240, 19, 50, 80, "yellow", 12, "60.0%", "10s"),
            ("GEO_MINER", 4, "minecraft:diamond_pickaxe", 1561, 7, 14, 777, "yellow", 10, "50.0%", "3s"),
            ("ELECTRIC_FURNACE", 22, "minecraft:flint_and_steel", 64, 6, 8, 56, "dark_red", 2, "13.0%", "3s"),
        ];
        let mut host = recipe_host([
            "minecraft:black_stained_glass_pane",
            "minecraft:golden_chestplate",
            "minecraft:diamond_chestplate",
            "minecraft:iron_chestplate",
            "minecraft:diamond_pickaxe",
            "minecraft:flint_and_steel",
        ]);
        for (id, slot, icon, maximum, remaining, total, damage, color, filled, percent, time) in
            cases
        {
            host.registries
                .item_component(icon, "minecraft:max_damage", Tag::Int(maximum));
            let machine = ElectricMachine::for_item(id).unwrap();
            let idle = menu_items(&host, &Compound::new(), machine);
            assert_eq!(
                idle[slot].as_ref().unwrap().item(),
                host.item_key(&Identifier::parse("minecraft:black_stained_glass_pane").unwrap())
                    .unwrap()
            );
            let state = Compound::from([
                (REMAINING.into(), Tag::Int(remaining)),
                (TOTAL.into(), Tag::Int(total)),
            ]);
            let displayed = menu_items(&host, &state, machine);
            let item = displayed[slot].as_ref().unwrap();
            assert_eq!(
                item.item(),
                host.item_key(&Identifier::parse(icon).unwrap()).unwrap()
            );
            assert_eq!(item.damage_component(), Some(damage));
            let patch = item.components().unwrap().as_nbt();
            assert_eq!(
                patch
                    .get(&"minecraft:custom_name".into())
                    .and_then(|name| name.get("extra")),
                Some(&Tag::List(vec![Tag::String(" ".into())]))
            );
            assert_eq!(
                patch.get(&"minecraft:lore".into()),
                Some(&Tag::List(vec![
                    Tag::compound([
                        ("text", Tag::String("".into())),
                        (
                            "extra",
                            Tag::List(vec![
                                crate::items::text(&":".repeat(filled), color, false),
                                crate::items::text(
                                    &format!("{} - {percent}", ":".repeat(20 - filled)),
                                    "gray",
                                    false
                                ),
                            ])
                        ),
                    ]),
                    Tag::String("".into()),
                    crate::items::text(time, "gray", false),
                ]))
            );
            assert_eq!(
                patch
                    .get(&"minecraft:tooltip_display".into())
                    .and_then(|display| display.get("hidden_components")),
                Some(&Tag::List(vec![Tag::String(
                    "minecraft:attribute_modifiers".into()
                )])),
            );
        }
    }

    #[test]
    fn animal_machines_keep_the_paper_seven_input_layout_and_crafting() {
        use crate::{items, networks::Component, recipes};

        let host = recipe_host(["minecraft:cyan_stained_glass_pane"]);
        for (spec, cost, research, recipe) in [
            (
                "AUTO_BREEDER",
                60,
                25,
                [
                    Some("GOLD_18K"),
                    Some("CAN"),
                    Some("GOLD_18K"),
                    Some("ELECTRIC_MOTOR"),
                    Some("minecraft:hay_block"),
                    Some("ELECTRIC_MOTOR"),
                    Some("LEAD_INGOT"),
                    Some("FOOD_FABRICATOR"),
                    Some("LEAD_INGOT"),
                ],
            ),
            (
                "ANIMAL_GROWTH_ACCELERATOR",
                14,
                32,
                [
                    None,
                    Some("BLISTERING_INGOT_3"),
                    None,
                    Some("ELECTRIC_MOTOR"),
                    Some("ORGANIC_FOOD_WHEAT"),
                    Some("ELECTRIC_MOTOR"),
                    Some("REINFORCED_ALLOY_INGOT"),
                    Some("AUTO_BREEDER"),
                    Some("REINFORCED_ALLOY_INGOT"),
                ],
            ),
        ] {
            assert!(items::network_item(spec).is_some());
            assert!(matches!(
                Component::for_item(spec),
                Some(Component::ElectricMachine {
                    capacity: 1024,
                    carrier: "minecraft:hay_block"
                })
            ));
            let craft = recipes::crafting()
                .find(|recipe| recipe.output.kind.id() == spec)
                .unwrap();
            assert_eq!(craft.inputs.map(|kind| kind.map(Kind::id)), recipe);
            let machine = ElectricMachine::for_item(spec).unwrap();
            assert_eq!(machine.cost, cost);
            assert_eq!(machine.research.cost, research);
            assert_eq!(machine.menu_slots(), [10, 11, 12, 13, 14, 15, 16]);
            assert!((0..7).all(|slot| machine.input_slot(slot)));
            assert!(!machine.input_slot(7));
            let menu = menu_items(&host, &Compound::new(), machine);
            assert_eq!(menu.len(), 27);
            assert_eq!(
                menu.iter()
                    .enumerate()
                    .filter_map(|(slot, item)| item.is_none().then_some(slot))
                    .collect::<Vec<_>>(),
                machine.menu_slots(),
            );
        }
    }

    #[test]
    fn geo_miner_reads_every_output_without_exposing_an_input() {
        let host = recipe_host([
            "minecraft:sugar",
            "minecraft:stone",
            "minecraft:gray_stained_glass_pane",
            "minecraft:orange_stained_glass_pane",
            "minecraft:black_stained_glass_pane",
            "minecraft:diamond_pickaxe",
        ]);
        let machine = ElectricMachine::for_item("GEO_MINER").unwrap();
        let slots = [29, 30, 31, 32, 33, 38, 39, 40, 41, 42];
        assert_eq!(machine.menu_slots(), slots);
        assert!((0..slots.len()).all(|index| !machine.input_slot(index)));
        let salt = Resource::Salt.item().stack(&host, 1).unwrap();
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 64).unwrap();
        let mut data = Compound::new();
        for &key in &machine.slot_keys()[..slots.len() - 1] {
            assert!(write_slot(&host, &mut data, key, Some(stone.clone())));
        }
        assert!(miner_fits(&host, &data, &salt));
        let last = machine.slot_keys()[slots.len() - 1];
        assert!(write_slot(&host, &mut data, last, Some(stone)));
        assert!(!miner_fits(&host, &data, &salt));
        assert!(write_slot(&host, &mut data, last, Some(salt.clone())));
        assert!(miner_fits(&host, &data, &salt));
        let items = menu_items(&host, &data, machine);
        assert_eq!(items.len(), 54);
        assert_eq!(items[42], Some(salt));
        assert!(items[4].is_some());
        assert!(items.iter().all(Option::is_some));
    }

    #[test]
    fn geo_mining_label_reads_the_reserved_slimefun_output() {
        let mut host = recipe_host(["minecraft:sugar"]);
        let level = host.level.level();
        let pos = [1, 64, 1];
        let storage = Storage {
            level,
            pos,
            plain: false,
            fuel_generator: None,
        };
        assert!(geo_mining_resource(&mut host, level, pos).is_none());
        let mut data = Compound::new();
        let resource = Resource::Salt.item().stack(&host, 1).unwrap();
        let salt = encode_pending(&host, &[resource]).unwrap();
        set_pending(&mut data, geology::GEO_MINER.id(), salt, 14);
        assert!(save(&mut host, storage, data));
        assert_eq!(
            geo_mining_resource(&mut host, level, pos),
            Some(Resource::Salt)
        );

        // An ordinary sugar stack shares Salt's carrier but isn't a GEO resource.
        let sugar = Kind::Vanilla("minecraft:sugar").stack(&host, 1).unwrap();
        let mut data = data_at(&mut host, storage).unwrap();
        let sugar = encode_pending(&host, &[sugar]).unwrap();
        set_pending(&mut data, geology::GEO_MINER.id(), sugar, 14);
        assert!(save(&mut host, storage, data));
        assert!(geo_mining_resource(&mut host, level, pos).is_none());
    }

    #[test]
    fn geo_miner_only_debits_for_fourteen_progress_ticks() {
        use crate::networks::Component;

        let id = "GEO_MINER";
        let machine = ElectricMachine::for_item(id).unwrap();
        assert!(matches!(
            Component::for_item(id),
            Some(Component::ElectricMachine {
                capacity: 512,
                carrier: "minecraft:player_head"
            })
        ));
        assert_eq!(machine.work_ticks, 14);
        assert_eq!(machine.cost, 24);
        let mut charge = 512;
        for remaining in (1..=machine.work_ticks).rev() {
            assert_eq!(pending_charge(machine, remaining, 23), None);
            charge = pending_charge(machine, remaining, charge).unwrap();
        }
        assert_eq!(charge, 176);
        assert_eq!(pending_charge(machine, 0, 0), Some(0));
    }

    #[test]
    fn produce_collector_accepts_restored_plain_containers_but_skips_renamed_ones() {
        let mut host = recipe_host([
            "minecraft:bucket",
            "minecraft:bowl",
            "minecraft:milk_bucket",
            "minecraft:mushroom_stew",
        ]);
        let limit = "minecraft:max_stack_size";
        for (recipe, max) in produce_collector::RECIPES.iter().zip([16, 64]) {
            host.registries
                .item_component(recipe.input.material(), limit, Tag::Int(max));
            let mut saved = recipe.input.stack(&host, 3).unwrap();
            saved
                .set_components(Compound::from([(limit.into(), Tag::Int(max))]))
                .unwrap();
            let mut renamed = saved.clone();
            renamed
                .apply_components(&Compound::from([(
                    "minecraft:custom_name".into(),
                    Tag::String("Keepsake".into()),
                )]))
                .unwrap();
            let mut data = Compound::new();
            assert!(write_stack(&host, &mut data, INPUT[0], Some(renamed)));
            assert!(find_produce(&host, &data, |_| true).is_none());
            assert!(write_stack(&host, &mut data, INPUT[1], Some(saved.clone())));
            let run = find_produce(&host, &data, |_| true).unwrap();
            assert_eq!(run.inputs, [(INPUT[1], saved, 1)]);
            assert!(recipe.output.matches(&host, &run.outputs[0]));
        }
    }

    #[test]
    fn produce_collector_checks_for_animals_and_output_space_before_starting() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["bucket", "bowl", "milk_bucket", "mushroom_stew", "stone"]
                    .map(|id| Identifier::parse(&format!("minecraft:{id}")).unwrap()),
            )
            .unwrap();
        let mut data = Compound::new();
        for (slot, recipe) in INPUT.into_iter().zip(produce_collector::RECIPES) {
            assert!(write_stack(
                &host,
                &mut data,
                slot,
                recipe.input.stack(&host, 1)
            ));
        }
        let machine = ElectricMachine::for_item("PRODUCE_COLLECTOR").unwrap();
        assert_eq!(machine.menu_slots(), [19, 20, 24, 25]);
        assert_eq!((machine.cost, machine.work_ticks), (16, 10));
        let milk = Kind::Vanilla("minecraft:milk_bucket");
        let stew = Kind::Vanilla("minecraft:mushroom_stew");
        assert!(find_produce(&host, &data, |_| false).is_none());
        let run = find_produce(&host, &data, |_| true).unwrap();
        assert!(milk.matches(&host, &run.outputs[0]));
        let run = find_produce(&host, &data, |recipe| recipe.output == stew).unwrap();
        assert!(stew.matches(&host, &run.outputs[0]));
        assert!(matches!(run.inputs.as_slice(), [(1, _, 1)]));

        for slot in OUTPUT {
            assert!(write_stack(
                &host,
                &mut data,
                slot,
                Kind::Vanilla("minecraft:stone").stack(&host, 64),
            ));
        }
        assert!(find_produce(&host, &data, |_| true).is_none());
    }

    #[test]
    fn freezer_checks_both_outputs_and_reads_the_legacy_single_product_format() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["water_bucket", "bucket", "ice", "packed_ice", "stone"]
                    .map(|id| Identifier::parse(&format!("minecraft:{id}")).unwrap()),
            )
            .unwrap();
        let water = Kind::Vanilla("minecraft:water_bucket")
            .stack(&host, 1)
            .unwrap();
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap();
        let mut data = Compound::new();
        assert!(write_stack(&host, &mut data, INPUT[0], Some(water)));
        let freezer = ElectricMachine::for_item("FREEZER").unwrap();
        let run = find_recipe(&host, &data, freezer, Settings::default(), false, |_| None).unwrap();
        let [bucket, ice] = run.outputs.as_slice() else {
            panic!("Paper's freezer returns both its bucket and ice");
        };
        assert!(Kind::Vanilla("minecraft:bucket").matches(&host, bucket));
        assert!(Kind::Vanilla("minecraft:ice").matches(&host, ice));
        assert_eq!(run.work_override, Some(4));
        assert_eq!(
            decode_pending(&host, &encode_pending(&host, &run.outputs).unwrap()),
            Some(run.outputs.clone())
        );
        let saved = Tag::Compound(ice.to_nbt(&host).unwrap());
        assert_eq!(decode_pending(&host, &saved), Some(vec![ice.clone()]));
        assert!(write_stack(&host, &mut data, OUTPUT[1], Some(stone)));
        assert!(find_recipe(&host, &data, freezer, Settings::default(), false, |_| None).is_none());
        assert!(write_stack(&host, &mut data, OUTPUT[1], Some(ice.clone())));
        assert!(find_recipe(&host, &data, freezer, Settings::default(), false, |_| None).is_some());
    }

    #[test]
    fn an_unreadable_saved_stack_is_not_free_space_for_recipes_or_inventory_writes() {
        let mut host = recipe_host(["minecraft:bucket", "minecraft:ice", "minecraft:stone"]);
        let level = host.level.level();
        let pos = [3, 64, 5];
        let machine = ElectricMachine::for_item("FREEZER").unwrap();
        let storage = machine.storage(level, pos);
        let inventory = MachineInventory {
            storage,
            slot_keys: machine.slot_keys(),
            size: machine.slot_count(),
        };
        let ice = Kind::Vanilla("minecraft:ice").stack(&host, 1).unwrap();
        let bucket = Kind::Vanilla("minecraft:bucket").stack(&host, 1).unwrap();
        let resource = ItemResource::of(&ice);
        let mut data = Compound::new();
        let unreadable = Tag::Compound(Compound::from([("count".into(), Tag::Int(8))]));
        data.insert(SLOTS[OUTPUT[0]].into(), unreadable.clone());
        assert!(free_output(&data));
        assert!(fits(&host, &data, &ice));
        assert!(!fits_all(&host, &data, &[bucket, ice.clone()]));
        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[1],
            Kind::Vanilla("minecraft:stone").stack(&host, 64)
        ));
        assert!(!free_output(&data));
        assert!(!fits(&host, &data, &ice));
        assert!(save(&mut host, storage, data.clone()));
        host.transaction(|host, tx| {
            assert_eq!(inventory.insert(host, tx, OUTPUT[0], &resource, 1), 0);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(data_at(&mut host, storage), Some(data.clone()));

        // An unaffected slot still works. Only the unreadable slot is reserved.
        assert!(write_stack(&host, &mut data, OUTPUT[1], None));
        assert!(save(&mut host, storage, data));
        host.transaction(|host, tx| {
            assert_eq!(inventory.insert(host, tx, OUTPUT[1], &resource, 1), 1);
            Ok::<_, ()>(())
        })
        .unwrap();
        let saved = data_at(&mut host, storage).unwrap();
        assert_eq!(saved.get(&SLOTS[OUTPUT[0]].into()), Some(&unreadable));
        assert_eq!(stack_in(&host, &saved, OUTPUT[1]), Some(ice));
    }

    #[test]
    fn a_freezer_waits_for_power_and_delivers_both_outputs_only_once_after_a_blockage() {
        use mod_api::__private::{ModPhase, PhaseOwner};

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = recipe_host([
            "minecraft:water_bucket",
            "minecraft:bucket",
            "minecraft:ice",
            "minecraft:stone",
        ]);
        let level = host.level.level();
        let pos = [3, 64, 5];
        let machine = ElectricMachine::for_item("FREEZER").unwrap();
        let storage = machine.storage(level, pos);
        let input = Kind::Vanilla("minecraft:water_bucket")
            .stack(&host, 1)
            .unwrap();
        let mut data = Compound::new();
        assert!(write_stack(&host, &mut data, INPUT[0], Some(input.clone())));
        let run = test_recipe(&host, machine.id, &data, Settings::default(), |_| None).unwrap();
        assert!(write_stack(&host, &mut data, INPUT[0], None));
        set_pending(
            &mut data,
            machine.id,
            encode_pending(&host, &run.outputs).unwrap(),
            4,
        );
        data.insert(
            OPERATION_INGREDIENTS.into(),
            run.ingredients(&host).unwrap(),
        );
        assert!(save(&mut host, storage, data.clone()));
        // FakeHost exposes a real insertable container separately from the
        // attachment holding the operation. The second slot fills mid-job.
        host.level.block_entity(pos).with_items(4);
        let step = |host: &mut dyn ServerHost, charge| {
            tick(
                host,
                level,
                Settings::default(),
                &Rolls::default(),
                pos,
                machine.id,
                charge,
                &FurnaceRecipes::default(),
            )
        };
        let cost = machine.cost;
        for left in (0..4).rev() {
            assert!(step(&mut host, cost - 1).is_none());
            assert_eq!(data_at(&mut host, storage), Some(data.clone()));
            let outcome = step(&mut host, cost).unwrap();
            assert_eq!(outcome.charge, 0);
            assert!(outcome.completed.is_none());
            data.insert(REMAINING.into(), Tag::Int(left));
            assert_eq!(data_at(&mut host, storage), Some(data.clone()));
        }
        let blocker = Kind::Vanilla("minecraft:stone").stack(&host, 64);
        let slots = &mut host.level.block_entity(pos).items.as_mut().unwrap().slots;
        slots[OUTPUT[1]] = blocker;
        let blocked = slots.clone();
        assert!(step(&mut host, cost).is_none());
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            blocked
        );
        assert_eq!(data_at(&mut host, storage), Some(data.clone()));
        host.level.block_entity(pos).items.as_mut().unwrap().slots[OUTPUT[1]] = None;
        assert!(step(&mut host, cost - 1).is_none());
        let denied = host.transaction(|host, _| {
            assert!(step(host, cost).unwrap().completed.is_some());
            Err::<(), ()>(())
        });
        assert_eq!(denied, Err(()));
        assert_eq!(data_at(&mut host, storage), Some(data));
        assert!(
            host.level
                .block_entity(pos)
                .items
                .as_ref()
                .unwrap()
                .slots
                .iter()
                .all(Option::is_none)
        );
        let outcome = step(&mut host, cost).unwrap();
        assert_eq!(outcome.charge, 0);
        let done = outcome.completed.unwrap();
        assert_eq!(done.ingredients, [input]);
        assert_eq!(done.results, run.outputs);
        assert_eq!(done.total_ticks, Some(4));
        assert!(step(&mut host, cost).is_none());
        let slots = &host.level.block_entity(pos).items.as_ref().unwrap().slots;
        assert_eq!(slots[OUTPUT[0]].as_ref(), Some(&done.results[0]));
        assert_eq!(slots[OUTPUT[1]].as_ref(), Some(&done.results[1]));
    }

    #[test]
    fn carbon_press_preserves_recipe_priority_and_long_operations() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["coal_block", "diamond", "charcoal", "flint", "player_head"]
                    .map(|id| Identifier::parse(&format!("minecraft:{id}")).unwrap()),
            )
            .unwrap();
        let mut data = Compound::new();
        let coal = Kind::Vanilla("minecraft:coal_block")
            .stack(&host, 8)
            .unwrap();
        assert!(write_stack(&host, &mut data, INPUT[0], Some(coal)));
        let press = ElectricMachine::for_item("CARBON_PRESS").unwrap();
        let run = find_recipe(&host, &data, press, Settings::default(), false, |_| None).unwrap();
        assert_eq!(run.quantity(), 8);
        assert_eq!(run.outputs[0].count(), 9);
        assert_eq!(run.work_override, Some(360));
        data.insert(REMAINING.into(), Tag::Int(360));
        assert_eq!(remaining(&data), Some(360));

        let chunk = crate::items::CARBON_CHUNK.stack(&host, 1).unwrap();
        let diamond = crate::items::SYNTHETIC_DIAMOND.stack(&host, 1).unwrap();
        assert!(write_stack(&host, &mut data, INPUT[0], Some(chunk)));
        assert!(write_stack(&host, &mut data, INPUT[1], Some(diamond)));
        let press = ElectricMachine::for_item("CARBON_PRESS_3").unwrap();
        let run = find_recipe(&host, &data, press, Settings::default(), false, |_| None).unwrap();
        assert!(crate::items::RAW_CARBONADO.matches(&host, &run.outputs[0]));
        assert_eq!(run.work_override, Some(8));
    }

    #[test]
    fn a_fuel_generator_waits_for_space_without_advancing_its_burn() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [3, 64, 2];
        let id = "LAVA_GENERATOR";
        let storage = ElectricMachine::for_item(id).unwrap().storage(level, pos);
        host.level.block_entity(pos);
        network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            id,
            &toml::Table::new(),
            true,
        );
        let burn = Compound::from([
            (OPERATION_MACHINE.into(), Tag::String(id.into())),
            (REMAINING.into(), Tag::Int(2)),
            (TOTAL.into(), Tag::Int(80)),
            (RETURNS_BUCKET.into(), Tag::Byte(1)),
        ]);
        assert!(save(&mut host, storage, burn.clone()));
        let tagged = TagFuels::default();
        let produced = host
            .transaction(|host, _| {
                generate(host, level, pos, id, 503, &tagged).map(|(energy, _)| energy)
            })
            .unwrap();
        assert_eq!(produced, 0);
        assert_eq!(data_at(&mut host, storage), Some(burn));
        let produced = host
            .transaction(|host, _| {
                generate(host, level, pos, id, 502, &tagged).map(|(energy, _)| energy)
            })
            .unwrap();
        assert_eq!(produced, 10);
        assert_eq!(remaining(&data_at(&mut host, storage).unwrap()), Some(1));
    }

    #[test]
    fn a_fuel_generator_uses_recipe_priority_before_slot_priority() {
        let mut host = recipe_host(["minecraft:player_head", "minecraft:bucket"]);
        let level = host.level.level();
        let id = "COMBUSTION_REACTOR";
        let machine = ElectricMachine::for_item(id).unwrap();
        let oil = crate::heated_pressure::BUCKET_OF_OIL;
        let refined = fuel_generators::BUCKET_OF_FUEL;
        let tagged = TagFuels::default();
        for (offset, inputs, consumed) in [
            (0, [oil, refined], 0),
            (1, [refined, oil], 1),
            (2, [oil, oil], 0),
        ] {
            let pos = [3 + offset, 64, 2];
            let storage = machine.storage(level, pos);
            host.level.block_entity(pos);
            network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                id,
                &toml::Table::new(),
                true,
            );
            let mut data = Compound::new();
            for (index, kind) in inputs.into_iter().enumerate() {
                let stack = kind.stack(&host, 2).unwrap();
                assert!(write_stack(&host, &mut data, INPUT[index], Some(stack)));
            }
            assert!(save(&mut host, storage, data));
            assert_eq!(
                host.transaction(
                    |host, _| generate(host, level, pos, id, 0, &tagged).map(|(energy, _)| energy)
                ),
                Ok(0)
            );
            let data = data_at(&mut host, storage).unwrap();
            for (index, kind) in inputs.into_iter().enumerate() {
                let stack = stack_in(&host, &data, INPUT[index]).unwrap();
                assert!(kind.matches(&host, &stack));
                assert_eq!(stack.count(), if index == consumed { 1 } else { 2 });
            }
            assert_eq!(remaining(&data), Some(60));
            assert_eq!(data.get(&RETURNS_BUCKET.into()), Some(&Tag::Byte(1)));
        }
    }

    #[test]
    fn generator_completion_reports_registered_fuel_and_leaves_the_original_remainder() {
        let mut host = recipe_host(["minecraft:player_head", "minecraft:bucket"]);
        let id = "COMBUSTION_REACTOR";
        let level = host.level.level();
        let tagged = TagFuels::default();
        let machine = ElectricMachine::for_item(id).unwrap();
        for (index, fuel) in [
            crate::heated_pressure::BUCKET_OF_OIL,
            fuel_generators::BUCKET_OF_FUEL,
        ]
        .into_iter()
        .enumerate()
        {
            let pos = [3 + index as i32, 64, 2];
            host.level.block_entity(pos);
            network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                id,
                &toml::Table::new(),
                true,
            );
            let storage = machine.storage(level, pos);
            let mut original = fuel.stack(&host, 3).unwrap();
            original
                .apply_components(&Compound::from([(
                    "minecraft:custom_name".into(),
                    Tag::String("Player's reserve".into()),
                )]))
                .unwrap();
            let mut data = Compound::new();
            assert!(write_stack(&host, &mut data, index, Some(original.clone())));
            assert!(save(&mut host, storage, data));
            let poll = |host: &mut FakeHost| {
                host.transaction(|host, _| generate(host, level, pos, id, 0, &tagged))
                    .unwrap()
            };
            assert!(poll(&mut host).1.is_none());
            let mut data = data_at(&mut host, storage).unwrap();
            assert_eq!(stack_in(&host, &data, index), original.shrink(1));
            assert_eq!(remaining(&data), Some([60, 180][index]));
            data.insert(REMAINING.into(), Tag::Int(0));
            let removed = removed_completion(&host, machine, &data).unwrap();
            assert!(save(&mut host, storage, data));
            let finished = poll(&mut host).1.unwrap();
            for operation in [removed, finished] {
                assert_eq!(operation.ingredients, [fuel.stack(&host, 1).unwrap()]);
                assert!(operation.returns_bucket);
            }
        }
    }

    #[test]
    fn returned_bucket_merges_into_restored_plain_buckets_without_losing_the_stack() {
        let mut host = recipe_host(["minecraft:bucket", "minecraft:stone"]);
        let id = "LAVA_GENERATOR";
        let level = host.level.level();
        let pos = [3, 64, 2];
        let tagged = TagFuels::default();
        let storage = ElectricMachine::for_item(id).unwrap().storage(level, pos);
        let limit = "minecraft:max_stack_size";
        let bucket = Kind::Vanilla("minecraft:bucket");
        host.registries
            .item_component(bucket.material(), limit, Tag::Int(16));
        host.level.block_entity(pos);
        network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            id,
            &toml::Table::new(),
            true,
        );
        for (count, key, value, merge) in [
            (15, limit, Tag::Int(16), true),
            (16, limit, Tag::Int(16), false),
            (10, limit, Tag::Int(12), false),
            (
                10,
                "minecraft:custom_name",
                Tag::String("Personal".into()),
                false,
            ),
            (
                10,
                "minecraft:custom_data",
                crate::items::paper_item_data("ADDON_BUCKET"),
                false,
            ),
        ] {
            let mut existing = bucket.stack(&host, count).unwrap();
            existing
                .set_components(Compound::from([(key.into(), value)]))
                .unwrap();
            let mut data = Compound::from([
                (REMAINING.into(), Tag::Int(0)),
                (TOTAL.into(), Tag::Int(80)),
                (RETURNS_BUCKET.into(), Tag::Byte(1)),
            ]);
            let blocked = Kind::Vanilla("minecraft:stone").stack(&host, 64);
            assert!(write_stack(
                &host,
                &mut data,
                OUTPUT[0],
                Some(existing.clone())
            ));
            assert!(write_stack(&host, &mut data, OUTPUT[1], blocked.clone()));
            assert!(save(&mut host, storage, data));
            let (energy, complete) = host
                .transaction(|host, _| generate(host, level, pos, id, 0, &tagged))
                .unwrap();
            assert_eq!(energy, 0);
            assert!(complete.unwrap().returns_bucket);
            let data = data_at(&mut host, storage).unwrap();
            if merge {
                existing.grow(1).unwrap();
            }
            assert_eq!(stack_in(&host, &data, OUTPUT[0]), Some(existing));
            assert_eq!(stack_in(&host, &data, OUTPUT[1]), blocked);
            assert_eq!(remaining(&data), None);
        }
    }

    #[test]
    fn generators_reserve_unreadable_slots_and_retry_bucket_delivery_without_reburning() {
        let mut host = recipe_host([
            "minecraft:lava_bucket",
            "minecraft:bucket",
            "minecraft:stone",
            "minecraft:player_head",
        ]);
        let level = host.level.level();
        let tagged = TagFuels::default();
        let unknown = Tag::compound([
            ("id", Tag::String("absent:addon_fuel".into())),
            ("count", Tag::Int(6)),
        ]);
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 64).unwrap();
        for (id, pos, kind) in [
            (
                "LAVA_GENERATOR",
                [2, 64, 2],
                Kind::Vanilla("minecraft:lava_bucket"),
            ),
            (
                "COMBUSTION_REACTOR",
                [3, 64, 2],
                fuel_generators::BUCKET_OF_FUEL,
            ),
        ] {
            let storage = ElectricMachine::for_item(id).unwrap().storage(level, pos);
            host.level.block_entity(pos);
            network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                id,
                &toml::Table::new(),
                true,
            );
            let poll = |host: &mut FakeHost| {
                host.transaction(|host, _| {
                    generate(host, level, pos, id, 0, &tagged)
                        .map(|(energy, finished)| (energy, finished.is_some()))
                })
                .unwrap()
            };
            let mut data = Compound::from([(SLOTS[INPUT[0]].into(), unknown.clone())]);
            assert!(write_stack(
                &host,
                &mut data,
                INPUT[1],
                kind.stack(&host, 1)
            ));
            assert!(save(&mut host, storage, data.clone()));
            assert_eq!(poll(&mut host), (0, false));
            assert_eq!(data_at(&mut host, storage), Some(data.clone()));
            assert!(write_stack(&host, &mut data, INPUT[0], None));
            assert!(save(&mut host, storage, data));
            assert_eq!(poll(&mut host), (0, false));
            let mut done = data_at(&mut host, storage).unwrap();
            assert!(stack_in(&host, &done, INPUT[1]).is_none());
            assert!(remaining(&done).unwrap() > 0);
            done.insert(REMAINING.into(), Tag::Int(0));
            done.insert(SLOTS[OUTPUT[0]].into(), unknown.clone());
            assert!(write_stack(
                &host,
                &mut done,
                OUTPUT[1],
                Some(stone.clone())
            ));
            assert!(save(&mut host, storage, done.clone()));
            for _ in 0..2 {
                assert_eq!(poll(&mut host), (0, false));
                assert_eq!(data_at(&mut host, storage), Some(done.clone()));
            }
            assert!(write_stack(&host, &mut done, OUTPUT[1], None));
            assert!(save(&mut host, storage, done.clone()));
            assert_eq!(poll(&mut host), (0, true));
            assert_eq!(poll(&mut host), (0, false));
            let saved = data_at(&mut host, storage).unwrap();
            assert_eq!(saved.get(&SLOTS[OUTPUT[0]].into()), Some(&unknown));
            assert_eq!(
                stack_in(&host, &saved, OUTPUT[1]),
                Kind::Vanilla("minecraft:bucket").stack(&host, 1)
            );

            // Two genuinely full slots end the operation exactly as on Paper.
            for slot in OUTPUT {
                assert!(write_stack(&host, &mut done, slot, Some(stone.clone())));
            }
            assert!(save(&mut host, storage, done));
            assert_eq!(poll(&mut host), (0, true));
            let saved = data_at(&mut host, storage).unwrap();
            assert_eq!(remaining(&saved), None);
            assert!(
                OUTPUT
                    .into_iter()
                    .all(|slot| stack_in(&host, &saved, slot).as_ref() == Some(&stone))
            );
        }
    }

    #[test]
    fn generator_menu_uses_network_rounds_instead_of_the_regular_ui_interval() {
        let generator = ElectricMachine::for_item("LAVA_GENERATOR").unwrap().family;
        let furnace = ElectricMachine::for_item("ELECTRIC_FURNACE").unwrap().family;
        assert!(generator.menu_refresh_due(true, false));
        assert!(!generator.menu_refresh_due(false, true));
        assert!(!furnace.menu_refresh_due(true, false));
        assert!(furnace.menu_refresh_due(false, true));
    }

    #[test]
    fn generator_slot_stays_idle_on_start_and_updates_when_a_viewed_burn_is_paused() {
        let mut host = recipe_host([
            "minecraft:black_stained_glass_pane",
            "minecraft:flint_and_steel",
            "minecraft:lava_bucket",
            "minecraft:bucket",
        ]);
        let level = host.level.level();
        let pos = [3, 64, 2];
        let id = "LAVA_GENERATOR";
        let machine = ElectricMachine::for_item(id).unwrap();
        let generator = fuel_generators::generator(id).unwrap();
        let storage = machine.storage(level, pos);
        host.level.block_entity(pos);
        network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            id,
            &toml::Table::new(),
            true,
        );
        let mut data = Compound::new();
        let lava = Kind::Vanilla("minecraft:lava_bucket").stack(&host, 1);
        assert!(write_stack(&host, &mut data, INPUT[0], lava));
        assert!(save(&mut host, storage, data));
        let tagged = TagFuels::default();
        assert_eq!(
            host.transaction(
                |host, _| generate(host, level, pos, id, 0, &tagged).map(|(energy, _)| energy)
            ),
            Ok(0)
        );

        let mut data = data_at(&mut host, storage).unwrap();
        let slot = |data: &Compound| {
            progress_item(&host, data, machine)
                .unwrap()
                .item()
                .id(&host)
        };
        assert_eq!(remaining(&data), Some(80));
        assert_eq!(slot(&data), "minecraft:black_stained_glass_pane");
        assert_eq!(advance_fuel(&mut data, generator, 80, 0, false), Some(10));
        assert_eq!(remaining(&data), Some(79));
        assert_eq!(slot(&data), "minecraft:black_stained_glass_pane");
        assert_eq!(advance_fuel(&mut data, generator, 79, 512, true), Some(0));
        assert_eq!(remaining(&data), Some(79));
        assert_eq!(slot(&data), "minecraft:flint_and_steel");
        assert_eq!(advance_fuel(&mut data, generator, 79, 0, true), Some(10));
        assert_eq!(remaining(&data), Some(78));
        assert_eq!(displayed_operation(&data, machine), Some(79));
        assert_eq!(advance_fuel(&mut data, generator, 78, 512, true), Some(0));
        assert_eq!(displayed_operation(&data, machine), Some(78));
        assert_eq!(
            ViewState::read(&mut host, storage, machine, &data).progress,
            Some(78)
        );
        data.insert(REMAINING.into(), Tag::Int(0));
        assert!(save(&mut host, storage, data));
        let (energy, finished) = host
            .transaction(|host, _| generate(host, level, pos, id, 0, &tagged))
            .unwrap();
        assert_eq!(energy, 0);
        let finished = finished.expect("expected the delivery round to finish the fuel operation");
        assert_eq!(finished.kind, "fuel");
        assert_eq!(finished.total_ticks, Some(80));
        assert!(finished.returns_bucket);
        assert_eq!(
            finished.ingredients[0].item().id(&host),
            "minecraft:lava_bucket"
        );
        assert_eq!(finished.results[0].item().id(&host), "minecraft:bucket");
        let (_, next) = host
            .transaction(|host, _| generate(host, level, pos, id, 0, &tagged))
            .unwrap();
        assert!(next.is_none());
        let data = data_at(&mut host, storage).unwrap();
        assert_eq!(displayed_operation(&data, machine), None);
        assert!(
            Kind::Vanilla("minecraft:bucket")
                .matches(&host, &stack_in(&host, &data, OUTPUT[0]).unwrap())
        );
    }

    #[test]
    fn a_paper_generator_menu_and_cargo_share_one_inventory() {
        let mut host = recipe_host(["minecraft:lava_bucket"]);
        let level = host.level.level();
        let pos = [5, 64, 2];
        let id = "LAVA_GENERATOR";
        let machine = ElectricMachine::for_item(id).unwrap();
        let storage = machine.storage(level, pos);
        host.level.block_entity(pos);
        network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            id,
            &toml::Table::new(),
            true,
        );
        let fuel = Kind::Vanilla("minecraft:lava_bucket")
            .stack(&host, 1)
            .unwrap();
        let slots = BTreeMap::from([(19, fuel.clone())]);
        let paper = prepare_paper_inventory(&mut host, level, pos, id, slots).unwrap();
        restore_paper_inventory(&mut host, level, pos, id, paper.clone()).unwrap();
        let inventory = MachineInventory {
            storage,
            slot_keys: machine.slot_keys(),
            size: machine.slot_count(),
        };
        let resource = ItemResource::of(&fuel);
        assert_eq!(inventory.amount(&mut host, 0), 1);
        assert!(legacy_inventory(&mut host, storage).unwrap().is_empty());
        let rolled_back = (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
            assert_eq!(inventory.extract(host, tx, 0, &resource, 1), 1);
            let data = data_at(host, storage).unwrap();
            assert!(stack_in(host, &data, 0).is_none());
            Err::<(), _>(())
        });
        assert!(rolled_back.is_err());
        assert_eq!(inventory.amount(&mut host, 0), 1);
        assert_eq!(
            (&mut host as &mut dyn ServerHost).transaction(|host, tx| {
                Ok::<_, ()>(inventory.extract(host, tx, 0, &resource, 1))
            }),
            Ok(1)
        );
        restore_paper_inventory(&mut host, level, pos, id, paper).unwrap();
        assert_eq!(inventory.amount(&mut host, 0), 0);
        assert!(legacy_inventory(&mut host, storage).unwrap().is_empty());
    }

    #[test]
    fn migrating_a_plain_fuel_menu_only_removes_that_coordinate_from_its_chunk() {
        let mut host = recipe_host(["minecraft:dandelion"]);
        let level = host.level.level();
        let pos = [4, 64, 2];
        let other = [5, 64, 2];
        let machine = ElectricMachine::for_item("BIO_REACTOR").unwrap();
        let menu = |pos| Storage {
            fuel_generator: None,
            ..machine.storage(level, pos)
        };
        assert!(menu(pos).plain && menu(other).plain);
        let flower = Kind::Vanilla("minecraft:dandelion")
            .stack(&host, 1)
            .unwrap();
        let mut saved = Compound::new();
        assert!(write_stack(&host, &mut saved, 0, Some(flower)));
        assert!(save_inventory(&mut host, menu(pos), saved.clone()));
        assert!(save_inventory(&mut host, menu(other), saved.clone()));
        assert_eq!(
            take_legacy_fuel_inventory(&mut host, level, pos, true),
            Ok(saved.clone())
        );
        assert!(legacy_inventory(&mut host, menu(pos)).unwrap().is_empty());
        assert_eq!(legacy_inventory(&mut host, menu(other)), Some(saved));
    }

    #[test]
    fn paper_assembler_buttons_do_not_become_inventory_or_change_the_import_identity() {
        use crate::hologram_projector::colored_lore;

        let host = recipe_host([
            "minecraft:gunpowder",
            "minecraft:redstone",
            "minecraft:piston",
            "minecraft:carved_pumpkin",
            "minecraft:iron_block",
            "minecraft:wither_skeleton_skull",
            "minecraft:soul_sand",
        ]);
        let button = |material, title, lore: &[&str]| {
            let mut item = Kind::Vanilla(material).stack(&host, 1).unwrap();
            item.apply_components(&Compound::from([
                ("minecraft:custom_name".into(), colored_lore(title)),
                ("minecraft:lore".into(), Tag::List(lore.iter().copied().map(colored_lore).collect())),
            ]))
            .unwrap();
            item
        };
        let toggle = button("minecraft:redstone", "&7Enabled: &2✔", &["", "&e> Click to disable this Machine"]);
        let disabled = button("minecraft:gunpowder", "&7Enabled: &4✘", &["", "&e> Click to enable this Machine"]);
        let offset_lore = ["", "&fLeft Click: &7+0.1", "&fRight Click: &7-0.1"];
        let offset = button("minecraft:piston", "&7Offset: &3-4.1 Block(s)", &offset_lore);
        let nonfinite = button("minecraft:piston", "&7Offset: &3NaN Block(s)", &offset_lore);
        let mut foreign = toggle.clone();
        foreign.apply_components(&Compound::from([(
            "minecraft:custom_data".into(),
            Tag::compound([("addon", Tag::Int(1))]),
        )])).unwrap();
        for (id, heads, bodies) in [
            ("IRON_GOLEM_ASSEMBLER", "minecraft:carved_pumpkin", "minecraft:iron_block"),
            ("WITHER_ASSEMBLER", "minecraft:wither_skeleton_skull", "minecraft:soul_sand"),
        ] {
            let machine = ElectricMachine::for_item(id).unwrap();
            let slots = [heads, heads, bodies, bodies].map(Kind::Vanilla);
            let material: BTreeMap<_, _> = assemblers::MENU_SLOTS.iter().zip(slots).enumerate().map(|(index, (&slot, kind))| {
                (slot as u32, kind.stack(&host, index as u32 + 1).unwrap())
            }).collect();
            let mut archive = material.clone();
            archive.extend([(22, toggle.clone()), (31, offset.clone())]);
            let prepared = prepare_paper_slots(&host, machine, archive.clone()).unwrap();
            assert_eq!(prepared, prepare_paper_slots(&host, machine, material.clone()).unwrap());
            for (index, &slot) in assemblers::MENU_SLOTS.iter().enumerate() {
                assert_eq!(stack_in(&host, &prepared, index), material.get(&(slot as u32)).cloned());
            }

            let mut rejected = archive.clone();
            rejected.insert(22, foreign.clone());
            assert!(prepare_paper_slots(&host, machine, rejected).is_err());
            let mut rejected = archive.clone();
            rejected.insert(31, nonfinite.clone());
            assert!(prepare_paper_slots(&host, machine, rejected).is_err());
            let mut rejected = archive.clone();
            rejected.insert(23, toggle.clone());
            assert!(prepare_paper_slots(&host, machine, rejected).is_err());

            // The archive's display may be stale. Its controls do not contribute
            // to the receipt or override locally changed settings or consumed items.
            let metadata = "enabled = 'false'\noffset = '3.2'".parse().unwrap();
            let controls = assemblers::Controls::from_paper(&metadata).unwrap();
            let mut local = Compound::new();
            assert!(controls.restore(&mut local));
            assert_eq!(check_import(&local, &prepared), Ok(false));
            local.extend(prepared.clone());
            local.insert(IMPORT.into(), Tag::Compound(prepared.clone()));
            assert!(local.remove(&machine.slot_keys()[0].into()).is_some());
            let edited = controls.click(22, 0).unwrap();
            edited.write(&mut local);

            archive.insert(22, disabled.clone());
            let retry = prepare_paper_slots(&host, machine, archive).unwrap();
            assert_eq!(check_import(&local, &retry), Ok(true));
            assert!(!controls.restore(&mut local));
            assert!(assemblers::Controls::read(&local) == edited);
            assert!(stack_in(&host, &local, 0).is_none());
        }
    }

    #[test]
    fn reactor_menus_keep_the_fixed_paper_title_and_color_in_chinese() {
        let guide = Guide::default();
        let options = toml::from_str("language = 'zh-CN'").unwrap();
        guide.configure_languages(Some(&options));
        for (id, title) in [
            ("NUCLEAR_REACTOR", "&2Nuclear Reactor"),
            ("NETHERSTAR_REACTOR", "&fNether Star Reactor"),
            ("REACTOR_ACCESS_PORT", "&2Reactor Access Port"),
        ] {
            let machine = ElectricMachine::for_item(id).unwrap();
            assert_eq!(
                machine.menu_title(&guide),
                crate::hologram_projector::colored_label(title),
                "{id}"
            );
        }
    }

    #[test]
    fn paper_reactor_exports_recreate_controls_and_preserve_items_at_their_original_slots() {
        use crate::heated_pressure::{PLUTONIUM, URANIUM};
        use crate::hologram_projector::colored_lore;
        use crate::thermal_machines::REACTOR_COLLANT_CELL;

        let mut host = FakeHost::new();
        let material = [
            "minecraft:player_head",
            "minecraft:green_wool",
            "minecraft:red_wool",
        ];
        host.registries
            .resolve_items(material.map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        let level = host.level.level();
        let pos = [1, 64, 2];
        let id = reactors::NUCLEAR_REACTOR.id();
        host.level.block_entity(pos);
        host.attachments.read_saved_over(Compound::from([(
            "slimefun".into(),
            Tag::compound([(
                "network_state",
                Tag::compound([(
                    "value",
                    Tag::compound([("id", Tag::String(id.into())), ("charge", Tag::Int(4096))]),
                )]),
            )]),
        )]));

        let button = |host: &FakeHost, kind: Kind, title: &str, lore: &[&str]| {
            let mut item = kind.stack(host, 1).unwrap();
            // Paper saves empty strings and styled lines in one mixed NBT list.
            let lines = lore
                .iter()
                .map(|&line| match line {
                    "" => Tag::compound([("", Tag::String("".into()))]),
                    _ => colored_lore(line),
                })
                .collect();
            item.apply_components(&Compound::from([
                ("minecraft:custom_name".into(), colored_lore(title)),
                ("minecraft:lore".into(), Tag::List(lines)),
            ]))
            .unwrap();
            item
        };
        let mode_button = button(
            &host,
            PLUTONIUM,
            "&7Focus: &eProduction",
            &[
                "",
                "&6Your Reactor will focus on producing goods",
                "&6If your Energy Network doesn't need Power",
                "&6it will continue to run and simply will",
                "&6not generate any Power in the mean time",
                "",
                "&7⇨ Click to change the Focus to &ePower Generation",
            ],
        );
        let access = button(
            &host,
            Kind::Vanilla(material[1]),
            "&7Access Port",
            &["", "&6Detected", "", "&7> Click to view Access Port"],
        );
        let uranium = URANIUM.stack(&host, 2).unwrap();
        let coolant = REACTOR_COLLANT_CELL.stack(&host, 3).unwrap();
        let byproduct = PLUTONIUM.stack(&host, 4).unwrap();
        let raw = BTreeMap::from([
            (4, mode_button),
            (19, uranium.clone()),
            (43, coolant.clone()),
            (40, byproduct.clone()),
            (49, access.clone()),
        ]);
        let mut malformed = raw.clone();
        let mut marked_access = access;
        marked_access
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("an_addon_value", Tag::Int(3))]),
            )]))
            .unwrap();
        malformed.insert(49, marked_access);
        let start = host.attachments.to_nbt();
        assert!(prepare_paper_inventory(&mut host, level, pos, id, malformed).is_err());
        assert_eq!(host.attachments.to_nbt(), start);

        for invalid in [
            Tag::compound([("", Tag::String("not blank".into()))]),
            Tag::compound([
                ("", Tag::String("".into())),
                ("text", Tag::String("".into())),
            ]),
        ] {
            let mut malformed = raw.clone();
            let focus = malformed.get_mut(&4).unwrap();
            let mut parts = focus.components().unwrap().as_nbt().clone();
            let Tag::List(lines) = parts.get_mut(&"minecraft:lore".into()).unwrap() else {
                panic!("expected Paper reactor focus lore")
            };
            lines[0] = invalid;
            focus.set_components(parts).unwrap();
            assert!(prepare_paper_inventory(&mut host, level, pos, id, malformed).is_err());
            assert_eq!(host.attachments.to_nbt(), start);
        }

        let prepared = prepare_paper_inventory(&mut host, level, pos, id, raw.clone()).unwrap();
        assert_eq!(prepared.len(), 3);
        restore_paper_inventory(&mut host, level, pos, id, prepared.clone()).unwrap();
        let machine = ElectricMachine::for_item(id).unwrap();
        let storage = machine.storage(level, pos);
        let mut restored = data_at(&mut host, storage).unwrap();
        for (index, item) in [(0, uranium), (5, coolant), (6, byproduct)] {
            assert_eq!(stack_in(&host, &restored, index), Some(item));
        }
        assert_eq!(machine.menu_slots()[5..=6], [43, 40]);
        assert_eq!(
            crate::network_runtime::reactor_production(&mut host, level, pos),
            Some(false)
        );
        assert_eq!(
            crate::network_runtime::charge(&mut host, level, pos),
            Some(4096)
        );

        // A new host decodes the complete saved state. An idempotent re-import
        // recognizes the original archive without refilling a withdrawn item.
        restored.remove(&SLOTS[0].into());
        assert!(save(&mut host, storage, restored));
        let saved = host.attachments.to_nbt();
        let mut reopened = host.clone();
        reopened.attachments.read_saved_over(saved.clone());
        let retry = prepare_paper_inventory(&mut reopened, level, pos, id, raw).unwrap();
        restore_paper_inventory(&mut reopened, level, pos, id, retry).unwrap();
        assert_eq!(reopened.attachments.to_nbt(), saved);

        let port = ElectricMachine::for_item(reactors::REACTOR_ACCESS_PORT.id()).unwrap();
        let link = button(
            &reopened,
            Kind::Vanilla(material[2]),
            "&7Reactor",
            &[
                "",
                "&cNot detected",
                "",
                "&7Reactor must be",
                "&7placed 3 blocks below",
                "&7the access port!",
            ],
        );
        assert!(reactors::paper_control(&reopened, port, 49, &link));
        assert!(!reactors::paper_control(&reopened, port, 40, &link));
        assert!(!reactors::paper_control(&reopened, machine, 49, &link));
        let port_menu = BTreeMap::from([(40, link.clone()), (49, link.clone())]);
        let prepared = prepare_paper_slots(&reopened, port, port_menu).unwrap();
        assert_eq!(prepared.len(), 1);
        assert_eq!(stack_in(&reopened, &prepared, 6), Some(link));
    }

    #[test]
    fn paper_restore_rolls_back_and_cannot_refill_a_consumed_slot() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [1, 64, 2];
        let id = "ELECTRIC_FURNACE";
        let storage = ElectricMachine::for_item(id).unwrap().storage(level, pos);
        host.level.block_entity(pos);
        host.attachments.read_saved_over(Compound::from([(
            "slimefun".into(),
            Tag::Compound(Compound::from([(
                "network_state".into(),
                Tag::Compound(Compound::from([(
                    "value".into(),
                    Tag::Compound(Compound::from([
                        ("id".into(), Tag::String(id.into())),
                        ("charge".into(), Tag::Int(20)),
                    ])),
                )])),
            )])),
        )]));
        let material = Identifier::parse("minecraft:iron_ingot").unwrap();
        host.registries.resolve_items([material.clone()]).unwrap();
        let item = (&host as &dyn Host).item_key(&material).unwrap();
        let ingot = ItemStack::new(item, 1).unwrap();
        let slots = BTreeMap::from([(24, ingot.clone())]);
        let mut invalid = slots.clone();
        invalid.insert(26, ingot);

        let original = host.attachments.to_nbt();
        assert!(prepare_paper_inventory(&mut host, level, pos, id, invalid).is_err());
        assert_eq!(host.attachments.to_nbt(), original);

        let prepared = prepare_paper_inventory(&mut host, level, pos, id, slots).unwrap();
        let failure = host.transaction(|host, _| {
            restore_paper_inventory(host, level, pos, id, prepared.clone()).unwrap();
            Err::<(), _>("abort after the Paper inventory was written")
        });
        assert!(failure.is_err());
        assert_eq!(host.attachments.to_nbt(), original);

        restore_paper_inventory(&mut host, level, pos, id, prepared.clone()).unwrap();
        let mut current = data_at(&mut host, storage).unwrap();
        assert!(current.remove(&"24".into()).is_some());
        assert!(save(&mut host, storage, current.clone()));

        restore_paper_inventory(&mut host, level, pos, id, prepared).unwrap();
        assert!(restore_paper_inventory(&mut host, level, pos, id, Compound::new()).is_err());
        assert_eq!(data_at(&mut host, storage), Some(current));
    }

    #[test]
    fn washer_counts_a_restored_output_only_for_the_same_product_and_components() {
        let mut host = recipe_host(["minecraft:sand", "minecraft:sugar", "minecraft:stone"]);
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component("minecraft:sugar", limit, Tag::Int(64));
        let mut data = Compound::new();
        for (slot, kind, count) in [
            (INPUT[0], Kind::Vanilla("minecraft:sand"), 2),
            (OUTPUT[1], Kind::Vanilla("minecraft:stone"), 64),
        ] {
            assert!(write_stack(
                &host,
                &mut data,
                slot,
                kind.stack(&host, count)
            ));
        }
        let accepts = |stack: ItemStack| {
            let mut stored = data.clone();
            assert!(write_stack(&host, &mut stored, OUTPUT[0], Some(stack)));
            test_recipe(
                &host,
                "ELECTRIC_DUST_WASHER_2",
                &stored,
                Settings::default(),
                |_| None,
            )
            .is_some()
        };
        let mut salt = SALT.stack(&host, 63).unwrap();
        salt.apply_components(&Compound::from([(limit.into(), Tag::Short(64))]))
            .unwrap();
        assert!(accepts(salt.clone()));
        assert!(!accepts(
            Kind::Vanilla("minecraft:sugar").stack(&host, 1).unwrap()
        ));
        for (key, value) in [
            (limit, Tag::Int(32)),
            ("minecraft:custom_name", Tag::String("Reserved".into())),
            (
                "minecraft:custom_data",
                Tag::compound([("other:owner", Tag::Int(1))]),
            ),
        ] {
            let mut edited = salt.clone();
            edited.set_count(1).unwrap();
            edited
                .apply_components(&Compound::from([(key.into(), value)]))
                .unwrap();
            assert!(!accepts(edited), "{key}");
        }
        salt.grow(1).unwrap();
        assert!(!accepts(salt));
    }

    #[test]
    fn freezer_delivers_both_results_to_restored_stacks_without_replacing_their_patches() {
        use mod_api::__private::{ModPhase, PhaseOwner};
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = recipe_host(["minecraft:bucket", "minecraft:ice"]);
        let level = host.level.level();
        let pos = [6, 71, 3];
        let machine = ElectricMachine::for_item("FREEZER").unwrap();
        let storage = machine.storage(level, pos);
        let mut data = Compound::new();
        let mut results = Vec::new();
        let mut full = Vec::new();
        let mut slots = vec![None; 4];
        for (index, material, max) in [
            (OUTPUT[0], "minecraft:bucket", 16),
            (OUTPUT[1], "minecraft:ice", 64),
        ] {
            let limit = "minecraft:max_stack_size";
            host.registries
                .item_component(material, limit, Tag::Int(max));
            results.push(Kind::Vanilla(material).stack(&host, 1).unwrap());
            let mut resident = Kind::Vanilla(material)
                .stack(&host, max as u32 - 1)
                .unwrap();
            resident
                .set_components(Compound::from([(limit.into(), Tag::Int(max))]))
                .unwrap();
            slots[index] = Some(resident.clone());
            assert!(write_stack(&host, &mut data, index, slots[index].clone()));
            resident.grow(1).unwrap();
            full.push(Some(resident));
        }
        let reserved = fits_all(&host, &data, &results);
        set_pending(
            &mut data,
            machine.id,
            encode_pending(&host, &results).unwrap(),
            4,
        );
        data.insert(REMAINING.into(), Tag::Int(0));
        assert!(save(&mut host, storage, data));
        host.level
            .block_entity(pos)
            .with_items(4)
            .items
            .as_mut()
            .unwrap()
            .slots = slots;
        let done = tick(
            &mut host,
            level,
            Settings::default(),
            &Rolls::default(),
            pos,
            machine.id,
            machine.cost,
            &FurnaceRecipes::default(),
        )
        .expect("the two output slots have space");
        assert!(reserved);
        assert_eq!(done.charge, 0);
        assert_eq!(done.completed.unwrap().results, results);
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots[OUTPUT[0]..],
            full
        );
        assert!(
            !data_at(&mut host, storage)
                .unwrap()
                .contains_key(&PENDING.into())
        );
    }

    #[test]
    fn machine_capacity_respects_removed_and_numeric_stack_limits_in_saved_slots() {
        let mut host = recipe_host(["minecraft:ice"]);
        let machine = ElectricMachine::for_item("FREEZER").unwrap();
        let storage = machine.storage(host.level.level(), [4, 70, 12]);
        let inventory = MachineInventory {
            storage,
            slot_keys: machine.slot_keys(),
            size: machine.slot_count(),
        };
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component("minecraft:ice", limit, Tag::Int(64));
        for (field, value, expected) in [
            (
                "!minecraft:max_stack_size",
                Tag::Compound(Compound::new()),
                1,
            ),
            (limit, Tag::Byte(16), 16),
            (limit, Tag::Long(64), 64),
            (limit, Tag::Long(99), 64),
        ] {
            let mut stack = Kind::Vanilla("minecraft:ice").stack(&host, 1).unwrap();
            stack
                .set_components(Compound::from([(field.into(), value)]))
                .unwrap();
            let resource = ItemResource::of(&stack);
            let mut data = Compound::new();
            assert!(write_stack(&host, &mut data, OUTPUT[1], Some(stack.clone())));
            assert!(save(&mut host, storage, data));
            host.transaction(|host, tx| {
                assert_eq!(inventory.insert(host, tx, OUTPUT[1], &resource, 64), expected - 1);
                Ok::<_, ()>(())
            })
            .unwrap();
            stack.set_count(expected).unwrap();
            let saved = data_at(&mut host, storage).unwrap();
            assert_eq!(stack_in(&host, &saved, OUTPUT[1]), Some(stack));
        }
    }

    #[test]
    fn a_refused_output_slot_does_not_block_delivery_to_the_next_one() {
        use mod_api::__private::{ModPhase, PhaseOwner};
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = recipe_host(["minecraft:glass"]);
        let machine = ElectricMachine::for_item("ELECTRIC_FURNACE").unwrap();
        let level = host.level.level();
        let pos = [11, 64, 5];
        let storage = machine.storage(level, pos);
        let glass = Kind::Vanilla("minecraft:glass").stack(&host, 1).unwrap();
        let mut data = Compound::new();
        set_pending(
            &mut data,
            machine.id,
            encode_pending(&host, std::slice::from_ref(&glass)).unwrap(),
            0,
        );
        assert!(save(&mut host, storage, data));
        // A handler can return zero even when the item itself would stack,
        // e.g. an occupied, undecodable slot. Exercise that with a local cap.
        let container = host
            .level
            .block_entity(pos)
            .with_items(4)
            .items
            .as_mut()
            .unwrap();
        container.limit = 1;
        container.slots[OUTPUT[0]] = Some(glass.clone());
        let result = tick(
            &mut host,
            level,
            Settings::default(),
            &Rolls::default(),
            pos,
            machine.id,
            machine.cost,
            &FurnaceRecipes::default(),
        )
        .expect("the second slot is available");
        assert_eq!(result.charge, 0);
        assert_eq!(result.completed.unwrap().results, [glass.clone()]);
        let slots = &host.level.block_entity(pos).items.as_ref().unwrap().slots;
        assert_eq!(slots[OUTPUT[0]..], [Some(glass.clone()), Some(glass)]);
    }


    #[test]
    fn machine_preflight_checks_for_space_for_a_whole_result_in_one_output_slot() {
        let mut host = FakeHost::new();
        let identifiers = [
            "minecraft:raw_iron",
            "minecraft:iron_ingot",
            "minecraft:brick",
        ]
        .map(|id| Identifier::parse(id).unwrap());
        host.registries.resolve_items(identifiers.clone()).unwrap();
        let lookup: &dyn Host = &host;
        let stack = |index: usize, count| {
            ItemStack::new(lookup.item_key(&identifiers[index]).unwrap(), count).unwrap()
        };
        let mut data = Compound::new();
        let result = stack(1, 2);
        assert!(write_stack(&host, &mut data, INPUT[0], Some(stack(0, 4))));
        assert!(write_stack(&host, &mut data, OUTPUT[0], Some(stack(1, 63))));
        assert!(write_stack(&host, &mut data, OUTPUT[1], Some(stack(2, 1))));
        assert!(!fits(&host, &data, &result));
        assert!(write_stack(&host, &mut data, OUTPUT[1], Some(stack(1, 63))));
        assert!(!fits(&host, &data, &result));
        assert!(write_stack(&host, &mut data, OUTPUT[1], Some(stack(1, 62))));
        assert!(fits(&host, &data, &result));
        assert!(fits_all(&host, &data, &[result.clone(), stack(1, 1)]));
        assert!(!fits_all(&host, &data, &[result.clone(), result]));
        assert_eq!(stack_in(&host, &data, INPUT[0]), Some(stack(0, 4)));
        assert!(matches!(data.get(&"19".into()), Some(Tag::Compound(_))));
    }

    #[test]
    fn heated_pressure_waits_when_plastic_sheets_only_fit_across_two_output_slots() {
        use crate::heated_pressure::{BUCKET_OF_OIL, PLASTIC_SHEET};

        let host = recipe_host(["minecraft:player_head", "minecraft:paper"]);
        let machine = ElectricMachine::for_item("HEATED_PRESSURE_CHAMBER_2").unwrap();
        let settings = Settings::default();
        let mut data = Compound::new();
        let oil = BUCKET_OF_OIL.stack(&host, 1);
        assert!(write_stack(&host, &mut data, INPUT[0], oil.clone()));
        for slot in OUTPUT {
            assert!(write_stack(
                &host,
                &mut data,
                slot,
                PLASTIC_SHEET.stack(&host, 60)
            ));
        }
        assert!(find_recipe(&host, &data, machine, settings, false, |_| None).is_none());
        assert_eq!(stack_in(&host, &data, INPUT[0]), oil);

        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[1],
            PLASTIC_SHEET.stack(&host, 56)
        ));
        let run = find_recipe(&host, &data, machine, settings, false, |_| None).unwrap();
        assert_eq!(run.quantity(), 1);
        assert_eq!(run.outputs, vec![PLASTIC_SHEET.stack(&host, 8).unwrap()]);
        assert_eq!(run.work_override, Some(18));
    }

    #[test]
    fn a_powered_furnace_charges_each_progress_tick_and_the_delivery_tick() {
        let actual: Vec<_> = [
            "ELECTRIC_FURNACE",
            "ELECTRIC_FURNACE_2",
            "ELECTRIC_FURNACE_3",
        ]
        .into_iter()
        .map(|id| {
            let furnace = ElectricMachine::for_item(id).unwrap();
            (
                furnace.work_ticks,
                furnace.cost,
                (furnace.work_ticks + 1) * furnace.cost,
            )
        })
        .collect();
        assert_eq!(actual, [(8, 2, 18), (4, 3, 15), (2, 5, 15)]);
    }

    #[test]
    fn grinder_recipe_priority_switches_between_default_and_amount_order() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:cobblestone",
                    "minecraft:gravel",
                    "minecraft:sand",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let cobble = crate::items::Kind::Vanilla("minecraft:cobblestone")
            .stack(&host, 8)
            .unwrap();
        let input = [Some(cobble), None];
        let settings = Settings::default();
        let legacy = single_recipe(&host, &input, grinder_recipes(settings), false).unwrap();
        assert_eq!(
            (legacy.quantity(), legacy.outputs[0].item().id(&host)),
            (1, "minecraft:gravel".into())
        );
        let sorted = single_recipe(&host, &input, grinder_recipes(settings), true).unwrap();
        assert_eq!(
            (sorted.quantity(), sorted.outputs[0].item().id(&host)),
            (8, "minecraft:sand".into())
        );
        let max_tier = ElectricMachine::for_item("ELECTRIC_ORE_GRINDER_3").unwrap();
        assert_eq!((max_tier.work_ticks, max_tier.cost), (0, 45));
    }

    #[test]
    fn heated_pressure_requires_both_inputs_and_scales_the_paper_duration() {
        use crate::{
            heated_pressure::{BLISTERING_INGOT, URANIUM},
            items::GOLD_24K,
        };

        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:player_head", "minecraft:gold_ingot"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let uranium = URANIUM.stack(&host, 1).unwrap();
        let gold = GOLD_24K.stack(&host, 1).unwrap();
        assert!(heated_recipe(&host, &[Some(gold.clone()), None], 1).is_none());
        let inputs = [Some(uranium), Some(gold)];
        let standard = heated_recipe(&host, &inputs, 1).unwrap();
        assert_eq!(standard.quantity(), 2);
        assert_eq!(standard.work_override, Some(60));
        assert!(BLISTERING_INGOT.matches(&host, &standard.outputs[0]));
        let upgraded = heated_recipe(&host, &inputs, 5).unwrap();
        assert_eq!(upgraded.work_override, Some(12));
    }

    fn recipe_host<const N: usize>(items: [&str; N]) -> FakeHost {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(items.map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host
    }

    fn test_recipe(
        host: &dyn ServerHost,
        id: &str,
        data: &Compound,
        settings: Settings,
        roll: impl FnMut(u32) -> Option<u32>,
    ) -> Option<RecipeRun> {
        find_recipe(
            host,
            data,
            ElectricMachine::for_item(id).unwrap(),
            settings,
            false,
            roll,
        )
    }

    #[test]
    fn completion_reports_listener_edits_but_charges_the_original_enchanting_slots() {
        use crate::hand_machine::craft_tests::CraftHost;
        use crate::item_action::stack_value;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let pos = [4, 60, -8];
        let machine = ElectricMachine::for_item("AUTO_ENCHANTER").unwrap();
        for target in INPUT {
            let mut host = CraftHost::new("minecraft:oak_log", None);
            host.game.registries.allow_enchantment("minecraft:sharpness", "minecraft:diamond_sword");
            let mut data = Compound::new();
            let sword = host.stock("minecraft:diamond_sword", 1);
            let mut edited = sword.clone();
            edited.set_damage(23);
            let mut book = host.stock("minecraft:enchanted_book", 1);
            book.apply_components(&Compound::from([(
                "minecraft:stored_enchantments".into(),
                Tag::compound([("minecraft:sharpness", Tag::Int(3))]),
            )])).unwrap();
            assert!(write_stack(&host, &mut data, target, Some(sword.clone())));
            assert!(write_stack(&host, &mut data, 1 - target, Some(book.clone())));
            let changed = stack_value(&host, &edited).unwrap();
            host.auxiliary_response = Some(Some(changed.to_string()));
            let (run, reported) = live_enchantment(
                &mut host, &data, machine.enchanting().unwrap(), "minecraft:overworld", pos, false,
            ).unwrap();
            assert_eq!(run.inputs, [(target, sword, 1), (1 - target, book.clone(), 1)]);
            assert_eq!(run.outputs[0].damage_component(), Some(23));
            assert_eq!(host.auxiliary_actions.len(), 2);
            assert_eq!(host.auxiliary_actions[1].2["item"], changed);
            let mut pending = Compound::new();
            set_pending(
                &mut pending, machine.id, encode_pending(&host, &run.outputs).unwrap(),
                run.work_override.unwrap() as i32,
            );
            pending.insert(OPERATION_INGREDIENTS.into(), reported);
            assert!(removed_completion(&host, machine, &pending).is_none());
            pending.insert(REMAINING.into(), Tag::Int(0));
            let finished = removed_completion(&host, machine, &pending).unwrap();
            let level = host.active_level;
            finished.publish(&mut host, level, pos, machine.id);
            let [(topic, payload)] = host.notifications.as_slice() else {
                panic!("expected one completion event");
            };
            assert_eq!(topic, "slimefun:async_machine_operation_finish");
            assert_eq!(payload["ingredients"], serde_json::json!([
                changed, stack_value(&host, &book).unwrap()
            ]));
        }
    }

    #[test]
    fn auto_enchanter_transfers_supported_levels_and_reserves_both_outputs() {
        let mut host = recipe_host([
            "minecraft:diamond_sword",
            "minecraft:enchanted_book",
            "minecraft:book",
        ]);
        let sword_id = "minecraft:diamond_sword";
        for enchantment in [
            "minecraft:sharpness",
            "minecraft:smite",
            "minecraft:vanishing_curse",
        ] {
            host.registries.allow_enchantment(enchantment, sword_id);
        }
        let mut sword = Kind::Vanilla(sword_id).stack(&host, 1).unwrap();
        sword.set_damage(37);
        let identity = Tag::String("Keep this blade".into());
        sword
            .apply_components(&Compound::from([
                ("minecraft:custom_name".into(), identity.clone()),
                ("minecraft:repair_cost".into(), Tag::Int(17)),
                (
                    "minecraft:enchantments".into(),
                    Tag::compound([("minecraft:sharpness", Tag::Int(6))]),
                ),
            ]))
            .unwrap();
        let mut book = Kind::Vanilla("minecraft:enchanted_book")
            .stack(&host, 1)
            .unwrap();
        book.apply_components(&Compound::from([(
            "minecraft:stored_enchantments".into(),
            Tag::compound([
                ("minecraft:sharpness", Tag::Int(7)),
                ("minecraft:smite", Tag::Int(4)),
                ("minecraft:vanishing_curse", Tag::Int(1)),
                ("minecraft:efficiency", Tag::Int(3)),
            ]),
        )]))
        .unwrap();
        let mut data = Compound::new();
        assert!(write_stack(&host, &mut data, 0, Some(sword.clone())));
        assert!(write_stack(&host, &mut data, 1, Some(book.clone())));
        let run = |id, data: &Compound| {
            test_recipe(&host, id, data, Settings::default(), |_| unreachable!())
        };
        let first = run("AUTO_ENCHANTER", &data).unwrap();
        let second = run("AUTO_ENCHANTER_2", &data).unwrap();
        assert_eq!(
            (first.work_override, second.work_override),
            (Some(450), Some(150))
        );
        assert_eq!(
            remaining(&Compound::from([(REMAINING.into(), Tag::Int(450))])),
            Some(450)
        );
        assert_eq!(first.quantity(), 2);
        let enchanted = &first.outputs[0];
        let patch = enchanted.components().unwrap().as_nbt();
        assert_eq!(enchanted.damage_component(), Some(37));
        assert_eq!(patch.get(&"minecraft:custom_name".into()), Some(&identity));
        assert_eq!(
            patch.get(&"minecraft:repair_cost".into()),
            Some(&Tag::Int(17))
        );
        assert_eq!(
            patch.get(&"minecraft:enchantments".into()),
            Some(&Tag::compound([
                ("minecraft:sharpness", Tag::Int(7)),
                ("minecraft:smite", Tag::Int(4)),
                ("minecraft:vanishing_curse", Tag::Int(1)),
            ])),
        );
        assert!(Kind::Vanilla("minecraft:book").matches(&host, &first.outputs[1]));

        // An existing output blocks the two-product operation, even with one free slot.
        assert!(write_stack(&host, &mut data, 2, Some(book.clone())));
        assert!(run("AUTO_ENCHANTER", &data).is_none());
        assert_eq!(stack_in(&host, &data, 0), Some(sword));
        assert_eq!(stack_in(&host, &data, 1), Some(book.clone()));

        assert!(write_stack(&host, &mut data, 2, None));
        // The same book would have nothing to improve on the result.
        assert!(write_stack(&host, &mut data, 0, Some(enchanted.clone())));
        assert!(run("AUTO_ENCHANTER", &data).is_none());
        assert!(write_stack(&host, &mut data, 0, Some(book)));
        assert!(write_stack(
            &host,
            &mut data,
            1,
            Some(Kind::Vanilla(sword_id).stack(&host, 1).unwrap())
        ));
        assert!(run("AUTO_ENCHANTER", &data).is_some());
    }

    #[test]
    fn auto_disenchanter_moves_repair_cost_and_direct_levels_to_a_new_book() {
        let host = recipe_host([
            "minecraft:diamond_sword",
            "minecraft:enchanted_book",
            "minecraft:book",
        ]);
        let mut sword = Kind::Vanilla("minecraft:diamond_sword")
            .stack(&host, 1)
            .unwrap();
        sword.set_damage(37);
        let enchantments = Tag::compound([
            ("minecraft:sharpness", Tag::Int(7)),
            ("minecraft:smite", Tag::Int(4)),
            ("minecraft:vanishing_curse", Tag::Int(1)),
        ]);
        sword
            .apply_components(&Compound::from([
                ("minecraft:enchantments".into(), enchantments.clone()),
                ("minecraft:repair_cost".into(), Tag::Int(17)),
            ]))
            .unwrap();
        let book = Kind::Vanilla("minecraft:book").stack(&host, 12).unwrap();
        let mut data = Compound::new();
        assert!(write_stack(&host, &mut data, 0, Some(book)));
        assert!(write_stack(&host, &mut data, 1, Some(sword)));
        let run =
            |id| test_recipe(&host, id, &data, Settings::default(), |_| unreachable!()).unwrap();
        let first = run("AUTO_DISENCHANTER");
        let second = run("AUTO_DISENCHANTER_2");
        assert_eq!(
            (first.work_override, second.work_override),
            (Some(540), Some(180))
        );
        assert_eq!(first.quantity(), 2);
        assert_eq!(first.outputs[0].damage_component(), Some(37));
        assert!(first.outputs[0].components().is_none());
        assert_eq!(
            first.outputs[1].components().unwrap().as_nbt(),
            &Compound::from([
                ("minecraft:stored_enchantments".into(), enchantments),
                ("minecraft:repair_cost".into(), Tag::Int(17)),
            ]),
        );
        assert_eq!(first.outputs[1].count(), 1);
    }

    #[test]
    fn fixed_machine_recipes_report_registered_items_but_debit_the_renamed_stack() {
        use mod_api::__private::{ModPhase, PhaseOwner};

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for (id, kind, required, product) in [
            (
                "ELECTRIC_PRESS",
                crate::items::STEEL_INGOT,
                8,
                crate::items::STEEL_PLATE,
            ),
            ("ELECTRIC_DUST_WASHER", PULVERIZED_ORE, 1, PURE_ORE_CLUSTER),
        ] {
            let mut host = recipe_host([
                "minecraft:iron_ingot",
                "minecraft:paper",
                "minecraft:gunpowder",
            ]);
            let machine = ElectricMachine::for_item(id).unwrap();
            let level = host.level.level();
            let pos = [2, 65, 3];
            let mut actual = kind.stack(&host, required + 2).unwrap();
            actual
                .apply_components(&Compound::from([
                    (
                        "minecraft:custom_name".into(),
                        Tag::String("Warehouse batch".into()),
                    ),
                    ("minecraft:custom_model_data".into(), Tag::Int(77)),
                ]))
                .unwrap();
            let mut data = Compound::new();
            assert!(write_stack(
                &host,
                &mut data,
                INPUT[1],
                Some(actual.clone())
            ));
            let storage = machine.storage(level, pos);
            assert!(save(&mut host, storage, data));
            host.level
                .block_entity(pos)
                .with_items(4)
                .items
                .as_mut()
                .unwrap()
                .slots[INPUT[1]] = Some(actual.clone());

            let step = |host: &mut FakeHost| {
                tick(
                    host,
                    level,
                    Settings::default(),
                    &Rolls::default(),
                    pos,
                    id,
                    machine.cost,
                    &FurnaceRecipes::default(),
                )
                .unwrap()
            };
            assert!(step(&mut host).completed.is_none());
            actual.set_count(2).unwrap();
            let slot = &host.level.block_entity(pos).items.as_ref().unwrap().slots[INPUT[1]];
            assert_eq!(slot.as_ref(), Some(&actual), "{id}");
            let snapshot = data_at(&mut host, storage).unwrap();
            let left = remaining(&snapshot).unwrap();
            for _ in 0..left {
                assert!(step(&mut host).completed.is_none());
            }
            let completion = step(&mut host).completed.unwrap();
            assert_eq!(completion.results, [product.stack(&host, 1).unwrap()]);
            assert_eq!(
                completion.ingredients,
                [kind.stack(&host, required).unwrap()],
                "{id}"
            );
        }
    }

    #[test]
    fn electric_press_preserves_registration_priority_quantities_and_speed() {
        let host = recipe_host([
            "minecraft:flint",
            "minecraft:cobblestone",
            "minecraft:glass",
            "minecraft:glass_pane",
        ]);
        let mut data = Compound::new();
        let flint = Kind::Vanilla("minecraft:flint");
        let glass = Kind::Vanilla("minecraft:glass");
        let settings = Settings::default();
        let run = |data: &Compound| {
            test_recipe(
                &host,
                "ELECTRIC_PRESS_2",
                data,
                settings,
                |_| unreachable!(),
            )
        };
        assert_eq!(electric_processing::PRESSING.len(), 39);
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            glass.stack(&host, 1)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[1],
            flint.stack(&host, 6)
        ));
        let cobble = run(&data).unwrap();
        assert!(Kind::Vanilla("minecraft:cobblestone").matches(&host, &cobble.outputs[0]));
        assert_eq!(
            (
                cobble.quantity(),
                cobble.outputs[0].count(),
                cobble.work_override
            ),
            (6, 1, Some(2))
        );
        assert!(matches!(cobble.inputs.as_slice(), [(1, _, _)]));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[1],
            flint.stack(&host, 5)
        ));
        let panes = run(&data).unwrap();
        assert!(Kind::Vanilla("minecraft:glass_pane").matches(&host, &panes.outputs[0]));
        assert_eq!(
            (
                panes.quantity(),
                panes.outputs[0].count(),
                panes.work_override
            ),
            (1, 3, Some(3))
        );
    }

    #[test]
    fn electric_panning_only_rolls_on_eligible_inputs_and_respects_tier_output_limits() {
        let host = recipe_host([
            "minecraft:flint",
            "minecraft:brick",
            "minecraft:gravel",
            "minecraft:soul_soil",
            "minecraft:quartz",
        ]);
        let mut data = Compound::new();
        let flint = Kind::Vanilla("minecraft:flint");
        let brick = Kind::Vanilla("minecraft:brick");
        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[0],
            flint.stack(&host, 63)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[1],
            brick.stack(&host, 1)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            Kind::Vanilla("minecraft:gravel").stack(&host, 5)
        ));
        let mut settings = Settings::default();
        assert!(
            test_recipe(&host, "ELECTRIC_GOLD_PAN_2", &data, settings, |_| {
                panic!("Paper never rolls when both output slots are occupied by default")
            })
            .is_none()
        );
        settings.gold_pan_override_output_limit[1] = true;
        let rolled = test_recipe(&host, "ELECTRIC_GOLD_PAN_2", &data, settings, |bound| {
            assert_eq!(bound, 1 << 24);
            Some(0)
        })
        .unwrap();
        assert_eq!((rolled.quantity(), rolled.work_override), (1, Some(2)));
        assert!(flint.matches(&host, &rolled.outputs[0]));

        assert!(write_stack(&host, &mut data, OUTPUT[1], None));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            brick.stack(&host, 1)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[1],
            Kind::Vanilla("minecraft:soul_soil").stack(&host, 4)
        ));
        let mut calls = 0;
        let nether = test_recipe(&host, "ELECTRIC_GOLD_PAN_3", &data, settings, |_| {
            calls += 1;
            Some(0)
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert!(matches!(nether.inputs.as_slice(), [(1, _, _)]));
        assert!(Kind::Vanilla("minecraft:quartz").matches(&host, &nether.outputs[0]));
        assert_eq!(nether.work_override, Some(0));
    }

    #[test]
    fn electric_panning_uses_each_paper_pan_weight_and_does_not_consume_when_disabled() {
        let host = recipe_host([
            "minecraft:gravel",
            "minecraft:soul_soil",
            "minecraft:clay_ball",
            "minecraft:ghast_tear",
        ]);
        let mut data = Compound::new();
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            Kind::Vanilla("minecraft:gravel").stack(&host, 5)
        ));
        let mut settings = Settings::default();
        let config = r#"
            [items.GOLD_PAN.chance]
            FLINT = 0
            CLAY = 1
            SIFTED_ORE = 0
            IRON_NUGGET = 0
            [items.NETHER_GOLD_PAN.chance]
            QUARTZ = 0
            GOLD_NUGGET = 0
            NETHER_WART = 0
            BLAZE_POWDER = 0
            GLOWSTONE_DUST = 0
            GHAST_TEAR = 7
        "#;
        let parsed = config.parse::<toml::Table>().unwrap();
        settings.pan_weights.read_config(parsed.get("items"));

        let ids = [
            "ELECTRIC_GOLD_PAN",
            "ELECTRIC_GOLD_PAN_2",
            "ELECTRIC_GOLD_PAN_3",
        ];
        for id in ids {
            let recipe = test_recipe(&host, id, &data, settings, |bound| Some(bound - 1)).unwrap();
            assert_eq!(recipe.quantity(), 1);
            assert!(Kind::Vanilla("minecraft:clay_ball").matches(&host, &recipe.outputs[0]));
        }

        let disabled = config.replace("CLAY = 1", "CLAY = 0");
        settings
            .pan_weights
            .read_config(disabled.parse::<toml::Table>().unwrap().get("items"));
        for id in ids {
            assert!(
                test_recipe(&host, id, &data, settings, |_| panic!(
                    "disabled Gravel ran"
                ))
                .is_none()
            );
        }
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[1],
            Kind::Vanilla("minecraft:soul_soil").stack(&host, 4)
        ));
        for id in ids {
            let recipe = test_recipe(&host, id, &data, settings, |bound| Some(bound - 1)).unwrap();
            assert!(matches!(recipe.inputs.as_slice(), [(1, _, 1)]));
            assert!(Kind::Vanilla("minecraft:ghast_tear").matches(&host, &recipe.outputs[0]));
        }
    }

    #[test]
    fn electric_gravel_washing_and_ingot_processing_follow_the_paper_chain() {
        use crate::items::{LEAD_DUST, LEAD_INGOT};

        let host = recipe_host([
            "minecraft:brick",
            "minecraft:gravel",
            "minecraft:gunpowder",
            "minecraft:sand",
            "minecraft:sugar",
            "minecraft:iron_ingot",
        ]);
        let mut data = Compound::new();
        let mut settings = Settings::default();
        let gravel = Kind::Vanilla("minecraft:gravel").stack(&host, 1);
        assert!(write_stack(&host, &mut data, INPUT[0], gravel));
        let sifted = test_recipe(&host, "ELECTRIC_GOLD_PAN", &data, settings, |bound| {
            Some(bound * 61 / 100)
        })
        .unwrap();
        assert!(SIFTED_ORE.matches(&host, &sifted.outputs[0]));

        let washer = "ELECTRIC_DUST_WASHER_2";
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            Some(sifted.outputs[0].clone())
        ));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[1],
            Kind::Vanilla("minecraft:sand").stack(&host, 1)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[0],
            LEAD_DUST.stack(&host, 63)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[1],
            SALT.stack(&host, 63)
        ));
        assert!(
            test_recipe(&host, washer, &data, settings, |_| {
                panic!("nonlegacy dust washing waits for an empty output slot")
            })
            .is_none()
        );
        settings.legacy_dust_washer = true;
        let dust = test_recipe(&host, washer, &data, settings, |bound| {
            assert_eq!(bound, 9);
            Some(7)
        })
        .unwrap();
        assert!(LEAD_DUST.matches(&host, &dust.outputs[0]));
        assert_eq!(dust.work_override, Some(4));

        assert!(write_stack(&host, &mut data, INPUT[0], None));
        let salt = test_recipe(
            &host,
            washer,
            &data,
            Settings::default(),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!((salt.quantity(), salt.outputs[0].count()), (1, 1));
        assert!(SALT.matches(&host, &salt.outputs[0]));

        data.clear();
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            Some(dust.outputs[0].clone())
        ));
        let factory = ElectricMachine::for_item("ELECTRIC_INGOT_FACTORY_3").unwrap();
        let ingot =
            find_recipe(&host, &data, factory, settings, false, |_| unreachable!()).unwrap();
        assert!(LEAD_INGOT.matches(&host, &ingot.outputs[0]));
        assert_eq!(
            (
                ingot.quantity(),
                ingot.outputs[0].count(),
                factory.work_ticks,
                factory.cost
            ),
            (1, 1, 2, 20)
        );
    }

    #[test]
    fn electric_grinder_uses_paper_crusher_order_for_equal_amounts() {
        let host = recipe_host([
            "minecraft:raw_gold",
            "minecraft:glowstone_dust",
            "minecraft:coal_ore",
            "minecraft:coal",
        ]);
        let mut data = Compound::new();
        let raw = Kind::Vanilla("minecraft:raw_gold");
        let ore = Kind::Vanilla("minecraft:coal_ore");
        for legacy_ore_grinder in [false, true] {
            for double_ores in [false, true] {
                let settings = Settings {
                    legacy_ore_grinder,
                    double_ores,
                    ..Settings::default()
                };
                assert!(write_stack(&host, &mut data, INPUT[0], raw.stack(&host, 8)));
                assert!(write_stack(&host, &mut data, INPUT[1], ore.stack(&host, 4)));
                let next = |data: &Compound| {
                    test_recipe(&host, "ELECTRIC_ORE_GRINDER", data, settings, |_| None).unwrap()
                };
                let first = next(&data);
                assert_eq!(first.inputs[0].0, INPUT[1]);
                assert!(Kind::Vanilla("minecraft:coal").matches(&host, &first.outputs[0]));
                assert_eq!(first.outputs[0].count(), 1 + u32::from(double_ores));
                assert!(write_stack(&host, &mut data, INPUT[1], None));
                let second = next(&data);
                assert!(GOLD_DUST.matches(&host, &second.outputs[0]));
                assert_eq!(second.outputs[0].count(), 1);
            }
        }
    }

    #[test]
    fn electric_ingot_machines_try_the_registered_recipe_before_the_first_slot() {
        use crate::items::{ALUMINUM_DUST, ALUMINUM_INGOT, IRON_DUST};

        let host = recipe_host([
            "minecraft:gunpowder",
            "minecraft:iron_ingot",
            "minecraft:sugar",
        ]);
        let iron = Kind::Vanilla("minecraft:iron_ingot");
        for (machine, early, late, output, later_output) in [
            (
                "ELECTRIC_INGOT_FACTORY",
                IRON_DUST,
                ALUMINUM_DUST,
                iron,
                ALUMINUM_INGOT,
            ),
            (
                "ELECTRIC_INGOT_FACTORY_2",
                IRON_DUST,
                ALUMINUM_DUST,
                iron,
                ALUMINUM_INGOT,
            ),
            (
                "ELECTRIC_INGOT_FACTORY_3",
                IRON_DUST,
                ALUMINUM_DUST,
                iron,
                ALUMINUM_INGOT,
            ),
            (
                "ELECTRIC_INGOT_PULVERIZER",
                iron,
                ALUMINUM_INGOT,
                IRON_DUST,
                ALUMINUM_DUST,
            ),
        ] {
            let mut data = Compound::new();
            let next =
                |data: &Compound| test_recipe(&host, machine, data, Settings::default(), |_| None);
            assert!(write_stack(
                &host,
                &mut data,
                INPUT[0],
                late.stack(&host, 4)
            ));
            assert!(write_stack(
                &host,
                &mut data,
                INPUT[1],
                early.stack(&host, 2)
            ));
            let run = next(&data).unwrap();
            assert_eq!(run.inputs[0].0, INPUT[1]);
            assert_eq!(run.quantity(), 1);
            assert!(output.matches(&host, &run.outputs[0]));
            for slot in OUTPUT {
                assert!(write_stack(
                    &host,
                    &mut data,
                    slot,
                    later_output.stack(&host, 1)
                ));
            }
            // AContainer stops here; it does not consume the lower priority
            // ingredient just because that result would fit.
            assert!(next(&data).is_none());
            assert!(write_stack(&host, &mut data, INPUT[1], None));
            assert!(later_output.matches(&host, &next(&data).unwrap().outputs[0]));
        }
    }

    #[test]
    fn the_ingot_pulverizer_keeps_its_two_vanilla_recipes_before_paper_post_setup() {
        use crate::items::LEAD_INGOT;

        let host = recipe_host([
            "minecraft:copper_ingot",
            "minecraft:glowstone_dust",
            "minecraft:gold_ingot",
            "minecraft:gunpowder",
            "minecraft:iron_ingot",
        ]);
        let machine = ElectricMachine::for_item("ELECTRIC_INGOT_PULVERIZER").unwrap();
        for (ingot, dust) in [
            (Kind::Vanilla("minecraft:gold_ingot"), GOLD_DUST),
            (Kind::Vanilla("minecraft:copper_ingot"), COPPER_DUST),
        ] {
            let mut data = Compound::new();
            let input = ingot.stack(&host, 4).unwrap();
            assert!(write_stack(&host, &mut data, INPUT[0], Some(input.clone())));
            let active = find_recipe(&host, &data, machine, Settings::default(), false, |_| None)
                .unwrap();
            assert_eq!(active.quantity(), 1);
            assert!(dust.matches(&host, &active.outputs[0]));

            let inputs = [Some(input), None];
            let installed = single_recipe(&host, &inputs, ingot_pulverizer_recipes(false), false)
                .unwrap();
            assert!(dust.matches(&host, &installed.outputs[0]));
        }
        let paper_ingot = [LEAD_INGOT.stack(&host, 1), None];
        assert!(single_recipe(&host, &paper_ingot, ingot_pulverizer_recipes(true), false).is_some());
        assert!(single_recipe(&host, &paper_ingot, ingot_pulverizer_recipes(false), false).is_none());
    }

    #[test]
    fn both_smeltery_tiers_turn_old_paper_chocolate_milk_into_one_hot_drink() {
        use crate::items::{CHRISTMAS_CHOCOLATE_MILK, CHRISTMAS_HOT_CHOCOLATE, ID_KEY};

        let host = recipe_host(["minecraft:potion"]);
        let archived = ItemStack::from_nbt(
            &host,
            &Compound::from([
                ("id".into(), Tag::String("minecraft:potion".into())),
                ("count".into(), Tag::Int(1)),
                (
                    "components".into(),
                    Tag::compound([(
                        "minecraft:custom_data",
                        Tag::compound([(
                            "PublicBukkitValues",
                            Tag::compound([(
                                ID_KEY,
                                Tag::String("CHRISTMAS_CHOCOLATE_MILK".into()),
                            )]),
                        )]),
                    )]),
                ),
            ]),
        )
        .unwrap();
        assert!(CHRISTMAS_CHOCOLATE_MILK.matches(&host, &archived));
        for (id, index, shown_slot, cost, work, required) in [
            ("ELECTRIC_SMELTERY", SMELTERY_INPUT[0], 10, 10, 24, 250),
            ("ELECTRIC_SMELTERY_2", SMELTERY_INPUT[5], 29, 20, 8, 180),
        ] {
            let machine = ElectricMachine::for_item(id).unwrap();
            assert_eq!(machine.menu_slots()[index], shown_slot);
            let mut data = Compound::new();
            assert!(write_stack(&host, &mut data, index, Some(archived.clone())));
            let plan =
                find_recipe(&host, &data, machine, Settings::default(), false, |_| None).unwrap();
            assert_eq!(plan.inputs, [(index, archived.clone(), 1)]);
            assert_eq!(plan.outputs.len(), 1);
            assert_eq!(plan.outputs[0].count(), 1);
            assert!(CHRISTMAS_HOT_CHOCOLATE.matches(&host, &plan.outputs[0]));
            assert_eq!((machine.cost, plan.work_override), (cost, Some(work)));
            let spent = (0..=work).rev().fold(required, |charge, remaining| {
                pending_charge(machine, remaining, charge).unwrap()
            });
            assert_eq!(spent, 0);
        }
    }

    #[test]
    fn electric_smeltery_uses_the_paper_slots_and_prioritizes_the_six_ingredient_alloy() {
        let recipes = advanced_processing::smeltery_recipes();
        assert_eq!(recipes.len(), 33);
        let reinforced = recipes[0];
        assert_eq!(reinforced.output.kind, crate::items::REINFORCED_ALLOY_INGOT);
        assert_eq!(reinforced.inputs.len(), 6);
        let host = recipe_host([
            "minecraft:iron_ingot",
            "minecraft:gold_ingot",
            "minecraft:nether_brick",
            "minecraft:brick",
            "minecraft:copper_ingot",
            "minecraft:gunpowder",
        ]);
        let mut data = Compound::new();
        let machine = ElectricMachine::for_item("ELECTRIC_SMELTERY_2").unwrap();
        assert_eq!(machine.slot_count(), 8);
        assert_eq!(
            SMELTERY_INPUT.map(|slot| MENU_SLOTS[slot]),
            [10, 11, 19, 20, 28, 29]
        );
        for (index, ingredient) in SMELTERY_INPUT
            .into_iter()
            .zip(reinforced.inputs.iter().rev())
        {
            let mut input = ingredient.kind.stack(&host, 3).unwrap();
            if matches!(ingredient.kind, Kind::Slimefun(_)) {
                input
                    .apply_components(&Compound::from([(
                        "minecraft:custom_name".into(),
                        Tag::String("Stored alloy batch".into()),
                    )]))
                    .unwrap();
            }
            assert!(write_stack(&host, &mut data, index, Some(input)));
        }
        let recipe = find_recipe(
            &host,
            &data,
            machine,
            Settings::default(),
            false,
            |_| unreachable!(),
        )
        .unwrap();
        assert!(reinforced.output.kind.matches(&host, &recipe.outputs[0]));
        assert_eq!((recipe.quantity(), recipe.work_override), (6, Some(8)));
        assert!(
            recipe
                .inputs
                .iter()
                .map(|(slot, _, _)| *slot)
                .eq(SMELTERY_INPUT.into_iter().rev())
        );
        let ingredients = recipe.ingredients(&host).unwrap();
        // Output decoding remains bounded to two stacks, even for this machine.
        assert!(decode_pending(&host, &ingredients).is_none());
        let mut operation = Compound::new();
        set_pending(
            &mut operation,
            machine.id,
            encode_pending(&host, &recipe.outputs).unwrap(),
            8,
        );
        operation.insert(OPERATION_INGREDIENTS.into(), ingredients);
        assert!(removed_completion(&host, machine, &operation).is_none());
        operation.insert(REMAINING.into(), Tag::Int(0));
        let finished = removed_completion(&host, machine, &operation).unwrap();
        assert_eq!(finished.ingredients.len(), 6);
        for (actual, required) in finished.ingredients.iter().zip(reinforced.inputs) {
            assert_eq!(actual, &required.kind.stack(&host, required.count).unwrap());
        }
        assert_eq!(finished.results, recipe.outputs);

        assert!(write_stack(&host, &mut data, SMELTERY_INPUT[0], None));
        assert!(
            find_recipe(
                &host,
                &data,
                machine,
                Settings::default(),
                false,
                |_| unreachable!()
            )
            .is_none()
        );
        data.clear();
        let iron_dust = crate::items::IRON_DUST.stack(&host, 3).unwrap();
        assert!(write_stack(
            &host,
            &mut data,
            SMELTERY_INPUT[0],
            Some(iron_dust)
        ));
        assert!(
            find_recipe(
                &host,
                &data,
                machine,
                Settings::default(),
                false,
                |_| unreachable!()
            )
            .is_none()
        );
    }

    #[test]
    fn electrified_crucible_melts_paper_material_quantities_and_powers_a_lava_generator() {
        use crate::advanced_processing::{EMPTY_BUCKET, LAVA_BUCKET};

        let host = recipe_host([
            "minecraft:bucket",
            "minecraft:blue_terracotta",
            "minecraft:lava_bucket",
        ]);
        let mut data = Compound::new();
        let machine = ElectricMachine::for_item("ELECTRIFIED_CRUCIBLE_3").unwrap();
        let terracotta = Kind::Vanilla("minecraft:blue_terracotta");
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[1],
            EMPTY_BUCKET.stack(&host, 1)
        ));
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            terracotta.stack(&host, 11)
        ));
        assert!(
            find_recipe(
                &host,
                &data,
                machine,
                Settings::default(),
                false,
                |_| unreachable!()
            )
            .is_none()
        );
        assert!(write_stack(
            &host,
            &mut data,
            INPUT[0],
            terracotta.stack(&host, 12)
        ));
        let melt = find_recipe(
            &host,
            &data,
            machine,
            Settings::default(),
            false,
            |_| unreachable!(),
        )
        .unwrap();
        assert!(LAVA_BUCKET.matches(&host, &melt.outputs[0]));
        assert_eq!(
            (melt.quantity(), melt.work_override, machine.cost),
            (13, Some(4), 60)
        );
        let fuel = fuel_generators::generator("LAVA_GENERATOR")
            .unwrap()
            .fuel(
                &host,
                &TagFuels::default(),
                &melt.outputs[0],
            )
            .unwrap();
        assert_eq!(fuel.ticks, 80);
        assert!(fuel.returns_bucket);
    }

    #[test]
    fn refinery_produces_the_combustion_reactor_fuel_with_the_paper_duration() {
        let host = recipe_host(["minecraft:player_head", "minecraft:bucket"]);
        let mut data = Compound::new();
        let machine = ElectricMachine::for_item("REFINERY").unwrap();
        let empty = advanced_processing::EMPTY_BUCKET.stack(&host, 1);
        assert!(write_stack(&host, &mut data, INPUT[0], empty));
        assert!(
            find_recipe(
                &host,
                &data,
                machine,
                Settings::default(),
                false,
                |_| unreachable!()
            )
            .is_none()
        );
        let oil = crate::heated_pressure::BUCKET_OF_OIL.stack(&host, 2);
        assert!(write_stack(&host, &mut data, INPUT[1], oil));
        let refined = find_recipe(
            &host,
            &data,
            machine,
            Settings::default(),
            false,
            |_| unreachable!(),
        )
        .unwrap();
        assert!(fuel_generators::BUCKET_OF_FUEL.matches(&host, &refined.outputs[0]));
        assert_eq!(
            (refined.quantity(), refined.work_override, machine.cost),
            (1, Some(80), 16)
        );
        let fuel = fuel_generators::generator("COMBUSTION_REACTOR")
            .unwrap()
            .fuel(
                &host,
                &TagFuels::default(),
                &refined.outputs[0],
            )
            .unwrap();
        assert_eq!(fuel.ticks, 180);
        assert!(fuel.returns_bucket);
    }

    #[test]
    fn an_exhausted_oil_pump_discards_overflow_when_its_oil_result_would_fit() {
        let mut host = recipe_host([
            "minecraft:bucket",
            "minecraft:stone",
            "minecraft:player_head",
        ]);
        let level = host.level.level();
        let pos = [8, 71, -12];
        let pump = ElectricMachine::for_item("OIL_PUMP").unwrap();
        host.registries.item_component(
            "minecraft:bucket",
            "minecraft:max_stack_size",
            Tag::Int(16),
        );
        let empty_bucket = advanced_processing::EMPTY_BUCKET;
        let bucket_of_oil = crate::heated_pressure::BUCKET_OF_OIL;
        let other = Kind::Vanilla("minecraft:stone").stack(&host, 7);
        let mut data = Compound::new();
        let mut slots = vec![
            empty_bucket.stack(&host, 16),
            other,
            bucket_of_oil.stack(&host, 64),
            empty_bucket.stack(&host, 15),
        ];
        for (index, stack) in slots.iter().cloned().enumerate() {
            assert!(write_stack(&host, &mut data, index, stack));
        }
        let plan = |host: &FakeHost, data: &Compound| {
            find_recipe(
                host,
                data,
                pump,
                Settings::default(),
                false,
                |_| unreachable!(),
            )
        };
        assert!(plan(&host, &data).is_none());

        slots[OUTPUT[0]] = bucket_of_oil.stack(&host, 63);
        assert!(write_stack(
            &host,
            &mut data,
            OUTPUT[0],
            slots[OUTPUT[0]].clone()
        ));
        let run = plan(&host, &data).unwrap();
        assert!(bucket_of_oil.matches(&host, &run.outputs[0]));
        assert_eq!((run.quantity(), pump.work_ticks, pump.cost), (1, 52, 14));
        let [(0, buckets, 1)] = run.inputs.as_slice() else {
            panic!("the pump must consume a bucket from its first input");
        };
        let items = host
            .level
            .block_entity(pos)
            .with_items(4)
            .items
            .as_mut()
            .unwrap();
        items.slots = slots.clone();
        items.limit = 15;
        let return_buckets = |host: &mut dyn ServerHost| {
            move_input_to_output(host, level, pos, INPUT[0], buckets, OutputOverflow::Discard)
        };
        assert!(!return_buckets(&mut host));
        let items = host.level.block_entity(pos).items.as_mut().unwrap();
        assert_eq!(items.slots, slots);
        items.limit = 64;
        assert!(!move_input_to_output(
            &mut host,
            level,
            pos,
            INPUT[0],
            buckets,
            OutputOverflow::Retry
        ));
        let denied = host.transaction(|host, _| {
            assert!(return_buckets(host));
            Err::<(), ()>(())
        });
        assert_eq!(denied, Err(()));
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            slots
        );

        assert!(return_buckets(&mut host));
        slots[INPUT[0]] = None;
        slots[OUTPUT[1]] = empty_bucket.stack(&host, 16);
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            slots
        );

        use crate::networks::Component;
        assert_eq!(
            Component::for_item("OIL_PUMP"),
            Some(Component::ElectricMachine {
                capacity: 256,
                carrier: "minecraft:player_head"
            })
        );
    }

    #[test]
    fn charging_bench_debits_ten_joules_then_releases_a_full_item_to_its_output() {
        let mut host = recipe_host(["minecraft:compass", "minecraft:stone"]);
        let level = host.level.level();
        let pos = [5, 70, -12];
        let id = "CHARGING_BENCH";
        let machine = ElectricMachine::for_item(id).unwrap();
        let storage = machine.storage(level, pos);
        assert!(storage.plain);
        assert_eq!(
            crate::networks::Component::for_item(id),
            Some(crate::networks::Component::ElectricMachine {
                capacity: 128,
                carrier: "minecraft:crafting_table"
            },)
        );

        let mut item = Kind::Vanilla("minecraft:compass").stack(&host, 1).unwrap();
        item.set_components(Compound::from([(
            "minecraft:custom_data".into(),
            Tag::compound([(
                "PublicBukkitValues",
                Tag::compound([
                    (
                        crate::items::ID_KEY,
                        Tag::String("PORTABLE_TELEPORTER".into()),
                    ),
                    ("slimefun:item_charge", Tag::Float(49.75f32.to_bits())),
                ]),
            )]),
        )]))
        .unwrap();
        let mut initial = Compound::new();
        assert!(write_stack(
            &host,
            &mut initial,
            INPUT[0],
            Some(item.clone())
        ));
        assert!(save(&mut host, storage, initial.clone()));
        let run = |host: &mut FakeHost, joules| {
            tick(
                host,
                level,
                Settings::default(),
                &Rolls::default(),
                pos,
                id,
                joules,
                &FurnaceRecipes::default(),
            )
            .map(|outcome| outcome.charge)
        };
        assert_eq!(run(&mut host, 9), None);
        assert_eq!(data_at(&mut host, storage), Some(initial));
        assert_eq!(run(&mut host, 10), Some(0));
        let stored = data_at(&mut host, storage).unwrap();
        let charged = stack_in(&host, &stored, INPUT[0]).unwrap();
        assert!(matches!(
            charging_bench::action(&host, &charged),
            Some(charging_bench::Action::ReturnFull)
        ));
        assert!(stack_in(&host, &stored, OUTPUT[0]).is_none());

        // The fake level's item-place backend supplies the handler reached by cargo.
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 64).unwrap();
        let inventory = host
            .level
            .block_entity(pos)
            .with_items(4)
            .items
            .as_mut()
            .unwrap();
        inventory.slots[INPUT[0]] = Some(charged.clone());
        inventory.slots[OUTPUT[0]] = Some(stone.clone());
        inventory.slots[OUTPUT[1]] = Some(stone);
        assert_eq!(run(&mut host, 10), None);
        let inventory = host.level.block_entity(pos).items.as_mut().unwrap();
        assert_eq!(inventory.slots[INPUT[0]], Some(charged.clone()));
        inventory.slots[OUTPUT[1]] = None;
        assert_eq!(run(&mut host, 10), Some(10));
        let inventory = host.level.block_entity(pos).items.as_ref().unwrap();
        assert!(inventory.slots[INPUT[0]].is_none());
        assert_eq!(inventory.slots[OUTPUT[1]], Some(charged));
    }

    #[test]
    fn breaking_a_machine_reports_only_a_finished_operation_and_consumes_its_receipt_once() {
        use crate::hand_machine::craft_tests::CraftHost;
        use mod_api::prelude::ModStateHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let pos = [4, 60, -8];
        let machine = ElectricMachine::for_item("ELECTRIC_FURNACE").unwrap();
        let id = operation_name("minecraft:overworld", pos);
        let stage = |host: &mut CraftHost, remaining| {
            let mut data = Compound::new();
            let result = host.stock("minecraft:diamond", 2);
            set_pending(
                &mut data,
                machine.id,
                encode_pending(host, &[result]).unwrap(),
                8,
            );
            data.insert(REMAINING.into(), Tag::Int(remaining));
            let form = AttachmentForm {
                encoded: None,
                policy: AttachmentPolicy {
                    copy_on_death: false,
                    sync: false,
                },
                write: AttachmentWrite::Set,
            };
            host.attachments()
                .store(Holder::Server, "slimefun", &id, Arc::new(data), form)
                .unwrap();
        };
        stage(&mut host, 1);
        player_removed_operation(&mut host, level, pos, machine.carrier);
        assert!(host.notifications.is_empty());
        stage(&mut host, 0);
        player_removed_operation(&mut host, level, pos, "minecraft:stone");
        assert!(host.notifications.is_empty());
        player_removed_operation(&mut host, level, pos, machine.carrier);
        player_removed_operation(&mut host, level, pos, machine.carrier);
        let [(topic, payload)] = host.notifications.as_slice() else {
            panic!("expected a single finished operation");
        };
        assert_eq!(topic, "slimefun:async_machine_operation_finish");
        assert_eq!(payload["machine"], machine.id);
        assert_eq!(payload["position"], serde_json::json!(pos));
        assert_eq!(payload["operation"], "crafting");
        assert_eq!(payload["total_ticks"], 8);
        assert_eq!(
            payload["results"],
            serde_json::json!([{"id":"minecraft:diamond","count":2}])
        );
        assert!(host.drops.is_empty());
    }

    #[test]
    fn geo_teardown_refunds_only_live_unfinished_debits_once_and_never_above_the_scan_cap() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let machine = ElectricMachine::for_item(geology::GEO_MINER.id()).unwrap();
        let resource = Resource::Salt;
        let first = [4, 60, 5];
        let other = [8, 60, 5];
        geo_deposits::restore(&mut host, level, first, &[(resource, 3)]).unwrap();

        let stage = |host: &mut CraftHost, pos, remaining, debit| {
            let result = resource.item().stack(host, 1).unwrap();
            let name = operation_name("minecraft:overworld", pos);
            let mut operation = Compound::new();
            set_pending(
                &mut operation,
                machine.id,
                encode_pending(host, &[result]).unwrap(),
                14,
            );
            operation.insert(REMAINING.into(), Tag::Int(remaining));
            let form = AttachmentForm {
                encoded: None,
                policy: AttachmentPolicy {
                    copy_on_death: false,
                    sync: false,
                },
                write: AttachmentWrite::Set,
            };
            (host as &mut dyn ServerHost)
                .transaction(|host, _| {
                    if debit {
                        geo_deposits::reserve_one(host, level, pos, resource)?;
                    }
                    host.attachments()
                        .store(Holder::Server, "slimefun", &name, Arc::new(operation), form)
                        .map_err(|_| ())
                })
                .unwrap();
        };
        let supply = |host: &mut CraftHost| {
            geo_deposits::supply(host, level, first, resource)
                .unwrap()
                .unwrap()
        };
        let remove =
            |host: &mut CraftHost, pos| player_removed_operation(host, level, pos, machine.carrier);

        stage(&mut host, first, 8, true);
        stage(&mut host, other, 1, true);
        assert_eq!(supply(&mut host), 1);
        host.level_loaded = false;
        remove(&mut host, first);
        host.level_loaded = true;
        assert_eq!(supply(&mut host), 1);

        // The first operation reserved against a greater total than the
        // second. Both refunds should still work in this removal order.
        remove(&mut host, first);
        remove(&mut host, first);
        assert_eq!(supply(&mut host), 2);
        remove(&mut host, other);
        remove(&mut host, other);
        assert_eq!(supply(&mut host), 3);
        assert!(host.notifications.is_empty());

        stage(&mut host, first, 3, false);
        remove(&mut host, first);
        assert_eq!(supply(&mut host), 3);
        assert!(host.notifications.is_empty());

        stage(&mut host, first, 0, true);
        remove(&mut host, first);
        remove(&mut host, first);
        assert_eq!(supply(&mut host), 2);
        let [(topic, event)] = host.notifications.as_slice() else {
            panic!("only completed extraction should publish an event");
        };
        assert_eq!(topic, "slimefun:async_machine_operation_finish");
        assert_eq!(event["operation"], "geo_mining");
    }
}

#[cfg(test)]
#[path = "factory_swap_tests.rs"]
mod swap_tests;
