// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::{game::BackendRefOf, parts_installation::block_key},
    AttachmentStore, BackendRef, BlockEntityRef, BlockKey, BlockSide, BlockState, BlockStateRecord,
    EntityRef, Identifier, ItemKey, TransactionSeal,
    prelude::{
        BlockEntitiesHost, ConfigHost, ItemsBackend, ItemsHost, ItemsServerHost, KeysBackend,
        KeysHost, LevelsBackend, LevelsClientBackend, ModStateHost, ModStateServerHost,
    },
    testing::FakeHost,
};

const POS: Pos = [-17, 69, 2];
const HOLDER: Holder = Holder::BlockEntity(POS);

struct Pedestal {
    game: FakeHost,
    other_marker: Option<&'static str>,
}

impl Host for Pedestal {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for Pedestal {}
mod_api::impl_host_areas!(
    Pedestal,
    except(block_entities, config, items, keys, mod_state)
);
mod_api::impl_server_host_areas!(Pedestal, except(items, mod_state));
mod_api::impl_backend_areas!(Pedestal, except(items, keys, levels));
impl mod_api::Backend for Pedestal {}

impl ConfigHost for Pedestal {
    fn dimension(&self) -> &'static str {
        "minecraft:overworld"
    }
}
impl KeysHost for Pedestal {
    fn block_key(&self, id: &str) -> Option<BlockKey> {
        (id == "minecraft:dispenser").then(|| block_key(0))
    }
}
impl KeysBackend for Pedestal {
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(key, block_key(0));
        "minecraft:dispenser".into()
    }

    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl LevelsClientBackend for Pedestal {}
impl LevelsBackend for Pedestal {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.game.level_in_place(level)
    }
    fn level_block(&self, level: LevelRef, pos: Pos) -> Option<BlockKey> {
        self.level_block_state(level, pos)
            .map(|state| state.block())
    }
    fn level_block_state(&self, level: LevelRef, pos: Pos) -> Option<BlockState> {
        (pos == POS && self.level_in_place(level))
            .then(|| BlockStateRecord::new(block_key(0), 0).into())
    }
    fn level_entities_in(&self, _: LevelRef, _: [f64; 3], _: [f64; 3]) -> Option<Vec<EntityRef>> {
        Some(vec![])
    }
}
impl BlockEntitiesHost for Pedestal {
    fn block_entity(&self, level: LevelRef, pos: Pos) -> Option<BlockEntityRef> {
        self.game.block_entity(level, pos)
    }
    fn block_entity_saved_attachment(
        &self,
        _: BlockEntityRef,
        namespace: &str,
        name: &str,
    ) -> Option<Compound> {
        (namespace == "slimefun" && self.other_marker == Some(name)).then(Compound::new)
    }
}
impl ItemsHost for Pedestal {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
        self.game.max_stack_size(item)
    }
    fn item_default_component(&self, item: ItemKey, name: &str) -> Option<Tag> {
        self.game.item_default_component(item, name)
    }
}
impl ItemsServerHost for Pedestal {
    fn item_from_saved_components(
        &self,
        _: i32,
        id: &str,
        count: u32,
        parts: Vec<(String, String)>,
    ) -> Option<ItemStack> {
        let mut stack = ItemStack::new(self.item_key(&Identifier::parse(id).ok()?)?, count)?;
        if !parts.is_empty() {
            let [(name, label)] = parts.as_slice() else {
                return None;
            };
            assert_eq!(name, "minecraft:custom_name");
            stack
                .apply_components(&Compound::from([(
                    name.as_str().into(),
                    Tag::String(label.as_str().into()),
                )]))
                .ok()?;
        }
        Some(stack)
    }
}
impl ItemsBackend for Pedestal {
    fn container_size(&self, at: BlockSide) -> Option<usize> {
        self.game.container_size(at)
    }
    fn container_stack(&self, at: BlockSide, slot: usize) -> Option<ItemStack> {
        self.game.container_stack(at, slot)
    }
}
impl ModStateHost for Pedestal {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        self.game.attachments()
    }
}
impl ModStateServerHost for Pedestal {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }
}

impl Pedestal {
    fn new() -> Self {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:diamond", "minecraft:emerald"].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        host.level.block_entity(POS).with_items(9);
        Self {
            game: host,
            other_marker: None,
        }
    }

    fn restore(&mut self, row: &toml::Table) -> Result<String, String> {
        let level = self.game.level.level();
        restore_paper(self, level, POS, ANCIENT_PEDESTAL, row)
    }

    fn offering(&mut self) -> Option<ItemStack> {
        let marker = DEVICE
            .get_existing(&mut self.game.attachments, HOLDER)
            .unwrap()?;
        ingredient(self, &marker)
    }
}

