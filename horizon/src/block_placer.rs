// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, BlockDropsEvent, BlockEntityRef, BlockKey,
    BlockShapeKind, BlockState, BlockUpdateFlags, Compound, DispenserSelectedEvent, Flow, Holder,
    Host, HostSide, HostTransaction, ITEMS, InteractionResult, ItemPart, ItemResource, ItemStack,
    LevelHost, LevelRef, OnBlockPlacedByEvent, ScheduledTaskEvent, ServerHost, Tag, TaskId, Text,
    UseOnEvent,
};

use crate::{
    items::{ELECTRIC_MOTOR, GOLD_4K, Kind, OUTPUT_CHEST, SlimefunItem, item_id, text},
    network_runtime::{Networks, parse_uuid},
    networks::Component,
    recipes::{CraftingRecipe, Research, Stack},
    research, storage,
};

type Pos = [i32; 3];
const SLOTS: usize = 9;
const DELAY: u32 = 2;

pub(crate) const BLOCK_PLACER: Kind = Kind::Slimefun(&SlimefunItem {
    id: "BLOCK_PLACER",
    material: "minecraft:dispenser",
    name: "Block Placer",
    color: "green",
    tier: None,
    texture: None,
    juice: None,
});

pub(crate) const RESEARCH: Research = Research {
    id: "block_placer",
    name: "Block Placer",
    cost: 17,
};

const GOLD: Option<Kind> = Some(GOLD_4K);
const PISTON: Option<Kind> = Some(Kind::Vanilla("minecraft:piston"));
const IRON: Option<Kind> = Some(Kind::Vanilla("minecraft:iron_ingot"));

pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        GOLD,
        PISTON,
        GOLD,
        IRON,
        Some(ELECTRIC_MOTOR),
        IRON,
        GOLD,
        PISTON,
        GOLD,
    ],
    output: Stack {
        kind: BLOCK_PLACER,
        count: 1,
    },
    research: &RESEARCH,
};

pub(crate) fn lore(id: &str) -> Option<Tag> {
    (id == BLOCK_PLACER.id()).then(|| {
        Tag::List(vec![
            text("", "white", false),
            text("All Blocks in this Dispenser", "white", false),
            text("will automatically get placed", "white", false),
        ])
    })
}

static OWNER: AttachmentType<Option<u128>> = AttachmentType {
    namespace: "slimefun",
    name: "block_placer",
    default: || None,
    codec: Some(AttachmentCodec {
        encode: |owner| {
            let mut data = Compound::new();
            if let Some(owner) = owner {
                data.insert(
                    "owner".into(),
                    Tag::String(format!("{owner:032x}").as_str().into()),
                );
            }
            Ok(data)
        },
        decode: |data| decode_owner(data).ok_or(AttachmentError::Decode),
    }),
    copy_on_death: false,
    sync: false,
};

fn decode_owner(data: &Compound) -> Option<Option<u128>> {
    match data.get(&"owner".into()) {
        None => Some(None),
        Some(Tag::String(owner)) => Some(Some(parse_uuid(&owner.to_string().ok()?)?)),
        _ => None,
    }
}

pub(crate) fn marked(host: &dyn Host, entity: BlockEntityRef) -> bool {
    has_saved_marker(|namespace, name| host.block_entity_saved_attachment(entity, namespace, name))
}

