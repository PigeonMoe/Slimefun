// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    ActiveEffect, Host, HostTransaction, ItemStack, LivingRef, PlayerRef, ScheduledTaskEvent,
    ServerHost, SoundSource, Tag, TaskId,
};

use super::BackpackStore;
use super::{
    BackpackId, BackpackMenus, Binding, GlobalBackpacks, accessible_generation, binding, live_bag,
};
use crate::{
    item_action::{described_stack_value, edit_bounded_stack},
    items::{HeadTexture, item},
    thermal_machines::COOLING,
};

item!(
    COOLER,
    "player_head",
    "Cooler",
    "aqua",
    None,
    Some(HeadTexture {
        profile: [-373878764, 1246556139, 262893125, -2063993581],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2Q0YzE1NzI1ODRlYjVkZTIyOWRlOWY1YTRmNzc5ZDBhYWNiYWZmZDMzYmNiMzNlYjQ1MzZhNmEyYmM2YTEifX19",
    })
);

pub(super) const SIZE: u32 = 27;

struct PendingDrink {
    player: PlayerRef,
    id: BackpackId,
    generation: Option<u128>,
    cooler: ItemStack,
}

impl PendingDrink {
    fn current(&self, host: &dyn ServerHost) -> Result<bool, String> {
        Ok(host.player(self.player.uuid()) == Some(self.player)
            && accessible_generation(host, self.player.uuid(), self.id.owner)? == self.generation
            && LivingRef::new(self.player.entity())
                .health(host)
                .is_some_and(|health| health > 0.0))
    }
}

#[derive(Default)]
pub(crate) struct CoolerFeed(Mutex<BTreeMap<TaskId, PendingDrink>>);

impl CoolerFeed {
    pub(crate) fn check(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        guide: &crate::guide::Guide,
    ) {
        let Some(slots) = player.inventory_slots(host) else {
            return;
        };
        let coolers: Vec<_> = slots
            .into_iter()
            .filter(|(slot, stack)| *slot <= 40 && COOLER.matches(host, stack))
            .map(|(_, stack)| stack)
            .collect();
        if coolers.is_empty() || guide.refuses_activation(host, player, COOLER.id()) {
            return;
        }
        // Record identities are captured at the event. Paper schedules a task
        // for each Cooler, including a borrowed one in standalone mode.
        let ids = coolers
            .into_iter()
            .filter_map(|stack| match binding(&stack) {
                Ok(Binding::Named(id)) => Some((id, stack)),
                _ => None,
            });
        for (id, cooler) in ids {
            if let Ok(generation) = accessible_generation(host, player.uuid(), id.owner)
                && live_bag(host, id, SIZE).ok().flatten().is_some()
                && let Ok(task) = host.schedule_task(1, 0)
            {
                self.0.lock().unwrap().insert(
                    task,
                    PendingDrink {
                        player,
                        id,
                        generation,
                        cooler,
                    },
                );
            }
        }
    }

