// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{LazyLock, RwLock},
};

use crate::recipes::Research;

#[derive(Default)]
struct Rules {
    disabled: bool,
    disabled_topics: BTreeSet<String>,
    costs: BTreeMap<String, i32>,
}

impl Rules {
    fn from_config(section: Option<&toml::Value>) -> Self {
        let mut rules = Self::default();
        let Some(section) = section else { return rules };
        rules.disabled = section.get("enable-researching").and_then(toml::Value::as_bool) == Some(false);
        if let Some(topics) = section.get("slimefun").and_then(toml::Value::as_table) {
            for (id, topic) in topics {
                if topic.get("enabled").and_then(toml::Value::as_bool) == Some(false) {
                    rules.disabled_topics.insert(id.clone());
                } else if let Some(cost) = topic.get("cost").and_then(toml::Value::as_integer)
                    .and_then(|cost| i32::try_from(cost).ok()).filter(|&cost| cost >= 0)
                {
                    rules.costs.insert(id.clone(), cost);
                }
            }
        }
        rules
    }

    fn registered(&self, id: &str) -> bool {
        !self.disabled_topics.contains(id)
    }
}

static RULES: LazyLock<RwLock<Rules>> = LazyLock::new(|| RwLock::new(Rules::default()));

pub(crate) fn configure(section: Option<&toml::Value>) {
    *RULES.write().unwrap() = Rules::from_config(section);
}

pub(crate) fn enabled() -> bool {
    !RULES.read().unwrap().disabled
}

/// Paper removes individually disabled topics from its registry, even when the
/// server-wide switch is off. Other topics stay registered for profile sync.
pub(crate) fn registered(id: &str) -> bool {
    RULES.read().unwrap().registered(id)
}

pub(crate) fn required(id: &str) -> bool {
    let rules = RULES.read().unwrap();
    !rules.disabled && rules.registered(id)
}

pub(crate) fn cost(topic: &Research) -> i32 {
    RULES.read().unwrap().costs.get(topic.id).copied().unwrap_or(topic.cost)
}