fn archive(material: &str) -> toml::Table {
    format!(
        r#"
        paper_inventory = 'archive'
        inventory_preset = 'ANCIENT_PEDESTAL'
        inventory_slots = 1
        [[paper_items]]
        slot = 0
        id = 'minecraft:{material}'
        count = 1
        data_version = 4903
        components = {{}}
        [metadata]
        id = 'ANCIENT_PEDESTAL'
        "#
    )
    .parse()
    .unwrap()
}

#[test]
fn a_block_placer_import_cannot_take_over_a_pedestal_or_a_network_dispenser() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = Pedestal::new();
    let level = host.game.level.level();
    let row = "[metadata]\nid='BLOCK_PLACER'".parse().unwrap();
    for marker in ["ancient_altar_device", "network_state"] {
        host.other_marker = Some(marker);
        assert!(crate::block_placer::restore_paper(&mut host, level, POS, &row).is_err());
        assert!(host.game.attachments.to_nbt().is_empty());
    }
    host.other_marker = None;
    crate::block_placer::restore_paper(&mut host, level, POS, &row).unwrap();
    assert!(!host.game.attachments.to_nbt().is_empty());
}

#[test]
fn a_pedestal_archive_cannot_refill_a_replaced_dispenser() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = Pedestal::new();
    let row = archive("diamond");
    host.restore(&row).unwrap();
    let original = host.offering().unwrap();
    assert_eq!(original.item().id(&host), "minecraft:diamond");
    let mut marker = DEVICE
        .remove(&mut host.game.attachments, HOLDER)
        .unwrap()
        .unwrap();
    marker.remove(&"item".into());
    DEVICE
        .set(&mut host.game.attachments, HOLDER, marker)
        .unwrap();
    host.restore(&row).unwrap();
    assert!(host.offering().is_none());

    // Breaking the pedestal removes its block entity, but leaves the chunk.
    DEVICE.remove(&mut host.game.attachments, HOLDER).unwrap();
    let save = host.game.attachments.to_nbt();
    let mut host = Pedestal::new();
    host.game.attachments.read_saved_over(save);
    host.restore(&row).unwrap();
    assert!(
        DEVICE
            .get_existing(&mut host.game.attachments, HOLDER)
            .unwrap()
            .is_none()
    );
    assert!(host.restore(&archive("emerald")).is_err());
    assert!(host.offering().is_none());
}

#[test]
fn a_marked_pedestal_still_checks_the_archive_before_reporting_success() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = Pedestal::new();
    let row = archive("diamond");
    host.restore(&row).unwrap();
    let before = host.game.attachments.to_nbt();
    assert!(host.restore(&archive("emerald")).is_err());
    let mut renamed = row.clone();
    renamed["paper_items"][0]["components"]
        .as_table_mut()
        .unwrap()
        .insert("minecraft:custom_name".into(), "Offering".into());
    assert!(host.restore(&renamed).is_err());
    let mut invalid = row;
    invalid.insert("inventory_preset".into(), "ANCIENT_ALTAR".into());
    assert!(host.restore(&invalid).is_err());
    assert_eq!(host.game.attachments.to_nbt(), before);
}

#[test]
fn a_menu_cannot_overwrite_a_different_device_or_a_pedestal_without_a_receipt() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = Pedestal::new();
    let row = archive("diamond");
    for existing in ["block_placer", "network_state"] {
        host.other_marker = Some(existing);
        assert!(host.restore(&row).is_err());
        assert!(host.game.attachments.to_nbt().is_empty());
    }
    host.other_marker = None;
    let metadata = "[metadata]\nid='ANCIENT_PEDESTAL'".parse().unwrap();
    host.restore(&metadata).unwrap();
    host.restore(&metadata).unwrap();
    let before = host.game.attachments.to_nbt();
    assert!(host.restore(&row).is_err());
    assert_eq!(host.game.attachments.to_nbt(), before);
    assert!(host.offering().is_none());
}

#[test]
fn a_failed_display_write_leaves_the_pedestal_archive_available_for_retry() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = Pedestal::new();
    let row = archive("diamond");
    let broken = Compound::from([("minecraft:overworld".into(), Tag::Byte(1))]);
    DISPLAYS
        .set(&mut host.game.attachments, Holder::Server, broken)
        .unwrap();
    let before = host.game.attachments.to_nbt();
    assert!(host.restore(&row).is_err());
    assert_eq!(host.game.attachments.to_nbt(), before);
    DISPLAYS
        .remove(&mut host.game.attachments, Holder::Server)
        .unwrap();
    host.restore(&row).unwrap();
    assert_eq!(
        host.offering().unwrap().item().id(&host),
        "minecraft:diamond"
    );
}
