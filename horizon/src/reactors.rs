// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

use mod_api::{
    ActiveEffect, BlockUpdateFlags, Compound, ExistingFullBlock, ExplosionInteraction,
    ExplosionSettings, Host, HostTransaction, ItemResource, ItemStack, LevelRef,
    SavedBlockEntityMarker, SavedBlockReadError, SavedBlockReplacement,
    SavedBlockReplacementEffect, SavedServerAttachmentGuard, ServerHost, Tag, Transaction,
};

use super::{
    ElectricMachine, Position, RecipeFamily, Storage, VIEWERS, data_at, display_item, max_stack,
    paper_progress_item, place, save, stack_in, write_stack,
};
use crate::{
    android_machine::matches_fuel,
    elemental_staves::LAVA_CRYSTAL,
    heated_pressure::{BOOSTED_URANIUM, NETHER_ICE_COOLANT_CELL, PLUTONIUM, URANIUM},
    hologram_projector::{colored_lore, plain_label},
    items::{
        CORINTHIAN_BRONZE_INGOT, ELECTRIC_MOTOR, HeadTexture, Kind, LEAD_INGOT, REINFORCED_PLATE,
        item,
    },
    network_recipes::{BLISTERING_INGOT_3, CARBONADO_EDGED_CAPACITOR, CARGO_MOTOR},
    operation_events::{FinishedOperation, reactor_exploded},
    random::Rolls,
    recipes::{CraftingRecipe, Research, Stack},
    thermal_machines::{COOLING_UNIT, REACTOR_COLLANT_CELL},
};

#[path = "cold_reactor_port.rs"]
mod cold_port;
use cold_port::LinkedPort;

#[path = "reactor_round.rs"]
mod round;
use round::Pass;
pub(crate) use round::ReactorRound;

item!(
    NUCLEAR_REACTOR,
    "player_head",
    "Nuclear Reactor",
    "dark_green",
    None,
    Some(HeadTexture {
        profile: [1557198628, 2100508903, -1727649628, 754311549],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2ZhNWRlMGJjMmJmYjVjYzJkMjNlYjcyZjk2NDAyYWRhNDc5NTI0ZGQwZGU0MDRiYzIzYjZkYWNlZTNmZmQwODAifX19",
    })
);
item!(
    NETHERSTAR_REACTOR,
    "player_head",
    "Nether Star Reactor",
    "white",
    None,
    Some(HeadTexture {
        profile: [491915222, 1953773825, -1187264006, 1582719723],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2ExMWVkMWQxYjI1YjYyNDY2NWVjZGRkYzNkM2E1ZGZmMGI5ZjM1ZTNkZTc3YTEyZjUxNmU2MGZlODUwMWNjOGQifX19",
    })
);
item!(
    NEPTUNIUM,
    "player_head",
    "Neptunium",
    "green",
    None,
    Some(HeadTexture {
        profile: [1110175385, -180669349, -2085143706, 2138597310],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzRlZGVhNmJmZDM3ZTQ5ZGU0M2YxNTRmZTZmY2E2MTdkNDEyOWU2MWI5NTc1OWEzZDQ5YTE1OTM1YTFjMmRjZjAifX19",
    })
);
item!(
    REACTOR_ACCESS_PORT,
    "cyan_terracotta",
    "Reactor Access Port",
    "dark_green",
    None,
    None
);

pub(crate) const NUCLEAR_RESEARCH: Research = Research {
    id: "nuclear_reactor",
    name: "Nuclear Power Plant",
    cost: 48,
};
pub(crate) const NETHER_RESEARCH: Research = Research {
    id: "nether_star_reactor",
    name: "Nether Star Reactor",
    cost: 60,
};
pub(crate) const ACCESS_RESEARCH: Research = Research {
    id: "reactor_access_port",
    name: "Reactor Interaction",
    cost: 18,
};
pub(crate) const RESEARCHES: &[Research] = &[NUCLEAR_RESEARCH, NETHER_RESEARCH, ACCESS_RESEARCH];

#[derive(Clone, Copy)]
pub(crate) struct Fuel {
    pub(crate) kind: Kind,
    pub(crate) ticks: u32,
    pub(crate) byproduct: Option<Kind>,
}

impl Fuel {
    const fn new(kind: Kind, seconds: u32, byproduct: Option<Kind>) -> Self {
        Self {
            kind,
            // Paper's MachineFuel converts nominal seconds to two Slimefun ticks each.
            ticks: seconds * 2,
            byproduct,
        }
    }
}

pub(crate) struct Reactor {
    pub(crate) item: Kind,
    progress_icon: Kind,
    pub(crate) title: &'static str,
    pub(crate) research: &'static Research,
    pub(crate) capacity: u32,
    pub(crate) generation: u32,
    pub(crate) coolant: Kind,
    pub(crate) fuels: &'static [Fuel],
    pub(crate) withers: bool,
}

const STAR: Kind = Kind::Vanilla("minecraft:nether_star");
static NUCLEAR: Reactor = Reactor {
    item: NUCLEAR_REACTOR,
    progress_icon: LAVA_CRYSTAL,
    title: "&2Nuclear Reactor",
    research: &NUCLEAR_RESEARCH,
    capacity: 16_384,
    generation: 250,
    coolant: REACTOR_COLLANT_CELL,
    fuels: &[
        Fuel::new(URANIUM, 1_200, Some(NEPTUNIUM)),
        Fuel::new(NEPTUNIUM, 600, Some(PLUTONIUM)),
        Fuel::new(BOOSTED_URANIUM, 1_500, None),
    ],
    withers: false,
};
static NETHER: Reactor = Reactor {
    item: NETHERSTAR_REACTOR,
    progress_icon: STAR,
    title: "&fNether Star Reactor",
    research: &NETHER_RESEARCH,
    capacity: 32_768,
    generation: 512,
    coolant: NETHER_ICE_COOLANT_CELL,
    fuels: &[Fuel::new(STAR, 1_800, None)],
    withers: true,
};

pub(crate) fn reactor(id: &str) -> Option<&'static Reactor> {
    [&NUCLEAR, &NETHER]
        .into_iter()
        .find(|reactor| reactor.item.id() == id)
}

pub(crate) fn cold_inventory(id: &str) -> bool {
    reactor(id).is_some()
}

fn storage(level: LevelRef, pos: Position, spec: &Reactor) -> Storage {
    Storage {
        level,
        pos,
        plain: false,
        fuel_generator: Some(spec.item.id()),
    }
}

fn port_storage(level: LevelRef, pos: Position) -> Storage {
    Storage {
        level,
        pos,
        plain: true,
        fuel_generator: Some(REACTOR_ACCESS_PORT.id()),
    }
}

pub(crate) fn coolant(host: &dyn Host, stack: &ItemStack) -> bool {
    // ReactorAccessPort routes cargo by SlimefunItem identity. The reactor's
    // own coolant and fuel checks below use isItemSimilar instead.
    [REACTOR_COLLANT_CELL, NETHER_ICE_COOLANT_CELL]
        .iter()
        .any(|item| item.matches(host, stack))
}

// DirtyChestMenu.pushItem grows the resident stack, retaining its metadata.
// Old Paper skull profiles can differ from the current template. Limit this
// exception to known reactor materials with the same Slimefun ID: the output
// slot can also hold arbitrary player items.
fn reactor_stackable(host: &dyn ServerHost, incoming: &ItemStack, held: &ItemStack) -> bool {
    if incoming.is_stackable_with(held) {
        return true;
    }
    let Some(id) = crate::items::item_id(incoming) else {
        // A port can supply plain Nether Stars to a restored stack with an
        // explicit copy of the material's default components.
        return crate::items::same_stack_components(host, incoming, held, &[]);
    };
    let known = [
        URANIUM,
        NEPTUNIUM,
        BOOSTED_URANIUM,
        PLUTONIUM,
        REACTOR_COLLANT_CELL,
        NETHER_ICE_COOLANT_CELL,
    ]
    .into_iter()
    .any(|kind| kind.id() == id && kind.matches(host, held));
    if !known || !crate::output_chest::paper_can_stack(host, incoming, held) {
        return false;
    }
    // Do not copy or erase other payloads (e.g. a soulbound marker) just
    // because their display text is the same.
    crate::items::same_stack_components(
        host,
        incoming,
        held,
        &["minecraft:profile", "minecraft:custom_name", "minecraft:lore"],
    )
}

// A failed decode is not an empty slot. Return an error so that a pending
// completion or paired port write can be retried without overwriting the save.
fn plan_push(
    host: &dyn ServerHost,
    data: &Compound,
    slot: usize,
    incoming: &ItemStack,
    amount: u32,
) -> Result<Option<(ItemStack, u32)>, ()> {
    let (base, count) = match stack_in(host, data, slot) {
        Some(held) if reactor_stackable(host, incoming, &held) => {
            (ItemResource::of(&held), held.count())
        }
        Some(_) => return Ok(None),
        None if data.contains_key(&super::SLOTS[slot].into()) => return Err(()),
        None => (ItemResource::of(incoming), 0),
    };
    let accepted = amount.min(max_stack(host, &base).saturating_sub(count));
    if accepted == 0 {
        return Ok(None);
    }
    Ok(Some((base.to_stack(count + accepted).ok_or(())?, accepted)))
}

const fn craft(
    kind: Kind,
    research: &'static Research,
    inputs: [Option<Kind>; 9],
) -> CraftingRecipe {
    CraftingRecipe {
        inputs,
        output: Stack { kind, count: 1 },
        research,
    }
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft(
        NUCLEAR_REACTOR,
        &NUCLEAR_RESEARCH,
        [
            Some(BLISTERING_INGOT_3),
            Some(CARBONADO_EDGED_CAPACITOR),
            Some(BLISTERING_INGOT_3),
            Some(REINFORCED_PLATE),
            Some(COOLING_UNIT),
            Some(REINFORCED_PLATE),
            Some(LEAD_INGOT),
            Some(REINFORCED_PLATE),
            Some(LEAD_INGOT),
        ],
    ),
    craft(
        NETHERSTAR_REACTOR,
        &NETHER_RESEARCH,
        [
            Some(BOOSTED_URANIUM),
            Some(CARBONADO_EDGED_CAPACITOR),
            Some(BOOSTED_URANIUM),
            Some(REINFORCED_PLATE),
            Some(STAR),
            Some(REINFORCED_PLATE),
            Some(CORINTHIAN_BRONZE_INGOT),
            Some(REINFORCED_PLATE),
            Some(CORINTHIAN_BRONZE_INGOT),
        ],
    ),
    craft(
        REACTOR_ACCESS_PORT,
        &ACCESS_RESEARCH,
        [
            None,
            Some(BLISTERING_INGOT_3),
            None,
            Some(LEAD_INGOT),
            Some(CARGO_MOTOR),
            Some(LEAD_INGOT),
            None,
            Some(ELECTRIC_MOTOR),
            None,
        ],
    ),
];

pub(super) const SLOTS: &[usize] = &[19, 28, 37, 25, 34, 43, 40];
const FUEL_SLOTS: [usize; 3] = [0, 1, 2];
const COOLANT_SLOTS: [usize; 3] = [3, 4, 5];
const OUTPUT: usize = 6;
pub(super) const OPERATION: &str = "reactor_operation";
// A water check belongs to the installation, even after the producing fuel
// has ended. This is generation-scoped runtime state, never saved inventory.
pub(super) const FINAL_WATER: &str = "reactor_final_water";
pub(super) const PORT_RESTOCK_ROUND: &str = "reactor_port_restock_round";
const COOLANT_PHASE: &str = "coolant_progress";
const FUEL_INDEX: &str = "fuel_index";
const MELTDOWN: &str = "missing_water";
const PENDING_WATER: &str = "pending_water";
const LAST_COLD_ROUND: &str = "last_cold_round";
const COOLANT_DURATION: u32 = 50;
const SURROUNDING: [[i32; 2]; 8] = [
    [0, -1],
    [1, -1],
    [1, 0],
    [1, 1],
    [0, 1],
    [-1, 1],
    [-1, 0],
    [-1, -1],
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Operation {
    fuel_index: usize,
    progress: u32,
    missing_water: bool,
    pending_water: bool,
    last_cold_round: Option<i64>,
}

impl Operation {
    fn load(data: &Compound, spec: &Reactor) -> Result<Option<Self>, ()> {
        let Some(value) = data.get(&OPERATION.into()) else {
            return Ok(None);
        };
        let Tag::Compound(value) = value else {
            return Err(());
        };
        let read = |key: &str| match value.get(&key.into()) {
            Some(Tag::Int(value)) => u32::try_from(*value).map_err(|_| ()),
            _ => Err(()),
        };
        let fuel_index = read(FUEL_INDEX)? as usize;
        let fuel = spec.fuels.get(fuel_index).ok_or(())?;
        let progress = read(COOLANT_PHASE)?;
        if progress > fuel.ticks {
            return Err(());
        }
        Ok(Some(Self {
            fuel_index,
            progress,
            missing_water: matches!(value.get(&MELTDOWN.into()), Some(Tag::Byte(1))),
            pending_water: matches!(value.get(&PENDING_WATER.into()), Some(Tag::Byte(1))),
            last_cold_round: match value.get(&LAST_COLD_ROUND.into()) {
                Some(Tag::Long(round)) => Some(*round),
                None => None,
                _ => return Err(()),
            },
        }))
    }

    fn store(self, data: &mut Compound) {
        data.remove(&PORT_RESTOCK_ROUND.into());
        if self.pending_water || self.missing_water {
            // A new saved sample inherits earlier requests. A known dry
            // result already determines the fate of this installation.
            data.remove(&FINAL_WATER.into());
        }
        let mut value = Compound::from([
            (FUEL_INDEX.into(), Tag::Int(self.fuel_index as i32)),
            (COOLANT_PHASE.into(), Tag::Int(self.progress as i32)),
            (MELTDOWN.into(), Tag::Byte(i8::from(self.missing_water))),
            (PENDING_WATER.into(), Tag::Byte(i8::from(self.pending_water))),
        ]);
        if let Some(round) = self.last_cold_round {
            value.insert(LAST_COLD_ROUND.into(), Tag::Long(round));
        }
        data.insert(OPERATION.into(), Tag::Compound(value));
    }

    // A peer regulator can extend this round's pending water checks. Never
    // advance through an unanswered sample from a previous network round.
    fn allow_peer(&mut self, pass: Pass, now: i64, spec: &Reactor, advancing: bool) {
        if self.pending_water
            && pass.shares_sample(*self, now)
            && self.progress < spec.fuels[self.fuel_index].ticks
            && advancing
        {
            self.pending_water = false;
        }
    }

    fn finish_water(&mut self, water: bool) {
        self.pending_water = false;
        self.missing_water = !water;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FinalWater {
    Clear,
    Pending(u32),
    Dry,
}

impl FinalWater {
    fn read(data: &Compound) -> Self {
        match data.get(&FINAL_WATER.into()) {
            Some(Tag::Int(progress)) => Self::Pending(*progress as u32),
            Some(Tag::Byte(1)) => Self::Dry,
            _ => Self::Clear,
        }
    }

    fn due(self, pass: Pass, operation: Option<Operation>) -> bool {
        (self == Self::Dry && matches!(pass, Pass::First))
            || operation.is_some_and(|op| op.missing_water && !pass.sampled(op))
    }
}

#[cfg(test)]
pub(crate) fn seed_nuclear_reactor(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    progress: Option<u32>,
    spare: bool,
) {
    let mut data = Compound::new();
    if let Some(progress) = progress {
        Operation {
            fuel_index: 0,
            progress,
            missing_water: false,
            pending_water: false,
            last_cold_round: None,
        }
        .store(&mut data);
    }
    if spare {
        let fuel = URANIUM.stack(host, 1).unwrap();
        assert!(write_stack(host, &mut data, 0, Some(fuel)));
    }
    assert!(save(host, storage(level, pos, &NUCLEAR), data));
}

pub(super) fn progress(data: &Compound, spec: &Reactor) -> Option<(u32, u32)> {
    let operation = Operation::load(data, spec).ok()??;
    Some((operation.progress, spec.fuels[operation.fuel_index].ticks))
}

pub(crate) fn cooling_percent(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &Reactor,
) -> Option<u32> {
    let data = data_at(host, storage(level, pos, spec))?;
    let (done, _) = progress(&data, spec)?;
    (done > 0).then_some(100 - (done % COOLANT_DURATION) * 2)
}

pub(super) fn menu_items(
    host: &dyn Host,
    data: &Compound,
    machine: ElectricMachine,
) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; 54];
    for (slots, name) in [
        (
            &[0, 1, 2, 3, 5, 6, 7, 8, 12, 13, 14, 21, 23][..],
            "minecraft:gray_stained_glass_pane",
        ),
        (
            &[9, 10, 11, 18, 20, 27, 29, 36, 38, 45, 46, 47],
            "minecraft:lime_stained_glass_pane",
        ),
        (
            &[15, 16, 17, 24, 26, 33, 35, 42, 44, 51, 52, 53],
            "minecraft:cyan_stained_glass_pane",
        ),
        (
            &[30, 31, 32, 39, 41, 48, 50],
            "minecraft:green_stained_glass_pane",
        ),
    ] {
        let pane = display_item(host, name, " ");
        for &slot in slots {
            items[slot] = pane.clone();
        }
    }
    for (index, &slot) in SLOTS.iter().enumerate() {
        items[slot] = stack_in(host, data, index);
    }
    let (fuel, coolant, fuel_lore, coolant_lore) = match machine.family {
        RecipeFamily::Reactor(spec) => (
            spec.fuels[0].kind,
            spec.coolant,
            [
                "",
                "&fThis Slot accepts radioactive Fuel such as:",
                "&2Uranium &for &aNeptunium",
            ],
            [
                "",
                "&fThis Slot accepts Coolant Cells",
                "&4Without any Coolant Cells, your Reactor",
                "&4will explode",
            ],
        ),
        _ => (
            URANIUM,
            REACTOR_COLLANT_CELL,
            [
                "",
                "&rThis Slot accepts radioactive Fuel such as:",
                "&2Uranium &ror &aNeptunium",
            ],
            [
                "",
                "&rThis Slot accepts Coolant Cells",
                "&4Without any Coolant Cells, your Reactor",
                "&4will explode",
            ],
        ),
    };
    items[1] = button_item(host, fuel, "&7Fuel Slot", &fuel_lore);
    items[7] = button_item(host, coolant, "&bCoolant Slot", &coolant_lore);
    items[22] = match machine.family {
        // Paper first sets the progress icon when the job advances.
        RecipeFamily::Reactor(spec) => progress(data, spec)
            .filter(|(done, _)| *done > 0)
            .and_then(|(done, total)| {
                paper_progress_item(host, spec.progress_icon, total.saturating_sub(done), total)
            })
            .or_else(|| display_item(host, "minecraft:black_stained_glass_pane", " ")),
        _ => button_item(
            host,
            PLUTONIUM,
            "&7Byproduct Slot",
            &[
                "",
                "&rThis Slot contains the Reactor's Byproduct",
                "&rsuch as &aNeptunium &ror &7Plutonium",
            ],
        ),
    };
    items
}

fn button_item(host: &dyn Host, kind: Kind, title: &str, lore: &[&str]) -> Option<ItemStack> {
    let mut stack = kind.stack(host, 1)?;
    stack
        .apply_components(&Compound::from([
            ("minecraft:custom_name".into(), colored_lore(title)),
            (
                "minecraft:lore".into(),
                Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
            ),
        ]))
        .ok()?;
    Some(stack)
}

pub(super) fn link(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    machine: ElectricMachine,
) -> Option<Position> {
    let is_reactor = matches!(machine.family, RecipeFamily::Reactor(_));
    let paired = [pos[0], pos[1] + if is_reactor { 3 } else { -3 }, pos[2]];
    let id = crate::network_runtime::factory_identity(host, level, paired)?;
    let linked = if is_reactor {
        id == REACTOR_ACCESS_PORT.id()
    } else {
        reactor(&id).is_some()
    };
    linked.then_some(paired)
}

#[derive(Clone, Copy)]
struct Button {
    icon: Kind,
    title: &'static str,
    lore: &'static [&'static str],
}

