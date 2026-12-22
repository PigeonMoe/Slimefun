// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::{Slimefun, armor_forge};
use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf},
    BackendMutRef, BackendRef, EntityRef, Flow, Hooks, Host, ItemKey, LevelRef, PlayerDataRefusal,
    TransactionSeal,
    prelude::{
        EntitiesHost, ItemsHost, ModStateServerHost, PlayersBackend, PlayersBackendMut,
        PlayersClientBackend, PlayersHost,
    },
    testing::{FakeHost, FakeJournal},
};

struct Wearer {
    game: FakeHost,
    slots: BTreeMap<u32, ItemStack>,
    journal: FakeJournal<BTreeMap<u32, ItemStack>>,
    refuse: Option<u32>,
}

impl Host for Wearer {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for Wearer {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
mod_api::impl_host_areas!(Wearer, except(entities, items));
mod_api::impl_server_host_areas!(Wearer, except(mod_state));
mod_api::impl_backend_areas!(Wearer, except(players));
mod_api::impl_backend_mut_areas!(Wearer, except(players));
impl mod_api::Backend for Wearer {}
impl mod_api::BackendMut for Wearer {}
impl PlayersClientBackend for Wearer {}

impl EntitiesHost for Wearer {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        (dimension == "minecraft:overworld").then(|| self.game.level.level())
    }
}
impl ItemsHost for Wearer {
    fn max_damage(&self, key: ItemKey) -> Option<u32> {
        self.game.max_damage(key)
    }
    fn item_default_component(&self, key: ItemKey, id: &str) -> Option<Tag> {
        self.game.item_default_component(key, id)
    }
}
impl PlayersBackend for Wearer {
    fn player_dimension(&self, _: PlayerRef) -> Option<Identifier> {
        Identifier::parse("minecraft:overworld").ok()
    }
    fn player_inventory_slots(&self, _: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
        Some(self.slots.clone().into_iter().collect())
    }
}
impl PlayersBackendMut for Wearer {
    fn player_set_inventory_slot(
        &mut self,
        _: PlayerRef,
        slot: u32,
        item: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        if self.refuse == Some(slot) {
            return Err(PlayerDataRefusal::Stale);
        }
        if let Some(item) = item {
            self.slots.insert(slot, item);
        } else {
            self.slots.remove(&slot);
        }
        Ok(())
    }
}
impl ModStateServerHost for Wearer {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.journal.open(self.slots.clone())
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        if let Some(before) = self.journal.close(seal, commit) {
            self.slots = before;
        }
    }
}

fn suit() -> Wearer {
    let mut game = FakeHost::new();
    let pieces = [
        armor_forge::RUBBER_BOOTS,
        armor_forge::HAZMAT_LEGGINGS,
        armor_forge::HAZMAT_CHESTPLATE,
        armor_forge::SCUBA_HELMET,
    ];
    game.registries
        .resolve_items(pieces.map(|piece| Identifier::parse(piece.material()).unwrap()))
        .unwrap();
    game.join(1, 1);
    for (piece, max) in pieces.into_iter().zip([65, 75, 80, 55]) {
        game.registries
            .item_component(piece.material(), "minecraft:max_damage", Tag::Int(max))
            .item_component(piece.material(), "minecraft:damage", Tag::Int(max - 1));
    }
    let slots = (36..40)
        .zip(pieces.map(|piece| piece.stack(&game, 1).unwrap()))
        .collect();
    Wearer {
        game,
        slots,
        journal: FakeJournal::default(),
        refuse: None,
    }
}

fn sting(plugin: &Slimefun, host: &mut Wearer) -> Flow {
    let player = host.game.player(1).unwrap();
    let bee = EntityRef::new(host.game.level.level().epoch(), 2);
    plugin.player_bee_sting(
        host,
        &mut mod_api::PlayerBeeStingEvent {
            player,
            bee,
            damage: 2.0,
            cancelled: false,
        },
    )
}

