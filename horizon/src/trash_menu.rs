// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::menu_swap::{capacity, extract_slot, insert_slot, quick_swap};
use mod_api::{MenuClickedEvent, MenuClosedEvent, MenuSlotBacking, PlaceProvider};
use std::sync::{Arc, Mutex};

const PROVIDER: &str = "slimefun:portable_dustbin";
const SIZE: u32 = 27;
const BITS: u32 = 5;

// The player owns a throwaway inventory until close. A no-codec attachment
// joins the host's item transaction (including abort) but never a save file.
#[derive(Clone, Default)]
struct Bin {
    id: u64,
    slots: BTreeMap<u32, ItemStack>,
}
static BIN: AttachmentType<Bin> = AttachmentType {
    namespace: "slimefun",
    name: "open_dustbin",
    default: Bin::default,
    codec: None,
    copy_on_death: false,
    sync: false,
};

#[derive(Clone, Copy)]
struct View {
    player: PlayerRef,
    window: i32,
    block: Option<TrashInventory>,
    binding: bool,
}

static VIEWS: Mutex<BTreeMap<u64, View>> = Mutex::new(BTreeMap::new());
static NEXT: Mutex<u64> = Mutex::new(0);

fn track(host: &mut dyn ServerHost, view: View) -> Option<u64> {
    logout(host, view.player.uuid());
    let mut next = NEXT.lock().unwrap();
    *next = next.checked_add(1).filter(|id| *id <= u64::MAX >> BITS)?;
    VIEWS.lock().unwrap().insert(*next, view);
    Some(*next)
}

fn forget(host: &mut dyn ServerHost, uuid: u128, window: Option<i32>) {
    let old = {
        let mut views = VIEWS.lock().unwrap();
        let Some(id) = views.iter().find_map(|(&id, v)| {
            (v.player.uuid() == uuid && window.is_none_or(|w| w == v.window)).then_some(id)
        }) else {
            return;
        };
        views.remove(&id)
    };
    if old.is_some_and(|v| v.block.is_none()) {
        let _ = BIN.remove(host, Holder::Player(uuid));
    }
}

pub(crate) fn closed(host: &mut dyn ServerHost, event: &MenuClosedEvent) {
    forget(host, event.uuid, Some(event.window));
}

pub(crate) fn logout(host: &mut dyn ServerHost, uuid: u128) {
    forget(host, uuid, None);
}

pub(crate) fn stop(host: &mut dyn ServerHost) {
    let open = std::mem::take(&mut *VIEWS.lock().unwrap());
    for view in open.values().filter(|v| v.block.is_none()) {
        let _ = BIN.remove(host, Holder::Player(view.player.uuid()));
    }
}

pub(super) fn track_block(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    window: i32,
    block: TrashInventory,
) {
    if track(
        host,
        View {
            player,
            window,
            block: Some(block),
            binding: false,
        },
    )
    .is_none()
    {
        host.close_menu(player.uuid());
    }
}

fn place(id: u64, slot: u32) -> MenuSlotPlace {
    MenuSlotPlace::ModSlot {
        provider: PROVIDER,
        key: (id << BITS) | u64::from(slot),
    }
}

pub(super) fn open_portable(host: &mut dyn ServerHost, player: PlayerRef, title: Text) -> bool {
    let uuid = player.uuid();
    let Ok(Some(window)) = host.open_menu(uuid, 3, title, vec![], MenuReplace::CloseFirst) else {
        return false;
    };
    let Some(id) = track(
        host,
        View {
            player,
            window,
            block: None,
            binding: true,
        },
    ) else {
        host.close_menu(uuid);
        return false;
    };
    let slots = (0..SIZE).map(|slot| place(id, slot)).collect();
    if BIN
        .set(
            host,
            Holder::Player(uuid),
            Bin {
                id,
                ..Default::default()
            },
        )
        .is_err()
        || player.back_mod_menu_slots(host, window, slots).is_err()
    {
        forget(host, uuid, Some(window));
        host.close_menu(uuid);
        return false;
    }
    let mut views = VIEWS.lock().unwrap();
    let Some(view) = views.get_mut(&id) else {
        return false;
    };
    view.binding = false;
    true
}

