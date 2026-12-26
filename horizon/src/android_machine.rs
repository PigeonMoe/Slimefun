// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, BlockDropsEvent, BlockState,
    BlockUpdateFlags, Compound, Flow, Holder, Host, HostBlockStates, HostTransaction, ITEMS,
    Identifier, ItemDrop, ItemKey, ItemResource, ItemStack, LevelHost, LevelRef, PlayerRef,
    Registrar, ResourceHandler, ServerHost, Tag, Transaction,
};

use crate::{
    android_butchery::{Butchers, Target},
    android_fishing, android_mining,
    android_program::{self, Facing, Instruction, Script, Tier},
    android_woodcutting,
    factory::reactors::NEPTUNIUM,
    fuel_generators::BUCKET_OF_FUEL,
    heated_pressure::{BOOSTED_URANIUM, BUCKET_OF_OIL, URANIUM},
    item_action::edit_output,
    items::Kind,
    network_runtime::{paper_control_text, unwrap_list_item},
    random::Rolls,
};

pub(crate) type Position = [i32; 3];
pub(crate) const FUEL: usize = 6;
pub(crate) const PAPER_SLOTS: [usize; 7] = [20, 21, 22, 29, 30, 31, 43];
const WORLD_UPDATE: BlockUpdateFlags = BlockUpdateFlags::CLIENTS;
pub(crate) const DEVICE: &str = "minecraft:player_head";

struct PaperControl {
    profile: [i32; 4],
    texture: &'static str,
    title: &'static str,
    lore: Option<&'static str>,
}

// ProgrammableAndroid.newInstance adds these heads after the Paper menu preset
// is built. BlockMenu.save therefore writes them alongside the actual slots.
const PAPER_CONTROLS: [PaperControl; 3] = [
    PaperControl {
        profile: [2051923214, 1764440002, -1465804083, 1654626908],
        texture: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzRhZTI5NDIyZGI0MDQ3ZWZkYjliYWMyY2RhZTVhMDcxOWViNzcyZmNjYzg4YTY2ZDkxMjMyMGIzNDNjMzQxIn19fQ==",
        title: "§aStart/Continue",
        lore: None,
    },
    PaperControl {
        profile: [728422456, 1251750602, -1768418679, 1199211128],
        texture: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2Q3OGYyYjdlNWU3NTYzOWVhN2ZiNzk2YzM1ZDM2NGM0ZGYyOGI0MjQzZTY2Yjc2Mjc3YWFkY2Q2MjYxMzM3In19fQ==",
        title: "§bMemory Core",
        lore: Some("§8⇨ §7Click to open the Script Editor"),
    },
    PaperControl {
        profile: [-1430806123, 377108335, -2105106683, -1825080643],
        texture: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzE2MTM5ZmQxYzU2NTRlNTZlOWU0ZTJjOGJlN2ViMmJkNWI0OTlkNjMzNjE2NjYzZmVlZTk5Yjc0MzUyYWQ2NCJ9fX0=",
        title: "§4Pause",
        lore: None,
    },
];

#[derive(Clone)]
pub(crate) struct Machine {
    pub owner: u128,
    pub script: Script,
    pub paused: bool,
    pub index: usize,
    pub fuel: f32,
    pub facing: Facing,
    // These are vanilla-backed chest slots, keyed by their Paper menu indices on disk.
    slots: BTreeMap<usize, Compound>,
    imported: bool,
    inventory_imported: bool,
}

impl Machine {
    fn new(owner: u128, facing: Facing) -> Self {
        Self {
            owner,
            script: Script::default(),
            paused: true,
            index: 0,
            fuel: 0.0,
            facing,
            slots: BTreeMap::new(),
            imported: false,
            inventory_imported: false,
        }
    }

    fn encode(&self) -> Result<Compound, AttachmentError> {
        let nbt_slots = self
            .slots
            .iter()
            .map(|(&slot, value)| {
                (
                    PAPER_SLOTS[slot].to_string().as_str().into(),
                    Tag::Compound(value.clone()),
                )
            })
            .collect::<Compound>();
        Ok(Compound::from([
            (
                "owner".into(),
                Tag::String(format!("{:032x}", self.owner).as_str().into()),
            ),
            (
                "script".into(),
                Tag::String(self.script.source().as_str().into()),
            ),
            ("paused".into(), Tag::Byte(i8::from(self.paused))),
            (
                "index".into(),
                Tag::Int(i32::try_from(self.index).map_err(|_| AttachmentError::Decode)?),
            ),
            ("fuel".into(), Tag::Float(self.fuel.to_bits())),
            ("rotation".into(), Tag::String(self.facing.id().into())),
            ("slots".into(), Tag::Compound(nbt_slots)),
            ("paper".into(), Tag::Byte(i8::from(self.imported))),
            (
                "paper_inventory".into(),
                Tag::Byte(i8::from(self.inventory_imported)),
            ),
        ]))
    }

    fn decode(data: &Compound) -> Result<Self, AttachmentError> {
        let integer = |key: &str| match data.get(&key.into()) {
            Some(Tag::Int(value)) => usize::try_from(*value).ok(),
            _ => None,
        };
        let string = |key: &str| match data.get(&key.into()) {
            Some(Tag::String(value)) => value.to_string().ok(),
            _ => None,
        };
        let flag = |key: &str| match data.get(&key.into()) {
            Some(Tag::Byte(0)) => Some(false),
            Some(Tag::Byte(1)) => Some(true),
            _ => None,
        };
        let invalid = AttachmentError::Decode;
        let mut state = Machine::new(
            crate::network_runtime::parse_uuid(&string("owner").ok_or(invalid)?).ok_or(invalid)?,
            Facing::from_id(&string("rotation").ok_or(invalid)?).ok_or(invalid)?,
        );
        state.script = Script::parse(&string("script").ok_or(invalid)?).ok_or(invalid)?;
        state.index = integer("index").ok_or(invalid)?;
        state.paused = flag("paused").ok_or(invalid)?;
        state.imported = flag("paper").ok_or(invalid)?;
        state.inventory_imported = if data.contains_key(&"paper_inventory".into()) {
            flag("paper_inventory").ok_or(invalid)?
        } else {
            // Old Android attachments could import the script and the slots
            // together. Treat those files as already consumed to avoid refilling.
            state.imported
        };
        state.fuel = match data.get(&"fuel".into()) {
            Some(Tag::Float(raw)) if f32::from_bits(*raw).is_finite() => f32::from_bits(*raw),
            _ => return Err(invalid),
        };
        let Some(Tag::Compound(saved)) = data.get(&"slots".into()) else {
            return Err(invalid);
        };
        for (index, slot) in PAPER_SLOTS.iter().enumerate() {
            if let Some(value) = saved.get(&slot.to_string().as_str().into()) {
                let Tag::Compound(value) = value else {
                    return Err(invalid);
                };
                state.slots.insert(index, value.clone());
            }
        }
        Ok(state)
    }
}

static MACHINE: AttachmentType<Machine> = AttachmentType {
    namespace: "slimefun",
    name: "programmable_android",
    default: || Machine::new(0, Facing::North),
    codec: Some(AttachmentCodec {
        encode: Machine::encode,
        decode: Machine::decode,
    }),
    copy_on_death: false,
    sync: false,
};

pub(crate) fn data(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> Option<Machine> {
    (level.in_place(host) && host.block_entity(level, pos).is_some()).then_some(())?;
    MACHINE
        .get_existing(host, Holder::BlockEntity(pos))
        .ok()
        .flatten()
}

pub(crate) fn save(host: &mut dyn ServerHost, pos: Position, machine: Machine) -> bool {
    MACHINE.set(host, Holder::BlockEntity(pos), machine).is_ok()
}

pub(crate) fn init(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    player: PlayerRef,
) -> bool {
    let facing = player
        .entity()
        .direction(host)
        .and_then(Facing::from_id)
        .unwrap_or(Facing::North)
        .turned(2);
    if !level.in_place(host)
        || !level
            .block(host, pos)
            .is_some_and(|block| block.id(host) == DEVICE)
        || !save(host, pos, Machine::new(player.uuid(), facing))
    {
        return false;
    }
    turn(host, level, pos, facing);
    true
}

fn legacy(metadata: &toml::Table) -> Result<Machine, &'static str> {
    let field = |name| metadata.get(name).and_then(toml::Value::as_str);
    let owner = field("owner")
        .and_then(crate::network_runtime::parse_uuid)
        .ok_or("Invalid Paper Android owner.")?;
    let facing = Facing::from_id(field("rotation").unwrap_or("NORTH"))
        .ok_or("Invalid Paper Android rotation.")?;
    let mut state = Machine::new(owner, facing);
    if let Some(source) = field("script") {
        state.script = Script::parse(source).ok_or("Invalid Paper Android script.")?;
    }
    if let Some(index) = field("index") {
        state.index = index
            .parse::<usize>()
            .map_err(|_| "Invalid Paper Android instruction index.")?;
    }
    state.fuel = field("fuel")
        .unwrap_or("0")
        .parse::<f32>()
        .ok()
        .filter(|fuel| fuel.is_finite())
        .ok_or("Invalid Paper Android fuel.")?;
    state.paused = match field("paused") {
        None | Some("true") => true,
        Some("false") => false,
        _ => return Err("Invalid Paper Android paused state."),
    };
    state.imported = true;
    Ok(state)
}

fn paper_slots(
    host: &dyn Host,
    items: BTreeMap<u32, ItemStack>,
) -> Result<BTreeMap<usize, Compound>, &'static str> {
    let mut saved = BTreeMap::new();
    for (slot, stack) in items {
        if let Some(index) = PAPER_SLOTS.iter().position(|&value| value as u32 == slot) {
            let encoded = stack
                .to_nbt(host)
                .ok_or("Could not encode a Paper Android item.")?;
            saved.insert(index, encoded);
        } else if !is_paper_control(host, slot, &stack) {
            return Err("Paper Android archive has an item outside its inventory slots.");
        }
    }
    Ok(saved)
}

pub(crate) fn is_paper_control(host: &dyn Host, slot: u32, stack: &ItemStack) -> bool {
    let Some(control) = slot
        .checked_sub(15)
        .and_then(|index| PAPER_CONTROLS.get(index as usize))
    else {
        return false;
    };
    if stack.count() != 1 || stack.damage_component().is_some() || stack.item().id(host) != DEVICE {
        return false;
    }
    let Some(parts) = stack.components().map(|components| components.as_nbt()) else {
        return false;
    };
    let Some(Tag::Compound(profile)) = parts.get(&"minecraft:profile".into()) else {
        return false;
    };
    let expected_property = Tag::compound([
        ("name", Tag::String("textures".into())),
        ("value", Tag::String(control.texture.into())),
    ]);
    if profile.len() != 2 + usize::from(profile.contains_key(&"name".into()))
        || profile
            .get(&"name".into())
            .is_some_and(|name| name != &Tag::String("".into()))
        || !matches!(profile.get(&"id".into()), Some(Tag::IntArray(id)) if id.as_slice() == control.profile)
        || !matches!(profile.get(&"properties".into()), Some(Tag::List(properties)) if properties.as_slice() == [expected_property])
        || parts
            .get(&"minecraft:custom_name".into())
            .and_then(paper_control_text)
            .as_deref()
            != Some(control.title)
    {
        return false;
    }
    match (control.lore, parts.get(&"minecraft:lore".into())) {
        (None, None) => parts.len() == 2,
        (Some(expected), Some(Tag::List(lore))) => {
            parts.len() == 3
                && matches!(lore.as_slice(), [blank, hint]
                    if paper_control_text(unwrap_list_item(blank)).as_deref() == Some("")
                        && paper_control_text(unwrap_list_item(hint)).as_deref() == Some(expected))
        }
        _ => false,
    }
}

