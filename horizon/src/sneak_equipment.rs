// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    EntityRef, HostTransaction, ItemPlace, ItemResource, ItemStack, LevelRef, LivingRef, PlayerRef,
    ScheduledTaskEvent, ServerHost, SoundSource, TaskId,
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
        if self.crouched.lock().unwrap().contains_key(&uuid) {
            return;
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
        let living = LivingRef::new(player.entity());
        let alive = living.health(host).is_some_and(|health| health > 0.0);
        let (kind, research) = active.drive.requirement();
        let next = if alive
            && guide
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
    entity: EntityRef,
    (slot, stack, cost): (ItemPlace, &ItemStack, f32),
    motion: impl FnOnce(&mut dyn ServerHost, LevelRef) -> Option<[f64; 3]>,
    sound: &str,
) -> bool {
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
        if slot.resource(host).as_ref() != Some(&ItemResource::of(stack))
            || slot.exchange(host, tx, &ItemResource::of(&replacement), 1) != 1
            || !entity.set_velocity(host, motion)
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
    use mod_api::{Identifier, prelude::PlayersHost, testing::FakeHost};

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
