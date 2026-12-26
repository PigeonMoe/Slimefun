// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    Host, HostTransaction, ItemResource, ItemStack, MenuClickedEvent, MenuRef, ServerHost,
    Transaction,
};
use std::collections::BTreeMap;

fn at(slots: &[(u32, ItemStack)], index: u32) -> Option<&ItemStack> {
    slots
        .iter()
        .find(|(slot, _)| *slot == index)
        .map(|(_, stack)| stack)
}

pub(crate) struct StorageSwap<'a> {
    pub(crate) slot: u32,
    menu: MenuRef,
    incoming: Option<&'a ItemStack>,
    stale: &'a mut bool,
}

impl StorageSwap<'_> {
    /// Call after validating the binding and decoding the live stack, before
    /// writing either inventory. The native menu mirror can lag a machine
    /// tick, another viewer's click or a cooler feed.
    pub(crate) fn checked_incoming(
        self,
        host: &dyn Host,
        current: Option<&ItemStack>,
    ) -> Result<Option<ItemStack>, ()> {
        let at = self.slot as usize;
        let shown = self.menu.slot(host, at).ok_or(())?;
        if shown.as_ref() != current {
            *self.stale = true;
            return Err(());
        }
        if current == self.incoming
            || (current.is_some() && self.menu.slot_gives(host, at) != Some(true))
            || self.incoming.is_some_and(|stack| {
                self.menu.slot_holds(host, at, stack).unwrap_or(0) < stack.count()
            })
        {
            return Err(());
        }
        Ok(self.incoming.cloned())
    }
}

/// Horizon handles PICKUP and QUICK_MOVE on backed menus. SWAP is delivered
/// untouched to menu_clicked. The storage callback replaces one top slot
/// and returns its old contents, or refuses the entire exchange.
/// Returns whether a manually rendered menu needs a refresh, including
/// stale clicks that moved nothing.
pub(crate) fn quick_swap(
    host: &mut dyn ServerHost,
    event: &MenuClickedEvent,
    size: u32,
    locked: Option<u32>,
    swap_storage: impl FnOnce(
        &mut dyn ServerHost,
        &Transaction,
        StorageSwap<'_>,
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
    let mut stale = false;
    let result = host.transaction(|host, tx| {
        let before = player.inventory_slots(host).ok_or(())?;
        let incoming = at(&before, hotkey);
        // inventory_slots omits stacks belonging to a removed mod. Confirm
        // just the apparently empty endpoints before changing either side.
        for index in [Some(hotkey), other].into_iter().flatten() {
            if at(&before, index).is_none()
                && host.player_inventory_slot_empty(player, index) != Some(true)
            {
                return Err(());
            }
        }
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
            None => swap_storage(
                host,
                tx,
                StorageSwap {
                    slot,
                    menu,
                    incoming,
                    stale: &mut stale,
                },
            )?,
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
    });
    result.is_ok() || stale
}

/// THROW is a manual drop, never an inventory replacement. Keep the exact
/// storage mutation and the player's toss in one root transaction. Horizon
/// also journals any refund requested by item_toss and can veto the root
/// when the entity is admitted, even if drop_stack has returned Ok(None).
pub(crate) fn throw(
    host: &mut dyn ServerHost,
    event: &MenuClickedEvent,
    size: u32,
    locked: Option<u32>,
    accepts: impl Fn(&dyn Host, &ItemStack) -> bool,
) -> bool {
    use mod_api::{GameMode, ItemPlace, MenuSlotBacking};

    if event.mode != 4 || !matches!(event.button, 0 | 1) || !(1..=54).contains(&size) {
        return false;
    }
    let Ok(slot) = usize::try_from(event.slot) else {
        return false;
    };
    let size = size as usize;
    if slot >= size + 36 {
        return false;
    }
    let Some(menu) = host.menu(event.uuid, event.window) else {
        return false;
    };
    if menu.carried(host) != Some(None)
        || menu.slot_count(host) != Some(size + 36)
        || host.player_frozen_handover(event.uuid).is_some()
        || host.transaction_current().is_some()
    {
        return false;
    }
    let Some(player) = host.player(event.uuid) else {
        return false;
    };
    if !matches!(
        player.game_mode(host),
        Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure)
    ) {
        return false;
    }
    let Some(backing) = menu.slot_backing(host, slot) else {
        return false;
    };
    let inventory = match backing {
        MenuSlotBacking::Place(place) if slot < size && !place.is_decoration() => None,
        MenuSlotBacking::Player(index) if slot >= size => {
            let offset = slot - size;
            let expected = if offset < 27 { offset + 9 } else { offset - 27 };
            if index != expected || Some(index as u32) == locked {
                return false;
            }
            Some(index as u32)
        }
        _ => return false,
    };
    if menu.slot_gives(host, slot) != Some(true) {
        return false;
    }
    let Some(Some(shown)) = menu.slot(host, slot) else {
        return false;
    };
    if !accepts(host, &shown) {
        return false;
    }
    let place = ItemPlace::MenuSlot { menu, slot };
    let resource = ItemResource::of(&shown);
    let count = if event.button == 0 { 1 } else { shown.count() };
    let Some(dropped) = resource.to_stack(count) else {
        return false;
    };
    let rest = resource.to_stack(shown.count() - count);
    let valid = |host: &dyn ServerHost| {
        host.menu(event.uuid, event.window) == Some(menu)
            && menu.carried(host) == Some(None)
            && menu.slot_backing(host, slot) == Some(backing)
            && host.player_frozen_handover(event.uuid).is_none()
    };
    let moved: Result<(), ()> = host.transaction(|host, tx| {
        if !valid(host) || place.stack(host).as_ref() != Some(&shown) {
            return Err(());
        }
        if let Some(index) = inventory {
            // The player's actual numbered slot is finite even in Creative.
            if at(&player.inventory_slots(host).ok_or(())?, index) != Some(&shown) {
                return Err(());
            }
            player
                .set_inventory_slot(host, index, rest.clone())
                .map_err(|_| ())?;
        } else if place.extract(host, tx, &resource, count) != count {
            return Err(());
        }
        if !valid(host)
            || place.stack(host) != rest
            || !matches!(player.drop_stack(host, dropped, true), Ok(None))
            || !valid(host)
            || place.stack(host) != rest
        {
            return Err(());
        }
        Ok(())
    });
    // A root veto restores storage without changing the closure's result.
    moved.is_ok() && valid(host) && place.stack(host) == rest
}

