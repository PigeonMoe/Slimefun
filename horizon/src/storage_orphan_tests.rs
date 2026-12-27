// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::game::BackendRefOf,
    AttachmentStore, BackendRef, BlockEntityRef, BlockKey, BlockState, BlockStateRecord,
    ConfigEntry, ConfigFileError, ConfigFiles, ConfigStat, DimensionKey, Host, Identifier, ItemKey,
    ModEntry, Registrar, RegistrationContext, TransactionSeal,
    prelude::{
        BlockEntitiesHost, ConfigServerHost, ItemsHost, ItemsServerHost, KeysBackend,
        LevelsBackend, ModStateHost, ModStateServerHost,
    },
    testing::FakeHost,
};
use std::sync::Arc;

const POSITION: [i32; 3] = [770, 112, 132];
const CARRIER: &str = "minecraft:brown_terracotta";

// FakeHost supplies transactions and attachments but lacks live dimension and
// block names. Give it the registry facts and normalized stack for this fixture.
struct OrphanHost(FakeHost, FixtureWorld);

struct FixtureWorld {
    carrier: BlockKey,
    material: &'static str,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    skull: Compound,
    other_marker: Option<&'static str>,
}

struct CarrierFixture(&'static str, Arc<Mutex<Option<BlockKey>>>);

#[mod_api::__subscriptions]
impl mod_api::Hooks for CarrierFixture {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        *self.1.lock().unwrap() = Some(registrar.block_key(self.0));
    }
}

impl Host for OrphanHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for OrphanHost {}
mod_api::impl_host_areas!(OrphanHost, except(block_entities, items, levels, mod_state));
mod_api::impl_server_host_areas!(OrphanHost, except(config, items, mod_state));
mod_api::impl_backend_areas!(OrphanHost, except(levels, keys, block_entities));
impl mod_api::Backend for OrphanHost {}

impl mod_api::prelude::LevelsClientBackend for OrphanHost {}

impl mod_api::prelude::LevelsHost for OrphanHost {
    fn chunk(&self, level: LevelRef, pos: [i32; 2]) -> Option<mod_api::ChunkRef> {
        (self.level_in_place(level) && pos == column(POSITION))
            .then(|| mod_api::ChunkRef::new(level, pos))
    }
}

impl mod_api::prelude::BlockEntitiesBackend for OrphanHost {
    fn block_entity_data(&self, _: BlockEntityRef) -> Option<Compound> {
        Some(self.1.skull.clone())
    }
}

impl LevelsBackend for OrphanHost {
    fn level_is_loaded(&self, level: LevelRef, pos: [i32; 3]) -> bool {
        self.level_block(level, pos).is_some()
    }

    fn dimension_key_id(&self, key: DimensionKey) -> Option<String> {
        (key == self.0.level.level().dimension()).then(|| "minecraft:overworld".into())
    }

    fn level_in_place(&self, level: LevelRef) -> bool {
        self.0.level_in_place(level)
    }

    fn level_block(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockKey> {
        (self.level_in_place(level) && pos == POSITION).then_some(self.1.carrier)
    }

    fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        Some(BlockStateRecord::new(self.level_block(level, pos)?, 0).into())
    }
}

impl KeysBackend for OrphanHost {
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(self.1.carrier, key);
        self.1.material.into()
    }

    fn item_key_id(&self, key: ItemKey) -> String {
        self.0.item_key_id(key)
    }
}

impl BlockEntitiesHost for OrphanHost {
    fn block_entity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
        self.0.block_entity(level, pos)
    }

    fn block_entity_saved_attachment(
        &self,
        _: BlockEntityRef,
        namespace: &str,
        name: &str,
    ) -> Option<Compound> {
        if namespace == "slimefun" && self.1.other_marker == Some(name) {
            return Some(Compound::new());
        }
        let data = self.0.attachments.to_nbt();
        let Tag::Compound(entry) = data.get(&namespace.into())?.get(name)?.get("value")? else {
            return None;
        };
        Some(entry.clone())
    }
}

impl ItemsHost for OrphanHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.0.item_key(id)
    }

    fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
        self.0.max_stack_size(item)
    }

    fn item_default_component(&self, item: ItemKey, component: &str) -> Option<Tag> {
        self.0.item_default_component(item, component)
    }
}

impl ItemsServerHost for OrphanHost {
    fn item_from_saved_components(
        &self,
        version: i32,
        item: &str,
        count: u32,
        components: Vec<(String, String)>,
    ) -> Option<ItemStack> {
        assert_eq!(version, 4903);
        let mut stack = ItemStack::new(self.item_key(&Identifier::parse(item).ok()?)?, count)?;
        // The fixtures only use quoted SNBT strings and lists of strings.
        let mut parts = Compound::new();
        for (name, value) in components {
            let tag = match name.as_str() {
                "minecraft:custom_name" => {
                    let title: String = serde_json::from_str(&value).ok()?;
                    Tag::String(title.as_str().into())
                }
                "minecraft:lore" => {
                    let lines: Vec<String> = serde_json::from_str(&value).ok()?;
                    Tag::List(
                        lines
                            .iter()
                            .map(|line| Tag::String(line.as_str().into()))
                            .collect(),
                    )
                }
                _ => return None,
            };
            parts.insert(name.as_str().into(), tag);
        }
        if !parts.is_empty() {
            stack.apply_components(&parts).ok()?;
        }
        Some(stack)
    }
}

impl ModStateHost for OrphanHost {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        self.0.attachments()
    }
}

impl ModStateServerHost for OrphanHost {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.0.transaction_open()
    }

    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.0.transaction_close(seal, commit);
    }
}

impl ConfigServerHost for OrphanHost {
    fn server_monotonic_millis(&self) -> u64 {
        0
    }

    fn world_data_files(&self) -> &dyn ConfigFiles {
        self
    }
}

impl ConfigFiles for OrphanHost {
    fn read(&self, file: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
        self.1
            .files
            .lock()
            .unwrap()
            .get(file.as_str())
            .cloned()
            .ok_or(ConfigFileError::NotFound)
    }

    fn write(&self, file: &ConfigPath, bytes: &[u8]) -> Result<(), ConfigFileError> {
        self.1
            .files
            .lock()
            .unwrap()
            .insert(file.as_str().into(), bytes.to_vec());
        Ok(())
    }

    fn delete(&self, file: &ConfigPath) -> Result<(), ConfigFileError> {
        let mut files = self.1.files.lock().unwrap();
        let name = file.as_str();
        let prefix = format!("{name}/");
        if name.is_empty() || files.keys().any(|key| key.starts_with(&prefix)) {
            return Err(ConfigFileError::NotAFile);
        }
        files
            .remove(name)
            .map(|_| ())
            .ok_or(ConfigFileError::NotFound)
    }

    fn list(
        &self,
        _: &ConfigPath,
        _: Option<&str>,
        _: u32,
    ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
        panic!("the fixture opens only the exact network data file")
    }

    fn stat(&self, file: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
        assert_eq!(file.as_str(), "storage-import/duplicate-blocks.json");
        if self.1.files.lock().unwrap().contains_key(file.as_str()) {
            return Ok(Some(
                mod_api::__private::built::ConfigStat {
                    kind: mod_api::ConfigEntryKind::File,
                    len: 2,
                    modified_millis: 17,
                }
                .into(),
            ));
        }
        Ok(None)
    }
}

fn fixture_host(material: &'static str) -> OrphanHost {
    mod_api::__private::initialize().unwrap();
    let carrier = Arc::new(Mutex::new(None));
    mod_api::__private::part_tests::install_parts_fixture(&[ModEntry::new(
        "orphan_fixture",
        Box::new(CarrierFixture(material, carrier.clone())),
    )])
    .unwrap();
    OrphanHost(
        FakeHost::new(),
        FixtureWorld {
            carrier: carrier.lock().unwrap().unwrap(),
            material,
            files: Mutex::new(BTreeMap::new()),
            skull: Compound::new(),
            other_marker: None,
        },
    )
}

