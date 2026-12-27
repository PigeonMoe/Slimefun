// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::{backpacks::Backpack, items::GOLDEN_APPLE_JUICE, pm_profile::SECTION};
use mod_api::{
    __private::{
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::effect_key,
    },
    Backend, BackendMut, BackendMutRef, BackendRef, Compound, Identifier, Transaction,
    TransactionSeal, TransferProfileReadError,
    prelude::*,
    testing::FakeHost,
};

#[derive(Clone, Copy)]
enum Close {
    Commit,
    Veto,
    Rejoin,
    NewGeneration,
}

struct FeedHost {
    game: FakeHost,
    close: Close,
    rewards: Vec<&'static str>,
}

impl Host for FeedHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for FeedHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for FeedHost {}
impl BackendMut for FeedHost {}
mod_api::impl_host_areas!(FeedHost, except(items, keys, mod_state, players));
mod_api::impl_server_host_areas!(FeedHost, except(mod_state, players));
mod_api::impl_backend_areas!(FeedHost, except(keys, living));
mod_api::impl_backend_mut_areas!(FeedHost, except(living, players));

impl KeysBackend for FeedHost {
    fn item_key_id(&self, key: mod_api::ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl KeysHost for FeedHost {
    fn effect_key(&self, id: &str) -> Option<mod_api::EffectKey> {
        assert_eq!(id, "minecraft:absorption");
        Some(effect_key(1))
    }
}
impl ItemsHost for FeedHost {
    fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
        self.game.item_key(id)
    }
}
impl PlayersHost for FeedHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl PlayersServerHost for FeedHost {
    fn player_frozen_handover(&self, owner: u128) -> Option<u128> {
        self.game.player_frozen_handover(owner)
    }
    fn player_saved_true_flags(
        &self,
        owner: u128,
        keys: &[Identifier],
    ) -> Result<Option<Vec<Identifier>>, mod_api::PlayerFlagReadError> {
        self.game.player_saved_true_flags(owner, keys)
    }
    fn player_transfer_profile_generation(
        &self,
        owner: u128,
        id: &Identifier,
    ) -> Result<Option<u128>, TransferProfileReadError> {
        self.game.player_transfer_profile_generation(owner, id)
    }
    fn player_transfer_profile_entries(
        &self,
        owner: u128,
        id: &Identifier,
        generation: u128,
        key: &str,
    ) -> Result<Compound, TransferProfileReadError> {
        assert_eq!(key, "7");
        self.game
            .player_transfer_profile_entries(owner, id, generation, key)
    }
    fn player_update_transfer_profile_entries(
        &mut self,
        owner: u128,
        id: &Identifier,
        generation: u128,
        entries: Compound,
    ) -> Result<(), TransferProfileReadError> {
        self.game
            .player_update_transfer_profile_entries(owner, id, generation, entries)
    }
}
impl ModStateHost for FeedHost {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.game.attachments
    }
}
impl ModStateServerHost for FeedHost {
    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        // A rejected menu_slot_changed write aborts the root after its closure returned Ok.
        self.game
            .transaction_close(seal, commit && !matches!(self.close, Close::Veto));
        match self.close {
            Close::Rejoin => self.game.players.get_mut(1).unwrap().entity += 1,
            Close::NewGeneration => {
                self.game
                    .transfer_profiles
                    .insert((1, SECTION.clone()), (10, Vec::new()));
            }
            _ => {}
        }
    }
    fn edit_mod_action(&mut self, topic: &str, _: &str, proposed: &str) -> Option<String> {
        assert_eq!(topic, "slimefun:cooler_feed_player");
        Some(proposed.into())
    }
}
impl LivingClientBackend for FeedHost {}
impl LivingBackend for FeedHost {
    fn living_health(&self, _: LivingRef) -> Option<f32> {
        Some(20.0)
    }
}
impl LivingBackendMut for FeedHost {
    fn living_add_effect(&mut self, _: LivingRef, _: &ActiveEffect) -> bool {
        self.rewards.push("effect");
        true
    }
}
impl PlayersClientBackendMut for FeedHost {}
impl PlayersBackendMut for FeedHost {
    fn player_set_saturation(&mut self, _: PlayerRef, amount: f32) -> bool {
        assert_eq!(amount, 6.0);
        self.rewards.push("saturation");
        true
    }
    fn player_play_sound(
        &mut self,
        _: PlayerRef,
        sound: &str,
        _: SoundSource,
        _: f32,
        _: f32,
    ) -> bool {
        assert_eq!(sound, "minecraft:entity.generic.drink");
        self.rewards.push("sound");
        true
    }
}

fn pending(generation: Option<u128>, close: Close) -> (FeedHost, PendingDrink) {
    let mut game = super::tests::fixture();
    game.join(1, 17);
    let id = BackpackId {
        owner: if generation.is_some() { 1 } else { 2 },
        number: 7,
    };
    if let Some(generation) = generation {
        game.transfer_profiles
            .insert((1, SECTION.clone()), (generation, Vec::new()));
    }
    let mut cooler = COOLER.stack(&game, 1).unwrap();
    crate::backpacks::assign_item_id(&mut cooler, id).unwrap();
    let pending = PendingDrink {
        player: game.player(1).unwrap(),
        id,
        generation,
        cooler,
    };
    let record = Backpack {
        size: SIZE,
        slots: BTreeMap::from([(4, GOLDEN_APPLE_JUICE.stack(&game, 1).unwrap())]),
        paper: false,
    }
    .to_nbt(&game)
    .unwrap();
    game.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, record))
        .unwrap();
    (
        FeedHost {
            game,
            close,
            rewards: Vec::new(),
        },
        pending,
    )
}

#[test]
fn cooler_root_veto_keeps_the_juice_and_grants_no_rewards() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for generation in [Some(9), None] {
        let (mut host, pending) = pending(generation, Close::Veto);
        let before = live_bag(&mut host, pending.id, SIZE).unwrap().unwrap();
        let result = drink(&mut host, &pending);
        assert_eq!(live_bag(&mut host, pending.id, SIZE).unwrap(), Some(before));
        assert_eq!((result, &host.rewards), (Ok(false), &vec![]));

        // No open menu is needed for a normal feed, including a borrowed local cooler.
        host.close = Close::Commit;
        assert_eq!(drink(&mut host, &pending), Ok(true));
        assert!(
            live_bag(&mut host, pending.id, SIZE)
                .unwrap()
                .unwrap()
                .slots
                .is_empty()
        );
        assert_eq!(drink(&mut host, &pending), Ok(false));
        assert_eq!(host.rewards, ["effect", "saturation", "sound"]);
    }
}

#[test]
fn cooler_rechecks_the_session_and_generation_after_the_root_closes() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for close in [Close::Rejoin, Close::NewGeneration] {
        let (mut host, pending) = pending(Some(9), close);
        assert_eq!(drink(&mut host, &pending), Ok(false));
        assert!(host.rewards.is_empty());
    }
}

#[test]
fn cooler_does_not_consume_inside_an_uncommitted_outer_transaction() {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, pending) = pending(Some(9), Close::Commit);
    host.transaction(|host, _| {
        assert_eq!(drink(host, &pending), Ok(false));
        Ok::<_, ()>(())
    })
    .unwrap();
    assert!(host.rewards.is_empty());
    assert!(
        live_bag(&mut host, pending.id, SIZE)
            .unwrap()
            .unwrap()
            .slots
            .contains_key(&4)
    );
}
