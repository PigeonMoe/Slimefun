// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::HashMap, sync::Mutex};

use mod_api::{
    ActiveEffect, Heightmap, HostBlockStates, LevelRef, LivingRef, PlayerRef, ServerHost,
};

use crate::{
    armor_forge::{BEE_ARMOR, BEE_WINGS},
    guide::Guide,
};

#[derive(Default)]
pub(crate) struct BeeWings(Mutex<HashMap<u128, Glide>>);

struct Glide {
    player: PlayerRef,
    level: LevelRef,
    first_check: i64,
    last_y: f64,
}

impl Glide {
    fn descending(&mut self, level: LevelRef, y: f64) -> bool {
        // A dimension transfer can keep the glide active. The arrival altitude
        // is the first sample in this level, not a dive from the old world's Y.
        if self.level != level {
            self.level = level;
            self.last_y = y;
            return false;
        }
        y < self.last_y
    }
}

impl BeeWings {
    fn equipped(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
        mod_api::ItemPlace::PlayerSlot {
            player: player.uuid(),
            slot: 102,
        }
        .stack(host)
        .is_some_and(|stack| BEE_WINGS.matches(host, &stack))
    }

    pub(crate) fn start(&self, host: &mut dyn ServerHost, uuid: u128, guide: &Guide) {
        self.stop(uuid);
        let Some(player) = host.player(uuid) else {
            return;
        };
        if !Self::equipped(host, player) || guide.refuses_activation(host, player, BEE_WINGS.id()) {
            return;
        }
        if let Some((level, [_, y, _])) = player.level(host).zip(player.entity().position(host))
            && let Some(tick) = level.game_time(host)
        {
            self.0.lock().unwrap().insert(
                uuid,
                Glide {
                    player,
                    level,
                    first_check: tick + 3,
                    last_y: y,
                },
            );
        }
    }

    pub(crate) fn stop(&self, uuid: u128) {
        self.0.lock().unwrap().remove(&uuid);
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub(crate) fn tick(&self, host: &mut dyn ServerHost, level: LevelRef, guide: &Guide) {
        let mut flying = self.0.lock().unwrap();
        if flying.is_empty() {
            return;
        }
        let Some(now) = level.game_time(host) else {
            return;
        };
        let Some(effect) = host.effect_key("minecraft:slow_falling") else {
            return;
        };
        flying.retain(|uuid, glide| {
            let Some(player) = host.player(*uuid) else {
                return false;
            };
            if player != glide.player {
                return false;
            }
            if player.level(host) != Some(level) || now < glide.first_check {
                return true;
            }
            let living = LivingRef::new(player.entity());
            if living.is_gliding(host) != Some(true)
                || living.health(host).is_none_or(|health| health <= 0.0)
                || living.potion_affected(host, effect)
                || !Self::equipped(host, player)
                || !guide
                    .item_permissions
                    .allows_passive(host, player, BEE_WINGS.id(), &BEE_ARMOR)
            {
                return false;
            }
            let Some([_, y, _]) = player.entity().position(host) else {
                return false;
            };
            if glide.descending(level, y) {
                let Some(distance) = surface_distance(host, player) else {
                    return true;
                };
                if in_range(distance, || solid_below(host, level, player)) {
                    guide.tell_use_message(host, player, "bee-suit-slow-fall");
                    let _ = player.entity().reset_fall_distance(host);
                    let active = ActiveEffect::new(effect, 60, 0, true, true, true);
                    let _ = living.add_effect(host, &active);
                } else if distance < 0 {
                    // Paper keeps the previous Y under an overhang when no floor is in range.
                    return true;
                }
            }
            glide.last_y = y;
            true
        });
    }
}

fn surface_distance(host: &dyn ServerHost, player: PlayerRef) -> Option<i32> {
    let [x, y, z] = player.entity().block_position(host)?;
    let heights = host
        .surface_heights(host.dimension(), &[(x, z)], Heightmap::WorldSurface)
        .ok()?;
    // Horizon exposes the first air height. Paper's getHighestBlockYAt returns the block below.
    let surface = heights.into_iter().next().flatten()? - 1;
    Some(y - surface)
}

fn solid_below(host: &dyn ServerHost, level: LevelRef, player: PlayerRef) -> bool {
    let Some([x, y, z]) = player.entity().block_position(host) else {
        return false;
    };
    // BeeWingsTask checks Material.isSolid(), independent of the placed block's properties.
    let states = host.block_states();
    (1..=6).any(|depth| {
        level
            .block(host, [x, y - depth, z])
            .and_then(|material| host.block_state_default(material))
            .and_then(|state| states.blocks_motion(state))
            == Some(true)
    })
}

fn in_range(distance: i32, solid_below: impl FnOnce() -> bool) -> bool {
    if distance < 0 {
        solid_below()
    } else {
        distance <= 4
    }
}

#[cfg(test)]
mod tests {
    use super::{in_range, solid_below};
    use mod_api::{
        __private::{ModPhase, PhaseOwner, parts_installation::block_key},
        Backend, BackendRef, BlockKey, BlockState, BlockStateRecord, EntityRef, Host, LevelRef,
        ServerHost,
        prelude::{
            BlockStatesBackend, BlockStatesHost, EntitiesBackend, LevelsBackend,
            LevelsClientBackend, PlayersHost, TagsHost,
        },
        testing::FakeHost,
    };

