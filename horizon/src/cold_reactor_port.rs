// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    Compound, Host, InventoryTransferEndpoint, ItemStack, SavedBlockReadError, ServerHost, Tag,
};

use super::{
    COOLANT_SLOTS, FUEL_SLOTS, OUTPUT, REACTOR_ACCESS_PORT, Reactor, Storage, matches_fuel, plan_push,
    port_storage, restock_candidate, stack_in, write_stack,
};
use crate::{
    items::Kind,
    network_runtime::{self, MenuSnapshot},
};

type PortPolicy<'a> = dyn FnMut(
        &dyn Host,
        &InventoryTransferEndpoint,
        &InventoryTransferEndpoint,
        &ItemStack,
    ) -> Result<bool, SavedBlockReadError>
    + 'a;

pub(super) struct LinkedPort<'a> {
    reactor_storage: Storage,
    reactor: Option<InventoryTransferEndpoint>,
    port: InventoryTransferEndpoint,
    reactor_before: MenuSnapshot,
    port_before: MenuSnapshot,
    inventory: Compound,
    policy: &'a mut PortPolicy<'a>,
}

#[derive(Clone, Copy)]
enum Direction {
    IntoReactor,
    IntoPort,
}

impl<'a> LinkedPort<'a> {
    pub(super) fn readable(&self, host: &dyn Host, slots: &[usize]) -> bool {
        super::readable(host, &self.inventory, slots)
    }

    pub(super) fn open(
        host: &mut dyn ServerHost,
        storage: Storage,
        port: InventoryTransferEndpoint,
        policy: &'a mut PortPolicy<'a>,
    ) -> Option<Self> {
        let reactor_before =
            network_runtime::fuel_menu_snapshot(host, storage.level, storage.pos, storage.fuel_generator?)?;
        let port_before = network_runtime::fuel_menu_snapshot(
            host,
            storage.level,
            port.position,
            REACTOR_ACCESS_PORT.id(),
        )?;
        if port.expected.get(&"energy_generation".into())
            != Some(&Tag::Long(port_before.generation))
        {
            return None;
        }
        Some(Self {
            reactor_storage: storage,
            reactor: None,
            port,
            reactor_before,
            inventory: port_before.inventory.clone(),
            port_before,
            policy,
        })
    }

    pub(super) fn restock_fuel(
        &mut self,
        host: &dyn ServerHost,
        reactor: &mut Compound,
        spec: &Reactor,
    ) -> Result<bool, ()> {
        let Some((slot, stack)) = restock_candidate(host, spec, &self.inventory, reactor) else {
            return Ok(false);
        };
        self.move_stack(
            host,
            reactor,
            Direction::IntoReactor,
            slot,
            &FUEL_SLOTS,
            stack,
        )
    }

