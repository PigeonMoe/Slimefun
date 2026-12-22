// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeSet;
use std::sync::RwLock;

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, BlockDropsEvent, Compound, Holder, Host,
    HostSide, HostTransaction, ITEMS, InteractionResult, ItemPart, ItemResource, ItemStack,
    LevelHost, LevelRef, OnBlockPlacedByEvent, ServerHost, Tag, Text, UseOnEvent,
};

use crate::items::OUTPUT_CHEST;
use crate::machine::deposit_into;

struct Availability {
    enabled: bool,
    disabled_worlds: BTreeSet<String>,
}

impl Availability {
    const DEFAULT: Self = Self {
        enabled: true,
        disabled_worlds: BTreeSet::new(),
    };

    fn read(config: &toml::Table) -> Self {
        let enabled = config
            .get("output-chest-enabled")
            .and_then(toml::Value::as_bool)
            .unwrap_or(true);
        let disabled_worlds = config
            .get("worlds")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flatten()
            .filter(|(_, settings)| {
                settings
                    .get("output-chest-enabled")
                    .and_then(toml::Value::as_bool)
                    == Some(false)
            })
            .map(|(world, _)| world.clone())
            .collect();
        Self {
            enabled,
            disabled_worlds,
        }
    }

    fn allows(&self, dimension: &str) -> bool {
        self.enabled && !self.disabled_worlds.contains(dimension)
    }
}

static AVAILABILITY: RwLock<Availability> = RwLock::new(Availability::DEFAULT);

pub(crate) fn configure(config: &toml::Table) {
    *AVAILABILITY.write().unwrap() = Availability::read(config);
}

pub(crate) fn globally_enabled() -> bool {
    AVAILABILITY.read().unwrap().enabled
}

pub(crate) fn enabled(dimension: &str) -> bool {
    AVAILABILITY.read().unwrap().allows(dimension)
}

static MARKER: AttachmentType<bool> = AttachmentType {
    namespace: "slimefun",
    name: "output_chest",
    default: || false,
    codec: Some(AttachmentCodec {
        encode: |value| {
            Ok(Compound::from([(
                "placed".into(),
                Tag::Byte(i8::from(*value)),
            )]))
        },
        decode: |value| match value.get(&"placed".into()) {
            Some(Tag::Byte(1)) => Ok(true),
            Some(Tag::Byte(0)) => Ok(false),
            _ => Err(AttachmentError::Decode),
        },
    }),
    copy_on_death: false,
    sync: false,
};

pub(crate) struct ChestPlacement;

#[mod_api::horizon_part]
impl ItemPart for ChestPlacement {
    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else {
            return None;
        };
        if !OUTPUT_CHEST.matches(host, event.stack) {
            return None;
        }
        let player = host.player(event.player)?;
        let message = if !enabled(host.dimension()) {
            "The output chest is disabled in this world."
        } else if !crate::research::can_use(host, player, &crate::recipes::CHEST_RESEARCH) {
            "Unlock the output chest with /sf research output_chest."
        } else {
            return None;
        };
        let _ = player.tell(host, Text::literal(message));
        Some(InteractionResult::Fail)
    }

    fn on_block_placed_by(&self, host: &mut dyn ServerHost, event: &mut OnBlockPlacedByEvent<'_>) {
        if event.placer.is_some() && OUTPUT_CHEST.matches(host, event.stack) {
            let _ = MARKER.set(host, Holder::BlockEntity(event.pos), true);
        }
    }
}

pub(crate) fn restore_paper_marker(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
) -> bool {
    if !level.in_place(host)
        || !host.block_key("minecraft:chest").is_some_and(|chest| {
            level
                .block_state(host, pos)
                .is_some_and(|state| state.block() == chest)
        })
    {
        return false;
    }
    let holder = Holder::BlockEntity(pos);
    matches!(MARKER.get_existing(host, holder), Ok(Some(true)))
        || MARKER.set(host, holder, true).is_ok()
}

/// Paper's output selection follows faces in this exact order. A chest with
/// insufficient space leaves its inventory untouched before the next candidate.
pub(crate) fn try_deposit(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dispenser: [i32; 3],
    stack: &ItemStack,
) -> bool {
    try_deposit_with_extra(host, level, dispenser, stack, None, false)
}

