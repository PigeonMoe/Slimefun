// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    GameMode, Hand, HostTransaction, ItemKey, ItemPlace, ItemResource, ItemStack, PlayerRef,
    ServerHost, Transaction,
};

use crate::{factory::experience_collector, items::item_id, medical::HEAVY_CREAM};

// CauldronListener checks CAULDRON. Horizon handles the actual dye
// removal on WATER_CAULDRON. Use the four entries in leather_armor.json.
pub(crate) fn protects_armor_color(host: &dyn mod_api::Host, stack: &ItemStack) -> bool {
    matches!(
        stack.item().id(host).as_str(),
        "minecraft:leather_helmet"
            | "minecraft:leather_chestplate"
            | "minecraft:leather_leggings"
            | "minecraft:leather_boots"
    ) && crate::guide::blocks_vanilla_station(stack)
}

// Paper's CraftBlockType.isInteractable checks for a useItemOn or
// useWithoutItem override anywhere in the vanilla block's class hierarchy.
// It does not depend on the held item, crouching, or whether a menu opens.
fn paper_interactable(material: &str) -> bool {
    let Some(name) = material.strip_prefix("minecraft:") else {
        return false;
    };
    matches!(name,
        "anvil" | "chipped_anvil" | "damaged_anvil" | "barrel" | "beacon" | "bee_nest"
        | "beehive" | "bell" | "blast_furnace" | "brewing_stand" | "cake" | "campfire"
        | "candle" | "candle_cake" | "cartography_table" | "cauldron" | "chain_command_block"
        | "chest" | "chiseled_bookshelf" | "command_block" | "comparator" | "composter"
        | "crafter" | "crafting_table" | "daylight_detector" | "decorated_pot"
        | "deepslate_redstone_ore" | "dispenser" | "dragon_egg" | "dropper"
        | "enchanting_table" | "ender_chest" | "flower_pot" | "furnace" | "grindstone"
        | "hopper" | "jigsaw" | "jukebox" | "lava_cauldron" | "lectern" | "lever" | "light"
        | "loom" | "note_block" | "powder_snow_cauldron" | "pumpkin" | "redstone_ore"
        | "redstone_wire" | "repeater" | "repeating_command_block" | "respawn_anchor"
        | "smithing_table" | "smoker" | "soul_campfire" | "stonecutter" | "structure_block"
        | "sweet_berry_bush" | "test_block" | "test_instance_block" | "tnt" | "trapped_chest"
        | "vault" | "water_cauldron" | "cave_vines" | "cave_vines_plant"
    ) || name.starts_with("potted_")
        || [
            "_bed", "_button", "_candle", "_candle_cake", "_door", "_fence", "_fence_gate",
            "_shelf", "_sign", "_trapdoor", "copper_chest", "copper_golem_statue", "shulker_box",
        ].iter().any(|suffix| name.ends_with(suffix))
}

// KnowledgeFlask cancels even on a chest (without filling); HeavyCream
// leaves the chest alone. Both check the material before the block is used.
pub(crate) fn cancel_flask_or_cream_use(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    held: &ItemStack,
    clicked: Option<&str>,
) -> bool {
    if HEAVY_CREAM.matches(host, held) {
        return !clicked.is_some_and(paper_interactable);
    }
    if !experience_collector::FLASK_OF_KNOWLEDGE.matches(host, held) {
        return false;
    }
    fill_flask_if_allowed(host, player, hand, held, clicked);
    true
}

pub(crate) fn fill_multi_tool_flask(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    charged: &ItemStack,
    clicked: Option<[i32; 3]>,
) {
    let material = if let Some(pos) = clicked {
        let Some(block) = player.level(host).and_then(|level| level.block(host, pos)) else {
            return;
        };
        Some(block.id(host))
    } else {
        None
    };
    fill_flask_if_allowed(host, player, hand, charged, material.as_deref());
}

