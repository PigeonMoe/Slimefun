// SPDX-License-Identifier: GPL-3.0-only

use super::{Slimefun, click_fixture::POS, click_world};
use crate::{
    ore_tools::{PICKAXE_OF_THE_SEEKER, paper_tool_wear},
    random::Rolls,
    tape_measure::TAPE_MEASURE,
};
use mod_api::{Compound, Flow, GameMode, Hand, InteractionResult, Tag, TriState, prelude::*};

#[test]
fn a_creative_tape_sets_the_anchor_in_its_actual_hand_without_giving_a_copy() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (hand, slot, other) in [(Hand::Main, 4, -106), (Hand::Off, -106, 4)] {
        let plugin = Slimefun::default();
        let mut host = click_world();
        host.mode = Some(GameMode::Creative);
        host.shift_key = Some(true);
        host.blocks = &[(POS, "minecraft:chest")];
        host.game.players.acting = Some(1);
        let tape = TAPE_MEASURE.stack(&host, 3).unwrap();
        let data = host.game.players.get_mut(1).unwrap();
        data.selected_slot = 4;
        data.persistent_data.insert(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:tape_measure", Tag::Byte(1))]),
        );
        data.slots.insert(slot, tape.clone());
        data.slots.insert(other, tape.clone());
        let (result, _) = host.block_click(
            &plugin,
            hand,
            TriState::Default,
            TriState::Default,
            false,
            Some(&tape),
        );
        assert_eq!(result, (Flow::Cancel, InteractionResult::Consume));
        let slots = &host.game.players.get(1).unwrap().slots;
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[&other], tape);
        let live = &slots[&slot];
        assert_eq!(live.count(), 3);
        let data = live
            .components()
            .unwrap()
            .as_nbt()
            .get(&"minecraft:custom_data".into())
            .unwrap();
        let point = data
            .get("PublicBukkitValues")
            .unwrap()
            .get("slimefun:horizon_anchor")
            .unwrap();
        assert_eq!(
            point.get("dimension"),
            Some(&Tag::String("minecraft:overworld".into()))
        );
        for (axis, n) in ["x", "y", "z"].into_iter().zip(POS) {
            assert_eq!(point.get(axis), Some(&Tag::Int(n)));
        }
    }
}

#[test]
fn creative_wear_really_breaks_the_used_tool_and_never_its_twin() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (hand, slot, other) in [(Hand::Main, 6, -106), (Hand::Off, -106, 6)] {
        let mut host = click_world();
        host.mode = Some(GameMode::Creative);
        host.game.registries.item_component(
            "minecraft:diamond_pickaxe",
            "minecraft:max_damage",
            Tag::Int(1561),
        );
        let mut tool = PICKAXE_OF_THE_SEEKER.stack(&host, 1).unwrap();
        tool.set_damage(1561);
        let data = host.game.players.get_mut(1).unwrap();
        data.selected_slot = 6;
        data.slots.insert(slot, tool.clone());
        data.slots.insert(other, tool.clone());
        let player = host.player(1).unwrap();
        let level = host.level;
        let rolls = Rolls::default();
        assert!(paper_tool_wear(&mut host, player, level, hand, &tool, &rolls).is_none());
        let slots = &host.game.players.get(1).unwrap().slots;
        assert!(!slots.contains_key(&slot));
        assert_eq!(slots[&other], tool);
        assert_eq!(host.breaks, 1);
        let _ = paper_tool_wear(&mut host, player, level, hand, &tool, &rolls);
        assert_eq!(host.breaks, 1);
    }
}

#[test]
fn wear_includes_inherited_damage_and_honors_explicit_zero_and_removal() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = click_world();
    let material = PICKAXE_OF_THE_SEEKER.material();
    host.game
        .registries
        .item_component(material, "minecraft:max_damage", Tag::Int(1561))
        .item_component(material, "minecraft:damage", Tag::Long(1560));
    let inherited = PICKAXE_OF_THE_SEEKER.stack(&host, 1).unwrap();
    let mut zero = inherited.clone();
    zero.set_damage(0);
    let mut removed = inherited.clone();
    removed.clear_damage();
    let player = host.player(1).unwrap();
    let level = host.level;
    let wear = |host: &mut super::click_fixture::Fixture, stack: &mod_api::ItemStack| {
        paper_tool_wear(host, player, level, Hand::Main, stack, &Rolls::default())
    };
    for (tool, damage) in [(&inherited, 1561), (&zero, 1), (&removed, 1)] {
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .slots
            .insert(0, tool.clone());
        let updated = wear(&mut host, tool).unwrap();
        assert_eq!(updated.damage(), damage);
        assert_eq!(host.game.players.get(1).unwrap().slots[&0], updated);
    }
    let mut protected = inherited.clone();
    protected
        .apply_components(&Compound::from([(
            "minecraft:unbreakable".into(),
            Tag::Compound(Compound::new()),
        )]))
        .unwrap();
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .slots
        .insert(0, protected.clone());
    assert_eq!(wear(&mut host, &protected), Some(protected.clone()));
    assert_eq!(host.game.players.get(1).unwrap().slots[&0], protected);
    assert_eq!(host.breaks, 0);
}
