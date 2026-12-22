// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf},
    Backend, BackendMut, BackendMutRef, BackendRef, EntityRef, ItemEntityRef, ItemTossEvent,
    LevelRef,
    prelude::{
        EntitiesBackend, ItemEntitiesBackend, ItemEntitiesBackendMut, ItemsHost, LevelsBackendMut,
        PlayersBackendMut, PlayersHost, PlayersServerHost,
    },
    testing::FakeHost,
};

struct MenuHost {
    game: FakeHost,
    stack: Option<ItemStack>,
    can_return: bool,
    requests: Vec<ItemEntityRef>,
    sounds: Vec<Option<u128>>,
}

impl Host for MenuHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}

impl ServerHost for MenuHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}

impl Backend for MenuHost {}
impl BackendMut for MenuHost {}
mod_api::impl_host_areas!(MenuHost, except(items, players));
mod_api::impl_server_host_areas!(MenuHost, except(players));
mod_api::impl_backend_areas!(MenuHost, except(entities, item_entities));
mod_api::impl_backend_mut_areas!(MenuHost, except(item_entities, levels, players));

impl PlayersHost for MenuHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for MenuHost {
    fn player_transfer_profile_generation(
        &self,
        owner: u128,
        id: &Identifier,
    ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
        self.game.player_transfer_profile_generation(owner, id)
    }
}
impl ItemsHost for MenuHost {
    fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
        self.game.item_key(id)
    }
}
impl EntitiesBackend for MenuHost {
    fn entity_level(&self, _: EntityRef) -> Option<LevelRef> {
        Some(self.game.level.level())
    }
    fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
        Some([1.5, 64.0, 2.5])
    }
}
impl ItemEntitiesBackend for MenuHost {
    fn item_entity_stack(&self, _: ItemEntityRef) -> Option<ItemStack> {
        self.stack.clone()
    }
}
impl ItemEntitiesBackendMut for MenuHost {
    fn item_entity_return_on_cancel(&mut self, item: ItemEntityRef) -> bool {
        self.requests.push(item);
        self.can_return
    }
}
impl LevelsBackendMut for MenuHost {
    fn level_play_sound(
        &mut self,
        level: LevelRef,
        sound: &str,
        at: [f64; 3],
        source: SoundSource,
        volume: f32,
        pitch: f32,
    ) -> bool {
        assert_eq!(level, self.game.level.level());
        assert_eq!(at, [1.5, 64.0, 2.5]);
        assert_eq!(sound, "minecraft:entity.horse.armor");
        assert_eq!((source, volume, pitch), (SoundSource::Players, 1.0, 1.0));
        self.sounds.push(None);
        true
    }
}
impl PlayersBackendMut for MenuHost {
    fn player_play_sound(
        &mut self,
        player: PlayerRef,
        sound: &str,
        source: SoundSource,
        volume: f32,
        pitch: f32,
    ) -> bool {
        assert_eq!(sound, "minecraft:entity.horse.armor");
        assert_eq!((source, volume, pitch), (SoundSource::Players, 1.0, 1.0));
        self.sounds.push(Some(player.uuid()));
        true
    }
}

fn toss_fixture(uuid: u128, kind: Kind) -> (MenuHost, PlayerRef, ItemTossEvent) {
    let mut game = FakeHost::new();
    game.registries
        .resolve_items(
            [
                "minecraft:player_head",
                "minecraft:shulker_box",
                "minecraft:stone",
            ]
            .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    game.join(uuid, 12);
    let player = game.player(uuid).unwrap();
    let host = MenuHost {
        stack: Some(kind.stack(&game, 1).unwrap()),
        game,
        can_return: true,
        requests: Vec::new(),
        sounds: Vec::new(),
    };
    let toss = ItemTossEvent {
        player: uuid,
        item: ItemEntityRef::new(EntityRef::new(host.game.level.level().epoch(), 99)),
        cancelled: false,
    };
    (host, player, toss)
}

#[test]
fn strict_sync_returns_a_blocked_toss_even_without_a_backpack_menu() {
    use crate::{player_sync, pm_profile};
    use mod_api::{Flow, Hooks};

    if !player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = crate::Slimefun::default();
    let (mut host, player, mut toss) = toss_fixture(42, Kind::Vanilla("minecraft:stone"));
    let key = (player.uuid(), (*pm_profile::SECTION).clone());
    host.game
        .transfer_profiles
        .insert(key.clone(), (5, Vec::new()));
    let config = toml::Value::Table("enabled = true".parse().unwrap());
    player_sync::configure(Some(&config));
    assert_eq!(plugin.item_toss(&mut host, &mut toss), Flow::Cancel);
    assert_eq!(host.requests, [toss.item]);

    player_sync::ready(player, 5);
    assert_eq!(plugin.item_toss(&mut host, &mut toss), Flow::Continue);
    assert_eq!(host.requests, [toss.item]);

    host.game.transfer_profiles.insert(key, (6, Vec::new()));
    assert_eq!(plugin.item_toss(&mut host, &mut toss), Flow::Cancel);
    assert_eq!(host.requests, [toss.item; 2]);
    player_sync::configure(None);
}

#[test]
fn only_active_backpack_views_return_tosses_and_play_the_paper_sounds_once() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let uuid = 0x5a71_25ba_0099;
    let (mut host, player, toss) = toss_fixture(uuid, SMALL_BACKPACK);
    let view = OpenBackpack {
        id: BackpackId {
            owner: uuid,
            number: 3,
        },
        window: 42,
        generation: None,
    };
    let menus = BackpackMenus;
    assert!(!menus.cancel_toss(&mut host, &toss));
    menus.opened(&mut host, player, view);
    menus.closed(&mut host, &MenuClosedEvent { uuid, window: 41 });
    assert_eq!(host.sounds, [None]);
    for kind in [
        special::ENDER_BACKPACK,
        Kind::Vanilla("minecraft:shulker_box"),
        Kind::Vanilla("minecraft:player_head"),
    ] {
        host.stack = kind.stack(&host.game, 1);
        assert!(!menus.cancel_toss(&mut host, &toss));
    }
    assert!(host.requests.is_empty());
    for kind in [
        SMALL_BACKPACK,
        COOLER,
        special::BOUND_BACKPACK,
        RESTORED_BACKPACK,
    ] {
        host.stack = kind.stack(&host.game, 1);
        assert!(menus.cancel_toss(&mut host, &toss));
    }
    assert_eq!(host.requests, [toss.item; 4]);
    host.can_return = false;
    assert!(!menus.cancel_toss(&mut host, &toss));
    assert_eq!(host.requests, [toss.item; 5]);
    host.can_return = true;
    for _ in 0..2 {
        menus.closed(&mut host, &MenuClosedEvent { uuid, window: 42 });
    }
    assert_eq!(host.sounds, [None, Some(uuid)]);
    assert!(!menus.cancel_toss(&mut host, &toss));
    menus.opened(&mut host, player, view);
    menus.logout(uuid);
    assert!(!menus.cancel_toss(&mut host, &toss));
    assert_eq!(host.requests, [toss.item; 5]);
}
