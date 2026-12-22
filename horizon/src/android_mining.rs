// SPDX-License-Identifier: GPL-3.0-only

use std::sync::OnceLock;

use mod_api::{
    BlockUpdateFlags, Flow, HostTransaction, LevelRef, ParticleKey, ParticleOptions, Registrar,
    ServerHost, SoundSource,
};

use crate::{
    android_machine::{self, Position},
    items::Kind,
    network_runtime::has_slimefun_block,
};

const CONNECTED: [[i32; 3]; 4] = [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]];
static SMOKE: OnceLock<ParticleKey> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GeneratorMode {
    Break,
    #[default]
    Keep,
    KeepAndNotify,
}

impl GeneratorMode {
    pub(crate) fn read(section: Option<&toml::Value>) -> Self {
        let flag = |name: &str| section?.get(name)?.as_bool();
        if flag("reduced-block-updates") == Some(false) {
            Self::Break
        } else if flag("trigger-event-for-generators") == Some(true) {
            Self::KeepAndNotify
        } else {
            Self::Keep
        }
    }

    fn at(self, kind: &str, block_at: impl FnMut(Position) -> Option<String>) -> Self {
        if self != Self::Break && infinite_generator(kind, block_at) {
            self
        } else {
            Self::Break
        }
    }

    // Paper calls BlockFormEvent after paying out the drops and ignores its
    // return value. A listener cannot veto or repeat a completed harvest.
    fn after_commit(self, host: &mut dyn ServerHost, payload: &str) {
        if self == Self::KeepAndNotify {
            let _ = host.publish_mod_event("slimefun:android_block_form", payload);
        }
    }
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let _ = SMOKE.set(registrar.particle_key("minecraft:smoke"));
}

pub(crate) fn dig(
    host: &mut dyn ServerHost,
    level: LevelRef,
    from: Position,
    target: Position,
    android: &str,
    owner: u128,
    generators: GeneratorMode,
) -> Flow {
    let Some(old) = level.block_state(host, target) else {
        return Flow::Continue;
    };
    let kind = old.block().id(host);
    let Some(pickaxe) = Kind::Vanilla("minecraft:diamond_pickaxe").stack(host, 1) else {
        return Flow::Continue;
    };
    let Ok(Some(drops)) = level.block_drops(host, target, Some(&pickaxe), None) else {
        return Flow::Continue;
    };
    if unbreakable(&kind) || drops.is_empty() || !level.allow_device_breaking(host, owner, target) {
        return Flow::Continue;
    }
    let Some(dimension) = level.dimension().id(host) else {
        return Flow::Cancel;
    };
    let payload = mine_payload(&dimension, from, target, android, owner, &kind);
    // MinerAndroid checks BlockStorage after AndroidMineEvent. The complete
    // guard also covers placed produce and repaired spawners with their own markers.
    if host.mod_action_cancelled("slimefun:android_mine", &payload)
        || has_slimefun_block(host, level, target)
    {
        return Flow::Cancel;
    }
    if !android_machine::inside_border(host, level, target) {
        return Flow::Continue;
    }
    let mode = generators.at(&kind, |offset| {
        let pos = android_machine::offset(target, offset)?;
        level.block(host, pos).map(|block| block.id(host))
    });
    let harvest = host.transaction(|host, _| {
        let mut machine = android_machine::data(host, level, from).ok_or(())?;
        for stack in drops {
            android_machine::push(host, &mut machine, stack);
        }
        if !android_machine::save(host, from, machine)
            || level.block_state(host, target) != Some(old)
        {
            return Err(());
        }
        if mode == GeneratorMode::Break {
            let air = host.block_state_id("minecraft:air").ok_or(())?;
            if !level
                .set_block(
                    host,
                    target,
                    air,
                    BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
                )
                .map_err(|_| ())?
            {
                return Err(());
            }
        }
        Ok(())
    });
    if harvest.is_ok() {
        let _ = level.block_break_effect(host, target, old);
        if mode != GeneratorMode::Break {
            mode.after_commit(host, &payload);
            generator_effect(host, level, target);
        }
    }
    Flow::Continue
}

fn mine_payload(
    dimension: &str,
    from: Position,
    target: Position,
    android: &str,
    owner: u128,
    block: &str,
) -> String {
    serde_json::json!({
        "dimension": dimension,
        "android": {
            "item": android,
            "position": from,
            "owner": crate::pm_profile::uuid_string(owner),
        },
        "target": {
            "block": block,
            "position": target,
        },
    })
    .to_string()
}