pub(crate) fn restore_paper(
    host: &mut dyn ServerHost,
    pos: Position,
    metadata: &toml::Table,
    items: Option<BTreeMap<u32, ItemStack>>,
) -> Result<(), String> {
    let existing = MACHINE
        .get_existing(host, Holder::BlockEntity(pos))
        .map_err(|_| "Could not read the existing Android state.")?;
    let state = match existing {
        Some(state) if state.imported => {
            return match items {
                Some(items) => install_inventory(host, pos, state, items),
                None => Ok(()),
            };
        }
        Some(_) => return Err("That Android already has a native owner and script.".into()),
        None => legacy(metadata)?,
    };
    if let Some(items) = items {
        return install_inventory(host, pos, state, items);
    }
    save(host, pos, state)
        .then_some(())
        .ok_or("Could not save the Paper Android configuration.".into())
}

pub(crate) fn restore_installed_inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    items: BTreeMap<u32, ItemStack>,
) -> Result<(), String> {
    let state = data(host, level, pos).ok_or("Could not read the existing Android state.")?;
    install_inventory(host, pos, state, items)
}

fn install_inventory(
    host: &mut dyn ServerHost,
    pos: Position,
    mut state: Machine,
    items: BTreeMap<u32, ItemStack>,
) -> Result<(), String> {
    let slots = paper_slots(host, items)?;
    if state.inventory_imported {
        return Ok(());
    }
    if !state.slots.is_empty() {
        return Err("The existing Android already contains items.".into());
    }
    state.slots = slots;
    state.inventory_imported = true;
    save(host, pos, state)
        .then_some(())
        .ok_or("Could not save the Paper Android inventory.".into())
}

pub(crate) fn drop_items(level: &dyn LevelHost, event: &mut BlockDropsEvent<'_>) {
    let Some(entity) = event.block_entity else {
        return;
    };
    let Some(saved) = level.block_entity_saved_attachment(entity, MACHINE.namespace, MACHINE.name)
    else {
        return;
    };
    let Ok(machine) = Machine::decode(&saved) else {
        return;
    };
    let position = [event.pos.x, event.pos.y, event.pos.z].map(|axis| f64::from(axis) + 0.5);
    for value in machine.slots.values() {
        if let Some(stack) =
            crate::network_runtime::read_stack(value, |key| level.item_key_by_name(key))
        {
            event
                .drops
                .push(ItemDrop::new(stack, position, [0.0, 0.2, 0.0], 10));
        }
    }
}

pub(crate) fn slot(host: &dyn Host, data: &Machine, index: usize) -> Option<ItemStack> {
    ItemStack::from_nbt(host, data.slots.get(&index)?)
}

fn replace_slot(
    host: &dyn Host,
    data: &mut Machine,
    index: usize,
    value: Option<ItemStack>,
) -> Option<()> {
    if let Some(value) = value {
        data.slots.insert(index, value.to_nbt(host)?);
    } else {
        data.slots.remove(&index);
    }
    Some(())
}

pub(crate) fn swap_menu_slot(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    owner: u128,
    index: usize,
    swap: crate::menu_swap::StorageSwap<'_>,
) -> Result<Option<ItemStack>, ()> {
    if index >= PAPER_SLOTS.len() {
        return Err(());
    }
    let mut machine = data(host, level, pos)
        .filter(|machine| machine.owner == owner)
        .ok_or(())?;
    // An unavailable item from an older save is occupied, not an empty slot.
    let previous = machine
        .slots
        .get(&index)
        .map(|saved| ItemStack::from_nbt(host, saved).ok_or(()))
        .transpose()?;
    // Paper accepts ordinary stacks in slot 43. Only consumeFuel decides
    // whether they actually power the Android. Output slots are take-only.
    let incoming = swap.checked_incoming(host, previous.as_ref())?;
    if incoming.as_ref().is_some_and(|stack| {
        index != FUEL || stack.count() > crate::factory::max_stack(host, &ItemResource::of(stack))
    }) {
        return Err(());
    }
    replace_slot(host, &mut machine, index, incoming).ok_or(())?;
    save(host, pos, machine).then_some(previous).ok_or(())
}

struct Store {
    level: LevelRef,
    position: Position,
    accessible: bool,
}

impl ResourceHandler<ItemResource> for Store {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        if self.accessible {
            PAPER_SLOTS.len()
        } else {
            0
        }
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        self.stack(host, index)
            .map(|stack| ItemResource::of(&stack))
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        self.stack(host, index).map_or(0, |stack| stack.count())
    }

    fn capacity(&self, host: &mut dyn ServerHost, index: usize, resource: &ItemResource) -> u32 {
        if index < self.size(host) {
            crate::factory::max_stack(host, resource)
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
        self.insert_matching(host, index, resource, amount, |_, held| {
            resource.matches(held).then_some(u32::MAX)
        })
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        if index >= self.size(host) {
            return 0;
        }
        let Some(mut state) = data(host, self.level, self.position) else {
            return 0;
        };
        let Some(stack) = slot(host, &state, index).filter(|stack| resource.matches(stack)) else {
            return 0;
        };
        let amount = amount.min(stack.count());
        if amount > 0
            && replace_slot(host, &mut state, index, stack.shrink(amount)).is_some()
            && save(host, self.position, state)
        {
            amount
        } else {
            0
        }
    }
}

impl Store {
    fn insert_matching(
        &self,
        host: &mut dyn ServerHost,
        index: usize,
        resource: &ItemResource,
        amount: u32,
        merge_limit: impl FnOnce(&dyn ServerHost, &ItemStack) -> Option<u32>,
    ) -> u32 {
        let mut capacity = self.capacity(host, index, resource);
        if capacity == 0 {
            return 0;
        }
        let Some(mut state) = data(host, self.level, self.position) else {
            return 0;
        };
        let held = match slot(host, &state, index) {
            Some(stack) => {
                let Some(limit) = merge_limit(host, &stack) else {
                    return 0;
                };
                capacity = capacity.min(limit);
                stack.count()
            }
            None if !state.slots.contains_key(&index) => 0,
            _ => return 0,
        };
        let amount = amount.min(capacity.saturating_sub(held));
        if amount == 0 {
            return 0;
        }
        let Some(updated) = resource.to_stack(held + amount) else {
            return 0;
        };
        if replace_slot(host, &mut state, index, Some(updated)).is_some()
            && save(host, self.position, state)
        {
            amount
        } else {
            0
        }
    }

    fn stack(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemStack> {
        if index >= self.size(host) {
            return None;
        }
        let state = data(host, self.level, self.position)?;
        slot(host, &state, index)
    }
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let skull = registrar.block_key(DEVICE);
    registrar.block_capability_before_game(&ITEMS, &skull, |level, _, _, _, entity, offer| {
        let Some(entity) = entity else { return };
        if level.block_entity_saved_attachment(entity, MACHINE.namespace, MACHINE.name)
            .is_some_and(|saved| Machine::decode(&saved).is_ok())
        {
            offer.offer(|_, at| Box::new(Store {
                level: at.level,
                position: at.pos,
                accessible: at.side.is_none(),
            }));
        }
    });
}

const SOLID_FUELS: &[(Kind, u32)] = &[
    (Kind::Vanilla("minecraft:coal_block"), 80),
    (Kind::Vanilla("minecraft:blaze_rod"), 45),
    (Kind::Vanilla("minecraft:dried_kelp_block"), 70),
    (Kind::Vanilla("minecraft:coal"), 8),
    (Kind::Vanilla("minecraft:charcoal"), 8),
    (Kind::Vanilla("minecraft:bamboo"), 1),
];

const LIQUID_FUELS: &[(Kind, u32)] = &[
    (Kind::Vanilla("minecraft:lava_bucket"), 100),
    (BUCKET_OF_OIL, 200),
    (BUCKET_OF_FUEL, 500),
];

const NUCLEAR_FUELS: &[(Kind, u32)] =
    &[(URANIUM, 2500), (NEPTUNIUM, 1200), (BOOSTED_URANIUM, 3000)];

fn fixed_fuels(tier: Tier) -> &'static [(Kind, u32)] {
    match tier {
        Tier::Solid => SOLID_FUELS,
        Tier::Liquid => LIQUID_FUELS,
        Tier::Nuclear => NUCLEAR_FUELS,
    }
}

/// Paper copies block-tag fuels and the item-tag fishing table at construction.
/// Both lists survive data pack reloads until the next server start.
#[derive(Default)]
pub(crate) struct Recipes {
    wood: Vec<(ItemKey, u32)>,
    fish: Vec<ItemKey>,
}

impl Recipes {
    pub(crate) fn register(host: &dyn Host) -> Self {
        let tags = host.tags();
        let key = |name| tags.key(&Identifier::parse(name).ok()?);
        let mut wood = Vec::new();
        for (tag, seconds) in [("minecraft:logs", 2), ("minecraft:planks", 1)] {
            let Some(blocks) = key(tag).and_then(|key| tags.blocks(key)) else {
                continue;
            };
            wood.extend(blocks.into_iter().filter_map(|block| {
                let item = host.item_key(&Identifier::parse(&block.id(host)).ok()?)?;
                Some((item, seconds))
            }));
        }
        let fish = key("minecraft:fishes")
            .and_then(|key| tags.items(key))
            .unwrap_or_default();
        Self { wood, fish }
    }

    // The guide lists every registration with its own burn time. When burning
    // overlapping fuels, the first matching registration wins.
    pub(crate) fn display(&self, host: &dyn Host, tier: Tier) -> Vec<(ItemStack, u32)> {
        let mut fuels: Vec<_> = fixed_fuels(tier)
            .iter()
            .filter_map(|&(kind, seconds)| Some((kind.stack(host, 1)?, seconds)))
            .collect();
        if tier == Tier::Solid {
            fuels.extend(
                self.wood
                    .iter()
                    .map(|&(key, seconds)| (ItemStack::of(key), seconds)),
            );
        }
        fuels
    }

    fn fuel_ticks(&self, host: &dyn ServerHost, tier: Tier, stack: &ItemStack) -> Option<u32> {
        // Paper registers seconds but stores the remaining Slimefun ticks.
        let seconds = if tier == Tier::Solid {
            if !crate::auto_crafter::plain_ingredient(host, stack) {
                return None;
            }
            let id = stack.item().id(host);
            SOLID_FUELS
                .iter()
                .find(|(kind, _)| kind.material() == id)
                .map(|&(_, seconds)| seconds)
                .or_else(|| {
                    self.wood
                        .iter()
                        .find(|(key, _)| *key == stack.item())
                        .map(|&(_, seconds)| seconds)
                })?
        } else {
            fixed_fuels(tier)
                .iter()
                .find(|(kind, _)| matches_fuel(host, *kind, stack))?
                .1
        };
        Some(seconds * 2)
    }
}

#[cfg(test)]
pub(crate) fn fuel_ticks(host: &dyn ServerHost, tier: Tier, stack: &ItemStack) -> Option<u32> {
    Recipes::register(host).fuel_ticks(host, tier, stack)
}

// Paper compares effective item meta. A component equal to the material's
// default can be written explicitly in a restored stack.
pub(crate) fn matches_fuel_template(host: &dyn Host, fuel: Kind, stack: &ItemStack) -> bool {
    match fuel {
        Kind::Vanilla(id) => {
            stack.item().id(host) == id && crate::auto_crafter::plain_ingredient(host, stack)
        }
        _ => fuel.matches(host, stack),
    }
}

pub(crate) fn matches_fuel(host: &dyn ServerHost, fuel: Kind, stack: &ItemStack) -> bool {
    if matches!(fuel, Kind::Vanilla(_)) {
        return matches_fuel_template(host, fuel, stack);
    }
    // MachineFuel.test uses SlimefunUtils.isItemSimilar with lore enabled.
    // This also recognizes a legacy radioactive fuel with no modern item ID.
    if !matches!(
        fuel.id(),
        "BUCKET_OF_OIL" | "BUCKET_OF_FUEL" | "REACTOR_COLLANT_CELL" | "NETHER_ICE_COOLANT_CELL"
    ) {
        return fuel.matches_ingredient(host, stack);
    }
    matches_head(host, fuel, stack)
}

