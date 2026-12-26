// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use mod_api::{
    __private::game::BackendRefOf,
    Backend, BackendMutRef, BackendRef, BlockSide, Host, Identifier, TransactionSeal,
    prelude::{
        BlockEntitiesHost, ItemsBackend, ItemsHost, KeysBackend, LevelsBackend,
        LevelsClientBackend, ModStateHost, ModStateServerHost,
    },
    testing::FakeHost,
};

// The node touches the left half. Its 54-slot view starts on the right, in another chunk.
const LEFT: Position = [15, 70, 0];
const RIGHT: Position = [16, 70, 0];
const OUTPUT: Position = [15, 70, 3];

// Add the chest properties that the ordinary FakeHost does not store. Keep all inventory
// reads, writes and nested commit/abort handling on the same fake game.
struct Chest(FakeHost);

impl Host for Chest {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(BackendRef::of(self))
    }
}
impl ServerHost for Chest {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        self.0.backend_mut()
    }
}
impl Backend for Chest {}
mod_api::impl_host_areas!(Chest, except(block_entities, items, mod_state));
mod_api::impl_server_host_areas!(Chest, except(mod_state));
mod_api::impl_backend_areas!(Chest, except(items, keys, levels));
impl LevelsClientBackend for Chest {}
impl LevelsBackend for Chest {
    fn level_in_place(&self, level: LevelRef) -> bool {
        self.0.level_in_place(level)
    }
    fn level_block_property(&self, _: LevelRef, pos: Position, key: &str) -> Option<String> {
        assert_eq!(pos, LEFT);
        match key {
            "type" => Some("left".into()),
            "facing" => Some("north".into()),
            _ => None,
        }
    }
}
impl BlockEntitiesHost for Chest {
    fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
        self.0.block_entity(level, pos)
    }
}
impl ItemsBackend for Chest {
    fn container_size(&self, at: BlockSide) -> Option<usize> {
        self.0.container_size(at)
    }
    fn container_stack(&self, at: BlockSide, slot: usize) -> Option<ItemStack> {
        self.0.container_stack(at, slot)
    }
    fn container_capacity(&self, at: BlockSide, slot: usize, stack: &ItemStack) -> u32 {
        self.0.container_capacity(at, slot, stack)
    }
}
impl KeysBackend for Chest {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.0.item_key_id(key)
    }
}
impl ItemsHost for Chest {
    fn max_stack_size(&self, key: ItemKey) -> Option<u32> {
        self.0.max_stack_size(key)
    }
    fn item_default_component(&self, key: ItemKey, name: &str) -> Option<Tag> {
        self.0.item_default_component(key, name)
    }
}
impl ModStateHost for Chest {
    fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
        &mut self.0.attachments
    }
}
impl ModStateServerHost for Chest {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.0.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.0.transaction_close(seal, commit);
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.0.transaction_depth(tx)
    }
}

#[test]
fn cargo_rechecks_the_other_chest_half_before_returning_a_partial_shipment() {
    for (allowed, full) in [(false, false), (false, true), (true, false)] {
        let mut host = Chest(FakeHost::new());
        let level = host.0.level.level();
        let stone = Identifier::parse("minecraft:stone").unwrap();
        let dirt = Identifier::parse("minecraft:dirt").unwrap();
        host.0
            .registries
            .resolve_items([stone.clone(), dirt.clone()])
            .unwrap();
        let item = host.0.item_key(&stone).unwrap();
        let stone = |count| ItemStack::new(item, count);
        let blocker = ItemStack::of(host.0.item_key(&dirt).unwrap());
        let slots = &mut host
            .0
            .level
            .block_entity(LEFT)
            .with_items(54)
            .items
            .as_mut()
            .unwrap()
            .slots;
        // Withdrawal sees slot 27 first. Simulate a storage write occupying it
        // and creating a partial stack in slot 0 before the shipment returns.
        slots[27] = stone(3);
        if full {
            slots[28..].fill(Some(blocker.clone()));
        }
        let initial = slots.clone();
        host.0.level.block_entity(RIGHT);
        host.0
            .level
            .block_entity(OUTPUT)
            .with_items(1)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = stone(63);
        let terminal = |pos, kind| Terminal {
            pos,
            inventory: pos,
            kind,
            options: CargoSettings::legacy(0, true),
            filter: None,
        };
        let input = terminal(LEFT, InventoryKind::Chest);
        let outputs = [Some(terminal(OUTPUT, InventoryKind::Ordinary))];
        let mut requests = Vec::new();
        let cursor = route_with_overflow(
            &mut host,
            level,
            &input,
            &outputs,
            |_, output| output.as_ref(),
            0,
            true,
            |host, from, to, stack| {
                requests.push((from, to, stack.count()));
                if to == RIGHT {
                    return allowed;
                }
                assert_eq!(to, OUTPUT);
                let inventory = level.capability(host, &ITEMS, LEFT, None).unwrap();
                host.transaction(|host, tx| {
                    assert_eq!(
                        inventory.insert(host, tx, 27, &ItemResource::of(&blocker), 1),
                        1
                    );
                    assert_eq!(
                        inventory.insert(host, tx, 0, &ItemResource::of(stack), 63),
                        63
                    );
                    Ok::<_, ()>(())
                })
                .unwrap();
                true
            },
            |_, _| panic!("denied returns must not spill items"),
        );
        assert_eq!(cursor, None);
        let source = level.capability(&mut host, &ITEMS, LEFT, None).unwrap();
        let output = level.capability(&mut host, &ITEMS, OUTPUT, None).unwrap();
        let mut expected = initial;
        if !full {
            expected[0] = stone(if allowed { 64 } else { 63 });
            expected[27] = Some(blocker);
            if allowed {
                // Vanilla fills the first available slot after merging.
                expected[1] = stone(1);
            } else {
                expected[28] = stone(2);
            }
        }
        assert_eq!(source.size(&mut host), 54);
        assert_eq!(
            host.0
                .level
                .block_entity_at(LEFT)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots,
            expected
        );
        assert_eq!(output.amount(&mut host, 0), if full { 63 } else { 64 });
        assert_eq!(requests, [(LEFT, OUTPUT, 3), (LEFT, RIGHT, 2)]);
    }
}