impl Button {
    fn stack(self, host: &dyn Host) -> Option<ItemStack> {
        button_item(host, self.icon, self.title, self.lore)
    }
}

const ELECTRICITY_FOCUS: Button = Button {
    icon: NUCLEAR_REACTOR,
    title: "&7Focus: &eElectricity",
    lore: &[
        "",
        "&6Your Reactor will focus on Power Generation",
        "&6If your Energy Network doesn't need Power",
        "&6it will not produce any either",
        "",
        "&7⇨ Click to change the Focus to &eProduction",
    ],
};
const PRODUCTION_FOCUS: Button = Button {
    icon: PLUTONIUM,
    title: "&7Focus: &eProduction",
    lore: &[
        "",
        "&6Your Reactor will focus on producing goods",
        "&6If your Energy Network doesn't need Power",
        "&6it will continue to run and simply will",
        "&6not generate any Power in the mean time",
        "",
        "&7⇨ Click to change the Focus to &ePower Generation",
    ],
};
const LINKED_WOOL: &str = "minecraft:green_wool";
const UNLINKED_WOOL: &str = "minecraft:red_wool";

fn link_button(reactor: bool, linked: bool) -> Button {
    let material = if linked { LINKED_WOOL } else { UNLINKED_WOOL };
    let title = if reactor {
        "&7Access Port"
    } else {
        "&7Reactor"
    };
    let lore: &[&str] = match (reactor, linked) {
        (true, true) => &["", "&6Detected", "", "&7> Click to view Access Port"],
        (false, true) => &["", "&6Detected", "", "&7> Click to view Reactor"],
        (true, false) => &[
            "",
            "&cNot detected",
            "",
            "&7Access Port must be",
            "&7placed 3 blocks above",
            "&7a reactor!",
        ],
        (false, false) => &[
            "",
            "&cNot detected",
            "",
            "&7Reactor must be",
            "&7placed 3 blocks below",
            "&7the access port!",
        ],
    };
    Button {
        icon: Kind::Vanilla(material),
        title,
        lore,
    }
}

/// Paper adds these buttons to each instance after the preset is built, so
/// BlockMenu.save includes them among the inventory slots. Their state is derived
/// from the block metadata and adjacent reactor, and we recreate both buttons.
pub(super) fn paper_control(
    host: &dyn Host,
    machine: ElectricMachine,
    slot: u32,
    stack: &ItemStack,
) -> bool {
    if stack.count() != 1 || stack.damage_component().is_some() {
        return false;
    }
    let reactor = matches!(machine.family, RecipeFamily::Reactor(_));
    if slot == 4 && reactor {
        return [ELECTRICITY_FOCUS, PRODUCTION_FOCUS]
            .into_iter()
            .any(|button| {
                button.icon.matches(host, stack)
                    && paper_focus_head(stack, button.icon)
                    && paper_button(stack, button)
            });
    }
    if slot != 49
        || !stack
            .components()
            .is_some_and(|parts| parts.as_nbt().len() == 2)
    {
        return false;
    }
    let linked = match stack.item().id(host).as_str() {
        LINKED_WOOL => true,
        UNLINKED_WOOL => false,
        _ => return false,
    };
    paper_button(stack, link_button(reactor, linked))
}

// Unlike the wool link, the focus button is a Slimefun item. A matching ID
// alone does not make an item with other plugin data safe to discard.
fn paper_focus_head(stack: &ItemStack, icon: Kind) -> bool {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let Kind::Slimefun(item) = icon else {
        return false;
    };
    let Some(texture) = &item.texture else {
        return false;
    };
    let Some(parts) = stack.components().map(|patch| patch.as_nbt()) else {
        return false;
    };
    if parts.len() != 4
        || parts.get(&"minecraft:custom_data".into())
            != Some(&crate::items::paper_item_data(item.id))
    {
        return false;
    }
    let Some(Tag::Compound(profile)) = parts.get(&"minecraft:profile".into()) else {
        return false;
    };
    let mut profile = profile.clone();
    if profile
        .remove(&"name".into())
        .is_some_and(|name| name != Tag::String("".into()))
    {
        return false;
    }
    let Tag::Compound(mut expected) = texture.component() else {
        return false;
    };
    if profile == expected {
        return true;
    }
    // SlimefunItemStack.getTexture uses http. CustomHeads.getProfile derives
    // the UUID from that URL before Bukkit serializes the texture property.
    let paper_id = match item.id {
        "NUCLEAR_REACTOR" => [70629444, -1604831595, -1830835139, -1366304078],
        "PLUTONIUM" => [-1670581992, -10995982, -1902406724, -1288286764],
        _ => return false,
    };
    expected.insert("id".into(), Tag::IntArray(paper_id.into()));
    if profile == expected {
        return true;
    }
    let Some(json) = STANDARD
        .decode(texture.value)
        .ok()
        .and_then(|v| String::from_utf8(v).ok())
    else {
        return false;
    };
    let value = STANDARD.encode(json.replace("https://", "http://"));
    expected.insert(
        "properties".into(),
        Tag::List(vec![Tag::compound([
            ("name", Tag::String("textures".into())),
            ("value", Tag::String(value.as_str().into())),
        ])]),
    );
    profile == expected
}

fn paper_button(stack: &ItemStack, button: Button) -> bool {
    let Some(parts) = stack.components().map(|components| components.as_nbt()) else {
        return false;
    };
    let Some(Tag::List(lore)) = parts.get(&"minecraft:lore".into()) else {
        return false;
    };
    let same_text = |tag: &Tag, expected: &str| {
        crate::network_runtime::paper_control_text(tag)
            .is_some_and(|text| crate::guide::strip_colors(&text) == plain_label(expected))
    };
    parts
        .get(&"minecraft:custom_name".into())
        .is_some_and(|name| same_text(name, button.title))
        && lore.len() == button.lore.len()
        && lore.iter().zip(button.lore).all(|(line, expected)| {
            same_text(crate::network_runtime::unwrap_list_item(line), expected)
        })
}

pub(super) fn decorate_controls(
    host: &dyn Host,
    items: &mut [Option<ItemStack>],
    machine: ElectricMachine,
    production: bool,
    linked: bool,
) {
    let reactor = matches!(machine.family, RecipeFamily::Reactor(_));
    if reactor {
        let focus = if production {
            PRODUCTION_FOCUS
        } else {
            ELECTRICITY_FOCUS
        };
        items[4] = focus.stack(host);
    }
    items[49] = link_button(reactor, linked).stack(host);
}

#[derive(Default)]
pub(crate) struct Poll {
    // An unreadable output must not let a known dry core supply this network.
    hold_charge: bool,
    pub(crate) energy: u32,
    pub(crate) melt: bool,
    pub(crate) deferred: Option<Deferred>,
    pub(crate) finished: Option<FinishedOperation>,
}

fn apply_effects(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &'static Reactor,
    poll: Poll,
) {
    if let Some(finished) = poll.finished {
        finished.publish(host, level, pos, spec.item.id());
    }
    if let Some(effect) = poll.deferred {
        if let Some(dimension) = level.dimension().id(host) {
            let mut pending = DEFERRED.lock().unwrap();
            let queue = pending.entry(dimension).or_default();
            queue_effect(host, level, pos, queue, effect);
        }
    }
}

fn queue_effect(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    queue: &mut DeferredQueue,
    mut effect: Deferred,
) {
    effect.schedule();
    if let Some(previous) = queue.effects.get_mut(&pos) {
        if previous.world == effect.world
            && previous.generation == effect.generation
            && previous.reactor.item == effect.reactor.item
        {
            // Pulses from a full buffer, a completed fuel or a peer after
            // willExplode must keep their own place in the global order.
            if matches!(effect.action, DeferredAction::WitherOnly)
                || matches!(previous.action, DeferredAction::Melt)
            {
                if effect.jobs[0].guarded {
                    effect.jobs[0].guarded = false;
                    effect.jobs[0].pulse = effect.wither;
                }
                previous.jobs.append(&mut effect.jobs);
                queue.order.push(pos);
                return;
            }
            // A previous fuel's last water sample can still be busy when
            // the next fuel ignites. Preserve the coordinate and any dry
            // decision that is waiting for its inventory write.
            previous.jobs.append(&mut effect.jobs);
            effect.jobs = std::mem::take(&mut previous.jobs);
            if previous.water_result == Some(false) {
                effect.water_result = Some(false);
            }
        } else {
            if previous.world == effect.world && previous.saved_melt.is_some() {
                let _ = level.cancel_owned_saved_full_block(host, pos);
            }
            queue.remove(pos);
        }
    }
    queue.order.push(pos);
    queue.effects.insert(pos, effect);
}

fn owns_pending_melt(
    host: &dyn Host,
    level: LevelRef,
    pos: Position,
    world: u128,
    id: &str,
    generation: i64,
) -> bool {
    if DEFERRED.lock().unwrap().is_empty() {
        return false;
    }
    let Some(dimension) = level.dimension().id(host) else {
        return false;
    };
    DEFERRED
        .lock()
        .unwrap()
        .get(&dimension)
        .and_then(|queue| queue.effects.get(&pos))
        .is_some_and(|effect| {
            effect.world == world
                && effect.reactor.item.id() == id
                && effect.generation == generation
                && matches!(effect.action, DeferredAction::Melt)
        })
}

fn apply_wither(host: &mut dyn ServerHost, level: LevelRef, pos: Position) {
    let Some(effect) = host.effect_key("minecraft:wither") else {
        return;
    };
    // Paper's three-argument PotionEffect constructor marks this effect ambient.
    let wither = ActiveEffect::new(effect, 60, 1, true, true, true);
    let min = pos.map(|coordinate| f64::from(coordinate) - 5.0);
    let max = pos.map(|coordinate| f64::from(coordinate) + 5.0);
    for entity in level.entities_in(host, min, max).unwrap_or_default() {
        if let Some(living) = host.living(entity) {
            living.add_effect(host, &wither);
        }
    }
}

fn publish_melt(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &Reactor,
    finished_fuel: Option<usize>,
) {
    if let Some(fuel) = finished_fuel {
        fuel_finished(host, spec, fuel).publish(host, level, pos, spec.item.id());
    }
    reactor_exploded(host, level, pos, spec.item.id());
}

fn apply_melt(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &Reactor,
    finished_fuel: Option<usize>,
) -> bool {
    if let Some(lava) = host.block_state_id("minecraft:lava")
        && matches!(
            level.set_block(
                host,
                pos,
                lava,
                BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS
            ),
            Ok(true)
        )
    {
        VIEWERS.close_at(host, level, pos);
        publish_melt(host, level, pos, spec, finished_fuel);
        let _ = level.explode(
            host,
            None,
            pos.map(f64::from),
            0.0,
            false,
            ExplosionInteraction::Block,
            ExplosionSettings::default(),
        );
        return true;
    }
    false
}

// A loaded position and a briefly materialized saved column both use the
// post-commit read. Neither a missing column nor a failed read means dry.
fn water_sample(read: Result<ExistingFullBlock, SavedBlockReadError>) -> Option<bool> {
    match read {
        Ok(ExistingFullBlock::Present(block)) => Some(block == "minecraft:water"),
        _ => None,
    }
}

fn select_water(
    host: &dyn Host,
    level: LevelRef,
    pos: Position,
    rolls: &Rolls,
) -> Option<Position> {
    let [x, z] = SURROUNDING[rolls.next(host, level, 8)? as usize];
    Some([pos[0] + x, pos[1], pos[2] + z])
}

fn next_fuel(
    host: &dyn ServerHost,
    data: &Compound,
    spec: &Reactor,
) -> Option<(usize, usize, ItemStack)> {
    spec.fuels.iter().enumerate().find_map(|(index, fuel)| {
        (0..OUTPUT).find_map(|slot| {
            let stack = stack_in(host, data, slot)?;
            matches_fuel(host, fuel.kind, &stack).then_some((index, slot, stack))
        })
    })
}

