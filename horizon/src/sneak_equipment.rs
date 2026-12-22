// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    HostTransaction, ItemPlace, ItemStack, LevelRef, LivingRef, PlayerRef, ScheduledTaskEvent,
    ServerHost, SoundSource, TaskId,
};

use crate::{factory::charging_bench, guide::Guide, items::Kind, random::Rolls, recipes::Research};

pub(crate) trait Drive: Copy {
    const PERIOD: u32;

    fn equipped(host: &mut dyn ServerHost, player: PlayerRef) -> Option<Self>;
    fn requirement(self) -> (Kind, &'static Research);
    fn pulse(self, host: &mut dyn ServerHost, player: PlayerRef, rolls: &Rolls) -> bool;
}

#[derive(Clone, Copy)]
struct Active<D> {
    player: PlayerRef,
    drive: D,
    task: Option<TaskId>,
}

pub(crate) struct Task<D> {
    // A seen crouch remains here after its charge is exhausted, until the next release.
    crouched: Mutex<BTreeMap<u128, Option<Active<D>>>>,
}

impl<D> Default for Task<D> {
    fn default() -> Self {
        Self {
            crouched: Mutex::new(BTreeMap::new()),
        }
    }
}

impl<D: Drive> Task<D> {
    pub(crate) fn toggle(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        sneaking: bool,
        guide: &Guide,
    ) {
        let uuid = player.uuid();
        if !sneaking {
            self.forget(host, uuid);
            return;
        }
        let stale = match self.crouched.lock().unwrap().get(&uuid) {
            Some(Some(active)) if active.player != player => true,
            Some(_) => return,
            None => false,
        };
        if stale {
            self.forget(host, uuid);
        }
        let active = D::equipped(host, player).and_then(|drive| {
            if guide.refuses_activation(host, player, drive.requirement().0.id()) {
                return None;
            }
            let task = host.schedule_task(0, 0).ok()?;
            Some(Active {
                player,
                drive,
                task: Some(task),
            })
        });
        self.crouched.lock().unwrap().insert(uuid, active);
    }

    pub(crate) fn tick(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        rolls: &Rolls,
        guide: &Guide,
    ) {
        let Some(sneaking) = player.is_secondary_use_active(host) else {
            return;
        };
        // A dead player's final ticks can still report the old sneak input.
        // Do not re-arm the task after the death hook has cancelled it.
        if sneaking
            && LivingRef::new(player.entity())
                .health(host)
                .is_none_or(|health| health <= 0.0)
        {
            self.forget(host, player.uuid());
            return;
        }
        // Integrated players do not send the guest-only PlayerToggleSneak packet.
        self.toggle(host, player, sneaking, guide);
        if !sneaking {
            return;
        }
        let uuid = player.uuid();
        let active = self
            .crouched
            .lock()
            .unwrap()
            .get(&uuid)
            .copied()
            .flatten()
            .filter(|active| active.task.is_none() && active.player == player);
        let Some(active) = active else {
            return;
        };
        let (kind, research) = active.drive.requirement();
        let next = if guide
            .item_permissions
            .allows_passive(host, player, kind.id(), research)
            && active.drive.pulse(host, player, rolls)
        {
            host.schedule_task(D::PERIOD, 0).ok().map(|task| Active {
                task: Some(task),
                ..active
            })
        } else {
            None
        };
        let mut riders = self.crouched.lock().unwrap();
        if let Some(slot) = riders.get_mut(&uuid)
            && slot.is_some_and(|slot| slot.task.is_none() && slot.player == player)
        {
            *slot = next;
        }
    }

    pub(crate) fn due(&self, event: &ScheduledTaskEvent<'_>) {
        if event.owner != "slimefun" {
            return;
        }
        // The next player tick runs in that player's actual level; a scheduled
        // task itself may run while their dimension is parked.
        if let Some(active) = self
            .crouched
            .lock()
            .unwrap()
            .values_mut()
            .flatten()
            .find(|active| active.task == Some(event.id))
        {
            active.task = None;
        }
    }

