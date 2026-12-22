use mod_api::{Flow, PlayerFallReactionEvent, PlayerFallReactionPostEvent, ServerHost};

const STOMP: u128 = 0x75a1_9d82_8a70_4c3e_bbe8_0432_16c5_b1cd;
const BLOCK_FACES: [[i32; 3]; 19] = [
    [0, 0, -1],
    [1, 0, 0],
    [0, 0, 1],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [1, 0, -1],
    [-1, 0, -1],
    [1, 0, 1],
    [-1, 0, 1],
    [-2, 0, -1],
    [-1, 0, -2],
    [1, 0, -2],
    [2, 0, -1],
    [2, 0, 1],
    [1, 0, 2],
    [-1, 0, 2],
    [-2, 0, 1],
    [0, 0, 0],
];

pub(crate) fn select(
    event: &mut PlayerFallReactionEvent<'_>,
    permissions: &crate::item_permissions::ItemPermissions,
) -> Flow {
    if !crate::armor_forge::stomp_unlocked(event.boots, event.persisted)
        || !permissions
            .allows_reaction(event.actor.0, crate::armor_forge::BOOTS_OF_THE_STOMPER.id())
    {
        return Flow::Continue;
    }
    *event.effect = (
        STOMP,
        Some(("minecraft:entity.zombie.break_wooden_door".into(), 2.0)),
    );
    Flow::Cancel
}

pub(crate) fn apply(host: &mut dyn ServerHost, event: &PlayerFallReactionPostEvent) {
    if event.reaction != STOMP || crate::player_sync::blocked(host, event.player.uuid()) {
        return;
    }
    let player = event.player.entity();
    let Some(level) = player.level(host) else {
        return;
    };
    event.player.set_velocity(host, [0.0, 0.7, 0.0]);
    let [min, max] = event.bounds;
    let min = min.map(|value| value - 4.0);
    let max = max.map(|value| value + 4.0);
    // entities_in already excludes spectators. As in StomperBoots.canPush, collision
    // and gravity gate both effects. PvP rules below gate damage alone.
    for target in level.entities_in(host, min, max).unwrap_or_default() {
        if target == player
            || !host.entity_is_valid(target)
            || target.no_gravity(host) != Some(false)
        {
            continue;
        }
        let Some(living) = host.living(target) else {
            continue;
        };
        if living.health(host).is_none_or(|health| health <= 0.0) {
            continue;
        }
        let other = target
            .known_uuid(host)
            .and_then(|uuid| host.player(uuid))
            .filter(|other| other.entity() == target);
        if other.is_some_and(|other| other.is_collidable(host) != Some(true)) {
            continue;
        }
        let Some(position) = target.position(host) else {
            continue;
        };
        let motion = shockwave(event.origin, position);
        if let Some(other) = other {
            other.set_velocity(host, motion);
        } else {
            target.set_velocity(host, motion);
        }
        if target.allows_player_damage(host, event.player) == Some(true) {
            target.hurt(host, "minecraft:generic", event.damage / 2.0, None, None);
        }
    }
    let [x, y, z] = event.origin.map(|value| value.floor() as i32);
    for [dx, dy, dz] in BLOCK_FACES {
        let pos = [x + dx, y - 1 + dy, z + dz];
        if let Some(material) = level.block(host, pos)
            && let Some(state) = host.block_state_default(material)
        {
            let _ = level.block_break_effect(host, pos, state);
        }
    }
}

