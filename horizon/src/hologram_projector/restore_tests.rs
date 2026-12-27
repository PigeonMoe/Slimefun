// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::{
        ModPhase, PhaseOwner,
        game::{BackendMutRefOf, BackendRefOf},
        parts_installation::{block_key, entity_type_key},
    },
    AttachmentAccess, AttachmentError, AttachmentStore, Attachments, Backend, BackendMut,
    BackendMutRef, BackendRef, BlockKey, DimensionKey, EntityTypeKey, TextFormError,
    TransactionSeal,
    prelude::{
        EntitiesBackend, EntitiesBackendMut, KeysBackend, LevelsBackend, LevelsClientBackend,
        ModStateHost, ModStateServerHost,
    },
    testing::FakeHost,
};

const POS: Pos = [-17, 70, 2];
const UUID: u128 = 0x12345678_1234_4321_8765_abcdef012345;

#[derive(Clone, Debug, PartialEq)]
struct Stand {
    position: [f64; 3],
    name: Text,
    tags: Vec<String>,
    protected: bool,
}

// FakeHost journals chunk attachments. Keep stands outside that journal so a
// failed restore cannot accidentally pass by rolling back our mock entities.
struct Scene {
    game: FakeHost,
    stands: BTreeMap<u32, Stand>,
    refuse_store: bool,
    refuse_tag: bool,
}

impl Host for Scene {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for Scene {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(BackendMutRef::of(self))
    }
}
impl Backend for Scene {}
impl BackendMut for Scene {}
mod_api::impl_host_areas!(Scene, except(mod_state));
mod_api::impl_server_host_areas!(Scene, except(mod_state));
mod_api::impl_backend_areas!(Scene, except(entities, keys, levels));
mod_api::impl_backend_mut_areas!(Scene, except(entities));

