// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    ActiveEffect, Flow, Host, ItemStack, LivingEntityUseItemFinishEvent,
    LivingEntityUseItemStartEvent, ServerHost, Text,
};

use crate::items::{
    CHRISTMAS_APPLE_CIDER, CHRISTMAS_CHOCOLATE_MILK, CHRISTMAS_EGG_NOG, CHRISTMAS_HOT_CHOCOLATE,
    CHRISTMAS_MILK, Kind,
};
use crate::recipes::{JUICING, output_research};
use crate::research;

const CHRISTMAS_DRINKS: &[Kind] = &[
    CHRISTMAS_MILK,
    CHRISTMAS_CHOCOLATE_MILK,
    CHRISTMAS_EGG_NOG,
    CHRISTMAS_APPLE_CIDER,
    CHRISTMAS_HOT_CHOCOLATE,
];

pub(crate) fn start(host: &mut dyn ServerHost, event: &LivingEntityUseItemStartEvent<'_>) -> Flow {
    if event.entity.is_some() {
        return Flow::Continue;
    }
    let Some(juice) = identify(host, event.stack) else {
        return Flow::Continue;
    };
    let Some(player) = host.players().acting_player() else {
        return Flow::Continue;
    };
    let Some(required) = output_research(juice) else {
        return Flow::Continue;
    };
    if !research::can_use(host, player, required) {
        let message = format!("Unlock this research with /sf research {}.", required.id);
        let _ = player.tell(host, Text::literal(message));
        return Flow::Cancel;
    }
    Flow::Continue
}

pub(crate) fn finish(host: &mut dyn ServerHost, event: &mut LivingEntityUseItemFinishEvent<'_>) {
    if event.entity.is_some() {
        return;
    }
    let Some(juice) = identify(host, event.stack) else {
        return;
    };
    let Some(player) = host.players().acting_player() else {
        return;
    };
    let Some(profile) = juice.juice() else {
        return;
    };
    // Paper explicitly applies the stored effect in addition to vanilla handling.
    if let Some(living) = host.living(player.entity())
        && let Some(effect) = host.effect_key(profile.effect)
    {
        let active = ActiveEffect::new(effect, profile.duration, 0, true, true, true);
        let _ = living.add_effect(host, &active);
    }
    // Existing Paper juices can still carry the original prototype remainder.
    if event.stack.count() == 1
        && event
            .result
            .as_ref()
            .is_some_and(|stack| Kind::Vanilla("minecraft:glass_bottle").matches(host, stack))
    {
        *event.result = None;
    }
}

pub(crate) fn identify(host: &dyn Host, stack: &ItemStack) -> Option<Kind> {
    let id = crate::items::item_id(stack)?;
    JUICING
        .iter()
        .map(|recipe| recipe.output.kind)
        .chain(CHRISTMAS_DRINKS.iter().copied())
        .find(|kind| kind.id() == id && kind.matches(host, stack))
}

#[cfg(test)]
mod tests {
    use mod_api::{Compound, Identifier, Tag, testing::FakeHost};

    use super::*;

    #[test]
    fn drink_research_tracks_the_current_profile_in_the_guide_and_on_use() {
        use crate::guide::{Guide, available_researches};
        use crate::hand_machine::craft_tests::CraftHost;
        use crate::items::{
            APPLE_JUICE, CARROT_JUICE, GLOW_BERRY_JUICE, GOLDEN_APPLE_JUICE, MELON_JUICE,
            PUMPKIN_JUICE, SWEET_BERRY_JUICE,
        };
        use crate::ticker_policy::Tickers;
        use mod_api::prelude::PlayersHost;

        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = CraftHost::new("minecraft:oak_log", None);
        host.game.players.acting = Some(1);
        let player = host.player(1).unwrap();
        let guide = Guide::default();

        // ResearchSetup registers each topic once, even when several recipes share it.
        for id in ["juicer", "golden_apple_juice"] {
            assert_eq!(
                available_researches(Tickers::current(), None)
                    .filter(|topic| topic.id == id)
                    .count(),
                1,
                "{id}"
            );
        }
        for (drink, topic) in [
            (APPLE_JUICE, Some("juicer")),
            (CARROT_JUICE, Some("juicer")),
            (MELON_JUICE, Some("juicer")),
            (PUMPKIN_JUICE, Some("juicer")),
            (SWEET_BERRY_JUICE, Some("juicer")),
            (GLOW_BERRY_JUICE, Some("juicer")),
            (GOLDEN_APPLE_JUICE, Some("golden_apple_juice")),
            (CHRISTMAS_MILK, None),
            (CHRISTMAS_CHOCOLATE_MILK, None),
            (CHRISTMAS_EGG_NOG, None),
            (CHRISTMAS_APPLE_CIDER, None),
            (CHRISTMAS_HOT_CHOCOLATE, None),
        ] {
            let stack = drink.stack(&host, 1).unwrap();
            for earned in [None, Some("juicer"), Some("golden_apple_juice"), None] {
                let data = &mut host.game.players.get_mut(1).unwrap().persistent_data;
                data.clear();
                if let Some(id) = earned {
                    let key = format!("slimefun:{id}");
                    data.insert(
                        "PlayerPersisted".into(),
                        Tag::compound([(key.as_str(), Tag::Byte(1))]),
                    );
                }
                let denied = topic.is_some() && topic != earned;
                assert_eq!(
                    guide.refuses_stack_use(&mut host, player, &stack),
                    denied,
                    "{} with {earned:?}",
                    drink.id()
                );
                assert_eq!(
                    start(
                        &mut host,
                        &LivingEntityUseItemStartEvent {
                            stack: &stack,
                            entity: None,
                            hand: mod_api::Hand::Off,
                            duration: 32,
                            cancelled: false,
                        }
                    ),
                    if denied { Flow::Cancel } else { Flow::Continue },
                    "{} with {earned:?}",
                    drink.id()
                );
            }
        }
    }