// Only these recipes accept untagged Paper heads. Shared skins (e.g. cans)
// still need the matching display name and complete ingredient lore.
pub(crate) fn matches_head(host: &dyn ServerHost, kind: Kind, stack: &ItemStack) -> bool {
    if kind.matches(host, stack) {
        return true;
    }
    let supported = matches!(
        kind.id(),
        "CAN"
            | "BUCKET_OF_OIL"
            | "BUCKET_OF_FUEL"
            | "REACTOR_COLLANT_CELL"
            | "NETHER_ICE_COOLANT_CELL"
            | "URANIUM"
            | "PLUTONIUM"
    ) || kind.id().starts_with("ORGANIC_FOOD_");
    if !supported || stack.item().id(host) != DEVICE {
        return false;
    }
    let Some(parts) = stack.components().map(|patch| patch.as_nbt()) else {
        return false;
    };
    if parts
        .get(&"minecraft:custom_data".into())
        .and_then(|data| data.get("PublicBukkitValues"))
        .and_then(|data| data.get(crate::items::ID_KEY))
        .is_some()
    {
        return false;
    }
    let Some(properties) = parts
        .get(&"minecraft:profile".into())
        .and_then(|profile| profile.get("properties"))
    else {
        return false;
    };
    let Some(template) = kind.guide_stack(host, 1, crate::guide::Language::ENGLISH) else {
        return false;
    };
    let expected = template
        .components()
        .and_then(|patch| patch.as_nbt().get(&"minecraft:profile".into()))
        .and_then(|profile| profile.get("properties"));
    (expected == Some(properties) || paper_head_properties(kind).as_ref() == Some(properties))
        && crate::network_runtime::paper_item_similar(host, stack, &template, true)
}

// SlimefunItemStack.getTexture encodes HeadTexture hashes with http. Derive
// that exact alternate property from our trusted https texture, never by
// normalizing arbitrary saved properties or changing the resident stack.
fn paper_head_properties(kind: Kind) -> Option<Tag> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let Kind::Slimefun(item) = kind else {
        return None;
    };
    let bytes = STANDARD.decode(item.texture.as_ref()?.value).ok()?;
    let skin = std::str::from_utf8(&bytes).ok()?;
    let value = STANDARD.encode(skin.replacen("https://", "http://", 1));
    Some(Tag::List(vec![Tag::compound([
        ("name", Tag::String("textures".into())),
        ("value", Tag::String(value.as_str().into())),
    ])]))
}

// DirtyChestMenu.pushItem compares displayed names and lore and grows the
// resident stack. An imported Paper component may encode the same text another
// way. Still require exact identity for custom data, contents and other payloads.
fn output_matches(host: &dyn ServerHost, incoming: &ItemStack, held: &ItemStack) -> bool {
    crate::items::same_stack_components(host, incoming, held, &[])
        || (crate::items::same_stack_components(
            host,
            incoming,
            held,
            &["minecraft:custom_name", "minecraft:lore"],
        ) && crate::output_chest::paper_can_stack(host, incoming, held))
}

/// Insert as much of the output as Paper would accept, in menu order.
pub(crate) fn push(host: &dyn ServerHost, machine: &mut Machine, stack: ItemStack) -> u32 {
    let resource = ItemResource::of(&stack);
    let capacity = crate::factory::max_stack(host, &resource);
    let mut left = stack.count();
    for index in 0..FUEL {
        let resident = slot(host, machine, index);
        let held = match resident.as_ref() {
            Some(held) if output_matches(host, &stack, held) => held.count(),
            Some(_) => continue,
            // Keep an occupied Paper slot intact if its item is unavailable.
            None if machine.slots.contains_key(&index) => continue,
            None => 0,
        };
        let amount = left.min(capacity.saturating_sub(held));
        if amount == 0 {
            continue;
        }
        let mut updated = resident.unwrap_or_else(|| stack.clone());
        if updated.set_count(held + amount).is_ok()
            && replace_slot(host, machine, index, Some(updated)).is_some()
        {
            left -= amount;
        }
        if left == 0 {
            break;
        }
    }
    stack.count() - left
}

fn refill(
    host: &dyn ServerHost,
    tier: Tier,
    machine: &mut Machine,
    recipes: &Recipes,
) -> Option<()> {
    let stack = slot(host, machine, FUEL)?;
    machine.fuel = recipes.fuel_ticks(host, tier, &stack)? as f32;
    replace_slot(host, machine, FUEL, stack.shrink(1))?;
    if tier == Tier::Liquid {
        let empty = Kind::Vanilla("minecraft:bucket").stack(host, 1)?;
        // Paper still refuels when all output slots are full.
        push(host, machine, empty);
    }
    Some(())
}

pub(crate) fn tick(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    item: &str,
    rolls: &Rolls,
    generators: android_mining::GeneratorMode,
    butchers: &Butchers,
    recipes: &Recipes,
) -> Option<Movement> {
    let mode = android_program::mode(item)?;
    let tier = mode.tier();
    let mut state = data(host, level, pos)?;
    if state.paused {
        return None;
    }
    if state.fuel < 0.001 {
        refill(host, tier, &mut state, recipes)?;
        save(host, pos, state);
        return None;
    }

    let step = state.script.advance(mode, state.index);
    state.fuel -= 1.0;
    if let Some((instruction, index)) = step
        && instruction != Instruction::ChopTree
    {
        state.index = index;
    }
    let owner = state.owner;
    let facing = state.facing;
    if !save(host, pos, state) {
        return None;
    }
    let (instruction, next) = step?;
    match instruction {
        Instruction::TurnLeft => turn(host, level, pos, facing.turned(-1)),
        Instruction::TurnRight => turn(host, level, pos, facing.turned(1)),
        Instruction::DigUp
        | Instruction::DigForward
        | Instruction::DigDown
        | Instruction::MoveAndDigUp
        | Instruction::MoveAndDigForward
        | Instruction::MoveAndDigDown => {
            let direction = match instruction {
                Instruction::DigUp | Instruction::MoveAndDigUp => [0, 1, 0],
                Instruction::DigDown | Instruction::MoveAndDigDown => [0, -1, 0],
                _ => facing.offset(),
            };
            let target = offset(pos, direction)?;
            let outcome = android_mining::dig(host, level, pos, target, item, owner, generators);
            if outcome == Flow::Continue
                && matches!(
                    instruction,
                    Instruction::MoveAndDigUp
                        | Instruction::MoveAndDigForward
                        | Instruction::MoveAndDigDown
                )
            {
                return Some(Movement {
                    from: pos,
                    to: target,
                    rotation: facing.skull_rotation(),
                });
            }
        }
        Instruction::CatchFish => {
            android_fishing::fish(host, level, pos, tier, rolls, &recipes.fish);
        }
        Instruction::AttackMobsAnimals
        | Instruction::AttackMobs
        | Instruction::AttackAnimals
        | Instruction::AttackAnimalsAdult => {
            let target = match instruction {
                Instruction::AttackMobs => Target::Monsters,
                Instruction::AttackAnimals => Target::Animals,
                Instruction::AttackAnimalsAdult => Target::AdultAnimals,
                _ => Target::All,
            };
            butchers.attack(host, level, pos, facing, tier, target);
        }
        Instruction::ChopTree => {
            let target = offset(pos, facing.offset())?;
            if android_woodcutting::chop(host, level, pos, target, owner)
                && let Some(mut state) = data(host, level, pos)
            {
                state.index = next;
                save(host, pos, state);
            }
        }
        Instruction::FarmForward
        | Instruction::FarmDown
        | Instruction::FarmExoticForward
        | Instruction::FarmExoticDown => {
            let direction = if matches!(
                instruction,
                Instruction::FarmDown | Instruction::FarmExoticDown
            ) {
                [0, -1, 0]
            } else {
                facing.offset()
            };
            let advanced = matches!(
                instruction,
                Instruction::FarmExoticForward | Instruction::FarmExoticDown
            );
            harvest(
                host,
                level,
                pos,
                offset(pos, direction)?,
                (item, owner),
                advanced,
                rolls,
            );
        }
        Instruction::GoForward | Instruction::GoUp | Instruction::GoDown => {
            let direction = match instruction {
                Instruction::GoUp => [0, 1, 0],
                Instruction::GoDown => [0, -1, 0],
                _ => facing.offset(),
            };
            return Some(Movement {
                from: pos,
                to: offset(pos, direction)?,
                rotation: facing.skull_rotation(),
            });
        }
        Instruction::InterfaceItems => {
            interface_items(host, level, pos, offset(pos, facing.offset())?)
        }
        Instruction::InterfaceFuel => {
            interface_fuel(host, level, pos, offset(pos, facing.offset())?)
        }
        Instruction::Start | Instruction::Wait | Instruction::Repeat => {}
    }
    None
}

pub(crate) struct Movement {
    pub from: Position,
    pub to: Position,
    pub rotation: u8,
}

pub(crate) fn offset([x, y, z]: Position, [dx, dy, dz]: Position) -> Option<Position> {
    Some([x.checked_add(dx)?, y.checked_add(dy)?, z.checked_add(dz)?])
}

fn turn(host: &mut dyn ServerHost, level: LevelRef, pos: Position, facing: Facing) {
    let Some(mut state) = data(host, level, pos) else {
        return;
    };
    let Some(old) = level.block_state(host, pos) else {
        return;
    };
    let Ok(block) = old.with(
        &host.block_states(),
        "rotation",
        &facing.skull_rotation().to_string(),
    ) else {
        return;
    };
    state.facing = facing;
    let _ = host.transaction(|host, _| {
        if !save(host, pos, state) || level.block_state(host, pos) != Some(old) {
            return Err(());
        }
        if block != old
            && !level
                .set_block(host, pos, block, WORLD_UPDATE)
                .map_err(|_| ())?
        {
            return Err(());
        }
        Ok(())
    });
}

fn crop(id: &str) -> Option<(&'static str, u32)> {
    Some(match id {
        "minecraft:wheat" => ("minecraft:wheat", 2),
        "minecraft:potatoes" => ("minecraft:potato", 3),
        "minecraft:carrots" => ("minecraft:carrot", 3),
        "minecraft:beetroots" => ("minecraft:beetroot", 3),
        "minecraft:cocoa" => ("minecraft:cocoa_beans", 3),
        "minecraft:nether_wart" => ("minecraft:nether_wart", 3),
        "minecraft:sweet_berry_bush" => ("minecraft:sweet_berries", 3),
        _ => return None,
    })
}

pub(crate) fn inside_border(host: &dyn Host, level: LevelRef, [x, _, z]: Position) -> bool {
    level
        .world_border(host)
        .is_some_and(|[left, front, right, back]| {
            f64::from(x) + 1.0 > left
                && f64::from(x) < right
                && f64::from(z) + 1.0 > front
                && f64::from(z) < back
        })
}

fn crop_drop(
    host: &dyn Host,
    level: LevelRef,
    old: BlockState,
    block: &str,
    rolls: &Rolls,
) -> Option<ItemStack> {
    let (drop, kinds) = crop(block)?;
    let metadata = host.block_states();
    let age = old.property(&metadata, "age").ok()??.parse::<u32>().ok()?;
    if old
        .with(&metadata, "age", &age.checked_add(1)?.to_string())
        .is_ok()
    {
        return None;
    }
    let count = rolls.next(host, level, kinds)? + 1;
    Kind::Vanilla(drop).stack(host, count)
}

fn harvest(
    host: &mut dyn ServerHost,
    level: LevelRef,
    from: Position,
    target: Position,
    (item, owner): (&str, u128),
    advanced: bool,
    rolls: &Rolls,
) {
    if !inside_border(host, level, target) {
        return;
    }
    let Some(old) = level.block_state(host, target) else {
        return;
    };
    if !level.allow_device_placement(host, owner, target) {
        return;
    }
    let Some(dimension) = level.dimension().id(host) else {
        return;
    };
    let block = old.block().id(host);
    let proposed = crop_drop(host, level, old, &block, rolls);
    let context = serde_json::json!({
        "dimension": dimension,
        "android": {
            "item": item,
            "position": from,
            "owner": crate::pm_profile::uuid_string(owner),
        },
        "target": {"block": block, "position": target},
        "advanced": advanced,
    });
    let Some(Some(drop)) = edit_output(host, "slimefun:android_farm", context, proposed.as_ref()) else {
        return;
    };
    let planted = old
        .with(&host.block_states(), "age", "0")
        .ok()
        .filter(|&new| new != old);
    let count = drop.count();
    let result = host.transaction(|host, _| {
        if level.block_state(host, target) != Some(old) {
            return Err(());
        }
        let mut state = data(host, level, from).ok_or(())?;
        let inserted = push(host, &mut state, drop);
        if inserted != 0 && !save(host, from, state) {
            return Err(());
        }
        if inserted != count {
            // Paper keeps the inserted portion and only leaves the crop untouched.
            return Ok(false);
        }
        if let Some(planted) = planted
            && !level
                .set_block(
                    host,
                    target,
                    planted,
                    BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS,
                )
                .map_err(|_| ())?
        {
            return Err(());
        }
        Ok(true)
    });
    if result == Ok(true) {
        let _ = level.block_break_effect(host, target, old);
    }
}

