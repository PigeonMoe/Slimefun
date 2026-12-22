// SPDX-License-Identifier: GPL-3.0-only

//! Paper's BlockListener returns placed devices independently of the tool.
//! Horizon asks whether to harvest *after* removal. Keep the marker decision
//! across just that removal so the ordinary drop and inventory hooks still run.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use mod_api::{
    BlockPart, BlockState, CanHarvestBlockEvent, HostSide, LevelRef, OnDestroyedByPlayerEvent,
    PlayerDestroyedBlockEvent, PlayerRef, Registrar, ServerHost,
};

use crate::{block_events, crucible, hologram_projector, network_runtime, rainbow};

#[derive(Clone, Default)]
pub(crate) struct Harvest(Arc<Mutex<BTreeMap<u32, Removal>>>);

struct Removal {
    player: PlayerRef,
    level: LevelRef,
    pos: [i32; 3],
    state: BlockState,
    removed: bool,
}

impl Harvest {
    pub(crate) fn register(&self, registrar: &mut dyn Registrar) {
        // The dispenser also carries placers and pedestals, and the enchanting
        // table carries altars. Spawners have their own containment pickaxe rule.
        let carriers = network_runtime::PLACEMENT_CARRIERS
            .iter()
            .chain(network_runtime::PLAIN_CARRIERS)
            .chain(crucible::CARRIERS)
            .copied()
            .chain([hologram_projector::CARRIER])
            .map(str::to_owned)
            .chain(rainbow::carriers())
            .collect::<BTreeSet<_>>();
        for carrier in carriers {
            let block = registrar.block_key(&carrier);
            registrar.block_part(block, self.clone());
            #[cfg(test)]
            crate::block_harvest_tests::registered(&carrier, self.clone());
        }
    }

    pub(crate) fn removed(&self, host: &dyn ServerHost, event: &PlayerDestroyedBlockEvent) {
        let Some(player) = host.players().acting_player() else {
            return;
        };
        let level = player.level(host);
        if let Some(entry) = self.0.lock().unwrap().get_mut(&player.entity().id()) {
            entry.removed = entry.player == player
                && Some(entry.level) == level
                && entry.pos == event.pos
                && entry.state == event.state;
        }
    }

    pub(crate) fn clear_level(&self, level: LevelRef) {
        self.0
            .lock()
            .unwrap()
            .retain(|_, entry| entry.level != level);
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

#[mod_api::horizon_part]
impl BlockPart for Harvest {
    fn on_destroyed_by_player(
        &self,
        host: &mut dyn ServerHost,
        event: &mut OnDestroyedByPlayerEvent<'_>,
    ) -> Option<bool> {
        let player = host.players().acting_player()?;
        let key = player.entity().id();
        self.0.lock().unwrap().remove(&key);
        if event.will_harvest
            || event.player != player.uuid()
            || player.is_creative(host) != Some(false)
        {
            return None;
        }
        let level = player.level(host)?;
        if level.block_state(host, event.pos)? != event.state {
            return None;
        }
        block_events::placed_id(host, level, event.pos)?;
        self.0.lock().unwrap().insert(
            key,
            Removal {
                player,
                level,
                pos: event.pos,
                state: event.state,
                removed: false,
            },
        );
        // Allow other parts to refuse or replace the removal.
        None
    }

    fn can_harvest_block(&self, host: HostSide<'_>, event: &mut CanHarvestBlockEvent) {
        let HostSide::Server(host) = host else { return };
        // Progress queries can ask the same hook before a break is complete.
        let entry = {
            let mut pending = self.0.lock().unwrap();
            let Some(entry) = pending.get(&event.player) else {
                return;
            };
            if !entry.removed || entry.pos != event.pos || entry.state != event.state {
                return;
            }
            pending.remove(&event.player).unwrap()
        };
        if host.players().acting_player() == Some(entry.player)
            && entry.player.level(host) == Some(entry.level)
        {
            // Global player_harvest_check, block_drops and the world's drop
            // rule still decide whether anything actually reaches the world.
            event.can_harvest = true;
        }
    }
}