    #[test]
    fn stored_drinks_use_horizons_canonical_menu_effect_fields() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:potion").unwrap()])
            .unwrap();
        for drink in JUICING
            .iter()
            .map(|recipe| recipe.output.kind)
            .chain(CHRISTMAS_DRINKS.iter().copied())
        {
            let profile = drink.juice().unwrap();
            let stack = drink.stack(&host, 1).unwrap();
            let saved = stack.to_nbt(&host).unwrap();
            let potion = saved
                .get(&"components".into())
                .unwrap()
                .get("minecraft:potion_contents")
                .unwrap();
            // Horizon's canon_mob_effect omits default particles and amplifier,
            // but always emits show_icon, including for smeltery hot chocolate.
            let effect = Tag::compound([
                ("id", Tag::String(profile.effect.into())),
                ("duration", Tag::Int(profile.duration)),
                ("ambient", Tag::Byte(1)),
                ("show_icon", Tag::Byte(1)),
            ]);
            assert_eq!(
                potion.get("custom_effects"),
                Some(&Tag::List(vec![effect])),
                "{}",
                drink.id()
            );
        }
    }

    #[test]
    fn christmas_drinks_keep_paper_effects_and_split_the_crafted_batches() {
        use mod_api::HostTransaction;

        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:potion").unwrap()])
            .unwrap();
        host.registries
            .item_component("minecraft:potion", "minecraft:max_stack_size", Tag::Int(1));
        let level = host.level.level();
        host.players.join(1, 2, level);
        host.players.acting = Some(1);
        for (drink, color, effect_ticks, hunger) in [
            (CHRISTMAS_MILK, 0xffffff, 4, "2.5"),
            (CHRISTMAS_CHOCOLATE_MILK, 0x800000, 11, "6.0"),
            (CHRISTMAS_EGG_NOG, 0x808080, 6, "3.5"),
            (CHRISTMAS_APPLE_CIDER, 0xff0000, 13, "7.0"),
            (CHRISTMAS_HOT_CHOCOLATE, 0x800000, 13, "7.0"),
        ] {
            let stack = drink.stack(&host, 1).unwrap();
            assert_eq!(identify(&host, &stack), Some(drink));
            let patch = stack.components().unwrap().as_nbt();
            let potion = patch.get(&"minecraft:potion_contents".into()).unwrap();
            assert_eq!(potion.get("custom_color"), Some(&Tag::Int(color)));
            let Some(Tag::List(effects)) = potion.get("custom_effects") else {
                panic!("the Paper drink has no saturation effect");
            };
            assert_eq!(effects[0].get("duration"), Some(&Tag::Int(effect_ticks)));
            let Some(Tag::List(lines)) = patch.get(&"minecraft:lore".into()) else {
                panic!("the Paper drink has no hunger lore");
            };
            assert!(
                crate::network_runtime::paper_text(&lines[1])
                    .unwrap()
                    .contains(hunger)
            );
            assert!(patch.contains_key(&"!minecraft:use_remainder".into()));
            assert!(matches!(
                start(
                    &mut host,
                    &LivingEntityUseItemStartEvent {
                        stack: &stack,
                        entity: None,
                        hand: mod_api::Hand::Main,
                        duration: 32,
                        cancelled: false,
                    }
                ),
                Flow::Continue
            ));
        }

        for (x, kind, count, inputs) in [
            (
                1,
                CHRISTMAS_MILK,
                4,
                ["minecraft:milk_bucket", "minecraft:glass_bottle"],
            ),
            (
                2,
                CHRISTMAS_CHOCOLATE_MILK,
                2,
                ["CHRISTMAS_MILK", "minecraft:cocoa_beans"],
            ),
            (3, CHRISTMAS_EGG_NOG, 2, ["CHRISTMAS_MILK", "minecraft:egg"]),
            (
                4,
                CHRISTMAS_APPLE_CIDER,
                2,
                ["APPLE_JUICE", "minecraft:sugar"],
            ),
        ] {
            let recipe = crate::recipes::crafting()
                .find(|recipe| recipe.output.kind == kind)
                .unwrap();
            assert_eq!(recipe.output.count, count);
            assert_eq!(
                recipe.inputs[..2]
                    .iter()
                    .map(|kind| kind.unwrap().id())
                    .collect::<Vec<_>>(),
                inputs
            );
            assert!(recipe.inputs[2..].iter().all(Option::is_none));
            assert!(recipe.research.id.is_empty());

            let pos = [x, 64, 1];
            host.level.block_entity(pos).with_items(9);
            let batch = kind.stack(&host, count).unwrap();
            host.transaction(|host, tx| {
                assert_eq!(
                    crate::machine::deposit_into(host, tx, level, pos, 0..9, &batch, count),
                    0
                );
                Ok::<_, ()>(())
            })
            .unwrap();
            let one = kind.stack(&host, 1).unwrap();
            let slots = &host.level.block_entity(pos).items.as_ref().unwrap().slots;
            assert_eq!(slots.iter().flatten().count() as u32, count);
            assert!(slots.iter().flatten().all(|stack| stack == &one));
        }
    }

    #[test]
    fn archived_eggnog_and_cider_keep_their_ids_and_need_no_research() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:potion").unwrap()])
            .unwrap();
        let level = host.level.level();
        host.players.join(1, 2, level);
        host.players.acting = Some(1);
        for (id, drink, hand) in [
            ("CHRISTMAS_EGG_NOG", CHRISTMAS_EGG_NOG, mod_api::Hand::Main),
            (
                "CHRISTMAS_APPLE_CIDER",
                CHRISTMAS_APPLE_CIDER,
                mod_api::Hand::Off,
            ),
        ] {
            let mut legacy = drink.stack(&host, 1).unwrap();
            legacy
                .set_components(Compound::from([(
                    "minecraft:custom_data".into(),
                    Tag::compound([(
                        "PublicBukkitValues",
                        Tag::compound([(crate::items::ID_KEY, Tag::String(id.into()))]),
                    )]),
                )]))
                .unwrap();
            assert_eq!(identify(&host, &legacy), Some(drink));
            assert_eq!(
                start(
                    &mut host,
                    &LivingEntityUseItemStartEvent {
                        stack: &legacy,
                        entity: None,
                        hand,
                        duration: 32,
                        cancelled: false,
                    }
                ),
                Flow::Continue
            );
        }
    }

    #[test]
    fn juicer_produces_seven_drinkable_paper_potions_without_remainders() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:potion").unwrap()])
            .unwrap();
        assert_eq!(JUICING.len(), 7);
        for (recipe, (input, effect, duration)) in JUICING.iter().zip([
            ("minecraft:apple", "minecraft:saturation", 5),
            ("minecraft:carrot", "minecraft:saturation", 5),
            ("minecraft:melon_slice", "minecraft:saturation", 5),
            ("minecraft:pumpkin", "minecraft:saturation", 5),
            ("minecraft:sweet_berries", "minecraft:saturation", 5),
            ("minecraft:golden_apple", "minecraft:absorption", 400),
            ("minecraft:glow_berries", "minecraft:saturation", 5),
        ]) {
            assert_eq!(recipe.input.kind.id(), input);
            assert_eq!(recipe.input.count, 1);
            assert_eq!(recipe.output.count, 1);
            let stack = recipe.output.kind.stack(&host, 1).unwrap();
            assert_eq!(identify(&host, &stack), Some(recipe.output.kind));
            let components = stack.components().unwrap().as_nbt();
            assert_eq!(
                components.get(&"!minecraft:use_remainder".into()),
                Some(&Tag::Compound(Compound::new()))
            );
            let potion = components.get(&"minecraft:potion_contents".into()).unwrap();
            let Some(Tag::List(effects)) = potion.get("custom_effects") else {
                panic!("juice should preserve its Paper potion effect");
            };
            assert_eq!(effects.len(), 1);
            assert_eq!(effects[0].get("id"), Some(&Tag::String(effect.into())));
            assert_eq!(effects[0].get("duration"), Some(&Tag::Int(duration)));
        }
    }
}