pub(crate) fn blocks_interface_dispense(host: &dyn Host, level: LevelRef, pos: Position) -> bool {
    // Paper skips the interface's dispense handler for a hopper directly below
    // the dispenser, regardless of which way the dispenser faces.
    crate::network_runtime::saved_android_interface(host, level, pos)
        && level
            .block(host, pos)
            .is_some_and(|block| block.id(host) == "minecraft:dispenser")
        && !offset(pos, [0, -1, 0])
            .and_then(|below| level.block(host, below))
            .is_some_and(|block| block.id(host) == "minecraft:hopper")
}

fn interface_items(host: &mut dyn ServerHost, level: LevelRef, from: Position, target: Position) {
    if !crate::network_runtime::android_interface_at(host, level, target, "ANDROID_INTERFACE_ITEMS")
    {
        return;
    }
    let Some(destination) = level.capability(host, &ITEMS, target, None) else {
        return;
    };
    let store = Store {
        level,
        position: from,
        accessible: true,
    };
    for index in 0..FUEL {
        let Some(stack) = store.stack(host, index) else {
            continue;
        };
        if !level.allow_inventory_transfer(host, from, target, &stack) {
            continue;
        }
        let resource = ItemResource::of(&stack);
        let _ = host.transaction(|host, tx| {
            let mut left = stack.count();
            for occupied in [true, false] {
                for slot in 0..destination.size(host) {
                    if (destination.amount(host, slot) != 0) == occupied {
                        left -= destination.insert(host, tx, slot, &resource, left);
                        if left == 0 {
                            break;
                        }
                    }
                }
            }
            let amount = stack.count() - left;
            (store.extract(host, tx, index, &resource, amount) == amount)
                .then_some(())
                .ok_or(())
        });
    }
}

fn interface_fuel(host: &mut dyn ServerHost, level: LevelRef, to: Position, source: Position) {
    if !crate::network_runtime::android_interface_at(host, level, source, "ANDROID_INTERFACE_FUEL")
    {
        return;
    }
    let Some(input) = level.capability(host, &ITEMS, source, None) else {
        return;
    };
    let store = Store {
        level,
        position: to,
        accessible: true,
    };
    for index in 0..input.size(host) {
        let Some(resource) = input.resource(host, index) else {
            continue;
        };
        let amount = input.amount(host, index);
        let Some(stack) = resource.to_stack(amount) else {
            continue;
        };
        if !level.allow_inventory_transfer(host, source, to, &stack) {
            continue;
        }
        pull_fuel(host, &store, &input, index, &stack);
    }
}

