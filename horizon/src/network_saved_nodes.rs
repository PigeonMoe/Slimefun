// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use mod_api::{SavedBlock, SavedBlockReadError};

use super::{Component, NETWORK_STATE, Node, Nodes, Position, accepts_carrier};

#[derive(Default)]
pub(super) struct SavedNetworkNodes {
    // A column can be repopulated from its newest saved blocks after invalidation.
    verified: BTreeMap<[i32; 2], BTreeMap<Position, bool>>,
    next: Option<Position>,
}

impl SavedNetworkNodes {
    pub(super) fn forget_column(&mut self, column: [i32; 2]) {
        self.verified.remove(&column);
    }

    pub(super) fn connect<'a>(
        &mut self,
        nodes: &'a Nodes,
        connected: &mut BTreeMap<Position, (&'a Node, u32)>,
        mut budget: u32,
        includes: impl Fn(Component) -> bool,
        mut is_loaded: impl FnMut(Position) -> bool,
        mut read: impl FnMut(Position) -> Result<Option<SavedBlock>, SavedBlockReadError>,
    ) {
        let next = self.next.take().unwrap_or([i32::MIN; 3]);
        let candidates = nodes.range(next..).chain(nodes.range(..next));
        for (&pos, node) in candidates {
            if !includes(node.component) {
                continue;
            }
            let [x, _, z] = pos;
            let column = [x.div_euclid(16), z.div_euclid(16)];
            if is_loaded(pos) {
                self.verified
                    .entry(column)
                    .or_default()
                    .insert(pos, connected.contains_key(&pos));
                continue;
            }
            let verified = self
                .verified
                .get(&column)
                .and_then(|positions| positions.get(&pos));
            match verified {
                Some(true) => {
                    connected.insert(pos, (node, 0));
                }
                Some(false) => {}
                None => {
                    if budget == 0 {
                        self.next.get_or_insert(pos);
                        continue;
                    }
                    budget -= 1;
                    match read(pos) {
                        Ok(saved) => {
                            let matches = saved.is_some_and(|saved| {
                                accepts_carrier(node.component, &saved.block)
                                    && saved.attachment.as_ref().is_some_and(|marker| {
                                        let Some(codec) = &NETWORK_STATE.codec else {
                                            return false;
                                        };
                                        (codec.decode)(marker).is_ok_and(|marker| marker.id == node.id)
                                    })
                            });
                            self.verified
                                .entry(column)
                                .or_default()
                                .insert(pos, matches);
                            if matches {
                                connected.insert(pos, (node, 0));
                            }
                        }
                        Err(SavedBlockReadError::Busy) => {
                            self.next = Some(pos);
                            budget = 0;
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    }
}