    pub(crate) fn forget(&self, host: &mut dyn ServerHost, uuid: u128) {
        let active = self.crouched.lock().unwrap().remove(&uuid).flatten();
        if let Some(task) = active.and_then(|active| active.task) {
            let _ = host.cancel_task(task);
        }
    }

    pub(crate) fn clear(&self) {
        self.crouched.lock().unwrap().clear();
    }
}

pub(crate) fn charged_thrust(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    (slot, stack, cost): (ItemPlace, &ItemStack, f32),
    motion: impl FnOnce(&mut dyn ServerHost, LevelRef) -> Option<[f64; 3]>,
    sound: &str,
) -> bool {
    let entity = player.entity();
    let Some(replacement) = charging_bench::discharge(host, stack, cost) else {
        return false;
    };
    let (Some(level), Some(pos)) = (entity.level(host), entity.position(host)) else {
        return false;
    };
    let Some(motion) = motion(host, level) else {
        return false;
    };
    let paid = host.transaction(|host, tx| {
        // Rechargeable.removeItemCharge edits the worn item's metadata. An
        // exchange here would unequip and re-equip armor on every pulse.
        let mut matched = false;
        if !slot.edit(host, tx, |live| {
            if live == stack {
                live.copy_component_from(&replacement, "minecraft:custom_data");
                live.copy_component_from(&replacement, "minecraft:lore");
                matched = true;
            }
        }) || !matched
            || !player.set_velocity(host, motion)
        {
            return Err(());
        }
        Ok(())
    });
    if paid.is_err() {
        return false;
    }
    let _ = level.play_sound(host, sound, pos, SoundSource::Players, 0.25, 1.0);
    if let Some(block) = entity.block_position(host) {
        let _ = level.level_event(host, 2000, block, 1);
    }
    let _ = entity.reset_fall_distance(host);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jet_boots::{DURALUMIN_JETBOOTS, JetBoots, SOLDER_JETBOOTS},
        jetpack::{DURALUMIN_JETPACK, Flight, PARACHUTE, SOLDER_JETPACK},
    };
    use mod_api::{
        __private::game::{BackendMutRefOf, BackendRefOf},
        Backend, BackendMut, BackendMutRef, BackendRef, EntityRef, Host, Identifier, ItemResource,
        StackWriteError, Tag, Transaction, TransactionSeal,
        prelude::{
            EntitiesBackend, EntitiesBackendMut, ItemsBackendMut, ItemsHost, KeysBackend,
            LevelsBackendMut, ModStateServerHost, PlayersBackendMut, PlayersHost,
        },
        testing::{FakeHost, FakeJournal},
    };

