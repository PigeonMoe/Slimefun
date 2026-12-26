// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::{factory::charging_bench, multi_tool::STEEL_MULTI_TOOL};
use mod_api::Text;

use mod_api::{
    __private::game::{BackendMutRefOf, BackendRefOf},
    BackendMutRef, BackendRef, ConfigEntry, ConfigFileError, ConfigFiles, ConfigPath, ConfigStat,
    Host, PlayerDataRefusal, StackWriteError, TextFormError, Transaction, TransactionSeal,
    prelude::{
        ConfigServerHost, EntitiesBackend, ItemsBackendMut, ItemsHost, KeysBackend,
        ModStateServerHost, PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersHost,
        PlayersServerHost,
    },
    testing::{FakeHost, FakeJournal},
};

const DONOR: u128 = 21;
const RECIPIENT: u128 = 22;
const INITIAL: &str = "slimefun:tome_of_knowledge_sharing";
const GRIND_STONE: &str = "slimefun:grind_stone";
const TABLE_SAW: &str = "slimefun:table_saw";

type PlayerState = (Option<ItemStack>, Compound);

struct TomeHost {
    identity: FakeHost,
    state: PlayerState,
    journal: FakeJournal<PlayerState>,
    donor: Result<Option<Vec<Identifier>>, PlayerFlagReadError>,
    legacy: Option<String>,
    mode: GameMode,
    hand: Hand,
    sneaking: bool,
    deny_data_write: bool,
    veto: Option<&'static str>,
    messages: Vec<String>,
}

impl Host for TomeHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for TomeHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
mod_api::impl_host_areas!(TomeHost, except(items, players));
mod_api::impl_server_host_areas!(TomeHost, except(mod_state, config, players));
mod_api::impl_backend_areas!(TomeHost, except(entities, keys, players));
mod_api::impl_backend_mut_areas!(TomeHost, except(items, players));
impl mod_api::Backend for TomeHost {}
impl mod_api::BackendMut for TomeHost {}
impl PlayersClientBackend for TomeHost {}

impl ItemsHost for TomeHost {
    fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
        self.identity.item_key(id)
    }
}
impl KeysBackend for TomeHost {
    fn item_key_id(&self, key: mod_api::ItemKey) -> String {
        self.identity.item_key_id(key)
    }
}
impl EntitiesBackend for TomeHost {
    fn entity_is_shift_key_down(&self, _: mod_api::EntityRef) -> Option<bool> {
        Some(self.sneaking)
    }
}
impl PlayersHost for TomeHost {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.identity.player(uuid)
    }
}
impl PlayersServerHost for TomeHost {
    fn player_transfer_profile_generation(
        &self,
        owner: u128,
        id: &Identifier,
    ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
        self.identity.player_transfer_profile_generation(owner, id)
    }

    fn player_saved_true_flags(
        &self,
        uuid: u128,
        keys: &[Identifier],
    ) -> Result<Option<Vec<Identifier>>, PlayerFlagReadError> {
        assert_eq!(uuid, DONOR);
        assert!(keys.contains(&Identifier::parse(GRIND_STONE).unwrap()));
        self.donor.clone()
    }
}
impl PlayersBackend for TomeHost {
    fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
        Some(self.mode)
    }

    fn player_name(&self, player: PlayerRef) -> Option<String> {
        player.name(&self.identity)
    }

    fn player_client_language(&self, _: PlayerRef) -> Option<String> {
        Some("fr_fr".into())
    }

    fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
        None
    }

    fn player_selected_slot(&self, _: PlayerRef) -> Option<usize> {
        Some(3)
    }

    fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
        Some(self.state.1.clone())
    }
}
impl PlayersBackendMut for TomeHost {
    fn player_set_inventory_slot(
        &mut self,
        _: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        assert_eq!(slot, if self.hand == Hand::Off { 40 } else { 3 });
        self.state.0 = stack;
        Ok(())
    }

    fn player_set_persistent_data(
        &mut self,
        _: PlayerRef,
        data: Compound,
    ) -> Result<(), PlayerDataRefusal> {
        if self.deny_data_write {
            return Err(PlayerDataRefusal::Stale);
        }
        self.state.1 = data;
        Ok(())
    }