fn fill_flask_if_allowed(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    held: &ItemStack,
    clicked: Option<&str>,
) {
    if !clicked.is_some_and(paper_interactable)
        && matches!(
            player.game_mode(host),
            Some(GameMode::Survival | GameMode::Adventure | GameMode::Creative)
        )
    {
        experience_collector::fill_flask(host, player, hand, held);
    }
}

// A stock client also sends its air-use packet when its own block
// prediction passes. That packet can follow the first across server ticks.
const FALLTHROUGH_MS: u64 = 150;

#[derive(Default)]
pub(crate) struct ItemClicks(Mutex<BTreeMap<(u128, bool), BlockUse>>);

struct BlockUse {
    time: u64,
    item: ItemKey,
    id: String,
}

impl ItemClicks {
    pub(crate) fn record_block_use(
        &self,
        host: &dyn ServerHost,
        player: u128,
        hand: Hand,
        stack: &ItemStack,
    ) {
        let Some(id) = item_id(stack) else { return };
        self.record(
            host.server_monotonic_millis(),
            player,
            hand,
            stack.item(),
            id,
        );
    }

    fn record(&self, time: u64, player: u128, hand: Hand, item: ItemKey, id: String) {
        let key = (player, hand == Hand::Off);
        self.0
            .lock()
            .unwrap()
            .insert(key, BlockUse { time, item, id });
    }

    pub(crate) fn consume_fallthrough(
        &self,
        host: &dyn ServerHost,
        player: u128,
        hand: Hand,
        stack: &ItemStack,
    ) -> bool {
        self.consume(host.server_monotonic_millis(), player, hand, stack)
    }

    fn consume(&self, now: u64, player: u128, hand: Hand, stack: &ItemStack) -> bool {
        let key = (player, hand == Hand::Off);
        let Some(previous) = self.0.lock().unwrap().remove(&key) else {
            return false;
        };
        now.saturating_sub(previous.time) <= FALLTHROUGH_MS
            && previous.item == stack.item()
            && item_id(stack).as_deref() == Some(previous.id.as_str())
    }