// Reactor.findFuel checks all six inputs, while the access port only supplies
// the three fuel slots. Later rounds read coolant or output independently.
// An unavailable item must not be treated as missing coolant or a free slot.
fn required_slots(
    operation: Option<Operation>,
    spec: &Reactor,
    linked: bool,
    advancing: bool,
) -> (&'static [usize], &'static [usize]) {
    let Some(operation) = operation else {
        return (&[0, 1, 2, 3, 4, 5], &FUEL_SLOTS);
    };
    let fuel = spec.fuels[operation.fuel_index];
    if operation.progress == fuel.ticks {
        if linked || fuel.byproduct.is_some() {
            return (&[OUTPUT], &[OUTPUT]);
        }
    } else if !operation.pending_water
        && advancing
        && (operation.progress + 1).is_multiple_of(COOLANT_DURATION)
    {
        return (&COOLANT_SLOTS, &COOLANT_SLOTS);
    }
    (&[], &[])
}

fn readable(host: &dyn Host, data: &Compound, slots: &[usize]) -> bool {
    slots
        .iter()
        .all(|&slot| super::checked_slot(host, data, super::SLOTS[slot]).is_ok())
}

#[derive(Clone, Copy)]
enum DeferredAction {
    Water { progress: u32 },
    Melt,
    WitherOnly,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sample {
    Draw,
    Read(Position),
    Done,
}

// Each committed call to getGeneratedOutput has its own extraTick and
// optional checkForWaterBlocks. A pending read retries neither the pulse
// nor the draw. The installation still has just one final decision.
struct Job {
    scheduled_at: i64,
    live: bool,
    pulse: bool,
    guarded: bool,
    sample: Sample,
}

pub(crate) struct Deferred {
    world: u128,
    generation: i64,
    reactor: &'static Reactor,
    scheduled_at: i64,
    wither: bool,
    live_sample: bool,
    advanced: bool,
    action: DeferredAction,
    jobs: VecDeque<Job>,
    water_result: Option<bool>,
    saved_melt: Option<SavedMelt>,
    finished_fuel: Option<usize>,
}

impl Deferred {
    fn schedule(&mut self) {
        let sample = if std::mem::take(&mut self.advanced) && self.water_result.is_none() {
            Sample::Draw
        } else {
            Sample::Done
        };
        // Ordinary jobs own their pulse. Only a guarded melt shares
        // responsibility for it with a pending saved-block replacement.
        let guarded = matches!(self.action, DeferredAction::Melt);
        let pulse = !guarded && std::mem::take(&mut self.wither);
        self.jobs.push_back(Job {
            scheduled_at: self.scheduled_at,
            live: self.live_sample,
            pulse,
            guarded,
            sample,
        });
    }

