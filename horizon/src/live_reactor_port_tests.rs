// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::network_runtime::{Networks, PLAIN_NODES};
use mod_api::{
    __private::{game::BackendRefOf, parts_installation::block_key},
    Backend, BackendRef, BlockEntityRef, BlockKey, BlockState, BlockStateRecord, Holder,
    Identifier, ItemKey, TransactionSeal,
    prelude::{
        BlockEntitiesHost, ItemsHost, KeysBackend, LevelsBackend, LevelsClientBackend,
        ModStateHost, ModStateServerHost,
    },
    testing::FakeHost,
};

const CORE: Position = [24, 64, 24];
const PORT: Position = [24, 67, 24];

// Give FakeHost a resident cyan terracotta block. Its real chunk marker, energy
// account and menu can then disagree without unloading either half of the pair.
struct LivePort(FakeHost);
impl Host for LivePort {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for LivePort {}
impl Backend for LivePort {}
mod_api::impl_host_areas!(LivePort, except(block_entities, items, mod_state));
mod_api::impl_server_host_areas!(LivePort, except(mod_state));
mod_api::impl_backend_areas!(LivePort, except(keys, levels));
impl LevelsClientBackend for LivePort {}
impl LevelsBackend for LivePort {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.0.level_in_place(level)
    }
    fn dimension_key_id(&self, _: mod_api::DimensionKey) -> Option<String> {
        Some("minecraft:overworld".into())
    }
    fn level_block(&self, _: LevelRef, pos: Position) -> Option<BlockKey> {
        (pos == PORT).then(|| block_key(1))
    }
    fn level_block_state(&self, level: LevelRef, pos: Position) -> Option<BlockState> {
        Some(BlockStateRecord::new(self.level_block(level, pos)?, 0).into())
    }
}
impl KeysBackend for LivePort {
    fn block_key_id(&self, key: BlockKey) -> String {
        assert_eq!(key, block_key(1));
        REACTOR_ACCESS_PORT.material().into()
    }
    fn item_key_id(&self, key: ItemKey) -> String {
        self.0.item_key_id(key)
    }
}
impl BlockEntitiesHost for LivePort {
    fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
        self.0.block_entity(level, pos)
    }
}
impl ItemsHost for LivePort {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.0.item_key(id)
    }
    fn max_stack_size(&self, key: ItemKey) -> Option<u32> {
        self.0.max_stack_size(key)
    }
    fn item_default_component(&self, key: ItemKey, name: &str) -> Option<Tag> {
        self.0.item_default_component(key, name)
    }
}
impl ModStateHost for LivePort {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.0.attachments
    }
}
impl ModStateServerHost for LivePort {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.0.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.0.transaction_close(seal, commit);
    }
}

#[test]
fn an_unverified_live_port_cannot_trigger_a_coolant_failure() {
    let mut host = LivePort(FakeHost::new());
    host.0
        .registries
        .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
        .unwrap();
    let level = host.0.level.level();
    host.0.level.block_entity(CORE);
    let mut networks = Networks::default();
    for (pos, id) in [(CORE, NUCLEAR.item.id()), (PORT, REACTOR_ACCESS_PORT.id())] {
        networks.bind_fixture_node(&mut host, level, pos, id, &toml::Table::new(), true);
    }
    let core = storage(level, CORE, &NUCLEAR);
    let port = port_storage(level, PORT);
    let mut menu = Compound::new();
    assert!(write_stack(
        &host,
        &mut menu,
        COOLANT_SLOTS[0],
        NUCLEAR.coolant.stack(&host, 1)
    ));
    assert!(save(&mut host, port, menu.clone()));
    let marker = Holder::Chunk(super::super::chunk_pos(PORT));
    let original = PLAIN_NODES
        .get_existing(host.attachments(), marker)
        .unwrap()
        .unwrap();
    let key = super::super::position_key(PORT);
    let Tag::Compound(mut stale) = original[&key.as_str().into()].clone() else {
        panic!("expected a registered port");
    };
    stale.insert("energy_generation".into(), Tag::Long(i64::MAX));
    let step = |host: &mut LivePort| {
        host.transaction(|host, tx| poll(host, tx, level, CORE, &NUCLEAR, 0, false))
            .unwrap()
    };
    for damaged in [Tag::Compound(stale), Tag::Int(1)] {
        PLAIN_NODES
            .set(
                host.attachments(),
                marker,
                Compound::from([(key.as_str().into(), damaged)]),
            )
            .unwrap();
        // The previous step does not need the port and can still produce.
        seed_nuclear_reactor(&mut host, level, CORE, Some(COOLANT_DURATION - 2), false);
        assert_eq!(step(&mut host).energy, NUCLEAR.generation);
        // A confirmed dry result must also withhold the stored charge.
        for dry in [false, true] {
            let mut before = data_at(&mut host, core).unwrap();
            let mut op = Operation::load(&before, &NUCLEAR).unwrap().unwrap();
            assert_eq!(op.progress, COOLANT_DURATION - 1);
            op.finish_water(!dry);
            op.store(&mut before);
            assert!(save(&mut host, core, before));
            let before = data_at(&mut host, core).unwrap();
            let result = step(&mut host);
            assert!(!result.melt, "unverified port treated as empty");
            assert!(result.energy == 0 && result.deferred.is_none());
            assert_eq!(result.hold_charge, dry);
            assert_eq!(data_at(&mut host, core), Some(before));
        }
    }
    PLAIN_NODES
        .set(host.attachments(), marker, original)
        .unwrap();
    assert_eq!(live_reactor_port(&mut host, level, PORT), Ok(Some(PORT)));
    assert_eq!(data_at(&mut host, port), Some(menu));
    // Bare cyan terracotta has no port. Lack of coolant must still cause a melt.
    PLAIN_NODES
        .set(host.attachments(), marker, Compound::new())
        .unwrap();
    seed_nuclear_reactor(&mut host, level, CORE, Some(COOLANT_DURATION - 1), false);
    assert!(step(&mut host).melt);
}
