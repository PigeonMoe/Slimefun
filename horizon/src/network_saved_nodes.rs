// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use mod_api::{SavedBlock, SavedBlockReadError};

use super::{Component, NETWORK_STATE, Node, Nodes, Position, accepts_carrier};

#[derive(Clone, Copy)]
enum Witness {
    Missing,
    Present,
    CargoTerminal(u8),
    // Preserves Paper's ordering until the saved selector can be read.
    // This is never proof of a loaded inventory or a completed cold scan.
    LastLiveChannel(u8),
}

pub(super) fn cargo_member(component: Component) -> bool {
    matches!(
        component,
        Component::CargoConnector | Component::CargoInput | Component::CargoOutput { .. }
    )
}

fn witness(node: &Node, saved: Option<SavedBlock>) -> Witness {
    let Some(saved) = saved.filter(|saved| accepts_carrier(node.component, &saved.block)) else {
        return Witness::Missing;
    };
    let Some(marker) = saved.attachment.and_then(|data| {
        let codec = NETWORK_STATE.codec.as_ref()?;
        (codec.decode)(&data).ok().filter(|data| data.id == node.id)
    }) else {
        return Witness::Missing;
    };
    if matches!(
        node.component,
        Component::CargoInput | Component::CargoOutput { .. }
    ) {
        Witness::CargoTerminal(marker.cargo.map_or(node.channel, |options| options.channel))
    } else {
        Witness::Present
    }
}

#[derive(Default)]
pub(super) struct SavedNetworkNodes {
    // A column can be repopulated from its newest saved blocks after invalidation.
    verified: BTreeMap<[i32; 2], BTreeMap<Position, Witness>>,
    next: Option<Position>,
}

impl SavedNetworkNodes {
    pub(super) fn forget_column(&mut self, column: [i32; 2]) {
        self.verified.remove(&column);
    }

    pub(super) fn forget(&mut self, pos: Position) {
        let column = [pos[0].div_euclid(16), pos[2].div_euclid(16)];
        if let Some(entries) = self.verified.get_mut(&column) {
            entries.remove(&pos);
            if entries.is_empty() {
                self.verified.remove(&column);
            }
        }
    }

    pub(super) fn observe_channels(&mut self, channels: impl IntoIterator<Item = (Position, u8)>) {
        for (pos, channel) in channels {
            let [x, _, z] = pos;
            self.verified
                .entry([x.div_euclid(16), z.div_euclid(16)])
                .or_default()
                .insert(pos, Witness::LastLiveChannel(channel));
        }
    }

    pub(super) fn connect<'a>(
        &mut self,
        nodes: &'a Nodes,
        connected: &mut BTreeMap<Position, (&'a Node, u32)>,
        mut budget: u32,
        includes: impl Fn(Component) -> bool,
        mut is_loaded: impl FnMut(Position) -> bool,
        mut read: impl FnMut(Position) -> Result<Option<SavedBlock>, SavedBlockReadError>,
    ) -> BTreeMap<Position, u8> {
        let mut cold_channels = BTreeMap::new();
        let next = self.next.take().unwrap_or([i32::MIN; 3]);
        let candidates = nodes.range(next..).chain(nodes.range(..next));
        for (&pos, node) in candidates {
            if !includes(node.component) {
                continue;
            }
            let [x, _, z] = pos;
            let column = [x.div_euclid(16), z.div_euclid(16)];
            if is_loaded(pos) {
                if matches!(
                    node.component,
                    Component::CargoInput | Component::CargoOutput { .. }
                ) {
                    // Only terminals with a valid current marker are remembered
                    // by observe_channels after this scan.
                    if let Some(entries) = self.verified.get_mut(&column) {
                        entries.remove(&pos);
                    }
                } else {
                    let state = if connected.contains_key(&pos) {
                        Witness::Present
                    } else {
                        Witness::Missing
                    };
                    self.verified.entry(column).or_default().insert(pos, state);
                }
                continue;
            }
            let verified = self
                .verified
                .get(&column)
                .and_then(|positions| positions.get(&pos))
                .copied();
            let state = match verified {
                Some(state) if !matches!(state, Witness::LastLiveChannel(_)) => state,
                pending => {
                    let saved = if budget == 0 {
                        Err(SavedBlockReadError::Busy)
                    } else {
                        budget -= 1;
                        read(pos)
                    };
                    match saved {
                        Ok(saved) => {
                            let state = witness(node, saved);
                            self.verified.entry(column).or_default().insert(pos, state);
                            state
                        }
                        Err(SavedBlockReadError::Busy) => {
                            self.next.get_or_insert(pos);
                            budget = 0;
                            let Some(last) = pending else { continue };
                            last
                        }
                        Err(_) => {
                            if let Some(entries) = self.verified.get_mut(&column) {
                                entries.remove(&pos);
                            }
                            continue;
                        }
                    }
                }
            };
            if let Witness::CargoTerminal(channel) | Witness::LastLiveChannel(channel) = state {
                cold_channels.insert(pos, channel);
            }
            if !matches!(state, Witness::Missing) {
                connected.insert(pos, (node, 0));
            }
        }
        cold_channels
    }
}