    fn new(world: u128, generation: i64, reactor: &'static Reactor, scheduled_at: i64) -> Self {
        Self {
            world,
            generation,
            reactor,
            scheduled_at,
            wither: reactor.withers,
            live_sample: false,
            advanced: false,
            action: DeferredAction::WitherOnly,
            jobs: VecDeque::new(),
            water_result: None,
            saved_melt: None,
            finished_fuel: None,
        }
    }
}

struct SavedMelt {
    marker: SavedBlockEntityMarker,
    effect: SavedBlockReplacementEffect,
}

fn needs_saved_melt(pos: Position, mut is_loaded: impl FnMut(Position) -> bool) -> bool {
    let [x, y, z] = pos;
    let column = (x >> 4, z >> 4);
    !is_loaded(pos)
        || [[x - 1, y, z], [x + 1, y, z], [x, y, z - 1], [x, y, z + 1]]
            .into_iter()
            .any(|at| (at[0] >> 4, at[2] >> 4) != column && !is_loaded(at))
}

fn prepare_saved_melt(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    effect: &mut Deferred,
) {
    if !matches!(effect.action, DeferredAction::Melt)
        || effect.saved_melt.is_some()
        || effect.jobs.len() > 1
        || !needs_saved_melt(pos, |at| level.is_loaded(host, at))
    {
        return;
    }
    let Some(endpoint) = crate::network_runtime::reactor_replacement_endpoint(
        host,
        level,
        pos,
        effect.reactor.item.id(),
        effect.generation,
    ) else {
        return;
    };
    let marker = SavedBlockEntityMarker {
        carrier: endpoint.carrier,
        marker: endpoint.marker,
        expected: endpoint.expected,
    };
    let Some(attachment) = crate::network_runtime::reactor_account_attachment(host, level, pos)
    else {
        return;
    };
    let server_guard = SavedServerAttachmentGuard {
        attachment,
        expected_fields: Compound::from([
            ("id".into(), Tag::String(effect.reactor.item.id().into())),
            ("generation".into(), Tag::Long(effect.generation)),
        ]),
        absent_fields: vec!["retired".into()],
    };
    let action = if effect.wither {
        let Some(wither) = host.effect_key("minecraft:wither") else {
            return;
        };
        SavedBlockReplacementEffect::AmbientLivingEffectThenZeroRadiusExplosion {
            server_guard,
            effect: wither,
            duration: 60,
            amplifier: 1,
            half_extent: 5,
        }
    } else {
        SavedBlockReplacementEffect::GuardedZeroRadiusExplosion { server_guard }
    };
    let request = SavedMelt { marker, effect: action };
    // Queue after energy commits. The next level barrier verifies the original
    // installation after ChunkLoad callbacks and performs the ordered effects.
    let _ = request_saved_melt(host, level, pos, &request);
    effect.saved_melt = Some(request);
}

fn request_saved_melt(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    request: &SavedMelt,
) -> Result<SavedBlockReplacement, SavedBlockReadError> {
    let lava = host
        .block_state_id("minecraft:lava")
        .ok_or(SavedBlockReadError::InvalidBlockState)?;
    level.replace_owned_saved_full_block_with_effect(
        host,
        pos,
        &request.marker,
        lava,
        request.effect.clone(),
    )
}

#[derive(Default)]
struct DeferredQueue {
    effects: BTreeMap<Position, Deferred>,
    // Shared cores can be visited A, B, A. Use the poll order for draws,
    // while committing just one water decision per installation.
    order: Vec<Position>,
}

impl DeferredQueue {
    fn remove(&mut self, pos: Position) {
        self.order.retain(|at| *at != pos);
        self.effects.remove(&pos);
    }
}

static DEFERRED: Mutex<BTreeMap<String, DeferredQueue>> = Mutex::new(BTreeMap::new());

#[cfg(test)]
pub(crate) fn assert_pending(pos: Position, melted: bool, samples: usize) {
    let mut pending = DEFERRED.lock().unwrap();
    let mut level = pending.remove("minecraft:overworld").unwrap().effects;
    assert_eq!(level.len(), 1);
    let effect = level.remove(&pos).unwrap();
    assert_eq!(matches!(effect.action, DeferredAction::Melt), melted);
    assert_eq!(
        effect
            .jobs
            .iter()
            .filter(|job| job.sample == Sample::Draw)
            .count(),
        samples
    );
}

pub(crate) fn clear_deferred() {
    DEFERRED.lock().unwrap().clear();
}

pub(crate) fn tick_deferred(host: &mut dyn ServerHost, level: LevelRef, rolls: &Rolls) {
    if DEFERRED.lock().unwrap().is_empty() {
        return;
    }
    let (Some(dimension), Some(now), Some(world)) = (
        level.dimension().id(host), level.game_time(host), level.world_uuid(host),
    ) else {
        return;
    };
    let Some(mut pending) = DEFERRED.lock().unwrap().remove(&dimension) else {
        return;
    };
    run_pending(
        host,
        level,
        now,
        world,
        rolls,
        &mut pending,
        apply_wither,
        read_water_block,
    );
    if !pending.effects.is_empty() {
        DEFERRED.lock().unwrap().insert(dimension, pending);
    }
}

fn run_pending(
    host: &mut dyn ServerHost,
    level: LevelRef,
    now: i64,
    world: u128,
    rolls: &Rolls,
    pending: &mut DeferredQueue,
    mut wither: impl FnMut(&mut dyn ServerHost, LevelRef, Position),
    mut read: impl FnMut(
        &mut dyn ServerHost,
        LevelRef,
        Position,
    ) -> Result<ExistingFullBlock, SavedBlockReadError>,
) {
    pending.order.retain(|&pos| {
        let Some(effect) = pending.effects.get_mut(&pos) else {
            return false;
        };
        if effect.world == world {
            match run_job(host, level, pos, now, rolls, effect, &mut wither, &mut read) {
                JobResult::Retry => return true,
                JobResult::Finished => return false,
                JobResult::Retire => {}
            }
        }
        pending.effects.remove(&pos);
        false
    });
    // A later dry sample can settle the core while its first read was busy.
    pending
        .order
        .retain(|pos| pending.effects.contains_key(pos));
}

enum JobResult {
    Retry,
    Finished,
    Retire,
}

impl Sample {
    fn advance(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        rolls: &Rolls,
        decided: bool,
        read: &mut impl FnMut(
            &mut dyn ServerHost,
            LevelRef,
            Position,
        ) -> Result<ExistingFullBlock, SavedBlockReadError>,
    ) -> Option<bool> {
        if *self == Self::Draw {
            *self = Self::Read(select_water(host, level, pos, rolls)?);
        }
        let wet = match *self {
            Self::Read(at) if !decided => water_sample(read(host, level, at))?,
            _ => true,
        };
        *self = Self::Done;
        Some(wet)
    }
}

#[cfg(test)]
fn retry_deferred(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    now: i64,
    rolls: &Rolls,
    effect: &mut Deferred,
    mut wither: impl FnMut(&mut dyn ServerHost, LevelRef, Position),
    mut read: impl FnMut(
        &mut dyn ServerHost,
        LevelRef,
        Position,
    ) -> Result<ExistingFullBlock, SavedBlockReadError>,
) -> bool {
    if effect.jobs.is_empty() {
        effect.schedule();
    }
    for _ in 0..effect.jobs.len() {
        if matches!(
            run_job(host, level, pos, now, rolls, effect, &mut wither, &mut read),
            JobResult::Retire
        ) {
            return false;
        }
    }
    true
}

fn run_job(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    now: i64,
    rolls: &Rolls,
    effect: &mut Deferred,
    wither: &mut impl FnMut(&mut dyn ServerHost, LevelRef, Position),
    read: &mut impl FnMut(
        &mut dyn ServerHost,
        LevelRef,
        Position,
    ) -> Result<ExistingFullBlock, SavedBlockReadError>,
) -> JobResult {
    // The global queue contains one position per outstanding job. Pushing
    // the unfinished ones to the back preserves both orders across retries.
    let mut job = effect.jobs.pop_front().expect("queued reactor job");
    let result = advance_job(host, level, pos, now, rolls, effect, &mut job, wither, read);
    if matches!(result, JobResult::Retry) {
        effect.jobs.push_back(job);
    }
    result
}

fn advance_job(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    now: i64,
    rolls: &Rolls,
    effect: &mut Deferred,
    job: &mut Job,
    wither: &mut impl FnMut(&mut dyn ServerHost, LevelRef, Position),
    read: &mut impl FnMut(
        &mut dyn ServerHost,
        LevelRef,
        Position,
    ) -> Result<ExistingFullBlock, SavedBlockReadError>,
) -> JobResult {
    use JobResult::*;
    if now <= job.scheduled_at || !level.in_place(host) {
        return Retry;
    }
    let spec = effect.reactor;
    let id = spec.item.id();
    if let Some(request) = &effect.saved_melt {
        // The host can retire the account before we observe the receipt.
        // It also owns the guarded Wither pulse. Only the original poll's
        // random draw remains, with no terrain read for a doomed core.
        let observed = request_saved_melt(host, level, pos, request);
        // A different region cannot collect this receipt. Polling is safe
        // after account retirement and also confirms access to the column.
        if matches!(observed, Err(SavedBlockReadError::Unavailable)) {
            return Retry;
        }
        if job
            .sample
            .advance(host, level, pos, rolls, true, read)
            .is_none()
        {
            return Retry;
        }
        let applied = matches!(&observed, Ok(SavedBlockReplacement::Applied));
        let retain = complete_saved_melt(host, level, pos, effect, observed);
        if applied {
            effect.saved_melt = None;
            publish_melt(host, level, pos, spec, effect.finished_fuel.take());
        }
        return if retain { Retry } else { Retire };
    }
    let unverified = |host: &mut dyn ServerHost| {
        if crate::network_runtime::reactor_superseded(host, level, pos, id, effect.generation) {
            Retire
        } else {
            Retry
        }
    };
    let Some((generation, _)) = crate::network_runtime::reactor_authority(host, level, pos, id)
    else {
        return unverified(host);
    };
    if generation != effect.generation {
        return Retire;
    }
    // Other regions see the shared account, but must not spend this pulse
    // or choose a live neighbour before the owning region gets its turn.
    if (job.pulse || job.live || effect.wither)
        && !level.is_loaded(host, pos)
        && matches!(
            crate::network_runtime::saved_reactor_endpoint(host, level, pos, id, generation),
            Err(SavedBlockReadError::Busy
                | SavedBlockReadError::Resident
                | SavedBlockReadError::Unavailable
                | SavedBlockReadError::ReadFailed)
        )
    {
        return Retry;
    }
    // A guarded pulse belongs to the replacement until it is observed.
    // If another regulator lit a spare fuel and the column became resident
    // in the meantime, the last job also owns that unspent pulse.
    let mut pulse = |host: &mut dyn ServerHost| {
        wither(host, level, pos);
        // Recheck even between two pulses. A callback may replace the core.
        crate::network_runtime::reactor_authority(host, level, pos, id)
            .is_some_and(|(current, _)| current == generation)
    };
    if effect.wither
        && (job.guarded || effect.jobs.is_empty())
        && !needs_saved_melt(pos, |at| level.is_loaded(host, at))
    {
        effect.wither = false;
        if !pulse(host) {
            return unverified(host);
        }
    }
    if !job.guarded && std::mem::take(&mut job.pulse) && !pulse(host) {
        return unverified(host);
    }
    let melting = matches!(effect.action, DeferredAction::Melt);
    match job.sample.advance(
        host,
        level,
        pos,
        rolls,
        melting || effect.water_result == Some(false),
        read,
    ) {
        None => return Retry,
        Some(false) => effect.water_result = Some(false),
        Some(true) => {}
    }
    // A dry result can cancel outstanding reads, never a new draw or a
    // later pulse. Save a single decision for all polls of the same core.
    if !effect.jobs.is_empty()
        && (!(melting || effect.water_result == Some(false))
            || effect
                .jobs
                .iter()
                .any(|other| other.pulse || other.guarded || other.sample == Sample::Draw))
    {
        return Finished;
    }
    if matches!(effect.action, DeferredAction::WitherOnly) {
        return Retire;
    }
    let storage = storage(level, pos, spec);
    let Some(mut data) = data_at(host, storage) else {
        return Retry;
    };
    let Ok(operation) = Operation::load(&data, spec) else {
        return Retire;
    };
    let residual = FinalWater::read(&data);
    match effect.action {
        DeferredAction::Water { progress } => {
            let ended = residual == FinalWater::Pending(progress);
            if !ended && !operation.is_some_and(|op| op.pending_water && op.progress == progress) {
                return Retire;
            }
            let water = *effect.water_result.get_or_insert(true);
            if ended {
                data.remove(&FINAL_WATER.into());
                if !water {
                    data.insert(FINAL_WATER.into(), Tag::Byte(1));
                }
            } else if let Some(mut op) = operation {
                op.finish_water(water);
                op.store(&mut data);
            }
            if save(host, storage, data) {
                Retire
            } else {
                Retry
            }
        }
        DeferredAction::Melt => {
            if residual != FinalWater::Dry && !operation.is_some_and(|op| op.missing_water) {
                return Retire;
            }
            if needs_saved_melt(pos, |at| level.is_loaded(host, at)) {
                prepare_saved_melt(host, level, pos, effect);
                return Retry;
            }
            if !crate::network_runtime::reactor_authority(host, level, pos, id)
                .is_some_and(|(current, _)| current == generation)
            {
                return unverified(host);
            }
            if apply_melt(host, level, pos, spec, effect.finished_fuel) {
                Retire
            } else {
                Retry
            }
        }
        DeferredAction::WitherOnly => Retire,
    }
}

fn retry_changed_melt(
    effect: &mut Deferred,
    receipt: SavedBlockReplacement,
    installed: Result<bool, SavedBlockReadError>,
) -> bool {
    if receipt == SavedBlockReplacement::PreEffectOnly {
        effect.wither = false;
    }
    effect.saved_melt = None;
    // A checkpoint can change the raw marker. An unreadable column is
    // inconclusive. Keep the committed melt until the next tick rechecks
    // its generation, dry flag and exact marker before replacement.
    matches!(
        installed,
        Ok(true)
            | Err(SavedBlockReadError::Busy
                | SavedBlockReadError::Unavailable
                | SavedBlockReadError::Resident
                | SavedBlockReadError::ReadFailed)
    )
}

fn complete_saved_melt(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    effect: &mut Deferred,
    observed: Result<SavedBlockReplacement, SavedBlockReadError>,
) -> bool {
    match observed {
        Ok(SavedBlockReplacement::Applied) => {
            effect.wither = false;
            VIEWERS.close_at(host, level, pos);
            false
        }
        Ok(SavedBlockReplacement::Refused) if level.is_loaded(host, pos) => {
            // The next ordinary tick can recheck the live account and water flag.
            effect.saved_melt = None;
            true
        }
        Ok(result @ (SavedBlockReplacement::Changed | SavedBlockReplacement::PreEffectOnly)) => {
            let id = effect.reactor.item.id();
            let installed = if crate::network_runtime::reactor_superseded(
                host,
                level,
                pos,
                id,
                effect.generation,
            ) {
                Ok(false)
            } else if level.is_loaded(host, pos) {
                crate::network_runtime::reactor_authority(host, level, pos, id)
                    .map(|(generation, _)| generation == effect.generation)
                    .ok_or(SavedBlockReadError::ReadFailed)
            } else {
                crate::network_runtime::saved_reactor_endpoint(
                    host,
                    level,
                    pos,
                    id,
                    effect.generation,
                )
                .map(|endpoint| endpoint.is_some())
            };
            retry_changed_melt(effect, result, installed)
        }
        Err(
            SavedBlockReadError::Stale
            | SavedBlockReadError::InvalidPosition
            | SavedBlockReadError::ForeignAttachment
            | SavedBlockReadError::InvalidBlockState,
        ) => false,
        _ => {
            // The host owns the pulse while the exact request is queued.
            let id = effect.reactor.item.id();
            if crate::network_runtime::reactor_superseded(host, level, pos, id, effect.generation) {
                // The caller owns at most one pending replacement at this position.
                let _ = level.cancel_owned_saved_full_block(host, pos);
                return false;
            }
            true
        }
    }
}

fn read_water_block(
    host: &mut dyn ServerHost,
    level: LevelRef,
    at: Position,
) -> Result<ExistingFullBlock, SavedBlockReadError> {
    level.materialize_saved_full_block(host, at)
}

/// A cold reactor runs against verified saved installations. Any port moves use
/// the regular policy hooks and stay in the same transaction as its own menu.
fn poll_cold(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &'static Reactor,
    charge: u32,
    world: u128,
    now: i64,
    pass: &mut Pass,
    port: Option<mod_api::InventoryTransferEndpoint>,
) -> Result<Option<Poll>, ()> {
    let Some(port) = port else {
        return poll_saved(host, level, pos, spec, charge, world, now, None, pass);
    };
    let mut allow = |host: &dyn Host,
                     source: &mod_api::InventoryTransferEndpoint,
                     destination: &mod_api::InventoryTransferEndpoint,
                     stack: &ItemStack| {
        level.allow_verified_inventory_transfer(host, source, destination, stack)
    };
    let Some(mut linked) =
        LinkedPort::open(host, storage(level, pos, spec), port, &mut allow)
    else {
        return Ok(None);
    };
    // A retry or stale menu rolls back just this reactor and its port. The
    // regulator can still use the verified reactor's existing buffer charge.
    let original = *pass;
    Ok(host
        .transaction(|host, _| {
            poll_saved(
                host,
                level,
                pos,
                spec,
                charge,
                world,
                now,
                Some(&mut linked),
                pass,
            )
        })
        .unwrap_or_else(|_| {
            *pass = original;
            // A busy port is retryable. A confirmed dry reactor must not
            // contribute its buffer while the last transfer is retrying.
            let data = data_at(host, storage(level, pos, spec))?;
            let op = pass.operation(&data, spec).ok()?;
            (!FinalWater::read(&data).due(*pass, op)).then(Poll::default)
        }))
}

#[cfg(test)]
fn advance_cold(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &'static Reactor,
    charge: u32,
    world: u128,
    now: i64,
    linked: Option<&mut LinkedPort<'_>>,
) -> Result<Option<Poll>, ()> {
    poll_saved(
        host,
        level,
        pos,
        spec,
        charge,
        world,
        now,
        linked,
        &mut Pass::First,
    )
}

fn poll_saved(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    spec: &'static Reactor,
    charge: u32,
    world: u128,
    now: i64,
    mut linked: Option<&mut LinkedPort<'_>>,
    pass: &mut Pass,
) -> Result<Option<Poll>, ()> {
    let Some((generation, production_mode)) =
        crate::network_runtime::reactor_authority(host, level, pos, spec.item.id())
    else {
        return Ok(None);
    };
    let storage = storage(level, pos, spec);
    let mut data = data_at(host, storage).ok_or(())?;
    let mut result = Poll::default();
    let mut operation = pass.operation(&data, spec)?;
    let residual = FinalWater::read(&data);
    if matches!(residual, FinalWater::Pending(_)) && matches!(pass, Pass::First) {
        return Ok(Some(result));
    }
    let dry = residual.due(*pass, operation);
    let can_generate = spec.capacity.saturating_sub(charge) >= spec.generation;
    if let Some(op) = &mut operation {
        op.allow_peer(*pass, now, spec, can_generate || production_mode);
    }
    let (core_slots, port_slots) = required_slots(
        operation,
        spec,
        linked.is_some(),
        can_generate || production_mode,
    );
    if !readable(host, &data, core_slots)
        || linked
            .as_ref()
            .is_some_and(|port| !port.readable(host, port_slots))
    {
        result.hold_charge = dry;
        return Ok(Some(result));
    }
    let Some(mut operation) = operation else {
        if matches!(data.get(&PORT_RESTOCK_ROUND.into()), Some(Tag::Long(last))
            if now < *last || now == *last && matches!(pass, Pass::First))
        {
            return Ok(Some(result));
        }
        // Find the fuel before restocking, as Paper does. A stack from the
        // port alone must wait until the next round to start burning.
        let fuel = next_fuel(host, &data, spec);
        let restocked = match linked.as_mut() {
            Some(port) => port.restock_fuel(host, &mut data, spec)?,
            None => false,
        };
        if let Some((fuel_index, slot, original)) = fuel {
            let resource = ItemResource::of(&original);
            let current = stack_in(host, &data, slot)
                .filter(|stack| resource.matches(stack))
                .ok_or(())?;
            write_stack(host, &mut data, slot, current.shrink(1))
                .then_some(())
                .ok_or(())?;
            pass.store(
                &mut data,
                Operation {
                    fuel_index,
                    progress: 0,
                    missing_water: false,
                    pending_water: false,
                    last_cold_round: Some(now),
                },
            );
            save_cold(host, storage, data, linked.as_deref())?;
        } else if restocked {
            pass.restocked();
            data.insert(PORT_RESTOCK_ROUND.into(), Tag::Long(now));
            save_cold(host, storage, data, linked.as_deref())?;
        }
        if dry {
            // A prior fuel already finished and published its result. Paper
            // still checks for spare fuel before calling willExplode.
            let mut effect = Deferred::new(world, generation, spec, now);
            effect.wither = false;
            return Ok(Some(queued_melt(result, effect, None)));
        }
        return Ok(Some(result));
    };
    let mut deferred = Deferred::new(world, generation, spec, now);
    if operation
        .last_cold_round
        .is_some_and(|last| now < last || now == last && matches!(pass, Pass::First))
    {
        return Ok(Some(result));
    }
    let fuel = spec.fuels[operation.fuel_index];
    if operation.progress == fuel.ticks {
        if let Some(product) = fuel.byproduct {
            let product = product.stack(host, 1).ok_or(())?;
            if let Some((next, _)) = plan_push(host, &data, OUTPUT, &product, 1)? {
                write_stack(host, &mut data, OUTPUT, Some(next))
                    .then_some(())
                    .ok_or(())?;
            }
        }
        if let Some(port) = linked.as_mut() {
            port.forward_output(host, &mut data)?;
        }
        pass.end(&mut data, operation);
        save_cold(host, storage, data, linked.as_deref())?;
        result.finished = Some(fuel_finished(host, spec, operation.fuel_index));
        if dry {
            return Ok(Some(queued_melt(result, deferred, None)));
        }
        result.deferred = spec.withers.then_some(deferred);
        return Ok(Some(result));
    }
    if operation.pending_water {
        if pass.shares_sample(operation, now) && spec.withers {
            // extraTick precedes the capacity check even on a full generator.
            result.deferred = Some(deferred);
        }
        return Ok(Some(result));
    }
    if !can_generate && !production_mode {
        if dry {
            return Ok(Some(queued_melt(result, deferred, None)));
        }
        if spec.withers {
            operation.last_cold_round = Some(now);
            pass.store(&mut data, operation);
            save(host, storage, data).then_some(()).ok_or(())?;
            result.deferred = Some(deferred);
        }
        return Ok(Some(result));
    }

    operation.progress += 1;
    deferred.advanced = true;
    operation.last_cold_round = Some(now);
    if operation.progress % COOLANT_DURATION == 0 {
        if let Some(port) = linked.as_mut() {
            port.restock_coolant(host, &mut data, spec.coolant)?;
        }
        let coolant = COOLANT_SLOTS.into_iter().find_map(|slot| {
            stack_in(host, &data, slot)
                .filter(|stack| matches_fuel(host, spec.coolant, stack))
                .map(|stack| (slot, stack))
        });
        let Some((slot, stack)) = coolant else {
            operation.missing_water = true;
            pass.store(&mut data, operation);
            save_cold(host, storage, data, linked.as_deref())?;
            return Ok(Some(queued_melt(
                result,
                deferred,
                finished_fuel(spec, operation),
            )));
        };
        write_stack(host, &mut data, slot, stack.shrink(1))
            .then_some(())
            .ok_or(())?;
    }
    // EnergyNet calls getGeneratedOutput before willExplode. Even a dry
    // reactor pays the coolant for an advancing step, but supplies no power.
    operation.pending_water = !dry;
    operation.missing_water = dry;
    pass.store(&mut data, operation);
    save_cold(host, storage, data, linked.as_deref())?;
    if dry {
        return Ok(Some(queued_melt(
            result,
            deferred,
            finished_fuel(spec, operation),
        )));
    }
    // Paper can advance a Production job even when its own buffer is full.
    if can_generate {
        result.energy = spec.generation;
    }
    deferred.action = DeferredAction::Water {
        progress: operation.progress,
    };
    result.deferred = Some(deferred);
    Ok(Some(result))
}

fn queued_melt(mut result: Poll, mut deferred: Deferred, finished: Option<usize>) -> Poll {
    result.melt = true;
    deferred.action = DeferredAction::Melt;
    deferred.finished_fuel = finished;
    result.deferred = Some(deferred);
    result
}

fn save_cold(
    host: &mut dyn ServerHost,
    storage: Storage,
    data: Compound,
    linked: Option<&LinkedPort<'_>>,
) -> Result<(), ()> {
    if let Some(linked) = linked {
        linked.save_port(host)?;
    }
    save(host, storage, data).then_some(()).ok_or(())
}

pub(crate) fn removed_completion(
    host: &dyn Host,
    spec: &Reactor,
    data: &Compound,
) -> Option<FinishedOperation> {
    let operation = Operation::load(data, spec).ok()??;
    Some(fuel_finished(host, spec, finished_fuel(spec, operation)?))
}

fn finished_fuel(spec: &Reactor, operation: Operation) -> Option<usize> {
    (operation.progress == spec.fuels[operation.fuel_index].ticks).then_some(operation.fuel_index)
}

fn fuel_finished(host: &dyn Host, spec: &Reactor, index: usize) -> FinishedOperation {
    let fuel = spec.fuels[index];
    FinishedOperation {
        kind: "fuel",
        total_ticks: Some(fuel.ticks),
        ingredients: fuel.kind.stack(host, 1).into_iter().collect(),
        results: fuel
            .byproduct
            .and_then(|kind| kind.stack(host, 1))
            .into_iter()
            .collect(),
        returns_bucket: false,
    }
}

#[cfg(test)]
fn poll(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: Position,
    spec: &'static Reactor,
    charge: u32,
    production_mode: bool,
) -> Result<Poll, ()> {
    let (generation, _) =
        crate::network_runtime::reactor_authority(host, level, pos, spec.item.id()).ok_or(())?;
    poll_live(
        host,
        tx,
        level,
        pos,
        spec,
        charge,
        production_mode,
        Deferred::new(1, generation, spec, 150),
        &mut Pass::First,
    )
}

// A bare cyan terracotta block has no port. A registered port whose marker
// cannot be decoded or reconciled with its account must be retried instead.
fn live_reactor_port(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Result<Option<Position>, ()> {
    if level
        .block(host, pos)
        .is_some_and(|block| block.id(host) != REACTOR_ACCESS_PORT.material())
    {
        return Ok(None);
    }
    if let Some(id) = crate::network_runtime::factory_identity(host, level, pos) {
        return Ok((id == REACTOR_ACCESS_PORT.id()).then_some(pos));
    }
    let holder = mod_api::Holder::Chunk(super::chunk_pos(pos));
    let markers = crate::network_runtime::PLAIN_NODES
        .get_existing(host, holder)
        .map_err(|_| ())?;
    if markers.is_some_and(|nodes| nodes.contains_key(&super::position_key(pos).as_str().into())) {
        return Err(());
    }
    Ok(None)
}

fn poll_live(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: Position,
    spec: &'static Reactor,
    charge: u32,
    production_mode: bool,
    mut deferred: Deferred,
    pass: &mut Pass,
) -> Result<Poll, ()> {
    let storage = storage(level, pos, spec);
    let initial = data_at(host, storage).ok_or(())?;
    let mut operation = pass.operation(&initial, spec)?;
    let residual = FinalWater::read(&initial);
    if matches!(residual, FinalWater::Pending(_)) && matches!(pass, Pass::First) {
        return Ok(Poll::default());
    }
    let dry = residual.due(*pass, operation);
    let can_generate = spec.capacity.saturating_sub(charge) >= spec.generation;
    let advancing = can_generate || production_mode;
    if let Some(op) = &mut operation {
        op.allow_peer(*pass, deferred.scheduled_at, spec, advancing);
    }
    let port = if required_slots(operation, spec, true, advancing)
        .1
        .is_empty()
    {
        None
    } else {
        let y = pos[1].checked_add(3).ok_or(())?;
        let Ok(port) = live_reactor_port(host, level, [pos[0], y, pos[2]]) else {
            return Ok(Poll {
                hold_charge: dry,
                ..Poll::default()
            });
        };
        port
    };
    let (core_slots, port_slots) = required_slots(operation, spec, port.is_some(), advancing);
    if !readable(host, &initial, core_slots)
        || (!port_slots.is_empty()
            && port.is_some_and(|pos| {
                data_at(host, port_storage(level, pos))
                    .is_none_or(|data| !readable(host, &data, port_slots))
            }))
    {
        return Ok(Poll {
            hold_charge: dry,
            ..Poll::default()
        });
    }
    let Some(mut operation) = operation else {
        // Paper finds the next fuel before restocking, so port-only fuel
        // starts its operation on the following network tick.
        let fuel = next_fuel(host, &initial, spec);
        if let Some(port) = port {
            restock_fuel(host, tx, port_storage(level, port), storage, spec)?;
        }
        if let Some((fuel_index, slot, stack)) = fuel {
            if place(level, pos, slot).extract(host, tx, &ItemResource::of(&stack), 1) != 1 {
                return Err(());
            }
            let mut next = data_at(host, storage).ok_or(())?;
            pass.store(
                &mut next,
                Operation {
                    fuel_index,
                    progress: 0,
                    missing_water: false,
                    pending_water: false,
                    last_cold_round: None,
                },
            );
            save(host, storage, next).then_some(()).ok_or(())?;
        }
        return if dry {
            deferred.wither = false;
            Ok(queued_melt(Poll::default(), deferred, None))
        } else {
            Ok(Poll::default())
        };
    };

    let mut outcome = Poll::default();
    let fuel = spec.fuels[operation.fuel_index];
    if operation.progress == fuel.ticks {
        if let Some(product) = fuel.byproduct {
            let output = product.stack(host, 1).ok_or(())?;
            push_loaded(host, tx, storage, &initial, OUTPUT, &output, 1)?;
        }
        if let Some(port) = port {
            let from = place(level, pos, OUTPUT);
            if let Some(stack) = from.stack(host) {
                move_stack(
                    host,
                    tx,
                    storage,
                    port_storage(level, port),
                    OUTPUT,
                    &[OUTPUT],
                    &stack,
                )?;
            }
        }
        let mut next = data_at(host, storage).ok_or(())?;
        pass.end(&mut next, operation);
        save(host, storage, next).then_some(()).ok_or(())?;
        outcome.finished = Some(fuel_finished(host, spec, operation.fuel_index));
        if dry {
            return Ok(queued_melt(outcome, deferred, None));
        }
        outcome.deferred = spec.withers.then_some(deferred);
        return Ok(outcome);
    }

    if operation.pending_water {
        if pass.shares_sample(operation, deferred.scheduled_at) && spec.withers {
            outcome.deferred = Some(deferred);
        }
        return Ok(outcome);
    }
    if !can_generate && !production_mode {
        if dry {
            return Ok(queued_melt(outcome, deferred, None));
        }
        outcome.deferred = spec.withers.then_some(deferred);
        return Ok(outcome);
    }
    // Reactor.generateEnergy advances before the scheduled water check.
    // The transaction pays the coolant even if a neighbouring column is
    // busy. Only a committed step may draw or request its neighbour.
    operation.last_cold_round = Some(deferred.scheduled_at);
    operation.progress += 1;
    deferred.advanced = true;
    deferred.live_sample = true;
    if operation.progress % COOLANT_DURATION == 0 {
        if let Some(port) = port {
            restock_coolant(host, tx, port_storage(level, port), storage, spec.coolant)?;
        }
        let data = data_at(host, storage).ok_or(())?;
        let coolant = COOLANT_SLOTS.into_iter().find_map(|slot| {
            stack_in(host, &data, slot)
                .filter(|stack| matches_fuel(host, spec.coolant, stack))
                .map(|stack| (slot, stack))
        });
        if let Some((slot, stack)) = coolant {
            // A rejected inventory write must roll back, never trigger a melt.
            if place(level, pos, slot).extract(host, tx, &ItemResource::of(&stack), 1) != 1 {
                return Err(());
            }
        } else {
            // A coolant failure can melt even with water. Keep the failed
            // operation while the actual replacement is still retryable.
            operation.missing_water = true;
            let mut next = data_at(host, storage).ok_or(())?;
            pass.store(&mut next, operation);
            save(host, storage, next).then_some(()).ok_or(())?;
            return Ok(queued_melt(
                outcome,
                deferred,
                finished_fuel(spec, operation),
            ));
        }
    }
    operation.pending_water = !dry;
    operation.missing_water = dry;
    let mut next = data_at(host, storage).ok_or(())?;
    pass.store(&mut next, operation);
    save(host, storage, next).then_some(()).ok_or(())?;
    if dry {
        return Ok(queued_melt(
            outcome,
            deferred,
            finished_fuel(spec, operation),
        ));
    }
    deferred.action = DeferredAction::Water {
        progress: operation.progress,
    };
    outcome.deferred = Some(deferred);
    if can_generate {
        outcome.energy = spec.generation;
    }
    Ok(outcome)
}

fn restock_fuel(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    port: Storage,
    reactor: Storage,
    spec: &Reactor,
) -> Result<(), ()> {
    let incoming = data_at(host, port).ok_or(())?;
    let stored = data_at(host, reactor).ok_or(())?;
    if let Some((slot, stack)) = restock_candidate(host, spec, &incoming, &stored) {
        move_stack(host, tx, port, reactor, slot, &FUEL_SLOTS, &stack)?;
    }
    Ok(())
}

fn restock_candidate(
    host: &dyn ServerHost,
    spec: &Reactor,
    incoming: &Compound,
    stored: &Compound,
) -> Option<(usize, ItemStack)> {
    FUEL_SLOTS.into_iter().find_map(|slot| {
        let stack = stack_in(host, incoming, slot)?;
        if !spec
            .fuels
            .iter()
            .any(|fuel| matches_fuel(host, fuel.kind, &stack))
        {
            return None;
        }
        // Paper fits one item before pushing the stack. A non-fitting first fuel
        // must not block a later compatible stack in the access port.
        let fits = FUEL_SLOTS
            .into_iter()
            .any(|target| matches!(plan_push(host, stored, target, &stack, 1), Ok(Some(_))));
        fits.then_some((slot, stack))
    })
}

fn restock_coolant(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    port: Storage,
    reactor: Storage,
    coolant: Kind,
) -> Result<(), ()> {
    let data = data_at(host, port).ok_or(())?;
    for slot in COOLANT_SLOTS {
        if let Some(stack) =
            stack_in(host, &data, slot).filter(|stack| matches_fuel(host, coolant, stack))
        {
            move_stack(host, tx, port, reactor, slot, &COOLANT_SLOTS, &stack)?;
        }
    }
    Ok(())
}

fn push_loaded(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    to: Storage,
    data: &Compound,
    slot: usize,
    stack: &ItemStack,
    amount: u32,
) -> Result<u32, ()> {
    let Some((updated, moved)) = plan_push(host, data, slot, stack, amount)? else {
        return Ok(0);
    };
    let target = place(to.level, to.pos, slot);
    // A full output is discarded by Paper, a rejected write is not.
    (target.insert(host, tx, &ItemResource::of(&updated), moved) == moved)
        .then_some(moved)
        .ok_or(())
}

fn move_stack(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    from: Storage,
    to: Storage,
    slot: usize,
    targets: &[usize],
    stack: &ItemStack,
) -> Result<(), ()> {
    if !from
        .level
        .allow_inventory_transfer(host, from.pos, to.pos, stack)
    {
        return Ok(());
    }
    let data = data_at(host, to).ok_or(())?;
    let mut left = stack.count();
    for &target in targets {
        left -= push_loaded(host, tx, to, &data, target, stack, left)?;
        if left == 0 {
            break;
        }
    }
    let moved = stack.count() - left;
    let source = place(from.level, from.pos, slot);
    (moved == 0 || source.extract(host, tx, &ItemResource::of(stack), moved) == moved)
        .then_some(())
        .ok_or(())
}

#[cfg(test)]
#[path = "live_reactor_tests.rs"]
mod live_tests;

#[cfg(test)]
#[path = "live_reactor_port_tests.rs"]
mod live_reactor_port_tests;

#[cfg(test)]
#[path = "paper_coolant_tests.rs"]
mod paper_coolant_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, LegacyRandom, testing::FakeHost};

