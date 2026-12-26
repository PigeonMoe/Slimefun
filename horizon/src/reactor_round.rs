// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// EnergyNet removes a failed provider from its own generators. BlockStorage
/// removes the menu later. Keep one installation per position until all of
/// this level's regulators have committed, even when several share a core.
#[derive(Default)]
pub(crate) struct ReactorRound {
    // Every regulator in a level tick shares the same verified identity.
    // world_uuid consults the filesystem, so resolve it once per round.
    origin: std::cell::OnceCell<Option<(LevelRef, u128, i64)>>,
    entries: BTreeMap<Position, Entry>,
    melt_order: Vec<Position>,
}

struct Entry {
    spec: &'static Reactor,
    generation: i64,
    next: Pass,
    melt: Option<Poll>,
}

/// The world transaction owns the real tank, inventory and port writes.
/// This value only becomes visible to the next regulator after commit.
pub(crate) struct Step {
    pos: Position,
    spec: &'static Reactor,
    generation: i64,
    pass: Pass,
    pub(crate) outcome: Poll,
}

#[derive(Clone, Copy)]
pub(super) enum Pass {
    First,
    Peer { water: Option<u32> },
    // On Paper willExplode ends the operation. Another regulator can ignite
    // spare fuel, but a failed replacement still needs the old operation for retries.
    AfterMelt(Option<Operation>),
}

impl Pass {
    pub(super) fn operation(
        self,
        data: &Compound,
        spec: &Reactor,
    ) -> Result<Option<Operation>, ()> {
        match self {
            Self::AfterMelt(restart) => Ok(restart),
            _ => Operation::load(data, spec),
        }
    }

    pub(super) fn store(&mut self, data: &mut Compound, operation: Operation) {
        if let Self::AfterMelt(restart) = self {
            *restart = Some(operation);
        } else {
            operation.store(data);
            *self = Self::Peer {
                water: (operation.pending_water || operation.missing_water)
                    .then_some(operation.progress),
            };
        }
    }

    pub(super) fn restocked(&mut self) {
        if !matches!(self, Self::AfterMelt(_)) {
            *self = Self::Peer { water: None };
        }
    }

    pub(super) fn end(&mut self, data: &mut Compound, operation: Operation) {
        if let Self::AfterMelt(restart) = self {
            *restart = None;
        } else {
            data.remove(&OPERATION.into());
            // Paper ends the fuel before its queued water check runs. A
            // subsequent regulator may already be lighting another fuel.
            if operation.pending_water {
                data.insert(FINAL_WATER.into(), Tag::Int(operation.progress as i32));
            } else if operation.missing_water {
                data.insert(FINAL_WATER.into(), Tag::Byte(1));
            }
            *self = Self::Peer { water: None };
        }
    }

    pub(super) fn shares_sample(self, operation: Operation, now: i64) -> bool {
        operation.last_cold_round == Some(now) && self.sampled(operation)
    }

    pub(super) fn sampled(self, operation: Operation) -> bool {
        match self {
            Self::First => false,
            Self::Peer { water } => water == Some(operation.progress),
            Self::AfterMelt(_) => true,
        }
    }
}

impl ReactorRound {
    pub(crate) fn poll(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        level: LevelRef,
        pos: Position,
        spec: &'static Reactor,
        charge: u32,
        loaded: bool,
    ) -> Result<Option<Step>, ()> {
        let id = spec.item.id();
        let Some((generation, focus)) =
            crate::network_runtime::reactor_authority(host, level, pos, id)
        else {
            return Ok(None);
        };
        let Some((owner, world, now)) = *self
            .origin
            .get_or_init(|| Some((level, level.world_uuid(host)?, level.game_time(host)?)))
        else {
            return Ok(None);
        };
        if owner != level {
            return Ok(None);
        }
        let mut pass = match self.entries.get(&pos) {
            Some(entry) if entry.generation == generation && entry.spec.item == spec.item => {
                entry.next
            }
            Some(_) => return Ok(None),
            None if owns_pending_melt(host, level, pos, world, id, generation) => return Ok(None),
            None => Pass::First,
        };
        let outcome = if loaded {
            let deferred = Deferred::new(world, generation, spec, now);
            poll_live(
                host, tx, level, pos, spec, charge, focus, deferred, &mut pass,
            )?
        } else {
            let Some(result) = poll_cold(host, level, pos, spec, charge, world, now, &mut pass)?
            else {
                return Ok(None);
            };
            result
        };
        if outcome.hold_charge {
            return Ok(None);
        }
        Ok(Some(Step {
            pos,
            spec,
            generation,
            pass,
            outcome,
        }))
    }

    pub(crate) fn commit(
        &mut self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        rolls: &Rolls,
        step: Step,
    ) {
        let Step {
            pos,
            spec,
            generation,
            pass,
            mut outcome,
        } = step;
        let entry = self.entries.entry(pos).or_insert(Entry {
            spec,
            generation,
            next: Pass::First,
            melt: None,
        });
        if let Some(melt) = entry.melt.as_mut() {
            // A newly lit fuel can still pulse, but it cannot schedule a
            // second replacement or water check for this dying installation.
            if outcome.deferred.is_some_and(|effect| effect.wither)
                && let Some(effect) = &mut melt.deferred
            {
                effect.extra_withers += 1;
            }
            entry.next = pass;
        } else if outcome.melt {
            // The completed output is committed now, independently of the
            // later block replacement. A new core may take this position.
            if let Some(finished) = outcome.finished.take() {
                finished.publish(host, level, pos, spec.item.id());
            }
            self.melt_order.push(pos);
            entry.melt = Some(outcome);
            entry.next = Pass::AfterMelt(None);
        } else {
            entry.next = pass;
            apply_effects(host, level, pos, spec, rolls, outcome);
        }
    }

    pub(crate) fn finish(mut self, host: &mut dyn ServerHost, level: LevelRef, rolls: &Rolls) {
        for pos in self.melt_order {
            if let Some(entry) = self.entries.remove(&pos)
                && let Some(outcome) = entry.melt
                && crate::network_runtime::reactor_authority(host, level, pos, entry.spec.item.id())
                    .is_some_and(|(generation, _)| generation == entry.generation)
            {
                apply_effects(host, level, pos, entry.spec, rolls, outcome);
            }
        }
    }
}