pub(crate) fn has_saved_marker(read: impl FnOnce(&str, &str) -> Option<Compound>) -> bool {
    read(OWNER.namespace, OWNER.name)
        .and_then(|data| decode_owner(&data))
        .is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Marker {
    Missing,
    Invalid,
    Placer(Option<u128>),
}

impl Marker {
    fn read(data: Option<&Compound>) -> Self {
        match data {
            None => Self::Missing,
            Some(data) => decode_owner(data).map_or(Self::Invalid, Self::Placer),
        }
    }

    fn permits(self, expected: Option<u128>, check: impl FnOnce(u128) -> bool) -> bool {
        self == Self::Placer(expected) && expected.is_none_or(check)
    }
}

fn marker(host: &dyn Host, entity: BlockEntityRef) -> Marker {
    Marker::read(
        host.block_entity_saved_attachment(entity, OWNER.namespace, OWNER.name)
            .as_ref(),
    )
}

pub(crate) struct Placement;

#[mod_api::horizon_part]
impl ItemPart for Placement {
    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else {
            return None;
        };
        if !BLOCK_PLACER.matches(host, event.stack) {
            return None;
        }
        let player = host.player(event.player)?;
        if research::can_use(host, player, &RESEARCH) {
            return None;
        }
        let _ = player.tell(
            host,
            Text::literal("Unlock the Block Placer with /sf research block_placer."),
        );
        Some(InteractionResult::Fail)
    }

    fn on_block_placed_by(&self, host: &mut dyn ServerHost, event: &mut OnBlockPlacedByEvent<'_>) {
        if let Some(player) = event.placer
            && BLOCK_PLACER.matches(host, event.stack)
        {
            let _ = OWNER.set(host, Holder::BlockEntity(event.pos), Some(player.uuid()));
        }
    }
}

fn block_is(host: &dyn Host, level: LevelRef, pos: Pos, id: &str) -> bool {
    level
        .block(host, pos)
        .is_some_and(|block| block.id(host) == id)
}