    pub(crate) fn due(
        &self,
        host: &mut dyn ServerHost,
        event: &ScheduledTaskEvent<'_>,
        menus: &BackpackMenus,
        permissions: &crate::item_permissions::ItemPermissions,
    ) {
        if event.owner != "slimefun" {
            return;
        }
        let pending = self.0.lock().unwrap().remove(&event.id);
        if let Some(pending) = pending
            && host.player(pending.player.uuid()) == Some(pending.player)
            && permissions.allows_passive(host, pending.player, COOLER.id(), &COOLING)
            && drink(host, &pending).unwrap_or_default()
        {
            menus.refresh_cooler(host, pending.id);
        }
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

fn first_named_potion<'a>(
    host: &dyn Host,
    slots: &'a BTreeMap<u32, ItemStack>,
) -> Option<(u32, &'a ItemStack)> {
    slots
        .iter()
        .find(|(_, stack)| {
            stack.item().id(host) == "minecraft:potion"
                && stack.components().is_some_and(|components| {
                    components
                        .as_nbt()
                        .contains_key(&"minecraft:custom_name".into())
                })
        })
        .map(|(&slot, stack)| (slot, stack))
}

fn number(tag: Option<&Tag>) -> Option<i32> {
    match tag? {
        Tag::Byte(n) => Some(i32::from(*n)),
        Tag::Short(n) => Some(i32::from(*n)),
        Tag::Int(n) => Some(*n),
        _ => None,
    }
}

fn custom_effects(host: &dyn Host, stack: &ItemStack) -> Vec<ActiveEffect> {
    let Some(Tag::List(effects)) = stack
        .components()
        .and_then(|patch| patch.as_nbt().get(&"minecraft:potion_contents".into()))
        .and_then(|contents| contents.get("custom_effects"))
    else {
        return Vec::new();
    };
    effects
        .iter()
        .filter_map(|effect| {
            let Tag::String(id) = effect.get("id")? else {
                return None;
            };
            let key = host.effect_key(&id.to_string().ok()?)?;
            let particles = number(effect.get("show_particles")) != Some(0);
            Some(ActiveEffect::new(
                key,
                number(effect.get("duration")).unwrap_or(0),
                i32::from(number(effect.get("amplifier")).unwrap_or(0) as u8),
                number(effect.get("ambient")).is_some_and(|value| value != 0),
                particles,
                number(effect.get("show_icon")).map_or(particles, |value| value != 0),
            ))
        })
        .collect()
}

fn take_drink(
    host: &mut dyn ServerHost,
    id: BackpackId,
    select: impl FnOnce(&mut dyn ServerHost, u32, &ItemStack) -> Option<ItemStack>,
) -> Result<Option<(u32, ItemStack)>, String> {
    let Some(before) = live_bag(host, id, SIZE)? else {
        return Ok(None);
    };
    let Some((slot, stack)) = first_named_potion(host, &before.slots) else {
        return Ok(None);
    };
    let Some(drink) = select(host, slot, stack) else {
        return Ok(None);
    };
    // Paper's listener edits a live Inventory. A mod handling the feed event
    // may have moved the drink or changed other slots in the same cooler.
    host.transaction(|host, tx| {
        let Some(mut bag) = live_bag(host, id, SIZE)? else {
            return Ok::<_, String>(None);
        };
        if bag.slots.get(&slot) != Some(stack) {
            return Ok(None);
        }
        // This is an inventory slot removal in Paper, including stacks saved
        // before the item restrictions were added. No bottle is returned.
        bag.slots.remove(&slot);
        let data = bag.to_nbt(host)?;
        GlobalBackpacks.save(host, tx, id, data)?;
        Ok(Some((slot, drink)))
    })
}

fn selected_drink(
    host: &mut dyn ServerHost,
    pending: &PendingDrink,
    slot: u32,
    stack: &ItemStack,
) -> Option<ItemStack> {
    let context = serde_json::json!({
        "player": crate::pm_profile::uuid_string(pending.player.uuid()),
        "cooler": described_stack_value(host, &pending.cooler),
        "slot": slot,
    });
    let drink = edit_bounded_stack(host, "slimefun:cooler_feed_player", context, stack)?;
    // These are the three PotionMeta materials Paper accepts for replacement.
    matches!(
        drink.item().id(host).as_str(),
        "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion"
    )
    .then_some(drink)
}

fn drink(host: &mut dyn ServerHost, pending: &PendingDrink) -> Result<bool, String> {
    // Effects and saturation cannot be rolled back with an enclosing transaction.
    if host.transaction_current().is_some() || !pending.current(host)? {
        return Ok(false);
    }
    let Some((slot, drink)) = take_drink(host, pending.id, |host, slot, stack| {
        let drink = selected_drink(host, pending, slot, stack)?;
        pending.current(host).ok()?.then_some(drink)
    })?
    else {
        return Ok(false);
    };
    // A backed menu listener can veto the root commit after the closure returned Ok.
    // Confirm the removal in the same owner's live record before granting anything.
    if !pending.current(host)?
        || live_bag(host, pending.id, SIZE)?.is_none_or(|bag| bag.slots.contains_key(&slot))
    {
        return Ok(false);
    }
    let player = pending.player;
    let living = LivingRef::new(player.entity());
    for effect in custom_effects(host, &drink) {
        let _ = living.add_effect(host, &effect);
    }
    let _ = player.set_saturation(host, 6.0);
    let _ = player.play_sound(
        host,
        "minecraft:entity.generic.drink",
        SoundSource::Players,
        1.0,
        1.0,
    );
    Ok(true)
}

#[cfg(test)]
#[path = "cooler_transaction_tests.rs"]
mod transaction_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backpacks::{Backpack, BackpackInventory, assign_item_id};
    use crate::items::{CHRISTMAS_EGG_NOG, GOLDEN_APPLE_JUICE, Kind};
    use mod_api::{
        Compound, Hand, Identifier, ItemPlace, ItemResource, ResourceHandler, testing::FakeHost,
    };