/// CLONE and PICKUP_ALL on real ChestMenu inventory slots. The caller has
/// already dispatched buttons and validated this particular menu session.
pub(crate) fn cursor_click(
    host: &mut dyn ServerHost,
    event: &MenuClickedEvent,
    size: u32,
    locked: Option<u32>,
    bound: impl Fn(&mut dyn ServerHost, usize) -> bool,
    accepts: impl Fn(&dyn Host, &ItemStack) -> bool,
) {
    use mod_api::{GameMode, ItemPlace, MenuSlotBacking};

    let (Some(player), Some(menu), Ok(clicked)) = (
        host.player(event.uuid),
        host.menu(event.uuid, event.window),
        usize::try_from(event.slot),
    ) else {
        return;
    };
    let size = size as usize;
    if !(1..=54).contains(&size)
        || clicked >= size + 36
        || menu.slot_count(host) != Some(size + 36)
        || host.player_frozen_handover(event.uuid).is_some()
    {
        return;
    }
    let backing = |host: &mut dyn ServerHost, slot| {
        let place = menu.slot_backing(host, slot)?;
        match place {
            MenuSlotBacking::Place(top)
                if slot < size && !top.is_decoration() && bound(host, slot) =>
            {
                Some(place)
            }
            MenuSlotBacking::Player(index) if slot >= size && Some(index as u32) != locked => {
                let offset = slot - size;
                (index == if offset < 27 { offset + 9 } else { offset - 27 }).then_some(place)
            }
            _ => None,
        }
    };
    let Some(start) = backing(host, clicked) else {
        return;
    };
    if host.transaction_current().is_some() {
        return;
    }
    let Some(mode @ (GameMode::Creative | GameMode::Survival | GameMode::Adventure)) =
        player.game_mode(host)
    else {
        return;
    };
    let Some(carried) = menu.carried(host) else {
        return;
    };
    let clone = match (event.mode, event.button) {
        (3, 2) if mode == GameMode::Creative && carried.is_none() => true,
        (6, 0 | 1) if carried.is_some() => false,
        _ => return,
    };
    // Paper's output handlers require an empty cursor. Output stacks
    // can still be swept from another slot.
    if !clone && matches!(start, MenuSlotBacking::Place(place) if !place.allows_insertion()) {
        return;
    }
    let Some(here) = menu.slot(host, clicked) else {
        return;
    };
    if here.as_ref().is_some_and(|stack| !accepts(host, stack))
        || (here.is_some() && menu.slot_gives(host, clicked) != Some(clone))
    {
        return;
    }
    let Some(seed) = carried.as_ref().or(here.as_ref()) else {
        return;
    };
    let resource = ItemResource::of(seed);
    let limit = stack_limit(host, &resource);
    let before = carried.as_ref().map_or(0, ItemStack::count);
    if limit <= before {
        return;
    }
    let cursor = menu.cursor();
    let valid = |host: &dyn ServerHost| {
        host.menu(event.uuid, event.window) == Some(menu)
            && host.player(event.uuid) == Some(player)
            && host.player_frozen_handover(event.uuid).is_none()
            && player.game_mode(host) == Some(mode)
    };
    let result = host.transaction(|host, tx| {
        if !valid(host)
            || backing(host, clicked) != Some(start)
            || cursor.stack(host) != carried
            || menu.carried(host).as_ref() != Some(&carried)
            || (ItemPlace::MenuSlot {
                menu,
                slot: clicked,
            })
            .stack(host)
                != here
        {
            return Err(());
        }
        // Keep decorative items when refreshing the cursor and both panes.
        let mut display = (0..size)
            .map(|slot| menu.slot(host, slot))
            .collect::<Option<Vec<_>>>()
            .ok_or(())?;
        let mut count = if clone { limit } else { before };
        if !clone {
            let inventory = player.inventory_slots(host).ok_or(())?;
            let mut candidates = Vec::new();
            for n in 0..size + 36 {
                let slot = if event.button == 0 { n } else { size + 35 - n };
                let shown = if slot < size {
                    display[slot].as_ref()
                } else {
                    let index = (slot - size + 9) % 36;
                    at(&inventory, index as u32)
                };
                if let Some(stack) = shown.filter(|s| resource.matches(s)) {
                    candidates.push((slot, stack.count()));
                }
            }
            // A stable partition preserves direction within both passes.
            candidates.sort_by_key(|&(_, have)| have == limit);
            for (slot, have) in candidates {
                if count == limit {
                    break;
                }
                let Some(source) = backing(host, slot) else {
                    continue;
                };
                if menu.slot_gives(host, slot) != Some(true) {
                    continue;
                }
                let place = ItemPlace::MenuSlot { menu, slot };
                let expected = resource.to_stack(have);
                if menu.slot(host, slot) != Some(expected.clone()) || place.stack(host) != expected
                {
                    return Err(());
                }
                let take = have.min(limit - count);
                let rest = resource.to_stack(have - take);
                if let MenuSlotBacking::Player(index) = source {
                    // Creative hands supply infinite items. Debit the numbered slot.
                    player
                        .set_inventory_slot(host, index as u32, rest.clone())
                        .map_err(|_| ())?;
                } else {
                    if place.extract(host, tx, &resource, take) != take {
                        return Err(());
                    }
                    display[slot] = rest.clone();
                }
                if place.stack(host) != rest || backing(host, slot) != Some(source) {
                    return Err(());
                }
                count += take;
            }
        }
        let next = resource.to_stack(count).ok_or(())?;
        if count == before
            || !valid(host)
            || cursor.stack(host) != carried
            || cursor.insert(host, tx, &resource, count - before) != count - before
            || !valid(host)
            || cursor.stack(host).as_ref() != Some(&next)
            || menu.carried(host).flatten().as_ref() != Some(&next)
        {
            return Err(());
        }
        Ok((display, next))
    });
    if let Ok((display, next)) = result
        && valid(host)
        && menu.carried(host).flatten() == Some(next)
    {
        let _ = host.menu_set_items(event.uuid, event.window, display);
    }
}

pub(crate) fn capacity(host: &dyn Host, resource: &ItemResource) -> u32 {
    stack_limit(host, resource).min(64)
}

fn stack_limit(host: &dyn Host, resource: &ItemResource) -> u32 {
    crate::items::resource_limit(host, resource).unwrap_or(0)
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
