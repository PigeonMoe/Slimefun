// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Mutex;

use mod_api::{
    BlockEntityRef, Compound, Holder, HostTransaction, ITEMS, ItemResource, ItemStack, LevelRef,
    MenuClickedEvent, MenuClosedEvent, MenuReplace, MenuSlotBackRefusal, MenuSlotPlace, PlayerRef,
    ResourceHandler, ServerHost, Tag, Text, Transaction,
};

use crate::hologram_projector::{colored_label, colored_lore};

use super::{
    Component, FILTER_SLOTS, NETWORK_STATE, Networks, Node, Position, block_data,
    cargo_topology::{CargoSettings, item_key, read_filter, unwrap_list_item},
    network_item, network_visuals, trash,
};

#[derive(Clone)]
pub(super) struct Session {
    dimension: String,
    level: LevelRef,
    block: BlockEntityRef,
    pos: Position,
    window: i32,
    filters_items: bool,
    component: Component,
}

pub(crate) fn use_node(
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Position,
    dimension: &str,
    guide: &crate::guide::Guide,
    bypass_inventory: bool,
) -> bool {
    let Some(mut data) = block_data(host, level, pos) else {
        return false;
    };
    let Some(component) = Component::for_item(&data.id) else {
        return false;
    };
    match component {
        Component::TrashCan | Component::CargoInput | Component::CargoOutput { .. }
            if bypass_inventory => return false,
        Component::TrashCan => {
            if !guide.refuses_device_interaction(host, player, pos, &data.id) {
                trash::open(host, player, level, pos);
            }
            return true;
        }
        Component::EnergyConnector | Component::CargoConnector => {
            let connected = networks.lock().unwrap().discoveries
                .get(dimension)
                .is_some_and(|discovery| discovery.connects_to(component.family(), pos));
            if component == Component::EnergyConnector {
                let message = if connected {
                    "&7Connected: &2✔"
                } else {
                    "&7Connected: &4✘"
                };
                let _ = player.tell(host, colored_label(message));
            } else {
                let key = if connected {
                    "machines.CARGO_NODES.connected"
                } else {
                    "machines.CARGO_NODES.not-connected"
                };
                let message = guide.player_language(host, player).command_message(key);
                let _ = player.action_bar(host, colored_label(message));
            }
            // Neither Paper handler cancels use of the item in the player's hand.
            return false;
        }
        Component::SolarGenerator { .. } => return true,
        Component::CargoManager => {
            data.cargo_visualizer_disabled = !data.cargo_visualizer_disabled;
            let disabled = data.cargo_visualizer_disabled;
            if NETWORK_STATE
                .set(host, Holder::BlockEntity(pos), data)
                .is_ok()
            {
                network_visuals::toggled(host, player, disabled);
            }
            // CargoManager toggles its visualizer without cancelling the held item's use.
            return false;
        }
        Component::CargoInput | Component::CargoOutput { .. } => {}
        // Other registered network devices, in particular Android interfaces,
        // must never acquire a cargo menu or filter settings on right click.
        _ => return false,
    }
    let Some(block) = host.block_entity(level, pos) else {
        return false;
    };
    let Ok(nodes) = networks.lock().unwrap().nodes(host, dimension) else {
        return false;
    };
    let Some(node) = nodes.get(&pos).filter(|node| node.id == data.id) else {
        return false;
    };
    if guide.refuses_device_interaction(host, player, pos, &data.id) {
        return true;
    }
    // Opening a window can be vetoed. Keep a legacy node's defaults local until then.
    let legacy = CargoSettings::legacy(node.channel, node.passes_unfiltered);
    let cargo = data.cargo.as_ref().unwrap_or(&legacy);
    let preview = view(host, node, cargo);
    let name = match network_item(&data.id) {
        Some(crate::items::Kind::Slimefun(item)) => item.name,
        _ => return false,
    };
    let uuid = player.uuid();
    if let Ok(Some(window)) = host.open_block_inventory_menu(
        player,
        block,
        (preview.len() / 9) as u8,
        Text::literal(name),
        preview,
        MenuReplace::InPlace,
    ) {
        // The open hooks and previous window's close can change the block or its filters.
        let Some(mut current) = block_data(host, level, pos).filter(|current| {
            host.player(uuid) == Some(player)
                && player.entity().level(host) == Some(level)
                && host.block_entity(level, pos) == Some(block)
                && current.id == data.id
                && current.cargo == data.cargo
        }) else {
            host.close_menu(uuid);
            return true;
        };
        let mut backing =
            vec![MenuSlotPlace::Decoration; if node.filters_items() { 54 } else { 27 }];
        if node.filters_items() {
            for (slot, menu_slot) in FILTER_SLOTS.into_iter().enumerate() {
                if filter_slot(host, cargo, menu_slot).is_err() {
                    // Keep the warning icon decorative even during a shift-click or drag.
                    continue;
                }
                backing[menu_slot] = MenuSlotPlace::BlockEntityItems {
                    entity: block,
                    slot,
                    allow_insert: true,
                };
            }
        }
        // Binding checks the window and its generation even on the player's own turn,
        // when host.menu cannot read it. Filter slots resolve only with saved settings.
        let bind = |host: &mut dyn ServerHost| {
            player.back_mod_menu_slots(host, window, backing).map_err(Some)
        };
        let result = if current.cargo.is_none() {
            current.cargo = Some(legacy);
            host.transaction(|host, _| {
                NETWORK_STATE
                    .set(host, Holder::BlockEntity(pos), current)
                    .map_err(|_| None)?;
                bind(host)
            })
        } else {
            bind(host)
        };
        if let Err(refusal) = result {
            if refusal != Some(MenuSlotBackRefusal::NoPlayerOrWindow) {
                host.close_menu(uuid);
            }
            return true;
        }
        let mut networks = networks.lock().unwrap();
        if node.filters_items()
            && let Some(discovery) = networks.discoveries.get_mut(dimension)
        {
            discovery.bind_cargo_menu(pos, block);
        }
        networks.menus.insert(
            uuid,
            Session {
                dimension: dimension.to_owned(),
                level,
                block,
                pos,
                window,
                filters_items: node.filters_items(),
                component: node.component,
            },
        );
    }
    true
}