fn empty(host: &dyn Host, level: LevelRef, pos: Pos) -> Option<BlockState> {
    let state = level.block_state(host, pos)?;
    matches!(
        state.block().id(host).as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
    .then_some(state)
}

fn below([x, y, z]: Pos) -> Pos {
    [x, y.saturating_sub(1), z]
}

const PAPER_EXCLUDED_TAGS: &[&str] = &[
    "minecraft:saplings",
    "minecraft:wooden_pressure_plates",
    "minecraft:pressure_plates",
    "minecraft:carpets",
    "minecraft:wool_carpets",
    "minecraft:beds",
    "minecraft:buttons",
    "minecraft:signs",
    "minecraft:doors",
    "minecraft:rails",
    "minecraft:small_flowers",
    "minecraft:coral_blocks",
    "minecraft:corals",
    "minecraft:banners",
];

const PAPER_EXCLUDED_BLOCKS: &[&str] = &[
    "torch",
    "redstone_torch",
    "soul_torch",
    "stone_pressure_plate",
    "light_weighted_pressure_plate",
    "heavy_weighted_pressure_plate",
    "lilac",
    "rose_bush",
    "peony",
    "tall_grass",
    "large_fern",
    "sunflower",
    "red_mushroom",
    "brown_mushroom",
    "crimson_fungus",
    "warped_fungus",
    "sugar_cane",
    "cactus",
    "bamboo",
    "vine",
    "ladder",
    "chorus_plant",
    "chorus_flower",
    "snow",
    "lever",
    "repeater",
    "tripwire_hook",
    "lily_pad",
    "dead_bush",
    "fern",
    "sea_pickle",
    "nether_wart",
    "seagrass",
    "tall_seagrass",
    "kelp",
    "bell",
    "lantern",
    "grass",
    "soul_lantern",
    "nether_sprouts",
    "crimson_roots",
    "twisting_vines",
    "warped_roots",
    "weeping_vines",
    "short_grass",
];

const PAPER_UNBREAKABLE: &[&str] = &[
    "command_block",
    "chain_command_block",
    "repeating_command_block",
    "bedrock",
    "barrier",
    "nether_portal",
    "end_portal",
    "end_portal_frame",
    "end_gateway",
    "structure_block",
    "structure_void",
    "jigsaw",
];

fn allowed_material(
    host: &dyn Host,
    level: LevelRef,
    target: Pos,
    material: &str,
    block: BlockKey,
    banned: Option<&[String]>,
) -> bool {
    let Some(vanilla) = material.strip_prefix("minecraft:") else {
        return true;
    };
    if vanilla == "cake" {
        let support = below(target);
        return level.block_state(host, support).is_some_and(|state| {
            level
                .block_shape(host, state, support, BlockShapeKind::Collision)
                .is_some_and(|boxes| !boxes.is_empty())
        });
    }
    if PAPER_EXCLUDED_BLOCKS.contains(&vanilla)
        || PAPER_EXCLUDED_TAGS
            .iter()
            .any(|tag| host.block_in_tag(block, tag) == Some(true))
    {
        return false;
    }
    !banned.map_or_else(
        || PAPER_UNBREAKABLE.contains(&vanilla),
        |blocks| {
            blocks.iter().any(|entry| {
                entry.eq_ignore_ascii_case(vanilla) || entry.eq_ignore_ascii_case(material)
            })
        },
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CustomBlock {
    OutputChest,
    Altar(Kind),
    ReinforcedSpawner,
    Rainbow(Kind),
    Organic(Kind),
    Network(Kind),
}

impl CustomBlock {
    fn kind(self) -> Kind {
        match self {
            Self::OutputChest => OUTPUT_CHEST,
            Self::Altar(kind) | Self::Rainbow(kind) | Self::Organic(kind) | Self::Network(kind) => {
                kind
            }
            Self::ReinforcedSpawner => crate::spawner_repair::REINFORCED_SPAWNER,
        }
    }
}

fn placeable_custom(id: &str) -> Option<CustomBlock> {
    if id == crate::spawner_repair::REINFORCED_SPAWNER.id() {
        return Some(CustomBlock::ReinforcedSpawner);
    }
    if id == OUTPUT_CHEST.id() {
        return Some(CustomBlock::OutputChest);
    }
    if let Some(kind) = crate::ancient_altar::paper_device(id) {
        return Some(CustomBlock::Altar(kind));
    }
    if !crate::ticker_policy::Tickers::current().allows(id) {
        return None;
    }
    if let Some((_, block)) = crate::rainbow::block(id) {
        return Some(CustomBlock::Rainbow(block.kind));
    }
    if let Some((kind, _)) = crate::food_machines::product(id) {
        return Some(CustomBlock::Organic(kind));
    }
    let component = Component::for_item(id)?;
    if matches!(
        component,
        Component::Android
            | Component::EnergyRegulator
            | Component::CargoInput
            | Component::CargoOutput { .. }
            | Component::GpsTransmitter { .. }
    ) || matches!(
        id,
        "GEO_MINER"
            | "XP_COLLECTOR"
            | "GPS_TELEPORTATION_MATRIX"
            | "GPS_ACTIVATION_DEVICE_PERSONAL"
            | "DUCT_TAPE"
    ) {
        return None;
    }
    Some(CustomBlock::Network(
        crate::network_runtime::placeable_item(id)?,
    ))
}

fn custom_name(stack: &ItemStack) -> Option<String> {
    let name = stack
        .components()?
        .as_nbt()
        .get(&"minecraft:custom_name".into())?;
    let literal = match name {
        Tag::String(value) => value,
        Tag::Compound(data) => match data.get(&"text".into())? {
            Tag::String(value) => value,
            _ => return None,
        },
        _ => return None,
    };
    literal.to_string().ok()
}

struct Attempt {
    level: LevelRef,
    source: Pos,
    carrier: BlockEntityRef,
    owner: Option<u128>,
    target: Pos,
    resource: ItemResource,
    placement: BlockState,
    custom: Option<CustomBlock>,
    name: Option<String>,
    handler_item: Option<ItemStack>,
}

#[derive(Default)]
struct Queue {
    pending: BTreeMap<TaskId, Attempt>,
    ready: Vec<Attempt>,
}

#[derive(Default)]
pub(crate) struct Placers {
    queue: Mutex<Queue>,
    banned: Mutex<Option<Vec<String>>>,
}

impl Placers {
    pub(crate) fn configure(&self, banned: Option<Vec<String>>) {
        *self.banned.lock().unwrap() = banned;
    }

    fn allows(
        &self,
        host: &dyn Host,
        level: LevelRef,
        target: Pos,
        material: &str,
        block: BlockKey,
    ) -> bool {
        block.id(host) == material
            && allowed_material(
                host,
                level,
                target,
                material,
                block,
                self.banned.lock().unwrap().as_deref(),
            )
    }

    pub(crate) fn clear(&self) {
        *self.queue.lock().unwrap() = Queue::default();
    }

    pub(crate) fn unload(&self, host: &dyn Host, dimension: &str) {
        let mut queue = self.queue.lock().unwrap();
        let still_open =
            |attempt: &Attempt| attempt.level.dimension().id(host).as_deref() != Some(dimension);
        queue.pending.retain(|_, attempt| still_open(attempt));
        queue.ready.retain(still_open);
    }

    pub(crate) fn selected(
        &self,
        host: &mut dyn ServerHost,
        event: &DispenserSelectedEvent<'_>,
    ) -> Flow {
        if crate::availability::use_denial(event.dimension, BLOCK_PLACER.id()).is_some() {
            return Flow::Continue;
        }
        let Some(level) = host.level(event.dimension) else {
            return Flow::Continue;
        };
        let Some(carrier) = host.block_entity(level, event.pos) else {
            return Flow::Continue;
        };
        let source = marker(host, carrier);
        if source == Marker::Missing || block_is(host, level, below(event.pos), "minecraft:hopper")
        {
            return Flow::Continue;
        }
        let Marker::Placer(owner) = source else {
            return Flow::Cancel;
        };
        if owner.is_some_and(|owner| !level.allow_device_placement(host, owner, event.target)) {
            return Flow::Cancel;
        }
        let material = event.stack.item().id(host);
        if material.starts_with("minecraft:") && material.ends_with("shulker_box") {
            return Flow::Continue;
        }
        if event.viewed || empty(host, level, event.target).is_none() {
            return Flow::Cancel;
        }
        let Some(block) = host.item_block(event.stack.item()) else {
            return Flow::Cancel;
        };
        if !self.allows(host, level, event.target, &material, block) {
            return Flow::Cancel;
        }
        let Some(placement) = host.block_state_default(block) else {
            return Flow::Cancel;
        };
        let custom = match item_id(event.stack) {
            Some(id) if crate::availability::use_denial(event.dimension, &id).is_some() => {
                return Flow::Cancel;
            }
            Some(id) => match placeable_custom(&id) {
                Some(CustomBlock::OutputChest)
                    if !crate::output_chest::enabled(event.dimension) =>
                {
                    return Flow::Cancel;
                }
                Some(custom) if custom.kind().matches(host, event.stack) => Some(custom),
                _ => return Flow::Cancel,
            },
            None => None,
        };
        let Some(edited) = edit_placement(host, event) else {
            return Flow::Cancel;
        };
        if let Ok(task) = host.schedule_task(DELAY, 0) {
            self.queue.lock().unwrap().pending.insert(
                task,
                Attempt {
                    level,
                    source: event.pos,
                    carrier,
                    owner,
                    target: event.target,
                    resource: ItemResource::of(event.stack),
                    placement,
                    name: if custom.is_none() {
                        custom_name(event.stack)
                    } else {
                        None
                    },
                    handler_item: (custom == Some(CustomBlock::ReinforcedSpawner))
                        .then_some(edited),
                    custom,
                },
            );
        }
        Flow::Cancel
    }

    pub(crate) fn due(
        &self,
        host: &mut dyn ServerHost,
        event: &ScheduledTaskEvent<'_>,
        networks: &Mutex<Networks>,
    ) {
        if event.owner != "slimefun" {
            return;
        }
        let attempt = self.queue.lock().unwrap().pending.remove(&event.id);
        let Some(attempt) = attempt else {
            return;
        };
        if attempt.level.in_place(host) {
            attempt.place(host, networks, self);
        } else if host.block_entity(attempt.level, attempt.source) == Some(attempt.carrier) {
            self.queue.lock().unwrap().ready.push(attempt);
        }
    }

    pub(crate) fn tick(
        &self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        networks: &Mutex<Networks>,
    ) {
        let work: Vec<_> = self
            .queue
            .lock()
            .unwrap()
            .ready
            .extract_if(.., |entry| entry.level == level)
            .collect();
        for attempt in work {
            attempt.place(host, networks, self);
        }
    }
}

fn edit_placement(
    host: &mut dyn ServerHost,
    event: &DispenserSelectedEvent<'_>,
) -> Option<ItemStack> {
    let mut original = event.stack.clone();
    original.set_count(1).ok()?;
    let context = serde_json::json!({
        "dimension": event.dimension,
        "block_placer": event.pos,
        "target": event.target,
    });
    crate::item_action::edit_bounded_stack(host, "slimefun:block_placer_place", context, &original)
}

fn consume_for_placement(
    host: &mut dyn ServerHost,
    level: LevelRef,
    source: Pos,
    resource: &ItemResource,
    place: impl FnOnce(&mut dyn ServerHost) -> Result<(), ()>,
) -> Result<(), ()> {
    let items = level.capability(host, &ITEMS, source, None).ok_or(())?;
    host.transaction(|host, tx| {
        // CraftInventory.removeItem matches the full resource in inventory order.
        if !(0..SLOTS.min(items.size(host))).any(|slot| {
            items.resource(host, slot).as_ref() == Some(resource)
                && items.extract(host, tx, slot, resource, 1) == 1
        }) {
            return Err(());
        }
        place(host)
    })
}

impl Attempt {
    fn place(self, host: &mut dyn ServerHost, networks: &Mutex<Networks>, placers: &Placers) {
        let dimension = host.dimension();
        if crate::availability::use_denial(dimension, BLOCK_PLACER.id()).is_some()
            || self.custom.is_some_and(|custom| {
                crate::availability::use_denial(dimension, custom.kind().id()).is_some()
            })
            || (self.custom == Some(CustomBlock::OutputChest)
                && !crate::output_chest::enabled(dimension))
        {
            return;
        }
        // The event and actual write are separated by two ticks. Re-read the
        // authority, support and material policy before touching the dispenser.
        if host.block_entity(self.level, self.source) != Some(self.carrier)
            || !marker(host, self.carrier).permits(self.owner, |owner| {
                self.level.allow_device_placement(host, owner, self.target)
            })
            || !placers.allows(
                host,
                self.level,
                self.target,
                &self.resource.item().id(host),
                self.placement.block(),
            )
        {
            return;
        }
        let Some(expected) = empty(host, self.level, self.target) else {
            return;
        };
        // Paper emits the effect even when the matching material was removed during the delay.
        let _ = self
            .level
            .block_break_effect(host, self.target, self.placement);
        let (level, target) = (self.level, self.target);
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let _ = consume_for_placement(host, level, self.source, &self.resource, |host| {
            if host.block_entity(level, self.source) != Some(self.carrier)
                || marker(host, self.carrier) != Marker::Placer(self.owner)
                || level.block_state(host, target) != Some(expected)
                || level.set_block(host, target, self.placement, flags) != Ok(true)
            {
                return Err(());
            }
            // A chest or pane can connect to neighbours during set_block. Record
            // the actual state so a failed marker write can undo that placement.
            let installed = self.custom.as_ref().and_then(|_| {
                let state = level.block_state(host, target)?;
                (state.block() == self.placement.block())
                    .then(|| (state, host.block_entity(level, target)))
            });
            if self.custom.is_some() && installed.is_none() {
                return Err(());
            }
            let marked = match self.custom {
                Some(CustomBlock::OutputChest) => {
                    crate::output_chest::restore_paper_marker(host, level, target)
                }
                Some(CustomBlock::Altar(kind)) => crate::ancient_altar::restore_paper(
                    host,
                    level,
                    target,
                    kind,
                    &toml::Table::new(),
                )
                .is_ok(),
                Some(CustomBlock::Rainbow(kind)) => {
                    crate::rainbow::placed::restore_paper(host, level, target, kind.id()).is_ok()
                }
                Some(CustomBlock::Organic(_)) => crate::food_machines::place_product(
                    host,
                    level,
                    target,
                    self.resource.as_stack(),
                ),
                Some(CustomBlock::ReinforcedSpawner) => crate::spawner_repair::place_repaired(
                    host,
                    level,
                    target,
                    // Paper's placement holds the original item while the handler
                    // reads the possibly replaced stack from BlockPlacerPlaceEvent.
                    self.handler_item
                        .as_ref()
                        .unwrap_or(self.resource.as_stack()),
                ),
                Some(CustomBlock::Network(kind)) => networks
                    .lock()
                    .unwrap()
                    .restore(
                        host,
                        level,
                        target,
                        kind.id(),
                        &toml::Table::new(),
                        &toml::Table::new(),
                    )
                    .is_ok(),
                None => {
                    if let Some(name) = &self.name
                        && let Some(entity) = host.block_entity(level, target)
                    {
                        let _ = entity.set_name(host, Some(name));
                    }
                    true
                }
            };
            if marked {
                return Ok(());
            }
            if let Some((state, entity)) = installed
                && level.block_state(host, target) == Some(state)
                && host.block_entity(level, target) == entity
            {
                let _ = level.set_block(host, target, expected, flags);
            }
            Err(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_placer_marker_preserves_the_owner_and_distinguishes_legacy_from_bad_data() {
        let codec = OWNER.codec.as_ref().unwrap();
        let owner = 0x4756f182_1f24_418f_96b1_2761dcd2edb0;
        assert_eq!(
            (codec.decode)(&(codec.encode)(&Some(owner)).unwrap()),
            Ok(Some(owner))
        );
        assert_eq!((codec.decode)(&Compound::new()), Ok(None));
        let data = Compound::from([("owner".into(), Tag::String("broken".into()))]);
        assert!(matches!(
            (codec.decode)(&data),
            Err(AttachmentError::Decode)
        ));
        let paper = Compound::from([(
            "owner".into(),
            Tag::String("4756f182-1f24-418f-96b1-2761dcd2edb0".into()),
        )]);
        assert_eq!(decode_owner(&paper), Some(Some(owner)));
        assert_eq!(Marker::read(None), Marker::Missing);
        assert_eq!(Marker::read(Some(&data)), Marker::Invalid);
        assert!(!Marker::Invalid.permits(None, |_| true));
        assert!(!Marker::Missing.permits(None, |_| true));
        let current = Marker::read(Some(&paper));
        assert!(current.permits(Some(owner), |id| id == owner));
        assert!(!current.permits(Some(owner), |_| false));
        assert!(!current.permits(Some(owner + 1), |_| true));
        assert!(!current.permits(None, |_| true));
        let legacy = Marker::read(Some(&Compound::new()));
        assert!(legacy.permits(None, |_| panic!("legacy devices have no owner")));
        assert!(!legacy.permits(Some(owner), |_| true));
    }

    #[test]
    fn only_paper_placeable_custom_machines_can_be_installed_by_the_placer() {
        assert_eq!(placeable_custom("BLOCK_PLACER"), None);
        assert_eq!(
            placeable_custom("CARGO_NODE"),
            Some(CustomBlock::Network(crate::network_recipes::CARGO_NODE))
        );
        assert_eq!(placeable_custom("CARGO_NODE_INPUT"), None);
        assert_eq!(placeable_custom("CARGO_NODE_OUTPUT_ADVANCED"), None);
        assert_eq!(placeable_custom("CARGO_NODE_OUTPUT"), None);
        assert_eq!(placeable_custom("ENERGY_REGULATOR"), None);
        assert_eq!(placeable_custom("DUCT_TAPE"), None);
        assert_eq!(placeable_custom("BROKEN_SPAWNER"), None);
        assert_eq!(placeable_custom("PROGRAMMABLE_ANDROID"), None);
        assert_eq!(placeable_custom("PROGRAMMABLE_ANDROID_MINER"), None);
        assert_eq!(placeable_custom("PROGRAMMABLE_ANDROID_2_FARMER"), None);
        assert_eq!(placeable_custom("CHRISTMAS_COOKIE"), None);
        for id in [
            "RAINBOW_GLASS",
            "RAINBOW_GLASS_PANE_XMAS",
            "RAINBOW_WOOL_VALENTINE",
        ] {
            assert_eq!(
                placeable_custom(id),
                Some(CustomBlock::Rainbow(crate::rainbow::item(id).unwrap()))
            );
        }
        for id in ["ORGANIC_FOOD_CARROT", "FERTILIZER_WHEAT"] {
            assert_eq!(
                placeable_custom(id),
                Some(CustomBlock::Organic(
                    crate::food_machines::product(id).unwrap().0
                ))
            );
        }
        assert_eq!(
            placeable_custom("REINFORCED_SPAWNER"),
            Some(CustomBlock::ReinforcedSpawner)
        );
        assert_eq!(
            placeable_custom("ELECTRIC_FURNACE"),
            Some(CustomBlock::Network(crate::items::ELECTRIC_FURNACE))
        );
        assert_eq!(
            placeable_custom("ANCIENT_PEDESTAL"),
            Some(CustomBlock::Altar(crate::ancient_altar::ANCIENT_PEDESTAL))
        );
        assert_eq!(CRAFTING.inputs[4], Some(ELECTRIC_MOTOR));
        assert_eq!(CRAFTING.research.cost, 17);
    }

    #[test]
    fn delayed_placement_matches_the_entire_stack_and_refunds_a_failed_install() {
        use mod_api::{
            __private::{ModPhase, PhaseOwner},
            Identifier,
            testing::FakeHost,
        };

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [3, 65, -4];
        host.registries
            .resolve_items(
                ["minecraft:player_head", "minecraft:stone"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let food = crate::food_machines::product("ORGANIC_FOOD_CARROT")
            .unwrap()
            .0;
        let other = crate::food_machines::product("FERTILIZER_CARROT")
            .unwrap()
            .0;
        let mut forged = Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap();
        forged
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data(food.id()),
            )]))
            .unwrap();
        assert_eq!(item_id(&forged).as_deref(), Some(food.id()));
        assert!(
            !placeable_custom(food.id())
                .unwrap()
                .kind()
                .matches(&host, &forged)
        );
        let target = ItemResource::of(&food.stack(&host, 1).unwrap());
        let mut expected = vec![None; SLOTS];
        expected[0] = other.stack(&host, 1);
        expected[3] = food.stack(&host, 3);
        expected[6] = food.stack(&host, 1);
        host.level
            .block_entity(pos)
            .with_items(SLOTS)
            .items
            .as_mut()
            .unwrap()
            .slots = expected.clone();
        assert!(consume_for_placement(&mut host, level, pos, &target, |_| Err(())).is_err());
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            expected
        );
        assert!(consume_for_placement(&mut host, level, pos, &target, |_| Ok(())).is_ok());
        expected[3] = food.stack(&host, 2);
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            expected
        );
        expected[3] = None;
        expected[6] = None;
        host.level.block_entity(pos).items.as_mut().unwrap().slots = expected.clone();
        assert!(
            consume_for_placement(&mut host, level, pos, &target, |_| panic!("wrong product"))
                .is_err()
        );
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            expected
        );
    }

    #[test]
    fn paper_placer_import_is_atomic_and_does_not_refill_dispensed_items() {
        use mod_api::{
            __private::{ModPhase, PhaseOwner},
            Identifier,
            testing::FakeHost,
        };

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [-1, 65, 9];
        host.registries
            .resolve_items(
                ["minecraft:stone", "minecraft:dirt"].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let stone = Kind::Vanilla("minecraft:stone").stack(&host, 2).unwrap();
        let dirt = Kind::Vanilla("minecraft:dirt").stack(&host, 1).unwrap();
        let row: toml::Table = r#"
            paper_inventory = "archive"
            paper_items = [{slot=1, id="minecraft:stone", count=2}, {slot=5, id="minecraft:dirt", count=1}]
        "#.parse().unwrap();
        let restore = |host: &mut dyn ServerHost| {
            restore_contents(
                host,
                level,
                pos,
                Some(42),
                &row,
                BTreeMap::from([(1, stone.clone()), (5, dirt.clone())]),
            )
        };
        host.level
            .block_entity(pos)
            .with_items(SLOTS)
            .items
            .as_mut()
            .unwrap()
            .slots[5] = Some(stone.clone());
        assert!(restore(&mut host).is_err());
        let slots = &mut host.level.block_entity(pos).items.as_mut().unwrap().slots;
        assert!(slots[1].is_none());
        assert_eq!(slots[5].as_ref(), Some(&stone));
        slots[5] = None;
        let aborted = host.transaction(|host, _| {
            restore(host).unwrap();
            Err::<(), ()>(())
        });
        assert_eq!(aborted, Err(()));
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
        restore(&mut host).unwrap();
        let slots = &mut host.level.block_entity(pos).items.as_mut().unwrap().slots;
        assert_eq!(slots[1].as_ref(), Some(&stone));
        assert_eq!(slots[5].as_ref(), Some(&dirt));
        slots[1] = None;
        restore(&mut host).unwrap();
        assert!(host.level.block_entity(pos).items.as_ref().unwrap().slots[1].is_none());
    }
}

pub(crate) fn restore_drop(
    level: &dyn LevelHost,
    event: &mut BlockDropsEvent<'_>,
    shell: crate::block_drops::Shell,
) {
    let Some(entity) = event.block_entity else {
        return;
    };
    if !has_saved_marker(|namespace, name| {
        level.block_entity_saved_attachment(entity, namespace, name)
    }) {
        return;
    }
    shell.restore(level, event, BLOCK_PLACER);
}

pub(crate) fn restore_paper(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    row: &toml::Table,
) -> Result<String, String> {
    let metadata = row
        .get("metadata")
        .and_then(toml::Value::as_table)
        .ok_or("Missing Paper Block Placer metadata.")?;
    let owner = metadata
        .get("owner")
        .map(|value| {
            value
                .as_str()
                .and_then(parse_uuid)
                .ok_or("Invalid Paper Block Placer owner UUID.")
        })
        .transpose()?;
    if !level.in_place(host) || !block_is(host, level, pos, BLOCK_PLACER.material()) {
        return Err("Load the imported Block Placer's dispenser in the active dimension.".into());
    }
    let carrier = host
        .block_entity(level, pos)
        .ok_or("The imported Block Placer has no live dispenser inventory.")?;
    if crate::ancient_altar::marked(host, carrier)
        || host
            .block_entity_saved_attachment(carrier, "slimefun", "network_state")
            .is_some()
    {
        return Err("This dispenser already belongs to another Slimefun device.".into());
    }
    match marker(host, carrier) {
        Marker::Invalid => return Err("The live Block Placer owner is unreadable.".into()),
        Marker::Placer(existing) if existing != owner => {
            return Err("The live Block Placer already has a different owner.".into());
        }
        _ => {}
    }
    let archived = if row.contains_key("paper_inventory") {
        storage::validate_inventory_preset(row, BLOCK_PLACER.id())?;
        storage::decode_archived_slots(host, row, SLOTS as u32)?
    } else {
        Default::default()
    };
    restore_contents(host, level, pos, owner, row, archived)
}

fn restore_contents(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    owner: Option<u128>,
    row: &toml::Table,
    archived: BTreeMap<u32, ItemStack>,
) -> Result<String, String> {
    let receipt = if row.contains_key("paper_inventory") {
        let Some(receipt) = storage::prepare_menu_receipt(host, pos, row, BLOCK_PLACER.id())?
        else {
            return Ok("The Paper inventory for BLOCK_PLACER was already restored.".into());
        };
        Some(receipt)
    } else {
        None
    };
    let items = level
        .capability(host, &ITEMS, pos, None)
        .ok_or("The imported dispenser has no item slots.")?;
    if items.size(host) != SLOTS {
        return Err("Unexpected Block Placer inventory size.".into());
    }
    host.transaction(|host, tx| {
        for (slot, stack) in archived {
            let slot = slot as usize;
            let resource = ItemResource::of(&stack);
            match items.resource(host, slot) {
                Some(live) if live == resource && items.amount(host, slot) == stack.count() => {}
                None if items.insert(host, tx, slot, &resource, stack.count()) == stack.count() => {
                }
                _ => {
                    return Err(
                        "A live dispenser slot differs from the archived Block Placer inventory."
                            .into(),
                    );
                }
            }
        }
        OWNER
            .set(host, Holder::BlockEntity(pos), owner)
            .map_err(|_| "The dispenser cannot store its Block Placer owner.")?;
        if let Some(receipt) = receipt {
            receipt.save(host)?;
        }
        Ok("Restored the Slimefun Block Placer.".into())
    })
}