pub(crate) fn clicked(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    event: &MenuClickedEvent,
) -> bool {
    if !matches!(event.mode, 2..=4 | 6) || crate::menu_click::classify(event).is_none() {
        return false;
    }
    let target = VIEWS.lock().unwrap().iter().find_map(|(&id, &v)| {
        (!v.binding && v.player.uuid() == event.uuid && v.window == event.window).then_some((id, v))
    });
    let Some((id, view)) = target else {
        return false;
    };
    let Some(menu) = host.menu(event.uuid, event.window) else {
        return true;
    };
    let (item, requirement) = if let Some(block) = view.block {
        if block.data(host).is_none() {
            host.close_menu(event.uuid);
            return true;
        }
        (TRASH_CAN_BLOCK, CAN_RESEARCH)
    } else {
        (PORTABLE_DUSTBIN, PORTABLE_RESEARCH)
    };
    if host.player(event.uuid) != Some(view.player)
        || menu.slot_count(host) != Some(SIZE as usize + 36)
        || !research::can_use(host, view.player, &requirement)
        || guide
            .item_permissions
            .denial(host, view.player, item.id())
            .is_some()
    {
        host.close_menu(event.uuid);
        return true;
    }
    let bound = |host: &dyn mod_api::Host, slot: u32| {
        let expected = if let Some(block) = view.block {
            if !(10..=16).contains(&slot) {
                return false;
            }
            MenuSlotPlace::BlockEntityItems {
                entity: block.entity,
                slot: (slot - 10) as usize,
                allow_insert: true,
            }
        } else {
            place(id, slot)
        };
        menu.slot_backing(host, slot as usize) == Some(MenuSlotBacking::Place(expected))
    };
    if host.menu(event.uuid, event.window) != Some(menu) {
        return true;
    }
    if matches!(event.mode, 3 | 6) {
        crate::menu_swap::cursor_click(
            host,
            event,
            SIZE,
            None,
            |host, slot| bound(host, slot as u32),
            |_, _| true,
        );
        return true;
    }
    if event.mode == 4 {
        let slot = event.slot as u32;
        if slot >= SIZE || bound(host, slot) {
            crate::menu_swap::throw(host, event, SIZE, None, |_, _| true);
        }
        return true;
    }
    quick_swap(host, event, SIZE, None, |host, _, swap| {
        let slot = swap.slot;
        if !bound(host, slot) {
            return Err(());
        }
        let replacement = |host: &dyn Host, old: Option<&ItemStack>| {
            let incoming = swap.checked_incoming(host, old)?;
            if incoming
                .as_ref()
                .is_some_and(|s| s.count() > capacity(host, &ItemResource::of(s)))
            {
                return Err(());
            }
            Ok(incoming)
        };
        if let Some(block) = view.block {
            let index = slot.checked_sub(10).ok_or(())? as usize;
            let old = block.checked_slot(host, index).ok_or(())?;
            let incoming = replacement(host, old.as_ref())?;
            block.write(host, index, incoming).ok_or(())?;
            Ok(old)
        } else {
            let holder = Holder::Player(event.uuid);
            let mut bin = load(host, holder, id).ok_or(())?;
            let old = bin.slots.remove(&slot);
            if let Some(stack) = replacement(host, old.as_ref())? {
                bin.slots.insert(slot, stack);
            }
            BIN.set(host, holder, bin).map_err(|_| ())?;
            Ok(old)
        }
    });
    true
}

fn load(host: &mut dyn ServerHost, holder: Holder, id: u64) -> Option<Bin> {
    BIN.get_existing(host, holder)
        .ok()?
        .filter(|bin| bin.id == id)
}

pub(super) struct Portable;

pub(super) fn register(registrar: &mut dyn Registrar) {
    registrar.place_provider(PROVIDER, Arc::new(Portable));
}

fn target(host: &mut dyn ServerHost, key: u64) -> Option<(Holder, u32)> {
    let slot = (key & ((1 << BITS) - 1)) as u32;
    let view = *VIEWS.lock().unwrap().get(&(key >> BITS))?;
    let uuid = view.player.uuid();
    if slot >= SIZE
        || view.binding
        || view.block.is_some()
        || host.player(uuid) != Some(view.player)
        || host.menu(uuid, view.window).is_none()
        || crate::player_sync::blocked(host, uuid)
        || !research::can_use(host, view.player, &PORTABLE_RESEARCH)
    {
        return None;
    }
    Some((Holder::Player(uuid), slot))
}

fn change(
    host: &mut dyn ServerHost,
    key: u64,
    operation: impl FnOnce(&dyn Host, &mut BTreeMap<u32, ItemStack>, u32) -> u32,
) -> u32 {
    let Some((holder, slot)) = target(host, key) else {
        return 0;
    };
    let Some(mut bin) = load(host, holder, key >> BITS) else {
        return 0;
    };
    let moved = operation(host, &mut bin.slots, slot);
    if moved > 0 && BIN.set(host, holder, bin).is_ok() {
        moved
    } else {
        0
    }
}

impl PlaceProvider for Portable {
    fn menu_slot_exists(&self, host: &mut dyn ServerHost, key: u64) -> bool {
        // Horizon resolves every place while binding. Inside an item-use
        // callback the player's menu is hidden until the turn ends. Only
        // acknowledge the pending keys here. All item reads and writes
        // still require a finished binding and the live window in target().
        let pending = VIEWS
            .lock()
            .unwrap()
            .get(&(key >> BITS))
            .is_some_and(|v| v.binding);
        if pending {
            return (key & ((1 << BITS) - 1)) < u64::from(SIZE);
        }
        target(host, key).is_some()
    }
    fn menu_slot_capacity(&self, host: &mut dyn ServerHost, key: u64, item: &ItemResource) -> u32 {
        if target(host, key).is_some() {
            capacity(host, item)
        } else {
            0
        }
    }
    fn stack(&self, host: &mut dyn ServerHost, key: u64) -> Option<ItemStack> {
        let (holder, slot) = target(host, key)?;
        load(host, holder, key >> BITS)?.slots.remove(&slot)
    }
    fn insert(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        key: u64,
        item: &ItemResource,
        amount: u32,
    ) -> u32 {
        change(host, key, |host, slots, slot| {
            insert_slot(host, slots, slot, item, amount)
        })
    }
    fn extract(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        key: u64,
        item: &ItemResource,
        amount: u32,
    ) -> u32 {
        change(host, key, |_, slots, slot| {
            extract_slot(slots, slot, item, amount)
        })
    }
}