    fn player_tell(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
        self.messages.push(text.plain());
        Ok(true)
    }

    fn player_play_sound(&mut self, _: PlayerRef, _: &str, _: SoundSource, _: f32, _: f32) -> bool {
        true
    }
}
impl ItemsBackendMut for TomeHost {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        assert!(matches!(place, ItemPlace::PlayerHand { hand, .. } if *hand == self.hand));
        self.state.0.clone()
    }

    fn game_extract(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        amount: u32,
        _: &Transaction,
    ) -> Result<u32, StackWriteError> {
        assert!(matches!(place, ItemPlace::PlayerHand { hand, .. } if *hand == self.hand));
        let Some(held) = self.state.0.as_ref().filter(|held| resource.matches(held)) else {
            return Ok(0);
        };
        let split = held.clone().split(amount);
        self.state.0 = split.remainder;
        Ok(split.taken.map_or(0, |stack| stack.count()))
    }
}
impl ConfigServerHost for TomeHost {
    fn world_data_files(&self) -> &dyn ConfigFiles {
        self
    }
}
impl ConfigFiles for TomeHost {
    fn read(&self, path: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
        if String::from(path) == format!("pm-sync-import/{DONOR:032x}.sfp1") {
            return Err(ConfigFileError::NotFound);
        }
        assert_eq!(
            String::from(path),
            format!("research-import/{DONOR:032x}.txt")
        );
        self.legacy
            .as_ref()
            .map(|text| text.as_bytes().to_vec())
            .ok_or(ConfigFileError::NotFound)
    }

    fn write(&self, _: &ConfigPath, _: &[u8]) -> Result<(), ConfigFileError> {
        panic!("donor records are read only")
    }

    fn delete(&self, file: &ConfigPath) -> Result<(), ConfigFileError> {
        if matches!(file.as_str(), "" | "research-import") {
            return Err(ConfigFileError::NotAFile);
        }
        if self.legacy.is_none() || file.as_str() != format!("research-import/{DONOR:032x}.txt") {
            return Err(ConfigFileError::NotFound);
        }
        Err(ConfigFileError::Io("donor records are read only".into()))
    }

    fn list(
        &self,
        _: &ConfigPath,
        _: Option<&str>,
        _: u32,
    ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
        panic!("donors are selected by exact UUID")
    }

    fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
        panic!("donor records are read directly")
    }
}
impl ModStateServerHost for TomeHost {
    fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
        assert_eq!(topic, "slimefun:research_unlock");
        let event = serde_json::from_str::<serde_json::Value>(payload).unwrap();
        self.veto.is_some() && self.veto == event["research"].as_str()
    }

    fn transaction_open(&mut self) -> TransactionSeal {
        self.journal.open(self.state.clone())
    }

    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        if let Some(state) = self.journal.close(seal, commit) {
            self.state = state;
        }
    }
}