fn shockwave(origin: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let delta: [f64; 3] = std::array::from_fn(|axis| target[axis] - origin[axis]);
    let squared: f64 = delta.iter().map(|v| v * v).sum();
    if squared < 0.05 {
        [0.0, 1.0, 0.0]
    } else {
        let distance = squared.sqrt();
        delta.map(|v| v / distance * 1.4)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use mod_api::{
        __private::{
            ModPhase, PhaseOwner,
            game::{BackendMutRefOf, BackendRefOf},
        },
        Backend, BackendMut, BackendMutRef, BackendRef, BlockKey, EntityRef, GameMode, Host,
        LevelRef, LivingRef, PlayerRef,
        prelude::*,
        testing::FakeHost,
    };

    pub(crate) struct Landing {
        pub(crate) game: FakeHost,
        pub(crate) velocities: Vec<(u32, [f64; 3])>,
        pub(crate) hits: Vec<(u32, f32)>,
        pub(crate) food: i32,
        pub(crate) allow_motion: bool,
    }
    impl Landing {
        pub(crate) fn new() -> Self {
            let mut game = FakeHost::new();
            for id in 1..=5 {
                game.join(u128::from(id), id);
            }
            Self {
                game,
                velocities: Vec::new(),
                hits: Vec::new(),
                food: 10,
                allow_motion: true,
            }
        }
    }
    impl Host for Landing {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for Landing {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl Backend for Landing {}
    impl BackendMut for Landing {}
    mod_api::impl_host_areas!(Landing, except(entities, living, players));
    mod_api::impl_server_host_areas!(Landing);
    mod_api::impl_backend_areas!(Landing, except(entities, levels, living, players));
    mod_api::impl_backend_mut_areas!(Landing, except(entities, players));

    impl LevelsClientBackend for Landing {}
    impl LevelsBackend for Landing {
        fn dimension_key_id(&self, _: mod_api::DimensionKey) -> Option<String> {
            Some("minecraft:overworld".into())
        }
        fn level_entities_in(
            &self,
            level: LevelRef,
            _: [f64; 3],
            _: [f64; 3],
        ) -> Option<Vec<EntityRef>> {
            // Spectators are only in the online list. A mob may have no known UUID.
            Some(
                [1, 2, 3, 5, 6, 7, 8, 9]
                    .map(|id| EntityRef::new(level.epoch(), id))
                    .to_vec(),
            )
        }
        fn level_online_players(&self, _: LevelRef) -> Option<Vec<PlayerRef>> {
            (1..=5).map(|uuid| self.player(uuid)).collect()
        }
        fn level_block(&self, _: LevelRef, _: [i32; 3]) -> Option<BlockKey> {
            None
        }
    }
    impl PlayersHost for Landing {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            self.game.player(uuid)
        }
    }
    impl PlayersClientBackend for Landing {}
    impl PlayersBackend for Landing {
        fn player_food(&self, _: PlayerRef) -> Option<mod_api::PlayerFood> {
            Some(
                mod_api::__private::built::PlayerFood {
                    level: self.food,
                    saturation: 0.0,
                    exhaustion: 0.0,
                }
                .into(),
            )
        }
        fn player_game_mode(&self, player: PlayerRef) -> Option<GameMode> {
            Some(if player.uuid() == 4 {
                GameMode::Spectator
            } else {
                GameMode::Survival
            })
        }
        fn player_is_collidable(&self, player: PlayerRef) -> Option<bool> {
            match player.uuid() {
                3 | 4 => Some(false),
                5 => None,
                _ => Some(true),
            }
        }
    }
    impl PlayersBackendMut for Landing {
        fn player_set_velocity(&mut self, player: PlayerRef, velocity: [f64; 3]) -> bool {
            assert_eq!(self.player(player.uuid()), Some(player));
            if self.allow_motion {
                self.velocities.push((player.entity().id(), velocity));
            }
            self.allow_motion
        }
        fn player_set_food_level(&mut self, _: PlayerRef, level: i32) -> bool {
            self.food = level;
            true
        }
        fn player_play_sound(
            &mut self,
            _: PlayerRef,
            _: &str,
            _: mod_api::SoundSource,
            _: f32,
            _: f32,
        ) -> bool {
            true
        }
        fn player_teleport_checked(
            &mut self,
            _: PlayerRef,
            _: &str,
            pos: [f64; 3],
            _: Option<[f32; 2]>,
        ) -> Result<mod_api::PlayerTeleportStatus, mod_api::PlayerTeleportError> {
            assert_eq!(pos, [1.0, 0.5, 0.0]);
            Ok(mod_api::PlayerTeleportStatus::Moved)
        }
    }
    impl LivingHost for Landing {
        fn living(&self, entity: EntityRef) -> Option<LivingRef> {
            Some(LivingRef::new(entity))
        }
    }
    impl LivingClientBackend for Landing {}
    impl LivingBackend for Landing {
        fn living_health(&self, _: LivingRef) -> Option<f32> {
            Some(20.0)
        }
    }
    impl EntitiesHost for Landing {
        fn entity_is_valid(&self, entity: EntityRef) -> bool {
            entity.id() != 7
        }
    }
    impl EntitiesBackend for Landing {
        fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
            Some(self.game.level.level())
        }
        fn entity_known_uuid(&self, entity: EntityRef) -> Option<u128> {
            match entity.id() {
                1..=5 => Some(u128::from(entity.id())),
                10 => Some(3), // A stale UUID match must not move player 3.
                _ => None,
            }
        }
        fn entity_view_vector(&self, _: EntityRef) -> Option<[f64; 3]> {
            Some([0.0, 0.6, 0.8])
        }
        fn entity_block_position(&self, entity: EntityRef) -> Option<[i32; 3]> {
            (entity.id() != 1).then_some([1, 0, 0])
        }
        fn entity_bounding_box(&self, _: EntityRef) -> Option<[[f64; 3]; 2]> {
            Some([[1.0; 3], [2.0; 3]])
        }
        fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
            Some([1.0, 0.0, 0.0])
        }
        fn entity_no_gravity(&self, entity: EntityRef) -> Option<bool> {
            match entity.id() {
                8 => Some(true),
                9 => None,
                _ => Some(false),
            }
        }
    }
    impl EntitiesBackendMut for Landing {
        fn entity_reset_fall_distance(&mut self, _: EntityRef) -> bool {
            true
        }
        fn entity_set_velocity(&mut self, entity: EntityRef, velocity: [f64; 3]) -> bool {
            // Horizon's EntityRef setter rejects players, whose own clients
            // need the motion packet sent by PlayerRef::set_velocity.
            if entity.id() <= 5 {
                return false;
            }
            self.velocities.push((entity.id(), velocity));
            true
        }
        fn entity_allows_player_damage(&mut self, target: EntityRef, _: PlayerRef) -> Option<bool> {
            Some(target.id() != 2)
        }
        fn entity_hurt(
            &mut self,
            target: EntityRef,
            _: &str,
            amount: f32,
            _: Option<EntityRef>,
            _: Option<EntityRef>,
        ) -> Option<bool> {
            self.hits.push((target.id(), amount));
            Some(true)
        }
    }

    #[test]
    fn a_stomp_queued_before_a_transfer_cannot_hit_after_logout() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = Landing::new();
        let player = host.player(1).unwrap();
        crate::player_sync::configure(Some(&toml::from_str("enabled = true").unwrap()));
        crate::player_sync::ready(player, 7);
        let landing = PlayerFallReactionPostEvent {
            player,
            reaction: STOMP,
            origin: [0.0; 3],
            bounds: [[0.0; 3], [1.0; 3]],
            damage: 8.0,
        };
        crate::player_sync::forget(player.uuid());
        apply(&mut host, &landing);
        assert!(host.velocities.is_empty());
        assert!(host.hits.is_empty());
    }

    #[test]
    fn collision_and_gravity_gate_the_whole_stomp_while_pvp_only_gates_damage() {
        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = Landing::new();
        let landing = PlayerFallReactionPostEvent {
            player: host.player(1).unwrap(),
            reaction: STOMP,
            origin: [0.0; 3],
            bounds: [[0.0; 3], [1.0; 3]],
            damage: 8.0,
        };
        apply(&mut host, &landing);
        assert_eq!(
            host.velocities,
            [
                (1, [0.0, 0.7, 0.0]),
                (2, [1.4, 0.0, 0.0]),
                (6, [1.4, 0.0, 0.0])
            ]
        );
        assert_eq!(host.hits, [(6, 4.0)]);
    }

    #[test]
    fn shockwave_is_absolute_and_uses_papers_close_range_cutoff() {
        assert_eq!(shockwave([0.0, 0.0, 0.0], [0.2, 0.0, 0.0]), [0.0, 1.0, 0.0]);
        assert_eq!(
            shockwave([0.0, 0.0, 0.0], [0.25, 0.0, 0.0]),
            [1.4, 0.0, 0.0]
        );
        assert_eq!(
            shockwave([7.0, 2.0, 1.0], [7.0, -1.0, 1.0]),
            [0.0, -1.4, 0.0]
        );
        let angled = shockwave([0.0, 0.0, 0.0], [0.0, 3.0, -4.0]);
        assert!((angled[1] - 0.84).abs() < 1.0e-12);
        assert!((angled[2] + 1.12).abs() < 1.0e-12);
    }
}