    pub(crate) fn logout(&self, player: u128) {
        let mut map = self.0.lock().unwrap();
        map.remove(&(player, false));
        map.remove(&(player, true));
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

// PlayerInventory.addItem fills matching stacks before the first free slot.
// Only the hotbar and main storage participate, never armor or the off hand.
pub(crate) fn insert_storage(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    player: PlayerRef,
    stack: &ItemStack,
    count: u32,
) -> u32 {
    let resource = ItemResource::of(stack);
    let limit = crate::items::stack_limit(host, stack);
    let mut remaining = count;
    let mut free = Vec::new();
    for slot in 0..36 {
        let place = ItemPlace::PlayerSlot {
            player: player.uuid(),
            slot,
        };
        match place.stack(host) {
            None => free.push((slot, place)),
            Some(other) if resource.matches(&other) => {
                let amount = remaining.min(limit.saturating_sub(other.count()));
                if amount > 0 {
                    remaining -= place.insert(host, tx, &resource, amount);
                    if remaining == 0 {
                        return count;
                    }
                }
            }
            _ => {}
        }
    }
    for (slot, place) in free {
        if remaining == 0 {
            break;
        }
        // A stack without a guest representation can look like an empty cell.
        // PlayerSlot.insert may spill it into the world and still report success.
        if host.player_inventory_slot_empty(player, slot as u32) != Some(true) {
            continue;
        }
        remaining -= place.insert(host, tx, &resource, remaining.min(limit));
    }
    count - remaining
}

pub(crate) fn consume_one(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
    item: &ItemStack,
) -> bool {
    let held = ItemPlace::PlayerHand {
        player: player.uuid(),
        hand,
    };
    host.transaction(|host, tx| {
        (held.extract(host, tx, &ItemResource::of(item), 1) == 1)
            .then_some(())
            .ok_or(())
    })
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medical::{BANDAGE, RAG};
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn flask_and_cream_check_block_use_handlers_even_without_a_menu() {
        for name in [
            "chest", "waxed_weathered_copper_chest", "redstone_ore", "water_cauldron",
            "oak_wall_hanging_sign", "potted_bamboo", "iron_door", "red_candle_cake",
            "chiseled_bookshelf", "oak_shelf", "light", "vault", "nether_brick_fence",
        ] {
            assert!(paper_interactable(&format!("minecraft:{name}")), "{name}");
        }
        for name in [
            "stone", "bookshelf", "iron_block", "player_head", "stone_pressure_plate",
            "carved_pumpkin", "tripwire", "piston", "glass",
        ] {
            assert!(!paper_interactable(&format!("minecraft:{name}")), "{name}");
        }
        assert!(!paper_interactable("other:chest"));
    }

    #[test]
    fn vanilla_snowballs_and_bottles_keep_their_normal_uses() {
        use mod_api::prelude::PlayersHost;

        let mut host = FakeHost::new();
        let materials = ["minecraft:glass_bottle", "minecraft:snowball"];
        host.registries
            .resolve_items(materials.map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host.join(1, 1);
        let player = host.player(1).unwrap();
        for material in materials {
            let stack = crate::items::Kind::Vanilla(material).stack(&host, 1).unwrap();
            for clicked in [None, Some("minecraft:stone"), Some("minecraft:chest")] {
                assert!(!cancel_flask_or_cream_use(
                    &mut host, player, Hand::Main, &stack, clicked
                ));
            }
        }
    }

    #[test]
    fn right_click_consumption_removes_exactly_one_identical_item_from_the_clicked_hand() {
        use crate::snacks::MAGIC_SUGAR;
        use mod_api::prelude::PlayersHost;

        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(MAGIC_SUGAR.material()).unwrap()])
            .unwrap();
        let plain_sugar = crate::items::Kind::Vanilla("minecraft:sugar")
            .stack(&host, 2)
            .unwrap();
        let enchanted_sugar = MAGIC_SUGAR.stack(&host, 2).unwrap();
        let joined = host.join(59, 15);
        joined.slots.insert(0, plain_sugar.clone());
        joined.slots.insert(-106, enchanted_sugar.clone());
        let player = host.player(59).unwrap();

        assert!(!consume_one(
            &mut host,
            player,
            Hand::Main,
            &enchanted_sugar
        ));
        assert!(consume_one(&mut host, player, Hand::Off, &enchanted_sugar));
        let player = host.players.get(59).unwrap();
        assert_eq!(player.slots.get(&0), Some(&plain_sugar));
        assert_eq!(
            player.slots.get(&-106),
            MAGIC_SUGAR.stack(&host, 1).as_ref()
        );
    }

    #[test]
    fn the_same_hand_and_identity_suppress_only_the_following_predicted_packet() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(RAG.material()).unwrap()])
            .unwrap();
        let rag = RAG.stack(&host, 2).unwrap();
        let next = RAG.stack(&host, 1).unwrap();
        let bandage = BANDAGE.stack(&host, 1).unwrap();
        let clicks = ItemClicks::default();
        let record = || clicks.record(1000, 1, Hand::Main, rag.item(), RAG.id().to_owned());
        record();
        assert!(!clicks.consume(1005, 2, Hand::Main, &rag));
        assert!(!clicks.consume(1005, 1, Hand::Off, &rag));
        assert!(clicks.consume(1100, 1, Hand::Main, &next));
        assert!(!clicks.consume(1101, 1, Hand::Main, &next));
        record();
        assert!(!clicks.consume(1151, 1, Hand::Main, &next));
        record();
        assert!(!clicks.consume(1005, 1, Hand::Main, &bandage));
        record();
        clicks.logout(1);
        assert!(!clicks.consume(1010, 1, Hand::Main, &next));
    }
}
