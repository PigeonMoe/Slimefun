// SPDX-License-Identifier: GPL-3.0-only

//! Paper's built-in player permission gates. Item configuration can reference these same nodes.
use mod_api::{PlayerRef, ServerHost};

pub(crate) const GUIDE: &str = "slimefun.command.guide";
pub(crate) const SEARCH: &str = "slimefun.command.search";
pub(crate) const OPEN_GUIDE: &str = "slimefun.command.open_guide";
pub(crate) const CHEAT_ITEMS: &str = "slimefun.cheat.items";
pub(crate) const CHEAT_RESEARCHES: &str = "slimefun.cheat.researches";
pub(crate) const STATS_OTHERS: &str = "slimefun.stats.others";
// Paper's plugin.yml declares this for policy lookups. ProgrammableAndroid
// itself does not check it when the owner uploads from slot 48.
pub(crate) const ANDROID_UPLOAD_SCRIPT: &str = "slimefun.android.upload-script";
pub(crate) const TIMINGS: &str = "slimefun.command.timings";
pub(crate) const TELEPORTER: &str = "slimefun.command.teleporter";
pub(crate) const VERSIONS: &str = "slimefun.command.versions";
pub(crate) const BACKPACK: &str = "slimefun.command.backpack";
pub(crate) const CHARGE: &str = "slimefun.command.charge";
pub(crate) const DEBUG: &str = "slimefun.command.debug";
pub(crate) const CARGO_BYPASS: &str = "slimefun.cargo.bypass";
pub(crate) const GPS_BYPASS: &str = "slimefun.gps.bypass";
pub(crate) const INVENTORY_BYPASS: &str = "slimefun.inventory.bypass";
pub(crate) const ANDROID_BYPASS: &str = "slimefun.android.bypass";
pub(crate) const DEBUGGING: &str = "slimefun.debugging";

pub(crate) const NODES: &[&str] = &[
    GUIDE,
    SEARCH,
    OPEN_GUIDE,
    CHEAT_ITEMS,
    CHEAT_RESEARCHES,
    STATS_OTHERS,
    ANDROID_UPLOAD_SCRIPT,
    TIMINGS,
    TELEPORTER,
    VERSIONS,
    BACKPACK,
    CHARGE,
    DEBUG,
    DEBUGGING,
    ANDROID_BYPASS,
    CARGO_BYPASS,
    GPS_BYPASS,
    INVENTORY_BYPASS,
];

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