pub(crate) fn route_hand_output(
    host: &mut dyn ServerHost,
    level: LevelRef,
    adjacent_to: [i32; 3],
    drop_at: [i32; 3],
    chest_probe: Option<&ItemStack>,
    stack: &ItemStack,
) -> bool {
    if let Some((pos, slots)) = paper_output_chest(host, level, adjacent_to, chest_probe) {
        // Paper ignores Inventory.addItem's leftover after picking this chest.
        let _: Result<(), ()> = host.transaction(|host, tx| {
            let _ = deposit_into(host, tx, level, pos, 0..slots, stack, stack.count());
            Ok(())
        });
        return true;
    }
    let [x, y, z] = crate::random::natural_drop_position(host, level, drop_at);
    level
        .spawn_item(host, x, y, z, stack.clone(), 10)
        .is_ok_and(|item| item.is_some())
}

pub(crate) fn paper_output_chest(
    host: &mut dyn ServerHost,
    level: LevelRef,
    anchor: [i32; 3],
    stack: Option<&ItemStack>,
) -> Option<([i32; 3], usize)> {
    let mut output = None;
    visit_output_chests(host, level, anchor, |host, pos| {
        output = paper_fitting_slots(host, level, pos, stack).map(|slots| (pos, slots));
        output.is_some()
    });
    output
}

pub(crate) fn paper_fitting_slots(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    stack: Option<&ItemStack>,
) -> Option<usize> {
    let handler = level.capability(host, &ITEMS, pos, None)?;
    let slots = handler.size(host);
    let Some(stack) = stack else {
        return (0..slots)
            .any(|slot| handler.resource(host, slot).is_none())
            .then_some(slots);
    };
    let mut fit = PaperFit::new(stack);
    for slot in 0..slots {
        let current = handler.resource(host, slot);
        let amount = current.as_ref().map_or(0, |_| handler.amount(host, slot));
        let current_limit = current
            .as_ref()
            .map_or(0, |current| handler.capacity(host, slot, current));
        let output_limit = handler.capacity(host, slot, &fit.resource);
        if fit.add_slot(
            host,
            current.as_ref().map(ItemResource::as_stack),
            amount,
            current_limit,
            output_limit,
        ) {
            return Some(slots);
        }
    }
    None
}

/// Dough admits one empty slot or one comparable pile with room. The actual
/// insertion may use several slots, but still requires exact Minecraft components.
pub(crate) struct PaperFit<'a> {
    stack: &'a ItemStack,
    resource: ItemResource,
    paper_eligible: bool,
    exact_room: u32,
}

impl<'a> PaperFit<'a> {
    pub(crate) fn new(stack: &'a ItemStack) -> Self {
        Self {
            stack,
            resource: ItemResource::of(stack),
            paper_eligible: false,
            exact_room: 0,
        }
    }

    pub(crate) fn add_slot(
        &mut self,
        host: &dyn ServerHost,
        current: Option<&ItemStack>,
        amount: u32,
        current_limit: u32,
        output_limit: u32,
    ) -> bool {
        self.paper_eligible |= current.is_none_or(|current| {
            current_limit.saturating_sub(amount) >= self.stack.count()
                && paper_can_stack(host, current, self.stack)
        });
        if current.is_none_or(|current| self.resource.matches(current)) {
            self.exact_room = self
                .exact_room
                .saturating_add(output_limit.saturating_sub(amount));
        }
        self.paper_eligible && self.exact_room >= self.stack.count()
    }
}