impl mod_api::AttachmentHost for Scene {
    fn attachments(
        &mut self,
        holder: Holder,
        access: AttachmentAccess,
    ) -> Result<&mut Attachments, AttachmentError> {
        assert_eq!(holder, Holder::Chunk([-2, 0]));
        if self.refuse_store && access == AttachmentAccess::Store {
            return Err(AttachmentError::ReadOnlyHolder);
        }
        Ok(&mut self.game.attachments)
    }
}
impl ModStateHost for Scene {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        self
    }
}
impl ModStateServerHost for Scene {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }
}
impl KeysBackend for Scene {
    fn block_key_id(&self, _: BlockKey) -> String {
        "minecraft:quartz_slab".into()
    }
    fn entity_type_key_id(&self, _: EntityTypeKey) -> String {
        "minecraft:armor_stand".into()
    }
}
impl LevelsClientBackend for Scene {}
impl LevelsBackend for Scene {
    fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
        Some("minecraft:overworld".into())
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_block(&self, _: LevelRef, pos: Pos) -> Option<BlockKey> {
        (pos == POS).then(|| block_key(0))
    }
    fn level_is_loaded(&self, _: LevelRef, pos: Pos) -> bool {
        pos == POS
    }
    fn level_should_tick_blocks_at(&self, _: LevelRef, pos: Pos) -> Option<bool> {
        Some(pos == POS)
    }
    fn level_game_time(&self, _: LevelRef) -> Option<i64> {
        Some(180)
    }
    fn level_all_entities(&self, level: LevelRef) -> Option<Vec<EntityRef>> {
        Some(
            self.stands
                .keys()
                .map(|&id| EntityRef::new(level.epoch(), id))
                .collect(),
        )
    }
}
impl EntitiesBackend for Scene {
    fn entity_kind(&self, _: EntityRef) -> Option<EntityTypeKey> {
        Some(entity_type_key(0))
    }
    fn entity_known_uuid(&self, entity: EntityRef) -> Option<u128> {
        Some(UUID + u128::from(entity.id() - 1))
    }
    fn entity_position(&self, entity: EntityRef) -> Option<[f64; 3]> {
        Some(self.stands[&entity.id()].position)
    }
    fn entity_name(&self, entity: EntityRef) -> Option<String> {
        Some(self.stands[&entity.id()].name.plain())
    }
    fn entity_tags(&self, entity: EntityRef) -> Option<Vec<String>> {
        Some(self.stands[&entity.id()].tags.clone())
    }
    fn entity_permanently_invulnerable(&self, entity: EntityRef) -> Option<bool> {
        Some(self.stands[&entity.id()].protected)
    }
    fn entity_is_passenger(&self, _: EntityRef) -> Option<bool> {
        Some(false)
    }
    fn entity_is_vehicle(&self, _: EntityRef) -> Option<bool> {
        Some(false)
    }
    fn entity_is_invisible(&self, _: EntityRef) -> Option<bool> {
        Some(true)
    }
    fn entity_is_silent(&self, _: EntityRef) -> Option<bool> {
        Some(true)
    }
    fn entity_no_gravity(&self, _: EntityRef) -> Option<bool> {
        Some(true)
    }
    fn entity_custom_name_visible(&self, _: EntityRef) -> Option<bool> {
        Some(true)
    }
}
impl EntitiesBackendMut for Scene {
    fn entity_nbt(&mut self, entity: EntityRef) -> Option<Compound> {
        let stand = &self.stands[&entity.id()];
        let mut name = Compound::from([(
            "text".into(),
            Tag::String(stand.name.plain().as_str().into()),
        )]);
        if let Some(color) = &stand.name.style.color {
            name.insert("color".into(), Tag::String(color.as_str().into()));
        }
        Some(Compound::from([
            ("CustomName".into(), Tag::Compound(name)),
            ("CustomNameVisible".into(), Tag::Byte(1)),
            ("Invisible".into(), Tag::Byte(1)),
            ("Silent".into(), Tag::Byte(1)),
            ("Marker".into(), Tag::Byte(1)),
            ("NoGravity".into(), Tag::Byte(1)),
            ("NoBasePlate".into(), Tag::Byte(1)),
            ("Invulnerable".into(), Tag::Byte(i8::from(stand.protected))),
        ]))
    }
    fn entity_add_tag(&mut self, entity: EntityRef, name: &str) -> bool {
        if self.refuse_tag {
            return false;
        }
        self.stands
            .get_mut(&entity.id())
            .unwrap()
            .tags
            .push(name.into());
        true
    }
    fn entity_set_invulnerable(&mut self, entity: EntityRef, protected: bool) -> bool {
        self.stands.get_mut(&entity.id()).unwrap().protected = protected;
        true
    }
    fn entity_set_custom_name(
        &mut self,
        entity: EntityRef,
        name: Option<Text>,
    ) -> Result<bool, TextFormError> {
        self.stands.get_mut(&entity.id()).unwrap().name = name.unwrap();
        Ok(true)
    }
    fn entity_set_custom_name_visible(&mut self, _: EntityRef, visible: bool) -> bool {
        visible
    }
    fn entity_teleport_to(
        &mut self,
        entity: EntityRef,
        pos: [f64; 3],
        _: Option<[f32; 2]>,
    ) -> bool {
        self.stands.get_mut(&entity.id()).unwrap().position = pos;
        true
    }
    fn entity_remove(&mut self, entity: EntityRef, reason: RemovalReason) -> bool {
        assert_eq!(reason, RemovalReason::Discarded);
        self.stands.remove(&entity.id()).is_some()
    }
}

fn setup() -> (Scene, LevelRef, toml::Table) {
    mod_api::__private::initialize().unwrap();
    let game = FakeHost::new();
    let level = game.level.level();
    let mut name = Text::literal("车站");
    name.style.color = Some("green".into());
    let stand = Stand {
        position: [-16.5, 69.7, 2.5],
        name,
        tags: Vec::new(),
        protected: false,
    };
    let scene = Scene {
        game,
        stands: BTreeMap::from([(1, stand)]),
        refuse_store: false,
        refuse_tag: false,
    };
    let row = r#"
        [metadata]
        id = "HOLOGRAM_PROJECTOR"
        owner = "11111111-2222-3333-4444-555555555555"
        text = "§a车站"
        offset = "-0.3"
    "#
    .parse()
    .unwrap();
    (scene, level, row)
}