    pub(super) fn fixture() -> FakeHost {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["potion", "splash_potion", "player_head", "diamond"]
                    .map(|id| Identifier::parse(&format!("minecraft:{id}")).unwrap()),
            )
            .unwrap();
        host
    }

    #[test]
    fn cooler_menu_accepts_juice_and_uses_the_transferred_paper_record() {
        let mut host = fixture();
        let id = BackpackId {
            owner: 3,
            number: 7,
        };
        let mut cooler = COOLER.stack(&host, 1).unwrap();
        assert_eq!(binding(&cooler), Ok(Binding::Blank));
        assign_item_id(&mut cooler, id).unwrap();
        host.join(5, 10).slots.insert(-106, cooler);
        host.transaction(|host, tx| {
            let record = Backpack {
                size: SIZE,
                slots: BTreeMap::new(),
                paper: true,
            }
            .to_nbt(host)?;
            GlobalBackpacks.save(host, tx, id, record)
        })
        .unwrap();
        let view = BackpackInventory {
            at: ItemPlace::PlayerHand {
                player: 5,
                hand: Hand::Off,
            },
            id,
            generation: None,
            size: SIZE,
            cooler: true,
            tool: None,
        };
        let potion = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
        let diamond = Kind::Vanilla("minecraft:diamond").stack(&host, 1).unwrap();
        let eggnog = CHRISTMAS_EGG_NOG.stack(&host, 1).unwrap();
        assert_eq!(view.size(&mut host), 27);
        host.transaction(|host, tx| {
            assert_eq!(view.insert(host, tx, 0, &ItemResource::of(&potion), 1), 0);
            assert_eq!(view.insert(host, tx, 1, &ItemResource::of(&diamond), 1), 0);
            assert_eq!(view.insert(host, tx, 26, &ItemResource::of(&eggnog), 1), 1);
            Ok::<_, ()>(())
        })
        .unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        let saved = live_bag(&mut host, id, SIZE).unwrap().unwrap();
        assert_eq!(saved.slots, BTreeMap::from([(26, eggnog)]));
        assert!(saved.paper);
        let recipe = crate::recipes::crafting()
            .find(|recipe| recipe.output.kind == COOLER)
            .unwrap();
        assert_eq!((recipe.research.id, recipe.output.count), ("cooler", 1));
        assert_eq!(
            recipe.inputs.map(|kind| kind.unwrap().id()),
            [
                "CLOTH",
                "CLOTH",
                "CLOTH",
                "ALUMINUM_INGOT",
                "COOLING_UNIT",
                "ALUMINUM_INGOT",
                "ALUMINUM_INGOT",
                "ALUMINUM_INGOT",
                "ALUMINUM_INGOT",
            ]
        );
    }

    #[test]
    fn cooler_consumes_the_first_named_drink_whole_and_leaves_other_paper_slots() {
        let mut host = fixture();
        let id = BackpackId {
            owner: 9,
            number: 1,
        };
        let unnamed = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
        let mut named = Kind::Vanilla("minecraft:potion").stack(&host, 3).unwrap();
        let name = Compound::from([("minecraft:custom_name".into(), Tag::String("Drink".into()))]);
        named.set_components(name.clone()).unwrap();
        let mut splash = Kind::Vanilla("minecraft:splash_potion")
            .stack(&host, 1)
            .unwrap();
        splash.set_components(name).unwrap();
        let golden = GOLDEN_APPLE_JUICE.stack(&host, 1).unwrap();
        host.transaction(|host, tx| {
            let record = Backpack {
                size: SIZE,
                slots: BTreeMap::from([
                    (0, unnamed.clone()),
                    (1, splash.clone()),
                    (2, named),
                    (8, golden.clone()),
                ]),
                paper: true,
            }
            .to_nbt(host)?;
            GlobalBackpacks.save(host, tx, id, record)
        })
        .unwrap();
        assert_eq!(
            take_drink(&mut host, id, |_, slot, stack| {
                assert_eq!((slot, stack.count()), (2, 3));
                None
            })
            .unwrap(),
            None
        );
        assert_eq!(
            live_bag(&mut host, id, SIZE).unwrap().unwrap().slots[&2].count(),
            3
        );
        assert_eq!(
            take_drink(&mut host, id, |_, slot, _| {
                assert_eq!(slot, 2);
                Some(splash.clone())
            })
            .unwrap(),
            Some((2, splash.clone()))
        );
        let saved = live_bag(&mut host, id, SIZE).unwrap().unwrap();
        assert_eq!(
            saved.slots,
            BTreeMap::from([(0, unnamed), (1, splash), (8, golden)])
        );
    }

    #[test]
    fn cooler_feed_preserves_listener_edits_and_never_consumes_a_replaced_slot() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = fixture();
        let id = BackpackId {
            owner: 17,
            number: 2,
        };
        let named = |label: &str| {
            let mut potion = Kind::Vanilla("minecraft:potion").stack(&host, 1).unwrap();
            potion
                .set_components(Compound::from([(
                    "minecraft:custom_name".into(),
                    Tag::String(label.into()),
                )]))
                .unwrap();
            potion
        };
        let original = named("Apple");
        let replacement = named("Orange");
        let record = Backpack {
            size: SIZE,
            slots: BTreeMap::from([(3, original.clone())]),
            paper: true,
        }
        .to_nbt(&host)
        .unwrap();
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, record))
            .unwrap();

        // A listener replaces the selected drink. Its replacement must survive
        // and the player must not receive the original's effects for free.
        let replace = |host: &mut dyn ServerHost, slot: u32, stack: ItemStack| {
            host.transaction(|host, tx| {
                let mut current = live_bag(host, id, SIZE)?.unwrap();
                current.slots.insert(slot, stack);
                let data = current.to_nbt(host)?;
                GlobalBackpacks.save(host, tx, id, data)
            })
            .unwrap();
        };
        let result = take_drink(&mut host, id, |host, slot, drink| {
            assert_eq!((slot, drink), (3, &original));
            replace(host, slot, replacement.clone());
            Some(drink.clone())
        });
        assert_eq!(result, Ok(None));
        assert_eq!(
            live_bag(&mut host, id, SIZE).unwrap().unwrap().slots[&3],
            replacement
        );

        // A change to a different slot must survive a successful consumption.
        let result = take_drink(&mut host, id, |host, slot, drink| {
            assert_eq!((slot, drink), (3, &replacement));
            replace(host, 8, original.clone());
            Some(drink.clone())
        });
        assert!(result.unwrap().is_some());
        let bag = live_bag(&mut host, id, SIZE).unwrap().unwrap();
        assert_eq!(bag.slots, BTreeMap::from([(8, original)]));
        assert!(bag.paper);
    }

    #[test]
    fn cooler_event_reads_the_source_slot_and_accepts_only_a_replacement_potion() {
        use crate::hand_machine::craft_tests::CraftHost;
        use mod_api::prelude::PlayersHost;
        use serde_json::json;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let player = host.player(1).unwrap();
        let pending = PendingDrink {
            player,
            id: BackpackId {
                owner: 1,
                number: 2,
            },
            generation: None,
            cooler: COOLER.stack(&host, 1).unwrap(),
        };
        let original = host.stock("minecraft:potion", 1);
        host.auxiliary_response = Some(None);
        assert!(selected_drink(&mut host, &pending, 4, &original).is_none());
        let (topic, context, proposed) = &host.auxiliary_actions[0];
        assert_eq!(topic, "slimefun:cooler_feed_player");
        assert_eq!(
            context["player"],
            crate::pm_profile::uuid_string(player.uuid())
        );
        assert_eq!(context["slot"], 4);
        assert_eq!(context["cooler"]["id"], "minecraft:player_head");
        assert_eq!(*proposed, json!({"id":"minecraft:potion","count":1}));
        host.auxiliary_response = Some(Some(
            json!({"id":"minecraft:diamond","count":1}).to_string(),
        ));
        assert!(selected_drink(&mut host, &pending, 4, &original).is_none());
        host.auxiliary_response = Some(Some(
            json!({"id":"minecraft:splash_potion","count":1}).to_string(),
        ));
        assert_eq!(
            selected_drink(&mut host, &pending, 4, &original),
            Some(host.stock("minecraft:splash_potion", 1)),
        );
    }

    #[test]
    fn a_cooler_with_large_data_preserves_the_full_drink_on_echo_and_still_honors_vetoes() {
        use crate::{hand_machine::craft_tests::CraftHost, item_action::with_large_components};
        use mod_api::prelude::PlayersHost;
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        let pending = PendingDrink {
            player: host.player(1).unwrap(),
            id: BackpackId {
                owner: 1,
                number: 2,
            },
            generation: None,
            cooler: with_large_components(&host, COOLER.stack(&host, 1).unwrap()),
        };
        let drink = with_large_components(&host, host.stock("minecraft:potion", 1));
        assert_eq!(
            selected_drink(&mut host, &pending, 4, &drink).as_ref(),
            Some(&drink)
        );
        let (_, context, proposal) = &host.auxiliary_actions[0];
        assert!(context.to_string().len() < 64 * 1024 && proposal.to_string().len() < 64 * 1024);
        assert_eq!(context["cooler"]["components_omitted"], true);
        assert_eq!(proposal["components_omitted"], true);
        host.auxiliary_response = Some(None);
        assert!(selected_drink(&mut host, &pending, 4, &drink).is_none());
    }

    #[test]
    fn a_pending_drink_revalidates_its_owner_and_generation_before_touching_the_slot() {
        use mod_api::prelude::PlayersHost;

        let mut host = fixture();
        host.join(1, 17);
        let owner = host.player(1).unwrap();
        let id = BackpackId {
            owner: owner.uuid(),
            number: 2,
        };
        let pending = PendingDrink {
            player: owner,
            id,
            generation: None,
            cooler: COOLER.stack(&host, 1).unwrap(),
        };
        host.frozen_player_handovers.insert(owner.uuid(), 8);
        assert!(drink(&mut host, &pending).is_err());
        host.frozen_player_handovers.remove(&owner.uuid());
        host.transfer_profiles.insert(
            (owner.uuid(), Identifier::parse("slimefun:profile").unwrap()),
            (9, Vec::new()),
        );
        assert_eq!(drink(&mut host, &pending), Ok(false));

        host.join(2, 18);
        let borrowed = PendingDrink {
            player: host.player(2).unwrap(),
            generation: Some(9),
            ..pending
        };
        assert!(drink(&mut host, &borrowed).is_err());
    }
}
