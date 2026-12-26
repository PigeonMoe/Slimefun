// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

use mod_api::BlockEntityRef;

use super::{
    Component, Network, Node, Position, cargo_topology::Filter, network_paper_order::PaperLocations,
};

pub(super) fn retain_unloaded_transmitters(
    previous: &BTreeMap<Position, (u128, u32)>,
    powered: &mut BTreeMap<Position, (u128, u32)>,
    active: &BTreeMap<Position, (&Node, u32)>,
    connected: &BTreeMap<Position, (&Node, u32)>,
) {
    // Paper's TickerTask skips unloaded chunks, so GPSNetwork keeps the last
    // paid signal until the next loaded tick. A cold energy balance alone
    // cannot start a transmitter, even if a remote regulator has filled it.
    for (&pos, &(owner, strength)) in previous {
        if active.contains_key(&pos) {
            continue;
        }
        // Only verified, non-retired energy accounts enter connected while cold.
        if let Some(&(node, _)) = connected.get(&pos)
            && crate::geology::transmitter(&node.id)
                .is_some_and(|spec| spec.strength(pos[1]) == strength)
            && crate::availability::globally_enabled(&node.id)
        {
            powered.entry(pos).or_insert((owner, strength));
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    Regulator,
    Relay,
    Terminal,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Order {
    Consumer,
    Capacitor,
    Generator,
    CargoInput,
    CargoOutput,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Classification {
    family: Network,
    role: Role,
    order: Option<Order>,
}

type Topology = BTreeMap<Position, Classification>;
type Group = (Position, Network, Vec<Position>);

#[derive(Default)]
pub(super) struct Discovery {
    topology: Topology,
    graphs: BTreeMap<Position, Graph>,
    energy_order: Vec<Position>,
    cargo_order: Vec<Position>,
    world_uuid: u128,
    placements: Vec<Position>,
}

impl Discovery {
    pub(super) fn set_world_uuid(&mut self, uuid: Option<u128>) -> u128 {
        if let Some(uuid) = uuid.filter(|&uuid| self.world_uuid != uuid) {
            self.world_uuid = uuid;
            self.graphs.clear();
            self.energy_order.clear();
            self.cargo_order.clear();
        }
        self.world_uuid
    }

    pub(super) fn placed(&mut self, pos: Position) {
        self.placements.push(pos);
    }

    pub(super) fn ordered_members(
        &self,
        root: Position,
        order: Order,
        group: &[Position],
    ) -> Vec<Position> {
        self.graphs.get(&root).map_or_else(Vec::new, |graph| {
            graph.order[order as usize]
                .iter()
                .filter(|pos| group.binary_search(pos).is_ok())
                .collect()
        })
    }

    pub(super) fn discover(
        &mut self,
        active: &BTreeMap<Position, (&Node, u32)>,
        budget: u32,
        mut is_loaded: impl FnMut(Position) -> bool,
    ) -> Vec<Group> {
        let mut topology: Topology = active
            .iter()
            .filter_map(|(&pos, &(node, _))| {
                let family = node.family();
                if family == Network::Independent {
                    return None;
                }
                let role = if node.regulator() {
                    Role::Regulator
                } else if node.relays() {
                    Role::Relay
                } else {
                    Role::Terminal
                };
                let order = match node.component {
                    Component::ElectricMachine { .. } | Component::GpsTransmitter { .. } => {
                        Some(Order::Consumer)
                    }
                    Component::Capacitor(_) => Some(Order::Capacitor),
                    Component::FuelGenerator { .. } | Component::SolarGenerator { .. } => {
                        Some(Order::Generator)
                    }
                    Component::CargoInput => Some(Order::CargoInput),
                    Component::CargoOutput { .. } => Some(Order::CargoOutput),
                    _ => None,
                };
                Some((
                    pos,
                    Classification {
                        family,
                        role,
                        order,
                    },
                ))
            })
            .collect();
        // Unloading a chunk does not unregister Paper's networks. Keep
        // positions already observed there until a loaded block disproves them.
        for (&pos, &role) in &self.topology {
            if !topology.contains_key(&pos) && !is_loaded(pos) {
                topology.insert(pos, role);
            }
        }
        self.update(topology);

        // An explicitly disabled root has no registered Paper BlockTicker.
        // The existing positions still classify normally for passive routing.
        let mut groups = Vec::new();
        for (family, root_id) in [
            (Network::Energy, "ENERGY_REGULATOR"),
            (Network::Cargo, "CARGO_MANAGER"),
        ] {
            if crate::availability::globally_enabled(root_id) {
                groups.extend(self.discover_family(active, family, budget));
            }
        }
        groups.sort_unstable_by_key(|(root, _, _)| *root);
        groups
    }

    fn discover_family(
        &mut self,
        active: &BTreeMap<Position, (&Node, u32)>,
        family: Network,
        budget: u32,
    ) -> Vec<Group> {
        let order = match family {
            Network::Energy => &mut self.energy_order,
            Network::Cargo => &mut self.cargo_order,
            Network::Independent => return Vec::new(),
        };
        let mut unclaimed: BTreeSet<_> = active
            .keys()
            .filter_map(|&pos| {
                self.topology
                    .get(&pos)
                    .is_some_and(|entry| entry.family == family && entry.role == Role::Regulator)
                    .then_some(pos)
            })
            .collect();
        if unclaimed.is_empty() {
            return Vec::new();
        }
        let mut conflicts = BTreeMap::<Position, usize>::new();
        let mut claimed_members = BTreeSet::new();
        let mut groups: Vec<Group> = Vec::new();
        let mut added = Vec::new();
        let mut registered = order.iter().copied();
        while let Some(root) = registered.next().or_else(|| unclaimed.first().copied()) {
            let graph = self.graphs.entry(root).or_insert_with(|| {
                added.push(root);
                Graph::new(root)
            });
            let group = if let Some(&group) = conflicts.get(&root) {
                // A registered network whose root now reports a conflict still
                // holds its previously discovered positions, but does not tick.
                group
            } else {
                let mut members = Vec::new();
                if unclaimed.remove(&root) {
                    graph.advance(&self.topology, root, family, budget, self.world_uuid);
                    members.extend(graph.members.iter().copied().filter(|pos| {
                        active.get(pos).is_some_and(|(node, _)| {
                            // Paper tracks terminals per network. A machine in range
                            // of two roots belongs to both without linking the roots.
                            *pos == root
                                || !node.relays()
                                || (!node.regulator() && claimed_members.insert(*pos))
                        })
                    }));
                }
                let group = groups.len();
                groups.push((root, family, members));
                group
            };
            // Paper registers positions on queueing, before classification.
            let reached: Vec<_> = unclaimed.intersection(&graph.seen).copied().collect();
            for pos in reached {
                unclaimed.remove(&pos);
                conflicts.insert(pos, group);
                groups[group].2.push(pos);
            }
        }
        order.extend(added);
        groups.retain(|(_, _, members)| !members.is_empty());
        for (_, _, members) in &mut groups {
            members.sort_unstable();
        }
        groups
    }

    pub(super) fn connects_to(&self, family: Network, pos: Position) -> bool {
        let roots = match family {
            Network::Energy => &self.energy_order,
            Network::Cargo => &self.cargo_order,
            Network::Independent => return false,
        };
        // Paper records positions when it queues them, before it classifies the block.
        roots.iter().any(|root| self.graphs[root].seen.contains(&pos))
    }

    pub(super) fn retire_regulator(&mut self, pos: Position) {
        self.graphs.remove(&pos);
        self.energy_order.retain(|&root| root != pos);
        self.cargo_order.retain(|&root| root != pos);
    }

    pub(super) fn cargo_due(&mut self, root: Position, delay: u32) -> bool {
        let Some(graph) = self.graphs.get_mut(&root) else {
            return false;
        };
        // Paper counts only connected ticker calls on this CargoNet, and
        // recreating that net discards the previous counter.
        if graph.cargo_elapsed < delay {
            graph.cargo_elapsed += 1;
            return false;
        }
        graph.cargo_elapsed = 0;
        true
    }

    pub(super) fn cargo_cursors(
        &mut self,
        root: Position,
    ) -> Option<&mut BTreeMap<Position, usize>> {
        self.graphs
            .get_mut(&root)
            .map(|graph| &mut graph.cargo_cursors)
    }

    pub(super) fn cargo_filter(
        &mut self,
        root: Position,
        pos: Position,
        block: BlockEntityRef,
        imported_paper: bool,
        snapshot: impl FnOnce() -> Option<Filter>,
    ) -> Option<Arc<Filter>> {
        let filters = &mut self.graphs.get_mut(&root)?.cargo_filters;
        // A Paper inventory restore can write directly without a menu session.
        if let Some((cached_block, cached_import, filter)) = filters.get(&pos)
            && *cached_block == block
            && *cached_import == imported_paper
        {
            return Some(filter.clone());
        }
        let Some(filter) = snapshot().map(Arc::new) else {
            filters.remove(&pos);
            return None;
        };
        filters.insert(pos, (block, imported_paper, filter.clone()));
        Some(filter)
    }

    pub(super) fn cargo_target(
        &mut self,
        root: Position,
        pos: Position,
        block: BlockEntityRef,
        facing_target: impl FnOnce() -> Option<Position>,
    ) -> Option<Position> {
        let targets = &mut self.graphs.get_mut(&root)?.cargo_targets;
        if let Some((holder, target)) = targets.get_mut(&pos) {
            // Chunk unloading keeps Paper's network alive. Refresh the host handle
            // so a stale menu cannot invalidate a newly attached block entity.
            *holder = block;
            return Some(*target);
        }
        let target = facing_target()?;
        targets.insert(pos, (block, target));
        Some(target)
    }

    pub(super) fn forget_cargo_target(&mut self, pos: Position) {
        for graph in self.graphs.values_mut() {
            graph.cargo_targets.remove(&pos);
        }
    }

    pub(super) fn bind_cargo_menu(&mut self, pos: Position, block: BlockEntityRef) {
        // The first filter menu after a chunk reload may precede any delivery.
        // Keep the cached direction until that live menu edits or closes.
        for graph in self.graphs.values_mut() {
            if let Some((holder, _)) = graph.cargo_targets.get_mut(&pos) {
                *holder = block;
            }
        }
    }

    pub(super) fn invalidate_cargo_configuration(&mut self, pos: Position, block: BlockEntityRef) {
        // A shared terminal has one physical menu. Do not leave a second manager
        // routing through stale rules, or invalidate a replacement block's menu.
        for root in &self.cargo_order {
            let graph = self.graphs.get_mut(root).expect("registered cargo network");
            if graph
                .cargo_targets
                .get(&pos)
                .is_some_and(|(holder, _)| *holder == block)
            {
                graph.cargo_targets.remove(&pos);
            }
            if graph
                .cargo_filters
                .get(&pos)
                .is_some_and(|(cached, _, _)| *cached == block)
            {
                graph.cargo_filters.remove(&pos);
            }
        }
    }

    fn update(&mut self, topology: Topology) {
        let placements = std::mem::take(&mut self.placements);
        if self.topology == topology {
            return;
        }
        let role = |entry: Option<&Classification>| entry.map(|entry| (entry.family, entry.role));
        let mut changed: BTreeSet<_> = self
            .topology
            .keys()
            .chain(topology.keys())
            .copied()
            .filter(|pos| self.topology.get(pos) != topology.get(pos))
            .collect();
        let mut changes: Vec<_> = placements
            .into_iter()
            .filter(|pos| changed.remove(pos))
            .collect();
        changes.extend(changed);
        // A break and placement may both occur between scans. Paper's routing
        // role can stay the same while the component map changes (for example
        // a connector becomes a capacitor). Keep the graph and its scan budget.
        let (replacements, changes): (Vec<_>, Vec<_>) = changes
            .into_iter()
            .partition(|pos| role(self.topology.get(pos)) == role(topology.get(pos)));
        self.graphs.retain(|start, graph| {
            let Some((family, Role::Regulator)) = role(topology.get(start)) else {
                return false;
            };
            if role(self.topology.get(start)) != role(topology.get(start))
                || changes.iter().any(|pos| {
                    graph.members.contains(pos)
                        && matches!(
                            role(self.topology.get(pos)),
                            Some((old, Role::Regulator | Role::Relay)) if old == family
                        )
                })
            {
                return false;
            }
            for &pos in &replacements {
                if graph.members.contains(&pos) {
                    graph.cargo_filters.remove(&pos);
                    graph.cargo_targets.remove(&pos);
                    graph.remove_from_order(self.world_uuid, pos);
                    if let Some(order) = topology[&pos].order {
                        graph.order[order as usize].insert(self.world_uuid, pos);
                    }
                }
            }
            for &pos in &changes {
                if graph.seen.contains(&pos)
                    && [role(self.topology.get(&pos)), role(topology.get(&pos))]
                        .into_iter()
                        .flatten()
                        .any(|(changed, _)| changed == family)
                {
                    graph.members.remove(&pos);
                    graph.cargo_filters.remove(&pos);
                    graph.cargo_targets.remove(&pos);
                    graph.remove_from_order(self.world_uuid, pos);
                    graph.queue(pos);
                }
            }
            true
        });
        for order in [&mut self.energy_order, &mut self.cargo_order] {
            order.retain(|root| self.graphs.contains_key(root));
        }
        self.topology = topology;
    }
}

struct Graph {
    seen: BTreeSet<Position>,
    queued: BTreeSet<Position>,
    pending: VecDeque<Position>,
    members: BTreeSet<Position>,
    order: [PaperLocations; 5],
    cargo_elapsed: u32,
    // A rebuilt CargoNet starts again at the first output for each input.
    cargo_cursors: BTreeMap<Position, usize>,
    cargo_filters: BTreeMap<Position, (BlockEntityRef, bool, Arc<Filter>)>,
    cargo_targets: BTreeMap<Position, (BlockEntityRef, Position)>,
}

impl Graph {
    fn new(start: Position) -> Self {
        Self {
            seen: BTreeSet::from([start]),
            queued: BTreeSet::from([start]),
            pending: VecDeque::from([start]),
            members: BTreeSet::from([start]),
            order: Default::default(),
            cargo_elapsed: 0,
            cargo_cursors: BTreeMap::new(),
            cargo_filters: BTreeMap::new(),
            cargo_targets: BTreeMap::new(),
        }
    }

    fn queue(&mut self, pos: Position) {
        if self.queued.insert(pos) {
            self.pending.push_back(pos);
        }
    }

    fn remove_from_order(&mut self, uuid: u128, pos: Position) {
        for members in &mut self.order {
            members.remove(uuid, pos);
        }
    }

    fn advance(
        &mut self,
        topology: &Topology,
        root: Position,
        family: Network,
        budget: u32,
        world_uuid: u128,
    ) {
        let range = match family {
            Network::Energy => 7,
            Network::Cargo => 6,
            Network::Independent => return,
        };
        for _ in 0..budget {
            let Some(pos) = self.pending.pop_front() else {
                break;
            };
            self.queued.remove(&pos);
            let Some(&Classification {
                family: kind,
                role,
                order,
            }) = topology.get(&pos)
            else {
                continue;
            };
            // Only CargoNet classifies another regulator as a relay.
            if kind != family
                || (family == Network::Energy && role == Role::Regulator && pos != root)
            {
                continue;
            }
            if self.members.insert(pos)
                && let Some(order) = order
            {
                self.order[order as usize].insert(world_uuid, pos);
            }
            if role == Role::Terminal {
                continue;
            }
            // Paper visits both directions on each axis, farthest first, counting air work too.
            for axis in 0..3 {
                for sign in [1, -1] {
                    for distance in (1..=range).rev() {
                        let Some(value) = pos[axis].checked_add(sign * distance) else {
                            continue;
                        };
                        let mut neighbor = pos;
                        neighbor[axis] = value;
                        if self.seen.insert(neighbor) {
                            self.queue(neighbor);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::networks::Component;

    fn node(id: &str) -> Node {
        Node {
            id: id.to_string(),
            component: Component::for_item(id).unwrap(),
            channel: 0,
            passes_unfiltered: true,
        }
    }

    #[test]
    fn a_paid_transmitter_keeps_its_signal_while_unloaded_without_drawing_power_or_cold_starting() {
        use crate::network_runtime::{connected_nodes, energy_store, imported};
        use mod_api::testing::FakeHost;

        let mut host = FakeHost::new();
        let level = host.level.level();
        let paid = [-260, 125, 27];
        let idle = [288, 125, 27];
        let key = |pos| energy_store::key("minecraft:overworld", pos);
        let mut nodes = BTreeMap::new();
        for (pos, charge) in [(paid, 0), (idle, 64)] {
            let (node, mut data) = imported("GPS_TRANSMITTER_2", &toml::Table::new()).unwrap();
            data.owner = Some(7);
            data.charge = charge;
            energy_store::create(&mut host, &key(pos), &mut data).unwrap();
            nodes.insert(pos, node);
        }
        let active = BTreeMap::new();
        let previous = BTreeMap::from([(paid, (7, 600))]);
        for charge in [0, 12] {
            let connected = connected_nodes(&mut host, level, &nodes, &active, |_, _| false, None);
            assert_eq!(connected[&paid].1, charge);
            assert_eq!(connected[&idle].1, 64);
            let mut next = BTreeMap::new();
            retain_unloaded_transmitters(&previous, &mut next, &active, &connected);
            assert_eq!(next, previous);
            assert_eq!(
                energy_store::offline_charge(&mut host, &key(paid), "GPS_TRANSMITTER_2"),
                Some(charge)
            );
            if charge == 0 {
                energy_store::update_offline(&mut host, &key(paid), "GPS_TRANSMITTER_2", 0, 12)
                    .unwrap();
            }
        }
    }

    #[test]
    fn gps_drops_missing_changed_and_unpowered_transmitters_and_respects_a_new_owner() {
        let original = node("GPS_TRANSMITTER_2");
        let replacement = node("GPS_TRANSMITTER_3");
        let [missing, changed, drained, moved] = [0, 16, 32, 48].map(|x| [x, 125, 16]);
        let previous = BTreeMap::from([
            (missing, (7, 600)),
            (changed, (7, 600)),
            (drained, (7, 600)),
            (moved, (7, 600)),
        ]);
        let active = BTreeMap::from([(drained, (&original, 0)), (moved, (&original, 3))]);
        let mut connected = active.clone();
        connected.insert(changed, (&replacement, 64));
        let mut next = BTreeMap::from([(moved, (8, 600))]);
        retain_unloaded_transmitters(&previous, &mut next, &active, &connected);
        assert_eq!(next, BTreeMap::from([(moved, (8, 600))]));
    }

    #[test]
    fn connector_status_uses_queued_positions_in_its_own_registered_network() {
        let energy = node("ENERGY_REGULATOR");
        let cargo = node("CARGO_MANAGER");
        let root = [0, 70, 0];
        let manager = [20, 70, 0];
        let near_energy = [1, 70, 0];
        let near_cargo = [19, 70, 0];
        let active = BTreeMap::from([(root, (&energy, 0)), (manager, (&cargo, 0))]);
        let mut discovery = Discovery::default();
        assert!(!discovery.connects_to(Network::Cargo, near_cargo));
        discovery.discover(&active, 1, |_| true);
        assert!(discovery.connects_to(Network::Energy, near_energy));
        assert!(discovery.connects_to(Network::Cargo, near_cargo));
        assert!(!discovery.connects_to(Network::Cargo, near_energy));
        assert!(!discovery.connects_to(Network::Energy, near_cargo));
        assert!(!discovery.connects_to(Network::Energy, [1, 70, 1]));
        discovery.retire_regulator(manager);
        assert!(!discovery.connects_to(Network::Cargo, near_cargo));
        assert!(discovery.connects_to(Network::Energy, near_energy));
    }

    #[test]
    fn replacing_a_connector_with_a_capacitor_rebinds_charge_without_splitting_the_mesh() {
        let root = [8, 70, 0];
        let relay = [15, 70, 0];
        let remote = [22, 70, 0];
        let regulator = node("ENERGY_REGULATOR");
        let connector = node("ENERGY_CONNECTOR");
        let capacitor = node("SMALL_CAPACITOR");
        let machine = node("GPS_TRANSMITTER_2");
        let mut active = BTreeMap::from([
            (root, (&regulator, 0)),
            (relay, (&connector, 0)),
            (remote, (&machine, 0)),
        ]);
        let mut discovery = Discovery::default();
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups[0].2, [root, relay, remote]);

        active.insert(relay, (&capacitor, 37));
        discovery.placed(relay);
        let groups = discovery.discover(&active, 1, |pos| pos[0] < 16);
        assert_eq!(groups[0].2, [root, relay, remote]);
        let mut ordered = discovery.ordered_members(root, Order::Capacitor, &groups[0].2);
        assert_eq!(ordered, [relay]);
        ordered.extend(discovery.ordered_members(root, Order::Consumer, &groups[0].2));
        assert_eq!(
            crate::network_runtime::capacity_updates(37, &active, &ordered),
            [(remote, 37), (relay, 0)]
        );

        active.insert(relay, (&connector, 0));
        let groups = discovery.discover(&active, 1, |_| true);
        assert!(
            discovery
                .ordered_members(root, Order::Capacitor, &groups[0].2)
                .is_empty()
        );
        assert_eq!(
            discovery.ordered_members(root, Order::Consumer, &groups[0].2),
            [remote]
        );
    }

    #[test]
    fn terminal_replacements_move_between_component_maps_only_after_discovery() {
        let root = [0, 70, 0];
        let target = [7, 70, 0];
        let regulator = node("ENERGY_REGULATOR");
        let consumer = node("GPS_TRANSMITTER_2");
        let generator = node("SOLAR_GENERATOR_4");
        let mut discovery = Discovery::default();
        let mut active = BTreeMap::from([(root, (&regulator, 0)), (target, (&consumer, 0))]);
        discovery.discover(&active, 1, |_| true);
        active.insert(target, (&generator, 0));
        let groups = discovery.discover(&active, 1, |_| true);
        assert_eq!(
            discovery.ordered_members(root, Order::Generator, &groups[0].2),
            [target]
        );
        active.insert(target, (&consumer, 0));
        let groups = discovery.discover(&active, 1, |_| true);
        assert!(
            discovery
                .ordered_members(root, Order::Generator, &groups[0].2)
                .is_empty()
        );
        assert_eq!(
            discovery.ordered_members(root, Order::Consumer, &groups[0].2),
            [target]
        );
    }

    #[test]
    fn replacing_a_cargo_input_with_an_output_updates_the_existing_net() {
        let root = [0, 70, 0];
        let target = [6, 70, 0];
        let manager = node("CARGO_MANAGER");
        let input = node("CARGO_NODE_INPUT");
        let output = node("CARGO_NODE_OUTPUT_ADVANCED");
        let mut active = BTreeMap::from([(root, (&manager, 0)), (target, (&input, 0))]);
        let mut discovery = Discovery::default();
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(
            discovery.ordered_members(root, Order::CargoInput, &groups[0].2),
            [target]
        );
        assert!(!discovery.cargo_due(root, 1));
        active.insert(target, (&output, 0));
        let groups = discovery.discover(&active, 1, |_| true);
        assert!(discovery.cargo_due(root, 1));
        assert!(
            discovery
                .ordered_members(root, Order::CargoInput, &groups[0].2)
                .is_empty()
        );
        assert_eq!(
            discovery.ordered_members(root, Order::CargoOutput, &groups[0].2),
            [target]
        );
    }

    #[test]
    fn independent_regulators_each_see_the_same_terminal_without_relaying_through_it() {
        let regulator = node("ENERGY_REGULATOR");
        let left = [0, 70, 0];
        let middle = [7, 70, 0];
        let right = [14, 70, 0];
        let mut discovery = Discovery::default();
        for (id, kind) in [
            ("ELECTRIC_FURNACE", Order::Consumer),
            ("GPS_TRANSMITTER", Order::Consumer),
            ("SOLAR_GENERATOR", Order::Generator),
            ("COAL_GENERATOR", Order::Generator),
            ("NUCLEAR_REACTOR", Order::Generator),
        ] {
            let terminal = node(id);
            let active = BTreeMap::from([
                (left, (&regulator, 0)),
                (middle, (&terminal, 0)),
                (right, (&regulator, 0)),
            ]);
            let groups = discovery.discover(&active, 200, |_| true);
            assert_eq!(groups.len(), 2, "{id}");
            for (root, _, group) in &groups {
                assert_eq!(group.len(), 2, "{id} at {root:?}");
                assert!(group.contains(root));
                assert_eq!(
                    discovery.ordered_members(*root, kind, group),
                    [middle],
                    "{id}"
                );
            }
        }

        // A capacitor in the same spot connects the regulators instead.
        let capacitor = node("SMALL_CAPACITOR");
        let active = BTreeMap::from([
            (left, (&regulator, 0)),
            (middle, (&capacitor, 12)),
            (right, (&regulator, 0)),
        ]);
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].2, [left, middle, right]);
    }

    #[test]
    fn a_later_lower_regulator_shows_conflict_and_cannot_extend_the_existing_energy_mesh() {
        let regulator = node("ENERGY_REGULATOR");
        let connector = node("ENERGY_CONNECTOR");
        let capacitor = node("SMALL_CAPACITOR");
        let root = [12, 70, 0];
        let relay = [6, 70, 0];
        let original_cell = [6, 70, 7];
        let second = [0, 70, 0];
        let distant_cell = [-6, 70, 0];
        let mut active = BTreeMap::from([
            (root, (&regulator, 0)),
            (relay, (&connector, 0)),
            (original_cell, (&capacitor, 38)),
        ]);
        let mut discovery = Discovery::default();
        assert_eq!(
            discovery.discover(&active, 200, |_| true)[0].2,
            [relay, original_cell, root]
        );

        active.insert(second, (&regulator, 0));
        active.insert(distant_cell, (&capacitor, 7));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, root);
        assert_eq!(groups[0].2, [second, relay, original_cell, root]);

        active.remove(&root);
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, second);
        assert_eq!(groups[0].2, [distant_cell, second, relay, original_cell]);
    }

    #[test]
    fn an_older_cargo_manager_keeps_control_and_the_conflicting_manager_extends_the_mesh() {
        let manager = node("CARGO_MANAGER");
        let terminal = node("CARGO_NODE_OUTPUT");
        let older = [29, 70, 0];
        let later = [23, 70, 0];
        let near = [29, 70, 6];
        let far = [17, 70, 0];
        let mut active = BTreeMap::from([(older, (&manager, 0)), (near, (&terminal, 0))]);
        let mut discovery = Discovery::default();
        assert_eq!(
            discovery.discover(&active, 200, |_| true)[0].2,
            [older, near]
        );

        active.insert(later, (&manager, 0));
        active.insert(far, (&terminal, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, older);
        assert_eq!(groups[0].2, [far, later, older, near]);

        active.remove(&older);
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, later);
        assert_eq!(groups[0].2, [far, later]);
    }

    #[test]
    fn a_parked_cargo_manager_resumes_its_tick_counter_and_round_robin_cursor() {
        let manager = node("CARGO_MANAGER");
        let terminal = node("CARGO_NODE_INPUT");
        let older = [33, 70, 0];
        let later = [31, 70, 0];
        let input = [30, 70, 0];
        let mut active = BTreeMap::from([(older, (&manager, 0)), (input, (&terminal, 0))]);
        let mut discovery = Discovery::default();
        assert_eq!(
            discovery.discover(&active, 200, |_| true)[0].2,
            [input, older]
        );
        assert!(!discovery.cargo_due(older, 1));
        discovery.cargo_cursors(older).unwrap().insert(input, 1);

        active.remove(&older);
        active.insert(later, (&manager, 0));
        let groups = discovery.discover(&active, 200, |pos| pos[0].div_euclid(16) != 2);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, older);
        assert_eq!(groups[0].2, [later]);
        assert!(!discovery.cargo_due(later, 0));

        active.insert(older, (&manager, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups[0].0, older);
        assert_eq!(groups[0].2, [input, later, older]);
        assert!(discovery.cargo_due(older, 1));
        assert_eq!(discovery.cargo_cursors(older).unwrap().get(&input), Some(&1));

        assert!(!discovery.cargo_due(older, 1));
        discovery.retire_regulator(older);
        active.remove(&later);
        discovery.discover(&active, 200, |_| true);
        assert!(!discovery.cargo_due(older, 1));
        assert!(discovery.cargo_cursors(older).unwrap().is_empty());
    }

    #[test]
    fn queued_but_unclassified_regulator_positions_already_have_an_owner() {
        let regulator = node("ENERGY_REGULATOR");
        let root = [5, 70, 0];
        let new = [0, 70, 0];
        let mut active = BTreeMap::from([(root, (&regulator, 0))]);
        let mut discovery = Discovery::default();
        assert_eq!(discovery.discover(&active, 1, |_| true)[0].2, [root]);

        active.insert(new, (&regulator, 0));
        let groups = discovery.discover(&active, 1, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, root);
        assert_eq!(groups[0].2, [new, root]);
    }

    #[test]
    fn an_unloaded_regulator_keeps_ownership_without_powering_or_reserving_loaded_members() {
        let regulator = node("ENERGY_REGULATOR");
        let capacitor = node("SMALL_CAPACITOR");
        let older = [33, 70, 0];
        let later = [31, 70, 0];
        let cell = [30, 70, 0];
        let mut active = BTreeMap::from([(older, (&regulator, 0)), (cell, (&capacitor, 42))]);
        let mut discovery = Discovery::default();
        assert_eq!(
            discovery.discover(&active, 200, |_| true)[0].2,
            [cell, older]
        );

        active.remove(&older);
        active.insert(later, (&regulator, 0));
        let groups = discovery.discover(&active, 200, |pos| pos[0].div_euclid(16) != 2);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, older);
        // The scheduler only emits conflicts for this parked owner's loaded roots.
        assert_eq!(groups[0].2, [later]);

        active.insert(older, (&regulator, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, older);
        assert_eq!(groups[0].2, [cell, later, older]);

        active.remove(&older);
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, later);
        assert_eq!(groups[0].2, [cell, later]);
    }

    #[test]
    fn a_split_releases_rebuilt_roots_but_preserves_other_registered_energy_nets() {
        let regulator = node("ENERGY_REGULATOR");
        let connector = node("ENERGY_CONNECTOR");
        let cell = node("SMALL_CAPACITOR");
        let first = [14, 70, 0];
        let second = [0, 70, 0];
        let near_second = [0, 70, 7];
        let bridge = [7, 70, 0];
        let mut active = BTreeMap::from([(first, (&regulator, 0))]);
        let mut discovery = Discovery::default();
        discovery.discover(&active, 200, |_| true);
        active.insert(second, (&regulator, 0));
        assert_eq!(discovery.discover(&active, 200, |_| true).len(), 2);

        active.insert(bridge, (&connector, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, first);

        // The dormant second network keeps discovered positions until it ticks.
        active.insert(near_second, (&regulator, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].2, [second, near_second, bridge, first]);

        active.remove(&bridge);
        active.insert(near_second, (&cell, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].2, [second, near_second]);
        assert_eq!(groups[1].2, [first]);

        active.insert(bridge, (&connector, 0));
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, second);

        // A registration at the same position can replace a regulator between
        // discovery rounds. Its fresh marker must not inherit the old age.
        discovery.retire_regulator(second);
        let groups = discovery.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, first);
    }
}
