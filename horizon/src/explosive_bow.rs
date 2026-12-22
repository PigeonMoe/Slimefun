// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    EntityRef, GameMode, LevelRef, ParticleKey, ParticleOptions, PlayerRef, ServerHost, SoundSource,
};

#[derive(Clone, Copy)]
pub(super) struct Blast {
    pub level: LevelRef,
    pub projectile: u32,
    pub owner: u32,
    pub victim: u32,
    pub origin: [f64; 3],
    pub damage: f32,
}

impl Blast {
    pub(super) fn apply(
        self,
        host: &mut dyn ServerHost,
        range: i32,
        particle: Option<ParticleKey>,
    ) {
        if let Some(particle) = particle {
            let _ = self.level.send_particles(
                host,
                &ParticleOptions::simple(particle),
                None,
                self.origin,
                [0.0; 3],
                0.0,
                1,
            );
        }
        let _ = self.level.play_sound(
            host,
            "minecraft:entity.generic.explode",
            self.origin,
            SoundSource::Players,
            1.0,
            1.0,
        );
        let Some(owner) = host.entity(self.owner) else {
            return;
        };
        let Some(player) = owner
            .uuid(host)
            .and_then(|uuid| host.player(uuid))
            .filter(|player| player.entity() == owner)
        else {
            return;
        };

        let radius = f64::from(range);
        let min = self.origin.map(|axis| axis - radius);
        let max = self.origin.map(|axis| axis + radius);
        let mut targets = self.level.entities_in(host, min, max).unwrap_or_default();
        // Paper's nearby-entity query also sees spectators.
        targets.extend(
            self.level
                .online_players(host)
                .unwrap_or_default()
                .into_iter()
                .filter(|player| player.game_mode(host) == Some(GameMode::Spectator))
                .map(|player| player.entity())
                .filter(|entity| {
                    entity.bounding_box(host).is_some_and(|[lo, hi]| {
                        (0..3).all(|axis| min[axis] < hi[axis] && max[axis] > lo[axis])
                    })
                }),
        );
        for target in targets {
            if target.id() == self.victim
                || target
                    .kind(host)
                    .is_some_and(|kind| kind.id(host) == "minecraft:armor_stand")
                || host
                    .living(target)
                    .and_then(|living| living.health(host))
                    .is_none_or(|health| health <= 0.0)
            {
                continue;
            }
            let Some(position) = target.position(host) else {
                continue;
            };
            hit(
                host,
                player,
                target,
                splash(self.origin, position, range, self.damage),
            );
        }
    }
}

fn hit(
    host: &mut dyn ServerHost,
    shooter: PlayerRef,
    target: EntityRef,
    (amount, knockback): (f32, [f64; 3]),
) {
    // The shooter's protection check gates both effects. Entity.push adds to
    // existing motion and sends a player's client its own motion packet.
    if target.allows_player_damage(host, shooter) == Some(true) {
        let _ = target.push(host, knockback);
        let _ = target.hurt(host, "minecraft:generic", amount, None, None);
    }
}

fn splash(origin: [f64; 3], target: [f64; 3], range: i32, damage: f32) -> (f32, [f64; 3]) {
    let [x, y, z] = std::array::from_fn(|axis| target[axis] - origin[axis]);
    let distance_squared = x * x + (y + 0.75) * (y + 0.75) + z * z;
    let denominator = f64::from(2_i32.wrapping_mul(range).wrapping_mul(range));
    let amount = f64::from(damage) * (1.0 - distance_squared / denominator);
    let scale = 2.0 / (x * x + 0.75 * 0.75 + z * z).sqrt();
    (amount as f32, [x * scale, 0.75 * scale, z * scale])
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        __private::game::BackendMutRefOf,
        Backend, BackendMut, BackendMutRef, Host,
        prelude::{EntitiesBackendMut, PlayersHost},
        testing::FakeHost,
    };

    #[derive(Default)]
    struct Targets {
        pushes: Vec<(u32, [f64; 3])>,
        hits: Vec<(u32, f32)>,
    }
    impl Host for Targets {}
    impl ServerHost for Targets {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl Backend for Targets {}
    impl BackendMut for Targets {}
    mod_api::impl_host_areas!(Targets);
    mod_api::impl_server_host_areas!(Targets);
    mod_api::impl_backend_areas!(Targets);
    mod_api::impl_backend_mut_areas!(Targets, except(entities));
    impl EntitiesBackendMut for Targets {
        fn entity_allows_player_damage(
            &mut self,
            target: EntityRef,
            shooter: PlayerRef,
        ) -> Option<bool> {
            assert_eq!(shooter.uuid(), 1);
            match target.id() {
                2 | 3 => Some(true),
                4 => Some(false),
                _ => None,
            }
        }
        fn entity_push(&mut self, target: EntityRef, delta: [f64; 3]) -> bool {
            self.pushes.push((target.id(), delta));
            true
        }
        fn entity_hurt(
            &mut self,
            target: EntityRef,
            damage: &str,
            amount: f32,
            direct: Option<EntityRef>,
            source: Option<EntityRef>,
        ) -> Option<bool> {
            assert_eq!((damage, direct, source), ("minecraft:generic", None, None));
            self.hits.push((target.id(), amount));
            Some(true)
        }
    }

    #[test]
    fn splash_adds_motion_to_players_and_mobs_only_when_the_shooter_can_damage_them() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut game = FakeHost::new();
        for id in [1, 2, 4] {
            game.join(u128::from(id), id);
        }
        let shooter = game.player(1).unwrap();
        let epoch = game.level.level().epoch();
        let mut host = Targets::default();
        let effect = splash([0.0; 3], [1.0, 0.0, 0.0], 3, 9.0);
        for target in [
            game.player(2).unwrap().entity(),
            EntityRef::new(epoch, 3),
            game.player(4).unwrap().entity(),
            EntityRef::new(epoch, 5),
        ] {
            hit(&mut host, shooter, target, effect);
        }
        assert_eq!(host.pushes, [(2, effect.1), (3, effect.1)]);
        assert_eq!(host.hits, [(2, effect.0), (3, effect.0)]);
    }

    #[test]
    fn paper_uses_height_for_damage_and_fixed_lift_for_additive_knockback() {
        let origin = [0.0, 64.0, 0.0];
        let (level, push) = splash(origin, [1.0, 64.0, 0.0], 3, 9.0);
        assert_eq!(level, 8.21875);
        for (actual, expected) in push.into_iter().zip([1.6, 1.2, 0.0]) {
            assert!((actual - expected).abs() < 1.0e-12);
        }
        let (above, raised) = splash(origin, [1.0, 66.0, 0.0], 3, 9.0);
        assert_eq!(above, 4.71875);
        assert_eq!(raised, push);
        let (corner, _) = splash(origin, [3.0, 67.0, 3.0], 3, 9.0);
        assert_eq!(corner, -7.03125);
    }
}