pub(crate) fn menu_click(
    networks: &Mutex<Networks>,
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    event: &MenuClickedEvent,
) {
    let session = networks.lock().unwrap().menus.get(&event.uuid).cloned();
    let Some(session) = session.filter(|menu| menu.window == event.window) else {
        return;
    };
    let Session {
        dimension,
        level,
        block,
        pos,
        ..
    } = session;
    let Some(player) = host.player(event.uuid) else {
        return;
    };
    let Some(mut data) = block_data(host, level, pos).filter(|data| {
        player.entity().level(host) == Some(level)
            && host.block_entity(level, pos) == Some(block)
            && Component::for_item(&data.id) == Some(session.component)
    }) else {
        host.close_menu(event.uuid);
        return;
    };
    if guide.refuses_activation(host, player, &data.id) {
        host.close_menu(event.uuid);
        return;
    }
    let Ok(nodes) = networks.lock().unwrap().nodes(host, &dimension) else {
        return;
    };
    let Some(node) = nodes.get(&pos).filter(|node| node.id == data.id) else {
        host.close_menu(event.uuid);
        return;
    };
    let Some(menu) = host.menu(event.uuid, event.window) else {
        return;
    };
    let size = if node.filters_items() { 54 } else { 27 };
    if session.filters_items != node.filters_items()
        || menu.slot_count(host) != Some(size + 36)
        || host.player_frozen_handover(event.uuid).is_some()
    {
        return;
    }
    // MenuListener dispatches registered top-slot handlers before vanilla
    // inventory actions. A key on a control must not swap or drop its icon.
    let cargo = data
        .cargo
        .get_or_insert_with(|| CargoSettings::legacy(node.channel, node.passes_unfiltered));
    if !settings_click(node, cargo, event) {
        if !matches!(event.mode, 2..=4 | 6) || crate::menu_click::classify(event).is_none() {
            return;
        }
        // Both layouts expose the player inventory. Only the larger layout
        // has actual, retrievable samples in its top inventory.
        let source = |host: &dyn mod_api::Host, at: usize| {
            if !session.filters_items {
                return None;
            }
            let slot = FILTER_SLOTS.iter().position(|&raw| raw == at)?;
            let expected = MenuSlotPlace::BlockEntityItems {
                entity: block,
                slot,
                allow_insert: true,
            };
            (menu.slot_backing(host, at) == Some(mod_api::MenuSlotBacking::Place(expected)))
                .then_some(slot)
        };
        if matches!(event.mode, 3 | 6) {
            crate::menu_swap::cursor_click(
                host,
                event,
                size as u32,
                None,
                |host, slot| source(host, slot).is_some(),
                |_, _| true,
            );
            return;
        }
        if event.mode == 4 {
            let at = event.slot as usize;
            if at >= size || source(host, at).is_some() {
                crate::menu_swap::throw(host, event, size as u32, None, |_, _| true);
            }
            return;
        }
        crate::menu_swap::quick_swap(host, event, size as u32, None, |host, _, swap| {
            let slot = source(host, swap.slot as usize).ok_or(())?;
            let inventory = FilterInventory {
                level,
                pos,
                entity: block,
            };
            let previous = inventory.stack(host, slot)?;
            let incoming = swap.checked_incoming(host, previous.as_ref())?;
            if let Some(stack) = &incoming
                && stack.count() > crate::factory::max_stack(host, &ItemResource::of(stack))
            {
                return Err(());
            }
            inventory.store(host, slot, incoming.as_ref()).ok_or(())?;
            Ok(previous)
        });
        // Like ordinary sample moves, keep Paper's current routing snapshot
        // until AbstractCargoNode's close handler invalidates it.
        return;
    }
    if !matches!(
        menu.slot_backing(host, event.slot as usize),
        Some(mod_api::MenuSlotBacking::Place(MenuSlotPlace::Decoration))
    ) {
        return;
    }
    if NETWORK_STATE
        .set(host, Holder::BlockEntity(pos), data.clone())
        .is_err()
    {
        return;
    }
    let cargo = data.cargo.expect("calculated this session's settings");
    // Rebuild other viewers of this same block, since the inventory and controls are shared.
    let viewers: Vec<_> = {
        let mut networks = networks.lock().unwrap();
        if node.filters_items() {
            networks.invalidate_cargo_configuration(&dimension, pos, block);
        }
        // A chunk can unload before the next network tick. Publish only the
        // saved selector, leaving already queued transfers on their old channel.
        networks
            .cargo_relays
            .entry(dimension)
            .or_default()
            .observe_channels([(pos, cargo.channel)]);
        networks
            .menus
            .iter()
            .filter(|(_, other)| other.block == block)
            .map(|(&uuid, viewer)| (uuid, viewer.window))
            .collect()
    };
    for (uuid, window) in viewers {
        let _ = host.menu_set_items(uuid, window, view(host, node, &cargo));
    }
}

pub(crate) fn menu_closed(networks: &Mutex<Networks>, event: &MenuClosedEvent) {
    let mut networks = networks.lock().unwrap();
    if networks
        .menus
        .get(&event.uuid)
        .is_some_and(|other| other.window == event.window)
        && let Some(session) = networks.menus.remove(&event.uuid)
        && session.filters_items
    {
        networks.invalidate_cargo_configuration(&session.dimension, session.pos, session.block);
    }
}

pub(crate) fn register(registrar: &mut dyn mod_api::Registrar) {
    network_visuals::register(registrar);
    trash::register(registrar);
    let head = registrar.block_key("minecraft:player_wall_head");
    registrar.block_capability_before_game(&ITEMS, &head, |level, _, side, _, entity, offer| {
        let Some(entity) = entity.filter(|_| side.is_none()) else { return };
        let Some(data) = super::resident_marker(level, entity) else { return };
        if data.cargo.is_some() && matches!(
            Component::for_item(&data.id),
            Some(Component::CargoInput | Component::CargoOutput { advanced: true })
        ) {
            offer.offer(move |_, at| Box::new(FilterInventory {
                level: at.level,
                pos: at.pos,
                entity,
            }));
        }
    });
}

struct FilterInventory {
    level: LevelRef,
    pos: Position,
    entity: BlockEntityRef,
}

fn filter_slot(
    host: &dyn ServerHost,
    cargo: &CargoSettings,
    slot: usize,
) -> Result<Option<ItemStack>, ()> {
    // A missing registry entry can become available again after a restart.
    // Only a slot with no saved compound is free to receive a new filter.
    cargo
        .filters
        .get(&slot)
        .map(|saved| read_filter(saved, |id| item_key(host, id)).ok_or(()))
        .transpose()
}

impl FilterInventory {
    fn data(&self, host: &mut dyn ServerHost) -> Option<super::BlockData> {
        (host.block_entity(self.level, self.pos) == Some(self.entity))
            .then(|| block_data(host, self.level, self.pos))
            .flatten()
    }

    fn stack(&self, host: &mut dyn ServerHost, index: usize) -> Result<Option<ItemStack>, ()> {
        let slot = FILTER_SLOTS.get(index).ok_or(())?;
        let cargo = self.data(host).and_then(|data| data.cargo).ok_or(())?;
        filter_slot(host, &cargo, *slot)
    }

