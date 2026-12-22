// SPDX-License-Identifier: GPL-3.0-only

use mod_api::MenuClickedEvent;

/// The two booleans ChestMenu's MenuListener passes to a button handler.
/// A number key, even key 2, is not a right click. Ctrl+Q is not Shift.
/// Inventory slots still use Horizon's own moves and menu_swap::quick_swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Click {
    pub(crate) right: bool,
    pub(crate) shift: bool,
}

pub(crate) fn classify(event: &MenuClickedEvent) -> Option<Click> {
    if event.slot < 0 {
        return None;
    }
    match (event.mode, event.button) {
        (0 | 1, 0 | 1) => Some(Click {
            right: event.button == 1,
            shift: event.mode == 1,
        }),
        // SWAP (hotbar or offhand), CLONE (middle), THROW, PICKUP_ALL.
        (2, 0..=8 | 40) | (3, 2) | (4 | 6, 0 | 1) => Some(Click {
            right: false,
            shift: false,
        }),
        // QUICK_CRAFT belongs to InventoryDragEvent.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chest_menu_receives_only_paper_button_clicks_with_exact_modifiers() {
        let check = |mode, button, slot| {
            classify(&MenuClickedEvent {
                uuid: 1,
                window: 2,
                mode,
                button,
                slot,
            })
        };
        for (mode, button, right, shift) in [
            (0, 0, false, false),
            (0, 1, true, false),
            (1, 0, false, true),
            (1, 1, true, true),
        ] {
            assert_eq!(check(mode, button, 3), Some(Click { right, shift }));
        }
        for (mode, button) in
            (0..=8)
                .map(|n| (2, n))
                .chain([(2, 40), (3, 2), (4, 0), (4, 1), (6, 0), (6, 1)])
        {
            assert_eq!(check(mode, button, 3), check(0, 0, 3));
            assert_eq!(check(mode, button, -999), None);
        }
        for (mode, button) in [
            (-1, 0),
            (0, -1),
            (0, 2),
            (1, 2),
            (2, -1),
            (2, 9),
            (2, 39),
            (2, 41),
            (3, 0),
            (3, 1),
            (3, 3),
            (4, 2),
            (5, 0),
            (5, 1),
            (5, 5),
            (5, 9),
            (6, 2),
            (7, 0),
        ] {
            assert_eq!(check(mode, button, 3), None, "{mode}/{button}");
        }
    }
}