#[test]
fn bee_sting_respects_default_damage_zero_removal_and_the_material_break_boundary() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = suit();
    host.slots.get_mut(&37).unwrap().set_damage(0);
    host.slots.get_mut(&38).unwrap().clear_damage();
    let plugin = Slimefun::default();
    assert_eq!(sting(&plugin, &mut host), Flow::Cancel);
    assert_eq!(host.slots[&36].damage(), 65);
    assert_eq!(host.slots[&37].damage(), 1);
    assert_eq!(host.slots[&38].damage(), 1);
    assert_eq!(host.slots[&39].damage(), 55);
    assert_eq!(sting(&plugin, &mut host), Flow::Cancel);
    assert!(!host.slots.contains_key(&36) && !host.slots.contains_key(&39));
    assert_eq!(host.slots[&37].damage(), 2);
    let after = host.slots.clone();
    assert_eq!(sting(&plugin, &mut host), Flow::Continue);
    assert_eq!(host.slots, after);
}

#[test]
fn bee_sting_refuses_unreadable_damage_or_a_late_slot_failure_without_partial_wear() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = suit();
    let before = host.slots.clone();
    let plugin = Slimefun::default();
    host.refuse = Some(39);
    assert_eq!(sting(&plugin, &mut host), Flow::Continue);
    assert_eq!(host.slots, before);
    host.refuse = None;
    host.game.registries.item_component(
        armor_forge::SCUBA_HELMET.material(),
        "minecraft:damage",
        Tag::Int(-1),
    );
    assert_eq!(sting(&plugin, &mut host), Flow::Continue);
    assert_eq!(host.slots, before);
}

struct Context;
impl mod_api::LoopContext for Context {
    fn side(&self) -> mod_api::LoopSide {
        mod_api::LoopSide::Server
    }
    fn registry(&self, _: &str) -> Option<std::sync::Arc<[String]>> {
        None
    }
    fn setting(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn mods(&self) -> mod_api::LoadedMods {
        unreachable!()
    }
    fn mod_recipe_property_contains(&self, _: &str, _: ItemKey) -> bool {
        false
    }
}

#[test]
fn armor_master_switch_gates_hazmat_stings_and_elytra_impacts_but_not_boots() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = suit();
    let before = host.slots.clone();
    let cap = armor_forge::ELYTRA_CAP.stack(&host.game, 1).unwrap();
    let boots = armor_forge::SLIME_BOOTS.stack(&host.game, 1).unwrap();
    let saved = Compound::from([
        ("slimefun:elytra_cap".into(), Tag::Byte(1)),
        ("slimefun:slime_armor".into(), Tag::Byte(1)),
    ]);
    let actor = (1, GameMode::Survival);
    let plugin = Slimefun::default();
    for enabled in [false, true] {
        let config: toml::Table =
            format!("[options]\nenable-armor-effects = {enabled}\nenable-radiation = false")
                .parse()
                .unwrap();
        plugin.configure_armor(Some(&config));
        let expected = if enabled {
            Flow::Cancel
        } else {
            Flow::Continue
        };
        assert_eq!(sting(&plugin, &mut host), expected);
        assert_eq!(host.slots != before, enabled);
        for action in ["fall_damage", "fly_into_wall"] {
            let mut reaction = (None, false);
            assert_eq!(
                plugin.player_gliding_impact(
                    &Context,
                    &mut mod_api::PlayerGlidingImpactEvent {
                        actor,
                        action,
                        helmet: &cap,
                        persisted: Some(&saved),
                        reaction: &mut reaction,
                        cancelled: false,
                    }
                ),
                expected
            );
            assert_eq!(reaction.1, enabled);
            assert_eq!(reaction.0.is_some(), enabled);
        }
        let mut sound = None;
        assert_eq!(
            plugin.player_footwear_reaction(
                &Context,
                &mut mod_api::PlayerFootwearReactionEvent {
                    actor,
                    action: "fall_damage",
                    boots: &boots,
                    persisted: Some(&saved),
                    sound: &mut sound,
                    cancelled: false,
                }
            ),
            Flow::Cancel
        );
    }
}