fn pull_fuel(
    host: &mut dyn ServerHost,
    store: &Store,
    input: &mod_api::Capability<dyn ResourceHandler<ItemResource>>,
    index: usize,
    incoming: &ItemStack,
) -> u32 {
    let resource = ItemResource::of(incoming);
    host.transaction(|host, tx| {
        // ProgrammableAndroid.insertFuel compares new fuel first, ignoring
        // amount, and rebuilds the combined stack from the incoming metadata.
        let moved = store.insert_matching(host, FUEL, &resource, incoming.count(), |host, held| {
            crate::network_runtime::paper_item_similar(host, incoming, held, true)
                .then(|| host.max_stack_size(incoming.item()))
                .flatten()
        });
        (moved > 0 && input.extract(host, tx, index, &resource, moved) == moved)
            .then_some(moved)
            .ok_or(())
    })
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        __private::{
            game::{BackendMutRefOf, BackendRefOf},
            parts_installation::block_key,
        },
        AttachmentStore, Backend, BackendMut, BackendMutRef, BackendRef, BlockEntityRef, BlockKey,
        BlockStateError, BlockStateRecord, DimensionKey, EntityRef, ItemKey, ItemPlace,
        LegacyRandom, LevelWriteError, StackWriteError, TagKey, Tags, TransactionSeal,
        prelude::{
            BlockEntitiesHost, BlockStatesBackend, BlockStatesHost, ItemsHost, ItemsServerHost,
            KeysBackend, LevelsBackend, LevelsBackendMut, ModStateHost, ModStateServerHost,
            TagsHost,
        },
        testing::FakeHost,
    };
    use serde_json::{Value, json};
    use std::cell::RefCell;

    const MINER: &str = "PROGRAMMABLE_ANDROID_MINER";
    const MINER_POS: Position = [0, 64, 0];
    const MINING_TARGET: Position = [0, 64, -1];

    enum FarmReply {
        Keep,
        Cancel,
        Replace(Value),
    }

    struct FarmFixture {
        reply: FarmReply,
        observed: Vec<(Value, Value)>,
        in_border: bool,
    }

    struct AndroidHost {
        game: FakeHost,
        target_at: Position,
        target: BlockState,
        allowed: bool,
        veto: bool,
        generator: bool,
        tags_reloaded: bool,
        soil: Option<BlockKey>,
        change_during_harvest: bool,
        farm: Option<FarmFixture>,
        trace: RefCell<Vec<&'static str>>,
    }

    impl Host for AndroidHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }

    impl ServerHost for AndroidHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }

    impl Backend for AndroidHost {}
    impl BackendMut for AndroidHost {}
    mod_api::impl_host_areas!(
        AndroidHost,
        except(block_entities, block_states, items, mod_state, tags)
    );
    mod_api::impl_server_host_areas!(AndroidHost, except(items, mod_state));
    mod_api::impl_backend_areas!(AndroidHost, except(block_states, keys, levels));
    mod_api::impl_backend_mut_areas!(AndroidHost, except(levels));

    impl BlockEntitiesHost for AndroidHost {
        fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
            self.game.block_entity(level, pos)
        }

        fn block_entity_saved_attachment(
            &self,
            entity: BlockEntityRef,
            namespace: &str,
            name: &str,
        ) -> Option<Compound> {
            let level = self.game.level.level();
            if namespace != "slimefun"
                || self.game.block_entity(level, self.target_at) != Some(entity)
            {
                return None;
            }
            let target = self.game.level.block_entity_at(self.target_at)?;
            match target.data.get(&name.into())? {
                Tag::Compound(marker) => Some(marker.clone()),
                _ => None,
            }
        }
    }

    impl BlockStatesHost for AndroidHost {
        fn block_state_id(&self, id: &str) -> Option<BlockState> {
            let block = match id {
                "minecraft:air" => 0,
                "minecraft:oak_sapling" => 10,
                _ => return None,
            };
            Some(BlockStateRecord::new(block_key(block), 0).into())
        }
    }

    impl TagsHost for AndroidHost {
        fn tags(&self) -> &dyn Tags {
            self
        }
    }

    impl Tags for AndroidHost {
        fn key(&self, id: &Identifier) -> Option<TagKey> {
            self.game.tags().key(id)
        }

        fn blocks(&self, tag: TagKey) -> Option<Vec<BlockKey>> {
            if self.tags_reloaded {
                return Some(Vec::new());
            }
            Some(match self.game.tags().name(tag)?.to_string().as_str() {
                "minecraft:logs" => vec![block_key(8)],
                "minecraft:planks" => vec![block_key(11), block_key(8)],
                _ => Vec::new(),
            })
        }

        fn items(&self, tag: TagKey) -> Option<Vec<ItemKey>> {
            if self.game.tags().name(tag)?.to_string() != "minecraft:fishes" {
                return Some(Vec::new());
            }
            let id = if self.tags_reloaded {
                "minecraft:cod"
            } else {
                "minecraft:salmon"
            };
            Some(vec![self.item_key(&Identifier::parse(id).ok()?)?])
        }

        fn is_in_tag(&self, item: ItemKey, tag: TagKey) -> Option<bool> {
            // A data pack can independently replace the item and block tags.
            Some(
                self.game.tags().name(tag)?.to_string() == "minecraft:logs"
                    && item.id(self) == "minecraft:cobblestone",
            )
        }
    }

    impl BlockStatesBackend for AndroidHost {
        fn block_metadata_property(
            &self,
            state: BlockStateRecord,
            name: &str,
        ) -> Result<Option<&str>, BlockStateError> {
            let state = BlockState::from(state);
            let ages = ["0", "1", "2", "3", "4", "5", "6", "7"];
            Ok((name == "age"
                && matches!(
                    self.block_key_id(state.block()).as_str(),
                    "minecraft:wheat" | "minecraft:pumpkin_stem"
                ))
            .then(|| ages[usize::from(state.ordinal())]))
        }

        fn block_metadata_with(
            &self,
            state: BlockStateRecord,
            name: &str,
            value: &str,
        ) -> Result<BlockStateRecord, BlockStateError> {
            if self.block_metadata_property(state, name)?.is_none() {
                return Err(BlockStateError::UnknownProperty(0));
            }
            let age = value
                .parse::<u16>()
                .ok()
                .filter(|age| *age <= 7)
                .ok_or(BlockStateError::InvalidValue(0))?;
            Ok(BlockStateRecord::new(BlockState::from(state).block(), age))
        }
    }

    impl ItemsHost for AndroidHost {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.game.item_key(id)
        }

        fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
            self.game.max_stack_size(item)
        }

        fn item_default_component(&self, item: ItemKey, id: &str) -> Option<Tag> {
            self.game.item_default_component(item, id)
        }
    }

    impl ItemsServerHost for AndroidHost {
        fn scratch_stack(
            &mut self,
            tx: &Transaction,
            stack: ItemStack,
        ) -> Result<Option<ItemPlace>, StackWriteError> {
            assert_eq!(self.game.transaction_current().as_ref(), Some(tx));
            assert_eq!(stack.item().id(self), "minecraft:diamond");
            Ok(Some(ItemPlace::Scratch(0)))
        }
    }

    impl KeysBackend for AndroidHost {
        fn block_key_id(&self, block: BlockKey) -> String {
            if block == block_key(0) {
                "minecraft:air".into()
            } else if block == block_key(1) {
                "minecraft:stone".into()
            } else if block == block_key(4) {
                "minecraft:lava".into()
            } else if block == block_key(5) {
                "minecraft:water".into()
            } else if block == block_key(6) {
                "minecraft:player_head".into()
            } else if block == block_key(7) {
                "minecraft:spawner".into()
            } else if block == block_key(8) {
                "minecraft:oak_log".into()
            } else if block == block_key(9) {
                "minecraft:dirt".into()
            } else if block == block_key(10) {
                "minecraft:oak_sapling".into()
            } else if block == block_key(11) {
                "minecraft:oak_planks".into()
            } else if block == block_key(2) {
                "minecraft:wheat".into()
            } else {
                assert_eq!(block, block_key(3));
                "minecraft:pumpkin_stem".into()
            }
        }

        fn item_key_id(&self, item: ItemKey) -> String {
            self.game.item_key_id(item)
        }
    }

    impl mod_api::prelude::LevelsClientBackend for AndroidHost {}

    impl LevelsBackend for AndroidHost {
        fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
            Some("minecraft:overworld".into())
        }

        fn level_in_place(&self, level: LevelRef) -> bool {
            self.game.level_in_place(level)
        }

        fn level_block(&self, level: LevelRef, pos: Position) -> Option<BlockKey> {
            self.level_block_state(level, pos).map(BlockState::block)
        }

        fn level_block_state(&self, level: LevelRef, pos: Position) -> Option<BlockState> {
            if !self.level_in_place(level) {
                return None;
            }
            if self.generator {
                let neighbor = match pos {
                    [0, 65, -1] => Some(4),
                    [1, 64, -1] => Some(5),
                    _ => None,
                };
                if let Some(block) = neighbor {
                    return Some(BlockStateRecord::new(block_key(block), 0).into());
                }
            }
            if self.change_during_harvest && self.game.transaction_current().is_some() {
                return None;
            }
            if let Some(soil) = self.soil
                && offset(self.target_at, [0, -1, 0]) == Some(pos)
            {
                return Some(BlockStateRecord::new(soil, 0).into());
            }
            (pos == self.target_at).then_some(self.target)
        }

        fn level_allow_device_breaking(&self, _: LevelRef, owner: u128, pos: Position) -> bool {
            self.trace.borrow_mut().push("protection");
            assert_eq!((owner, pos), (1, self.target_at));
            self.allowed
        }

        fn level_allow_device_placement(&self, _: LevelRef, owner: u128, pos: Position) -> bool {
            self.trace.borrow_mut().push("protection");
            assert_eq!((owner, pos), (1, self.target_at));
            self.allowed
        }

        fn level_world_border(&self, _: LevelRef) -> Option<[f64; 4]> {
            if self.farm.as_ref().is_some_and(|farm| !farm.in_border) {
                Some([10.0, 10.0, 20.0, 20.0])
            } else {
                Some([-10.0, -10.0, 10.0, 10.0])
            }
        }

        fn level_random(&self, _: LevelRef) -> Option<LegacyRandom> {
            Some(LegacyRandom::new(1))
        }
    }

    impl LevelsBackendMut for AndroidHost {
        fn level_set_random(&mut self, _: LevelRef, _: LegacyRandom) -> bool {
            self.trace.get_mut().push("scatter");
            true
        }

        fn level_spawn_item(
            &mut self,
            level: LevelRef,
            x: f64,
            y: f64,
            z: f64,
            stack: ItemStack,
            delay: u32,
        ) -> Result<Option<EntityRef>, StackWriteError> {
            assert!(self.game.transaction_current().is_none());
            assert_eq!(self.target.block(), block_key(0));
            assert_eq!(
                Some(stack),
                Kind::Vanilla("minecraft:oak_sapling").stack(self, 1)
            );
            assert_eq!(delay, 10);
            let [a, b, c] = self.target_at.map(f64::from);
            assert!((x - a).abs() <= 0.25 && (z - c).abs() <= 0.25);
            assert!((y + 0.125 - b).abs() <= 0.25);
            self.trace.get_mut().push("sapling");
            Ok(Some(EntityRef::new(level.epoch(), 2)))
        }

        fn level_block_drops(
            &mut self,
            _: LevelRef,
            pos: Position,
            tool: Option<&ItemStack>,
            _: Option<EntityRef>,
        ) -> Result<Option<Vec<ItemStack>>, StackWriteError> {
            self.trace.get_mut().push("drops");
            assert_eq!(pos, self.target_at);
            assert!(Kind::Vanilla("minecraft:diamond_pickaxe").matches(self, tool.unwrap()));
            let drop = if self.target.block() == block_key(1) {
                Some("minecraft:cobblestone")
            } else if self.target.block() == block_key(6) {
                Some("minecraft:player_head")
            } else if self.target.block() == block_key(7) {
                // A server data pack can supply a nonempty spawner loot table.
                Some("minecraft:spawner")
            } else {
                None
            };
            let drops = drop
                .map(|id| Kind::Vanilla(id).stack(self, 1).unwrap())
                .into_iter()
                .collect();
            Ok(Some(drops))
        }

        fn level_set_block(
            &mut self,
            _: LevelRef,
            pos: Position,
            state: BlockState,
            _: BlockUpdateFlags,
        ) -> Result<bool, LevelWriteError> {
            assert_eq!(pos, self.target_at);
            if self.farm.is_some() {
                self.trace.get_mut().push("replant");
                assert_eq!((state.block(), state.ordinal()), (self.target.block(), 0));
            } else if self.soil == Some(block_key(9)) {
                self.trace.get_mut().push("plant");
                assert_eq!(state.block(), block_key(10));
            } else {
                self.trace.get_mut().push("break");
                assert_eq!(state.block(), block_key(0));
            }
            self.target = state;
            Ok(true)
        }

        fn level_play_sound(
            &mut self,
            _: LevelRef,
            sound: &str,
            _: [f64; 3],
            _: mod_api::SoundSource,
            _: f32,
            _: f32,
        ) -> bool {
            if sound == "minecraft:entity.player.splash" {
                self.trace.get_mut().push("splash");
                return true;
            }
            assert_eq!(sound, "minecraft:block.fire.extinguish");
            self.trace.get_mut().push("regenerate");
            true
        }

        fn level_block_break_effect(
            &mut self,
            _: LevelRef,
            pos: Position,
            _: BlockState,
        ) -> Result<(), mod_api::LevelWriteError> {
            if self.farm.is_some() {
                assert_eq!(pos, self.target_at);
                self.trace.get_mut().push("effect");
            }
            Ok(())
        }
    }

    impl ModStateHost for AndroidHost {
        fn attachments(&mut self) -> &mut dyn AttachmentStore {
            self.game.attachments()
        }
    }

    impl ModStateServerHost for AndroidHost {
        fn transaction_open(&mut self) -> TransactionSeal {
            self.game.transaction_open()
        }

        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            self.game.transaction_close(seal, commit);
        }

        fn edit_mod_action(
            &mut self,
            topic: &str,
            context: &str,
            proposal: &str,
        ) -> Option<String> {
            assert_eq!(topic, "slimefun:android_farm");
            self.trace.get_mut().push("event");
            let level = self.game.level.level();
            let state = data(self, level, MINER_POS).unwrap();
            assert_eq!((state.index, state.fuel), (1, 2.0));
            let farm = self.farm.as_mut().unwrap();
            farm.observed.push((
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposal).unwrap(),
            ));
            match &farm.reply {
                FarmReply::Keep => Some(proposal.to_owned()),
                FarmReply::Cancel => None,
                FarmReply::Replace(value) => Some(value.to_string()),
            }
        }

        fn publish_mod_event(&mut self, topic: &str, payload: &str) -> bool {
            assert_eq!(topic, "slimefun:android_block_form");
            assert_eq!(
                serde_json::from_str::<Value>(payload).unwrap(),
                mine_context("minecraft:stone")
            );
            assert!(self.game.transaction_current().is_none());
            let level = self.game.level.level();
            let state = data(self, level, MINER_POS).unwrap();
            assert_eq!(slot(self, &state, 0).unwrap().count(), 1);
            self.trace.get_mut().push("form");
            false // A full notification queue must not undo or duplicate the mining result.
        }

        fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
            self.trace.get_mut().push("event");
            assert_eq!(topic, "slimefun:android_mine");
            assert_eq!(
                serde_json::from_str::<Value>(payload).unwrap(),
                mine_context(&self.block_key_id(self.target.block()))
            );
            let level = self.game.level.level();
            let state = data(self, level, MINER_POS).unwrap();
            assert_eq!((state.index, state.fuel), (1, 2.0));
            assert!(slot(self, &state, 0).is_none());
            self.veto
        }
    }

    fn mine_context(block: &str) -> Value {
        json!({
            "dimension": "minecraft:overworld",
            "android": {
                "item": MINER,
                "position": MINER_POS,
                "owner": "00000000-0000-0000-0000-000000000001",
            },
            "target": {"block": block, "position": MINING_TARGET},
        })
    }

    fn miner(instruction: &str, stone: bool, allowed: bool, veto: bool) -> AndroidHost {
        let mut game = FakeHost::new();
        game.registries
            .resolve_items(
                [
                    "minecraft:diamond_pickaxe",
                    "minecraft:cobblestone",
                    "minecraft:player_head",
                    "minecraft:spawner",
                    "minecraft:oak_log",
                    "minecraft:oak_planks",
                    "minecraft:cod",
                    "minecraft:salmon",
                    "minecraft:oak_sapling",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        game.level.block_entity(MINER_POS);
        let mut host = AndroidHost {
            game,
            target_at: MINING_TARGET,
            target: BlockStateRecord::new(block_key(u32::from(stone)), 0).into(),
            allowed,
            veto,
            generator: false,
            tags_reloaded: false,
            soil: None,
            change_during_harvest: false,
            farm: None,
            trace: RefCell::new(Vec::new()),
        };
        let mut state = Machine::new(1, Facing::North);
        state.paused = false;
        state.fuel = 3.0;
        state.script = Script::parse(&format!("START-{instruction}-REPEAT")).unwrap();
        assert!(save(&mut host, MINER_POS, state));
        host
    }

    #[test]
    fn woodcutter_replants_or_drops_one_natural_sapling_only_after_cutting() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (soil, allowed, stale, result, expected) in [
            (9, true, false, 10, &["protection", "plant"][..]),
            (
                1,
                true,
                false,
                0,
                &["protection", "break", "scatter", "sapling"][..],
            ),
            (1, false, false, 8, &["protection"][..]),
            (1, true, true, 8, &["protection"][..]),
        ] {
            let mut host = miner("CHOP_TREE", false, allowed, false);
            host.target = BlockStateRecord::new(block_key(8), 0).into();
            host.soil = Some(block_key(soil));
            host.change_during_harvest = stale;
            let level = host.game.level.level();
            // The instruction repeats until it no longer sees wood.
            for step in 1..=2 {
                assert!(
                    tick(
                        &mut host,
                        level,
                        MINER_POS,
                        "PROGRAMMABLE_ANDROID_WOODCUTTER",
                        &Rolls::default(),
                        android_mining::GeneratorMode::Keep,
                        &Butchers::default(),
                        &Recipes::default(),
                    )
                    .is_none()
                );
                let state = data(&mut host, level, MINER_POS).unwrap();
                assert_eq!(state.index, step - 1);
                assert_eq!(state.fuel, (3 - step) as f32);
                assert_eq!(host.target.block(), block_key(result));
                assert_eq!(&*host.trace.borrow(), expected);
                if result == 8 {
                    assert!(state.slots.is_empty());
                    break;
                }
                assert_eq!(
                    slot(&host, &state, 0),
                    Kind::Vanilla("minecraft:oak_log").stack(&host, 1)
                );
            }
        }
    }

    #[test]
    fn generator_notice_requires_a_permitted_committed_harvest_at_a_real_generator() {
        use android_mining::GeneratorMode::{Break, Keep, KeepAndNotify};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (mode, generator, allowed, veto, changed, expected) in [
            (
                KeepAndNotify,
                true,
                true,
                false,
                false,
                &["drops", "protection", "event", "form", "regenerate"][..],
            ),
            (
                Keep,
                true,
                true,
                false,
                false,
                &["drops", "protection", "event", "regenerate"][..],
            ),
            (
                Break,
                true,
                true,
                false,
                false,
                &["drops", "protection", "event", "break"][..],
            ),
            (
                KeepAndNotify,
                false,
                true,
                false,
                false,
                &["drops", "protection", "event", "break"][..],
            ),
            (
                KeepAndNotify,
                true,
                false,
                false,
                false,
                &["drops", "protection"][..],
            ),
            (
                KeepAndNotify,
                true,
                true,
                true,
                false,
                &["drops", "protection", "event"][..],
            ),
            (
                KeepAndNotify,
                true,
                true,
                false,
                true,
                &["drops", "protection", "event"][..],
            ),
        ] {
            let mut host = miner("DIG_FORWARD", true, allowed, veto);
            host.generator = generator;
            host.change_during_harvest = changed;
            let level = host.game.level.level();
            assert!(
                tick(
                    &mut host,
                    level,
                    MINER_POS,
                    MINER,
                    &Rolls::default(),
                    mode,
                    &Butchers::default(),
                    &Recipes::default(),
                )
                .is_none()
            );
            assert_eq!(&*host.trace.borrow(), expected);
            let state = data(&mut host, level, MINER_POS).unwrap();
            let harvested = allowed && !veto && !changed;
            assert_eq!(
                slot(&host, &state, 0).map(|stack| stack.count()),
                harvested.then_some(1)
            );
            assert_eq!(
                host.target.block(),
                block_key(u32::from(!expected.contains(&"break")))
            );
            assert_eq!((state.index, state.fuel), (1, 2.0));
        }
    }

    #[test]
    fn miner_event_runs_after_protection_and_gates_digging_and_movement() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (instruction, stone, allowed, veto, expected_move, expected_trace) in [
            (
                "DIG_FORWARD",
                true,
                true,
                true,
                false,
                &["drops", "protection", "event"][..],
            ),
            (
                "MOVE_AND_DIG_FORWARD",
                true,
                true,
                true,
                false,
                &["drops", "protection", "event"][..],
            ),
            (
                "DIG_FORWARD",
                true,
                true,
                false,
                false,
                &["drops", "protection", "event", "break"][..],
            ),
            (
                "MOVE_AND_DIG_FORWARD",
                true,
                true,
                false,
                true,
                &["drops", "protection", "event", "break"][..],
            ),
            (
                "MOVE_AND_DIG_FORWARD",
                true,
                false,
                false,
                true,
                &["drops", "protection"][..],
            ),
            (
                "MOVE_AND_DIG_FORWARD",
                false,
                true,
                false,
                true,
                &["drops"][..],
            ),
        ] {
            let mut host = miner(instruction, stone, allowed, veto);
            let level = host.game.level.level();
            let movement = tick(
                &mut host,
                level,
                MINER_POS,
                MINER,
                &Rolls::default(),
                android_mining::GeneratorMode::Break,
                &Butchers::default(),
                &Recipes::default(),
            );
            assert_eq!(
                movement.map(|step| step.to),
                expected_move.then_some(MINING_TARGET)
            );
            assert_eq!(&*host.trace.borrow(), expected_trace);
            let state = data(&mut host, level, MINER_POS).unwrap();
            assert_eq!((state.index, state.fuel), (1, 2.0));
            let mined = stone && allowed && !veto;
            assert_eq!(
                slot(&host, &state, 0).map(|stack| stack.count()),
                mined.then_some(1)
            );
            assert_eq!(host.target.block(), block_key(u32::from(stone && !mined)));
        }
    }

    #[test]
    fn miners_skip_standalone_slimefun_markers_after_the_event_but_can_dig_vanilla_heads() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let product = |id: &str| {
            (
                "placed_produce",
                Tag::compound([("id", Tag::String(id.into()))]),
            )
        };
        for (block, marker) in [
            (6, Some(product("ORGANIC_FOOD_WHEAT"))),
            (6, Some(product("FERTILIZER_CARROT"))),
            (
                7,
                Some((
                    "reinforced_spawner",
                    Tag::compound([("repaired", Tag::Byte(1))]),
                )),
            ),
            (6, None),
        ] {
            let mut host = miner("MOVE_AND_DIG_FORWARD", false, true, false);
            host.target = BlockStateRecord::new(block_key(block), 0).into();
            let target = host.game.level.block_entity(MINING_TARGET);
            let protected = marker.is_some();
            if let Some((name, data)) = marker {
                target.data.insert(name.into(), data);
            }
            let level = host.game.level.level();
            let movement = tick(
                &mut host,
                level,
                MINER_POS,
                MINER,
                &Rolls::default(),
                android_mining::GeneratorMode::Break,
                &Butchers::default(),
                &Recipes::default(),
            );
            let state = data(&mut host, level, MINER_POS).unwrap();
            let output = slot(&host, &state, 0);
            assert_eq!((state.index, state.fuel), (1, 2.0));
            if protected {
                assert_eq!(&*host.trace.borrow(), &["drops", "protection", "event"]);
                assert!(movement.is_none());
                assert!(output.is_none());
                assert_eq!(host.target.block(), block_key(block));
            } else {
                assert_eq!(movement.unwrap().to, MINING_TARGET);
                assert_eq!(output.unwrap().item().id(&host), "minecraft:player_head");
                assert_eq!(host.target.block(), block_key(0));
            }
        }
    }

    #[test]
    fn scripted_farming_keeps_paper_maturity_outputs_and_rates() {
        assert_eq!(crop("minecraft:wheat"), Some(("minecraft:wheat", 2)));
        assert_eq!(
            crop("minecraft:nether_wart"),
            Some(("minecraft:nether_wart", 3))
        );
        assert_eq!(crop("minecraft:pumpkin_stem"), None);
        assert_eq!(PAPER_SLOTS, [20, 21, 22, 29, 30, 31, 43]);
    }

    const FARMER: &str = "PROGRAMMABLE_ANDROID_FARMER";
    const ADVANCED_FARMER: &str = "PROGRAMMABLE_ANDROID_2_FARMER";

    fn farmer(instruction: &str, block: u32, age: u16, reply: FarmReply) -> AndroidHost {
        let mut game = FakeHost::new();
        game.registries
            .resolve_items(
                ["minecraft:wheat", "minecraft:diamond"].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        game.level.block_entity(MINER_POS);
        let mut host = AndroidHost {
            game,
            target_at: if instruction.ends_with("_DOWN") {
                [0, 63, 0]
            } else {
                [0, 64, -1]
            },
            target: BlockStateRecord::new(block_key(block), age).into(),
            allowed: true,
            veto: false,
            generator: false,
            tags_reloaded: false,
            soil: None,
            change_during_harvest: false,
            farm: Some(FarmFixture {
                reply,
                observed: Vec::new(),
                in_border: true,
            }),
            trace: RefCell::new(Vec::new()),
        };
        let mut state = Machine::new(1, Facing::North);
        state.paused = false;
        state.fuel = 3.0;
        state.script = Script::parse(&format!("START-{instruction}-REPEAT")).unwrap();
        assert!(save(&mut host, MINER_POS, state));
        host
    }

    fn tick_farmer(host: &mut AndroidHost, android: &str) -> Machine {
        let level = host.game.level.level();
        assert!(
            tick(
                host,
                level,
                MINER_POS,
                android,
                &Rolls::default(),
                android_mining::GeneratorMode::Break,
                &Butchers::default(),
                &Recipes::default(),
            )
            .is_none()
        );
        let state = data(host, level, MINER_POS).unwrap();
        assert_eq!((state.index, state.fuel), (1, 2.0));
        state
    }

    fn replacement(host: &AndroidHost, count: u32) -> ItemStack {
        let mut result = Kind::Vanilla("minecraft:diamond")
            .stack(host, count)
            .unwrap();
        result
            .set_components(Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([
                    ("origin", Tag::String("addon harvest".into())),
                    ("bytes", Tag::ByteArray(vec![1, 255, 3].into())),
                ]),
            )]))
            .unwrap();
        result
    }

    #[test]
    fn farmers_publish_paper_proposals_and_advanced_action_before_inventory_changes() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (android, instruction, block, age, response, stored, final_age) in [
            (FARMER, "FARM_FORWARD", 2, 7, FarmReply::Keep, true, 0),
            (FARMER, "FARM_DOWN", 2, 7, FarmReply::Cancel, false, 7),
            (
                FARMER,
                "FARM_DOWN",
                2,
                7,
                FarmReply::Replace(Value::Null),
                false,
                7,
            ),
            (
                FARMER,
                "FARM_FORWARD",
                2,
                3,
                FarmReply::Keep,
                false,
                3,
            ),
            (
                ADVANCED_FARMER,
                "FARM_EXOTIC_DOWN",
                1,
                0,
                FarmReply::Keep,
                false,
                0,
            ),
        ] {
            let mut host = farmer(instruction, block, age, response);
            let state = tick_farmer(&mut host, android);
            let [(context, proposal)] = &host.farm.as_ref().unwrap().observed[..] else {
                panic!("expected one harvest event");
            };
            assert_eq!(
                *context,
                json!({
                    "dimension": "minecraft:overworld",
                    "android": {
                        "item": android,
                        "position": MINER_POS,
                        "owner": "00000000-0000-0000-0000-000000000001",
                    },
                    "target": {"block": host.target.block().id(&host), "position": host.target_at},
                    "advanced": instruction.starts_with("FARM_EXOTIC_"),
                })
            );
            if block == 2 && age == 7 {
                assert_eq!(proposal["id"], "minecraft:wheat");
                assert!((1..=2).contains(&proposal["count"].as_u64().unwrap()));
            } else {
                assert_eq!(*proposal, Value::Null);
            }
            let output = slot(&host, &state, 0);
            assert_eq!(output.is_some(), stored);
            if let Some(output) = output {
                assert_eq!(
                    crate::item_action::stack_value(&host, &output),
                    Some(proposal.clone())
                );
                assert_eq!(
                    host.trace.into_inner(),
                    ["protection", "event", "replant", "effect"]
                );
            } else {
                assert_eq!(host.trace.into_inner(), ["protection", "event"]);
            }
            assert_eq!(host.target.ordinal(), final_age);
        }
    }

    #[test]
    fn farmers_preserve_partial_replacements_and_replant_only_after_complete_insert() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for (android, instruction, block, age, partial) in [
            (FARMER, "FARM_FORWARD", 2, 7, true),
            (ADVANCED_FARMER, "FARM_EXOTIC_DOWN", 2, 3, false),
            (ADVANCED_FARMER, "FARM_EXOTIC_FORWARD", 3, 7, false),
            (FARMER, "FARM_DOWN", 1, 0, false),
        ] {
            let mut host = farmer(instruction, block, age, FarmReply::Keep);
            let drop = replacement(&host, 3);
            host.farm.as_mut().unwrap().reply =
                FarmReply::Replace(crate::item_action::stack_value(&host, &drop).unwrap());
            if partial {
                let level = host.game.level.level();
                let mut state = data(&mut host, level, MINER_POS).unwrap();
                replace_slot(&host, &mut state, 0, Some(replacement(&host, 63))).unwrap();
                for index in 1..FUEL {
                    let full = Kind::Vanilla("minecraft:wheat").stack(&host, 64);
                    replace_slot(&host, &mut state, index, full).unwrap();
                }
                assert!(save(&mut host, MINER_POS, state));
            }
            let state = tick_farmer(&mut host, android);
            assert_eq!(
                slot(&host, &state, 0),
                Some(if partial {
                    replacement(&host, 64)
                } else {
                    drop
                }),
            );
            assert_eq!(host.target.ordinal(), if partial { age } else { 0 });
            let expected = match (partial, block) {
                (true, _) => &["protection", "event"][..],
                (false, 1) => &["protection", "event", "effect"][..],
                (false, _) => &["protection", "event", "replant", "effect"][..],
            };
            assert_eq!(&*host.trace.borrow(), expected);
        }
    }

    #[test]
    fn farmer_merges_paper_text_into_the_last_available_space_without_rewriting_saved_data() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for variant in ["equivalent", "restored", "limit", "name", "lore", "payload"] {
            let mut host = farmer("FARM_EXOTIC_DOWN", 2, 7, FarmReply::Keep);
            let mut held = replacement(&host, 63);
            held.apply_components(&Compound::from([
                (
                    "minecraft:custom_name".into(),
                    Tag::String("Harvest".into()),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![Tag::String("Spring".into())]),
                ),
            ]))
            .unwrap();
            if matches!(variant, "restored" | "limit") {
                let key = "minecraft:max_stack_size";
                host.game.registries.item_component("minecraft:diamond", key, Tag::Int(64));
                let limit = if variant == "restored" { 64 } else { 99 };
                held.apply_components(&Compound::from([(key.into(), Tag::Int(limit))]))
                    .unwrap();
            }
            let mut drop = replacement(&host, 1);
            let text = |value: &str| Tag::compound([("text", Tag::String(value.into()))]);
            let name = if variant == "name" { "Gem" } else { "Harvest" };
            let lore = if variant == "lore" {
                "Summer"
            } else {
                "Spring"
            };
            drop.apply_components(&Compound::from([
                ("minecraft:custom_name".into(), text(name)),
                ("minecraft:lore".into(), Tag::List(vec![text(lore)])),
            ]))
            .unwrap();
            if variant == "payload" {
                drop.apply_components(&Compound::from([(
                    "minecraft:custom_data".into(),
                    crate::items::paper_item_data("BATTERY"),
                )]))
                .unwrap();
            }
            assert!(!drop.is_stackable_with(&held));
            host.farm.as_mut().unwrap().reply =
                FarmReply::Replace(crate::item_action::stack_value(&host, &drop).unwrap());
            let level = host.game.level.level();
            let mut state = data(&mut host, level, MINER_POS).unwrap();
            replace_slot(&host, &mut state, 0, Some(held.clone())).unwrap();
            for index in 1..FUEL {
                let full = Kind::Vanilla("minecraft:wheat").stack(&host, 64);
                replace_slot(&host, &mut state, index, full).unwrap();
            }
            assert!(save(&mut host, MINER_POS, state));
            let result = tick_farmer(&mut host, ADVANCED_FARMER);
            if matches!(variant, "equivalent" | "restored") {
                held.grow(1).unwrap();
                assert_eq!(host.target.ordinal(), 0);
            } else {
                assert_eq!(host.target.ordinal(), 7, "{variant}");
            }
            assert_eq!(slot(&host, &result, 0), Some(held), "{variant}");
        }
    }

    #[test]
    fn farmers_do_not_dispatch_outside_the_border_or_bypass_owner_protection() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for in_border in [true, false] {
            let mut host = farmer("FARM_FORWARD", 2, 7, FarmReply::Keep);
            host.farm.as_mut().unwrap().in_border = in_border;
            host.allowed = false;
            let state = tick_farmer(&mut host, FARMER);
            assert!(host.farm.as_ref().unwrap().observed.is_empty());
            assert!(slot(&host, &state, 0).is_none());
            assert_eq!(host.target.ordinal(), 7);
            assert_eq!(
                &*host.trace.borrow(),
                if in_border { &["protection"][..] } else { &[] }
            );
        }
    }

    #[test]
    fn fishing_uses_the_fish_registered_before_a_tag_reload() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = miner("CATCH_FISH", false, true, false);
        host.target_at = [0, 63, 0];
        host.target = BlockStateRecord::new(block_key(5), 0).into();
        let level = host.game.level.level();
        let recipes = Recipes::register(&host);
        host.tags_reloaded = true;
        let rolls = Rolls::default();
        // Next rolls are 20/100 (tier III catches) and 19/75 (first fish).
        rolls.next_from(1, || Some(LegacyRandom::new(17))).unwrap();
        assert!(
            tick(
                &mut host,
                level,
                MINER_POS,
                "PROGRAMMABLE_ANDROID_3_FISHERMAN",
                &rolls,
                android_mining::GeneratorMode::Keep,
                &Butchers::default(),
                &recipes,
            )
            .is_none()
        );
        let state = data(&mut host, level, MINER_POS).unwrap();
        assert_eq!(&*host.trace.borrow(), &["splash"]);
        assert_eq!((state.index, state.fuel), (1, 2.0));
        let catch = slot(&host, &state, 0).unwrap();
        assert_eq!(catch.item().id(&host), "minecraft:salmon");
        assert_eq!(catch.count(), 1);
    }

    #[test]
    fn android_refuels_from_registered_block_tags_not_current_item_tags() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = miner("WAIT", false, true, false);
        let level = host.game.level.level();
        let recipes = Recipes::register(&host);
        host.tags_reloaded = true;
        let shown: Vec<_> = recipes
            .display(&host, Tier::Solid)
            .into_iter()
            .map(|(fuel, seconds)| (fuel.item().id(&host), seconds))
            .collect();
        assert_eq!(
            shown,
            [
                ("minecraft:oak_log".to_owned(), 2),
                ("minecraft:oak_planks".to_owned(), 1),
                ("minecraft:oak_log".to_owned(), 1),
            ]
        );
        assert!(
            Recipes::register(&host)
                .display(&host, Tier::Solid)
                .is_empty()
        );
        let mut results = Vec::new();
        for id in [
            "minecraft:oak_log",
            "minecraft:oak_planks",
            "minecraft:cobblestone",
        ] {
            let mut state = data(&mut host, level, MINER_POS).unwrap();
            state.fuel = 0.0;
            replace_slot(&host, &mut state, FUEL, Kind::Vanilla(id).stack(&host, 2)).unwrap();
            assert!(save(&mut host, MINER_POS, state));
            assert!(
                tick(
                    &mut host,
                    level,
                    MINER_POS,
                    MINER,
                    &Rolls::default(),
                    android_mining::GeneratorMode::Keep,
                    &Butchers::default(),
                    &recipes,
                )
                .is_none()
            );
            let state = data(&mut host, level, MINER_POS).unwrap();
            let rest = slot(&host, &state, FUEL).unwrap();
            assert_eq!(rest.item().id(&host), id);
            results.push((state.index, state.fuel, rest.count()));
        }
        // LOGS registers before PLANKS, even when both contain the same material.
        assert_eq!(results, [(0, 4.0, 1), (0, 2.0, 1), (0, 0.0, 2)]);
    }

    #[test]
    fn coal_powers_sixteen_steps_and_refilling_does_not_advance_the_script() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:coal").unwrap()])
            .unwrap();
        let level = host.level.level();
        host.level.block_entity(MINER_POS);
        let mut state = Machine::new(1, Facing::North);
        state.script = Script::parse("START-WAIT-REPEAT").unwrap();
        state.paused = false;
        let coal = Kind::Vanilla("minecraft:coal");
        replace_slot(&host, &mut state, FUEL, coal.stack(&host, 2)).unwrap();
        assert!(save(&mut host, MINER_POS, state));

        // Each pass reloads the machine, so persisted steps must never be doubled.
        for round in 0..=17 {
            assert!(
                tick(
                    &mut host,
                    level,
                    MINER_POS,
                    "PROGRAMMABLE_ANDROID",
                    &Rolls::default(),
                    android_mining::GeneratorMode::Keep,
                    &Butchers::default(),
                    &Recipes::default(),
                )
                .is_none()
            );
            let state = data(&mut host, level, MINER_POS).unwrap();
            let step = round % 17;
            assert_eq!((state.index, state.fuel), (step % 2, (16 - step) as f32));
            let expected = (round < 17).then(|| coal.stack(&host, 1).unwrap());
            assert_eq!(slot(&host, &state, FUEL), expected);
        }
    }

    #[test]
    fn refuel_interface_merges_by_paper_identity_and_only_debits_committed_fuel() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(DEVICE).unwrap()])
            .unwrap();
        let level = host.level.level();
        host.level.block_entity(MINER_POS);
        let store = Store {
            level,
            position: MINER_POS,
            accessible: true,
        };
        let mut old = URANIUM.stack(&host, 60).unwrap();
        old.apply_components(&Compound::from([(
            "minecraft:lore".into(),
            Tag::List(vec![Tag::String("Paper".into())]),
        )]))
        .unwrap();
        for (resident, offered, stock, moved) in [
            (None, URANIUM, 8, 8),
            (Some(old.clone()), URANIUM, 8, 4),
            (Some(old.clone()), NEPTUNIUM, 8, 0),
            (URANIUM.stack(&host, 64), URANIUM, 8, 0),
            // A stale source had only two items when four were provisionally inserted.
            (Some(old), URANIUM, 2, 0),
        ] {
            let mut state = Machine::new(1, Facing::North);
            replace_slot(&host, &mut state, FUEL, resident.clone()).unwrap();
            assert!(save(&mut host, MINER_POS, state));
            let incoming = offered.stack(&host, 8).unwrap();
            let actual = offered.stack(&host, stock);
            host.level
                .block_entity(MINING_TARGET)
                .with_items(1)
                .items
                .as_mut()
                .unwrap()
                .slots[0] = actual;
            let source = level
                .capability(&mut host, &ITEMS, MINING_TARGET, None)
                .unwrap();
            assert_eq!(pull_fuel(&mut host, &store, &source, 0, &incoming), moved);
            assert_eq!(source.amount(&mut host, 0), stock - moved);
            let expected = if moved == 0 {
                resident
            } else {
                let original = resident.as_ref().map_or(0, ItemStack::count);
                offered.stack(&host, original + moved)
            };
            assert_eq!(store.stack(&mut host, FUEL), expected);
        }
    }

    #[test]
    fn android_tick_burns_verified_legacy_fuel_and_keeps_the_remaining_stack() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [DEVICE, "minecraft:bucket", "minecraft:lava_bucket"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let level = host.level.level();
        host.level.block_entity(MINER_POS);
        for (fuel, ticks, liquid) in [
            (BUCKET_OF_OIL, 400, true),
            (BUCKET_OF_FUEL, 1000, true),
            (URANIUM, 5000, false),
            (NEPTUNIUM, 2400, false),
            (BOOSTED_URANIUM, 6000, false),
        ] {
            let android = if liquid {
                "PROGRAMMABLE_ANDROID_2"
            } else {
                "PROGRAMMABLE_ANDROID_3"
            };
            let mut stack = fuel
                .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
                .unwrap();
            let mut legacy = stack.components().unwrap().as_nbt().clone();
            legacy.remove(&"minecraft:custom_data".into());
            for case in [
                "legacy",
                "renamed",
                "foreign",
                "name_only",
                "model",
                "mismatch",
            ] {
                let mut parts = legacy.clone();
                match case {
                    "renamed" => {
                        parts.insert("minecraft:custom_name".into(), Tag::String("Other".into()));
                    }
                    "foreign" => {
                        parts.insert(
                            "minecraft:custom_data".into(),
                            crate::items::paper_item_data("BATTERY"),
                        );
                    }
                    "name_only" => {
                        parts.remove(&"minecraft:lore".into());
                        parts.remove(&"minecraft:profile".into());
                    }
                    "model" => {
                        parts.insert("minecraft:custom_model_data".into(), Tag::Int(37));
                    }
                    "mismatch" => {
                        if liquid {
                            let other = URANIUM.stack(&host, 1).unwrap();
                            let profile = other
                                .components()
                                .unwrap()
                                .as_nbt()
                                .get(&"minecraft:profile".into())
                                .unwrap();
                            parts.insert("minecraft:profile".into(), profile.clone());
                        } else {
                            parts.insert(
                                "minecraft:lore".into(),
                                Tag::List(vec![Tag::String("Other".into())]),
                            );
                        }
                    }
                    _ => {}
                }
                stack.set_components(parts).unwrap();
                let mut state = Machine::new(1, Facing::North);
                state.script = Script::parse("START-WAIT-REPEAT").unwrap();
                state.paused = false;
                replace_slot(&host, &mut state, FUEL, Some(stack.clone())).unwrap();
                assert!(save(&mut host, MINER_POS, state));
                let step = |host: &mut FakeHost| {
                    assert!(
                        tick(
                            host,
                            level,
                            MINER_POS,
                            android,
                            &Rolls::default(),
                            android_mining::GeneratorMode::Keep,
                            &Butchers::default(),
                            &Recipes::default(),
                        )
                        .is_none()
                    );
                    data(host, level, MINER_POS).unwrap()
                };
                let result = step(&mut host);
                let valid = case == "legacy";
                assert_eq!(result.index, 0);
                assert_eq!(
                    result.fuel,
                    if valid { ticks as f32 } else { 0.0 },
                    "{} {case}",
                    fuel.id()
                );
                let remaining = if valid {
                    stack.clone().shrink(1)
                } else {
                    Some(stack.clone())
                };
                assert_eq!(slot(&host, &result, FUEL), remaining);
                let bucket = Kind::Vanilla("minecraft:bucket").stack(&host, 1);
                assert_eq!(
                    slot(&host, &result, 0),
                    if liquid && valid { bucket } else { None }
                );
                if valid {
                    let next = step(&mut host);
                    assert_eq!((next.index, next.fuel), (1, (ticks - 1) as f32));
                    assert_eq!(slot(&host, &next, FUEL), remaining);
                }
            }
        }
    }

    #[test]
    fn liquid_android_returns_a_bucket_to_the_only_compatible_restored_stack() {
        let mut host = FakeHost::new();
        let bucket = Kind::Vanilla("minecraft:bucket");
        let lava = Kind::Vanilla("minecraft:lava_bucket");
        host.registries
            .resolve_items([bucket, lava].map(|kind| Identifier::parse(kind.material()).unwrap()))
            .unwrap();
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component(bucket.material(), limit, Tag::Int(16));
        let saved = |count, key: &str, value| {
            let mut stack = bucket.stack(&host, count).unwrap();
            stack
                .set_components(Compound::from([(key.into(), value)]))
                .unwrap();
            stack
        };
        let mut items = BTreeMap::from([
            (20, saved(10, limit, Tag::Int(12))),
            (
                21,
                saved(15, "minecraft:custom_name", Tag::String("Mine".into())),
            ),
            (
                22,
                saved(
                    15,
                    "minecraft:custom_data",
                    crate::items::paper_item_data("ADDON_BUCKET"),
                ),
            ),
            (29, saved(16, limit, Tag::Int(16))),
            (30, lava.stack(&host, 1).unwrap()),
            (31, saved(15, limit, Tag::Int(16))),
            (43, lava.stack(&host, 1).unwrap()),
        ]);
        let mut state = Machine::new(1, Facing::South);
        state.slots = paper_slots(&host, items.clone()).unwrap();
        let mut reloaded = Machine::decode(&state.encode().unwrap()).unwrap();
        refill(&host, Tier::Liquid, &mut reloaded, &Recipes::default()).unwrap();
        assert_eq!(reloaded.fuel, 200.0);
        items.remove(&43);
        items.insert(31, saved(16, limit, Tag::Int(16)));
        assert_eq!(reloaded.slots, paper_slots(&host, items).unwrap());
    }

    #[test]
    fn android_harvest_fills_the_restored_stack_before_using_an_empty_slot() {
        let mut host = FakeHost::new();
        let stone = Kind::Vanilla("minecraft:cobblestone");
        host.registries
            .resolve_items([Identifier::parse(stone.material()).unwrap()])
            .unwrap();
        let mut stored = stone.stack(&host, 63).unwrap();
        stored
            .set_components(Compound::from([(
                "minecraft:max_stack_size".into(),
                Tag::Int(64),
            )]))
            .unwrap();
        let mut state = Machine::new(1, Facing::South);
        replace_slot(&host, &mut state, 0, Some(stored.clone())).unwrap();
        assert_eq!(push(&host, &mut state, stone.stack(&host, 2).unwrap()), 2);
        stored.grow(1).unwrap();
        assert_eq!(slot(&host, &state, 0), Some(stored));
        assert_eq!(slot(&host, &state, 1), stone.stack(&host, 1));
    }

    #[test]
    fn android_output_never_replaces_unreadable_saved_items() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:bucket").unwrap()])
            .unwrap();
        let bucket = Kind::Vanilla("minecraft:bucket").stack(&host, 1).unwrap();
        let mut state = Machine::new(1, Facing::South);
        let saved = Compound::from([
            ("id".into(), Tag::String("addon:missing_fuel".into())),
            ("count".into(), Tag::Int(3)),
        ]);
        state.slots.insert(0, saved.clone());
        let mut reloaded = Machine::decode(&state.encode().unwrap()).unwrap();
        assert_eq!(push(&host, &mut reloaded, bucket.clone()), 1);
        assert_eq!(reloaded.slots[&0], saved);
        assert_eq!(slot(&host, &reloaded, 1), Some(bucket.clone()));
        for index in 1..FUEL {
            reloaded.slots.insert(index, saved.clone());
        }
        assert_eq!(push(&host, &mut reloaded, bucket), 0);
        assert!(reloaded.slots.values().all(|value| value == &saved));
    }

    #[test]
    fn liquid_and_nuclear_fuels_accept_only_their_paper_item_id_and_duration() {
        let mut host = mod_api::testing::FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:lava_bucket",
                    "minecraft:bucket",
                    "minecraft:coal",
                    "minecraft:player_head",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        for (tier, table) in [(Tier::Liquid, LIQUID_FUELS), (Tier::Nuclear, NUCLEAR_FUELS)] {
            for &(kind, duration) in table {
                let stack = kind.stack(&host, 1).unwrap();
                assert_eq!(
                    fuel_ticks(&host, tier, &stack),
                    Some(duration * 2),
                    "{}",
                    kind.id()
                );
                assert_eq!(
                    fuel_ticks(
                        &host,
                        if tier == Tier::Liquid {
                            Tier::Nuclear
                        } else {
                            Tier::Liquid
                        },
                        &stack
                    ),
                    None
                );
            }
        }
        let coal = Kind::Vanilla("minecraft:coal").stack(&host, 1).unwrap();
        assert_eq!(fuel_ticks(&host, Tier::Solid, &coal), Some(16));
        assert_eq!(fuel_ticks(&host, Tier::Liquid, &coal), None);

        let mut device = Machine::new(1, Facing::South);
        let lava = Kind::Vanilla("minecraft:lava_bucket").stack(&host, 1);
        replace_slot(&host, &mut device, FUEL, lava).unwrap();
        refill(&host, Tier::Liquid, &mut device, &Recipes::default()).unwrap();
        assert_eq!(device.fuel, 200.0);
        assert!(slot(&host, &device, FUEL).is_none());
        assert!(
            Kind::Vanilla("minecraft:bucket").matches(&host, &slot(&host, &device, 0).unwrap())
        );
    }

    fn paper_menu(host: &mut mod_api::testing::FakeHost) -> BTreeMap<u32, ItemStack> {
        host.registries
            .resolve_items(
                [DEVICE, "minecraft:cod", "minecraft:coal"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let paper_name = |labels: &[(&str, &str)]| {
            Tag::compound([
                ("text", Tag::String("".into())),
                (
                    "extra",
                    Tag::List(
                        labels
                            .iter()
                            .map(|(label, color)| crate::items::text(label, color, false))
                            .collect(),
                    ),
                ),
            ])
        };
        let mut items = BTreeMap::new();
        for (slot, label, color) in [
            (15, "Start/Continue", "green"),
            (16, "Memory Core", "aqua"),
            (17, "Pause", "dark_red"),
        ] {
            let control = &PAPER_CONTROLS[(slot - 15) as usize];
            let mut head = Kind::Vanilla(DEVICE).stack(host, 1).unwrap();
            let mut parts = Compound::from([
                (
                    "minecraft:profile".into(),
                    Tag::compound([
                        ("id", Tag::IntArray(control.profile.into())),
                        ("name", Tag::String("".into())),
                        (
                            "properties",
                            Tag::List(vec![Tag::compound([
                                ("name", Tag::String("textures".into())),
                                ("value", Tag::String(control.texture.into())),
                            ])]),
                        ),
                    ]),
                ),
                (
                    "minecraft:custom_name".into(),
                    paper_name(&[(label, color)]),
                ),
            ]);
            if slot == 16 {
                parts.insert(
                    "minecraft:lore".into(),
                    Tag::List(vec![
                        Tag::String("".into()),
                        paper_name(&[
                            ("⇨ ", "dark_gray"),
                            ("Click to open the Script Editor", "gray"),
                        ]),
                    ]),
                );
            }
            head.apply_components(&parts).unwrap();
            items.insert(slot, head);
        }
        items.insert(20, Kind::Vanilla("minecraft:cod").stack(host, 3).unwrap());
        items.insert(43, Kind::Vanilla("minecraft:coal").stack(host, 2).unwrap());
        items
    }

    #[test]
    fn mixed_paper_memory_core_lore_preserves_android_inventory_and_rejects_extra_data() {
        let mut host = mod_api::testing::FakeHost::new();
        let mut items = paper_menu(&mut host);
        let expected = paper_slots(&host, items.clone()).unwrap();
        let core = items.get_mut(&16).unwrap();
        let mut parts = core.components().unwrap().as_nbt().clone();
        let Some(Tag::List(lore)) = parts.get_mut(&"minecraft:lore".into()) else {
            panic!("memory core lore")
        };
        lore[0] = Tag::compound([("", Tag::String("".into()))]);
        core.set_components(parts.clone()).unwrap();
        assert_eq!(paper_slots(&host, items.clone()).unwrap(), expected);

        let mut damaged = items.clone();
        damaged.get_mut(&16).unwrap().set_damage(0);
        assert!(paper_slots(&host, damaged).is_err());
        let Some(Tag::List(lore)) = parts.get_mut(&"minecraft:lore".into()) else {
            unreachable!()
        };
        lore[0] = Tag::compound([("", Tag::String("".into())), ("other", Tag::Int(1))]);
        items.get_mut(&16).unwrap().set_components(parts).unwrap();
        assert!(paper_slots(&host, items).is_err());
    }

    #[test]
    fn paired_paper_android_slots_drop_only_the_stock_buttons_and_keep_the_program() {
        let mut host = mod_api::testing::FakeHost::new();
        let items = paper_menu(&mut host);
        let metadata = toml::Table::from_iter([
            (
                "owner".into(),
                "aaaa0000-1111-2222-3333-444455556666".into(),
            ),
            (
                "script".into(),
                "START-CATCH_FISH-INTERFACE_ITEMS-REPEAT".into(),
            ),
            ("rotation".into(), "SOUTH".into()),
            ("fuel".into(), "8.25".into()),
            ("index".into(), "1".into()),
            ("paused".into(), "false".into()),
        ]);
        let mut saved = legacy(&metadata).unwrap();
        saved.slots = paper_slots(&host, items.clone()).unwrap();
        let read = Machine::decode(&saved.encode().unwrap()).unwrap();
        assert_eq!(read.owner, saved.owner);
        assert_eq!(
            read.script.source(),
            "START-CATCH_FISH-INTERFACE_ITEMS-REPEAT"
        );
        assert_eq!(read.fuel, 8.25);
        assert_eq!(read.index, 1);
        assert_eq!(read.facing, Facing::South);
        assert!(!read.paused);
        assert_eq!(read.slots.len(), 2);
        assert_eq!(slot(&host, &read, 0).as_ref(), items.get(&20));
        assert_eq!(slot(&host, &read, FUEL).as_ref(), items.get(&43));

        let mut swapped = items.clone();
        swapped.insert(15, items[&17].clone());
        assert!(paper_slots(&host, swapped).is_err());

        let mut wrong_owner = items[&15].components().unwrap().as_nbt().clone();
        let Some(Tag::Compound(profile)) = wrong_owner.get_mut(&"minecraft:profile".into()) else {
            panic!("stock button profile")
        };
        profile.insert("id".into(), Tag::IntArray(vec![0, 0, 0, 0]));
        let mut arbitrary_head = items.clone();
        arbitrary_head
            .get_mut(&15)
            .unwrap()
            .set_components(wrong_owner)
            .unwrap();
        assert!(paper_slots(&host, arbitrary_head).is_err());
    }

    #[test]
    fn an_orphan_android_menu_keeps_the_current_owner_script_fuel_and_instruction() {
        let mut host = mod_api::testing::FakeHost::new();
        let pos = [2, 64, 4];
        let level = host.level.level();
        host.level.block_entity(pos);
        let items = paper_menu(&mut host);
        let mut live = Machine::new(0xb758, Facing::East);
        live.script = Script::parse("START-TURN_LEFT-REPEAT").unwrap();
        live.index = 1;
        live.fuel = 5.5;
        live.paused = false;
        assert!(save(&mut host, pos, live.clone()));
        let original = host.attachments.to_nbt();
        let mut invalid = items.clone();
        invalid
            .get_mut(&16)
            .unwrap()
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("addon_data", Tag::Byte(1))]),
            )]))
            .unwrap();
        assert!(restore_installed_inventory(&mut host, level, pos, invalid).is_err());
        assert_eq!(host.attachments.to_nbt(), original);

        restore_installed_inventory(&mut host, level, pos, items.clone()).unwrap();
        let restored = data(&mut host, level, pos).unwrap();
        assert_eq!(restored.slots.len(), 2);
        assert_eq!(slot(&host, &restored, 0).as_ref(), items.get(&20));
        assert_eq!(slot(&host, &restored, FUEL).as_ref(), items.get(&43));
        live.inventory_imported = true;
        live.slots = restored.slots.clone();
        assert_eq!(restored.encode().unwrap(), live.encode().unwrap());

        let mut old = live.encode().unwrap();
        old.remove(&"paper_inventory".into());
        old.insert("paper".into(), Tag::Byte(1));
        assert!(Machine::decode(&old).unwrap().inventory_imported);
    }
}