    fn store(
        &self,
        host: &mut dyn ServerHost,
        index: usize,
        stack: Option<&ItemStack>,
    ) -> Option<()> {
        let mut data = self.data(host)?;
        let filters = &mut data.cargo.as_mut()?.filters;
        let slot = *FILTER_SLOTS.get(index)?;
        if let Some(stack) = stack {
            filters.insert(slot, stack.to_nbt(host)?);
        } else {
            filters.remove(&slot);
        }
        NETWORK_STATE
            .set(host, Holder::BlockEntity(self.pos), data)
            .ok()
    }
}

impl ResourceHandler<ItemResource> for FilterInventory {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        FILTER_SLOTS.len()
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        self.stack(host, index).ok()?.as_ref().map(ItemResource::of)
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        self.stack(host, index)
            .ok()
            .flatten()
            .as_ref()
            .map_or(0, ItemStack::count)
    }

    fn capacity(&self, host: &mut dyn ServerHost, index: usize, item: &ItemResource) -> u32 {
        if self.stack(host, index).is_err() {
            return 0;
        }
        crate::factory::max_stack(host, item)
    }

    fn insert(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        index: usize,
        item: &ItemResource,
        amount: u32,
    ) -> u32 {
        let Ok(old) = self.stack(host, index) else {
            return 0;
        };
        if old
            .as_ref()
            .is_some_and(|existing| ItemResource::of(existing) != *item)
        {
            return 0;
        }
        let count = old.as_ref().map_or(0, ItemStack::count);
        let moved = crate::factory::max_stack(host, item)
            .saturating_sub(count)
            .min(amount);
        if moved == 0 {
            return 0;
        }
        let Some(stack) = item.to_stack(count + moved) else {
            return 0;
        };
        if self.store(host, index, Some(&stack)).is_some() {
            moved
        } else {
            0
        }
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        index: usize,
        item: &ItemResource,
        amount: u32,
    ) -> u32 {
        let Ok(Some(stack)) = self.stack(host, index) else {
            return 0;
        };
        if ItemResource::of(&stack) != *item {
            return 0;
        }
        let moved = stack.count().min(amount);
        if moved != 0
            && self
                .store(host, index, stack.shrink(moved).as_ref())
                .is_some()
        {
            moved
        } else {
            0
        }
    }
}

fn settings_click(node: &Node, cargo: &mut CargoSettings, event: &MenuClickedEvent) -> bool {
    // None of the cargo button handlers inspect ClickAction's right/shift flags.
    if crate::menu_click::classify(event).is_none() {
        return false;
    }
    let Ok(slot) = usize::try_from(event.slot) else {
        return false;
    };
    let channel = if node.filters_items() { 42 } else { 13 };
    if slot == channel - 1 {
        cargo.channel = if cargo.channel == 0 {
            15
        } else {
            cargo.channel - 1
        };
    } else if slot == channel + 1 {
        cargo.channel = if cargo.channel >= 15 {
            0
        } else {
            cargo.channel + 1
        };
    } else if node.filters_items() && slot == 15 {
        cargo.set_blacklist(!cargo.shows_blacklist());
    } else if node.filters_items() && slot == 25 {
        cargo.set_lore(!cargo.shows_lore());
    } else if node.component == Component::CargoInput && slot == 16 {
        cargo.smart_fill = !cargo.smart_fill;
    } else if node.component == Component::CargoInput && slot == 24 {
        cargo.round_robin = !cargo.round_robin;
    } else {
        return false;
    }
    true
}

fn icon(
    host: &dyn ServerHost,
    id: &str,
    name: &str,
    lore: &[&str],
    head: Option<PaperHead>,
) -> Option<ItemStack> {
    let mut stack = ItemStack::of(item_key(host, id)?);
    let mut components = Compound::from([("minecraft:custom_name".into(), colored_lore(name))]);
    if !lore.is_empty() {
        components.insert(
            "minecraft:lore".into(),
            Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
        );
    }
    if let Some((profile, texture)) = head {
        components.insert(
            "minecraft:profile".into(),
            Tag::compound([
                ("id", Tag::IntArray(profile.to_vec())),
                ("name", Tag::String("".into())),
                (
                    "properties",
                    Tag::List(vec![Tag::compound([
                        ("name", Tag::String("textures".into())),
                        ("value", Tag::String(texture.into())),
                    ])]),
                ),
            ]),
        );
    }
    if id == "minecraft:written_book" {
        components.insert(
            "minecraft:written_book_content".into(),
            empty_book_content(),
        );
    }
    stack.set_components(components).ok()?;
    Some(stack)
}

fn empty_book_content() -> Tag {
    Tag::compound([
        ("author", Tag::String("".into())),
        ("title", Tag::compound([("raw", Tag::String("".into()))])),
    ])
}