fn generator_effect(host: &mut dyn ServerHost, level: LevelRef, [x, y, z]: Position) {
    let [x, y, z] = [x, y, z].map(f64::from);
    let _ = level.play_sound(
        host,
        "minecraft:block.fire.extinguish",
        [x, y, z],
        SoundSource::Blocks,
        0.075,
        0.8,
    );
    if let Some(&key) = SMOKE.get() {
        level.send_particles(
            host,
            &ParticleOptions::simple(key),
            None,
            [x + 0.5, y + 1.25, z + 0.5],
            [0.5; 3],
            0.015,
            8,
        );
    }
}

fn infinite_generator(kind: &str, mut block_at: impl FnMut(Position) -> Option<String>) -> bool {
    let needs = match kind {
        "minecraft:cobblestone" => &["minecraft:water", "minecraft:lava"][..],
        "minecraft:stone" if block_at([0, 1, 0]).as_deref() == Some("minecraft:lava") => {
            &["minecraft:water"][..]
        }
        "minecraft:basalt" if block_at([0, -1, 0]).as_deref() == Some("minecraft:soul_soil") => {
            &["minecraft:lava", "minecraft:blue_ice"][..]
        }
        _ => return false,
    };
    let sides = CONNECTED.map(block_at);
    needs.iter().all(|required| {
        sides
            .iter()
            .any(|material| material.as_deref() == Some(*required))
    })
}

fn unbreakable(id: &str) -> bool {
    matches!(
        id,
        "minecraft:command_block"
            | "minecraft:chain_command_block"
            | "minecraft:repeating_command_block"
            | "minecraft:bedrock"
            | "minecraft:barrier"
            | "minecraft:nether_portal"
            | "minecraft:end_portal"
            | "minecraft:end_portal_frame"
            | "minecraft:end_gateway"
            | "minecraft:structure_block"
            | "minecraft:structure_void"
            | "minecraft:jigsaw"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miner_generator_switches_match_paper_and_disable_neighbor_reads_when_off() {
        let read = |settings: &str| {
            let config = settings.parse::<toml::Table>().unwrap();
            GeneratorMode::read(config.get("miner-android"))
        };
        assert_eq!(read(""), GeneratorMode::Keep);
        assert_eq!(
            read("[miner-android]\ntrigger-event-for-generators = true"),
            GeneratorMode::KeepAndNotify
        );
        assert_eq!(
            read("[miner-android]\ntrigger-event-for-generators = false"),
            GeneratorMode::Keep
        );
        let off = read(
            "[miner-android]\nreduced-block-updates = false\ntrigger-event-for-generators = true",
        );
        assert_eq!(
            off.at("minecraft:stone", |_| panic!("optimization is disabled")),
            GeneratorMode::Break
        );
        assert_eq!(
            GeneratorMode::KeepAndNotify.at("minecraft:stone", |_| None),
            GeneratorMode::Break
        );
    }

    fn found(kind: &str, area: &[(Position, &str)]) -> bool {
        infinite_generator(kind, |pos| {
            area.iter()
                .find_map(|(at, block)| (*at == pos).then(|| (*block).into()))
        })
    }

    #[test]
    fn miner_uses_paper_generator_geometry_and_unbreakable_tag() {
        assert!(found(
            "minecraft:cobblestone",
            &[
                ([0, 0, -1], "minecraft:water"),
                ([1, 0, 0], "minecraft:lava"),
            ]
        ));
        assert!(!found(
            "minecraft:cobblestone",
            &[
                ([0, 1, 0], "minecraft:water"),
                ([1, 0, 0], "minecraft:lava"),
            ]
        ));
        assert!(found(
            "minecraft:stone",
            &[
                ([0, 0, -1], "minecraft:water"),
                ([0, 1, 0], "minecraft:lava"),
            ]
        ));
        assert!(found(
            "minecraft:basalt",
            &[
                ([0, 0, -1], "minecraft:lava"),
                ([0, -1, 0], "minecraft:soul_soil"),
                ([1, 0, 0], "minecraft:blue_ice"),
            ]
        ));
        assert!(!found(
            "minecraft:basalt",
            &[
                ([0, 0, -1], "minecraft:lava"),
                ([1, 0, 0], "minecraft:blue_ice"),
            ]
        ));
        assert!(unbreakable("minecraft:jigsaw"));
        assert!(unbreakable("minecraft:chain_command_block"));
        assert!(!unbreakable("minecraft:obsidian"));
    }
}