#[test]
fn failed_assembler_import_leaves_no_network_node_and_can_be_retried() {
    let mut host = fixture_host("minecraft:iron_block");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let networks = Mutex::new(Networks::default());
    let archive = |offset: &str| {
        format!("[metadata]\nid='IRON_GOLEM_ASSEMBLER'\noffset='{offset}'")
            .parse::<toml::Table>()
            .unwrap()
    };
    let before = host.0.attachments.to_nbt();
    let error =
        restore_network(&mut host, level, POSITION, &archive("NaN"), &networks).unwrap_err();
    assert_eq!(error, "Invalid Paper assembler offset.");
    assert_eq!(host.0.attachments.to_nbt(), before);
    assert!(host.1.files.lock().unwrap().is_empty());

    // A leaked in-memory node would suppress the file write on retry.
    restore_network(&mut host, level, POSITION, &archive("1.5"), &networks).unwrap();
    let files = host.1.files.lock().unwrap().clone();
    assert!(files.keys().any(|name| name.starts_with("network/")));
    let installed = host.0.attachments.to_nbt();
    assert_ne!(installed, before);
    restore_network(&mut host, level, POSITION, &archive("1.5"), &networks).unwrap();
    assert_eq!(*host.1.files.lock().unwrap(), files);
    assert_eq!(host.0.attachments.to_nbt(), installed);
}

#[test]
fn plain_machine_break_guard_reads_only_the_live_menu_without_changing_saved_data() {
    use crate::factory::{PLAIN_INVENTORIES, protect_inventory_at};

    let mut host = fixture_host(CARRIER);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    let key = menu_receipt_key(pos);
    let neighbor = menu_receipt_key([pos[0] + 1, pos[1], pos[2]]);
    let archive = tests::orphan_gold_pan();
    let id = orphan_preset(&archive).unwrap().unwrap();
    Networks::default().bind_fixture_node(
        &mut host,
        level,
        pos,
        id,
        &"energy-charge = '37'".parse().unwrap(),
        true,
    );
    let gravel = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([gravel.clone()]).unwrap();
    let stack = ItemStack::new(host.item_key(&gravel).unwrap(), 3).unwrap();
    let missing = Tag::compound([
        ("id", Tag::String("addon:missing".into())),
        ("count", Tag::Int(3)),
    ]);
    for (entry, protect) in [
        (Tag::compound([("19", missing.clone())]), true),
        (Tag::compound([("19", Tag::Int(1))]), true),
        (Tag::String("broken".into()), true),
        (
            Tag::compound([("paper_inventory_import", missing.clone())]),
            false,
        ),
        (
            Tag::compound([("19", Tag::Compound(stack.to_nbt(&host).unwrap()))]),
            false,
        ),
        (Tag::Compound(Compound::new()), false),
    ] {
        PLAIN_INVENTORIES
            .set(
                &mut host as &mut dyn ServerHost,
                Holder::Chunk(column(pos)),
                Compound::from([
                    (key.as_str().into(), entry.clone()),
                    (
                        neighbor.as_str().into(),
                        Tag::compound([("19", missing.clone())]),
                    ),
                ]),
            )
            .unwrap();
        let before = host.0.attachments.to_nbt();
        let files = host.1.files.lock().unwrap().clone();
        assert_eq!(
            protect_inventory_at(
                &mut host,
                level,
                pos,
                crate::inventory_destruction::Drops::BlockLoot
            ),
            protect,
            "{entry:?}"
        );
        assert_eq!(host.0.attachments.to_nbt(), before);
        assert_eq!(*host.1.files.lock().unwrap(), files);
    }
}

#[test]
fn legacy_access_port_migrates_the_plain_menu_without_refilling_it() {
    use crate::{factory::PLAIN_INVENTORIES, network_runtime};

    let mut host = fixture_host("minecraft:cyan_terracotta");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let material = Identifier::parse("minecraft:player_head").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let level = host.0.level.level();
    let pos = POSITION;
    let holder = Holder::Chunk(column(pos));
    let key = menu_receipt_key(pos);
    let id = "REACTOR_ACCESS_PORT";
    let marker = Compound::from([
        ("id".into(), Tag::String(id.into())),
        ("charge".into(), Tag::Int(0)),
    ]);
    network_runtime::PLAIN_NODES
        .set(
            &mut host as &mut dyn ServerHost,
            holder,
            Compound::from([(key.as_str().into(), Tag::Compound(marker))]),
        )
        .unwrap();
    let fuel = crate::heated_pressure::URANIUM.stack(&host, 2).unwrap();
    let menu = Compound::from([("19".into(), Tag::Compound(fuel.to_nbt(&host).unwrap()))]);
    let neighbor = [pos[0] + 1, pos[1], pos[2]];
    let neighbor_key = menu_receipt_key(neighbor);
    let other_inventory = Tag::Compound(menu.clone());
    PLAIN_INVENTORIES
        .set(
            &mut host as &mut dyn ServerHost,
            holder,
            Compound::from([
                (key.as_str().into(), Tag::Compound(menu.clone())),
                (neighbor_key.as_str().into(), other_inventory.clone()),
            ]),
        )
        .unwrap();

    let before = host.0.attachments.to_nbt();
    assert!(!crate::factory::protect_inventory_at(
        &mut host,
        level,
        pos,
        crate::inventory_destruction::Drops::BlockLoot
    ));
    assert_eq!(host.0.attachments.to_nbt(), before);
    let aborted = (&mut host as &mut dyn ServerHost).transaction(|host, _| {
        assert_eq!(
            network_runtime::fuel_inventory(host, level, pos, id),
            Some(menu.clone())
        );
        Err::<(), ()>(())
    });
    assert!(aborted.is_err());
    assert_eq!(host.0.attachments.to_nbt(), before);
    assert_eq!(
        network_runtime::fuel_inventory(&mut host, level, pos, id),
        Some(menu)
    );
    let legacy = PLAIN_INVENTORIES
        .get_existing(&mut host as &mut dyn ServerHost, holder)
        .unwrap()
        .unwrap();
    assert!(!legacy.contains_key(&key.as_str().into()));
    assert_eq!(
        legacy.get(&neighbor_key.as_str().into()),
        Some(&other_inventory)
    );

    let damaged = Compound::from([("28".into(), Tag::String("broken".into()))]);
    assert!(network_runtime::save_fuel_inventory(
        &mut host, level, pos, id, damaged
    ));
    let files = host.1.files.lock().unwrap().clone();
    let saved = host.0.attachments.to_nbt();
    assert!(crate::factory::protect_inventory_at(
        &mut host,
        level,
        pos,
        crate::inventory_destruction::Drops::BlockLoot
    ));
    assert_eq!(*host.1.files.lock().unwrap(), files);
    assert_eq!(host.0.attachments.to_nbt(), saved);
    assert!(network_runtime::save_fuel_inventory(
        &mut host,
        level,
        pos,
        id,
        Compound::new()
    ));
    host.0.attachments = mod_api::Attachments::from_nbt(host.0.attachments.to_nbt());
    assert_eq!(
        network_runtime::fuel_inventory(&mut host, level, pos, id),
        Some(Compound::new())
    );
}