fn fixture() -> (TomeHost, PlayerRef, PlayerRef, ItemStack) {
    let mut identity = FakeHost::new();
    identity
        .registries
        .resolve_items(
            ["minecraft:enchanted_book", "minecraft:shears"]
                .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    identity.join(DONOR, 101);
    identity.join(RECIPIENT, 102);
    let giver = identity.player(DONOR).unwrap();
    let reader = identity.player(RECIPIENT).unwrap();
    let blank = TOME_OF_KNOWLEDGE_SHARING.stack(&identity, 1).unwrap();
    let recip_data = Compound::from([(
        "PlayerPersisted".into(),
        Tag::compound([
            (INITIAL, Tag::Byte(1)),
            ("slimefun:research_fireworks", Tag::Byte(0)),
        ]),
    )]);
    let host = TomeHost {
        identity,
        state: (Some(blank.clone()), recip_data),
        journal: FakeJournal::default(),
        donor: Ok(Some(vec![Identifier::parse(GRIND_STONE).unwrap()])),
        legacy: Some(format!(
            "slimefun-research-import-v1\n{DONOR:032x}\n{TABLE_SAW}\n"
        )),
        mode: GameMode::Creative,
        hand: Hand::Main,
        sneaking: false,
        deny_data_write: false,
        veto: None,
        messages: Vec::new(),
    };
    (host, giver, reader, blank)
}

#[test]
fn transfer_consumes_one_only_when_persisted_and_keeps_creative_copies() {
    let (mut host, giver, reader, blank) = fixture();
    let recip_data = host.state.1.clone();
    let guide = Guide::default();

    use_tome(&mut host, giver, Hand::Main, &blank, &guide).unwrap();
    let bound = host.state.0.clone().unwrap();
    assert_eq!(owner(&bound), Ok(Some(DONOR)));
    let refusal = use_tome(&mut host, giver, Hand::Main, &bound, &guide).unwrap_err();
    assert!(refusal.contains("Vous ne pouvez pas utiliser"), "{refusal}");
    assert_eq!(host.state.0.as_ref(), Some(&bound));

    host.deny_data_write = true;
    host.mode = GameMode::Survival;
    assert!(use_tome(&mut host, reader, Hand::Main, &bound, &guide).is_err());
    assert_eq!(host.state, (Some(bound.clone()), recip_data.clone()));
    assert!(host.messages.is_empty());

    host.deny_data_write = false;
    host.veto = Some(GRIND_STONE);
    use_tome(&mut host, reader, Hand::Main, &bound, &guide).unwrap();
    assert_eq!(host.state, (None, recip_data.clone()));
    assert!(host.messages.is_empty());
    host.state.0 = Some(bound.clone());
    host.veto = None;
    use_tome(&mut host, reader, Hand::Main, &bound, &guide).unwrap();
    let flags = &host.state.1[&"PlayerPersisted".into()];
    assert_eq!(flags.get(GRIND_STONE), Some(&Tag::Byte(1)));
    assert_eq!(flags.get(TABLE_SAW), None);
    assert!(host.state.0.is_none());

    host.identity = FakeHost::new();
    host.identity.join(RECIPIENT, 102);
    assert_eq!(host.messages.len(), 1);
    assert!(
        host.messages[0].ends_with(r#"Vous avez déverrouillé "Meule""#),
        "{:?}",
        host.messages
    );
    host.state = (Some(bound.clone()), recip_data);
    if let Some(Tag::Compound(profile)) = host.state.1.get_mut(&"PlayerPersisted".into()) {
        profile.insert("slimefun:language".into(), Tag::String("zh-CN".into()));
    }
    host.donor = Ok(None);
    host.mode = GameMode::Creative;
    use_tome(&mut host, reader, Hand::Main, &bound, &guide).unwrap();
    let flags = &host.state.1[&"PlayerPersisted".into()];
    assert_eq!(flags.get(TABLE_SAW), Some(&Tag::Byte(1)));
    assert_eq!(flags.get(GRIND_STONE), None);
    assert_eq!(host.state.0.as_ref(), Some(&bound));
    assert_eq!(host.messages.len(), 2);
    assert!(
        host.messages[1].ends_with(r#"成功解锁研究 "桌锯""#),
        "{:?}",
        host.messages
    );
    use_tome(&mut host, reader, Hand::Main, &bound, &guide).unwrap();
    assert_eq!(host.messages.len(), 2);

    host.donor = Err(PlayerFlagReadError::Corrupt);
    host.mode = GameMode::Survival;
    assert!(use_tome(&mut host, reader, Hand::Main, &bound, &guide).is_err());
    assert_eq!(host.state.0.as_ref(), Some(&bound));
}

fn tool_profile() -> Compound {
    Compound::from([(
        "PlayerPersisted".into(),
        Tag::compound([
            ("slimefun:multitools", Tag::Byte(1)),
            ("slimefun:research_fireworks", Tag::Byte(0)),
        ]),
    )])
}

fn enable_sync(host: &mut TomeHost, reader: PlayerRef) {
    let config = toml::Value::Table("enabled = true".parse().unwrap());
    crate::player_sync::configure(Some(&config));
    for owner in [DONOR, RECIPIENT] {
        host.identity.transfer_profiles.insert(
            (owner, (*crate::pm_profile::SECTION).clone()),
            (
                7,
                crate::pm_profile::Profile::default().encode(owner).unwrap(),
            ),
        );
    }
    crate::player_sync::ready(reader, 7);
}

#[test]
fn strict_tomes_only_copy_the_current_ready_donor_session() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    let (mut host, giver, reader, blank) = fixture();
    let guide = Guide::default();
    let bound = bind(&blank, DONOR, "Donor").unwrap();
    let initial = host.state.1.clone();
    enable_sync(&mut host, reader);
    let read = |host: &mut TomeHost, ready: bool| {
        host.messages.clear();
        host.state = (Some(bound.clone()), initial.clone());
        assert!(use_held(host, reader, Hand::Main, &bound, &guide));
        assert_eq!(
            host.state.0.as_ref(),
            (host.mode == GameMode::Creative).then_some(&bound)
        );
        assert_eq!(research::learned_key(&host.state.1, GRIND_STONE), ready);
        assert!(!research::learned_key(&host.state.1, TABLE_SAW));
        assert_eq!(
            host.messages.len(),
            usize::from(ready),
            "{:?}",
            host.messages
        );
    };

    host.mode = GameMode::Survival;
    read(&mut host, false); // Committed but not ready.
    crate::player_sync::ready(giver, 7);
    read(&mut host, true);
    host.identity.frozen_player_handovers.insert(DONOR, 52);
    read(&mut host, false);
    host.identity.frozen_player_handovers.clear();
    read(&mut host, true);
    let key = (DONOR, (*crate::pm_profile::SECTION).clone());
    host.identity.transfer_profiles.get_mut(&key).unwrap().0 = 8;
    read(&mut host, false);
    crate::player_sync::ready(giver, 8);
    read(&mut host, true);

    host.identity.players = Default::default();
    host.identity.join(RECIPIENT, 102);
    host.mode = GameMode::Creative;
    read(&mut host, false); // Neither the offline save nor the local import is authoritative.
    host.identity.join(DONOR, 203);
    read(&mut host, false); // Same UUID, new player handle.
    crate::player_sync::ready(host.player(DONOR).unwrap(), 8);
    read(&mut host, true);
}

#[test]
fn strict_multi_tool_tome_charges_but_cannot_read_an_unready_donor() {
    if !crate::player_sync::isolated_test() {
        return;
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, _, reader, _) = fixture();
    let plugin = crate::Slimefun::default();
    plugin.multi_tools.configure(Some(
        &toml::from_str("[STEEL_MULTI_TOOL.mode.0]\nitem = 'TOME_OF_KNOWLEDGE_SHARING'").unwrap(),
    ));
    enable_sync(&mut host, reader);
    host.hand = Hand::Off;
    let mut tool = STEEL_MULTI_TOOL.stack(&host.identity, 1).unwrap();
    let mut lines = tome_lore(&tool).unwrap().to_vec();
    lines[1] = colored_lore(&format!("&0{}", crate::pm_profile::uuid_string(DONOR)));
    tool.apply_components(&Compound::from([(
        "minecraft:lore".into(),
        Tag::List(lines),
    )]))
    .unwrap();
    let charged = charging_bench::recharge(&host, &tool, 1.0).unwrap();
    let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
    assert_eq!(owner(&paid), Ok(Some(DONOR)));
    host.donor = Err(PlayerFlagReadError::Unavailable);
    for mode in [GameMode::Creative, GameMode::Survival] {
        host.mode = mode;
        host.state = (Some(charged.clone()), tool_profile());
        assert!(plugin.use_multi_tool(&mut host, reader, Hand::Off, &charged, None));
        assert_eq!(
            host.state.0.as_ref(),
            (mode == GameMode::Creative).then_some(&paid)
        );
        assert_eq!(host.state.1, tool_profile());
        assert!(host.messages.is_empty(), "{:?}", host.messages);
    }
}

#[test]
fn multi_tool_tome_keeps_stock_material_and_foreign_lore_after_payment() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, _, reader, _) = fixture();
    host.mode = GameMode::Survival;
    let plugin = crate::Slimefun::default();
    plugin.multi_tools.configure(Some(
        &toml::from_str("[STEEL_MULTI_TOOL.mode.0]\nitem = 'TOME_OF_KNOWLEDGE_SHARING'").unwrap(),
    ));
    let tool = STEEL_MULTI_TOOL.stack(&host.identity, 1).unwrap();
    let charged = charging_bench::recharge(&host, &tool, 1.0).unwrap();
    for foreign in [None, Some("§0".to_owned()), Some(format!("{DONOR:032x}"))] {
        let mut held = charged.clone();
        if let Some(text) = foreign {
            let mut lines = tome_lore(&held).unwrap().to_vec();
            lines[1] = Tag::String(text.as_str().into());
            held.apply_components(&Compound::from([(
                "minecraft:lore".into(),
                Tag::List(lines),
            )]))
            .unwrap();
        }
        let paid = charging_bench::discharge(&host, &held, 0.3).unwrap();
        host.state = (Some(held.clone()), tool_profile());
        assert!(plugin.use_multi_tool(&mut host, reader, Hand::Main, &held, None));
        assert_eq!(host.state, (Some(paid), tool_profile()));
        assert!(host.messages.is_empty());
    }
}