pub(crate) fn paper_can_stack(host: &dyn ServerHost, a: &ItemStack, b: &ItemStack) -> bool {
    let has_meta =
        |item: &ItemStack| item.components().is_some() || item.damage_component().is_some();
    if a.item() != b.item() || has_meta(a) != has_meta(b) || a.damage() != b.damage() {
        return false;
    }
    if matches!(
        a.item().id(host).as_str(),
        "minecraft:leather_helmet"
            | "minecraft:leather_chestplate"
            | "minecraft:leather_leggings"
            | "minecraft:leather_boots"
            | "minecraft:leather_horse_armor"
    ) && leather_color(a) != leather_color(b)
    {
        return false;
    }
    let same_name = match (
        component(a, "minecraft:custom_name"),
        component(b, "minecraft:custom_name"),
    ) {
        (Some(a), Some(b)) => crate::network_runtime::same_paper_text(host, a, b),
        (None, None) => true,
        _ => false,
    };
    let a_lore = lore(a);
    let b_lore = lore(b);
    same_name
        && crate::network_runtime::paper_model_data(a)
            == crate::network_runtime::paper_model_data(b)
        && enchantments(a) == enchantments(b)
        && a_lore.len() == b_lore.len()
        && a_lore
            .iter()
            .zip(b_lore)
            .all(|(a, b)| crate::network_runtime::same_paper_text(host, a, b))
}

fn component<'a>(stack: &'a ItemStack, key: &str) -> Option<&'a Tag> {
    stack.components()?.as_nbt().get(&key.into())
}

fn leather_color(stack: &ItemStack) -> i32 {
    match component(stack, "minecraft:dyed_color") {
        Some(Tag::Int(color)) => *color,
        Some(color) => match color.get("rgb") {
            Some(Tag::Int(color)) => *color,
            _ => 0xa06540,
        },
        None => 0xa06540,
    }
}

fn enchantments(stack: &ItemStack) -> Option<&Compound> {
    let Tag::Compound(data) = component(stack, "minecraft:enchantments")? else {
        return None;
    };
    let levels = match data.get(&"levels".into()) {
        Some(Tag::Compound(levels)) => levels,
        _ => data,
    };
    (!levels.is_empty()).then_some(levels)
}

fn lore(stack: &ItemStack) -> &[Tag] {
    match component(stack, "minecraft:lore") {
        Some(Tag::List(lines)) => lines,
        _ => &[],
    }
}

pub(crate) fn try_deposit_with_extra(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dispenser: [i32; 3],
    stack: &ItemStack,
    extra: Option<&ItemStack>,
    require_empty: bool,
) -> bool {
    try_deposit_matching(
        host,
        level,
        dispenser,
        stack,
        extra,
        require_empty,
        |_, _| true,
    )
}

pub(crate) fn try_deposit_checked(
    host: &mut dyn ServerHost,
    level: LevelRef,
    origin: [i32; 3],
    stack: &ItemStack,
) -> bool {
    try_deposit_matching(host, level, origin, stack, None, false, |host, target| {
        if !level.allow_inventory_transfer(host, origin, target, stack) {
            return false;
        }
        let Some(items) = level.capability(host, &ITEMS, target, None) else {
            return false;
        };
        if items.size(host) <= 27 {
            return true;
        }
        // A capability can write slots from either half of a joined chest.
        // Both coordinates must permit the transfer before passing it to the inventory.
        double_chest_partner(
            target,
            level.block_property(host, target, "facing").as_deref(),
            level.block_property(host, target, "type").as_deref(),
        )
        .is_some_and(|other| level.allow_inventory_transfer(host, origin, other, stack))
    })
}

pub(crate) fn double_chest_partner(
    [x, y, z]: [i32; 3],
    facing: Option<&str>,
    side: Option<&str>,
) -> Option<[i32; 3]> {
    let (dx, dz): (i32, i32) = match facing? {
        "north" => (0, -1),
        "east" => (1, 0),
        "south" => (0, 1),
        "west" => (-1, 0),
        _ => return None,
    };
    match side? {
        "left" => Some([x.checked_sub(dz)?, y, z.checked_add(dx)?]),
        "right" => Some([x.checked_add(dz)?, y, z.checked_sub(dx)?]),
        _ => None,
    }
}

fn try_deposit_matching(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dispenser: [i32; 3],
    stack: &ItemStack,
    extra: Option<&ItemStack>,
    require_empty: bool,
    mut allowed: impl FnMut(&mut dyn ServerHost, [i32; 3]) -> bool,
) -> bool {
    visit_output_chests(host, level, dispenser, |host, pos| {
        allowed(host, pos) && try_store(host, level, pos, stack, extra, require_empty)
    })
}

