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
    cold: std::cell::RefCell<ColdReads>,
}

// Keep the original regulator and generator order. On exhaustion, let
// the unserved suffix try first next round. A skipped core cannot re-enter
// through another regulator. A permanently foreign first column (also Busy)
// must not keep resetting the cursor to itself.
#[derive(Default)]
struct ColdReads {
    start: Option<Position>,
    checked: bool,
    foreign: Option<Position>,
    skipped: std::collections::BTreeSet<Position>,
    attempted: bool,
    next: Option<Position>,
}

impl ColdReads {
    fn admit(&mut self, host: &dyn Host, level: LevelRef, pos: Position) -> bool {
        if !self.checked
            && let Some(start) = self.start
        {
            self.checked = true;
            // Busy also denotes a column owned by a different region. Only
            // defer earlier cores if a fresh snapshot can actually be read.
            // Never reuse it as a port marker or transfer authorization.
            if !crate::network_runtime::can_read_reactor_port(host, level, start) {
                self.foreign = self.start.take();
            }
        }
        if self.start == Some(pos) {
            self.start = None;
        }
        if self.start.is_some() {
            self.skipped.insert(pos);
            return false;
        }
        !self.skipped.contains(&pos)
    }

    fn observe(&mut self, pos: Position, busy: bool) {
        self.attempted |= !busy;
        if let Some(foreign) = self.foreign {
            if foreign == pos {
                self.foreign = None;
            }
            return;
        }
        if busy && self.attempted && self.next.is_none() {
            self.next = Some(pos);
        }
    }
}

struct Entry {
    spec: &'static Reactor,
    generation: i64,
    next: Pass,
    melting: bool,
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
    pub(crate) fn resume(start: Option<Position>) -> Self {
        let mut round = Self::default();
        round.cold.get_mut().start = start;
        round
    }

    pub(crate) fn next_cold(&self) -> Option<Position> {
        self.cold.borrow().next
    }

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
            if !self.cold.borrow_mut().admit(host, level, pos) {
                return Ok(None);
            }
            let Some(y) = pos[1].checked_add(3) else {
                return Ok(None);
            };
            let port = crate::network_runtime::saved_reactor_port(host, level, [pos[0], y, pos[2]]);
            self.cold
                .borrow_mut()
                .observe(pos, matches!(port, Err(SavedBlockReadError::Busy)));
            let Ok(port) = port else {
                return Ok(None);
            };
            let Some(result) =
                poll_cold(host, level, pos, spec, charge, world, now, &mut pass, port)?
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

    pub(crate) fn commit(&mut self, host: &mut dyn ServerHost, level: LevelRef, step: Step) {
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
            melting: false,
        });
        // Reserve the poll's original place in the synchronous queue.
        // Even the poll that runs out of coolant scheduled its water draw.
        // Only the physical replacement waits for the remaining regulators.
        if entry.melting {
            entry.next = pass;
            outcome.finished = None;
        } else if outcome.melt {
            self.melt_order.push(pos);
            entry.melting = true;
            entry.next = Pass::AfterMelt(None);
        } else {
            entry.next = pass;
        }
        apply_effects(host, level, pos, spec, outcome);
    }

    pub(crate) fn finish(self, host: &mut dyn ServerHost, level: LevelRef) {
        if self.melt_order.is_empty() {
            return;
        }
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        for pos in self.melt_order {
            let entry = &self.entries[&pos];
            let current =
                crate::network_runtime::reactor_authority(host, level, pos, entry.spec.item.id());
            let mut pending = DEFERRED.lock().unwrap();
            let Some(queue) = pending.get_mut(&dimension) else {
                continue;
            };
            let Some(effect) = queue.effects.get_mut(&pos) else {
                continue;
            };
            if effect.generation != entry.generation || effect.reactor.item != entry.spec.item {
                continue;
            }
            match current {
                Some((generation, _)) if generation == entry.generation => {
                    prepare_saved_melt(host, level, pos, effect);
                }
                Some(_) => queue.remove(pos),
                // An unavailable marker is not evidence of a replacement.
                // Recheck the account before the next regulator can poll it.
                None => {}
            }
        }
    }
}