#[test]
fn multi_tool_tome_binds_a_blank_line_and_transfers_from_the_original_hand() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let (mut host, giver, reader, _) = fixture();
    let plugin = crate::Slimefun::default();
    plugin.multi_tools.configure(Some(
        &toml::from_str("[STEEL_MULTI_TOOL.mode.1]\nitem = 'TOME_OF_KNOWLEDGE_SHARING'").unwrap(),
    ));
    let mut tool = STEEL_MULTI_TOOL.stack(&host.identity, 1).unwrap();
    let mut lines = tome_lore(&tool).unwrap().to_vec();
    lines[1] = Tag::compound([("", Tag::String("".into()))]);
    tool.apply_components(&Compound::from([
        ("minecraft:lore".into(), Tag::List(lines)),
        ("minecraft:repair_cost".into(), Tag::Int(7)),
    ]))
    .unwrap();
    let charged = charging_bench::recharge(&host, &tool, 1.0).unwrap();
    host.hand = Hand::Off;
    host.state = (Some(charged.clone()), tool_profile());
    host.sneaking = true;
    assert!(plugin.use_multi_tool(&mut host, giver, Hand::Off, &charged, None));
    host.sneaking = false;
    let selected = host.state.0.clone().unwrap();
    assert_eq!(owner(&selected), Ok(None));
    let paid = charging_bench::discharge(&host, &selected, 0.3).unwrap();
    let block = Some(([3, 70, 4], [0, 1, 0]));
    assert!(plugin.use_multi_tool(&mut host, giver, Hand::Off, &selected, block));
    let bound = host.state.0.clone().unwrap();
    assert_eq!(owner(&bound), Ok(Some(DONOR)));
    assert_eq!(
        &tome_lore(&bound).unwrap()[2..],
        &tome_lore(&paid).unwrap()[2..]
    );
    assert!(STEEL_MULTI_TOOL.matches(&host, &bound));
    assert_eq!(
        bound.components().unwrap().as_nbt()[&"minecraft:repair_cost".into()],
        Tag::Int(7)
    );

    let paid = charging_bench::discharge(&host, &bound, 0.3).unwrap();
    host.messages.clear();
    assert!(plugin.use_multi_tool(&mut host, giver, Hand::Off, &bound, None));
    assert!(host.messages[0].contains("Vous ne pouvez pas utiliser"));
    assert_eq!(host.state, (Some(paid.clone()), tool_profile()));

    // The target research is not required. Refused writes roll back the
    // transfer and tool extraction, but not the prior 0.3 J activation.
    for (mode, denied) in [
        (GameMode::Survival, true),
        (GameMode::Creative, false),
        (GameMode::Survival, false),
    ] {
        host.mode = mode;
        host.deny_data_write = denied;
        host.state = (Some(bound.clone()), tool_profile());
        assert!(plugin.use_multi_tool(&mut host, reader, Hand::Off, &bound, None));
        let flags = &host.state.1[&"PlayerPersisted".into()];
        assert_eq!(flags.get(GRIND_STONE), (!denied).then_some(&Tag::Byte(1)));
        assert_eq!(flags.get(INITIAL), None);
        assert_eq!(
            host.state.0.as_ref(),
            (denied || mode == GameMode::Creative).then_some(&paid)
        );
    }
}