fn visit_output_chests(
    host: &mut dyn ServerHost,
    level: LevelRef,
    anchor: [i32; 3],
    mut accept: impl FnMut(&mut dyn ServerHost, [i32; 3]) -> bool,
) -> bool {
    if !level.in_place(host)
        || !enabled(host.dimension())
        || crate::availability::use_denial(host.dimension(), OUTPUT_CHEST.id()).is_some()
    {
        return false;
    }
    let Some(chest) = host.block_key("minecraft:chest") else {
        return false;
    };
    for pos in adjacent(anchor) {
        if level
            .block_state(host, pos)
            .is_none_or(|state| state.block() != chest)
        {
            continue;
        }
        if !matches!(
            MARKER.get_existing(host, Holder::BlockEntity(pos)),
            Ok(Some(true))
        ) {
            continue;
        }
        if accept(host, pos) {
            return true;
        }
    }
    false
}

fn try_store(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    stack: &ItemStack,
    extra: Option<&ItemStack>,
    require_empty: bool,
) -> bool {
    let Some(handler) = level.capability(host, &ITEMS, pos, None) else {
        return false;
    };
    let slots = handler.size(host);
    if require_empty && (0..slots).all(|slot| handler.resource(host, slot).is_some()) {
        return false;
    }
    host.transaction(|host, tx| {
        if deposit_into(host, tx, level, pos, 0..slots, stack, stack.count()) != 0 {
            return Err(());
        }
        if let Some(extra) = extra {
            let _ = deposit_into(host, tx, level, pos, 0..slots, extra, extra.count());
        }
        Ok(())
    })
    .is_ok()
}

pub(crate) fn restore_drop(
    level: &dyn LevelHost,
    event: &mut BlockDropsEvent<'_>,
    shell: crate::block_drops::Shell,
) {
    if event.block_entity.is_some_and(|entity| marked(level, entity)) {
        shell.restore(level, event, OUTPUT_CHEST);
    }
}

pub(crate) fn live_marker(host: &dyn Host, entity: mod_api::BlockEntityRef) -> bool {
    has_saved_marker(|namespace, name| host.block_entity_saved_attachment(entity, namespace, name))
}

pub(crate) fn has_saved_marker(read: impl FnOnce(&str, &str) -> Option<Compound>) -> bool {
    read(MARKER.namespace, MARKER.name)
        .is_some_and(|marker| marker.get(&"placed".into()) == Some(&Tag::Byte(1)))
}

pub(crate) fn marked(level: &dyn LevelHost, entity: mod_api::BlockEntityRef) -> bool {
    has_saved_marker(|namespace, name| level.block_entity_saved_attachment(entity, namespace, name))
}

