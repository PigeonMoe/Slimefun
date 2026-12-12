// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{ItemStack, LevelRef, ServerHost};

pub(crate) struct FinishedOperation {
    pub(crate) kind: &'static str,
    pub(crate) total_ticks: Option<u32>,
    pub(crate) ingredients: Vec<ItemStack>,
    pub(crate) results: Vec<ItemStack>,
    pub(crate) returns_bucket: bool,
}

impl FinishedOperation {
    pub(crate) fn publish(
        self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: [i32; 3],
        machine: &str,
    ) {
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        let stacks = |items: &[ItemStack]| {
            items
                .iter()
                .filter_map(|stack| crate::item_action::stack_value(host, stack))
                .collect::<Vec<_>>()
        };
        let payload = serde_json::json!({
            "dimension": dimension,
            "position": pos,
            "machine": machine,
            "operation": self.kind,
            "progress": self.total_ticks,
            "total_ticks": self.total_ticks,
            "ingredients": stacks(&self.ingredients),
            "results": stacks(&self.results),
            "returns_bucket": self.returns_bucket,
        });
        let _ = host.publish_mod_event(
            "slimefun:async_machine_operation_finish",
            &payload.to_string(),
        );
    }
}

pub(crate) fn reactor_exploded(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    reactor: &str,
) {
    let Some(dimension) = level.dimension().id(host) else {
        return;
    };
    let payload = serde_json::json!({"dimension": dimension, "position": pos, "reactor": reactor});
    let _ = host.publish_mod_event("slimefun:reactor_explode", &payload.to_string());
}
