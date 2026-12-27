// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::multi_tool::tool_binding;
use std::sync::atomic::{AtomicU64, Ordering};

// A shears capability is granted only while BackpackListener is opening or
// showing this particular tool. Menu window numbers can be reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ToolView {
    session: u64,
    size: u32,
    slot: i32,
    binding: (&'static str, usize),
    pub(super) cooler: bool,
}

impl ToolView {
    fn slot(host: &dyn Host, at: &ItemPlace) -> Option<i32> {
        let holder = BackpackInventory::holder(host, at)?;
        match *at {
            ItemPlace::PlayerHand {
                hand: Hand::Main, ..
            } => host
                .player(holder)?
                .selected_slot(host)
                .filter(|&slot| slot < 9)
                .map(|slot| slot as i32),
            ItemPlace::PlayerHand {
                hand: Hand::Off, ..
            } => Some(-106),
            ItemPlace::PlayerSlot { slot, .. } => Some(slot),
            _ => None,
        }
    }

    pub(super) fn matches(
        self,
        host: &dyn Host,
        at: &ItemPlace,
        held: &ItemStack,
        id: BackpackId,
    ) -> bool {
        held.count() == 1
            && Self::slot(host, at) == Some(self.slot)
            && tool_binding(host, held) == Some(self.binding)
            && binding(held) == Ok(Binding::Named(id))
    }

    pub(super) fn inventory(
        host: &mut dyn ServerHost,
        at: &ItemPlace,
        player: u128,
        held: &ItemStack,
    ) -> Option<BackpackInventory> {
        let open = VIEWERS.lock().unwrap().get(&player).copied()?;
        let tool = open.tool?;
        if !tool.matches(host, at, held, open.id)
            || accessible_generation(host, player, open.id.owner) != Ok(open.generation)
        {
            return None;
        }
        let bag = live_bag(host, open.id, tool.size).ok()??;
        Some(BackpackInventory {
            at: at.clone(),
            tool: Some(tool),
            id: open.id,
            generation: open.generation,
            size: bag.size,
            cooler: tool.cooler,
        })
    }
}

impl BackpackMenus {
    pub(crate) fn use_multi_tool(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        hand: Hand,
        paid: &ItemStack,
        target: &'static str,
        guide: &crate::guide::Guide,
    ) {
        let Some(identity) = tool_binding(host, paid) else {
            return;
        };
        let capacity = if target == RESTORED_BACKPACK.id() {
            54
        } else if let Some((size, _)) = tier(target) {
            size
        } else {
            return;
        };
        let place = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        let Some(slot) = ToolView::slot(host, &place) else {
            return;
        };
        if place.stack(host).as_ref() != Some(paid) {
            return;
        }
        let marker = optional_binding(paid);
        let owner = match marker {
            Ok(Some(Binding::Named(id))) => id.owner,
            _ => player.uuid(),
        };
        let generation = match accessible_generation(host, player.uuid(), owner) {
            Ok(generation) => generation,
            Err(reason) => {
                let _ = player.tell(host, Text::literal(reason));
                return;
            }
        };
        if !matches!(marker, Ok(Some(_))) && (generation.is_some() || crate::player_sync::strict())
        {
            let _ = player.tell(host, Text::literal("网络模式下只能使用已加载的本人背包。"));
            return;
        }
        if paid.count() != 1 {
            guide.tell_use_message(host, player, "backpack.no-stack");
            return;
        }
        // Unlike most handlers, BackpackListener rechecks the target itself.
        if guide.refuses_activation(host, player, target) {
            return;
        }
        let marker = match marker {
            Ok(Some(marker)) => marker,
            Ok(None) => {
                // A normal MultiTool has no backpack line. Paper plays the
                // sound but getBackpack never resolves an inventory.
                Self::open_sound(host, player);
                return;
            }
            Err(reason) => {
                let _ = player.tell(host, Text::literal(reason));
                return;
            }
        };
        let result = (|| -> Result<_, String> {
            let id = match marker {
                Binding::Blank => {
                    let reserved = archived_ids(host, player.uuid())?;
                    initialize_blank(
                        host,
                        &place,
                        player.uuid(),
                        reserved.as_deref(),
                        paid,
                        capacity,
                    )?
                }
                Binding::Named(id) => id,
            };
            // Only a placeholder uses the selected tier. A numbered tool
            // always follows its saved record, even after a mode change.
            let bag = load_bag(host, id)?.ok_or(MISSING_BACKPACK)?;
            static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
            let tool = ToolView {
                session: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
                size: bag.size,
                slot,
                binding: identity,
                cooler: target == COOLER.id(),
            };
            Ok((id, bag.size, Some(tool)))
        })();
        self.present(host, player, hand, paid, guide, result);
    }
}
