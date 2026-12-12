// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use mod_api::{
    BlockClick, BlockItemPlacePreEvent, BlockState, EntityPlaceEvent, Flow, Hand, Host, ItemClick,
    ItemPart, ItemStack, LevelDimension, LevelRef, PlayerRef, Registrar, ServerHost, TriState,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    ancient_altar, block_placer, food_machines,
    guide::Guide,
    hologram_projector,
    item_action::stack_value,
    items::{Kind, OUTPUT_CHEST, item_id},
    network_recipes::HOLOGRAM_PROJECTOR,
    network_runtime, output_chest,
    pm_profile::uuid_string,
    rainbow, spawner_repair,
};

type Pos = [i32; 3];
const PLACE: &str = "slimefun:block_place";
const BREAK: &str = "slimefun:block_break";
const RIGHT_CLICK: &str = "slimefun:player_right_click";
const CLICK_FALLTHROUGH_MS: u64 = 150;
const MAX_ENCODED_COMPONENTS: usize = 60 * 1024;

#[derive(Default)]
pub(crate) struct Placements(Mutex<BTreeMap<u128, Placement>>);

struct Placement {
    player: PlayerRef,
    dimension: String,
    pos: Pos,
    state: BlockState,
    stack: ItemStack,
    item: &'static str,
}

impl Placements {
    pub(crate) fn forget(&self, uuid: u128) {
        self.0.lock().unwrap().remove(&uuid);
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub(crate) fn capture(&self, host: &mut dyn ServerHost, event: &BlockItemPlacePreEvent<'_>) {
        self.forget(event.player.uuid());
        let Some(item) = placed_stack_kind(host, event.stack) else {
            return;
        };
        let placement = Placement {
            player: event.player,
            dimension: host.dimension().into(),
            pos: event.pos,
            state: event.state,
            stack: event.stack.clone(),
            item: item.id(),
        };
        self.0
            .lock()
            .unwrap()
            .insert(event.player.uuid(), placement);
    }

    /// The scoped SDK hook knows the exact stack; the following global hook
    /// knows whether region protections admitted the placement.
    pub(crate) fn finish(
        &self,
        host: &mut dyn ServerHost,
        event: &EntityPlaceEvent,
        player: PlayerRef,
        guide: &Guide,
    ) -> Flow {
        if event.placer != Some(player.entity()) {
            return Flow::Continue;
        }
        let Some(placement) = self.0.lock().unwrap().remove(&player.uuid()) else {
            return Flow::Continue;
        };
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if event.cancelled
            || placement.player != player
            || placement.dimension != host.dimension()
            || placement.pos != pos
            || placement.state != event.state
        {
            return Flow::Continue;
        }
        let material = placement.stack.item().id(host);
        let network_carrier = network_runtime::PLACEMENT_CARRIERS.contains(&material.as_str())
            || network_runtime::PLAIN_CARRIERS.contains(&material.as_str());
        // NetworkPlacement already checked the exact stack before this part.
        if !network_carrier && guide.refuses_stack_use(host, player, &placement.stack) {
            return Flow::Cancel;
        }
        block_action(
            host,
            PLACE,
            player,
            pos,
            event.state,
            placement.item,
            Some(&placement.stack),
        )
    }
}

#[derive(Clone)]
struct Capture {
    pending: Arc<Placements>,
}

#[mod_api::horizon_part]
impl ItemPart for Capture {
    fn block_item_place_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut BlockItemPlacePreEvent<'_>,
    ) -> Flow {
        self.pending.capture(host, event);
        Flow::Continue
    }
}

pub(crate) fn register(registrar: &mut dyn Registrar, pending: Arc<Placements>) {
    let capture = Capture { pending };
    let carriers = network_runtime::PLACEMENT_CARRIERS
        .iter()
        .copied()
        .chain(network_runtime::PLAIN_CARRIERS.iter().copied())
        .chain(rainbow::placement_carriers())
        .chain([
            OUTPUT_CHEST.material(),
            ancient_altar::ANCIENT_ALTAR.material(),
            ancient_altar::ANCIENT_PEDESTAL.material(),
            hologram_projector::CARRIER,
            spawner_repair::CARRIER,
        ])
        .collect::<std::collections::BTreeSet<_>>();
    for material in carriers {
        let key = registrar.item_key(material);
        registrar.item_part(key, capture.clone());
    }
}