const COLORS: [&str; 16] = [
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

type PaperHead = ([i32; 4], &'static str);

// Paper CustomHeads derives these UUIDs from the full texture URL.
const PREVIOUS_CHANNEL_HEAD: PaperHead = (
    [-1919439658, 1078672705, -1174910964, 145128982],
    "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2YyNTk5YmQ5ODY2NTliOGNlMmM0OTg4NTI1Yzk0ZTE5ZGRkMzlmYWQwOGEzODI4NGExOTdmMWI3MDY3NWFjYyJ9fX0=",
);
const NEXT_CHANNEL_HEAD: PaperHead = (
    [1784358170, -2073676120, -1924980063, -1612165449],
    "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2MyZjkxMGM0N2RhMDQyZTRhYTI4YWY2Y2M4MWNmNDhhYzZjYWYzN2RhYjM1Zjg4ZGI5OTNhY2NiOWRmZTUxNiJ9fX0=",
);
const TERMINAL_CHANNEL_HEAD: PaperHead = (
    [1353565477, 1734883325, -1331914614, -828615412],
    "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzdhNDRmZjNhNWY0OWM2OWNhYjY3NmJhZDhkOThhMDYzZmE3OGNmYTYxOTE2ZmRlZjNlMjY3NTU3ZmVjMTgyODMifX19",
);
const ROUND_ROBIN_HEAD: PaperHead = (
    [728422456, 1251750602, -1768418679, 1199211128],
    "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2Q3OGYyYjdlNWU3NTYzOWVhN2ZiNzk2YzM1ZDM2NGM0ZGYyOGI0MjQzZTY2Yjc2Mjc3YWFkY2Q2MjYxMzM3In19fQ==",
);

/// Paper adds these buttons to individual menus, so its preset still
/// classifies their slots as inventory and archives the rendered icons.
pub(super) fn paper_control(
    host: &dyn ServerHost,
    component: Component,
    slot: u32,
    stack: &ItemStack,
) -> bool {
    if stack.count() != 1 || stack.damage_component().is_some() {
        return false;
    }
    let Some(parts) = stack.components().map(|components| components.as_nbt()) else {
        return false;
    };
    let plain_text =
        |part: &Tag| super::paper_control_text(part).map(|text| crate::guide::strip_colors(&text));
    let Some(name) = parts
        .get(&"minecraft:custom_name".into())
        .and_then(plain_text)
    else {
        return false;
    };
    let material = stack.item().id(host);
    let filtered = matches!(
        component,
        Component::CargoInput | Component::CargoOutput { advanced: true }
    );
    let channel = if filtered { 42 } else { 13 };
    let round_robin_lore = [
        "",
        if name.ends_with('✔') {
            "> Click to disable Round Robin Mode"
        } else {
            "> Click to enable Round Robin Mode"
        },
        "(Items will be equally distributed on the Channel)",
    ];
    let smart_filling_lore = [
        "",
        if name.ends_with('✔') {
            "> Click to disable \"Smart-Filling\" Mode"
        } else {
            "> Click to enable \"Smart-Filling\" Mode"
        },
        "",
        "In this mode, the Cargo node will attempt",
        "to keep a constant amount of items",
        "in the inventory. This is not perfect",
        "and will still fill in empty slots that",
        "come before a stack of a configured item.",
    ];
    let (head, lore): (Option<PaperHead>, &[&str]) = match (slot, material.as_str(), name.as_str())
    {
        (s, "minecraft:player_head", "Previous Channel") if s == channel - 1 => (
            Some(PREVIOUS_CHANNEL_HEAD),
            &["", "> Click to decrease the Channel ID by 1"],
        ),
        (s, "minecraft:player_head", "Next Channel") if s == channel + 1 => (
            Some(NEXT_CHANNEL_HEAD),
            &["", "> Click to increase the Channel ID by 1"],
        ),
        (s, "minecraft:player_head", "Channel ID: 17") if s == channel => {
            (Some(TERMINAL_CHANNEL_HEAD), &[])
        }
        (s, material, name) if s == channel && paper_channel_wool(material, name) => (None, &[]),
        (15, "minecraft:white_wool", "Type: Whitelist") if filtered => {
            (None, &["", "> Click to change it to Blacklist"])
        }
        (15, "minecraft:black_wool", "Type: Blacklist") if filtered => {
            (None, &["", "> Click to change it to Whitelist"])
        }
        (25, "minecraft:map", "Include Lore: ✔" | "Include Lore: ✘") if filtered => (
            None,
            &["", "> Click to toggle whether the Lore has to match"],
        ),
        (24, "minecraft:player_head", "Round-Robin Mode: ✔" | "Round-Robin Mode: ✘")
            if component == Component::CargoInput =>
        {
            (Some(ROUND_ROBIN_HEAD), &round_robin_lore)
        }
        (16, "minecraft:writable_book", "\"Smart-Filling\" Mode: ✘")
        | (16, "minecraft:written_book", "\"Smart-Filling\" Mode: ✔")
            if component == Component::CargoInput =>
        {
            (None, &smart_filling_lore)
        }
        _ => return false,
    };
    // Paper serializes its empty written-book button with default book data.
    let book = parts.get(&"minecraft:written_book_content".into());
    if let Some(book) = book
        && (material != "minecraft:written_book" || *book != empty_book_content())
    {
        return false;
    }
    if parts.len()
        != 1 + usize::from(head.is_some())
            + usize::from(!lore.is_empty())
            + usize::from(book.is_some())
    {
        return false;
    }
    if let Some((id, texture)) = head {
        let Some(Tag::Compound(profile)) = parts.get(&"minecraft:profile".into()) else {
            return false;
        };
        let property = Tag::compound([
            ("name", Tag::String("textures".into())),
            ("value", Tag::String(texture.into())),
        ]);
        if profile.len() != 2 + usize::from(profile.contains_key(&"name".into()))
            || profile
                .get(&"name".into())
                .is_some_and(|name| name != &Tag::String("".into()))
            || !matches!(profile.get(&"id".into()), Some(Tag::IntArray(value)) if value.as_slice() == id)
            || !matches!(profile.get(&"properties".into()), Some(Tag::List(values)) if values.as_slice() == [property])
        {
            return false;
        }
    }
    match parts.get(&"minecraft:lore".into()) {
        None => lore.is_empty(),
        Some(Tag::List(saved)) if saved.len() == lore.len() => {
            saved.iter().zip(lore).all(|(saved, expected)| {
                plain_text(unwrap_list_item(saved)).as_deref() == Some(*expected)
            })
        }
        _ => false,
    }
}

fn paper_channel_wool(material: &str, name: &str) -> bool {
    let Some(channel) = name
        .strip_prefix("Channel ID: ")
        .and_then(|number| number.parse::<usize>().ok())
    else {
        return false;
    };
    match channel.checked_sub(1).and_then(|index| COLORS.get(index)) {
        Some(color) => material == format!("minecraft:{color}_wool"),
        None => false,
    }
}

fn view(host: &dyn ServerHost, node: &Node, cargo: &CargoSettings) -> Vec<Option<ItemStack>> {
    let mut items = vec![
        icon(host, "minecraft:cyan_stained_glass_pane", " ", &[], None);
        if node.filters_items() { 54 } else { 27 }
    ];
    let channel = if node.filters_items() { 42 } else { 13 };
    items[channel - 1] = icon(
        host,
        "minecraft:player_head",
        "&bPrevious Channel",
        &["", "&e> Click to decrease the Channel ID by 1"],
        Some(PREVIOUS_CHANNEL_HEAD),
    );
    items[channel + 1] = icon(
        host,
        "minecraft:player_head",
        "&bNext Channel",
        &["", "&e> Click to increase the Channel ID by 1"],
        Some(NEXT_CHANNEL_HEAD),
    );
    let selected = usize::from(cargo.channel).min(COLORS.len());
    let name = format!("&bChannel ID: &3{}", selected + 1);
    items[channel] = match COLORS.get(selected) {
        Some(color) => icon(host, &format!("minecraft:{color}_wool"), &name, &[], None),
        None => icon(
            host,
            "minecraft:player_head",
            &name,
            &[],
            Some(TERMINAL_CHANNEL_HEAD),
        ),
    };
    if node.filters_items() {
        items[2] = icon(
            host,
            "minecraft:paper",
            "&3Items",
            &[
                "",
                "&bPut in all Items you want to",
                "&bblacklist/whitelist",
            ],
            None,
        );
        for slot in FILTER_SLOTS {
            items[slot] = filter_slot(host, cargo, slot).unwrap_or_else(|()| {
                icon(
                    host,
                    "minecraft:barrier",
                    "&cUnreadable Filter Item",
                    &[
                        "&7Cargo is paused. Keep this node in place",
                        "&7until the item can be restored.",
                    ],
                    None,
                )
            });
        }
        let (wool, name, toggle) = if cargo.shows_blacklist() {
            (
                "minecraft:black_wool",
                "&7Type: &8Blacklist",
                "&e> Click to change it to Whitelist",
            )
        } else {
            (
                "minecraft:white_wool",
                "&7Type: &rWhitelist",
                "&e> Click to change it to Blacklist",
            )
        };
        items[15] = icon(host, wool, name, &["", toggle], None);
        items[25] = icon(
            host,
            "minecraft:map",
            if cargo.shows_lore() {
                "&7Include Lore: &2✔"
            } else {
                "&7Include Lore: &4✘"
            },
            &["", "&e> Click to toggle whether the Lore has to match"],
            None,
        );
    }
    if node.component == Component::CargoInput {
        let (book, name, toggle) = if cargo.smart_fill {
            (
                "minecraft:written_book",
                "&7\"Smart-Filling\" Mode: &2✔",
                "&e> Click to disable \"Smart-Filling\" Mode",
            )
        } else {
            (
                "minecraft:writable_book",
                "&7\"Smart-Filling\" Mode: &4✘",
                "&e> Click to enable \"Smart-Filling\" Mode",
            )
        };
        items[16] = icon(
            host,
            book,
            name,
            &[
                "",
                toggle,
                "",
                "&fIn this mode, the Cargo node will attempt",
                "&fto keep a constant amount of items",
                "&fin the inventory. This is not perfect",
                "&fand will still fill in empty slots that",
                "&fcome before a stack of a configured item.",
            ],
            None,
        );
        let (name, toggle) = if cargo.round_robin {
            (
                "&7Round-Robin Mode: &2✔",
                "&e> Click to disable Round Robin Mode",
            )
        } else {
            (
                "&7Round-Robin Mode: &4✘",
                "&e> Click to enable Round Robin Mode",
            )
        };
        items[24] = icon(
            host,
            "minecraft:player_head",
            name,
            &[
                "",
                toggle,
                "&e(Items will be equally distributed on the Channel)",
            ],
            Some(ROUND_ROBIN_HEAD),
        );
    }
    items
}

#[cfg(test)]
#[path = "cargo_swap_tests.rs"]
mod swap_tests;

#[cfg(test)]
mod paper_archive_tests {
    use super::*;
    use mod_api::{HostTransaction, Identifier, testing::FakeHost};
    use std::collections::BTreeMap;

    #[test]
    fn cargo_shift_clicks_operate_only_the_controls_available_on_each_node() {
        for id in [
            "CARGO_NODE_INPUT",
            "CARGO_NODE_OUTPUT_ADVANCED",
            "CARGO_NODE_OUTPUT",
        ] {
            let (node, _) = super::super::imported(id, &toml::Table::new()).unwrap();
            let filtered = node.filters_items();
            let input = node.component == Component::CargoInput;
            let channel = if filtered { 42 } else { 13 };
            let mut original = CargoSettings::legacy(0, false);
            original.filters.insert(19, Compound::new());
            for mode in [0, 1] {
                for button in [0, 1] {
                    let click = |slot| MenuClickedEvent {
                        uuid: 1,
                        window: 42,
                        slot,
                        button,
                        mode,
                    };
                    let mut settings = original.clone();
                    assert!(settings_click(&node, &mut settings, &click(channel - 1)));
                    assert_eq!(settings.channel, 15);
                    assert!(settings_click(&node, &mut settings, &click(channel + 1)));
                    assert_eq!(settings.channel, 0);
                    for slot in [15, 25] {
                        assert_eq!(settings_click(&node, &mut settings, &click(slot)), filtered);
                    }
                    for slot in [16, 24] {
                        assert_eq!(settings_click(&node, &mut settings, &click(slot)), input);
                    }
                    assert_eq!((settings.blacklist, settings.lore), (filtered, filtered));
                    assert_eq!((settings.smart_fill, settings.round_robin), (input, input));
                    let before = settings.clone();
                    for slot in FILTER_SLOTS
                        .map(|slot| slot as i32)
                        .into_iter()
                        .chain([channel, -999, 54, 89])
                    {
                        assert!(!settings_click(&node, &mut settings, &click(slot)));
                    }
                    for (mode, button) in [(0, 2), (1, 2), (2, 9), (4, 2), (5, 1), (7, 0)] {
                        let event = MenuClickedEvent {
                            mode,
                            button,
                            ..click(channel + 1)
                        };
                        assert!(!settings_click(&node, &mut settings, &event));
                    }
                    assert_eq!(settings, before);
                }
            }
        }
    }

    #[test]
    fn cargo_filter_inventory_preserves_unreadable_samples_and_keeps_other_slots_usable() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:stone", "minecraft:barrier"]
                    .map(|name| Identifier::parse(name).unwrap()),
            )
            .unwrap();
        let level = host.level.level();
        let pos = [7, 64, 8];
        host.level.block_entity(pos);
        let inventory = FilterInventory {
            level,
            pos,
            entity: (&host as &dyn ServerHost).block_entity(level, pos).unwrap(),
        };
        let stone = item_key(&host, "minecraft:stone").unwrap();
        let offered = ItemResource::of(&ItemStack::of(stone));
        let mut missing = ItemStack::new(stone, 5).unwrap().to_nbt(&host).unwrap();
        missing.insert("id".into(), Tag::String("addon:filter_sample".into()));
        let mut malformed = ItemStack::of(stone).to_nbt(&host).unwrap();
        malformed.insert("components".into(), Tag::Int(42));
        for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
            let (node, mut marker) = super::super::imported(id, &toml::Table::new()).unwrap();
            let cargo = marker.cargo.as_mut().unwrap();
            cargo.imported_paper = true;
            cargo.filters.insert(19, missing.clone());
            cargo.filters.insert(20, malformed.clone());
            let expected = cargo.clone();
            let preview = view(&host, &node, &expected);
            for slot in [19, 20] {
                assert_eq!(
                    preview[slot].as_ref().unwrap().item().id(&host),
                    "minecraft:barrier"
                );
            }
            assert!(preview[21].is_none());
            super::super::write_marker(&mut host, pos, marker).unwrap();
            host.transaction(|host, tx| {
                for index in [0, 1] {
                    assert_eq!(inventory.capacity(host, index, &offered), 0);
                    assert_eq!(inventory.insert(host, tx, index, &offered, 3), 0);
                    assert_eq!(inventory.extract(host, tx, index, &offered, 1), 0);
                }
                assert_eq!(inventory.insert(host, tx, 2, &offered, 3), 3);
                assert_eq!(inventory.insert(host, tx, 2, &offered, 1), 1);
                assert_eq!(inventory.amount(host, 2), 4);
                assert_eq!(inventory.extract(host, tx, 2, &offered, 4), 4);
                Ok::<_, ()>(())
            })
            .unwrap();
            let saved = block_data(&mut host, level, pos).unwrap().cargo.unwrap();
            assert_eq!(saved, expected);
            // Once the add-on is loadable again, the original amount is still there.
            let recovered = read_filter(&saved.filters[&19], |id| {
                (id == "addon:filter_sample").then_some(stone)
            });
            assert_eq!(recovered, ItemStack::new(stone, 5));
        }
    }

    #[test]
    fn cargo_facing_survives_rotation_and_basic_output_menu_but_refreshes_after_filter_menu_and_replacement() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let dimension = "minecraft:overworld";
        let root = [-1, 70, 0];
        let pos = [1, 70, 0];
        let south = [1, 70, 1];
        let west = [0, 70, 0];
        host.level.block_entity(pos);
        let block = (&host as &dyn ServerHost).block_entity(level, pos).unwrap();

        for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED", "CARGO_NODE_OUTPUT"] {
            let manager = super::super::imported("CARGO_MANAGER", &toml::Table::new()).unwrap().0;
            let node = super::super::imported(id, &toml::Table::new()).unwrap().0;
            let active = BTreeMap::from([(root, (&manager, 0)), (pos, (&node, 0))]);
            let networks = Mutex::new(Networks::default());
            let target = |face| networks.lock().unwrap().discoveries.get_mut(dimension).unwrap()
                .cargo_target(root, pos, block, || face);
            networks.lock().unwrap().discoveries.entry(dimension.to_owned()).or_default()
                .discover(&active, 200, |_| true);
            assert_eq!(target(None), None);
            assert_eq!(target(Some(south)), Some(south));
            assert_eq!(target(Some(west)), Some(south));

            let session = Session {
                dimension: dimension.into(), level, block, pos, window: 27,
                filters_items: node.filters_items(),
                component: node.component,
            };
            networks.lock().unwrap().menus.insert(1, session.clone());
            menu_closed(&networks, &MenuClosedEvent { uuid: 1, window: 26 });
            assert_eq!(target(Some(west)), Some(south));
            menu_closed(&networks, &MenuClosedEvent { uuid: 1, window: 27 });
            assert_eq!(target(Some(west)), Some(if node.filters_items() { west } else { south }));

            let mut guard = networks.lock().unwrap();
            let discovery = guard.discoveries.get_mut(dimension).unwrap();
            // A temporary chunk unload keeps the location-to-face lookup, including
            // after Horizon hands out a fresh block-entity handle on reload.
            discovery.discover(&BTreeMap::from([(root, (&manager, 0))]), 200, |p| p != pos);
            discovery.discover(&active, 200, |_| true);
            let reloaded = mod_api::__private::game::block_entity_ref(level, pos, 1);
            let before = if node.filters_items() { west } else { south };
            assert_eq!(discovery.cargo_target(root, pos, reloaded, || None), Some(before));
            discovery.invalidate_cargo_configuration(pos, block);
            assert_eq!(discovery.cargo_target(root, pos, reloaded, || None), Some(before));
            discovery.forget_cargo_target(pos);
            assert_eq!(discovery.cargo_target(root, pos, reloaded, || Some(west)), Some(west));

            discovery.discover(&BTreeMap::from([(root, (&manager, 0))]), 200, |_| true);
            discovery.discover(&active, 200, |_| true);
            assert_eq!(discovery.cargo_target(root, pos, reloaded, || None), None);
        }
    }

    #[test]
    fn interfaces_are_not_output_nodes_and_sneak_placement_does_not_create_cargo_settings() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let pos = [2, 64, 0];
        let mut host = FakeHost::new();
        let level = host.level.level();
        host.level.block_entity(pos);
        host.players.join(1, 10, level);
        let player = (&host as &dyn ServerHost).player(1).unwrap();
        let guide = crate::guide::Guide::default();
        let dimension = "minecraft:overworld";
        for id in [
            "ANDROID_INTERFACE_ITEMS", "ANDROID_INTERFACE_FUEL", "CARGO_NODE_INPUT",
            "CARGO_NODE_OUTPUT", "CARGO_NODE_OUTPUT_ADVANCED",
        ] {
            let mut runtime = Networks::default();
            let node = Node {
                id: id.into(), component: Component::for_item(id).unwrap(),
                channel: 0, passes_unfiltered: true,
            };
            runtime.levels.insert(dimension.into(), std::sync::Arc::new(BTreeMap::from([(pos, node)])));
            let runtime = Mutex::new(runtime);
            NETWORK_STATE.set(&mut host.attachments, Holder::BlockEntity(pos), super::super::BlockData {
                id: id.into(), ..Default::default()
            }).unwrap();
            let sneak = id.starts_with("CARGO_");
            assert!(!use_node(&runtime, &mut host, player, level, pos, dimension, &guide, sneak));
            assert!(block_data(&mut host, level, pos).unwrap().cargo.is_none());
            assert!(runtime.lock().unwrap().menus.is_empty());
        }
    }

    #[test]
    fn cargo_connector_reports_the_players_language_and_keeps_normal_item_use() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [2, 64, 0];
        let manager = [0, 64, 0];
        host.level.block_entity(pos);
        NETWORK_STATE.set(&mut host.attachments, Holder::BlockEntity(pos), super::super::BlockData {
            id: "CARGO_NODE".into(),
            ..Default::default()
        }).unwrap();
        let guide = crate::guide::Guide::default();
        let settings: toml::Table = "language = 'zh-CN'\nauto-detect-language = false".parse().unwrap();
        guide.configure_languages(Some(&toml::Value::Table(settings)));
        host.players.join(1, 100, level);
        let player = (&host as &dyn ServerHost).player(1).unwrap();
        let networks = Mutex::new(Networks::default());
        let dimension = "minecraft:overworld";

        host.players.get_mut(1).unwrap().persistent_data.insert(
            "PlayerPersisted".into(),
            Tag::compound([
                ("slimefun:cargo_basics", Tag::Byte(1)),
                ("slimefun:language", Tag::String("zh-CN".into())),
            ]),
        );
        assert!(!crate::refuses_placed_use(&guide, &mut host, player, level, pos, dimension));
        assert!(!use_node(&networks, &mut host, player, level, pos, dimension, &guide, false));
        let root = Node {
            id: "CARGO_MANAGER".into(),
            component: Component::CargoManager,
            channel: 0,
            passes_unfiltered: true,
        };
        networks.lock().unwrap().discoveries
            .entry(dimension.to_owned())
            .or_default()
            .discover(&BTreeMap::from([(manager, (&root, 0))]), 1, |_| true);
        assert!(!use_node(&networks, &mut host, player, level, pos, dimension, &guide, false));
        assert_eq!(host.players.get(1).unwrap().action_bar, [
            colored_label("&4未连接！"),
            colored_label("&2已连接！"),
        ]);
    }

    fn button(
        host: &FakeHost,
        id: &str,
        name: &str,
        lore: &[&str],
        head: Option<PaperHead>,
    ) -> ItemStack {
        let id = Identifier::parse(id).unwrap();
        let mut stack = ItemStack::of((host as &dyn ServerHost).item_key(&id).unwrap());
        let mut parts =
            Compound::from([("minecraft:custom_name".into(), Tag::String(name.into()))]);
        if !lore.is_empty() {
            parts.insert(
                "minecraft:lore".into(),
                Tag::List(lore.iter().map(|&line| Tag::String(line.into())).collect()),
            );
        }
        if let Some((profile, texture)) = head {
            parts.insert(
                "minecraft:profile".into(),
                Tag::compound([
                    ("id", Tag::IntArray(profile.to_vec())),
                    (
                        "properties",
                        Tag::List(vec![Tag::compound([
                            ("name", Tag::String("textures".into())),
                            ("value", Tag::String(texture.into())),
                        ])]),
                    ),
                ]),
            );
        }
        stack.set_components(parts).unwrap();
        stack
    }

    #[test]
    fn cargo_menu_renders_paper_controls_without_rewriting_filter_items() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:cyan_stained_glass_pane",
                    "minecraft:paper",
                    "minecraft:player_head",
                    "minecraft:light_blue_wool",
                    "minecraft:white_wool",
                    "minecraft:black_wool",
                    "minecraft:map",
                    "minecraft:writable_book",
                    "minecraft:written_book",
                    "minecraft:iron_ingot",
                ]
                .map(|material| Identifier::parse(material).unwrap()),
            )
            .unwrap();
        let filter_parts = Compound::from([
            ("minecraft:custom_name".into(), colored_lore("&b纸服铁锭")),
            (
                "minecraft:lore".into(),
                Tag::List(vec![colored_lore("&7存档过滤样本")]),
            ),
        ]);
        let filter = Compound::from([
            ("id".into(), Tag::String("minecraft:iron_ingot".into())),
            ("count".into(), Tag::Int(7)),
            ("components".into(), Tag::Compound(filter_parts.clone())),
        ]);
        for component in [
            Component::CargoInput,
            Component::CargoOutput { advanced: true },
            Component::CargoOutput { advanced: false },
        ] {
            let node = Node {
                id: String::new(),
                component,
                channel: 16,
                passes_unfiltered: true,
            };
            let mut cargo = CargoSettings::legacy(16, true);
            cargo.filters.insert(19, filter.clone());
            let channel = if node.filters_items() { 42 } else { 13 };
            let mut controls = vec![channel - 1, channel, channel + 1];
            if node.filters_items() {
                controls.extend([15, 25]);
            }
            if component == Component::CargoInput {
                controls.extend([16, 24]);
            }
            for enabled in [false, true] {
                cargo.blacklist = !enabled;
                cargo.lore = enabled;
                cargo.round_robin = enabled;
                cargo.smart_fill = enabled;
                cargo.channel = if enabled { 3 } else { 16 };
                let menu = view(&host, &node, &cargo);
                assert_eq!(menu.len(), if node.filters_items() { 54 } else { 27 });
                for &slot in &controls {
                    assert!(
                        paper_control(&host, component, slot as u32, menu[slot].as_ref().unwrap()),
                        "nonstock cargo control in slot {slot}"
                    );
                }
                let parts =
                    |slot: usize| menu[slot].as_ref().unwrap().components().unwrap().as_nbt();
                let name = parts(channel);
                let channel_name = super::super::paper_text(&name[&"minecraft:custom_name".into()]);
                assert_eq!(
                    channel_name.as_deref(),
                    Some(if enabled {
                        "§bChannel ID: §34"
                    } else {
                        "§bChannel ID: §317"
                    })
                );
                let selector = parts(channel - 1);
                let Some(Tag::List(lore)) = selector.get(&"minecraft:lore".into()) else {
                    panic!("missing selector lore");
                };
                assert_eq!(
                    super::super::paper_text(&lore[1]).as_deref(),
                    Some("§e> Click to decrease the Channel ID by 1")
                );
                if node.filters_items() {
                    let name = parts(2);
                    assert_eq!(
                        super::super::paper_text(&name[&"minecraft:custom_name".into()]).as_deref(),
                        Some("§3Items")
                    );
                    assert_eq!(menu[19].as_ref().unwrap().count(), 7);
                    assert_eq!(parts(19), &filter_parts);
                    assert!(menu[20].is_none());
                } else {
                    assert_eq!(
                        menu[2].as_ref().unwrap().item().id(&host).as_str(),
                        "minecraft:cyan_stained_glass_pane"
                    );
                    assert_eq!(
                        menu[19].as_ref().unwrap().item().id(&host).as_str(),
                        "minecraft:cyan_stained_glass_pane"
                    );
                }
            }
        }
    }

    #[test]
    fn cargo_button_with_unrelated_text_data_or_damage_stays_in_the_archive() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:white_wool").unwrap()])
            .unwrap();
        let mode = button(
            &host,
            "minecraft:white_wool",
            "Type: Whitelist",
            &["", "> Click to change it to Blacklist"],
            None,
        );
        let valid = |stack| paper_control(&host, Component::CargoInput, 15, stack);
        assert!(valid(&mode));
        let mut event = mode.clone();
        event
            .apply_components(&Compound::from([(
                "minecraft:custom_name".into(),
                Tag::compound([
                    ("text", Tag::String("Type: Whitelist".into())),
                    (
                        "hover_event",
                        Tag::compound([
                            ("action", Tag::String("show_text".into())),
                            ("value", Tag::String("extra".into())),
                        ]),
                    ),
                ]),
            )]))
            .unwrap();
        assert!(!valid(&event));
        let mut damaged = mode.clone();
        damaged.set_damage(0);
        assert!(!valid(&damaged));
    }

    #[test]
    fn paper_mixed_lore_restores_controls_without_removing_matching_samples() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:white_wool").unwrap()])
            .unwrap();
        let make = |blank: Tag| {
            let mut mode = button(
                &host,
                "minecraft:white_wool",
                "§7Type: §rWhitelist",
                &[],
                None,
            );
            let explanation = Tag::compound([
                ("text", Tag::String("> Click to change it to ".into())),
                ("color", Tag::String("yellow".into())),
                (
                    "extra",
                    Tag::List(vec![
                        Tag::compound([("", Tag::String("Black".into()))]),
                        Tag::compound([("text", Tag::String("list".into()))]),
                    ]),
                ),
            ]);
            mode.apply_components(&Compound::from([(
                "minecraft:lore".into(),
                Tag::List(vec![blank, explanation]),
            )]))
            .unwrap();
            mode
        };
        let mode = make(Tag::compound([("", Tag::String("".into()))]));
        let extra = make(Tag::compound([
            ("", Tag::String("".into())),
            ("other", Tag::Byte(1)),
        ]));
        for component in [
            Component::CargoInput,
            Component::CargoOutput { advanced: true },
        ] {
            let slots = BTreeMap::from([(15, mode.clone()), (19, mode.clone())]);
            assert_eq!(
                super::super::paper_cargo_filters(&host, component, slots).unwrap(),
                BTreeMap::from([(19, mode.to_nbt(&host).unwrap())]),
            );
            assert!(!paper_control(&host, component, 15, &extra));
        }
    }

    #[test]
    fn paper_cargo_buttons_are_removed_only_from_the_stock_control_slots() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:player_head",
                    "minecraft:yellow_wool",
                    "minecraft:red_wool",
                    "minecraft:white_wool",
                    "minecraft:black_wool",
                    "minecraft:map",
                    "minecraft:writable_book",
                    "minecraft:written_book",
                ]
                .map(|material| Identifier::parse(material).unwrap()),
            )
            .unwrap();
        let previous = button(
            &host,
            "minecraft:player_head",
            "§bPrevious Channel",
            &["", "§e> Click to decrease the Channel ID by 1"],
            Some(PREVIOUS_CHANNEL_HEAD),
        );
        let next = button(
            &host,
            "minecraft:player_head",
            "§bNext Channel",
            &["", "§e> Click to increase the Channel ID by 1"],
            Some(NEXT_CHANNEL_HEAD),
        );
        let channel = button(
            &host,
            "minecraft:yellow_wool",
            "§bChannel ID: §35",
            &[],
            None,
        );
        let output = Component::CargoOutput { advanced: false };
        let input = Component::CargoInput;
        let advanced = Component::CargoOutput { advanced: true };
        assert!(
            super::super::paper_cargo_filters(
                &host,
                output,
                BTreeMap::from([
                    (12, previous.clone()),
                    (13, channel.clone()),
                    (14, next.clone())
                ]),
            )
            .unwrap()
            .is_empty()
        );
        let terminal = button(
            &host,
            "minecraft:player_head",
            "§bChannel ID: §317",
            &[],
            Some(TERMINAL_CHANNEL_HEAD),
        );
        assert!(paper_control(&host, input, 42, &terminal));
        assert!(paper_control(&host, output, 13, &terminal));
        let mode = button(
            &host,
            "minecraft:white_wool",
            "§7Type: §rWhitelist",
            &["", "§e> Click to change it to Blacklist"],
            None,
        );
        let lore = button(
            &host,
            "minecraft:map",
            "§7Include Lore: §2✔",
            &["", "§e> Click to toggle whether the Lore has to match"],
            None,
        );
        for component in [input, advanced] {
            let slots = BTreeMap::from([
                (15, mode.clone()),
                (25, lore.clone()),
                // An item with the exact same name and profile in a real filter
                // position remains a player item, even if it resembles an icon.
                (19, previous.clone()),
                (41, previous.clone()),
                (42, channel.clone()),
                (43, next.clone()),
            ]);
            let kept = super::super::paper_cargo_filters(&host, component, slots).unwrap();
            assert_eq!(
                kept,
                BTreeMap::from([(19, previous.to_nbt(&host).unwrap())])
            );
        }
        let robin = button(
            &host,
            "minecraft:player_head",
            "§7Round-Robin Mode: §2✔",
            &[
                "",
                "§e> Click to disable Round Robin Mode",
                "§e(Items will be equally distributed on the Channel)",
            ],
            Some(ROUND_ROBIN_HEAD),
        );
        let mut smart_fill = button(
            &host,
            "minecraft:writable_book",
            "§7\"Smart-Filling\" Mode: §4✘",
            &[
                "",
                "§e> Click to enable \"Smart-Filling\" Mode",
                "",
                "§fIn this mode, the Cargo node will attempt",
                "§fto keep a constant amount of items",
                "§fin the inventory. This is not perfect",
                "§fand will still fill in empty slots that",
                "§fcome before a stack of a configured item.",
            ],
            None,
        );
        assert!(paper_control(&host, input, 24, &robin));
        assert!(paper_control(&host, input, 16, &smart_fill));

        // The real .sfi also stores the written-book default as a component.
        let mut book_parts = smart_fill.components().unwrap().as_nbt().clone();
        book_parts.insert(
            "minecraft:custom_name".into(),
            Tag::String("§7\"Smart-Filling\" Mode: §2✔".into()),
        );
        let Tag::List(lore) = book_parts.get_mut(&"minecraft:lore".into()).unwrap() else {
            panic!("stock Smart-Filling lore");
        };
        lore[1] = Tag::String("§e> Click to disable \"Smart-Filling\" Mode".into());
        book_parts.insert(
            "minecraft:written_book_content".into(),
            Tag::compound([
                ("author", Tag::String("".into())),
                ("title", Tag::compound([("raw", Tag::String("".into()))])),
            ]),
        );
        let written = Identifier::parse("minecraft:written_book").unwrap();
        smart_fill = ItemStack::of((&host as &dyn ServerHost).item_key(&written).unwrap());
        smart_fill.set_components(book_parts.clone()).unwrap();
        assert!(paper_control(&host, input, 16, &smart_fill));
        book_parts.insert(
            "minecraft:written_book_content".into(),
            Tag::compound([("author", Tag::String("a real author".into()))]),
        );
        smart_fill.set_components(book_parts).unwrap();
        assert!(!paper_control(&host, input, 16, &smart_fill));
        assert!(!paper_control(&host, advanced, 24, &robin));
        assert!(!paper_control(&host, advanced, 16, &smart_fill));
        assert!(
            super::super::paper_cargo_filters(
                &host,
                output,
                BTreeMap::from([(19, previous.clone())]),
            )
            .is_err()
        );
        assert!(!paper_control(&host, output, 14, &previous));
        let foreign = button(
            &host,
            "minecraft:player_head",
            "§bPrevious Channel",
            &["", "§e> Click to decrease the Channel ID by 1"],
            Some(NEXT_CHANNEL_HEAD),
        );
        assert!(!paper_control(&host, output, 12, &foreign));
        let wrong_channel = button(&mut host, "minecraft:red_wool", "Channel ID: 5", &[], None);
        assert!(!paper_control(&host, output, 13, &wrong_channel));
    }
}