fn adjacent([x, y, z]: [i32; 3]) -> impl Iterator<Item = [i32; 3]> {
    [
        y.checked_add(1).map(|y| [x, y, z]),
        z.checked_sub(1).map(|z| [x, y, z]),
        x.checked_add(1).map(|x| [x, y, z]),
        z.checked_add(1).map(|z| [x, y, z]),
        x.checked_sub(1).map(|x| [x, y, z]),
    ]
    .into_iter()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::items::Kind;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn output_chest_world_settings_inherit_the_global_switch() {
        let config = r#"
            [worlds."minecraft:the_nether"]
            output-chest-enabled = false

            [worlds."minecraft:the_end"]
            output-chest-enabled = true
        "#;
        let table = config.parse::<toml::Table>().unwrap();
        let worlds = Availability::read(&table);
        assert!(worlds.allows("minecraft:overworld"));
        assert!(!worlds.allows("minecraft:the_nether"));
        assert!(worlds.allows("minecraft:the_end"));

        let all_disabled = format!("output-chest-enabled = false\n{config}")
            .parse::<toml::Table>()
            .unwrap();
        let all_disabled = Availability::read(&all_disabled);
        assert!(!all_disabled.allows("minecraft:overworld"));
        assert!(!all_disabled.allows("minecraft:the_end"));
    }

    #[test]
    fn full_candidate_rolls_back_before_trying_the_next_chest() {
        let mut host = FakeHost::new();
        let first = [0, 64, -1];
        let next = [1, 64, 0];
        let level = host.level.level();
        let powder = Kind::Vanilla("minecraft:blaze_powder");
        host.registries
            .resolve_items([Identifier::parse(powder.id()).unwrap()])
            .unwrap();
        for pos in [first, next] {
            host.level.block_entity(pos).with_items(1);
        }
        let occupied = powder.stack(&host, 63).unwrap();
        host.level.block_entity(first).items.as_mut().unwrap().slots[0] = Some(occupied);
        let stack = powder.stack(&host, 4).unwrap();

        assert!(!try_store(&mut host, level, first, &stack, None, false));
        assert!(try_store(&mut host, level, next, &stack, None, false));
        let amounts = [first, next].map(|pos| {
            host.level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots[0]
                .as_ref()
                .unwrap()
                .count()
        });
        assert_eq!(amounts, [63, 4]);
    }

    #[test]
    fn adjacent_chests_follow_paper_order_and_skip_below() {
        assert_eq!(
            adjacent([6, 64, -3]).collect::<Vec<_>>(),
            [
                [6, 65, -3],
                [6, 64, -4],
                [7, 64, -3],
                [6, 64, -2],
                [5, 64, -3]
            ],
        );
    }

    #[test]
    fn dough_compares_visible_item_meta_and_ignores_other_components() {
        let mut host = FakeHost::new();
        let leather = Kind::Vanilla("minecraft:leather_helmet");
        host.registries
            .resolve_items([Identifier::parse(leather.id()).unwrap()])
            .unwrap();
        let plain = leather.stack(&host, 1).unwrap();
        let meta = |key: &str, value: Tag| {
            let mut item = plain.clone();
            item.apply_components(&Compound::from([(key.into(), value)]))
                .unwrap();
            item
        };
        let hidden = meta(
            "minecraft:custom_data",
            Tag::compound([("marker", Tag::Int(1))]),
        );
        assert!(!paper_can_stack(&host, &plain, &hidden));
        let other_hidden = meta(
            "minecraft:custom_data",
            Tag::compound([("marker", Tag::Int(2))]),
        );
        assert!(paper_can_stack(&host, &hidden, &other_hidden));
        assert!(!ItemResource::of(&hidden).matches(&other_hidden));

        for (key, first, second) in [
            ("minecraft:custom_model_data", Tag::Int(10), Tag::Int(11)),
            (
                "minecraft:dyed_color",
                Tag::Int(0x112233),
                Tag::Int(0x332211),
            ),
            (
                "minecraft:custom_name",
                Tag::String("first".into()),
                Tag::String("second".into()),
            ),
            (
                "minecraft:lore",
                Tag::List(vec![Tag::String("first".into())]),
                Tag::List(vec![Tag::String("second".into())]),
            ),
            (
                "minecraft:enchantments",
                Tag::compound([("minecraft:unbreaking", Tag::Int(1))]),
                Tag::compound([("minecraft:unbreaking", Tag::Int(2))]),
            ),
        ] {
            assert!(
                !paper_can_stack(&host, &meta(key, first), &meta(key, second)),
                "{key}"
            );
        }
        let mut damaged = hidden.clone();
        damaged.set_damage(1);
        assert!(!paper_can_stack(&host, &hidden, &damaged));
    }

    #[test]
    fn guarded_output_resolves_the_other_physical_half_of_a_joined_chest() {
        let at = [15, 64, 0];
        for (facing, left, right) in [
            ("north", [16, 64, 0], [14, 64, 0]),
            ("east", [15, 64, 1], [15, 64, -1]),
            ("south", [14, 64, 0], [16, 64, 0]),
            ("west", [15, 64, -1], [15, 64, 1]),
        ] {
            assert_eq!(
                double_chest_partner(at, Some(facing), Some("left")),
                Some(left)
            );
            assert_eq!(
                double_chest_partner(at, Some(facing), Some("right")),
                Some(right)
            );
        }
        assert_eq!(
            double_chest_partner(at, Some("north"), Some("single")),
            None
        );
    }
}