    pub(super) fn restock_coolant(
        &mut self,
        host: &dyn ServerHost,
        reactor: &mut Compound,
        coolant: Kind,
    ) -> Result<(), ()> {
        for slot in COOLANT_SLOTS {
            if let Some(stack) =
                stack_in(host, &self.inventory, slot)
                    .filter(|stack| matches_fuel(host, coolant, stack))
            {
                self.move_stack(
                    host,
                    reactor,
                    Direction::IntoReactor,
                    slot,
                    &COOLANT_SLOTS,
                    stack,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn forward_output(
        &mut self,
        host: &dyn ServerHost,
        reactor: &mut Compound,
    ) -> Result<(), ()> {
        if let Some(stack) = stack_in(host, reactor, OUTPUT) {
            self.move_stack(host, reactor, Direction::IntoPort, OUTPUT, &[OUTPUT], stack)?;
        }
        Ok(())
    }

    fn move_stack(
        &mut self,
        host: &dyn ServerHost,
        reactor: &mut Compound,
        direction: Direction,
        slot: usize,
        targets: &[usize],
        stack: ItemStack,
    ) -> Result<bool, ()> {
        let (source, destination) = match direction {
            Direction::IntoReactor => (&mut self.inventory, reactor),
            Direction::IntoPort => (reactor, &mut self.inventory),
        };
        let mut left = stack.count();
        let mut inserts = Vec::new();
        for &target in targets {
            let Some((next, accepted)) = plan_push(host, destination, target, &stack, left)? else {
                continue;
            };
            inserts.push((target, next));
            left -= accepted;
            if left == 0 {
                break;
            }
        }
        if inserts.is_empty() {
            return Ok(false);
        }
        if self.reactor.is_none() {
            let storage = self.reactor_storage;
            self.reactor = network_runtime::saved_reactor_endpoint(
                host,
                storage.level,
                storage.pos,
                storage.fuel_generator.ok_or(())?,
                self.reactor_before.generation,
            )
            .map_err(|_| ())?;
        }
        let reactor = self.reactor.as_ref().ok_or(())?;
        let (from, to) = match direction {
            Direction::IntoReactor => (&self.port, reactor),
            Direction::IntoPort => (reactor, &self.port),
        };
        if !(self.policy)(host, from, to, &stack).map_err(|_| ())? {
            return Ok(false);
        }
        for (target, accepted) in inserts {
            write_stack(host, destination, target, Some(accepted))
                .then_some(())
                .ok_or(())?;
        }
        let moved = stack.count() - left;
        write_stack(host, source, slot, stack.shrink(moved))
            .then_some(true)
            .ok_or(())
    }

    pub(super) fn save_port(&self, host: &mut dyn ServerHost) -> Result<(), ()> {
        let reactor = self.reactor_storage;
        let id = reactor.fuel_generator.ok_or(())?;
        let port = port_storage(reactor.level, self.port.position);
        let port_id = REACTOR_ACCESS_PORT.id();
        // Recheck the menu versions before writing the pair the policy approved.
        if network_runtime::fuel_menu_snapshot(host, reactor.level, reactor.pos, id).as_ref()
            != Some(&self.reactor_before)
            || network_runtime::fuel_menu_snapshot(host, port.level, port.pos, port_id).as_ref()
                != Some(&self.port_before)
        {
            return Err(());
        }
        if self.inventory != self.port_before.inventory
            && !network_runtime::save_fuel_inventory(
                host,
                port.level,
                port.pos,
                port_id,
                self.inventory.clone(),
            )
        {
            return Err(());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        NEPTUNIUM, NUCLEAR, Operation, Poll, Position, REACTOR_COLLANT_CELL, SLOTS, URANIUM,
        advance_cold, data_at, progress, save, storage,
    };
    use super::*;
    use mod_api::{
        HostTransaction, Identifier, InventoryMarkerHolder,
        testing::{FakeHost, FakeLevel},
    };

    const CORE: Position = [88, 64, 88];
    const PORT: Position = [88, 67, 88];

    #[derive(Debug, PartialEq, Eq)]
    struct Intent {
        from: Position,
        to: Position,
        count: u32,
    }

    fn setup() -> FakeHost {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let level = host.level.level();
        host.level.block_entity(CORE);
        let mut networks = network_runtime::Networks::default();
        for (pos, id) in [(CORE, NUCLEAR.item.id()), (PORT, REACTOR_ACCESS_PORT.id())] {
            networks.bind_fixture_node(&mut host, level, pos, id, &toml::Table::new(), true);
        }
        let mut inventory = Compound::new();
        for (slot, kind, count) in [
            (0, URANIUM, 2),
            (1, NEPTUNIUM, 3),
            (3, REACTOR_COLLANT_CELL, 2),
            (4, REACTOR_COLLANT_CELL, 3),
        ] {
            assert!(write_stack(
                &host,
                &mut inventory,
                slot,
                kind.stack(&host, count)
            ));
        }
        assert!(save(&mut host, port_storage(level, PORT), inventory));
        host.level = FakeLevel::new("minecraft:overworld");
        host
    }

    fn endpoint(
        position: Position,
        kind: Kind,
        snapshot: &MenuSnapshot,
    ) -> InventoryTransferEndpoint {
        let (holder, key) = if position == PORT {
            (InventoryMarkerHolder::ChunkEntry, "plain_energy_nodes")
        } else {
            (InventoryMarkerHolder::BlockEntity, "network_state")
        };
        InventoryTransferEndpoint {
            position,
            carrier: Identifier::parse(kind.material()).unwrap(),
            marker: Identifier::from_parts("slimefun", key).unwrap(),
            holder,
            expected: Compound::from([
                ("id".into(), Tag::String(kind.id().into())),
                ("charge".into(), Tag::Int(0)),
                ("energy_generation".into(), Tag::Long(snapshot.generation)),
            ]),
        }
    }

    fn link<'a>(host: &mut FakeHost, policy: &'a mut PortPolicy<'a>) -> LinkedPort<'a> {
        let level = host.level.level();
        let reactor_before =
            network_runtime::fuel_menu_snapshot(host, level, CORE, NUCLEAR.item.id()).unwrap();
        let port_before =
            network_runtime::fuel_menu_snapshot(host, level, PORT, REACTOR_ACCESS_PORT.id())
                .unwrap();
        LinkedPort {
            reactor_storage: storage(level, CORE, &NUCLEAR),
            reactor: Some(endpoint(CORE, NUCLEAR.item, &reactor_before)),
            port: endpoint(PORT, REACTOR_ACCESS_PORT, &port_before),
            inventory: port_before.inventory.clone(),
            reactor_before,
            port_before,
            policy,
        }
    }

    fn round(host: &mut FakeHost, at: i64, linked: &mut LinkedPort<'_>) -> Result<Poll, ()> {
        let level = host.level.level();
        host.transaction(|state, _| {
            advance_cold(state, level, CORE, &NUCLEAR, 0, 1, at, Some(linked))
        })
        .map_err(|_| ())?
        .ok_or(())
    }

    fn check_slots(host: &mut FakeHost, pos: Position, expected: &[(usize, Kind, u32)]) {
        let level = host.level.level();
        let inventory = if pos == CORE {
            storage(level, CORE, &NUCLEAR)
        } else {
            port_storage(level, PORT)
        };
        let menu = data_at(host, inventory).unwrap();
        for slot in 0..SLOTS.len() {
            let actual = stack_in(host, &menu, slot);
            if let Some((_, kind, count)) = expected.iter().find(|(index, _, _)| *index == slot) {
                let actual = actual.unwrap();
                assert!(kind.matches(host, &actual));
                assert_eq!(actual.count(), *count);
            } else {
                assert!(actual.is_none(), "unexpected slot {slot} in {pos:?}");
            }
        }
    }

    fn set_progress(host: &mut FakeHost, progress: u32) {
        let storage = storage(host.level.level(), CORE, &NUCLEAR);
        let mut menu = data_at(host, storage).unwrap();
        let mut operation = Operation::load(&menu, &NUCLEAR).unwrap().unwrap();
        operation.finish_water(true);
        operation.progress = progress;
        operation.store(&mut menu);
        assert!(save(host, storage, menu));
    }

    #[test]
    fn legacy_access_port_supplies_radioactive_fuel_and_only_the_correct_coolant_once() {
        for (kind, ticks) in [
            (URANIUM, 2400),
            (NEPTUNIUM, 1200),
            (crate::heated_pressure::BOOSTED_URANIUM, 3000),
        ] {
            let mut host = setup();
            let level = host.level.level();
            let core = storage(level, CORE, &NUCLEAR);
            let port = port_storage(level, PORT);
            let legacy = |kind: Kind| {
                let mut stack = kind
                    .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
                    .unwrap();
                let mut patch = stack.components().unwrap().as_nbt().clone();
                patch.remove(&"minecraft:custom_data".into());
                stack.set_components(patch).unwrap();
                stack
            };
            let fuel = legacy(kind);
            let coolant = legacy(REACTOR_COLLANT_CELL);
            let wrong = legacy(crate::heated_pressure::NETHER_ICE_COOLANT_CELL);
            let mut inventory = Compound::new();
            for (slot, stack) in [(0, &fuel), (3, &wrong), (4, &coolant)] {
                assert!(write_stack(
                    &host,
                    &mut inventory,
                    slot,
                    Some(stack.clone())
                ));
            }
            assert!(save(&mut host, port, inventory));
            let mut allow = |_: &dyn Host,
                             from: &InventoryTransferEndpoint,
                             to: &InventoryTransferEndpoint,
                             _: &ItemStack| {
                assert_eq!((from.position, to.position), (PORT, CORE));
                Ok(true)
            };
            let mut poll = |host: &mut FakeHost, at| {
                let mut linked = link(host, &mut allow);
                round(host, at, &mut linked).unwrap()
            };
            assert_eq!(poll(&mut host, 149).energy, 0);
            let stocked = data_at(&mut host, core).unwrap();
            assert_eq!(stack_in(&host, &stocked, 0), Some(fuel.clone()));
            assert_eq!(progress(&stocked, &NUCLEAR), None);
            assert_eq!(poll(&mut host, 159).energy, 0);
            let started = data_at(&mut host, core).unwrap();
            assert_eq!(progress(&started, &NUCLEAR), Some((0, ticks)));
            assert_eq!(stack_in(&host, &started, 0), fuel.shrink(1));
            set_progress(&mut host, 49);
            let cooled = poll(&mut host, 659);
            assert_eq!(cooled.energy, 250);
            assert!(!cooled.melt);
            let after = data_at(&mut host, core).unwrap();
            assert_eq!(progress(&after, &NUCLEAR), Some((50, ticks)));
            assert_eq!(stack_in(&host, &after, 3), coolant.shrink(1));
            let left = data_at(&mut host, port).unwrap();
            assert_eq!(stack_in(&host, &left, 3), Some(wrong));
            assert!(stack_in(&host, &left, 0).is_none());
            assert!(stack_in(&host, &left, 4).is_none());
            assert_eq!(poll(&mut host, 659).energy, 0);
            assert_eq!(data_at(&mut host, core), Some(after));
        }
    }

    #[test]
    fn unreadable_coolant_in_either_inventory_pauses_without_melting_or_spending() {
        for damaged_port in [false, true] {
            let mut host = setup();
            let level = host.level.level();
            let core = storage(level, CORE, &NUCLEAR);
            let port = port_storage(level, PORT);
            let mut reactor = Compound::new();
            Operation {
                fuel_index: 0,
                progress: 49,
                missing_water: false,
                pending_water: false,
                last_cold_round: None,
            }
            .store(&mut reactor);
            assert!(save(&mut host, core, reactor));
            let damaged = if damaged_port { port } else { core };
            let mut data = data_at(&mut host, damaged).unwrap();
            let key = crate::factory::SLOTS[COOLANT_SLOTS[0]];
            data.insert(key.into(), Tag::Int(1));
            assert!(save(&mut host, damaged, data));
            let before = [core, port].map(|place| data_at(&mut host, place));
            let mut allow = |_: &dyn Host,
                             _: &InventoryTransferEndpoint,
                             _: &InventoryTransferEndpoint,
                             _: &ItemStack| Ok(true);
            let mut linked = link(&mut host, &mut allow);
            let result = round(&mut host, 150, &mut linked).unwrap();
            assert_eq!(result.energy, 0);
            assert!(!result.melt && result.deferred.is_none() && result.finished.is_none());
            assert_eq!([core, port].map(|place| data_at(&mut host, place)), before);

            let mut repaired = data_at(&mut host, damaged).unwrap();
            assert!(write_stack(
                &host,
                &mut repaired,
                COOLANT_SLOTS[0],
                REACTOR_COLLANT_CELL.stack(&host, 1)
            ));
            assert!(save(&mut host, damaged, repaired));
            let mut linked = link(&mut host, &mut allow);
            let result = round(&mut host, 151, &mut linked).unwrap();
            assert_eq!(result.energy, NUCLEAR.generation);
            assert!(!result.melt && result.deferred.is_some());
            assert_eq!(
                progress(&data_at(&mut host, core).unwrap(), &NUCLEAR),
                Some((50, 2400))
            );
        }
    }

    #[test]
    fn cold_port_restock_ignition_coolant_and_output_follow_papers_order() {
        let mut host = setup();
        let intents = std::cell::RefCell::new(Vec::new());
        let mut allow = |_: &dyn Host,
                         source: &InventoryTransferEndpoint,
                         destination: &InventoryTransferEndpoint,
                         stack: &ItemStack| {
            assert_ne!(source.holder, destination.holder);
            intents.borrow_mut().push(Intent {
                from: source.position,
                to: destination.position,
                count: stack.count(),
            });
            Ok(true)
        };

        let mut paired = link(&mut host, &mut allow);
        let restocked = round(&mut host, 149, &mut paired).unwrap();
        assert_eq!(restocked.energy, 0);
        assert!(restocked.deferred.is_none());
        let level = host.level.level();
        let reactor = storage(level, CORE, &NUCLEAR);
        assert_eq!(
            progress(&data_at(&mut host, reactor).unwrap(), &NUCLEAR),
            None
        );
        check_slots(&mut host, CORE, &[(0, URANIUM, 2)]);
        assert_eq!(
            intents.borrow().as_slice(),
            &[Intent {
                from: PORT,
                to: CORE,
                count: 2
            }]
        );

        let mut paired = link(&mut host, &mut allow);
        assert_eq!(round(&mut host, 149, &mut paired).unwrap().energy, 0);
        assert_eq!(intents.borrow().len(), 1);
        check_slots(
            &mut host,
            PORT,
            &[
                (1, NEPTUNIUM, 3),
                (3, REACTOR_COLLANT_CELL, 2),
                (4, REACTOR_COLLANT_CELL, 3),
            ],
        );

        let mut paired = link(&mut host, &mut allow);
        let started = round(&mut host, 159, &mut paired).unwrap();
        assert_eq!(started.energy, 0);
        assert!(started.deferred.is_none());
        assert_eq!(
            progress(&data_at(&mut host, reactor).unwrap(), &NUCLEAR),
            Some((0, 2400))
        );
        check_slots(&mut host, CORE, &[(0, URANIUM, 1), (1, NEPTUNIUM, 3)]);

        let mut paired = link(&mut host, &mut allow);
        assert_eq!(round(&mut host, 169, &mut paired).unwrap().energy, 250);
        assert_eq!(intents.borrow().len(), 2);
        set_progress(&mut host, 49);

        let mut paired = link(&mut host, &mut allow);
        assert_eq!(round(&mut host, 649, &mut paired).unwrap().energy, 250);
        check_slots(
            &mut host,
            CORE,
            &[
                (0, URANIUM, 1),
                (1, NEPTUNIUM, 3),
                (3, REACTOR_COLLANT_CELL, 4),
            ],
        );
        check_slots(&mut host, PORT, &[]);
        assert_eq!(intents.borrow().len(), 4);
        set_progress(&mut host, 2400);

        let mut paired = link(&mut host, &mut allow);
        assert_eq!(round(&mut host, 24_159, &mut paired).unwrap().energy, 0);
        check_slots(&mut host, PORT, &[(OUTPUT, NEPTUNIUM, 1)]);
        assert_eq!(
            intents.borrow().last(),
            Some(&Intent {
                from: CORE,
                to: PORT,
                count: 1
            })
        );
        assert_eq!(intents.borrow().len(), 5);
        assert!(
            level.block_state(&host, CORE).is_none() && level.block_state(&host, PORT).is_none()
        );
    }

    #[test]
    fn paper_profiles_stack_in_the_core_and_port_without_replacing_the_resident_head() {
        let mut host = setup();
        let level = host.level.level();
        let core = storage(level, CORE, &NUCLEAR);
        let port = port_storage(level, PORT);
        let legacy = |host: &FakeHost, kind: Kind, count| {
            let mut stack = kind.stack(host, count).unwrap();
            stack
                .apply_components(&Compound::from([(
                    "minecraft:profile".into(),
                    Tag::compound([("name", Tag::String("Paper".into()))]),
                )]))
                .unwrap();
            stack
        };
        let mut stored = Compound::new();
        for (slot, kind, count) in [
            (0, URANIUM, 63),
            (1, URANIUM, 64),
            (2, URANIUM, 64),
            (3, REACTOR_COLLANT_CELL, 62),
            (4, REACTOR_COLLANT_CELL, 64),
            (5, REACTOR_COLLANT_CELL, 64),
            (OUTPUT, NEPTUNIUM, 62),
        ] {
            assert!(write_stack(
                &host,
                &mut stored,
                slot,
                Some(legacy(&host, kind, count))
            ));
        }
        assert!(save(&mut host, core, stored));
        let mut incoming = data_at(&mut host, port).unwrap();
        assert!(write_stack(
            &host,
            &mut incoming,
            OUTPUT,
            NEPTUNIUM.stack(&host, 63)
        ));
        assert!(save(&mut host, port, incoming));

        let advance = |host: &mut FakeHost, tick| {
            let mut allow = |_: &dyn Host,
                             _: &InventoryTransferEndpoint,
                             _: &InventoryTransferEndpoint,
                             _: &ItemStack| Ok(true);
            let mut paired = link(host, &mut allow);
            round(host, tick, &mut paired).unwrap()
        };
        let read = |host: &mut FakeHost, storage, slot| {
            let data = data_at(host, storage).unwrap();
            stack_in(host, &data, slot)
        };
        // Only one unit fits before ignition consumes one from the same stack.
        assert_eq!(advance(&mut host, 149).energy, 0);
        assert_eq!(read(&mut host, core, 0), Some(legacy(&host, URANIUM, 63)));
        assert_eq!(read(&mut host, port, 0), URANIUM.stack(&host, 1));
        set_progress(&mut host, 49);
        assert_eq!(advance(&mut host, 649).energy, 250);
        assert_eq!(
            read(&mut host, core, 3),
            Some(legacy(&host, REACTOR_COLLANT_CELL, 63))
        );
        assert_eq!(read(&mut host, port, 3), None);
        assert_eq!(
            read(&mut host, port, 4),
            REACTOR_COLLANT_CELL.stack(&host, 3)
        );

        // Make the new byproduct first, then move only one into the near-full port.
        set_progress(&mut host, 2400);
        assert!(advance(&mut host, 24_159).finished.is_some());
        assert_eq!(
            read(&mut host, core, OUTPUT),
            Some(legacy(&host, NEPTUNIUM, 62))
        );
        assert_eq!(read(&mut host, port, OUTPUT), NEPTUNIUM.stack(&host, 64));
    }

    #[test]
    fn cold_port_veto_or_retry_never_spends_staged_items() {
        let mut host = setup();
        let before = host.attachments.to_nbt();
        let mut deny = |_: &dyn Host,
                        _: &InventoryTransferEndpoint,
                        _: &InventoryTransferEndpoint,
                        _: &ItemStack| Ok(false);
        let mut paired = link(&mut host, &mut deny);
        let vetoed = round(&mut host, 149, &mut paired).unwrap();
        assert_eq!(vetoed.energy, 0);
        assert!(vetoed.deferred.is_none());
        assert_eq!(host.attachments.to_nbt(), before);

        let mut allow = |_: &dyn Host,
                         _: &InventoryTransferEndpoint,
                         _: &InventoryTransferEndpoint,
                         _: &ItemStack| Ok(true);
        let mut paired = link(&mut host, &mut allow);
        round(&mut host, 159, &mut paired).unwrap();
        let mut paired = link(&mut host, &mut allow);
        round(&mut host, 169, &mut paired).unwrap();
        set_progress(&mut host, 49);
        let before = host.attachments.to_nbt();
        let calls = std::cell::Cell::new(0);
        let mut busy = |_: &dyn Host,
                        _: &InventoryTransferEndpoint,
                        _: &InventoryTransferEndpoint,
                        _: &ItemStack| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Ok(true)
            } else {
                Err(SavedBlockReadError::Busy)
            }
        };
        let mut paired = link(&mut host, &mut busy);
        assert!(round(&mut host, 659, &mut paired).is_err());
        assert_eq!(calls.get(), 2);
        assert_eq!(host.attachments.to_nbt(), before);
        let mut paired = link(&mut host, &mut allow);
        assert_eq!(round(&mut host, 669, &mut paired).unwrap().energy, 250);
        check_slots(
            &mut host,
            CORE,
            &[
                (0, URANIUM, 1),
                (1, NEPTUNIUM, 3),
                (3, REACTOR_COLLANT_CELL, 4),
            ],
        );

        set_progress(&mut host, 2400);
        let mut paired = link(&mut host, &mut deny);
        assert_eq!(round(&mut host, 24_169, &mut paired).unwrap().energy, 0);
        check_slots(&mut host, PORT, &[]);
        check_slots(
            &mut host,
            CORE,
            &[
                (0, URANIUM, 1),
                (1, NEPTUNIUM, 3),
                (3, REACTOR_COLLANT_CELL, 4),
                (OUTPUT, NEPTUNIUM, 1),
            ],
        );
    }

    #[test]
    fn cold_port_replacement_or_edit_refuses_the_pair_even_with_an_old_allow_answer() {
        for lifetimes_differ in [false, true] {
            let mut host = setup();
            let level = host.level.level();
            let mut allow = |_: &dyn Host,
                             _: &InventoryTransferEndpoint,
                             _: &InventoryTransferEndpoint,
                             _: &ItemStack| Ok(true);
            let mut stale = link(&mut host, &mut allow);
            if lifetimes_differ {
                network_runtime::Networks::default().bind_fixture_node(
                    &mut host,
                    level,
                    PORT,
                    REACTOR_ACCESS_PORT.id(),
                    &toml::Table::new(),
                    true,
                );
            } else {
                // Even without replacement, a more recent write to the port owns the slots.
                assert!(save(&mut host, port_storage(level, PORT), Compound::new()));
            }
            let before = host.attachments.to_nbt();
            assert!(round(&mut host, 149, &mut stale).is_err());
            assert_eq!(host.attachments.to_nbt(), before);
            check_slots(&mut host, CORE, &[]);
            check_slots(&mut host, PORT, &[]);
        }
    }

    #[test]
    fn cold_port_fuel_veto_still_allows_a_reactor_to_burn_its_own_fuel() {
        let mut host = setup();
        let mut allow = |_: &dyn Host,
                         _: &InventoryTransferEndpoint,
                         _: &InventoryTransferEndpoint,
                         _: &ItemStack| Ok(true);
        let mut paired = link(&mut host, &mut allow);
        round(&mut host, 149, &mut paired).unwrap();

        let calls = std::cell::Cell::new(0);
        let mut deny = |_: &dyn Host,
                        source: &InventoryTransferEndpoint,
                        destination: &InventoryTransferEndpoint,
                        stack: &ItemStack| {
            assert_eq!(
                (source.position, destination.position, stack.count()),
                (PORT, CORE, 3)
            );
            calls.set(calls.get() + 1);
            Ok(false)
        };
        let mut paired = link(&mut host, &mut deny);
        let started = round(&mut host, 159, &mut paired).unwrap();
        assert_eq!(started.energy, 0);
        assert!(started.deferred.is_none());
        check_slots(&mut host, CORE, &[(0, URANIUM, 1)]);
        check_slots(
            &mut host,
            PORT,
            &[
                (1, NEPTUNIUM, 3),
                (3, REACTOR_COLLANT_CELL, 2),
                (4, REACTOR_COLLANT_CELL, 3),
            ],
        );
        assert_eq!(calls.get(), 1);
    }
}
