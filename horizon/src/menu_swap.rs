// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    ComponentId, Host, HostTransaction, ItemResource, ItemStack, MenuClickedEvent, ServerHost, Tag,
    Transaction,
};
use std::collections::BTreeMap;

fn at(slots: &[(u32, ItemStack)], index: u32) -> Option<&ItemStack> {
    slots
        .iter()
        .find(|(slot, _)| *slot == index)
        .map(|(_, stack)| stack)
}

/// Horizon handles PICKUP and QUICK_MOVE on backed menus. SWAP is delivered
/// untouched to menu_clicked. The storage callback replaces one top slot
/// and returns its old contents, or refuses the entire exchange.
pub(crate) fn quick_swap(
    host: &mut dyn ServerHost,
    event: &MenuClickedEvent,
    size: u32,
    locked: Option<u32>,
    swap_storage: impl FnOnce(
        &mut dyn ServerHost,
        &Transaction,
        u32,
        Option<ItemStack>,
    ) -> Result<Option<ItemStack>, ()>,
) -> bool {
    if event.mode != 2 || !matches!(event.button, 0..=8 | 40) || !(1..=54).contains(&size) {
        return false;
    }
    let hotkey = event.button as u32;
    let Ok(slot) = u32::try_from(event.slot) else {
        return false;
    };
    // ChestMenu appends the player's main 27 slots, then the nine hotbar
    // slots. Inventory.setItem numbers the offhand 40, unlike ItemPlace.
    let other = match slot.checked_sub(size) {
        None => None,
        Some(n @ 0..=26) => Some(n + 9),
        Some(n @ 27..=35) => Some(n - 27),
        _ => return false,
    };
    if other == Some(hotkey) || locked == Some(hotkey) || other.is_some_and(|n| Some(n) == locked) {
        return false;
    }
    let Some(player) = host.player(event.uuid) else {
        return false;
    };
    let Some(menu) = host.menu(event.uuid, event.window) else {
        return false;
    };
    if host.player_frozen_handover(event.uuid).is_some() {
        return false;
    }
    host.transaction(|host, tx| {
        let before = player.inventory_slots(host).ok_or(())?;
        let incoming = at(&before, hotkey);
        // BackpackListener also forbids sending an identical copy of the
        // open backpack to the offhand from another player inventory slot.
        if hotkey == 40
            && let Some(source) = other.and_then(|index| at(&before, index))
            && let Some(held) = locked.and_then(|index| at(&before, index))
            && ItemResource::of(held).matches(source)
        {
            return Err(());
        }
        let outgoing = match other {
            Some(index) => at(&before, index).cloned(),
            None => swap_storage(host, tx, slot, incoming.cloned())?,
        };
        if outgoing.as_ref() == incoming {
            return Err(());
        }
        // PlayerSlot.insert can spill to other slots or the world, and a
        // creative PlayerHand supplies infinite items. Replace the exact
        // numbered slots and verify both sides before committing.
        if let Some(index) = other {
            player
                .set_inventory_slot(host, index, incoming.cloned())
                .map_err(|_| ())?;
        }
        player
            .set_inventory_slot(host, hotkey, outgoing.clone())
            .map_err(|_| ())?;
        let after = player.inventory_slots(host).ok_or(())?;
        if at(&after, hotkey) != outgoing.as_ref()
            || other.is_some_and(|index| at(&after, index) != incoming)
            || host.menu(event.uuid, event.window) != Some(menu)
            || host.player_frozen_handover(event.uuid).is_some()
        {
            return Err(());
        }
        Ok(())
    })
    .is_ok()
}

pub(crate) fn capacity(host: &dyn Host, resource: &ItemResource) -> u32 {
    let id = ComponentId::new("minecraft:max_stack_size").expect("built-in component");
    match resource.value(host, &id) {
        Some(Tag::Int(count @ 1..=99)) => (count as u32).min(64),
        _ => host.max_stack_size(resource.item()).unwrap_or(0).min(64),
    }
}

pub(crate) fn insert_slot(
    host: &dyn Host,
    slots: &mut BTreeMap<u32, ItemStack>,
    slot: u32,
    resource: &ItemResource,
    amount: u32,
) -> u32 {
    let current = slots.get(&slot);
    if current.is_some_and(|stack| !resource.matches(stack)) {
        return 0;
    }
    let count = current.map_or(0, ItemStack::count);
    let moved = capacity(host, resource).saturating_sub(count).min(amount);
    if moved == 0 {
        return 0;
    }
    let Some(stack) = resource.to_stack(count + moved) else {
        return 0;
    };
    slots.insert(slot, stack);
    moved
}

pub(crate) fn extract_slot(
    slots: &mut BTreeMap<u32, ItemStack>,
    slot: u32,
    resource: &ItemResource,
    amount: u32,
) -> u32 {
    let Some(stack) = slots.get_mut(&slot).filter(|stack| resource.matches(stack)) else {
        return 0;
    };
    let moved = stack.count().min(amount);
    if moved == 0 {
        return 0;
    }
    if moved == stack.count() {
        slots.remove(&slot);
    } else if stack.set_count(stack.count() - moved).is_err() {
        return 0;
    }
    moved
}
