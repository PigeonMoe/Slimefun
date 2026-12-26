// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::item_action::stack_value;
use mod_api::{
    BackendRef, ItemKey, ItemPlace, StackWriteError, Transaction, TransactionSeal,
    prelude::{ItemsHost, ItemsServerHost, ModStateServerHost},
};
use std::collections::VecDeque;

struct Listener {
    game: FakeHost,
    replies: VecDeque<Option<Value>>,
    calls: Vec<(String, Value, Value)>,
}

impl Listener {
    fn new() -> Self {
        mod_api::__private::initialize().unwrap();
        Self {
            game: host(),
            replies: VecDeque::new(),
            calls: Vec::new(),
        }
    }

    fn run(&mut self, id: &str, inputs: &[Option<ItemStack>; 2]) -> Option<(Plan, [ItemStack; 2])> {
        live_plan(
            self,
            machine(id),
            "minecraft:the_end",
            [8, 64, -3],
            [19, 20],
            inputs,
            false,
        )
    }
}

impl Host for Listener {
    fn backend(&self) -> Option<BackendRef<'_>> {
        self.game.backend()
    }
}

impl ServerHost for Listener {}
mod_api::impl_host_areas!(Listener, except(items));
mod_api::impl_server_host_areas!(Listener, except(mod_state, items));

impl ItemsHost for Listener {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }

    fn enchantment_supports(&self, id: &str, item: ItemKey) -> bool {
        self.game.enchantment_supports(id, item)
    }

    fn item_default_component(&self, item: ItemKey, id: &str) -> Option<Tag> {
        self.game.item_default_component(item, id)
    }
}

impl ItemsServerHost for Listener {
    fn scratch_stack(
        &mut self,
        tx: &Transaction,
        stack: ItemStack,
    ) -> Result<Option<ItemPlace>, StackWriteError> {
        assert_eq!(self.game.transaction_current().as_ref(), Some(tx));
        if stack.count() > 64 {
            return Err(StackWriteError::CountExceeded { maximum: 64 });
        }
        Ok(Some(ItemPlace::Scratch(0)))
    }
}

impl ModStateServerHost for Listener {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }

    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit);
    }

    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }

    fn edit_mod_action(&mut self, topic: &str, context: &str, proposed: &str) -> Option<String> {
        self.calls.push((
            topic.to_owned(),
            serde_json::from_str(context).unwrap(),
            serde_json::from_str(proposed).unwrap(),
        ));
        self.replies.pop_front().map_or_else(
            || Some(proposed.to_owned()),
            |reply| reply.map(|value| value.to_string()),
        )
    }
}

#[test]
fn enchanting_edits_the_target_then_the_book_and_charges_the_original_slots() {
    let mut host = Listener::new();
    let sword = Kind::Vanilla(SWORD).stack(&host, 1).unwrap();
    let book = item(&host, ENCHANTED_BOOK, STORED, &[("minecraft:sharpness", 1)]);
    let changed = item(
        &host,
        Kind::Vanilla(SWORD),
        DIRECT,
        &[("minecraft:smite", 2)],
    );
    let stronger = item(&host, ENCHANTED_BOOK, STORED, &[("minecraft:sharpness", 4)]);
    let target = stack_value(&host, &changed).unwrap();
    let process = json!({"item": target, "enchanted_book": stack_value(&host, &stronger).unwrap()});
    host.replies = [Some(target.clone()), Some(process)].into();
    let inputs = [Some(book.clone()), Some(sword.clone())];
    let (plan, ingredients) = host.run("AUTO_ENCHANTER", &inputs).unwrap();
    assert_eq!(ingredients, [changed, stronger]);
    assert_eq!(plan.consumed, [(1, sword, 1), (0, book.clone(), 1)]);
    assert_eq!(host.calls.len(), 2);
    let (topic, context, _) = &host.calls[0];
    assert_eq!(topic, "slimefun:auto_enchant");
    assert_eq!(
        *context,
        json!({
            "machine": "AUTO_ENCHANTER", "dimension": "minecraft:the_end",
            "position": [8, 64, -3], "target_slot": 20, "book_slot": 19,
        })
    );
    assert_eq!(host.calls[1].0, "slimefun:async_auto_enchanter_process");
    assert_eq!(host.calls[1].2["item"], target);
    assert_eq!(
        host.calls[1].2["enchanted_book"],
        stack_value(&host, &book).unwrap()
    );
    let output = levels(&host, &plan.outputs[0], DIRECT).unwrap();
    assert_eq!(output.get(&"minecraft:smite".into()), Some(&Tag::Int(2)));
    assert_eq!(
        output.get(&"minecraft:sharpness".into()),
        Some(&Tag::Int(4))
    );
    assert_eq!(plan.work_ticks, 150);
    assert_eq!(plan.consumed.len(), 2);
    for (slot, stack, count) in plan.consumed {
        assert_eq!(count, 1);
        assert_eq!(
            stack_value(&host, &stack),
            stack_value(&host, inputs[slot].as_ref().unwrap())
        );
    }
}