#[test]
fn confirmed_projection_edits_and_removal_follow_only_the_original_stand() {
    let (mut host, level, archive) = setup();
    let _phase = PhaseOwner::scope(ModPhase::World);
    let mut neighbor = host.stands[&1].clone();
    neighbor.position[0] += 1.0;
    host.stands.insert(2, neighbor.clone());
    let before = host.stands.clone();
    let prompt = restore_paper(&mut host, level, POS, &archive, None).unwrap_err();
    assert!(
        prompt.contains("restore-projector")
            && prompt.contains("12345678-1234-4321-8765-abcdef012345"),
        "{prompt}"
    );
    assert!(restore_paper(&mut host, level, POS, &archive, Some(UUID + 1)).is_err());
    assert_eq!(host.stands, before);
    assert!(state(&mut host, level, POS).is_none());

    restore_paper(&mut host, level, POS, &archive, Some(UUID)).unwrap();
    let mut record = state(&mut host, level, POS).unwrap();
    assert_eq!(record.owner, 0x11111111_2222_3333_4444_555555555555);
    assert_eq!((record.label.as_str(), record.offset), ("§a车站", -30));
    assert_eq!(host.stands[&1].name, before[&1].name);
    assert_eq!(host.stands[&1].position, [-16.5, 69.7, 2.5]);
    assert!(host.stands[&1].protected);
    assert_eq!(host.stands[&1].tags, ["slimefun.projector.-17.70.2"]);

    record.offset = 20;
    record.label = "§bMarket".into();
    assert!(save(&mut host, POS, Some(&record)));
    sync_projection(&mut host, level, POS, &record);
    assert_eq!(host.stands[&1].position, [-16.5, 70.2, 2.5]);
    assert_eq!(host.stands[&1].name.plain(), "Market");
    assert_eq!(
        host.stands[&1].name.children[0].style.color.as_deref(),
        Some("aqua")
    );
    let edited = host.stands.clone();
    restore_paper(&mut host, level, POS, &archive, None).unwrap();
    assert_eq!(state(&mut host, level, POS), Some(record));
    assert_eq!(host.stands, edited);
    remove_projection(&mut host, level, POS);
    assert_eq!(host.stands, BTreeMap::from([(2, neighbor)]));
}

#[test]
fn refused_projector_write_or_tag_leaves_the_original_recoverable() {
    let (mut host, level, archive) = setup();
    let _phase = PhaseOwner::scope(ModPhase::World);
    let before = host.stands.clone();
    let saved = host.game.attachments.to_nbt();
    for (store, tag) in [(true, false), (false, true)] {
        host.refuse_store = store;
        host.refuse_tag = tag;
        assert!(restore_paper(&mut host, level, POS, &archive, Some(UUID)).is_err());
        assert_eq!(host.game.attachments.to_nbt(), saved);
        assert_eq!(host.stands, before);
    }
    host.refuse_tag = false;
    restore_paper(&mut host, level, POS, &archive, Some(UUID)).unwrap();
    assert!(host.stands[&1].protected);
    assert!(state(&mut host, level, POS).is_some());
}

#[test]
fn conflicting_or_edited_displays_do_not_authorize_replacement() {
    let (mut host, level, archive) = setup();
    let _phase = PhaseOwner::scope(ModPhase::World);
    // Even a supplied UUID cannot override a display with a different name.
    let original = host.stands[&1].clone();
    host.stands.get_mut(&1).unwrap().name = Text::literal("Not a projector");
    let other = host.stands.clone();
    for confirmed in [None, Some(UUID)] {
        assert!(restore_paper(&mut host, level, POS, &archive, confirmed).is_err());
        assert!(state(&mut host, level, POS).is_none());
        assert_eq!(host.stands, other);
    }
    host.stands.insert(1, original);
    restore_paper(&mut host, level, POS, &archive, Some(UUID)).unwrap();
    let mut record = state(&mut host, level, POS).unwrap();
    let second = host.stands[&1].clone();
    host.stands.insert(2, second);
    let both = host.stands.clone();
    record.label = "Changed".into();
    sync_projection(&mut host, level, POS, &record);
    assert!(!remove_projection(&mut host, level, POS));
    assert_eq!(host.stands, both);
}