fn placed_stack_kind(host: &dyn Host, stack: &ItemStack) -> Option<Kind> {
    let id = item_id(stack)?;
    let kind = [
        OUTPUT_CHEST,
        block_placer::BLOCK_PLACER,
        ancient_altar::ANCIENT_ALTAR,
        ancient_altar::ANCIENT_PEDESTAL,
        HOLOGRAM_PROJECTOR,
        spawner_repair::REINFORCED_SPAWNER,
    ]
    .into_iter()
    .find(|kind| kind.id() == id)
    .or_else(|| network_runtime::placeable_item(&id))
    .or_else(|| rainbow::block(&id).map(|(_, rainbow)| rainbow.kind))
    .or_else(|| food_machines::product(&id).map(|(kind, _)| kind))?;
    kind.matches(host, stack).then_some(kind)
}

pub(crate) fn placed_id(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
) -> Option<&'static str> {
    let carrier = level.block(host, pos)?.id(host);
    if let Some(kind) = network_runtime::placed_kind(host, level, pos, &carrier) {
        return Some(kind.id());
    }
    if let Some(id) = rainbow::placed::placed_id(host, level, pos) {
        return Some(id);
    }
    if carrier == hologram_projector::CARRIER && hologram_projector::marked(host, level, pos) {
        return Some(HOLOGRAM_PROJECTOR.id());
    }
    let entity = host.block_entity(level, pos)?;
    if carrier == OUTPUT_CHEST.material() && output_chest::live_marker(host, entity) {
        Some(OUTPUT_CHEST.id())
    } else if carrier == block_placer::BLOCK_PLACER.material() && block_placer::marked(host, entity)
    {
        Some(block_placer::BLOCK_PLACER.id())
    } else if carrier == spawner_repair::CARRIER && spawner_repair::live_marker(host, entity) {
        Some(spawner_repair::REINFORCED_SPAWNER.id())
    } else if let Some(kind) =
        food_machines::live_kind(host, entity).filter(|kind| kind.material() == carrier)
    {
        Some(kind.id())
    } else {
        ancient_altar::live_kind(host, level, pos).map(Kind::id)
    }
}

pub(crate) fn break_action(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    pos: Pos,
    state: BlockState,
    id: &str,
    held: Option<&ItemStack>,
) -> Flow {
    block_action(host, BREAK, player, pos, state, id, held)
}

fn block_action(
    host: &mut dyn ServerHost,
    topic: &str,
    player: PlayerRef,
    pos: Pos,
    state: BlockState,
    id: &str,
    stack: Option<&ItemStack>,
) -> Flow {
    let Some(item) = described_stack(host, stack) else {
        return Flow::Cancel;
    };
    let context = json!({
        "player": uuid_string(player.uuid()), "dimension": host.dimension(), "position": pos,
        "block": state.block().id(host), "slimefun_block": id, "item": item,
    });
    if host.mod_action_cancelled(topic, &context.to_string()) {
        Flow::Cancel
    } else {
        Flow::Continue
    }
}