    fn seeded_rolls(seed: i64) -> Rolls {
        let rolls = Rolls::default();
        rolls.next_from(8, || Some(LegacyRandom::new(seed))).unwrap();
        rolls
    }

    #[test]
    fn reactors_consume_only_verified_legacy_coolant_and_never_route_it_as_a_tagged_cell() {
        for spec in [&NUCLEAR, &NETHER] {
            let mut host = FakeHost::new();
            host.registries
                .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
                .unwrap();
            let pos = [9, 64, 7];
            let level = host.level.level();
            host.level.block_entity(pos);
            crate::network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                spec.item.id(),
                &toml::Table::new(),
                true,
            );
            let core = storage(level, pos, spec);
            let mut cell = spec
                .coolant
                .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
                .unwrap();
            assert!(coolant(&host, &cell));
            let mut legacy = cell.components().unwrap().as_nbt().clone();
            legacy.remove(&"minecraft:custom_data".into());
            let mut no_profile = legacy.clone();
            no_profile.remove(&"minecraft:profile".into());
            let mut conflict = legacy.clone();
            conflict.insert(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("BATTERY"),
            );
            cell.set_components(legacy).unwrap();
            assert!(!coolant(&host, &cell));
            let mut menu = Compound::new();
            let mut invalid = Vec::new();
            for (slot, parts) in [(3, no_profile), (4, conflict)] {
                let mut stack = cell.clone();
                stack.set_components(parts).unwrap();
                assert!(write_stack(&host, &mut menu, slot, Some(stack.clone())));
                invalid.push((slot, stack));
            }
            assert!(write_stack(&host, &mut menu, 5, Some(cell.clone())));
            Operation {
                fuel_index: 0,
                progress: COOLANT_DURATION - 1,
                missing_water: false,
                pending_water: false,
                last_cold_round: None,
            }
            .store(&mut menu);
            assert!(save(&mut host, core, menu));
            let result = host
                .transaction(|state, _| advance_cold(state, level, pos, spec, 0, 1, 100, None))
                .unwrap()
                .unwrap();
            assert!(!result.melt);
            assert_eq!(result.energy, spec.generation);
            let after = data_at(&mut host, core).unwrap();
            for (slot, stack) in invalid {
                assert_eq!(stack_in(&host, &after, slot), Some(stack));
            }
            assert_eq!(stack_in(&host, &after, 5), cell.shrink(1));
        }
    }

    #[test]
    fn a_dry_sample_wins_over_busy_and_wet_reads_and_survives_a_save_retry() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let rolls = Rolls::default();
        let busy = [1, 64, 0];
        let dry = [2, 64, 0];
        let wet = [3, 64, 0];
        for first in [[dry, busy, wet], [busy, dry, wet], [wet, busy, wet]] {
            let mut samples = first.map(Sample::Read);
            let mut failed = false;
            for sample in &mut samples {
                let result =
                    sample.advance(&mut host, level, [0; 3], &rolls, failed, &mut |_, _, at| {
                        if at == busy {
                            return Err(SavedBlockReadError::Busy);
                        }
                        Ok(ExistingFullBlock::Present(if at == wet {
                            "minecraft:water".into()
                        } else {
                            "minecraft:stone".into()
                        }))
                    });
                failed |= result == Some(false);
            }
            assert_eq!(failed, first.contains(&dry));
            let mut reads = Vec::new();
            for sample in &mut samples {
                assert_eq!(
                    sample.advance(&mut host, level, [0; 3], &rolls, failed, &mut |_, _, at| {
                        reads.push(at);
                        Ok(ExistingFullBlock::Present("minecraft:water".into()))
                    }),
                    Some(true)
                );
            }
            assert_eq!(reads, if failed { vec![] } else { vec![busy] });
            assert_eq!(samples, [Sample::Done; 3]);
        }
    }

    #[test]
    fn warm_melt_needs_saved_columns_only_at_a_cold_cardinal_boundary() {
        let needs = |pos, resident: &[(i32, i32)]| {
            needs_saved_melt(pos, |[x, _, z]| resident.contains(&(x >> 4, z >> 4)))
        };
        assert!(!needs([8, 64, 8], &[(0, 0)]));
        assert!(needs([8, 64, 8], &[]));
        assert!(needs([15, 64, 8], &[(0, 0)]));
        assert!(!needs([15, 64, 8], &[(0, 0), (1, 0)]));
        assert!(needs([-1, 64, -1], &[(-1, -1), (-1, 0)]));
        // The diagonal column can stay cold, even at a corner.
        assert!(!needs([-1, 64, -1], &[(-1, -1), (-1, 0), (0, -1)]));
    }

    #[test]
    fn cold_melt_receipts_consume_only_the_effects_the_host_played() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [16, 64, 16];
        let mut effect = Deferred {
            world: 0,
            generation: 14,
            reactor: &NETHER,
            scheduled_at: 4,
            wither: true,
            live_sample: false,
            action: DeferredAction::Melt,
            jobs: VecDeque::new(),
            water_result: None,
            advanced: false,
            saved_melt: None,
            finished_fuel: None,
        };
        // The engine can already have retired the energy account when the
        // plugin receives a successful result.
        assert!(complete_saved_melt(
            &mut host, level, pos, &mut effect, Ok(SavedBlockReplacement::Waiting),
        ));
        assert!(effect.wither);
        assert!(!complete_saved_melt(
            &mut host, level, pos, &mut effect, Ok(SavedBlockReplacement::Applied),
        ));
        assert!(!effect.wither);

        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR.item.id(),
            &toml::Table::new(),
            true,
        );
        effect.wither = true;
        assert!(!complete_saved_melt(
            &mut host, level, pos, &mut effect, Ok(SavedBlockReplacement::Changed),
        ));
        assert!(effect.wither);
        assert!(!complete_saved_melt(
            &mut host, level, pos, &mut effect, Ok(SavedBlockReplacement::PreEffectOnly),
        ));
        assert!(!effect.wither);
    }

    #[test]
    fn cold_melt_receipt_survives_a_busy_marker_without_replaying_wither() {
        use SavedBlockReadError::*;
        for (receipt, pulse_due) in [
            (SavedBlockReplacement::Changed, true),
            (SavedBlockReplacement::PreEffectOnly, false),
        ] {
            let mut effect = Deferred::new(0, 1, &NETHER, 4);
            effect.action = DeferredAction::Melt;
            for error in [Busy, Unavailable, Resident, ReadFailed] {
                assert!(
                    retry_changed_melt(&mut effect, receipt, Err(error)),
                    "{error:?}"
                );
                assert_eq!(effect.wither, pulse_due);
            }
            assert!(retry_changed_melt(&mut effect, receipt, Ok(true)));
            assert_eq!(effect.wither, pulse_due);
            assert!(!retry_changed_melt(&mut effect, receipt, Ok(false)));
            for error in [Stale, InvalidPosition, ForeignAttachment, InvalidBlockState] {
                assert!(!retry_changed_melt(&mut effect, receipt, Err(error)));
            }
        }
    }

    #[test]
    fn cold_nuclear_reactor_spends_once_then_waits_for_its_deferred_water_check() {
        use mod_api::{Attachments, HostTransaction, testing::FakeLevel};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let level = host.level.level();
        let pos = [40, 64, 40];
        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR_REACTOR.id(),
            &toml::Table::new(),
            true,
        );
        let mut menu = Compound::new();
        let fuel = URANIUM.stack(&host, 2).unwrap();
        assert!(write_stack(&host, &mut menu, 0, Some(fuel)));
        let storage = storage(level, pos, &NUCLEAR);
        assert!(save(&mut host, storage, menu));

        host.level = FakeLevel::new("minecraft:overworld");
        let level = host.level.level();
        let poll = |host: &mut FakeHost, tick| {
            host.transaction(|state, _| advance_cold(state, level, pos, &NUCLEAR, 0, 1, tick, None))
                .unwrap()
                .unwrap()
        };
        let start = poll(&mut host, 149);
        assert_eq!(start.energy, 0);
        assert!(start.deferred.is_none());
        let same_round = poll(&mut host, 149);
        assert_eq!(same_round.energy, 0);
        assert!(same_round.deferred.is_none());
        let started = data_at(&mut host, storage).unwrap();
        assert_eq!(stack_in(&host, &started, 0).unwrap().count(), 1);
        assert_eq!(
            Operation::load(&started, &NUCLEAR)
                .unwrap()
                .unwrap()
                .progress,
            0
        );

        let failed = host.transaction(|state, _| {
            assert_eq!(
                advance_cold(state, level, pos, &NUCLEAR, 0, 1, 159, None)?
                    .unwrap()
                    .energy,
                250
            );
            Err::<(), _>(())
        });
        assert!(failed.is_err());
        assert_eq!(data_at(&mut host, storage), Some(started));
        let paid = poll(&mut host, 159);
        assert_eq!(paid.energy, 250);
        let mut pending = paid.deferred.unwrap();
        assert_eq!(pending.scheduled_at, 159);
        assert!(!pending.wither);
        assert!(matches!(
            pending.action,
            DeferredAction::Water { progress: 1 }
        ));
        let blocked = poll(&mut host, 169);
        assert_eq!(blocked.energy, 0);
        assert!(blocked.deferred.is_none());
        assert!(level.block_state(&host, pos).is_none());

        let rolls = seeded_rolls(23);
        assert!(retry_deferred(
            &mut host,
            level,
            pos,
            159,
            &rolls,
            &mut pending,
            apply_wither,
            |_, _, _| panic!("do not resolve the water check on the same tick as generation"),
        ));

        // The durable account still exists, but the level is temporarily not in place.
        host.level = FakeLevel::new("minecraft:the_nether");
        assert!(!level.in_place(&host));
        assert!(retry_deferred(
            &mut host,
            level,
            pos,
            160,
            &rolls,
            &mut pending,
            apply_wither,
            |_, _, _| panic!("do not read water with the reactor's level out of place"),
        ));
        assert!(matches!(pending.action, DeferredAction::Water { .. }));
        host.level = FakeLevel::new("minecraft:overworld");
        let mut requested = None;
        assert!(retry_deferred(
            &mut host,
            level,
            pos,
            160,
            &rolls,
            &mut pending,
            apply_wither,
            |host, _, at| {
                let menu = data_at(host, storage).unwrap();
                assert!(Operation::load(&menu, &NUCLEAR).unwrap().unwrap().pending_water);
                requested = Some(at);
                Ok(ExistingFullBlock::Waiting)
            },
        ));
        let requested = requested.expect("a committed cold sample is requested at T+1");
        assert_eq!(pending.jobs[0].sample, Sample::Read(requested));
        assert!(!retry_deferred(
            &mut host,
            level,
            pos,
            161,
            &rolls,
            &mut pending,
            apply_wither,
            |_, _, at| {
                assert_eq!(at, requested, "retry the original T+1 request");
                Ok(ExistingFullBlock::Present("minecraft:stone".into()))
            },
        ));
        let data = data_at(&mut host, storage).unwrap();
        let operation = Operation::load(&data, &NUCLEAR).unwrap().unwrap();
        assert!(!operation.pending_water && operation.missing_water);
        let dry = poll(&mut host, 179);
        assert_eq!(dry.energy, 0);
        assert!(dry.melt && matches!(dry.deferred.unwrap().action, DeferredAction::Melt));
        assert!(level.block_state(&host, pos).is_none());

        host.attachments = Attachments::from_nbt(host.attachments.to_nbt());
        host.level.block_entity(pos);
        let restarted = data_at(&mut host, storage).unwrap();
        assert_eq!(stack_in(&host, &restarted, 0).unwrap().count(), 1);
        assert_eq!(Operation::load(&restarted, &NUCLEAR), Ok(None));

        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host, level, pos, NUCLEAR_REACTOR.id(), &toml::Table::new(), true,
        );
        assert!(!retry_deferred(
            &mut host,
            level,
            pos,
            180,
            &Rolls::default(),
            &mut pending,
            apply_wither,
            |_, _, _| panic!("a replaced reactor must not read its old sample"),
        ));
    }

    #[test]
    fn a_cold_production_reactor_uses_fuel_and_coolant_with_no_new_charge() {
        use mod_api::{Attachments, HostTransaction, testing::FakeLevel};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let level = host.level.level();
        let pos = [56, 64, 56];
        let full = NUCLEAR.capacity;
        let metadata = toml::Table::from_iter([
            ("reactor-mode".into(), "PRODUCTION".into()),
            ("energy-charge".into(), full.to_string().into()),
        ]);
        host.level.block_entity(pos);
        let mut networks = crate::network_runtime::Networks::default();
        networks.bind_fixture_node(&mut host, level, pos, NUCLEAR.item.id(), &metadata, true);
        let storage = storage(level, pos, &NUCLEAR);
        let mut menu = Compound::new();
        assert!(write_stack(&host, &mut menu, 0, URANIUM.stack(&host, 2)));
        assert!(write_stack(
            &host,
            &mut menu,
            3,
            REACTOR_COLLANT_CELL.stack(&host, 2),
        ));
        assert!(save(&mut host, storage, menu));
        host.level = FakeLevel::new("minecraft:overworld");

        let poll = |host: &mut FakeHost, tick, charge| {
            host.transaction(|state, _| {
                advance_cold(state, level, pos, &NUCLEAR, charge, 1, tick, None)
            })
            .unwrap()
            .expect("a verified reactor can run in Production focus while cold")
        };
        let start = poll(&mut host, 149, full);
        assert_eq!(start.energy, 0);
        assert!(start.deferred.is_none());
        let started = data_at(&mut host, storage).unwrap();
        assert_eq!(stack_in(&host, &started, 0).unwrap().count(), 1);
        assert_eq!(progress(&started, &NUCLEAR), Some((0, 2400)));

        let try_progress = host.transaction(|state, _| {
            let outcome = advance_cold(state, level, pos, &NUCLEAR, full, 1, 159, None)?.unwrap();
            assert_eq!(outcome.energy, 0);
            assert!(outcome.deferred.is_some());
            Err::<(), ()>(())
        });
        assert!(try_progress.is_err());
        assert_eq!(data_at(&mut host, storage), Some(started));

        let progress_with_full_buffer = poll(&mut host, 159, full);
        assert_eq!(progress_with_full_buffer.energy, 0);
        assert!(!progress_with_full_buffer.melt);
        let mut pending = progress_with_full_buffer.deferred.unwrap();
        assert!(matches!(
            pending.action,
            DeferredAction::Water { progress: 1, .. }
        ));
        let rolls = seeded_rolls(51);
        let mut queued = false;
        assert!(retry_deferred(
            &mut host,
            level,
            pos,
            160,
            &rolls,
            &mut pending,
            apply_wither,
            |_, _, _| {
                queued = true;
                Ok(ExistingFullBlock::Waiting)
            },
        ));
        assert!(
            queued,
            "committed Production progress requests water even at 0 J"
        );
        assert!(poll(&mut host, 159, full).deferred.is_none());

        let done = |host: &mut FakeHost, steps| {
            let mut data = data_at(host, storage).unwrap();
            let mut operation = Operation::load(&data, &NUCLEAR).unwrap().unwrap();
            operation.finish_water(true);
            operation.progress = steps;
            operation.store(&mut data);
            assert!(save(host, storage, data));
        };
        done(&mut host, COOLANT_DURATION - 1);
        let cooled = poll(&mut host, 649, full);
        assert_eq!(cooled.energy, 0);
        assert!(matches!(
            cooled.deferred.unwrap().action,
            DeferredAction::Water {
                progress: COOLANT_DURATION,
                ..
            }
        ));
        let data = data_at(&mut host, storage).unwrap();
        assert_eq!(stack_in(&host, &data, 3).unwrap().count(), 1);

        done(&mut host, COOLANT_DURATION);
        let with_storage_headroom = poll(&mut host, 659, full - NUCLEAR.generation);
        assert_eq!(with_storage_headroom.energy, 250);
        let mut live_sample = with_storage_headroom.deferred.unwrap();
        assert!(matches!(live_sample.action, DeferredAction::Water { .. }));
        let expected = seeded_rolls(51);
        select_water(&host, level, pos, &expected).unwrap(); // first sample at tick 160
        let selected = select_water(&host, level, pos, &expected);
        assert!(!retry_deferred(
            &mut host,
            level,
            pos,
            660,
            &rolls,
            &mut live_sample,
            apply_wither,
            |_, _, at| {
                assert_eq!(Some(at), selected);
                Ok(ExistingFullBlock::Present("minecraft:water".into()))
            },
        ));

        done(&mut host, NUCLEAR.fuels[0].ticks);
        let completed = poll(&mut host, 24_159, full);
        assert_eq!(completed.energy, 0);
        assert!(completed.deferred.is_none());
        let finished = data_at(&mut host, storage).unwrap();
        assert!(NEPTUNIUM.matches(&host, &stack_in(&host, &finished, OUTPUT).unwrap()));
        assert_eq!(progress(&finished, &NUCLEAR), None);

        assert_eq!(poll(&mut host, 24_169, full).energy, 0);
        host.attachments = Attachments::from_nbt(host.attachments.to_nbt());
        host.level.block_entity(pos);
        assert_eq!(
            crate::network_runtime::charge(&mut host, level, pos),
            Some(full)
        );
        let restarted = data_at(&mut host, storage).unwrap();
        assert_eq!(progress(&restarted, &NUCLEAR), None);
        assert!(stack_in(&host, &restarted, 0).is_none());
        assert!(NEPTUNIUM.matches(&host, &stack_in(&host, &restarted, OUTPUT).unwrap()));
        assert_eq!(
            crate::network_runtime::reactor_production(&mut host, level, pos),
            Some(true)
        );

        networks.bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR.item.id(),
            &toml::Table::new(),
            true,
        );
        assert!(!retry_deferred(
            &mut host,
            level,
            pos,
            24_170,
            &Rolls::default(),
            &mut pending,
            |_, _, _| panic!("the previous generation must not apply its callback"),
            |_, _, _| panic!("the previous generation must not request its sample"),
        ));
        assert!(data_at(&mut host, storage).unwrap().is_empty());
    }

    #[test]
    fn a_second_full_star_reactor_poll_keeps_the_pending_sample_and_both_pulses() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [56, 74, 56];
        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NETHER.item.id(),
            &toml::Table::new(),
            true,
        );
        let storage = storage(level, pos, &NETHER);
        let mut data = Compound::new();
        Operation {
            fuel_index: 0,
            progress: 10,
            missing_water: false,
            pending_water: false,
            last_cold_round: None,
        }
        .store(&mut data);
        assert!(save(&mut host, storage, data));
        let mut pass = Pass::First;
        let mut poll = |charge| {
            host.transaction(|h, _| {
                poll_saved(h, level, pos, &NETHER, charge, 1, 200, None, &mut pass)
            })
            .unwrap()
            .unwrap()
        };
        let first = poll(NETHER.capacity - NETHER.generation);
        let second = poll(NETHER.capacity);
        assert_eq!((first.energy, second.energy), (512, 0));
        let pending = first.deferred.unwrap();
        assert!(matches!(
            pending.action,
            DeferredAction::Water { progress: 11, .. }
        ));
        let second = second.deferred.unwrap();
        assert!(matches!(second.action, DeferredAction::WitherOnly) && second.wither);
        let mut queue = DeferredQueue::default();
        queue_effect(&mut host, level, pos, &mut queue, pending);
        queue_effect(&mut host, level, pos, &mut queue, second);
        let mut pending = queue.effects.remove(&pos).unwrap();
        assert_eq!(pending.jobs.len(), 2);
        let rolls = seeded_rolls(56);
        let mut pulses = 0;
        for busy in [true, false] {
            assert_eq!(
                retry_deferred(
                    &mut crate::network_runtime::EnergyHost(&mut host),
                    level,
                    pos,
                    201,
                    &rolls,
                    &mut pending,
                    |_, _, _| pulses += 1,
                    |_, _, _| if busy {
                        Err(SavedBlockReadError::Busy)
                    } else {
                        Ok(ExistingFullBlock::Present("minecraft:water".into()))
                    },
                ),
                busy
            );
            assert_eq!(pulses, 2);
        }
        let saved = data_at(&mut host, storage).unwrap();
        let op = Operation::load(&saved, &NETHER).unwrap().unwrap();
        assert_eq!(op.progress, 11);
        assert!(!op.pending_water && !op.missing_water);
    }

    #[test]
    fn cold_nether_star_reactor_pays_512_and_defers_wither_and_its_own_coolant() {
        use mod_api::{HostTransaction, testing::FakeLevel};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([
                Identifier::parse("minecraft:player_head").unwrap(),
                Identifier::parse("minecraft:nether_star").unwrap(),
            ])
            .unwrap();
        let level = host.level.level();
        let pos = [50, 64, 50];
        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NETHER.item.id(),
            &toml::Table::new(),
            true,
        );
        let storage = storage(level, pos, &NETHER);
        let mut menu = Compound::new();
        for (slot, kind) in [
            (0, URANIUM),
            (1, STAR),
            (3, REACTOR_COLLANT_CELL),
            (4, NETHER_ICE_COOLANT_CELL),
        ] {
            assert!(write_stack(&host, &mut menu, slot, kind.stack(&host, 1)));
        }
        assert!(save(&mut host, storage, menu));
        host.level = FakeLevel::new("minecraft:overworld");

        let poll = |host: &mut FakeHost, tick, charge| {
            host.transaction(|state, _| {
                advance_cold(state, level, pos, &NETHER, charge, 1, tick, None)
            })
            .unwrap()
            .unwrap()
        };
        let start = poll(&mut host, 149, 0);
        assert_eq!(start.energy, 0);
        assert!(start.deferred.is_none());
        let started = data_at(&mut host, storage).unwrap();
        assert!(stack_in(&host, &started, 1).is_none());
        assert!(URANIUM.matches(&host, &stack_in(&host, &started, 0).unwrap()));
        assert_eq!(progress(&started, &NETHER), Some((0, 3600)));

        let paid = poll(&mut host, 159, 0);
        assert_eq!(paid.energy, 512);
        let water = paid.deferred.unwrap();
        assert!(water.wither);
        assert_eq!(water.scheduled_at, 159);
        assert!(matches!(
            water.action,
            DeferredAction::Water { progress: 1 }
        ));
        assert!(poll(&mut host, 159, 0).deferred.is_none());
        assert!(poll(&mut host, 169, 0).deferred.is_none());
        assert!(level.block_state(&host, pos).is_none());

        let mut data = data_at(&mut host, storage).unwrap();
        let mut operation = Operation::load(&data, &NETHER).unwrap().unwrap();
        operation.finish_water(true);
        operation.progress = COOLANT_DURATION - 1;
        operation.store(&mut data);
        assert!(save(&mut host, storage, data));

        let full = poll(&mut host, 639, NETHER.capacity);
        assert_eq!(full.energy, 0);
        let mut pulse = full.deferred.unwrap();
        assert!(pulse.wither && matches!(pulse.action, DeferredAction::WitherOnly));
        let mut stale_pulse = Deferred {
            jobs: VecDeque::new(),
            saved_melt: None,
            finished_fuel: None,
            ..pulse
        };
        assert!(poll(&mut host, 639, NETHER.capacity).deferred.is_none());
        let rolls = Rolls::default();
        let mut pulses = Vec::new();
        let mut tick = |host: &mut FakeHost, now| {
            retry_deferred(
                &mut crate::network_runtime::EnergyHost(host),
                level,
                pos,
                now,
                &rolls,
                &mut pulse,
                |_, level, pos| {
                    pulses.push((level, pos));
                },
                |_, _, _| panic!("a Wither-only effect must not sample water"),
            )
        };
        assert!(tick(&mut host, 639));
        assert!(!tick(&mut host, 640));
        assert!(!tick(&mut host, 641));
        assert_eq!(pulses, [(level, pos)]);

        let cooled = poll(&mut host, 649, 0);
        assert_eq!(cooled.energy, 512);
        assert!(!cooled.melt && cooled.deferred.unwrap().wither);
        let cooled = data_at(&mut host, storage).unwrap();
        assert_eq!(progress(&cooled, &NETHER), Some((50, 3600)));
        assert!(REACTOR_COLLANT_CELL.matches(&host, &stack_in(&host, &cooled, 3).unwrap()));
        assert!(stack_in(&host, &cooled, 4).is_none());
        assert!(level.block_state(&host, pos).is_none());

        let mut dry = cooled;
        let mut operation = Operation::load(&dry, &NETHER).unwrap().unwrap();
        operation.finish_water(true);
        operation.progress = 2 * COOLANT_DURATION - 1;
        operation.store(&mut dry);
        assert!(save(&mut host, storage, dry));
        let wrong_coolant = poll(&mut host, 1149, 0);
        assert_eq!(wrong_coolant.energy, 0);
        let meltdown = wrong_coolant.deferred.unwrap();
        assert!(wrong_coolant.melt && meltdown.wither);
        assert!(matches!(meltdown.action, DeferredAction::Melt));

        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR.item.id(),
            &toml::Table::new(),
            true,
        );
        assert!(!retry_deferred(
            &mut crate::network_runtime::EnergyHost(&mut host),
            level,
            pos,
            1150,
            &rolls,
            &mut stale_pulse,
            |_, _, _| panic!("a replaced reactor must not apply its old effect"),
            |_, _, _| panic!("a replaced reactor must not request its sample"),
        ));
    }

    #[test]
    fn cold_reactors_can_share_one_sample_without_replaying_progress_or_wither() {
        use mod_api::{HostTransaction, testing::FakeLevel};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:player_head", "minecraft:nether_star"]
                    .map(|item| Identifier::parse(item).unwrap()),
            )
            .unwrap();
        let level = host.level.level();
        let target = [64, 64, 64];
        let reactors = [(&NUCLEAR, URANIUM, 5), (&NETHER, STAR, 11)].map(|(spec, fuel, seed)| {
            let offset = select_water(&host, level, [0; 3], &seeded_rolls(seed)).unwrap();
            let pos = std::array::from_fn(|axis| target[axis] - offset[axis]);
            host.level.block_entity(pos);
            crate::network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                spec.item.id(),
                &toml::Table::new(),
                true,
            );
            let mut menu = Compound::new();
            assert!(write_stack(&host, &mut menu, 0, fuel.stack(&host, 2)));
            assert!(save(&mut host, storage(level, pos, spec), menu));
            (spec, pos, seeded_rolls(seed))
        });
        assert_ne!(reactors[0].1, reactors[1].1);
        host.level = FakeLevel::new("minecraft:overworld");
        let poll = |host: &mut FakeHost, spec, pos, now| {
            host.transaction(|host, _| advance_cold(host, level, pos, spec, 0, 1, now, None))
                .unwrap()
                .unwrap()
        };
        let mut pending = reactors.each_ref().map(|(spec, pos, rolls)| {
            assert!(poll(&mut host, *spec, *pos, 149).deferred.is_none());
            let committed = poll(&mut host, *spec, *pos, 159);
            assert_eq!(committed.energy, spec.generation);
            let mut effect = committed.deferred.unwrap();
            assert!(retry_deferred(
                &mut host,
                level,
                *pos,
                159,
                rolls,
                &mut effect,
                |_, _, _| panic!("no pulse on the generation tick"),
                |_, _, _| panic!("ignore any shared sample before T+1"),
            ));
            assert!(matches!(effect.action, DeferredAction::Water { .. }));
            effect
        });

        let mut wither = Vec::new();
        for (now, answer) in [
            (160, Ok(ExistingFullBlock::Waiting)),
            (161, Err(SavedBlockReadError::Busy)),
            (162, Ok(ExistingFullBlock::Absent)),
            (163, Err(SavedBlockReadError::ReadFailed)),
            (164, Err(SavedBlockReadError::Unavailable)),
            (165, Ok(ExistingFullBlock::Present("minecraft:water".into()))),
        ] {
            for ((spec, pos, rolls), effect) in reactors.iter().zip(&mut pending) {
                let blocked = poll(&mut host, *spec, *pos, now);
                assert_eq!(blocked.energy, 0);
                assert!(blocked.deferred.is_none());
                assert_eq!(
                    retry_deferred(
                        &mut crate::network_runtime::EnergyHost(&mut host),
                        level,
                        *pos,
                        now,
                        rolls,
                        effect,
                        |_, _, pos| wither.push(pos),
                        |_, _, at| {
                            assert_eq!(at, target, "unknown outcomes must not reroll");
                            answer.clone()
                        },
                    ),
                    now != 165,
                );
                let menu = data_at(&mut host, storage(level, *pos, spec)).unwrap();
                let op = Operation::load(&menu, spec).unwrap().unwrap();
                assert_eq!(op.progress, 1);
                assert_eq!(op.pending_water, now != 165);
                assert!(!op.missing_water);
                assert_eq!(stack_in(&host, &menu, 0).unwrap().count(), 1);
            }
            assert_eq!(wither, [reactors[1].1]);
        }

        for ((spec, pos, rolls), effect) in reactors.iter().zip(&mut pending) {
            assert!(!retry_deferred(
                &mut crate::network_runtime::EnergyHost(&mut host),
                level,
                *pos,
                166,
                rolls,
                effect,
                |_, _, _| panic!("the previous Wither pulse is settled"),
                |_, _, _| panic!("the completed sample is retired"),
            ));
            assert_eq!(poll(&mut host, *spec, *pos, 169).energy, spec.generation);
        }
    }

    #[test]
    fn reactor_link_button_with_extra_text_data_or_damage_is_not_discarded() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(LINKED_WOOL).unwrap()])
            .unwrap();
        let machine = ElectricMachine::for_item("NUCLEAR_REACTOR").unwrap();
        let mut link = link_button(true, true).stack(&host).unwrap();
        assert!(paper_control(&host, machine, 49, &link));
        let mut damaged = link.clone();
        damaged.set_damage(1);
        assert!(!paper_control(&host, machine, 49, &damaged));
        let mut parts = link.components().unwrap().as_nbt().clone();
        let Some(Tag::List(lore)) = parts.get_mut(&"minecraft:lore".into()) else {
            panic!("reactor link lore")
        };
        lore[1] = Tag::compound([
            ("text", Tag::String("Detected".into())),
            ("insertion", Tag::String("extra".into())),
        ]);
        link.set_components(parts).unwrap();
        assert!(!paper_control(&host, machine, 49, &link));
    }

    #[test]
    fn the_paper_focus_profile_keeps_its_url_derived_id_and_exact_texture() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([mod_api::Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let machine = ElectricMachine::for_item("NUCLEAR_REACTOR").unwrap();
        // HeadTexture.PLUTONIUM, encoded by SlimefunItemStack and CustomHeads.
        let skin = r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/25cf91b7388665a6d7c1b6026bdb2322c6d278997a44478677cbcc15f76124f"}}}"#;
        let profile = |json: &str| {
            Tag::compound([
                (
                    "id",
                    Tag::IntArray(vec![-1670581992, -10995982, -1902406724, -1288286764]),
                ),
                (
                    "properties",
                    Tag::List(vec![Tag::compound([
                        ("name", Tag::String("textures".into())),
                        ("value", Tag::String(STANDARD.encode(json).as_str().into())),
                    ])]),
                ),
            ])
        };
        let mut icon = PRODUCTION_FOCUS.stack(&host).unwrap();
        for (skin, accepted) in [(skin, true), (&skin.replace("25cf", "25ce"), false)] {
            icon.apply_components(&Compound::from([(
                "minecraft:profile".into(),
                profile(skin),
            )]))
            .unwrap();
            assert_eq!(paper_control(&host, machine, 4, &icon), accepted);
        }
    }

    #[test]
    fn a_reactor_focus_head_with_extra_data_is_not_a_disposable_button() {
        let mut host = mod_api::testing::FakeHost::new();
        host.registries
            .resolve_items([mod_api::Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let machine = ElectricMachine::for_item("NUCLEAR_REACTOR").unwrap();
        for button in [ELECTRICITY_FOCUS, PRODUCTION_FOCUS] {
            let mut icon = button.stack(&host).unwrap();
            let mut parts = icon.components().unwrap().as_nbt().clone();
            let Some(Tag::Compound(profile)) = parts.get_mut(&"minecraft:profile".into()) else {
                panic!("missing stock profile")
            };
            profile.insert("name".into(), Tag::String("".into()));
            icon.set_components(parts.clone()).unwrap();
            assert!(paper_control(&host, machine, 4, &icon));

            let mut foreign = parts.clone();
            let Some(Tag::Compound(data)) = foreign.get_mut(&"minecraft:custom_data".into()) else {
                panic!("missing stock custom data")
            };
            let Some(Tag::Compound(pdc)) = data.get_mut(&"PublicBukkitValues".into()) else {
                panic!("missing stock PDC")
            };
            pdc.insert("example:owner".into(), Tag::Int(3));
            icon.set_components(foreign).unwrap();
            assert!(!paper_control(&host, machine, 4, &icon));
            parts.insert("minecraft:enchantment_glint_override".into(), Tag::Byte(1));
            icon.set_components(parts).unwrap();
            assert!(!paper_control(&host, machine, 4, &icon));
        }
    }

    #[test]
    fn reactor_menus_restore_the_original_paper_button_descriptions() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:player_head",
                    "minecraft:nether_star",
                    "minecraft:red_wool",
                    "minecraft:green_wool",
                ]
                .map(|item| Identifier::parse(item).unwrap()),
            )
            .unwrap();
        let check = |items: &[Option<ItemStack>], slot: usize, title: &str, lore: &[&str]| {
            let item = items[slot].as_ref().unwrap();
            let parts = item.components().unwrap().as_nbt();
            assert_eq!(
                parts.get(&"minecraft:custom_name".into()),
                Some(&colored_lore(title)),
                "slot {slot}"
            );
            let expected = lore.iter().map(|line| colored_lore(line)).collect();
            assert_eq!(
                parts.get(&"minecraft:lore".into()),
                Some(&Tag::List(expected)),
                "slot {slot}"
            );
        };

        let machine = ElectricMachine::for_item(NUCLEAR_REACTOR.id()).unwrap();
        let mut items = menu_items(&host, &Compound::new(), machine);
        decorate_controls(&host, &mut items, machine, false, false);
        check(
            &items,
            1,
            "&7Fuel Slot",
            &[
                "",
                "&fThis Slot accepts radioactive Fuel such as:",
                "&2Uranium &for &aNeptunium",
            ],
        );
        check(
            &items,
            7,
            "&bCoolant Slot",
            &[
                "",
                "&fThis Slot accepts Coolant Cells",
                "&4Without any Coolant Cells, your Reactor",
                "&4will explode",
            ],
        );
        check(
            &items,
            4,
            "&7Focus: &eElectricity",
            &[
                "",
                "&6Your Reactor will focus on Power Generation",
                "&6If your Energy Network doesn't need Power",
                "&6it will not produce any either",
                "",
                "&7⇨ Click to change the Focus to &eProduction",
            ],
        );
        check(
            &items,
            49,
            "&7Access Port",
            &[
                "",
                "&cNot detected",
                "",
                "&7Access Port must be",
                "&7placed 3 blocks above",
                "&7a reactor!",
            ],
        );
        let icon = items[4].as_ref().unwrap();
        let stock = NUCLEAR_REACTOR.stack(&host, 1).unwrap();
        assert!(NUCLEAR_REACTOR.matches(&host, icon));
        for field in ["minecraft:custom_data", "minecraft:profile"] {
            assert_eq!(
                icon.components().unwrap().as_nbt().get(&field.into()),
                stock.components().unwrap().as_nbt().get(&field.into())
            );
        }
        assert!(paper_control(&host, machine, 4, icon));
        assert!(paper_control(
            &host,
            machine,
            49,
            items[49].as_ref().unwrap()
        ));

        decorate_controls(&host, &mut items, machine, true, true);
        check(
            &items,
            4,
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
        check(
            &items,
            49,
            "&7Access Port",
            &["", "&6Detected", "", "&7> Click to view Access Port"],
        );
        assert!(PLUTONIUM.matches(&host, items[4].as_ref().unwrap()));

        let port = ElectricMachine::for_item(REACTOR_ACCESS_PORT.id()).unwrap();
        let mut items = menu_items(&host, &Compound::new(), port);
        decorate_controls(&host, &mut items, port, false, false);
        check(
            &items,
            22,
            "&7Byproduct Slot",
            &[
                "",
                "&rThis Slot contains the Reactor's Byproduct",
                "&rsuch as &aNeptunium &ror &7Plutonium",
            ],
        );
        check(
            &items,
            49,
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
        assert!(paper_control(&host, port, 49, items[49].as_ref().unwrap()));
        decorate_controls(&host, &mut items, port, false, true);
        check(
            &items,
            49,
            "&7Reactor",
            &["", "&6Detected", "", "&7> Click to view Reactor"],
        );
    }

    #[test]
    fn the_materialized_block_type_decides_whether_a_neighbor_is_water() {
        for (name, water) in [
            ("minecraft:water", true),
            ("minecraft:stone", false),
            ("minecraft:air", false),
            ("minecraft:oak_fence", false),
        ] {
            assert_eq!(
                water_sample(Ok(ExistingFullBlock::Present(name.into()))),
                Some(water),
            );
        }
    }

    #[test]
    fn a_missing_or_unreadable_neighbor_defers_the_water_check() {
        for unavailable in [
            Ok(ExistingFullBlock::Waiting),
            Ok(ExistingFullBlock::Absent),
            Err(SavedBlockReadError::Busy),
            Err(SavedBlockReadError::ReadFailed),
            Err(SavedBlockReadError::Resident),
        ] {
            assert_eq!(water_sample(unavailable), None);
        }
    }

    #[test]
    fn reactor_ignition_keeps_the_slot_idle_until_the_first_advancing_round() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:player_head",
                    "minecraft:nether_star",
                    "minecraft:black_stained_glass_pane",
                ]
                .map(|item| Identifier::parse(item).unwrap()),
            )
            .unwrap();
        for spec in [&NUCLEAR, &NETHER] {
            let machine = ElectricMachine::for_item(spec.item.id()).unwrap();
            let mut data = Compound::new();
            let idle = menu_items(&host, &data, machine)[22].clone().unwrap();
            assert_eq!(idle.item().id(&host), "minecraft:black_stained_glass_pane");
            let mut operation = Operation {
                fuel_index: 0,
                progress: 0,
                missing_water: false,
                pending_water: false,
                last_cold_round: None,
            };
            operation.store(&mut data);
            assert_eq!(progress(&data, spec), Some((0, spec.fuels[0].ticks)));
            assert_eq!(menu_items(&host, &data, machine)[22], Some(idle));

            operation.progress = 1;
            operation.store(&mut data);
            let icon = menu_items(&host, &data, machine)[22].clone().unwrap();
            let expected = paper_progress_item(
                &host,
                spec.progress_icon,
                spec.fuels[0].ticks - 1,
                spec.fuels[0].ticks,
            )
            .unwrap();
            assert_eq!(icon, expected);
            let base = spec.progress_icon.stack(&host, 1).unwrap();
            assert_eq!(icon.item(), base.item());
        }
    }

    #[test]
    fn reactor_indicators_use_the_paper_objects_without_losing_the_skull_profile() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:player_head", "minecraft:nether_star"]
                    .map(|item| Identifier::parse(item).unwrap()),
            )
            .unwrap();
        for (reactor, time) in [(&NUCLEAR, "15m 0s"), (&NETHER, "22m 30s")] {
            let mut data = Compound::new();
            Operation {
                fuel_index: 0,
                progress: reactor.fuels[0].ticks / 4,
                missing_water: false,
                pending_water: false,
                last_cold_round: None,
            }
            .store(&mut data);
            let machine = ElectricMachine::for_item(reactor.item.id()).unwrap();
            let displayed = menu_items(&host, &data, machine);
            let indicator = displayed[22].as_ref().unwrap();
            let original = reactor.progress_icon.stack(&host, 1).unwrap();
            assert_eq!(indicator.item(), original.item());
            assert_eq!(indicator.damage_component(), Some(0));
            let components = indicator.components().unwrap().as_nbt();
            let Some(Tag::List(lines)) = components.get(&"minecraft:lore".into()) else {
                panic!("a running Paper reactor displays a progress bar");
            };
            assert_eq!(lines[2], crate::items::text(time, "gray", false));
            if reactor.item == NUCLEAR_REACTOR {
                assert!(LAVA_CRYSTAL.matches(&host, indicator));
                assert_eq!(
                    components.get(&"minecraft:profile".into()),
                    original
                        .components()
                        .unwrap()
                        .as_nbt()
                        .get(&"minecraft:profile".into())
                );
            }
        }
    }

    #[test]
    fn reactor_operation_round_trips_its_working_state() {
        let nuclear = reactor("NUCLEAR_REACTOR").unwrap();
        assert_eq!((nuclear.capacity, nuclear.generation), (16_384, 250));
        assert_eq!(
            nuclear
                .fuels
                .iter()
                .map(|fuel| (fuel.kind.id(), fuel.ticks, fuel.byproduct.map(Kind::id)))
                .collect::<Vec<_>>(),
            vec![
                ("URANIUM", 2_400, Some("NEPTUNIUM")),
                ("NEPTUNIUM", 1_200, Some("PLUTONIUM")),
                ("BOOSTED_URANIUM", 3_000, None),
            ]
        );
        let nether = reactor("NETHERSTAR_REACTOR").unwrap();
        assert_eq!(
            (nether.capacity, nether.generation, nether.fuels[0].ticks),
            (32_768, 512, 3_600)
        );

        let mut data = Compound::new();
        let saved = Operation {
            fuel_index: 1,
            progress: 600,
            missing_water: false,
            pending_water: false,
            last_cold_round: None,
        };
        saved.store(&mut data);
        assert_eq!(progress(&data, nuclear), Some((600, 1_200)));
        assert_eq!(Operation::load(&data, nuclear), Ok(Some(saved)));
        assert!(Operation::load(&data, nether).is_err());
        Operation {
            progress: 1_201,
            ..saved
        }
        .store(&mut data);
        assert!(Operation::load(&data, nuclear).is_err());
    }

    #[test]
    fn a_running_reactor_finishes_on_the_paper_duration_not_the_previous_cutoff() {
        use mod_api::HostTransaction;

        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [0, 64, 0];
        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR_REACTOR.id(),
            &toml::Table::new(),
            true,
        );
        let storage = storage(level, pos, &NUCLEAR);
        for (elapsed, still_burning) in [(1_500, true), (3_000, false)] {
            let operation = Operation {
                fuel_index: 2,
                progress: elapsed,
                missing_water: false,
                pending_water: false,
                last_cold_round: None,
            };
            let mut data = Compound::new();
            operation.store(&mut data);
            assert!(save(&mut host, storage, data));
            let result = host
                .transaction(|host, tx| {
                    poll(host, tx, level, pos, &NUCLEAR, NUCLEAR.capacity, false)
                })
                .unwrap();
            assert_eq!(result.energy, 0);
            assert!(!result.melt);
            assert_eq!(
                result
                    .finished
                    .map(|finished| (finished.kind, finished.total_ticks)),
                (!still_burning).then_some(("fuel", Some(3_000)))
            );
            let saved = data_at(&mut host, storage).unwrap();
            assert_eq!(
                Operation::load(&saved, &NUCLEAR),
                Ok(still_burning.then_some(operation))
            );
        }
    }

    #[test]
    fn live_final_output_preserves_a_full_slot_and_finishes_before_dry_replacement() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for same_round in [false, true] {
            let mut host = FakeHost::new();
            host.registries
                .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
                .unwrap();
            let level = host.level.level();
            let pos = [40, 64, 40];
            host.level.block_entity(pos);
            crate::network_runtime::Networks::default().bind_fixture_node(
                &mut host,
                level,
                pos,
                NUCLEAR.item.id(),
                &toml::Table::new(),
                true,
            );
            let core = storage(level, pos, &NUCLEAR);
            let ticks = NUCLEAR.fuels[0].ticks;
            let (generation, _) =
                crate::network_runtime::reactor_authority(&mut host, level, pos, NUCLEAR.item.id())
                    .unwrap();
            let mut data = Compound::new();
            let op = Operation {
                fuel_index: 0,
                progress: ticks,
                missing_water: true,
                pending_water: false,
                last_cold_round: None,
            };
            op.store(&mut data);
            // A broken stack pauses completion without releasing stored power
            // to a regulator that already knows this reactor will melt.
            data.insert(super::super::SLOTS[OUTPUT].into(), Tag::Int(7));
            assert!(save(&mut host, core, data));
            let mut data = data_at(&mut host, core).unwrap();
            let mut pass = if same_round {
                Pass::Peer { water: Some(ticks) }
            } else {
                Pass::First
            };
            let step = |host: &mut FakeHost, pass: &mut Pass| {
                host.transaction(|host, tx| {
                    poll_live(
                        &mut crate::network_runtime::EnergyHost(host),
                        tx,
                        level,
                        pos,
                        &NUCLEAR,
                        37,
                        false,
                        Deferred::new(1, generation, &NUCLEAR, 150),
                        pass,
                    )
                })
                .unwrap()
            };
            let blocked = step(&mut host, &mut pass);
            assert_eq!(blocked.hold_charge, !same_round);
            assert!(!blocked.melt && blocked.finished.is_none());
            assert_eq!(data_at(&mut host, core).unwrap(), data);
            let full = NEPTUNIUM.stack(&host, 64).unwrap();
            assert!(write_stack(&host, &mut data, OUTPUT, Some(full.clone())));
            assert!(save(&mut host, core, data));
            let done = step(&mut host, &mut pass);
            assert!(done.finished.is_some() && done.energy == 0);
            assert_eq!(done.melt, !same_round);
            assert_eq!(done.deferred.and_then(|effect| effect.finished_fuel), None);
            let data = data_at(&mut host, core).unwrap();
            assert!(FinalWater::read(&data) == FinalWater::Dry);
            assert_eq!(stack_in(&host, &data, OUTPUT), Some(full));
            assert!(removed_completion(&host, &NUCLEAR, &data).is_none());
            if same_round {
                let melt = step(&mut host, &mut Pass::First);
                assert!(
                    melt.melt
                        && melt.finished.is_none()
                        && melt.deferred.unwrap().finished_fuel.is_none()
                );
            }
        }
    }

    #[test]
    fn a_dry_live_result_supersedes_a_busy_final_sample_after_reload() {
        let mut data = Compound::from([(FINAL_WATER.into(), Tag::Int(2400))]);
        let mut next = Operation {
            fuel_index: 0,
            progress: 0,
            missing_water: false,
            pending_water: false,
            last_cold_round: None,
        };
        next.store(&mut data);
        assert!(FinalWater::read(&data) == FinalWater::Pending(2400));
        next.progress = 1;
        next.finish_water(false);
        next.store(&mut data);
        let residual = FinalWater::read(&data);
        assert!(residual == FinalWater::Clear);
        assert!(residual.due(Pass::First, Operation::load(&data, &NUCLEAR).unwrap()));
    }

    #[test]
    fn live_reactor_retries_only_the_unreadable_stage_without_burning_or_melting() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let level = host.level.level();
        let pos = [0, 64, 0];
        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR_REACTOR.id(),
            &toml::Table::new(),
            true,
        );
        let core = storage(level, pos, &NUCLEAR);
        let fuel = NUCLEAR.fuels[0];
        for (progress, bad_slot) in [
            (None, 0),
            (Some(COOLANT_DURATION - 1), COOLANT_SLOTS[0]),
            (Some(fuel.ticks), OUTPUT),
        ] {
            let mut data = Compound::new();
            if let Some(progress) = progress {
                Operation {
                    fuel_index: 0,
                    progress,
                    missing_water: false,
                    pending_water: false,
                    last_cold_round: None,
                }
                .store(&mut data);
            }
            data.insert(super::super::SLOTS[bad_slot].into(), Tag::Int(7));
            assert!(write_stack(&host, &mut data, 1, URANIUM.stack(&host, 2)));
            assert!(save(&mut host, core, data));
            let before = data_at(&mut host, core).unwrap();
            let result = host
                .transaction(|host, tx| poll(host, tx, level, pos, &NUCLEAR, 0, false))
                .unwrap();
            assert_eq!(result.energy, 0);
            assert!(!result.melt && result.deferred.is_none() && result.finished.is_none());
            assert_eq!(data_at(&mut host, core), Some(before));
        }
    }

    #[test]
    fn completed_uranium_grows_a_restored_neptunium_stack_once_in_a_saved_core() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let carrier = "minecraft:player_head";
        host.registries
            .resolve_items([Identifier::parse(carrier).unwrap()])
            .unwrap();
        host.registries
            .item_component(carrier, "minecraft:max_stack_size", Tag::Int(64));
        let level = host.level.level();
        let pos = [40, 64, 40];
        host.level.block_entity(pos);
        crate::network_runtime::Networks::default().bind_fixture_node(
            &mut host,
            level,
            pos,
            NUCLEAR.item.id(),
            &toml::Table::new(),
            true,
        );
        let core = storage(level, pos, &NUCLEAR);
        seed_nuclear_reactor(&mut host, level, pos, Some(2400), false);
        let mut data = data_at(&mut host, core).unwrap();
        let mut held = NEPTUNIUM.stack(&host, 63).unwrap();
        held.apply_components(&Compound::from([(
            "minecraft:max_stack_size".into(),
            Tag::Int(64),
        )]))
        .unwrap();
        assert!(write_stack(&host, &mut data, OUTPUT, Some(held.clone())));
        assert!(save(&mut host, core, data));
        host.level = mod_api::testing::FakeLevel::new("minecraft:overworld");
        held.grow(1).unwrap();
        for at in [24_000, 24_010] {
            let outcome = host.transaction(|host, _| {
                advance_cold(host, level, pos, &NUCLEAR, 0, 1, at, None)
            }).unwrap().unwrap();
            assert_eq!(outcome.finished.is_some(), at == 24_000);
            let current = data_at(&mut host, core).unwrap();
            assert_eq!(stack_in(&host, &current, OUTPUT), Some(held.clone()));
        }
    }

    #[test]
    fn restored_nether_star_stacks_accept_fuel_only_with_a_matching_stack_limit() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(STAR.material()).unwrap()])
            .unwrap();
        host.registries
            .item_component(STAR.material(), "minecraft:max_stack_size", Tag::Int(64));
        let incoming = STAR.stack(&host, 3).unwrap();
        let mut port = Compound::new();
        assert!(write_stack(&host, &mut port, 0, Some(incoming.clone())));
        for limit in [32, 64] {
            let mut core = Compound::new();
            let mut held = STAR.stack(&host, 31).unwrap();
            held.apply_components(&Compound::from([(
                "minecraft:max_stack_size".into(),
                Tag::Int(limit),
            )]))
            .unwrap();
            assert!(write_stack(&host, &mut core, 0, Some(held)));
            for slot in [1, 2] {
                assert!(write_stack(&host, &mut core, slot, STAR.stack(&host, 64)));
            }
            assert_eq!(
                restock_candidate(&host, &NETHER, &port, &core),
                (limit == 64).then(|| (0, incoming.clone()))
            );
        }
    }

    #[test]
    fn a_byproduct_cannot_merge_into_a_different_id_or_overwrite_unreadable_slots() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let product = NEPTUNIUM.stack(&host, 1).unwrap();
        let mut same_name = product.clone();
        same_name
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data(URANIUM.id()),
            )]))
            .unwrap();
        assert!(crate::output_chest::paper_can_stack(
            &host, &product, &same_name
        ));
        let mut extra_data = product.clone();
        extra_data
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([(
                    "PublicBukkitValues",
                    Tag::compound([
                        (crate::items::ID_KEY, Tag::String(NEPTUNIUM.id().into())),
                        ("other:marker", Tag::Byte(1)),
                    ]),
                )]),
            )]))
            .unwrap();
        assert!(NEPTUNIUM.matches(&host, &extra_data));
        let mut renamed = product.clone();
        renamed
            .apply_components(&Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Renamed".into()),
            )]))
            .unwrap();
        let mut data = Compound::new();
        for blocked in [
            same_name,
            extra_data,
            renamed,
            NEPTUNIUM.stack(&host, 64).unwrap(),
        ] {
            assert!(write_stack(&host, &mut data, OUTPUT, Some(blocked.clone())));
            assert_eq!(plan_push(&host, &data, OUTPUT, &product, 1), Ok(None));
            assert_eq!(stack_in(&host, &data, OUTPUT), Some(blocked));
        }
        data.insert(super::super::SLOTS[OUTPUT].into(), Tag::Int(17));
        assert!(plan_push(&host, &data, OUTPUT, &product, 1).is_err());
    }

    #[test]
    fn a_blocked_access_port_fuel_does_not_hide_the_next_fuel_that_fits() {
        use super::super::write_stack;

        let mut host = FakeHost::new();
        let carrier = "minecraft:player_head";
        host.registries
            .resolve_items([Identifier::parse(carrier).unwrap()])
            .unwrap();
        host.registries
            .item_component(carrier, "minecraft:max_stack_size", Tag::Int(64));
        let uranium = URANIUM.stack(&host, 16).unwrap();
        let neptunium = NEPTUNIUM.stack(&host, 3).unwrap();
        let mut incoming = Compound::new();
        assert!(write_stack(&host, &mut incoming, 0, Some(uranium.clone())));
        assert!(write_stack(
            &host,
            &mut incoming,
            1,
            Some(neptunium.clone())
        ));
        let mut stored = Compound::new();
        for (slot, count) in [63, 64, 64].into_iter().enumerate() {
            let stack = NEPTUNIUM.stack(&host, count).unwrap();
            assert!(write_stack(&host, &mut stored, slot, Some(stack)));
        }
        assert_eq!(
            restock_candidate(&host, &NUCLEAR, &incoming, &stored),
            Some((1, neptunium))
        );
        let full = NEPTUNIUM.stack(&host, 64).unwrap();
        assert!(write_stack(&host, &mut stored, 0, Some(full)));
        assert_eq!(restock_candidate(&host, &NUCLEAR, &incoming, &stored), None);
        assert!(write_stack(&host, &mut stored, 0, None));
        assert_eq!(
            restock_candidate(&host, &NUCLEAR, &incoming, &stored),
            Some((0, uranium))
        );
    }

    #[test]
    fn reactors_and_access_ports_restore_original_paper_slots() {
        for item in [NUCLEAR_REACTOR, NETHERSTAR_REACTOR, REACTOR_ACCESS_PORT] {
            let machine = ElectricMachine::for_item(item.id()).unwrap();
            assert_eq!(machine.menu_slots(), &[19, 28, 37, 25, 34, 43, 40]);
            assert!(machine.input_slot(5));
            assert!(!machine.input_slot(6));
        }
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        assert!(coolant(
            &host,
            &REACTOR_COLLANT_CELL.stack(&host, 1).unwrap()
        ));
        assert!(coolant(
            &host,
            &NETHER_ICE_COOLANT_CELL.stack(&host, 1).unwrap()
        ));
        assert!(!coolant(&host, &NEPTUNIUM.stack(&host, 1).unwrap()));
    }

    #[test]
    fn meltdown_observers_receive_only_an_explosion_for_partial_fuel_and_both_for_finished_fuel() {
        use crate::hand_machine::craft_tests::CraftHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let level = host.active_level;
        let pos = [31, 60, 17];
        let mut operation = Operation {
            fuel_index: 0,
            progress: NETHER.fuels[0].ticks - 1,
            missing_water: true,
            pending_water: false,
            last_cold_round: None,
        };
        publish_melt(
            &mut host,
            level,
            pos,
            &NETHER,
            finished_fuel(&NETHER, operation),
        );
        assert_eq!(host.notifications.len(), 1);
        assert_eq!(host.notifications[0].0, "slimefun:reactor_explode");
        assert_eq!(
            host.notifications[0].1,
            serde_json::json!({
                "dimension": "minecraft:overworld", "position": pos, "reactor": NETHER.item.id(),
            })
        );
        operation.progress += 1;
        publish_melt(
            &mut host,
            level,
            pos,
            &NETHER,
            finished_fuel(&NETHER, operation),
        );
        assert_eq!(host.notifications.len(), 3);
        assert_eq!(
            host.notifications[1].0,
            "slimefun:async_machine_operation_finish"
        );
        assert_eq!(host.notifications[1].1["machine"], NETHER.item.id());
        assert_eq!(
            host.notifications[1].1["total_ticks"],
            NETHER.fuels[0].ticks
        );
        assert_eq!(host.notifications[2], host.notifications[0]);
    }
}
