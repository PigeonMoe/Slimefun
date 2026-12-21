// SPDX-License-Identifier: GPL-3.0-only

//! Paper's player command gates. Item configuration can reference these same nodes.
#[cfg(not(feature = "sdk-26-4"))]
use mod_api::{PermissionContexts, PermissionNode, PermissionTarget};
use mod_api::{PlayerRef, ServerHost};

pub(crate) const GUIDE: &str = "slimefun.command.guide";
pub(crate) const SEARCH: &str = "slimefun.command.search";
pub(crate) const OPEN_GUIDE: &str = "slimefun.command.open_guide";
pub(crate) const CHEAT_ITEMS: &str = "slimefun.cheat.items";
pub(crate) const CHEAT_RESEARCHES: &str = "slimefun.cheat.researches";
pub(crate) const STATS_OTHERS: &str = "slimefun.stats.others";
pub(crate) const TIMINGS: &str = "slimefun.command.timings";
pub(crate) const TELEPORTER: &str = "slimefun.command.teleporter";
pub(crate) const VERSIONS: &str = "slimefun.command.versions";
pub(crate) const BACKPACK: &str = "slimefun.command.backpack";
pub(crate) const CHARGE: &str = "slimefun.command.charge";
pub(crate) const DEBUG: &str = "slimefun.command.debug";
pub(crate) const DEBUGGING: &str = "slimefun.debugging";

pub(crate) const NODES: &[&str] = &[
    GUIDE,
    SEARCH,
    OPEN_GUIDE,
    CHEAT_ITEMS,
    CHEAT_RESEARCHES,
    STATS_OTHERS,
    TIMINGS,
    TELEPORTER,
    VERSIONS,
    BACKPACK,
    CHARGE,
    DEBUG,
    DEBUGGING,
];

#[cfg(feature = "sdk-26-4")]
pub(crate) fn allowed(host: &dyn ServerHost, player: PlayerRef, node: &str) -> bool {
    use mod_api::{PermissionNode, PermissionRead, PermissionValue, PermissionValueType};
    if host.player(player.uuid()) != Some(player) {
        return false;
    }
    let node = PermissionNode::new(node, PermissionValueType::Boolean);
    matches!(
        host.permission_query_read(&node, player.uuid(), &[]),
        Ok(PermissionRead {
            value: PermissionValue::Boolean(true),
            ..
        })
    )
}

#[cfg(not(feature = "sdk-26-4"))]
pub(crate) fn allowed(host: &dyn ServerHost, player: PlayerRef, node: &'static str) -> bool {
    matches!(
        PermissionNode::<bool>::new(node).query(
            host,
            PermissionTarget::Online(player),
            &PermissionContexts::default(),
        ),
        Ok(true)
    )
}