#[test]
fn live_ingredients_follow_recipe_order_in_both_slot_layouts() {
    let mut host = Listener::new();
    let plain = Kind::Vanilla(SWORD).stack(&host, 1).unwrap();
    let sharp = item(
        &host,
        Kind::Vanilla(SWORD),
        DIRECT,
        &[("minecraft:sharpness", 1)],
    );
    let enchanted = item(&host, ENCHANTED_BOOK, STORED, &[("minecraft:sharpness", 1)]);
    let books = BOOK.stack(&host, 4).unwrap();
    let single = BOOK.stack(&host, 1).unwrap();
    for target_slot in 0..2 {
        let book_slot = 1 - target_slot;
        let mut inputs = [None, None];
        inputs[target_slot] = Some(plain.clone());
        inputs[book_slot] = Some(enchanted.clone());
        let (plan, ingredients) = host.run("AUTO_ENCHANTER", &inputs).unwrap();
        assert_eq!(ingredients, [plain.clone(), enchanted.clone()]);
        assert_eq!(
            plan.consumed,
            [
                (target_slot, plain.clone(), 1),
                (book_slot, enchanted.clone(), 1)
            ]
        );
        inputs[target_slot] = Some(sharp.clone());
        inputs[book_slot] = Some(books.clone());
        let (plan, ingredients) = host.run("AUTO_DISENCHANTER", &inputs).unwrap();
        assert_eq!(ingredients, [single.clone(), sharp.clone()]);
        assert_eq!(
            plan.consumed,
            [
                (book_slot, books.clone(), 1),
                (target_slot, sharp.clone(), 1)
            ]
        );
    }
}

#[test]
fn both_enchantment_gates_veto_before_consumption_and_do_not_fire_on_preview() {
    let mut host = Listener::new();
    let sword = Kind::Vanilla(SWORD).stack(&host, 1).unwrap();
    let book = item(&host, ENCHANTED_BOOK, STORED, &[("minecraft:sharpness", 1)]);
    let inputs = [Some(sword.clone()), Some(book)];
    assert!(next(&host, machine("AUTO_ENCHANTER_2"), &inputs, false).is_some());
    assert!(warning(&host, machine("AUTO_ENCHANTER_2"), &inputs).is_none());
    assert!(host.calls.is_empty());
    host.replies.push_back(None);
    assert!(host.run("AUTO_ENCHANTER_2", &inputs).is_none());
    assert_eq!(host.calls.len(), 1);
    assert_eq!(host.calls[0].1["target_slot"], 19);
    for reply in [
        None,
        Some(json!({})),
        Some(json!({
            "item": stack_value(&host, &sword),
            "enchanted_book": {"id":"minecraft:book","count":1},
        })),
    ] {
        host.replies = [stack_value(&host, &sword), reply].into();
        assert!(host.run("AUTO_ENCHANTER_2", &inputs).is_none());
        assert!(host.replies.is_empty());
    }
    assert_eq!(host.calls.len(), 7);
    assert!(host.run("AUTO_ENCHANTER_2", &inputs).is_some());
}

#[test]
fn candidate_order_precedes_book_matching_and_disenchant_has_no_process_event() {
    let mut host = Listener::new();
    let sword = item(
        &host,
        Kind::Vanilla(SWORD),
        DIRECT,
        &[("minecraft:sharpness", 2)],
    );
    let inputs = [
        Some(sword.clone()),
        Kind::Vanilla("minecraft:stick").stack(&host, 1),
    ];
    for (id, order) in [
        ("AUTO_ENCHANTER", [20, 19]),
        ("AUTO_DISENCHANTER", [19, 20]),
    ] {
        host.calls.clear();
        assert!(host.run(id, &inputs).is_none());
        assert_eq!(
            host.calls
                .iter()
                .map(|call| call.1["target_slot"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            order
        );
    }
    host.calls.clear();
    let pair = [BOOK.stack(&host, 4), Some(sword.clone())];
    host.replies.push_back(None);
    assert!(host.run("AUTO_DISENCHANTER_2", &pair).is_none());
    let changed = item(
        &host,
        Kind::Vanilla(SWORD),
        DIRECT,
        &[("minecraft:smite", 3)],
    );
    host.replies.push_back(stack_value(&host, &changed));
    let (plan, ingredients) = host.run("AUTO_DISENCHANTER_2", &pair).unwrap();
    assert_eq!(ingredients, [BOOK.stack(&host, 1).unwrap(), changed]);
    assert_eq!(
        plan.consumed,
        [(0, BOOK.stack(&host, 4).unwrap(), 1), (1, sword, 1)]
    );
    assert_eq!(host.calls.len(), 2);
    assert!(
        host.calls
            .iter()
            .all(|call| call.0 == "slimefun:auto_disenchant")
    );
    assert_eq!(
        levels(&host, &plan.outputs[1], STORED)
            .unwrap()
            .get(&"minecraft:smite".into()),
        Some(&Tag::Int(3))
    );
    assert_eq!(plan.consumed[0].1.count(), 4);
    assert_eq!(plan.consumed[0].2, 1);
}