fn described_stack(host: &dyn Host, stack: Option<&ItemStack>) -> Option<Value> {
    let Some(stack) = stack else {
        return Some(Value::Null);
    };
    let mut item = stack_value(host, stack)?;
    // Large books and other heavily customized vanilla items still have a click event.
    if item["components_nbt"]
        .as_str()
        .is_some_and(|encoded| encoded.len() > MAX_ENCODED_COMPONENTS)
    {
        item.as_object_mut()?.remove("components_nbt");
    }
    Some(item)
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Use {
    Default,
    Allow,
    Deny,
}

impl From<TriState> for Use {
    fn from(value: TriState) -> Self {
        match value {
            TriState::Default => Self::Default,
            TriState::True => Self::Allow,
            _ => Self::Deny,
        }
    }
}

impl From<Use> for TriState {
    fn from(value: Use) -> Self {
        match value {
            Use::Default => Self::Default,
            Use::Allow => Self::True,
            Use::Deny => Self::False,
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Uses {
    use_item: Use,
    use_block: Use,
}

impl Uses {
    const DENIED: Self = Self {
        use_item: Use::Deny,
        use_block: Use::Deny,
    };

    fn edit(self, host: &mut dyn ServerHost, context: Option<Value>) -> Self {
        let answer: Self = context
            .and_then(|context| {
                let proposed = serde_json::to_string(&self).ok()?;
                let answer = host.edit_mod_action(RIGHT_CLICK, &context.to_string(), &proposed)?;
                serde_json::from_str(&answer).ok()
            })
            .unwrap_or(Self::DENIED);
        Self {
            use_item: if self.use_item == Use::Deny {
                Use::Deny
            } else {
                answer.use_item
            },
            use_block: if self.use_block == Use::Deny {
                Use::Deny
            } else {
                answer.use_block
            },
        }
    }
}

fn hand_name(hand: Hand) -> &'static str {
    match hand {
        Hand::Main => "MAIN_HAND",
        Hand::Off => "OFF_HAND",
    }
}

fn recognized_item(stack: Option<&ItemStack>) -> Option<String> {
    item_id(stack?).filter(|id| crate::guide::has_stock_item_id(id))
}

pub(crate) fn block_click(
    host: &mut dyn ServerHost,
    click: &BlockClick<'_>,
    block: Option<&str>,
    id: Option<&str>,
    use_item: TriState,
    use_block: TriState,
) -> (TriState, TriState) {
    let uses = Uses {
        use_item: use_item.into(),
        use_block: use_block.into(),
    };
    let context = described_stack(host, click.stack).map(|item| json!({
        "action": "RIGHT_CLICK_BLOCK", "player": uuid_string(click.player),
        "dimension": network_runtime::dimension_name(&click.dimension), "hand": hand_name(click.hand),
        "position": click.pos, "face": click.hit.face, "block": block,
        "slimefun_block": id, "slimefun_item": recognized_item(click.stack), "item": item,
    }));
    let answer = uses.edit(host, context);
    (answer.use_item.into(), answer.use_block.into())
}

pub(crate) fn air_click(
    host: &mut dyn ServerHost,
    click: &ItemClick<'_>,
    cancelled: bool,
) -> TriState {
    let uses = Uses {
        use_item: if cancelled { Use::Deny } else { Use::Default },
        use_block: Use::Deny,
    };
    let context = described_stack(host, Some(click.stack)).map(|item| json!({
        "action": "RIGHT_CLICK_AIR", "player": uuid_string(click.player),
        "dimension": network_runtime::dimension_name(&click.dimension), "hand": hand_name(click.hand),
        "position": Value::Null, "face": Value::Null, "block": Value::Null, "slimefun_block": Value::Null,
        "slimefun_item": recognized_item(Some(click.stack)), "item": item,
    }));
    uses.edit(host, context).use_item.into()
}

#[derive(Default)]
pub(crate) struct Clicks(Mutex<BTreeMap<(u128, bool), Click>>);

struct Click {
    stack: ItemStack,
    dimension: LevelDimension,
    time: u64,
    deny_item: bool,
}

impl Clicks {
    pub(crate) fn remember(&self, host: &dyn ServerHost, click: &BlockClick<'_>, deny_item: bool) {
        let key = (click.player, click.hand == Hand::Off);
        let state = click.stack.map(|stack| Click {
            stack: stack.clone(),
            dimension: click.dimension.clone(),
            time: host.server_monotonic_millis(),
            deny_item,
        });
        let mut clicks = self.0.lock().unwrap();
        if let Some(state) = state {
            clicks.insert(key, state);
        } else {
            clicks.remove(&key);
        }
    }

    pub(crate) fn take(&self, host: &dyn ServerHost, click: &ItemClick<'_>) -> Option<bool> {
        let previous = self
            .0
            .lock()
            .unwrap()
            .remove(&(click.player, click.hand == Hand::Off))?;
        (previous.dimension == click.dimension
            && previous.stack == *click.stack
            && host.server_monotonic_millis().saturating_sub(previous.time) <= CLICK_FALLTHROUGH_MS)
            .then_some(previous.deny_item)
    }

    pub(crate) fn forget(&self, uuid: u128) {
        let mut clicks = self.0.lock().unwrap();
        clicks.remove(&(uuid, false));
        clicks.remove(&(uuid, true));
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}
