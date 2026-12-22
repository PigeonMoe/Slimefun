// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf},
    Backend, BackendMut, BackendMutRef, BackendRef, EntityRef, ItemEntityRef, ItemTossEvent,
    LevelRef, StackWriteError, TransactionSeal,
    prelude::{
        EntitiesBackend, ItemEntitiesBackend, ItemEntitiesBackendMut, ItemsBackendMut, ItemsHost,
        KeysBackend, LevelsBackendMut, MenusServerHost, ModStateHost, ModStateServerHost,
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
    refuse_edit: bool,
    swap_on_open: Option<ItemStack>,
    closed: bool,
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
mod_api::impl_host_areas!(MenuHost, except(items, mod_state, players));
mod_api::impl_server_host_areas!(MenuHost, except(menus, mod_state, players));
mod_api::impl_backend_areas!(MenuHost, except(entities, item_entities, keys));
mod_api::impl_backend_mut_areas!(MenuHost, except(item_entities, items, levels, players));

impl ModStateHost for MenuHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for MenuHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit)
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
}
impl MenusServerHost for MenuHost {
    fn open_menu(
        &mut self,
        uuid: u128,
        _: u8,
        _: Text,
        _: Vec<Option<ItemStack>>,
        _: MenuReplace,
    ) -> Result<Option<i32>, StackWriteError> {
        if let Some(other) = self.swap_on_open.take() {
            self.game
                .players
                .get_mut(uuid)
                .unwrap()
                .slots
                .insert(0, other);
        }
        Ok(Some(42))
    }
    fn close_menu(&mut self, _: u128) {
        self.closed = true;
    }
}
impl KeysBackend for MenuHost {
    fn item_key_id(&self, key: mod_api::ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl ItemsBackendMut for MenuHost {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        self.game.game_stack(place)
    }
    // Match the server's creative hand: it supplies an item without losing it
    // and a different inserted resource goes into inventory, never the hand.
    fn game_extract(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        count: u32,
        _: &Transaction,
    ) -> Result<u32, StackWriteError> {
        Ok(self
            .game_stack(place)
            .filter(|held| resource.matches(held))
            .map_or(0, |held| held.count().min(count)))
    }
    fn game_insert(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        count: u32,
        _: &Transaction,
    ) -> Result<u32, StackWriteError> {
        let ItemPlace::PlayerHand { player, .. } = place else {
            return Ok(0);
        };
        self.game
            .players
            .get_mut(*player)
            .unwrap()
            .given
            .push(resource.to_stack(1).unwrap());
        Ok(count)
    }
    fn game_edit(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        tx: &Transaction,
    ) -> Result<bool, StackWriteError> {
        if self.refuse_edit {
            return Ok(false);
        }
        self.game.game_edit(place, resource, tx)
    }
}

impl PlayersHost for MenuHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for MenuHost {
    fn player_frozen_handover(&self, owner: u128) -> Option<u128> {
        self.game.player_frozen_handover(owner)
    }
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
    fn player_back_mod_menu_slots(
        &mut self,
        _: PlayerRef,
        _: i32,
        _: Vec<MenuSlotPlace>,
    ) -> Result<(), mod_api::MenuSlotBackRefusal> {
        Ok(())
    }
    fn player_tell(&mut self, _: PlayerRef, _: Text) -> Result<bool, mod_api::TextFormError> {
        Ok(true)
    }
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
        refuse_edit: false,
        swap_on_open: None,
        closed: false,
    };
    let toss = ItemTossEvent {
        player: uuid,
        item: ItemEntityRef::new(EntityRef::new(host.game.level.level().epoch(), 99)),
        cancelled: false,
    };
    (host, player, toss)
}

#[test]
fn creative_first_open_binds_each_hand_without_supplying_an_extra_backpack() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let owner = 0x5a71_25ba_9901;
    let (mut host, _, _) = toss_fixture(owner, SMALL_BACKPACK);
    for (hand, slot, kind, size, number) in [
        (Hand::Main, 3, SMALL_BACKPACK, 9, 0),
        (Hand::Off, -106, COOLER, 27, 1),
    ] {
        let mut expected = kind.stack(&host.game, 1).unwrap();
        let player = host.game.players.get_mut(owner).unwrap();
        player.creative = true;
        player.selected_slot = 3;
        player.slots.insert(slot, expected.clone());
        let place = ItemPlace::PlayerHand {
            player: owner,
            hand,
        };
        let id = BackpackId { owner, number };
        host.refuse_edit = true;
        assert!(initialize_held(&mut host, &place, owner, None).is_err());
        assert_eq!(place.stack(&mut host).as_ref(), Some(&expected));
        assert_eq!(load_bag(&mut host, id).unwrap(), None);
        host.refuse_edit = false;
        assert_eq!(
            initialize_held(&mut host, &place, owner, None),
            Ok((id, size))
        );
        assign_item_id(&mut expected, id).unwrap();
        assert_eq!(place.stack(&mut host), Some(expected));
        assert!(host.game.players.get(owner).unwrap().given.is_empty());
        assert!(
            live_bag(&mut host, id, size)
                .unwrap()
                .unwrap()
                .slots
                .is_empty()
        );
    }
}

#[test]
fn opening_a_menu_cannot_bind_a_replacement_backpack_after_close_listeners() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let owner = 0x5a71_25ba_9902;
    let (mut host, player, _) = toss_fixture(owner, RESTORED_BACKPACK);
    let mut heads = Vec::new();
    for _ in 0..2 {
        let id = host
            .transaction(|host, tx| create_record(host, tx, owner, 9, None))
            .unwrap();
        let mut head = RESTORED_BACKPACK.stack(&host.game, 1).unwrap();
        assign_item_id(&mut head, id).unwrap();
        heads.push(head);
    }
    host.game
        .players
        .get_mut(owner)
        .unwrap()
        .slots
        .insert(0, heads[0].clone());
    host.swap_on_open = Some(heads[1].clone());
    let guide = crate::guide::Guide::default();
    assert!(BackpackMenus.use_held(&mut host, player, Hand::Main, &heads[0], &guide));
    assert!(host.closed);
    assert!(host.sounds.is_empty());
    assert!(!VIEWERS.lock().unwrap().contains_key(&owner));
    assert_eq!(host.game.players.get(owner).unwrap().slots[&0], heads[1]);
    host.closed = false;
    assert!(BackpackMenus.use_held(&mut host, player, Hand::Main, &heads[1], &guide));
    assert!(!host.closed);
    assert_eq!(host.sounds, [None]);
    BackpackMenus.logout(owner);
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