#[test]
fn stock_heads_restore_exact_identity_and_localized_drops_idempotently() {
    let cases: [(_, _, _, &[&str]); 5] = [
        ("POWER_CRYSTAL", "misc_power_items", "&c&l能量水晶", &[]),
        ("STONE_CHUNK", "ore_washer", "&6石块", &[]),
        (
            "SYNTHETIC_SAPPHIRE",
            "synthetic_sapphire",
            "&b人造蓝宝石",
            &[
                "",
                "&fThis item can be used in a",
                "&fworkbench and acts like Lapis Lazuli",
            ],
        ),
        (
            "CARBONADO",
            "carbonado",
            "&b&l黑金刚石",
            &["", "&7&o\"黑色钻石\""],
        ),
        ("RAW_CARBONADO", "carbonado", "&b黑金刚石原矿", &[]),
    ];
    let mut host = fixture_host("minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    let missing = [pos[0] + 1, pos[1], pos[2]];
    host.0.level.block_entity(pos);
    let material = Identifier::parse("minecraft:player_head").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let vanilla = ItemStack::new(host.item_key(&material).unwrap(), 1).unwrap();
    for (id, expected_research, expected_name, expected_lore) in cases {
        host.0.attachments = Default::default();
        host.1.files.get_mut().unwrap().clear();
        let archive = format!("[metadata]\nid = '{id}'").parse().unwrap();
        let networks = Mutex::new(Networks::default());
        assert_eq!(
            crate::network_runtime::placed_id(&mut host, level, pos),
            None
        );
        restore_network(&mut host, level, pos, &archive, &networks).unwrap();
        assert_eq!(
            crate::network_runtime::placed_id(&mut host, level, pos).as_deref(),
            Some(id)
        );
        let after = host.0.attachments.to_nbt();
        restore_network(&mut host, level, pos, &archive, &networks).unwrap();
        assert!(restore_network(&mut host, level, missing, &archive, &networks).is_err());
        assert_eq!(host.0.attachments.to_nbt(), after);

        let (kind, research) = crate::items::decorative_head(id).unwrap();
        assert_eq!(research.id, expected_research);
        assert_eq!(crate::items::network_item(id), Some(kind));
        let mut drop = vanilla.clone();
        kind.decorate(&mut drop);
        assert!(kind.matches(&host, &drop));
        assert_eq!(Some(drop.clone()), kind.stack(&host, 1));
        let components = drop.components().unwrap().as_nbt();
        let colored = crate::hologram_projector::colored_lore;
        assert_eq!(
            components.get(&"minecraft:custom_name".into()),
            Some(&colored(expected_name))
        );
        assert!(components.contains_key(&"minecraft:profile".into()));
        let lore = (!expected_lore.is_empty())
            .then(|| Tag::List(expected_lore.iter().copied().map(colored).collect()));
        assert_eq!(
            components.get(&"minecraft:lore".into()),
            lore.as_ref(),
            "{id}"
        );
    }
}

#[test]
fn an_orphan_gold_pan_without_a_preset_keeps_charge_and_cannot_refill_a_replacement() {
    let mut host = fixture_host(CARRIER);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    let archive = tests::orphan_gold_pan();
    let id = orphan_preset(&archive).unwrap().unwrap();
    let mut legacy = archive.clone();
    legacy.remove("inventory_preset");
    let archived_yaml = archive["paper_inventory"].as_str().unwrap();
    let (_, archived_items) = archived_yaml.split_once('\n').unwrap();
    legacy.insert("paper_inventory".into(), archived_items.into());
    let material = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let stack = ItemStack::new(host.item_key(&material).unwrap(), 1).unwrap();
    let networks = Mutex::new(Networks::default());
    let metadata = "energy-charge = '37'".parse::<toml::Table>().unwrap();
    networks
        .lock()
        .unwrap()
        .bind_fixture_node(&mut host, level, pos, id, &metadata, false);
    assert!(restore_orphan_inventory(&mut host, level, pos, &archive, &networks).is_err());
    assert!(restore_orphan_inventory(&mut host, level, pos, &legacy, &networks).is_err());
    assert!(host.0.attachments.to_nbt().is_empty());

    networks
        .lock()
        .unwrap()
        .bind_fixture_node(&mut host, level, pos, id, &metadata, true);
    let before = host.0.attachments.to_nbt();
    let mut conflicting = archive.clone();
    conflicting.insert("inventory_preset".into(), "ELECTRIC_GOLD_PAN".into());
    assert!(restore_orphan_inventory(&mut host, level, pos, &conflicting, &networks).is_err());
    let mut invalid = archive.clone();
    invalid
        .get_mut("paper_items")
        .unwrap()
        .as_array_mut()
        .unwrap()[0]
        .as_table_mut()
        .unwrap()
        .insert("slot".into(), 22.into());
    assert!(restore_orphan_inventory(&mut host, level, pos, &invalid, &networks).is_err());
    let failed = (&mut host as &mut dyn ServerHost).transaction(|host, _| {
        restore_orphan_inventory(host, level, pos, &legacy, &networks).unwrap();
        Err::<(), _>("abort after inventory and receipt")
    });
    assert!(failed.is_err());
    assert_eq!(host.0.attachments.to_nbt(), before);

    restore_orphan_inventory(&mut host, level, pos, &legacy, &networks).unwrap();
    assert_eq!(
        crate::network_runtime::charge(&mut host, level, pos),
        Some(37)
    );
    let mut saved = host.0.attachments.to_nbt();
    let Some(Tag::Compound(slimefun)) = saved.get_mut(&"slimefun".into()) else {
        panic!("Slimefun attachments")
    };
    let Some(Tag::Compound(inventories)) = slimefun.get(&"machine_positions".into()) else {
        panic!("live factory inventory")
    };
    let Some(Tag::Compound(positions)) = inventories.get(&"value".into()) else {
        panic!("factory position index")
    };
    let Some(Tag::Compound(menu)) = positions.get(&"770,112,132".into()) else {
        panic!("restored Gold Pan")
    };
    assert_eq!(
        menu.get(&"19".into()),
        stack.to_nbt(&host).map(Tag::Compound).as_ref()
    );

    // Keep the chunk receipt but replace the original carrier and its inventory.
    slimefun.remove(&"machine_positions".into());
    slimefun.remove(&"plain_energy_nodes".into());
    host.0.attachments = mod_api::Attachments::from_nbt(saved);
    assert!(restore_orphan_inventory(&mut host, level, pos, &archive, &networks).is_err());
    let replacement = "energy-charge = '68'".parse().unwrap();
    networks
        .lock()
        .unwrap()
        .bind_fixture_node(&mut host, level, pos, id, &replacement, true);
    let saved_replacement = host.0.attachments.to_nbt();
    let answer = restore_orphan_inventory(&mut host, level, pos, &archive, &networks).unwrap();
    assert!(answer.contains("already restored"));
    assert_eq!(host.0.attachments.to_nbt(), saved_replacement);
    assert_eq!(
        crate::network_runtime::charge(&mut host, level, pos),
        Some(68)
    );
    let mut changed = archive.clone();
    changed["paper_items"].as_array_mut().unwrap()[0]["slot"] = 20.into();
    assert!(restore_orphan_inventory(&mut host, level, pos, &changed, &networks)
        .unwrap_err().contains("different Paper inventory"));
    assert_eq!(host.0.attachments.to_nbt(), saved_replacement);

    // Older inventory-only imports kept the item ID alone. They still prevent refills.
    let holder = Holder::Chunk(column(pos));
    let old = [(menu_receipt_key(pos).as_str().into(), Tag::String(id.into()))].into();
    MENU_RECEIPTS
        .set(&mut host as &mut dyn ServerHost, holder, old)
        .unwrap();
    let before = host.0.attachments.to_nbt();
    assert!(restore_orphan_inventory(&mut host, level, pos, &legacy, &networks)
        .unwrap().contains("already restored"));
    assert_eq!(host.0.attachments.to_nbt(), before);
}

#[test]
fn a_paired_factory_archive_cannot_refill_consumed_or_replaced_inventory() {
    let mut host = fixture_host(CARRIER);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    let mut archive = tests::orphan_gold_pan();
    let id = orphan_preset(&archive).unwrap().unwrap().to_owned();
    let material = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([material]).unwrap();
    let metadata = format!("id = '{id}'\nenergy-charge = '37'")
        .parse::<toml::Table>()
        .unwrap();
    archive.insert("metadata".into(), toml::Value::Table(metadata.clone()));
    let networks = Mutex::new(Networks::default());
    networks
        .lock()
        .unwrap()
        .bind_fixture_node(&mut host, level, pos, &id, &metadata, true);
    let original = host.0.attachments.to_nbt();
    let mut invalid = archive.clone();
    invalid
        .get_mut("paper_items")
        .unwrap()
        .as_array_mut()
        .unwrap()[0]
        .as_table_mut()
        .unwrap()
        .insert("slot".into(), 22.into());
    // Both the single and batch commands reach restore_network for paired menus.
    assert!(restore_network(&mut host, level, pos, &invalid, &networks).is_err());
    assert_eq!(host.0.attachments.to_nbt(), original);
    let rollback = (&mut host as &mut dyn ServerHost).transaction(|host, _| {
        restore_network(host, level, pos, &archive, &networks).unwrap();
        Err::<(), _>("abort after saving the menu and chunk receipt")
    });
    assert!(rollback.is_err());
    assert_eq!(host.0.attachments.to_nbt(), original);
    restore_network(&mut host, level, pos, &archive, &networks).unwrap();

    // Simulate withdrawing the restored gravel and pre-receipt persisted data.
    let mut saved = host.0.attachments.to_nbt();
    let Some(Tag::Compound(slimefun)) = saved.get_mut(&"slimefun".into()) else {
        panic!("Slimefun attachments")
    };
    assert!(slimefun.remove(&MENU_RECEIPTS.name.into()).is_some());
    let Some(Tag::Compound(inventories)) = slimefun.get_mut(&"machine_positions".into()) else {
        panic!("live factory inventory")
    };
    let Some(Tag::Compound(positions)) = inventories.get_mut(&"value".into()) else {
        panic!("factory position index")
    };
    let Some(Tag::Compound(menu)) = positions.get_mut(&menu_receipt_key(pos).as_str().into())
    else {
        panic!("restored Gold Pan")
    };
    assert!(menu.remove(&"19".into()).is_some());
    assert!(menu.contains_key(&"paper_inventory_import".into()));
    let consumed = menu.clone();
    host.0.attachments = mod_api::Attachments::from_nbt(saved);
    restore_network(&mut host, level, pos, &archive, &networks).unwrap();

    let mut saved = host.0.attachments.to_nbt();
    let Some(Tag::Compound(slimefun)) = saved.get_mut(&"slimefun".into()) else {
        panic!("Slimefun attachments")
    };
    assert!(slimefun.contains_key(&MENU_RECEIPTS.name.into()));
    assert_eq!(
        slimefun
            .get(&"machine_positions".into())
            .and_then(|entry| entry.get("value"))
            .and_then(|positions| positions.get(menu_receipt_key(pos).as_str())),
        Some(&Tag::Compound(consumed)),
    );

    // Break and replace the Gold Pan. Keep only the restored location receipt.
    slimefun.remove(&"machine_positions".into());
    slimefun.remove(&"plain_energy_nodes".into());
    host.0.attachments = mod_api::Attachments::from_nbt(saved);
    let replacement = "energy-charge = '68'".parse().unwrap();
    networks
        .lock()
        .unwrap()
        .bind_fixture_node(&mut host, level, pos, &id, &replacement, true);
    let before_repeat = host.0.attachments.to_nbt();
    let mut same_menu = archive.clone();
    same_menu.remove("metadata");
    assert!(restore_orphan_inventory(&mut host, level, pos, &same_menu, &networks)
        .unwrap().contains("already restored"));
    assert_eq!(host.0.attachments.to_nbt(), before_repeat);
    let repeat = restore_network(&mut host, level, pos, &archive, &networks).unwrap();
    assert!(repeat.contains("already restored"), "{repeat}");
    assert!(restore_network(&mut host, level, pos, &invalid, &networks).is_err());
    assert_eq!(host.0.attachments.to_nbt(), before_repeat);
    assert_eq!(
        crate::network_runtime::charge(&mut host, level, pos),
        Some(68)
    );
}

fn saved_cargo(snapshot: &Compound) -> &Tag {
    snapshot
        .get(&"slimefun".into())
        .unwrap()
        .get("network_state")
        .unwrap()
        .get("value")
        .unwrap()
        .get("cargo")
        .unwrap()
}

#[test]
fn paired_cargo_archives_cannot_fill_replacement_filters_after_reload() {
    let mut host = fixture_host("minecraft:player_wall_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    let material = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let gravel = ItemStack::new(host.item_key(&material).unwrap(), 1).unwrap();
    let owner = "24176106-64f3-4bf2-a9a8-5843823f162a";
    let replacement_owner = "070e909a-2bec-4fcc-b1d8-86c36a484b73";
    for id in ["CARGO_NODE_INPUT", "CARGO_NODE_OUTPUT_ADVANCED"] {
        host.0.attachments = mod_api::Attachments::default();
        host.1.files.lock().unwrap().clear();
        host.0.level.block_entity(pos);
        let mut archive = tests::orphan_gold_pan();
        let original_yaml = archive["paper_inventory"].as_str().unwrap();
        archive.insert(
            "paper_inventory".into(),
            original_yaml.replace("ELECTRIC_GOLD_PAN_2", id).into(),
        );
        archive.insert("inventory_preset".into(), id.into());
        let metadata =
            format!("id = '{id}'\nfrequency = '4'\nfilter-type = 'whitelist'\nowner = '{owner}'");
        archive.insert(
            "metadata".into(),
            toml::Value::Table(metadata.parse().unwrap()),
        );
        let mut invalid = archive.clone();
        invalid
            .get_mut("paper_items")
            .unwrap()
            .as_array_mut()
            .unwrap()[0]
            .as_table_mut()
            .unwrap()
            .insert("slot".into(), 22.into());
        let networks = Mutex::new(Networks::default());
        assert!(restore_network(&mut host, level, pos, &invalid, &networks).is_err());
        assert!(host.0.attachments.to_nbt().is_empty());
        assert!(host.1.files.lock().unwrap().is_empty());
        restore_network(&mut host, level, pos, &archive, &networks).unwrap();
        let mut snapshot = host.0.attachments.to_nbt();
        assert_eq!(
            saved_cargo(&snapshot)
                .get("filters")
                .and_then(|filters| filters.get("19")),
            gravel.to_nbt(&host).map(Tag::Compound).as_ref(),
        );
        assert_eq!(saved_cargo(&snapshot).get("channel"), Some(&Tag::Int(4)));

        // Simulate an already imported old node. The player cleared its filters,
        // but older builds saved only the machine-local paper marker.
        let Tag::Compound(attachments) = snapshot.get_mut(&"slimefun".into()).unwrap() else {
            panic!("Slimefun attachments")
        };
        attachments.remove(&MENU_RECEIPTS.name.into());
        let Tag::Compound(network) = attachments.get_mut(&"network_state".into()).unwrap() else {
            panic!("Cargo node envelope")
        };
        let Tag::Compound(value) = network.get_mut(&"value".into()).unwrap() else {
            panic!("Cargo node state")
        };
        let Tag::Compound(cargo) = value.get_mut(&"cargo".into()).unwrap() else {
            panic!("Cargo settings")
        };
        assert_eq!(cargo.get(&"paper".into()), Some(&Tag::Byte(1)));
        cargo.insert("filters".into(), Tag::Compound(Compound::new()));
        host.0.attachments = mod_api::Attachments::from_nbt(snapshot);
        restore_network(&mut host, level, pos, &archive, &networks).unwrap();
        let mut saved = host.0.attachments.to_nbt();
        assert_eq!(
            saved_cargo(&saved).get("filters"),
            Some(&Tag::Compound(Compound::new())),
        );

        // Breaking the head removes its own attachments, leaving the chunk's
        // receipt. A new node at the same position has its own routing state.
        let Tag::Compound(attachments) = saved.get_mut(&"slimefun".into()).unwrap() else {
            panic!("Slimefun attachments")
        };
        attachments.remove(&"network_state".into());
        host.0.attachments = mod_api::Attachments::from_nbt(saved);
        host.0.level.remove_block_entity(pos);
        host.0.level.block_entity(pos);
        let replacement = format!(
            "[metadata]\nid = '{id}'\nfrequency = '7'\nfilter-type = 'whitelist'\nowner = '{replacement_owner}'"
        ).parse().unwrap();
        restore_network(&mut host, level, pos, &replacement, &networks).unwrap();
        let before = host.0.attachments.to_nbt();
        let persisted_files = host.1.files.lock().unwrap().clone();
        assert_eq!(saved_cargo(&before).get("channel"), Some(&Tag::Int(7)));
        assert_eq!(
            saved_cargo(&before).get("owner"),
            Some(&Tag::String(
                replacement_owner.replace('-', "").as_str().into()
            )),
        );
        host.0.attachments = mod_api::Attachments::from_nbt(before.clone());
        let after_restart = Mutex::new(Networks::default());
        let answer = restore_network(&mut host, level, pos, &archive, &after_restart).unwrap();
        let after = host.0.attachments.to_nbt();
        assert_eq!(
            saved_cargo(&after),
            saved_cargo(&before),
            "{id} changed on replay"
        );
        assert!(answer.contains("already restored"), "{answer}");
        let mut different = archive.clone();
        different
            .get_mut("paper_items")
            .unwrap()
            .as_array_mut()
            .unwrap()[0]
            .as_table_mut()
            .unwrap()
            .insert("slot".into(), 20.into());
        let error = restore_network(&mut host, level, pos, &different, &after_restart).unwrap_err();
        assert!(error.contains("different Paper inventory"), "{error}");
        assert_eq!(after, before);
        assert_eq!(host.0.attachments.to_nbt(), before);
        assert_eq!(*host.1.files.lock().unwrap(), persisted_files);
    }
}

#[test]
fn paired_android_inventory_can_follow_metadata_without_resetting_the_program() {
    use crate::{
        android_machine::{data, save, slot},
        android_program::{Facing, Script},
    };

    let mut host = fixture_host("minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    host.0.level.block_entity(pos);
    let material = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let gravel = ItemStack::new(host.item_key(&material).unwrap(), 1).unwrap();
    let metadata: toml::Table = "
        [metadata]
        id = 'PROGRAMMABLE_ANDROID'
        owner = '24176106-64f3-4bf2-a9a8-5843823f162a'
        script = 'START-GO_FORWARD-REPEAT'
        fuel = '8.25'
        rotation = 'NORTH'
    "
    .parse()
    .unwrap();
    let networks = Mutex::new(Networks::default());
    restore_network(&mut host, level, pos, &metadata, &networks).unwrap();
    let mut current = data(&mut host, level, pos).unwrap();
    current.script = Script::parse("START-TURN_LEFT-REPEAT").unwrap();
    current.index = 1;
    current.fuel = 5.5;
    current.facing = Facing::East;
    current.paused = false;
    assert!(save(&mut host, pos, current.clone()));
    let before = host.0.attachments.to_nbt();

    let mut archive: toml::Table = "
        paper_inventory = 'original Android menu'
        inventory_preset = 'PROGRAMMABLE_ANDROID'
        inventory_slots = 1
        paper_items = [{slot=20, id='minecraft:gravel', count=1, data_version=4903, components={}}]
    "
    .parse()
    .unwrap();
    archive.extend(metadata);
    let mut wrong_preset = archive.clone();
    wrong_preset.insert("inventory_preset".into(), "PROGRAMMABLE_ANDROID_MINER".into());
    let mut invalid_slot = archive.clone();
    invalid_slot.get_mut("paper_items").unwrap().as_array_mut().unwrap()[0]
        .as_table_mut()
        .unwrap()
        .insert("slot".into(), 1.into());
    for bad in [wrong_preset, invalid_slot] {
        assert!(restore_network(&mut host, level, pos, &bad, &networks).is_err());
        assert_eq!(host.0.attachments.to_nbt(), before);
    }

    restore_network(&mut host, level, pos, &archive, &networks).unwrap();
    let restored = data(&mut host, level, pos).unwrap();
    assert_eq!(slot(&host, &restored, 0), Some(gravel));
    assert_eq!(restored.owner, current.owner);
    assert_eq!(restored.script.source(), current.script.source());
    assert_eq!(restored.index, current.index);
    assert_eq!(restored.fuel, current.fuel);
    assert_eq!(restored.facing, current.facing);
    assert_eq!(restored.paused, current.paused);

    let mut saved = host.0.attachments.to_nbt();
    let Tag::Compound(root) = saved.get_mut(&"slimefun".into()).unwrap() else {
        panic!("Slimefun attachments")
    };
    let Tag::Compound(android) = root.get_mut(&"programmable_android".into()).unwrap() else {
        panic!("Android attachment")
    };
    let Tag::Compound(value) = android.get_mut(&"value".into()).unwrap() else {
        panic!("Android state")
    };
    value.insert("slots".into(), Tag::Compound(Compound::new()));
    host.0.attachments = mod_api::Attachments::from_nbt(saved.clone());
    let answer = restore_network(&mut host, level, pos, &archive, &networks).unwrap();
    assert!(answer.contains("already restored"), "{answer}");
    assert_eq!(host.0.attachments.to_nbt(), saved);
}

#[test]
fn paired_and_orphan_trash_menus_cannot_refill_a_replacement() {
    let mut host = fixture_host("minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let pos = POSITION;
    host.0.level.block_entity(pos);
    let material = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let metadata: toml::Table = "[metadata]\nid = 'TRASH_CAN_BLOCK'".parse().unwrap();
    let orphan: toml::Table = "
        paper_inventory = 'original trash menu'
        inventory_preset = 'TRASH_CAN_BLOCK'
        inventory_slots = 1
        paper_items = [{slot=10, id='minecraft:gravel', count=1, data_version=4903, components={}}]
    "
    .parse()
    .unwrap();
    let mut paired = orphan.clone();
    paired.extend(metadata.clone());
    let networks = Mutex::new(Networks::default());

    restore_network(&mut host, level, pos, &paired, &networks).unwrap();
    let mut saved = host.0.attachments.to_nbt();
    let Tag::Compound(attachments) = saved.get_mut(&"slimefun".into()).unwrap() else {
        panic!("Slimefun attachments")
    };
    assert!(attachments.remove(&"trash_contents".into()).is_some());
    attachments.remove(&"network_state".into());
    host.0.attachments = mod_api::Attachments::from_nbt(saved);
    host.0.level.remove_block_entity(pos);
    host.0.level.block_entity(pos);
    let restarted = Mutex::new(Networks::default());
    restore_network(&mut host, level, pos, &metadata, &restarted).unwrap();
    let before = host.0.attachments.to_nbt();
    let answer = restore_network(&mut host, level, pos, &paired, &restarted).unwrap();
    assert_eq!(host.0.attachments.to_nbt(), before);
    assert!(answer.contains("already restored"), "{answer}");
    let answer = restore_orphan_inventory(&mut host, level, pos, &orphan, &restarted).unwrap();
    assert_eq!(host.0.attachments.to_nbt(), before);
    assert!(answer.contains("already restored"), "{answer}");
}

#[test]
fn an_enchanting_machine_cannot_claim_an_ancient_altar() {
    let mut host = fixture_host("minecraft:enchanting_table");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    host.0.level.block_entity(POSITION);
    host.1.other_marker = Some("ancient_altar_device");
    let networks = Mutex::new(Networks::default());
    for id in ["AUTO_ENCHANTER", "AUTO_DISENCHANTER_2"] {
        let row = format!("[metadata]\nid='{id}'").parse().unwrap();
        assert!(restore_record(&mut host, level, POSITION, &row, &networks).is_err());
        assert!(host.0.attachments.to_nbt().is_empty());
        assert!(host.1.files.lock().unwrap().is_empty());
    }
    host.1.other_marker = None;
    let machine = "[metadata]\nid='AUTO_ENCHANTER'".parse().unwrap();
    restore_record(&mut host, level, POSITION, &machine, &networks).unwrap();
    assert!(!host.0.attachments.to_nbt().is_empty());
}

#[test]
fn neither_android_interface_can_claim_an_installed_dispenser_device() {
    for id in ["ANDROID_INTERFACE_FUEL", "ANDROID_INTERFACE_ITEMS"] {
        let mut host = fixture_host("minecraft:dispenser");
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let level = host.0.level.level();
        host.0.level.block_entity(POSITION);
        let networks = Mutex::new(Networks::default());
        let row = format!("[metadata]\nid='{id}'").parse().unwrap();
        for marker in ["ancient_altar_device", "block_placer"] {
            host.1.other_marker = Some(marker);
            assert!(restore_record(&mut host, level, POSITION, &row, &networks).is_err());
            assert!(host.0.attachments.to_nbt().is_empty());
            assert!(host.1.files.lock().unwrap().is_empty());
        }
        host.1.other_marker = None;
        restore_record(&mut host, level, POSITION, &row, &networks).unwrap();
        assert!(!host.0.attachments.to_nbt().is_empty());
    }
}

#[test]
fn both_restore_commands_refuse_stray_inventories_before_registering_a_manager() {
    let mut host = fixture_host("minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    host.0.level.block_entity(POSITION);
    let networks = Mutex::new(Networks::default());
    let before = host.0.attachments.to_nbt();
    let path = chunk_file("minecraft:overworld", POSITION);
    for menu in [
        "paper_inventory='original'\ninventory_preset='ELECTRIC_GOLD_PAN'\ninventory_slots=1\npaper_items=[{slot=19,id='minecraft:gravel',data_version=4903,count=1,components={}}]",
        "paper_inventory='damaged'\ninventory_slots=0\npaper_items=[]\npaper_item_issues=['Slot 023: invalid']",
        "paper_inventory='empty'\ninventory_preset='OTHER_MENU'\ninventory_slots=0\npaper_items=[]",
        "",
    ] {
        let archive = format!(
            "format=1\ndimension='minecraft:overworld'\n[[records]]\nposition={POSITION:?}\n{menu}\n[records.metadata]\nid='CARGO_MANAGER'"
        );
        host.1
            .files
            .lock()
            .unwrap()
            .insert(path.clone(), archive.into_bytes());
        let files = host.1.files.lock().unwrap().clone();
        let single = at(
            &mut host,
            level,
            POSITION,
            "restore-network",
            None,
            &networks,
        );
        let batch = restore_chunk(&mut host, level, POSITION, 0, &networks).unwrap();
        if menu.is_empty() {
            assert!(single.is_ok(), "{single:?}");
            assert!(batch[0].contains("1 restored | 0 refused"), "{batch:?}");
            assert_ne!(host.0.attachments.to_nbt(), before);
        } else {
            let error = single.unwrap_err();
            assert!(batch[0].contains("0 restored | 1 refused"), "{batch:?}");
            assert!(batch[1].ends_with(&error), "{batch:?}");
            assert_eq!(host.0.attachments.to_nbt(), before);
            assert_eq!(*host.1.files.lock().unwrap(), files);
        }
    }
}

#[test]
fn assembler_retries_ignore_only_verified_buttons_and_never_refill_materials() {
    let mut host = fixture_host("minecraft:iron_block");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    host.0
        .registries
        .resolve_items(
            [
                "minecraft:iron_block",
                "minecraft:redstone",
                "minecraft:gunpowder",
            ]
            .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    let archive = |icon: &str, title: &str, verb: &str, count: u32| {
        format!(r#"
            paper_inventory = 'assembler'
            inventory_preset = 'IRON_GOLEM_ASSEMBLER'
            inventory_slots = 2
            paper_items = [
                {{slot=25, id='minecraft:iron_block', count={count}, data_version=4903, components={{}}}},
                {{slot=22, id='minecraft:{icon}', count=1, data_version=4903, components={{'minecraft:custom_name'='"{title}"', 'minecraft:lore'='["","§e> Click to {verb} this Machine"]'}}}},
            ]
            [metadata]
            id = 'IRON_GOLEM_ASSEMBLER'
            enabled = 'true'
        "#).parse::<toml::Table>().unwrap()
    };
    let on = archive("redstone", "§7Enabled: §2✔", "disable", 3);
    let off = archive("gunpowder", "§7Enabled: §4✘", "enable", 3);
    let networks = Mutex::new(Networks::default());
    restore_network(&mut host, level, POSITION, &on, &networks).unwrap();
    // The machine has been dismantled. Only the chunk receipt survives a restart.
    let mut saved = host.0.attachments.to_nbt();
    let Tag::Compound(entries) = saved.get_mut(&"slimefun".into()).unwrap() else {
        panic!("Slimefun attachments")
    };
    entries.retain(|key, _| key == &MENU_RECEIPTS.name.into());
    assert_eq!(entries.len(), 1);
    host.0.attachments = mod_api::Attachments::from_nbt(saved.clone());
    let restarted = Mutex::new(Networks::default());
    let result = restore_network(&mut host, level, POSITION, &off, &restarted).unwrap();
    assert!(result.contains("already restored"), "{result}");
    for conflict in [
        archive("gunpowder", "§7Enabled: §4✘", "enable", 4),
        archive("redstone", "§7Enabled: §2✔", "replace", 3),
        archive("iron_block", "§7Enabled: §2✔", "disable", 3),
    ] {
        assert!(restore_network(&mut host, level, POSITION, &conflict, &restarted).is_err());
    }
    assert_eq!(host.0.attachments.to_nbt(), saved);
}

#[test]
fn an_old_cargo_receipt_upgrades_only_on_an_exact_replay_and_preserves_the_new_owner() {
    let mut host = fixture_host("minecraft:player_wall_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    host.0.level.block_entity(POSITION);
    host.0
        .registries
        .resolve_items(
            [
                "minecraft:white_wool",
                "minecraft:orange_wool",
                "minecraft:gravel",
            ]
            .map(|id| Identifier::parse(id).unwrap()),
        )
        .unwrap();
    let menu = |color: &str, channel: i32, slot: i32| {
        format!(r#"
            paper_inventory='old cargo node'
            inventory_preset='CARGO_NODE_INPUT'
            inventory_slots=2
            paper_items=[
                {{slot={slot}, id='minecraft:gravel', count=1, data_version=4903, components={{}}}},
                {{slot=42, id='minecraft:{color}_wool', count=1, data_version=4903, components={{'minecraft:custom_name'='"Channel ID: {channel}"'}}}},
            ]
        "#).parse::<toml::Table>().unwrap()
    };
    let original = menu("white", 1, 19);
    let changed_button = menu("orange", 2, 19);
    // dev.86 included all entries, even the channel icon, in the digest.
    prepare_menu_receipt(&mut host, POSITION, &original, "CARGO_NODE_INPUT")
        .unwrap()
        .unwrap()
        .save(&mut host)
        .unwrap();
    let replacement = "[metadata]\nid='CARGO_NODE_INPUT'\nfrequency='5'\nowner='24176106-64f3-4bf2-a9a8-5843823f162a'"
        .parse().unwrap();
    let networks = Mutex::new(Networks::default());
    restore_network(&mut host, level, POSITION, &replacement, &networks).unwrap();
    let before = host.0.attachments.to_nbt();
    let retry = |host: &mut OrphanHost, row: &toml::Table| {
        restore_orphan_inventory(host, level, POSITION, row, &networks)
    };
    assert!(retry(&mut host, &changed_button).is_err());
    assert_eq!(host.0.attachments.to_nbt(), before);
    assert!(
        retry(&mut host, &original)
            .unwrap()
            .contains("already restored")
    );
    let upgraded = host.0.attachments.to_nbt();
    assert_eq!(saved_cargo(&upgraded), saved_cargo(&before));
    host.0.attachments = mod_api::Attachments::from_nbt(upgraded.clone());
    assert!(
        retry(&mut host, &changed_button)
            .unwrap()
            .contains("already restored")
    );
    assert!(retry(&mut host, &menu("orange", 2, 20)).is_err());
    assert!(retry(&mut host, &menu("orange", 1, 19)).is_err());
    assert_eq!(host.0.attachments.to_nbt(), upgraded);
}

fn product_skull(value: Tag) -> Compound {
    Compound::from([(
        "PublicBukkitValues".into(),
        Tag::compound([("slimefun:slimefun_block", value)]),
    )])
}

#[test]
fn a_cargo_manager_cannot_take_over_a_product_or_a_different_paper_head() {
    let mut host = fixture_host("minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    host.0.level.block_entity(POSITION);
    let networks = Mutex::new(Networks::default());
    let archive = format!(
        "format=1\ndimension='minecraft:overworld'\n[[records]]\nposition={POSITION:?}\n[records.metadata]\nid='CARGO_MANAGER'"
    );
    host.1.files.lock().unwrap().insert(
        chunk_file("minecraft:overworld", POSITION),
        archive.into_bytes(),
    );
    let files = host.1.files.lock().unwrap().clone();
    let before = host.0.attachments.to_nbt();
    for (marker, skull) in [
        (Some("placed_produce"), Compound::new()),
        (None, product_skull(Tag::String("FERTILIZER_CARROT".into()))),
        (None, product_skull(Tag::String("CHEESE".into()))),
        (None, product_skull(Tag::Int(2))),
        (
            None,
            Compound::from([("PublicBukkitValues".into(), Tag::Int(3))]),
        ),
    ] {
        host.1.other_marker = marker;
        host.1.skull = skull;
        let single = at(
            &mut host,
            level,
            POSITION,
            "restore-network",
            None,
            &networks,
        );
        let batch = restore_chunk(&mut host, level, POSITION, 0, &networks).unwrap();
        assert!(single.is_err(), "{single:?}");
        assert!(batch[0].contains("0 restored | 1 refused"), "{batch:?}");
        assert_eq!(host.0.attachments.to_nbt(), before);
        assert_eq!(*host.1.files.lock().unwrap(), files);
    }
    host.1.skull = product_skull(Tag::String("CARGO_MANAGER".into()));
    at(
        &mut host,
        level,
        POSITION,
        "restore-network",
        None,
        &networks,
    )
    .unwrap();
    assert_ne!(host.0.attachments.to_nbt(), before);
}

const PRODUCT: &str = "FERTILIZER_CARROT";

fn product_fixture(id: &str, material: &'static str) -> OrphanHost {
    let mut host = fixture_host(material);
    host.0.level.block_entity(POSITION);
    host.1.files.get_mut().unwrap().insert(
        chunk_file("minecraft:overworld", POSITION),
        format!("format=1\ndimension='minecraft:overworld'\n[[records]]\nposition={POSITION:?}\n[records.metadata]\nid='{id}'\n").into_bytes(),
    );
    host
}

fn confirm_product(
    host: &mut dyn ServerHost,
    level: LevelRef,
    id: &str,
) -> Result<Vec<String>, String> {
    at(
        host,
        level,
        POSITION,
        "restore-placed-product",
        Some(id),
        &Mutex::new(Networks::default()),
    )
}

#[test]
fn each_block_placer_product_is_explicit_and_cannot_be_restored_onto_another_head() {
    let mut host = product_fixture(PRODUCT, "minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let networks = Mutex::new(Networks::default());
    let path = chunk_file("minecraft:overworld", POSITION);
    let fixture = String::from_utf8(host.1.files.get_mut().unwrap()[&path].clone()).unwrap();
    for kind in food_machines::PRODUCE
        .iter()
        .flat_map(|row| [row.food, row.fertilizer])
    {
        let id = kind.id();
        host.0.attachments = Default::default();
        host.1
            .files
            .get_mut()
            .unwrap()
            .insert(path.clone(), fixture.replace(PRODUCT, id).into_bytes());
        host.1.skull = Compound::from([("components".into(), Tag::Compound(Compound::new()))]);
        let batch = restore_chunk(&mut host, level, POSITION, 0, &networks).unwrap();
        assert!(batch[0].contains("0 restored | 1 refused"));
        assert!(host.0.attachments.to_nbt().is_empty());
        let rollback = (&mut host as &mut dyn ServerHost).transaction(|host, _| {
            confirm_product(host, level, id).unwrap();
            Err::<(), _>("rollback product and receipt")
        });
        assert!(rollback.is_err());
        assert!(host.0.attachments.to_nbt().is_empty());
        confirm_product(&mut host, level, id).unwrap();
        let saved = host.0.attachments.to_nbt();
        host.0.attachments = mod_api::Attachments::from_nbt(saved.clone());
        assert!(confirm_product(&mut host, level, id).unwrap()[0].contains("already restored"));
        assert_eq!(host.0.attachments.to_nbt(), saved);
        let entity = host.0.block_entity(level, POSITION).unwrap();
        assert_eq!(food_machines::live_kind(&host, entity), Some(kind));
        for remove in ["placed_produce", MENU_RECEIPTS.name] {
            let mut partial = saved.clone();
            let Tag::Compound(entries) = partial.get_mut(&"slimefun".into()).unwrap() else {
                panic!("missing attachments")
            };
            entries.remove(&remove.into()).unwrap();
            host.0.attachments = mod_api::Attachments::from_nbt(partial.clone());
            assert!(confirm_product(&mut host, level, id).is_err(), "{remove}");
            assert_eq!(host.0.attachments.to_nbt(), partial);
        }
    }
}

#[test]
fn a_confirmed_product_refuses_damaged_saved_identities_without_replacing_them() {
    let mut host = product_fixture(PRODUCT, "minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    for name in ["placed_produce", "network_state", MENU_RECEIPTS.name] {
        let damaged = Compound::from([(
            "slimefun".into(),
            Tag::compound([(name, Tag::compound([("value", Tag::Int(1))]))]),
        )]);
        host.0.attachments = mod_api::Attachments::from_nbt(damaged.clone());
        assert!(
            confirm_product(&mut host, level, PRODUCT).is_err(),
            "{name}"
        );
        assert_eq!(host.0.attachments.to_nbt(), damaged);
        if name == "placed_produce" {
            let row = "[metadata]\nid='CARGO_MANAGER'".parse().unwrap();
            assert!(
                restore_record(
                    &mut host,
                    level,
                    POSITION,
                    &row,
                    &Mutex::new(Networks::default())
                )
                .is_err()
            );
            assert_eq!(host.0.attachments.to_nbt(), damaged);
        }
    }
}

#[test]
fn ambiguous_product_archives_and_nonempty_skulls_require_review() {
    let mut host = product_fixture(PRODUCT, "minecraft:player_head");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    for wrong in ["FERTILIZER_WHEAT", "fertilizer_carrot", "CAN"] {
        assert!(confirm_product(&mut host, level, wrong).is_err());
    }
    let report = "storage-import/duplicate-blocks.json";
    host.1
        .files
        .get_mut()
        .unwrap()
        .insert(report.into(), b"[]".to_vec());
    assert!(
        confirm_product(&mut host, level, PRODUCT)
            .unwrap_err()
            .contains("duplicate")
    );
    host.1.files.get_mut().unwrap().remove(report);
    let path = chunk_file("minecraft:overworld", POSITION);
    let fixture = String::from_utf8(host.1.files.get_mut().unwrap()[&path].clone()).unwrap();
    for extra in [
        "paper_inventory='empty'",
        "null_metadata_keys=['extra']",
        "paper_item_issues=[]",
        "inventory_slots=0",
        "inventory_preset='CARGO_MANAGER'",
    ] {
        let dirty = fixture.replace(
            "[records.metadata]",
            &format!("{extra}\n[records.metadata]"),
        );
        host.1
            .files
            .get_mut()
            .unwrap()
            .insert(path.clone(), dirty.into_bytes());
        assert!(
            confirm_product(&mut host, level, PRODUCT).is_err(),
            "{extra}"
        );
    }
    host.1
        .files
        .get_mut()
        .unwrap()
        .insert(path.clone(), format!("{fixture}owner='old'").into_bytes());
    assert!(confirm_product(&mut host, level, PRODUCT).is_err());
    host.1
        .files
        .get_mut()
        .unwrap()
        .insert(path, fixture.into_bytes());
    for key in [
        "profile",
        "components",
        "note_block_sound",
        "CustomName",
        "PublicBukkitValues",
    ] {
        host.1.skull = Compound::from([(key.into(), Tag::compound([("other", Tag::Int(1))]))]);
        assert!(confirm_product(&mut host, level, PRODUCT).is_err(), "{key}");
    }
    assert!(host.0.attachments.to_nbt().is_empty());
    host.1.skull = product_skull(Tag::String(PRODUCT.into()));
    let networks = Mutex::new(Networks::default());
    let batch = restore_chunk(&mut host, level, POSITION, 0, &networks).unwrap();
    assert!(batch[0].contains("1 restored | 0 refused"), "{batch:?}");
    assert!(confirm_product(&mut host, level, PRODUCT).is_err());
}

#[test]
fn blank_lore_compatibility_is_limited_to_single_key_string_wrappers() {
    let unwrap_lore_strings = |value| paper_text::normalize("minecraft:lore", value);
    assert_eq!(
        unwrap_lore_strings(r#"[ { "" : '' },{text:"中,{\"\":\"\"}",color:yellow},{'':''} ]"#)
            .unwrap(),
        r#"[ '',{text:"中,{\"\":\"\"}",color:yellow},'' ]"#
    );
    assert_eq!(
        unwrap_lore_strings(
            r#"[{"":"x"},{"":" "},{'':'it\'s }, {'},{"":"\"中\\\""}, {text:"{,}",extra:[{"":""}]}]"#
        )
        .unwrap(),
        r#"["x"," ",'it\'s }, {',"\"中\\\"", {text:"{,}",extra:[""]}]"#
    );
    for unchanged in [
        r#"[{"":"","data":1}]"#,
        r#"[{"":"x","":"y"}]"#,
        r#"[{"":"x" "extra":1}]"#,
        r#"[{"":"unfinished}]"#,
        r#"[{"":"x"}"next"]"#,
        r#"[{" ": "x"}]"#,
        r#"[{"": ["x"]}]"#,
        r#"[{"":{"":""}}]"#,
        r#"[{"":1}]"#,
        r#"[{text:'{"":""}',unrelated:[{"":""}]}]"#,
        r#"[["",{"":""}]]"#,
        r#"[{"text":""}]"#,
        r#"["",{"text":"X"}]"#,
    ] {
        assert_eq!(unwrap_lore_strings(unchanged), None, "{unchanged}");
    }
}

fn archived_material(lore: &str) -> toml::Table {
    format!(
        r#"
        paper_inventory = 'materials'
        inventory_preset = 'ELECTRIC_GOLD_PAN_2'
        inventory_slots = 1
        [[paper_items]]
        slot = 19
        id = 'minecraft:gravel'
        count = 3
        data_version = 4903
        [paper_items.components]
        'minecraft:custom_name' = '"§a矿砂"'
        'minecraft:lore' = '{lore}'
        [metadata]
        id = 'ELECTRIC_GOLD_PAN_2'
        "#
    )
    .parse()
    .unwrap()
}

#[test]
fn wrapped_blank_lines_do_not_discard_a_player_stack_or_its_other_components() {
    let mut host = fixture_host(CARRIER);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let material = Identifier::parse("minecraft:gravel").unwrap();
    host.0.registries.resolve_items([material.clone()]).unwrap();
    let mut row = archived_material(r#"["第一行",{"":""},{"":"§e最后一行"},{"":" "}]"#);
    row.remove("metadata");
    row.remove("inventory_preset");
    row.remove("paper_inventory");
    row["paper_items"][0]["slot"] = 8.into();
    let raw = row.clone();
    let slots = decode_archived_slots(&host, &row, 9).unwrap();
    let mut expected = ItemStack::new(host.item_key(&material).unwrap(), 3).unwrap();
    expected
        .apply_components(&Compound::from([
            ("minecraft:custom_name".into(), Tag::String("§a矿砂".into())),
            (
                "minecraft:lore".into(),
                Tag::List(
                    ["第一行", "", "§e最后一行", " "]
                        .map(|line| Tag::String(line.into()))
                        .to_vec(),
                ),
            ),
        ]))
        .unwrap();
    assert_eq!(slots, BTreeMap::from([(8, expected)]));
    assert_eq!(row, raw);
    assert!(decode_archived_slots(&host, &row, 8).is_err());
    row["paper_items"][0]["components"]["minecraft:custom_name"] = r#"{"":""}"#.into();
    assert!(decode_archived_slots(&host, &row, 9).is_err());
}

#[test]
fn wrapped_material_lore_is_inventory_and_still_counts_toward_the_receipt() {
    let mut host = fixture_host(CARRIER);
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let level = host.0.level.level();
    let networks = Mutex::new(Networks::default());
    host.0
        .registries
        .resolve_items([Identifier::parse("minecraft:gravel").unwrap()])
        .unwrap();
    let row = archived_material(r#"[{"":""},"§eMaterial"]"#);
    let before = host.0.attachments.to_nbt();
    for lore in [
        r#"[{"":"","extra":1},"§eMaterial"]"#,
        r#"[{"":""},{"":{"":""}}]"#,
        r#"[{"":""}] trailing"#,
    ] {
        let bad = archived_material(lore);
        assert!(restore_record(&mut host, level, POSITION, &bad, &networks).is_err());
        assert_eq!(host.0.attachments.to_nbt(), before);
    }
    let mut bad_slot = row.clone();
    bad_slot["paper_items"][0]["slot"] = 22.into();
    assert!(restore_record(&mut host, level, POSITION, &bad_slot, &networks).is_err());
    assert_eq!(host.0.attachments.to_nbt(), before);
    let restored = restore_record(&mut host, level, POSITION, &row, &networks).unwrap();
    assert!(
        restored.contains("1 archived Paper menu slots"),
        "{restored}"
    );
    let saved = host.0.attachments.to_nbt();
    let stack = saved
        .get(&"slimefun".into())
        .unwrap()
        .get("machine_positions")
        .and_then(|entries| entries.get("value"))
        .and_then(|positions| positions.get("770,112,132"))
        .and_then(|menu| menu.get("19"))
        .unwrap();
    let decoded = decode_archived_slots(&host, &row, 54).unwrap();
    assert_eq!(stack, &Tag::Compound(decoded[&19].to_nbt(&host).unwrap()));
    let mut orphan = row.clone();
    orphan.remove("metadata");
    let replay = restore_record(&mut host, level, POSITION, &orphan, &networks).unwrap();
    assert!(replay.contains("already restored"));
    let changed = archived_material(r#"[{"":""},"§eChanged"]"#);
    assert!(restore_record(&mut host, level, POSITION, &changed, &networks).is_err());
    assert_eq!(host.0.attachments.to_nbt(), saved);
}

#[test]
fn mixed_text_in_paper_controls_and_nested_stacks_keeps_the_other_fields_verbatim() {
    let title = r#"{text:"",extra:[{text:"Type: ",color:"gray"},{"":"Whitelist"}]}"#;
    let expected = r#"{text:"",extra:[{text:"Type: ",color:"gray"},"Whitelist"]}"#;
    assert_eq!(
        paper_text::normalize("minecraft:custom_name", title).as_deref(),
        Some(expected)
    );

    let contents = r#"[
        {slot:0,item:{id:"minecraft:bundle",count:1,components:{
            'minecraft:bundle_contents':[{id:"minecraft:gravel",count:3,"components":{
                "minecraft:lore":[{"":" "},{text:"物品",extra:[{'':'it\'s ，},{'}]}],
                "minecraft:custom_data":{note:'{"":""}',flags:[I;1,2]}
            }}]
        }}},
        {slot:4,item:{id:"minecraft:crossbow",components:{
            "minecraft:charged_projectiles":[{id:"minecraft:arrow",components:{
                "minecraft:custom_name":{text:"",extra:[{"":"箭"}]}
            }}]
        }}}
    ]"#;
    let expected = contents
        .replace(r#"{"":" "}"#, r#"" ""#)
        .replace(r#"{'':'it\'s ，},{'}"#, r#"'it\'s ，},{'"#)
        .replace(r#"{"":"箭"}"#, r#""箭""#);
    let normalized = paper_text::normalize("minecraft:container", contents).unwrap();
    assert_eq!(normalized, expected);
    assert_eq!(
        paper_text::normalize("minecraft:container", &normalized),
        None
    );
}

#[test]
fn paper_text_wrappers_are_only_unpacked_on_item_and_text_paths() {
    for (name, value) in [
        ("minecraft:lore", r#"[{"":"x"}] trailing"#),
        ("minecraft:lore", r#"[{"":"x"},{text:"foo"]"#),
        ("minecraft:custom_name", r#"{"":"Title"}"#),
        (
            "minecraft:custom_name",
            r#"{text:"",extra:[{"":"x",click_event:{}}]}"#,
        ),
        (
            "minecraft:custom_name",
            r#"{text:"",extra:[{"":{"":"x"}}]}"#,
        ),
        (
            "minecraft:custom_name",
            r#"{text:"",hover_event:{extra:[{"":"x"}]}}"#,
        ),
        ("minecraft:custom_data", r#"{extra:[{"":"x"}]}"#),
        (
            "minecraft:container",
            r#"[{components:{"minecraft:lore":[{"":"x"}]}}]"#,
        ),
        (
            "minecraft:bundle_contents",
            r#"[{id:"minecraft:stone",components:{"minecraft:custom_data":{"minecraft:lore":[{"":"x"}]}}}]"#,
        ),
        (
            "minecraft:bundle_contents",
            r#"[{components:{"minecraft:custom_name":{"":"x"}}}]"#,
        ),
        (
            "minecraft:charged_projectiles",
            r#"[{components:{"minecraft:lore":[{"":"x",extra:1}]}}]"#,
        ),
    ] {
        assert_eq!(paper_text::normalize(name, value), None, "{name}: {value}");
    }
}