    // A worn stack can be edited, but not taken off and put back. In particular
    // the edit must still roll back when the velocity request is refused.
    struct Pilot {
        game: FakeHost,
        worn: ItemStack,
        journal: FakeJournal<ItemStack>,
        edits: usize,
        allow_motion: bool,
        resets: usize,
    }
    impl Host for Pilot {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for Pilot {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl Backend for Pilot {}
    impl BackendMut for Pilot {}
    mod_api::impl_host_areas!(Pilot, except(items));
    mod_api::impl_server_host_areas!(Pilot, except(mod_state));
    mod_api::impl_backend_areas!(Pilot, except(entities, keys));
    mod_api::impl_backend_mut_areas!(Pilot, except(entities, items, levels, players));
    impl ItemsHost for Pilot {
        fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
            self.game.item_key(id)
        }
    }
    impl KeysBackend for Pilot {
        fn item_key_id(&self, key: mod_api::ItemKey) -> String {
            self.game.item_key_id(key)
        }
    }
    impl EntitiesBackend for Pilot {
        fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
            Some(self.game.level.level())
        }
        fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
            Some([0.0; 3])
        }
        fn entity_view_vector(&self, _: EntityRef) -> Option<[f64; 3]> {
            Some([1.0, 0.0, 0.0])
        }
        fn entity_block_position(&self, _: EntityRef) -> Option<[i32; 3]> {
            None
        }
    }
    impl EntitiesBackendMut for Pilot {
        fn entity_set_velocity(&mut self, _: EntityRef, _: [f64; 3]) -> bool {
            false // Players receive their own motion packet via PlayerRef.
        }
        fn entity_reset_fall_distance(&mut self, _: EntityRef) -> bool {
            self.resets += 1;
            true
        }
    }
    impl PlayersBackendMut for Pilot {
        fn player_set_velocity(&mut self, player: PlayerRef, _: [f64; 3]) -> bool {
            assert_eq!(player.uuid(), 11);
            self.allow_motion
        }
    }
    impl LevelsBackendMut for Pilot {
        fn level_play_sound(
            &mut self,
            _: LevelRef,
            _: &str,
            _: [f64; 3],
            _: SoundSource,
            _: f32,
            _: f32,
        ) -> bool {
            true
        }
    }
    impl ItemsBackendMut for Pilot {
        fn game_stack(&mut self, _: &ItemPlace) -> Option<ItemStack> {
            Some(self.worn.clone())
        }
        fn game_extract(
            &mut self,
            _: &ItemPlace,
            _: &ItemResource,
            _: u32,
            _: &Transaction,
        ) -> Result<u32, StackWriteError> {
            Ok(0)
        }
        fn game_edit(
            &mut self,
            _: &ItemPlace,
            item: &ItemResource,
            _: &Transaction,
        ) -> Result<bool, StackWriteError> {
            self.edits += 1;
            self.worn = item.to_stack(self.worn.count()).unwrap();
            Ok(true)
        }
    }
    impl ModStateServerHost for Pilot {
        fn transaction_open(&mut self) -> TransactionSeal {
            self.journal.open(self.worn.clone())
        }
        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            if let Some(worn) = self.journal.close(seal, commit) {
                self.worn = worn;
            }
        }
    }

    #[test]
    fn jet_pulses_edit_worn_charge_in_place_and_roll_it_back_when_motion_fails() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut game = FakeHost::new();
        game.registries
            .resolve_items(
                [DURALUMIN_JETPACK, DURALUMIN_JETBOOTS]
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        game.join(11, 1);
        let player = game.player(11).unwrap();
        let rolls = Rolls::default();
        rolls
            .next_from(2, || Some(mod_api::LegacyRandom::new(13)))
            .unwrap();
        for (kind, cost) in [(DURALUMIN_JETPACK, 0.08), (DURALUMIN_JETBOOTS, 0.075)] {
            let mut worn =
                charging_bench::recharge(&game, &kind.stack(&game, 1).unwrap(), 0.08).unwrap();
            worn.set_damage(17);
            let mut saved = worn.to_saved_nbt(&game).unwrap();
            saved.insert("horizon:provenance".into(), Tag::LongArray(vec![712]));
            let worn = ItemStack::from_saved_nbt(&game, &saved).unwrap();
            let expected = charging_bench::discharge(&game, &worn, cost).unwrap();
            let mut host = Pilot {
                game,
                worn: worn.clone(),
                journal: FakeJournal::default(),
                edits: 0,
                allow_motion: false,
                resets: 0,
            };
            let pulse = |host: &mut Pilot| {
                if kind == DURALUMIN_JETPACK {
                    Flight::equipped(host, player)
                        .unwrap()
                        .pulse(host, player, &rolls)
                } else {
                    JetBoots::equipped(host, player)
                        .unwrap()
                        .pulse(host, player, &rolls)
                }
            };
            assert!(!pulse(&mut host));
            assert_eq!(host.edits, 1);
            assert_eq!(host.resets, 0);
            assert_eq!(host.worn.to_saved_nbt(&host.game), Some(saved));
            host.allow_motion = true;
            assert!(pulse(&mut host));
            assert_eq!(
                host.worn.to_saved_nbt(&host.game),
                expected.to_saved_nbt(&host.game)
            );
            assert_eq!(host.worn.damage(), 17);
            assert!(!pulse(&mut host));
            assert_eq!(host.edits, 2);
            assert_eq!(host.resets, 1);
            game = host.game;
        }
    }

    #[test]
    fn parachute_sends_player_motion_before_resetting_the_fall() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut game = FakeHost::new();
        game.registries
            .resolve_items([Identifier::parse(PARACHUTE.material()).unwrap()])
            .unwrap();
        game.join(11, 1);
        let player = game.player(11).unwrap();
        let mut host = Pilot {
            worn: PARACHUTE.stack(&game, 1).unwrap(),
            game,
            journal: FakeJournal::default(),
            edits: 0,
            allow_motion: false,
            resets: 0,
        };
        let flight = Flight::equipped(&mut host, player).unwrap();
        assert!(!flight.pulse(&mut host, player, &Rolls::default()));
        assert_eq!(host.resets, 0);
        host.allow_motion = true;
        assert!(flight.pulse(&mut host, player, &Rolls::default()));
        assert_eq!(host.resets, 1);
        assert_eq!(host.edits, 0);
    }

    #[test]
    fn an_old_players_pending_thrust_cannot_block_or_activate_the_new_handle() {
        use crate::item_permissions::tests::World;
        use mod_api::{__private::game::player_ref, WorldEpoch};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        let mut host = World::carrying(
            &guide.item_permissions,
            &[(102, DURALUMIN_JETPACK)],
            vec!["jetpacks"],
        );
        let current = host.player(11).unwrap();
        let old = player_ref(EntityRef::new(WorldEpoch::new(1), 9), 11);
        let task = Task::<Flight>::default();
        let drive = Flight::equipped(&mut host, current).unwrap();
        task.crouched.lock().unwrap().insert(
            11,
            Some(Active {
                player: old,
                drive,
                task: Some(TaskId(77)),
            }),
        );
        task.tick(&mut host, current, &Rolls::default(), &guide);
        task.due(&ScheduledTaskEvent {
            owner: "slimefun",
            id: TaskId(77),
            token: 0,
        });
        let active = task.crouched.lock().unwrap()[&11].unwrap();
        assert_eq!(active.player, current);
        assert_eq!(active.task, Some(TaskId(1)));
    }

    #[test]
    fn swapping_models_mid_crouch_cannot_reuse_thrust_or_drain_the_new_item() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:leather_chestplate", "minecraft:leather_boots"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let original = DURALUMIN_JETPACK.stack(&host, 1).unwrap();
        let boots = DURALUMIN_JETBOOTS.stack(&host, 1).unwrap();
        host.join(11, 1)
            .slots
            .extend([(102, original), (100, boots)]);
        let player = host.player(11).unwrap();
        let flight = Flight::equipped(&mut host, player).unwrap();
        let jets = JetBoots::equipped(&mut host, player).unwrap();
        assert_eq!(flight.requirement().0, DURALUMIN_JETPACK);
        assert_eq!(jets.requirement().0, DURALUMIN_JETBOOTS);
        let charged = |kind: Kind| {
            charging_bench::fully_charge(&host, &kind.stack(&host, 1).unwrap()).unwrap()
        };
        let pack = charged(SOLDER_JETPACK);
        let boots = charged(SOLDER_JETBOOTS);
        host.players
            .get_mut(11)
            .unwrap()
            .slots
            .extend([(102, pack.clone()), (100, boots.clone())]);
        let rolls = Rolls::default();
        assert!(!flight.pulse(&mut host, player, &rolls));
        assert!(!jets.pulse(&mut host, player, &rolls));
        assert_eq!(host.players.get(11).unwrap().slots[&102], pack);
        assert_eq!(host.players.get(11).unwrap().slots[&100], boots);
        let parachute = PARACHUTE.stack(&host, 1).unwrap();
        host.players
            .get_mut(11)
            .unwrap()
            .slots
            .insert(102, parachute);
        let descent = Flight::equipped(&mut host, player).unwrap();
        assert_eq!(descent.requirement().0, PARACHUTE);
        host.players.get_mut(11).unwrap().slots.remove(&102);
        assert!(!descent.pulse(&mut host, player, &rolls));
    }
}