    struct Cave {
        floor: i32,
        solid: Option<bool>,
    }
    impl Host for Cave {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(mod_api::__private::parts_installation::backend_ref(self))
        }
    }
    impl Backend for Cave {}
    impl ServerHost for Cave {}
    mod_api::impl_host_areas!(Cave, except(block_states, tags));
    mod_api::impl_server_host_areas!(Cave);
    mod_api::impl_backend_areas!(Cave, except(block_states, entities, levels));

    impl EntitiesBackend for Cave {
        fn entity_block_position(&self, _: EntityRef) -> Option<[i32; 3]> {
            Some([5, -10, -4])
        }
    }
    impl LevelsClientBackend for Cave {}
    impl LevelsBackend for Cave {
        fn level_block(&self, _: LevelRef, [x, y, z]: [i32; 3]) -> Option<BlockKey> {
            assert_eq!([x, z], [5, -4]);
            Some(block_key(u32::from(y == self.floor)))
        }
        fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
            self.block_state_default(self.level_block(level, pos)?)
        }
    }
    impl TagsHost for Cave {
        fn block_in_tag(&self, _: BlockKey, _: &str) -> Option<bool> {
            None
        }
    }
    impl BlockStatesHost for Cave {
        fn block_state_default(&self, block: BlockKey) -> Option<BlockState> {
            Some(BlockStateRecord::new(block, 0).into())
        }
    }
    impl BlockStatesBackend for Cave {
        fn block_state_blocks_motion(&self, state: BlockState) -> Option<bool> {
            if state.block() == block_key(1) {
                self.solid
            } else {
                Some(false)
            }
        }
    }

    #[test]
    fn a_lower_dimension_arrival_is_not_a_dive_but_the_next_descent_is() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut game = FakeHost::new();
        game.join(1, 12);
        let mut glide = super::Glide {
            player: game.player(1).unwrap(),
            level: game.level.level(),
            first_check: 3,
            last_y: 230.0,
        };
        let nether = mod_api::testing::FakeLevel::new("minecraft:the_nether").level();
        assert!(!glide.descending(nether, 64.0));
        assert!(!glide.descending(nether, 64.0));
        assert!(glide.descending(nether, 63.5));
        assert!(!glide.descending(game.level.level(), 20.0));
    }

    #[test]
    fn a_solid_cave_floor_triggers_slow_falling_only_one_to_six_blocks_below() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut game = FakeHost::new();
        game.join(1, 12);
        let player = game.player(1).unwrap();
        let detects =
            |floor, solid| solid_below(&Cave { floor, solid }, game.level.level(), player);
        assert!(detects(-11, Some(true)));
        assert!(detects(-16, Some(true)));
        assert!(!detects(-17, Some(true)));
        assert!(!detects(-10, Some(true)));
        assert!(!detects(-11, Some(false)));
        assert!(!detects(-11, None));
    }

    #[test]
    fn checks_the_world_surface_or_the_floor_below_an_overhang() {
        assert!(in_range(4, || panic!("surface needs no scan")));
        assert!(!in_range(5, || panic!("surface needs no scan")));
        assert!(in_range(-1, || true));
        assert!(!in_range(-1, || false));
    }
}
