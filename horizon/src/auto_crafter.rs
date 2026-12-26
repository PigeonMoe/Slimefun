// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, BlockEntityRef, Capability,
    Compound, Hand, Holder, Host, ITEMS, Identifier, Ingredient, ItemPlace, ItemResource,
    ItemStack, LevelRef, MenuClickedEvent, MenuClosedEvent, MenuReplace, ParticleKey,
    ParticleOptions, PlayerRef, Registrar, ResourceHandler, ServerHost, SoundSource, Tag, Text,
    Transaction,
};

use crate::{
    guide::{Guide, Language},
    hologram_projector::colored_lore,
    items::{ELECTRIC_MOTOR, HeadTexture, Kind, REDSTONE_ALLOY, item, item_id, text},
    network_recipes::{BLISTERING_INGOT_3, CARGO_MOTOR},
    network_runtime,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

#[path = "vanilla_crafter.rs"]
mod vanilla;

item!(
    CRAFTING_MOTOR,
    "player_head",
    "Crafting Motor",
    "gold",
    None,
    Some(HeadTexture {
        profile: [-395576959, 1258698793, -1407735318, 136132388],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzEwMDM2MjA4OTlmMWFmYTI3MWU4ZTUyMWVjYmVlMjk3N2EwNmM4NTI5ZDNmMzg5ZThjYzA0YWYwNmQ4Yzc5NDAifX19",
    })
);
item!(
    ENHANCED_AUTO_CRAFTER,
    "player_head",
    "Auto-Crafter (Enhanced)",
    "dark_green",
    None,
    Some(HeadTexture {
        profile: [2009036015, -426362241, -1423845617, -268730100],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzUwMzgyOTgzMDZhNWUyODU4NGRmMzllODg4OTY5MTdjMzhkNDBhMzI2MjI2ZDhjODMwNzA3MjNjOTU3OThiMjQifX19",
    })
);
item!(
    VANILLA_AUTO_CRAFTER,
    "player_head",
    "Auto-Crafter (Vanilla)",
    "dark_green",
    None,
    Some(HeadTexture {
        profile: [1495638746, -1734004258, -1911383768, 150787901],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzgwYTQzMzRmNmE2MWU0MGMwYzYzZGViNjY1ZmE3YjU4MWU2ZWIyNTlmN2EzMjA3Y2VkN2ExZmY4YmRjOGE5ZjkifX19",
    })
);
item!(
    ARMOR_AUTO_CRAFTER,
    "player_head",
    "Auto-Crafter (Armor Forge)",
    "dark_green",
    None,
    Some(HeadTexture {
        profile: [-1063345249, -607178630, -1706725876, -302181572],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzVjYmQ5ZjVlYzFlZDAwNzI1OTk5NjQ5MWU2OWZmNjQ5YTMxMDZjZjkyMDIyN2IxYmIzYTcxZWU3YTg5ODYzZiJ9fX0=",
    })
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    Enhanced,
    Vanilla,
    Armor,
}

impl Variant {
    fn from_item(id: &str) -> Option<Self> {
        if id == ENHANCED_AUTO_CRAFTER.id() {
            Some(Self::Enhanced)
        } else if id == VANILLA_AUTO_CRAFTER.id() {
            Some(Self::Vanilla)
        } else if id == ARMOR_AUTO_CRAFTER.id() {
            Some(Self::Armor)
        } else {
            None
        }
    }

    fn station_lore(self) -> &'static str {
        match self {
            Self::Enhanced => "&eEnhanced Crafting Table",
            Self::Vanilla => "&fnormal &eCrafting Table",
            Self::Armor => "&eArmor Forge",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Enhanced => "Auto-Crafter (Enhanced)",
            Self::Vanilla => "Auto-Crafter (Vanilla)",
            Self::Armor => "Auto-Crafter (Armor Forge)",
        }
    }

    fn cost(self) -> u32 {
        match self {
            Self::Enhanced | Self::Vanilla => 16,
            Self::Armor => 32,
        }
    }

    fn static_recipe(self, id: &str) -> Option<&'static CraftingRecipe> {
        match self {
            Self::Enhanced => recipe(id),
            Self::Vanilla => None,
            Self::Armor => crate::armor_forge::RECIPES
                .iter()
                .find(|recipe| crate::armor_forge::paper_id(recipe.output.kind) == id),
        }
    }
}

pub(crate) const CAPACITY: u32 = 256;
pub(crate) const RESEARCH: Research = Research {
    id: "auto_crafting",
    name: "Automatic Crafting",
    cost: 30,
};

const TABLE: Option<Kind> = Some(Kind::Vanilla("minecraft:crafting_table"));
const DISPENSER: Option<Kind> = Some(Kind::Vanilla("minecraft:dispenser"));
pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            TABLE,
            Some(BLISTERING_INGOT_3),
            TABLE,
            Some(REDSTONE_ALLOY),
            Some(CARGO_MOTOR),
            Some(REDSTONE_ALLOY),
            TABLE,
            Some(BLISTERING_INGOT_3),
            TABLE,
        ],
        output: Stack {
            kind: CRAFTING_MOTOR,
            count: 2,
        },
        research: &RESEARCH,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(CRAFTING_MOTOR),
            None,
            TABLE,
            DISPENSER,
            TABLE,
            None,
            Some(CARGO_MOTOR),
            None,
        ],
        output: Stack {
            kind: ENHANCED_AUTO_CRAFTER,
            count: 1,
        },
        research: &RESEARCH,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(CARGO_MOTOR),
            None,
            TABLE,
            Some(CRAFTING_MOTOR),
            TABLE,
            None,
            Some(ELECTRIC_MOTOR),
            None,
        ],
        output: Stack {
            kind: VANILLA_AUTO_CRAFTER,
            count: 1,
        },
        research: &RESEARCH,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(CRAFTING_MOTOR),
            None,
            DISPENSER,
            Some(Kind::Vanilla("minecraft:anvil")),
            DISPENSER,
            TABLE,
            Some(ELECTRIC_MOTOR),
            TABLE,
        ],
        output: Stack {
            kind: ARMOR_AUTO_CRAFTER,
            count: 1,
        },
        research: &RESEARCH,
    },
];

const PREVIEW_SLOTS: [usize; 9] = [11, 12, 13, 20, 21, 22, 29, 30, 31];
const RESULT: usize = 24;
const CONTROL: usize = 49;
const EXCLAMATION_MARK: HeadTexture = HeadTexture {
    profile: [984116564, -2138688693, -1776057054, 1926428344],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzJlM2Y1MGJhNjJjYmRhM2VjZjU0NzliNjJmZWRlYmQ2MWQ3NjU4OTc3MWNjMTkyODZiZjI3NDVjZDcxZTQ3YzYifX19",
};
const PREVIOUS: usize = 46;
const NEXT: usize = 52;
const PREVIEW_TICKS: i64 = 14;
static PARTICLE: OnceLock<ParticleKey> = OnceLock::new();

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let _ = PARTICLE.set(registrar.particle_key("minecraft:happy_villager"));
}

pub(crate) fn refuses_placement(
    host: &mut dyn ServerHost,
    event: &mod_api::UseOnEvent<'_>,
) -> bool {
    if CRAFTING_MOTOR.matches(host, event.stack) {
        return true;
    }
    if ![
        ENHANCED_AUTO_CRAFTER,
        VANILLA_AUTO_CRAFTER,
        ARMOR_AUTO_CRAFTER,
    ]
    .into_iter()
    .any(|item| item.matches(host, event.stack))
    {
        return false;
    }
    let Some(player) = host.player(event.player) else {
        return true;
    };
    if research::can_use(host, player, &RESEARCH) {
        return false;
    }
    tell(
        host,
        player,
        "Unlock the Auto-Crafter with /sf research auto_crafting.",
    );
    true
}

pub(crate) fn item_by_id(id: &str) -> Option<Kind> {
    [
        CRAFTING_MOTOR,
        ENHANCED_AUTO_CRAFTER,
        VANILLA_AUTO_CRAFTER,
        ARMOR_AUTO_CRAFTER,
    ]
    .into_iter()
    .find(|kind| kind.id() == id)
}

pub(crate) fn is_machine(id: &str) -> bool {
    Variant::from_item(id).is_some()
}

// RightClickBlock runs before adventure's can_place_on check. Selecting a
// recipe never places the sample, but it must remain a player action even
// if the player's mode changes while the menu is open.
pub(crate) fn permits_interaction(mode: Option<mod_api::GameMode>) -> bool {
    use mod_api::GameMode;
    matches!(mode, Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure))
}

pub(crate) fn operation_cost(id: &str) -> Option<u32> {
    Variant::from_item(id).map(Variant::cost)
}

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    if id == CRAFTING_MOTOR.id() {
        components.insert(
            "minecraft:lore".into(),
            Tag::List(vec![
                Tag::String("".into()),
                text("Important component of Auto-Crafters", "gray", false),
            ]),
        );
    } else if let Some(variant) = Variant::from_item(id) {
        let source = match variant {
            Variant::Vanilla => "&fanything that can be crafted using a",
            Variant::Enhanced | Variant::Armor => "&fanything that can be crafted using an",
        };
        let cost = format!("&8⇨ &e⚡ &7{} J/Item", variant.cost());
        let lore = [
            "",
            "&fPlace this machine on top of a",
            "&fchest or similar and make it craft",
            source,
            variant.station_lore(),
            "",
            "&6Advanced Machine",
            &cost,
        ];
        components.insert(
            "minecraft:lore".into(),
            Tag::List(lore.into_iter().map(colored_lore).collect()),
        );
    }
}

type Pos = [i32; 3];
type Inventory = Capability<dyn ResourceHandler<ItemResource>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Selection {
    recipe: Option<String>,
    disabled: bool,
}

const STATE: AttachmentType<Selection> = AttachmentType {
    namespace: "slimefun",
    name: "auto_crafter",
    default: Selection::default,
    codec: Some(AttachmentCodec {
        encode: |selected| {
            let mut record = Compound::new();
            if let Some(recipe) = &selected.recipe {
                record.insert("recipe".into(), Tag::String(recipe.as_str().into()));
                if selected.disabled {
                    record.insert("disabled".into(), Tag::Byte(1));
                }
            }
            Ok(record)
        },
        decode: |record| {
            read_selection(record, "recipe", "disabled").map_err(|_| AttachmentError::Decode)
        },
    }),
    copy_on_death: false,
    sync: false,
};

fn read_selection(
    record: &Compound,
    recipe: &str,
    disabled: &str,
) -> Result<Selection, &'static str> {
    let recipe = match record.get(&recipe.into()) {
        None => None,
        Some(Tag::String(id)) => Some(
            id.to_string()
                .ok()
                .filter(|id| enhanced_key(id) || vanilla_key(id))
                .ok_or("The existing Auto-Crafter recipe ID is invalid.")?,
        ),
        _ => return Err("The existing Auto-Crafter recipe ID is invalid."),
    };
    let disabled = match record.get(&disabled.into()) {
        None => false,
        Some(Tag::Byte(_)) if recipe.is_some() => true,
        Some(_) => return Err("The existing Auto-Crafter enabled flag is invalid."),
    };
    Ok(Selection { recipe, disabled })
}

fn enhanced_key(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn vanilla_key(id: &str) -> bool {
    id.len() <= 256 && id.contains(':') && Identifier::parse(id).is_ok()
}

fn read(host: &mut dyn ServerHost, pos: Pos) -> Result<Option<Selection>, &'static str> {
    STATE
        .get_existing(host, Holder::BlockEntity(pos))
        .map_err(|_| "The saved Auto-Crafter recipe could not be read.")
}

fn store(host: &mut dyn ServerHost, pos: Pos, state: Selection) -> Result<(), &'static str> {
    STATE
        .set(host, Holder::BlockEntity(pos), state)
        .map_err(|_| "The Auto-Crafter recipe could not be saved.")
}

fn paper_selection(data: &Compound) -> Result<Selection, &'static str> {
    match data.get(&"PublicBukkitValues".into()) {
        Some(Tag::Compound(pdc)) => {
            read_selection(pdc, "slimefun:recipe_key", "slimefun:recipe_enabled")
        }
        None => Ok(Selection::default()),
        Some(_) => Err("The Paper skull's persistent recipe data is malformed."),
    }
}

pub(crate) fn restore_paper(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    id: &str,
    row: &toml::Table,
) -> Result<(), String> {
    let variant = Variant::from_item(id).ok_or("Unknown Auto-Crafter variant.")?;
    if row.contains_key("paper_inventory") {
        crate::storage::validate_inventory_preset(row, id)?;
        if !crate::storage::decode_archived_slots(host, row, 54)?.is_empty() {
            return Err("Paper Auto-Crafter recipes belong to the skull's saved data. The menu items remain archived.".into());
        }
    }
    if read(host, pos)?.is_some() {
        return Ok(());
    }
    let body = host
        .block_entity(level, pos)
        .ok_or("Load the Paper Auto-Crafter skull first.")?;
    let data = body
        .data(host)
        .ok_or("The Paper Auto-Crafter skull data could not be read.")?;
    let selected = paper_selection(&data)?;
    if selected
        .recipe
        .as_deref()
        .is_some_and(|recipe| !match variant {
            Variant::Enhanced | Variant::Armor => enhanced_key(recipe),
            Variant::Vanilla => vanilla_key(recipe),
        })
    {
        return Err("The Paper recipe key belongs to a different Auto-Crafter variant.".into());
    }
    store(host, pos, selected)?;
    Ok(())
}

fn recipe(selected: &str) -> Option<&'static CraftingRecipe> {
    let tickers = crate::ticker_policy::Tickers::current();
    // SlimefunItemRecipe persists the registered ID even for VanillaItem
    // outputs such as ENCHANTED_GOLDEN_APPLE, whose result has no item PDC.
    crate::recipes::crafting().find(|recipe| {
        crate::availability::paper_id(recipe.output.kind) == selected
            && tickers.allows_recipe(recipe)
    })
}

fn storage_block(id: &str) -> bool {
    matches!(
        id,
        "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:barrel"
            | "minecraft:shulker_box"
    ) || id
        .strip_prefix("minecraft:")
        .is_some_and(|path| path.ends_with("_shulker_box"))
}

fn inventory(
    host: &mut dyn ServerHost,
    level: LevelRef,
    [x, y, z]: Pos,
) -> Option<(Pos, Inventory)> {
    let below = [x, y.checked_sub(1)?, z];
    let block = level.block(host, below)?;
    if !storage_block(&block.id(host)) {
        return None;
    }
    Some((below, level.capability(host, &ITEMS, below, None)?))
}

struct Payment {
    slot: usize,
    stack: ItemStack,
    amount: u32,
}

#[derive(Clone, Copy)]
enum IngredientKind<'a> {
    Slimefun(Kind),
    Vanilla(&'a Ingredient),
}

impl IngredientKind<'_> {
    fn matches(self, host: &dyn ServerHost, stack: &ItemStack) -> bool {
        match self {
            Self::Slimefun(Kind::Vanilla(id)) => {
                stack.item().id(host) == id && plain_ingredient(host, stack)
            }
            Self::Slimefun(kind) => kind.matches_ingredient(host, stack),
            Self::Vanilla(ingredient) => {
                crate::items::usable_in_workbench(stack) && ingredient.test(host, stack)
            }
        }
    }
}

// Paper compares a plain ingredient with ItemStack.hasItemMeta(). Restored
// inventories can still contain explicit copies of the item's defaults.
// Let the same component codec as a host write distinguish those from edits.
pub(crate) fn plain_ingredient(host: &dyn Host, stack: &ItemStack) -> bool {
    crate::items::same_stack_components(host, stack, &ItemStack::of(stack.item()), &[])
}

enum RecipeView<'a> {
    Slimefun(&'a CraftingRecipe),
    Vanilla(std::sync::Arc<vanilla::VanillaRecipe>),
}

fn selected_recipe(host: &dyn Host, variant: Variant, id: &str) -> Option<RecipeView<'static>> {
    match variant {
        Variant::Vanilla => vanilla::find(host, id).map(RecipeView::Vanilla),
        _ => variant.static_recipe(id).map(RecipeView::Slimefun),
    }
}

impl RecipeView<'_> {
    fn input(&self) -> [Option<IngredientKind<'_>>; 9] {
        match self {
            Self::Slimefun(recipe) => recipe.inputs.map(|kind| kind.map(IngredientKind::Slimefun)),
            Self::Vanilla(recipe) => recipe.input().map(|kind| kind.map(IngredientKind::Vanilla)),
        }
    }

    fn icons(&self, host: &dyn Host, frame: usize) -> ([Option<ItemStack>; 9], Option<ItemStack>) {
        match self {
            Self::Slimefun(recipe) => (
                recipe
                    .inputs
                    .map(|kind| kind.and_then(|kind| kind.stack(host, 1))),
                recipe.output.kind.stack(host, recipe.output.count),
            ),
            Self::Vanilla(recipe) => (recipe.preview(host, frame), Some(recipe.output())),
        }
    }
}

struct PaymentPlan {
    used: Vec<Payment>,
    grid: Vec<Option<ItemStack>>,
}

fn payments(
    host: &dyn ServerHost,
    inputs: [Option<IngredientKind<'_>>; 9],
    mut slots: Vec<Option<ItemStack>>,
) -> Option<PaymentPlan> {
    // Paper requires a free slot before consuming any ingredient.
    if slots.iter().all(Option::is_some) {
        return None;
    }
    let mut available: Vec<_> = slots
        .iter()
        .map(|stack| stack.as_ref().map_or(0, ItemStack::count))
        .collect();
    let mut grid = vec![None; 9];
    let mut used_slots = Vec::new();
    for (cell, expected) in inputs
        .into_iter()
        .enumerate()
        .filter_map(|(index, expected)| Some((index, expected?)))
    {
        let slot = slots.iter().enumerate().find_map(|(slot, stack)| {
            (available[slot] > 0 && expected.matches(host, stack.as_ref()?)).then_some(slot)
        })?;
        let stack = slots[slot].as_ref()?;
        if available[slot] == stack.count() {
            used_slots.push(slot);
        }
        available[slot] -= 1;
        grid[cell] = ItemResource::of(stack).to_stack(1);
    }
    // AbstractAutoCrafter processes its HashMap<Integer, Integer> in bucket
    // order. Nine cells cannot grow the default sixteen-bucket table, and
    // equal buckets retain first-use order. This decides which container
    // comes back when the output leaves only one free slot.
    used_slots.sort_by_key(|slot| slot & 15);
    let used = used_slots
        .into_iter()
        .map(|slot| {
            let stack = slots[slot].take()?;
            let amount = stack.count() - available[slot];
            Some(Payment {
                slot,
                stack,
                amount,
            })
        })
        .collect::<Option<_>>()?;
    Some(PaymentPlan { used, grid })
}

fn leftover(host: &dyn Host, payment: &Payment) -> Result<Option<ItemStack>, ()> {
    let Some(container) = crate::recipes::crafting_container(&payment.stack.item().id(host)) else {
        return Ok(None);
    };
    container.stack(host, payment.amount).map(Some).ok_or(())
}

fn insert_stack(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    storage: &Inventory,
    size: usize,
    stack: &ItemStack,
) -> Result<u32, ()> {
    let resource = ItemResource::of(stack);
    let mut left = stack.count();
    for occupied in [true, false] {
        for slot in 0..size {
            if (storage.amount(host, slot) != 0) == occupied {
                left = left
                    .checked_sub(storage.insert(host, tx, slot, &resource, left))
                    .ok_or(())?;
                if left == 0 {
                    return Ok(0);
                }
            }
        }
    }
    Ok(left)
}

pub(crate) fn stage(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: Pos,
    id: &str,
) -> Result<Option<crate::backpacks::NumberedCraft>, ()> {
    let variant = Variant::from_item(id).ok_or(())?;
    let selected = read(host, pos)
        .map_err(|_| ())?
        .filter(|selected| !selected.disabled)
        .ok_or(())?;
    let recipe = selected
        .recipe
        .as_deref()
        .and_then(|id| selected_recipe(host, variant, id))
        .ok_or(())?;
    let (below, storage) = inventory(host, level, pos).ok_or(())?;
    let partner = if storage.size(host) > 27 {
        Some(
            crate::output_chest::double_chest_partner(
                below,
                level.block_property(host, below, "facing").as_deref(),
                level.block_property(host, below, "type").as_deref(),
            )
            .ok_or(())?,
        )
    } else {
        None
    };
    run(
        host,
        tx,
        level,
        &storage,
        recipe,
        |host, stack, from_chest| {
            [Some(below), partner].into_iter().flatten().all(|target| {
                let (from, to) = if from_chest {
                    (target, pos)
                } else {
                    (pos, target)
                };
                level.allow_inventory_transfer(host, from, to, stack)
            })
        },
    )
}

fn run(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    storage: &Inventory,
    recipe: RecipeView<'_>,
    mut allows: impl FnMut(&mut dyn ServerHost, &ItemStack, bool) -> bool,
) -> Result<Option<crate::backpacks::NumberedCraft>, ()> {
    let size = storage.size(host);
    let slots = (0..size)
        .map(|slot| {
            storage
                .resource(host, slot)?
                .to_stack(storage.amount(host, slot))
        })
        .collect();
    let plan = payments(host, recipe.input(), slots).ok_or(())?;
    let mut output = match recipe {
        RecipeView::Slimefun(recipe) => recipe.output.kind.stack(host, recipe.output.count),
        RecipeView::Vanilla(recipe) => recipe.assemble(host, level, plan.grid),
    }
    .ok_or(())?;
    let upgrade = crate::backpacks::prepare_automated_craft(
        host,
        tx,
        plan.used.iter().map(|payment| &payment.stack),
        &mut output,
    )
    .map_err(|_| ())?;
    for payment in &plan.used {
        let resource = ItemResource::of(&payment.stack);
        let transfer = resource.to_stack(payment.amount).ok_or(())?;
        if !allows(host, &transfer, true)
            || storage.extract(host, tx, payment.slot, &resource, payment.amount) != payment.amount
        {
            return Err(());
        }
    }
    if !allows(host, &output, false) || insert_stack(host, tx, storage, size, &output)? != 0 {
        return Err(());
    }
    // Paper returns these specific containers for all Auto-Crafters, even if
    // a datapack's crafting remainder list declares something different.
    for payment in &plan.used {
        if let Some(stack) = leftover(host, payment)? {
            if !allows(host, &stack, false) {
                return Err(());
            }
            // Once the result fits, Paper puts back whatever remainder fits.
            insert_stack(host, tx, storage, size, &stack)?;
        }
    }
    Ok(upgrade)
}

pub(crate) fn complete(host: &mut dyn ServerHost, level: LevelRef, [x, y, z]: Pos) {
    if let Some(&particle) = PARTICLE.get() {
        let at = [f64::from(x) + 0.5, f64::from(y) + 0.8, f64::from(z) + 0.5];
        let _ = level.send_particles(
            host,
            &ParticleOptions::simple(particle),
            None,
            at,
            [0.0; 3],
            0.0,
            6,
        );
    }
}

#[derive(Clone)]
struct Pages {
    recipes: Vec<String>,
    index: usize,
}

impl Pages {
    fn active(&self) -> &str {
        &self.recipes[self.index]
    }

    fn turn(&mut self, slot: usize) -> bool {
        let next = match slot {
            PREVIOUS => self.index.checked_sub(1),
            NEXT => self.index.checked_add(1),
            _ => None,
        };
        if let Some(index) = next.filter(|&index| index < self.recipes.len()) {
            self.index = index;
            true
        } else {
            false
        }
    }
}

#[derive(Clone)]
struct Viewer {
    level: LevelRef,
    pos: Pos,
    body: BlockEntityRef,
    window: i32,
    variant: Variant,
    language: Language,
    saved: Selection,
    candidate: Option<Pages>,
    preview_start: i64,
}

impl Viewer {
    fn key(&self) -> Option<&str> {
        chosen_key(&self.saved, self.candidate.as_ref())
    }
}

static VIEWERS: Mutex<BTreeMap<u128, Viewer>> = Mutex::new(BTreeMap::new());

pub(crate) fn clear() {
    VIEWERS.lock().unwrap().clear();
    invalidate_vanilla_recipes();
}

pub(crate) fn invalidate_vanilla_recipes() {
    vanilla::invalidate();
}

pub(crate) fn closed(event: &MenuClosedEvent) {
    forget_window(event.uuid, event.window);
}

fn forget_window(uuid: u128, window: i32) -> bool {
    let mut viewers = VIEWERS.lock().unwrap();
    if viewers.get(&uuid).is_some_and(|viewer| viewer.window == window) {
        viewers.remove(&uuid);
        return true;
    }
    false
}

fn named_icon(host: &dyn Host, id: &'static str, name: &str, color: &str) -> Option<ItemStack> {
    let mut icon = Kind::Vanilla(id).stack(host, 1)?;
    icon.set_components(Compound::from([(
        "minecraft:custom_name".into(),
        text(name, color, false),
    )]))
    .ok()?;
    Some(icon)
}

fn page_icon(
    host: &dyn Host,
    language: Language,
    slot: usize,
    page: usize,
    total: usize,
) -> Option<ItemStack> {
    let (label, available) = match slot {
        PREVIOUS => (format!("⇦ {}", language.message("pages.previous")), page > 1),
        NEXT => (format!("{} ⇨", language.message("pages.next")), page < total),
        _ => return None,
    };
    let (material, color) = if available {
        ("minecraft:lime_stained_glass_pane", "white")
    } else {
        ("minecraft:black_stained_glass_pane", "dark_gray")
    };
    let mut icon = named_icon(host, material, &label, color)?;
    icon.apply_components(&Compound::from([(
        "minecraft:lore".into(),
        Tag::List(vec![
            text("", "gray", false),
            text(&format!("({page} / {total})"), "gray", false),
        ]),
    )]))
    .ok()?;
    Some(icon)
}

fn recipe_control(
    host: &dyn Host,
    language: Language,
    candidate: bool,
    disabled: bool,
) -> Option<ItemStack> {
    let mut components = Compound::new();
    let (material, name) = if candidate {
        (
            "minecraft:crafting_table",
            colored_lore(&format!("&a{}", language.auto_crafter_select())),
        )
    } else {
        let mut lines = language.auto_crafter_tooltips(disabled);
        let name = colored_lore(lines.next()?);
        components.insert(
            "minecraft:lore".into(),
            Tag::List(lines.map(colored_lore).collect()),
        );
        let material = if disabled {
            components.insert("minecraft:profile".into(), EXCLAMATION_MARK.component());
            "minecraft:player_head"
        } else {
            "minecraft:barrier"
        };
        (material, name)
    };
    components.insert("minecraft:custom_name".into(), name);
    let mut control = Kind::Vanilla(material).stack(host, 1)?;
    control.set_components(components).ok()?;
    Some(control)
}

fn preview(
    host: &dyn Host,
    recipe: &RecipeView<'_>,
    variant: Variant,
    candidate: Option<&Pages>,
    disabled: bool,
    frame: usize,
    language: Language,
) -> Vec<Option<ItemStack>> {
    let background = named_icon(host, "minecraft:gray_stained_glass_pane", " ", "gray");
    let mut items = vec![background; 54];
    let (ingredients, result) = recipe.icons(host, frame);
    for (slot, icon) in PREVIEW_SLOTS.into_iter().zip(ingredients) {
        items[slot] = icon;
    }
    items[RESULT] = result;
    if let Some(pages) = candidate.filter(|_| variant == Variant::Vanilla) {
        let current = pages.index + 1;
        let total = pages.recipes.len();
        items[PREVIOUS] = page_icon(host, language, PREVIOUS, current, total);
        items[NEXT] = page_icon(host, language, NEXT, current, total);
    }
    items[CONTROL] = recipe_control(host, language, candidate.is_some(), disabled);
    items
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, message: &str) {
    let _ = player.tell(host, Text::literal(message));
}

fn click_sound(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.play_sound(
        host,
        "minecraft:ui.button.click",
        SoundSource::Players,
        1.0,
        1.0,
    );
}

fn chosen_key<'a>(saved: &'a Selection, candidate: Option<&'a Pages>) -> Option<&'a str> {
    candidate.map(Pages::active).or(saved.recipe.as_deref())
}

#[derive(Debug)]
enum MenuError {
    Notice(&'static str),
    MissingResearch(&'static str),
    Silent,
    Problem(&'static str),
}

impl From<&'static str> for MenuError {
    fn from(message: &'static str) -> Self {
        Self::Problem(message)
    }
}

impl MenuError {
    fn report(self, guide: &Guide, host: &mut dyn ServerHost, player: PlayerRef) {
        match self {
            Self::Notice(key) => guide.tell_use_message(host, player, key),
            Self::MissingResearch(id) => guide.tell_missing_research(host, player, id),
            Self::Silent => {}
            Self::Problem(message) => tell(host, player, message),
        }
    }
}

fn check_recipe_book(
    host: &dyn ServerHost,
    player: PlayerRef,
    sample: &ItemStack,
) -> Result<(), MenuError> {
    match host.game_rule("minecraft:limited_crafting") {
        Ok(mod_api::GameRuleValue::Bool(false)) => Ok(()),
        Ok(mod_api::GameRuleValue::Bool(true)) => {
            if crate::guide::knows_vanilla_recipes(host, player, sample) {
                Ok(())
            } else {
                Err(MenuError::Notice("auto-crafting.recipe-unavailable"))
            }
        }
        _ => Err("The server's limited crafting rule could not be read.".into()),
    }
}

fn check_candidate(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    recipe: &RecipeView<'_>,
) -> Result<(), MenuError> {
    let recipe = match recipe {
        RecipeView::Vanilla(recipe) => return check_recipe_book(host, player, &recipe.output()),
        RecipeView::Slimefun(recipe) => recipe,
    };
    let id = crate::availability::paper_id(recipe.output.kind);
    if crate::availability::falls_back_to_vanilla(id) {
        return Ok(());
    }
    if let Some(denied) = crate::availability::use_denial(host.dimension(), id) {
        return Err(MenuError::Notice(denied.message_key()));
    }
    if guide.item_permissions.denial(host, player, id).is_some() {
        return Err(MenuError::Notice("no-permission"));
    }
    let topic = recipe.research;
    if !topic.id.is_empty() && research::policy::registered(topic.id) {
        // SlimefunItem.canUse refuses an unloaded profile silently. VanillaItem
        // also suppresses the research hint, even when its topic is locked.
        let saved = player.persistent_data(host).ok_or(MenuError::Silent)?;
        if !research::unlocked(&saved, topic) {
            return Err(match recipe.output.kind {
                Kind::Vanilla(_) => MenuError::Silent,
                _ => MenuError::MissingResearch(id),
            });
        }
    }
    Ok(())
}

fn open_view(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Pos,
    variant: Variant,
    saved: Selection,
    candidate: Option<Pages>,
) -> Result<Option<Viewer>, MenuError> {
    let selected = chosen_key(&saved, candidate.as_ref())
        .ok_or(MenuError::Notice("auto-crafting.select-a-recipe"))?;
    let recipe = selected_recipe(host, variant, selected)
        .ok_or("The selected Auto-Crafter recipe is unavailable.")?;
    if candidate.is_some() && variant != Variant::Vanilla {
        check_candidate(guide, host, player, &recipe)?;
    }
    let language = guide.player_language(host, player);
    let body = host
        .block_entity(level, pos)
        .ok_or("The Auto-Crafter is no longer loaded.")?;
    let items = preview(
        host,
        &recipe,
        variant,
        candidate.as_ref(),
        saved.disabled,
        0,
        language,
    );
    let preview_start = level.game_time(host).unwrap_or_default();
    let previous = VIEWERS.lock().unwrap().get(&player.uuid())
        .filter(|old| old.body == body)
        .map(|old| old.window);
    let opened = host.open_block_inventory_menu(
        player,
        body,
        6,
        Text::literal(variant.title()),
        items,
        MenuReplace::InPlace,
    );
    // container_opened is checked before the old window is closed. A veto
    // must also retire the previous preview for this machine, not leave its
    // confirmation button live. Never hold VIEWERS across a host callback.
    let retired = previous.is_some_and(|window| forget_window(player.uuid(), window));
    let Ok(Some(window)) = opened else {
        if retired {
            host.close_menu(player.uuid());
        }
        if opened.is_err() {
            tell(host, player, "The Auto-Crafter menu could not open.");
        }
        return Ok(None);
    };
    Ok(Some(Viewer {
        level, pos, body, window, variant, language, saved, candidate, preview_start,
    }))
}

fn show(host: &mut dyn ServerHost, player: PlayerRef, viewer: Viewer) {
    VIEWERS.lock().unwrap().insert(player.uuid(), viewer);
    click_sound(host, player);
}

fn candidates(host: &dyn Host, variant: Variant, item: &ItemStack) -> Option<Pages> {
    let recipes = match variant {
        Variant::Vanilla => vanilla::candidates(host, item),
        _ => vec![
            item_id(item)
                .filter(|id| {
                    variant.static_recipe(id).is_some_and(|recipe| {
                        // VanillaItem results are untagged. Older tagged stacks can still
                        // select a recipe if the material matches its registered output.
                        match recipe.output.kind {
                            Kind::Vanilla(material) => item.item().id(host) == material,
                            // A smithing upgrade retains its Paper ID. Only the
                            // sample can be upgraded, never the ingredients.
                            kind @ Kind::Slimefun(_) => kind.matches_tool(host, item),
                            kind => kind.matches(host, item),
                        }
                    })
                })?,
        ],
    };
    (!recipes.is_empty()).then_some(Pages { recipes, index: 0 })
}

pub(crate) fn use_at(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    event: &mut mod_api::RightClickBlockEvent<'_>,
) -> bool {
    let click = event.click;
    let pos = click.pos;
    let Some(id) = network_runtime::factory_identity(host, level, pos) else {
        return false;
    };
    let Some(variant) = Variant::from_item(&id) else {
        return false;
    };
    let dimension = host.dimension();
    if guide.refuses_item_use(host, player, dimension, &id) {
        // The held item still gets its own permission check. Do not try
        // the denied block again in the ordinary placed-block handler.
        *event.use_block = mod_api::TriState::False;
        return false;
    }
    let sneaking = player.entity().is_shift_key_down(host) == Some(true);
    // Paper #2957: ordinary multimeter use still measures the energy buffer.
    // Sneaking with the meter selects its own enhanced workbench recipe.
    if !sneaking
        && click
            .stack
            .is_some_and(|item| crate::energy_gadgets::MULTIMETER.matches(host, item))
    {
        return false;
    }
    let activate = |host: &mut dyn ServerHost| -> Result<(), MenuError> {
        if !research::can_use(host, player, &RESEARCH) {
            return Err("Unlock the Auto-Crafter with /sf research auto_crafting.".into());
        }
        let sample = if sneaking && *event.use_item != mod_api::TriState::False {
            ItemPlace::PlayerHand {
                player: player.uuid(),
                hand: Hand::Main,
            }
            .stack(host)
        } else {
            None
        };
        // Check the whole matching result set before narrowing it to crafting
        // pages. On an ordinary click Paper checks the held item too.
        if variant == Variant::Vanilla
            && let Some(item) = sample.as_ref().or(click.stack)
        {
            check_recipe_book(host, player, item)?;
        }
        if inventory(host, level, pos).is_none() {
            return Err(MenuError::Notice("auto-crafting.missing-chest"));
        }
        let selected = read(host, pos)?.unwrap_or_default();
        let candidate = if sneaking {
            let pages = sample.as_ref().and_then(|item| candidates(host, variant, item));
            Some(pages.ok_or(MenuError::Notice("auto-crafting.no-recipes"))?)
        } else {
            None
        };
        if let Some(viewer) = open_view(
            guide, host, player, level, pos, variant, selected, candidate,
        )? {
            show(host, player, viewer);
        }
        Ok(())
    };
    if let Err(message) = activate(host) {
        message.report(guide, host, player);
    }
    *event.use_item = mod_api::TriState::False;
    *event.use_block = mod_api::TriState::False;
    true
}

fn can_edit(guide: &Guide, host: &mut dyn ServerHost, player: PlayerRef, viewer: &Viewer) -> bool {
    permits_interaction(player.game_mode(host))
        && player.entity().level(host) == Some(viewer.level)
        && host.block_entity(viewer.level, viewer.pos) == Some(viewer.body)
        && network_runtime::factory_identity(host, viewer.level, viewer.pos).is_some_and(|id| {
            Variant::from_item(&id) == Some(viewer.variant)
                && !guide.refuses_activation(host, player, &id)
        })
        && research::can_use(host, player, &RESEARCH)
}

pub(crate) fn clicked(guide: &Guide, host: &mut dyn ServerHost, event: &MenuClickedEvent) {
    let Ok(slot) = usize::try_from(event.slot) else {
        return;
    };
    let Some(click) = crate::menu_click::classify(event) else {
        return;
    };
    if !matches!(slot, PREVIOUS | CONTROL | NEXT) {
        return;
    }
    let viewer = VIEWERS.lock().unwrap().get(&event.uuid).cloned();
    let Some(viewer) = viewer.filter(|viewer| viewer.window == event.window) else {
        return;
    };
    let Some(player) = host.player(event.uuid) else {
        return;
    };
    if !can_edit(guide, host, player, &viewer) {
        forget_window(event.uuid, event.window);
        host.close_menu(event.uuid);
        return;
    }
    let result = apply_click(guide, host, player, viewer, slot, click.right);
    if let Err(message) = result {
        // A failed post-open check or write leaves the replacement on
        // screen but never registers it for clicks. Close the live window
        // even when the old viewer has already been retired.
        forget_window(event.uuid, event.window);
        host.close_menu(event.uuid);
        message.report(guide, host, player);
    }
}

fn apply_click(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    mut viewer: Viewer,
    slot: usize,
    right: bool,
) -> Result<(), MenuError> {
    let mut saved = read(host, viewer.pos)?.unwrap_or_default();
    if saved != viewer.saved || inventory(host, viewer.level, viewer.pos).is_none() {
        return Err("The Auto-Crafter settings or inventory changed. Reopen its menu.".into());
    }
    if slot != CONTROL {
        if let Some(pages) = &mut viewer.candidate
            && viewer.variant == Variant::Vanilla
            && pages.turn(slot)
        {
            send_preview(host, player.uuid(), &viewer, 0)?;
            viewer.preview_start = viewer.level.game_time(host).unwrap_or_default();
            VIEWERS.lock().unwrap().insert(player.uuid(), viewer);
            click_sound(host, player);
        }
        return Ok(());
    }
    let candidate = if let Some(candidate) = &viewer.candidate {
        let selected = candidate.active();
        let recipe = selected_recipe(host, viewer.variant, selected)
            .ok_or("The selected Auto-Crafter recipe is unavailable.")?;
        check_candidate(guide, host, player, &recipe)?;
        saved.recipe = Some(selected.to_owned());
        Some(recipe)
    } else {
        None
    };
    // Opening the actual block menu is how Horizon checks container_opened.
    // Reopen in place for every write, even a pause or deletion that closes
    // the menu immediately afterward. Wait for all callbacks before saving.
    let Some(next) = open_view(
        guide, host, player, viewer.level, viewer.pos, viewer.variant, saved.clone(), None,
    )? else {
        return Ok(());
    };
    if !can_edit(guide, host, player, &viewer)
        || read(host, viewer.pos)?.unwrap_or_default() != viewer.saved
        || inventory(host, viewer.level, viewer.pos).is_none()
    {
        return Err("The Auto-Crafter settings or inventory changed. Reopen its menu.".into());
    }
    let message = if let Some(recipe) = &candidate {
        check_candidate(guide, host, player, recipe)?;
        "auto-crafting.recipe-set"
    } else if right {
        saved = Selection::default();
        "auto-crafting.recipe-removed"
    } else {
        saved.disabled = !saved.disabled;
        if saved.disabled {
            "auto-crafting.temporarily-disabled"
        } else {
            "auto-crafting.re-enabled"
        }
    };
    store(host, viewer.pos, saved)?;
    if candidate.is_some() {
        show(host, player, next);
    } else {
        host.close_menu(player.uuid());
        click_sound(host, player);
    }
    guide.tell_use_message(host, player, message);
    Ok(())
}

fn send_preview(
    host: &mut dyn ServerHost,
    uuid: u128,
    viewer: &Viewer,
    frame: usize,
) -> Result<(), &'static str> {
    let recipe = viewer
        .key()
        .and_then(|id| selected_recipe(host, viewer.variant, id))
        .ok_or("The selected Auto-Crafter recipe is unavailable.")?;
    let items = preview(
        host,
        &recipe,
        viewer.variant,
        viewer.candidate.as_ref(),
        viewer.saved.disabled,
        frame,
        viewer.language,
    );
    host.menu_set_items(uuid, viewer.window, items)
        .map_err(|_| "The Auto-Crafter preview could not be updated.")
}

pub(crate) fn refresh(host: &mut dyn ServerHost, level: LevelRef) {
    let Some(now) = level.game_time(host) else {
        return;
    };
    let active: Vec<_> = VIEWERS
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(&uuid, view)| {
            let elapsed = now.saturating_sub(view.preview_start);
            (view.level == level
                && view.variant == Variant::Vanilla
                && elapsed > 0
                && elapsed % PREVIEW_TICKS == 0)
                .then(|| (uuid, view.clone(), (elapsed / PREVIEW_TICKS) as usize))
        })
        .collect();
    for (uuid, view, frame) in active {
        if host.menu(uuid, view.window).is_some() {
            let animated = view
                .key()
                .and_then(|id| vanilla::find(host, id))
                .is_some_and(|recipe| recipe.animated());
            if animated {
                let _ = send_preview(host, uuid, &view, frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{HostTransaction, Identifier, testing::FakeHost};

    #[test]
    fn smithing_upgrades_can_select_the_original_recipe_but_cannot_replace_ingredients() {
        use crate::smelters_pickaxe::SMELTERS_PICKAXE;

        let mut host = FakeHost::new();
        let upgraded = Kind::Vanilla("minecraft:netherite_pickaxe");
        let wrong = Kind::Vanilla("minecraft:netherite_axe");
        host.registries
            .resolve_items(
                [SMELTERS_PICKAXE, upgraded, wrong]
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let original = SMELTERS_PICKAXE.stack(&host, 1).unwrap();
        let smith = |kind: Kind| {
            let mut stack = kind.stack(&host, 1).unwrap();
            stack
                .set_components(original.components().unwrap().as_nbt().clone())
                .unwrap();
            stack
        };
        let pick = smith(upgraded);
        let sample = |item: &ItemStack| candidates(&host, Variant::Enhanced, item);
        for stack in [&original, &pick] {
            let pages = sample(stack).expect("select the Smelter's Pickaxe");
            assert_eq!(pages.active(), "SMELTERS_PICKAXE");
            let recipe = recipe(pages.active()).unwrap();
            assert_eq!(recipe.output.kind.material(), "minecraft:diamond_pickaxe");
        }
        assert!(!SMELTERS_PICKAXE.matches_ingredient(&host, &pick));
        assert!(sample(&smith(wrong)).is_none());
        assert!(sample(&upgraded.stack(&host, 1).unwrap()).is_none());
        assert!(candidates(&host, Variant::Armor, &pick).is_none());
    }

    #[test]
    fn candidate_denials_use_the_players_language_and_paper_research_rules() {
        use crate::item_permissions::tests::World;
        use mod_api::{
            __private::game::BackendMutRefOf, BackendMut, BackendMutRef, BackendRef, TextFormError,
            prelude::{PlayersBackendMut, PlayersHost},
        };

        struct Inbox {
            world: World,
            messages: Vec<Text>,
        }
        impl Host for Inbox {
            fn backend(&self) -> Option<BackendRef<'_>> {
                self.world.backend()
            }
        }
        impl ServerHost for Inbox {
            fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
                Some(BackendMutRef::of(self))
            }
        }
        impl BackendMut for Inbox {}
        impl PlayersBackendMut for Inbox {
            fn player_tell(&mut self, _: PlayerRef, line: Text) -> Result<bool, TextFormError> {
                self.messages.push(line);
                Ok(true)
            }
        }
        mod_api::impl_host_areas!(Inbox);
        mod_api::impl_server_host_areas!(Inbox);
        mod_api::impl_backend_mut_areas!(Inbox, except(players));

        let guide = Guide::default();
        let rules = &guide.item_permissions;
        let mut inbox = Inbox {
            world: World::carrying(rules, &[], vec!["auto_crafting"]),
            messages: Vec::new(),
        };
        let player = inbox.world.player(11).unwrap();
        let meter = RecipeView::Slimefun(recipe("MULTIMETER").unwrap());
        let chain = RecipeView::Slimefun(Variant::Armor.static_recipe("CHAIN_HELMET").unwrap());
        let mut rejected = |selection: &RecipeView<'_>| {
            let error = check_candidate(&guide, &mut inbox.world, player, selection).unwrap_err();
            error.report(&guide, &mut inbox, player);
            std::mem::take(&mut inbox.messages)
        };
        rules.configure(
            &r#"[item-permissions.MULTIMETER]
            permission = "slimefun.test.meter""#
                .parse()
                .unwrap(),
        );
        let language = Language::CHINESE;
        assert_eq!(
            rejected(&meter),
            [guide.prefixed_message(language.command_message("no-permission"))]
        );
        rules.configure(&toml::Table::new());
        let missing = language
            .command_message("not-researched")
            .replace("%item%", language.item_name("MULTIMETER").unwrap());
        assert_eq!(rejected(&meter), [guide.prefixed_message(&missing)]);
        assert!(rejected(&chain).is_empty());

        struct Loading;
        impl Host for Loading {}
        impl ServerHost for Loading {}
        impl mod_api::prelude::ConfigHost for Loading {
            fn dimension(&self) -> &'static str {
                "minecraft:overworld"
            }
        }
        mod_api::impl_host_areas!(Loading, except(config));
        mod_api::impl_server_host_areas!(Loading);
        assert!(matches!(
            check_candidate(&guide, &mut Loading, player, &meter),
            Err(MenuError::Silent)
        ));
    }

    #[test]
    fn a_recipe_permission_revoked_while_previewing_stops_confirmation() {
        use crate::item_permissions::tests::World;
        use mod_api::prelude::PlayersHost;

        let guide = Guide::default();
        let mut host = World::carrying(
            &guide.item_permissions,
            &[],
            vec!["auto_crafting", "multimeter"],
        );
        let player = host.player(11).unwrap();
        let selected = RecipeView::Slimefun(recipe("MULTIMETER").unwrap());
        assert!(check_candidate(&guide, &mut host, player, &selected).is_ok());
        let config = r#"
            [item-permissions.MULTIMETER]
            permission = "slimefun.test.meter"
        "#
        .parse()
        .unwrap();
        guide.item_permissions.configure(&config);
        assert!(matches!(
            check_candidate(&guide, &mut host, player, &selected),
            Err(MenuError::Notice("no-permission"))
        ));
        guide.item_permissions.configure(&toml::Table::new());
        assert!(check_candidate(&guide, &mut host, player, &selected).is_ok());
        let mut locked = World::carrying(&guide.item_permissions, &[], vec!["auto_crafting"]);
        assert!(matches!(
            check_candidate(&guide, &mut locked, player, &selected),
            Err(MenuError::MissingResearch("MULTIMETER"))
        ));
    }

    #[test]
    fn limited_crafting_requires_every_similar_result_across_recipe_types() {
        use mod_api::{
            __private::game::BackendRefOf,
            Backend, BackendRef, GameRuleReadError, GameRuleValue, Recipe,
            prelude::{
                ConfigServerHost, PlayersBackend, PlayersClientBackend, PlayersHost, RecipesHost,
            },
        };
        use std::sync::Arc;

        struct Book {
            recipes: Vec<Recipe>,
            limited: bool,
            discovered: Vec<&'static str>,
        }
        impl Host for Book {
            fn backend(&self) -> Option<BackendRef<'_>> {
                Some(BackendRef::of(self))
            }
        }
        impl ServerHost for Book {}
        impl Backend for Book {}
        impl PlayersClientBackend for Book {}
        mod_api::impl_host_areas!(Book, except(recipes));
        mod_api::impl_server_host_areas!(Book, except(config));
        mod_api::impl_backend_areas!(Book, except(players));
        impl ConfigServerHost for Book {
            fn game_rule(&self, id: &str) -> Result<GameRuleValue, GameRuleReadError> {
                assert_eq!(id, "minecraft:limited_crafting");
                Ok(GameRuleValue::Bool(self.limited))
            }
        }
        impl PlayersBackend for Book {
            fn player_has_discovered_recipe(
                &self,
                player: PlayerRef,
                recipe: &str,
            ) -> Option<bool> {
                assert!(self.limited);
                (player.uuid() == 42).then(|| self.discovered.contains(&recipe))
            }
        }
        impl RecipesHost for Book {
            fn recipes_of_type(&self, kind: &str) -> Arc<[Recipe]> {
                assert!(
                    self.limited,
                    "ordinary crafting must not scan the recipe table"
                );
                self.recipes
                    .iter()
                    .filter(|r| r.kind == kind)
                    .cloned()
                    .collect()
            }
        }

        let mut game = FakeHost::new();
        game.registries
            .resolve_items([Identifier::parse("minecraft:stone_bricks").unwrap()])
            .unwrap();
        game.join(42, 1);
        game.join(43, 2);
        let player = game.player(42).unwrap();
        let stale = game.player(43).unwrap();
        let bricks = Kind::Vanilla("minecraft:stone_bricks");
        let held = bricks.stack(&game, 24).unwrap();
        let mut renamed = bricks.stack(&game, 1).unwrap();
        renamed
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Custom".into()),
            )]))
            .unwrap();
        let make = |id, kind, result| {
            let mut r = Recipe::new(id, kind, Arc::new(serde_json::json!({})));
            r.results.push(result);
            r
        };
        let mut host = Book {
            recipes: vec![
                make(
                    "demo:craft",
                    "minecraft:crafting",
                    bricks.stack(&game, 4).unwrap(),
                ),
                make(
                    "demo:cut",
                    "minecraft:stonecutting",
                    bricks.stack(&game, 1).unwrap(),
                ),
                make("demo:custom", "minecraft:crafting", renamed.clone()),
            ],
            limited: false,
            discovered: vec!["demo:craft"],
        };
        assert!(check_recipe_book(&host, player, &held).is_ok());
        host.limited = true;
        assert!(check_recipe_book(&host, player, &held).is_err());
        host.discovered.push("demo:cut");
        assert!(check_recipe_book(&host, player, &held).is_ok());
        assert!(check_recipe_book(&host, player, &renamed).is_err());
        assert!(check_recipe_book(&host, stale, &held).is_err());
        host.discovered.clear();
        assert!(check_recipe_book(&host, player, &held).is_err());
        host.recipes.clear();
        assert!(check_recipe_book(&host, player, &held).is_ok());
    }

    #[test]
    fn paper_skull_pdc_keeps_byte_presence_and_rejects_a_wrong_type() {
        let pdc = |flag| {
            Compound::from([(
                "PublicBukkitValues".into(),
                Tag::compound([
                    ("slimefun:recipe_key", Tag::String("CRAFTING_MOTOR".into())),
                    ("slimefun:recipe_enabled", flag),
                    ("other-plugin:marker", Tag::String("friendly".into())),
                ]),
            )])
        };
        let raw = pdc(Tag::Byte(0));
        let restored = paper_selection(&raw).unwrap();
        assert_eq!(restored.recipe.as_deref(), Some("CRAFTING_MOTOR"));
        assert!(restored.disabled);
        let codec = STATE.codec.as_ref().unwrap();
        assert_eq!(
            (codec.decode)(&(codec.encode)(&restored).unwrap()).unwrap(),
            restored
        );
        assert!(paper_selection(&pdc(Tag::String("false".into()))).is_err());
        assert_eq!(paper_selection(&Compound::new()), Ok(Selection::default()));
        assert_eq!(recipe("CRAFTING_MOTOR").unwrap().output.count, 2);
        assert_eq!(recipe("ENHANCED_AUTO_CRAFTER").unwrap().research.cost, 30);
        assert_eq!(PREVIEW_SLOTS, [11, 12, 13, 20, 21, 22, 29, 30, 31]);
    }

    #[test]
    fn restored_water_bucket_feeds_the_magnesium_generator_recipe_and_returns_one_bucket() {
        let mut host = FakeHost::new();
        let selected = recipe("MAGNESIUM_GENERATOR").unwrap();
        let water = Kind::Vanilla("minecraft:water_bucket");
        let bucket = Kind::Vanilla("minecraft:bucket");
        let ids = selected
            .inputs
            .iter()
            .flatten()
            .copied()
            .chain([selected.output.kind, bucket])
            .map(Kind::material)
            .collect::<std::collections::BTreeSet<_>>();
        host.registries
            .resolve_items(ids.into_iter().map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        host.registries
            .item_component(water.id(), "minecraft:max_stack_size", Tag::Int(1));
        let mut sample = water.stack(&host, 1).unwrap();
        sample
            .set_components(Compound::from([
                ("minecraft:max_stack_size".into(), Tag::Byte(1)),
                (
                    "!minecraft:custom_name".into(),
                    Tag::Compound(Compound::new()),
                ),
            ]))
            .unwrap();
        let mut foreign = sample.clone();
        foreign
            .apply_components(&Compound::from([(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("BATTERY"),
            )]))
            .unwrap();
        let mut removed = water.stack(&host, 1).unwrap();
        removed
            .set_components(Compound::from([(
                "!minecraft:max_stack_size".into(),
                Tag::Compound(Compound::new()),
            )]))
            .unwrap();
        let mut inputs = vec![Some(foreign.clone()), Some(removed.clone())];
        for kind in selected.inputs.into_iter().flatten() {
            inputs.push(if kind == water {
                Some(sample.clone())
            } else {
                kind.stack(&host, 1)
            });
        }
        inputs.push(None);
        let level = host.level.level();
        let chest = [3, 65, 8];
        let size = inputs.len();
        host.level
            .block_entity(chest)
            .with_items(size)
            .items
            .as_mut()
            .unwrap()
            .slots = inputs;
        let result = host.transaction(|host, tx| {
            let storage = level.capability(host, &ITEMS, chest, None).unwrap();
            run(
                host,
                tx,
                level,
                &storage,
                RecipeView::Slimefun(selected),
                |_, _, _| true,
            )
        });
        assert_eq!(result, Ok(None));
        let slots = &host
            .level
            .block_entity_at(chest)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots;
        assert_eq!(slots[0], Some(foreign));
        assert_eq!(slots[1], Some(removed));
        assert_eq!(slots[2], selected.output.kind.stack(&host, 1));
        assert_eq!(slots[3], bucket.stack(&host, 1));
        assert!(slots[4..].iter().all(Option::is_none));
    }

    #[test]
    fn full_container_skips_and_denied_remainder_rolls_back_the_craft() {
        let mut host = FakeHost::new();
        let water = Kind::Vanilla("minecraft:water_bucket");
        let bucket = Kind::Vanilla("minecraft:bucket");
        let output = Kind::Vanilla("minecraft:cake");
        host.registries
            .resolve_items(
                [water, bucket, output].map(|item| Identifier::parse(item.id()).unwrap()),
            )
            .unwrap();
        let chest = [0, 65, 0];
        let level = host.level.level();
        let raw = water.stack(&host, 1).unwrap();
        let recipe = CraftingRecipe {
            inputs: [Some(water), None, None, None, None, None, None, None, None],
            output: Stack {
                kind: output,
                count: 2,
            },
            research: &RESEARCH,
        };
        for (size, denied_remainder) in [(1, false), (2, false), (3, true), (3, false)] {
            let container = host
                .level
                .block_entity(chest)
                .with_items(size)
                .items
                .as_mut()
                .unwrap();
            container.limit = 1;
            container.slots[0] = Some(raw.clone());
            let result = host.transaction(|host, tx| {
                let storage = level.capability(host, &ITEMS, chest, None).unwrap();
                run(
                    host,
                    tx,
                    level,
                    &storage,
                    RecipeView::Slimefun(&recipe),
                    |host, stack, from_chest| {
                        !denied_remainder || from_chest || stack.item().id(host) != bucket.id()
                    },
                )
            });
            let contents = host
                .level
                .block_entity_at(chest)
                .unwrap()
                .items
                .as_ref()
                .unwrap();
            if size == 1 || denied_remainder {
                assert_eq!(result, Err(()));
                assert_eq!(contents.count(water.id()), 1);
                assert!(contents.slots[1..].iter().all(Option::is_none));
            } else {
                assert_eq!(result, Ok(None));
                assert_eq!(contents.count(output.id()), 2);
                assert_eq!(contents.count(bucket.id()), u32::from(size == 3));
                assert_eq!(contents.count(water.id()), 0);
            }
        }
    }

    #[test]
    fn honey_block_uses_the_last_chest_slot_even_if_no_bottles_fit() {
        let mut host = FakeHost::new();
        let honey = Kind::Vanilla("minecraft:honey_bottle");
        let output = Kind::Vanilla("minecraft:honey_block");
        let bottle = Kind::Vanilla("minecraft:glass_bottle");
        let filler = Kind::Vanilla("minecraft:cobblestone");
        host.registries
            .resolve_items(
                [honey, output, bottle, filler].map(|item| Identifier::parse(item.id()).unwrap()),
            )
            .unwrap();
        host.registries
            .item_component(honey.id(), "minecraft:max_stack_size", Tag::Int(16));
        let level = host.level.level();
        let chest = [0, 65, 0];
        // The fake host has no recipe matcher. Use the stock recipe's four
        // material inputs and output to exercise the shared inventory operation.
        let recipe = CraftingRecipe {
            inputs: [
                Some(honey),
                Some(honey),
                None,
                Some(honey),
                Some(honey),
                None,
                None,
                None,
                None,
            ],
            output: Stack {
                kind: output,
                count: 1,
            },
            research: &RESEARCH,
        };
        let mut before = vec![filler.stack(&host, 64); 27];
        before[0] = honey.stack(&host, 5);
        before[26] = None;
        host.level
            .block_entity(chest)
            .with_items(27)
            .items
            .as_mut()
            .unwrap()
            .slots = before.clone();

        assert_eq!(
            host.transaction(|host, tx| {
                let storage = level.capability(host, &ITEMS, chest, None).unwrap();
                run(
                    host,
                    tx,
                    level,
                    &storage,
                    RecipeView::Slimefun(&recipe),
                    |_, _, _| true,
                )
            }),
            Ok(None)
        );

        let mut expected = before;
        expected[0] = honey.stack(&host, 1);
        expected[26] = output.stack(&host, 1);
        let contents = host
            .level
            .block_entity_at(chest)
            .unwrap()
            .items
            .as_ref()
            .unwrap();
        assert_eq!(contents.count(bottle.id()), 0);
        assert_eq!(contents.slots, expected);
    }

    #[test]
    fn only_an_intact_legacy_template_can_stand_in_for_a_missing_slimefun_id() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [CRAFTING_MOTOR.material(), "minecraft:stone"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let expected = IngredientKind::Slimefun(CRAFTING_MOTOR);
        let stock = CRAFTING_MOTOR
            .guide_stack(&host, 1, Language::ENGLISH)
            .unwrap();
        let mut legacy = stock.components().unwrap().as_nbt().clone();
        legacy.remove(&"minecraft:custom_data".into());
        let with_parts = |parts: Compound| {
            let mut stack = ItemStack::of(stock.item());
            stack.set_components(parts).unwrap();
            stack
        };
        let original = with_parts(legacy.clone());
        assert!(expected.matches(&host, &stock));
        assert_eq!(item_id(&original), None);
        assert!(expected.matches(&host, &original));
        let mut wrong_type = Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap();
        wrong_type.set_components(legacy.clone()).unwrap();
        assert!(!expected.matches(&host, &wrong_type));
        for (key, value) in [
            ("minecraft:custom_name", text("Reserved", "gold", false)),
            (
                "minecraft:lore",
                Tag::List(vec![colored_lore("&7Not a motor")]),
            ),
            ("minecraft:custom_model_data", Tag::Int(42)),
            (
                "minecraft:custom_data",
                crate::items::paper_item_data("CARGO_MOTOR"),
            ),
            (
                "minecraft:custom_data",
                Tag::compound([(
                    "PublicBukkitValues",
                    Tag::compound([(crate::items::ID_KEY, Tag::Int(2))]),
                )]),
            ),
        ] {
            let mut changed = legacy.clone();
            changed.insert(key.into(), value);
            assert!(!expected.matches(&host, &with_parts(changed)), "{key}");
        }
        let mut named = legacy;
        named.remove(&"minecraft:lore".into());
        assert!(!expected.matches(&host, &with_parts(named)));
    }

    #[test]
    fn mixed_containers_use_paper_bucket_order_and_keep_the_first_payment_on_ties() {
        let mut host = FakeHost::new();
        let water = Kind::Vanilla("minecraft:water_bucket");
        let honey = Kind::Vanilla("minecraft:honey_bottle");
        let bucket = Kind::Vanilla("minecraft:bucket");
        let bottle = Kind::Vanilla("minecraft:glass_bottle");
        let filler = Kind::Vanilla("minecraft:stone");
        let result = Kind::Vanilla("minecraft:paper");
        host.registries
            .resolve_items(
                [water, honey, bucket, bottle, filler, result]
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let level = host.level.level();
        let chest = [0, 64, 0];
        for (honey_slot, ingredients, returned) in [
            (2, [honey, water], bucket),
            (1, [water, honey], bucket),
            (1, [honey, water], bottle),
        ] {
            let mut inputs = [None; 9];
            inputs[..2].copy_from_slice(&ingredients.map(Some));
            let recipe = CraftingRecipe {
                inputs,
                output: Stack {
                    kind: result,
                    count: 1,
                },
                research: &RESEARCH,
            };
            // Consuming the water frees slot 17 for the result. The leftover
            // honey keeps its slot occupied, leaving just slot 26 for returns.
            let mut slots = vec![filler.stack(&host, 64); 27];
            slots[17] = water.stack(&host, 1);
            slots[honey_slot] = honey.stack(&host, 2);
            slots[26] = None;
            host.level
                .block_entity(chest)
                .with_items(27)
                .items
                .as_mut()
                .unwrap()
                .slots = slots.clone();
            host.transaction(|host, tx| {
                let storage = level.capability(host, &ITEMS, chest, None).unwrap();
                run(
                    host,
                    tx,
                    level,
                    &storage,
                    RecipeView::Slimefun(&recipe),
                    |_, _, _| true,
                )
            })
            .unwrap();
            slots[honey_slot] = honey.stack(&host, 1);
            slots[17] = result.stack(&host, 1);
            slots[26] = returned.stack(&host, 1);
            let contents = host
                .level
                .block_entity_at(chest)
                .unwrap()
                .items
                .as_ref()
                .unwrap();
            assert_eq!(contents.slots, slots);
        }
    }

    #[test]
    fn split_stacks_feed_paper_order_and_a_full_inventory_stays_idle() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:stone").unwrap()])
            .unwrap();
        let stone = Kind::Vanilla("minecraft:stone");
        let mut inputs = [None; 9];
        inputs[..3].fill(Some(stone));
        let recipe = CraftingRecipe {
            inputs,
            output: Stack {
                kind: stone,
                count: 2,
            },
            research: &RESEARCH,
        };
        let first = stone.stack(&host, 1);
        let next = stone.stack(&host, 9);
        let view = RecipeView::Slimefun(&recipe);
        let inputs = view.input();
        assert!(payments(&host, inputs, vec![first.clone(), next.clone()]).is_none());
        let raw = payments(&host, inputs, vec![first, None, next]).unwrap();
        assert_eq!(
            raw.used
                .into_iter()
                .map(|payment| (payment.slot, payment.amount))
                .collect::<Vec<_>>(),
            vec![(0, 1), (2, 2)]
        );
    }

    #[test]
    fn enhanced_crafter_only_upgrades_numbered_backpacks_outside_player_sync() {
        use crate::backpacks::{
            Backpack, BackpackId, BackpackStore, GlobalBackpacks, assign_item_id,
            stage_snapshot_bag,
        };
        use crate::{player_sync, pm_profile};

        if !player_sync::isolated_test() {
            return;
        }
        let selected = recipe("MEDIUM_BACKPACK").unwrap();
        let sync = toml::from_str("enabled = true").unwrap();
        let materials = selected
            .inputs
            .into_iter()
            .flatten()
            .map(Kind::material)
            .collect::<std::collections::BTreeSet<_>>();
        let id = BackpackId {
            owner: 42,
            number: 3,
        };
        let chest = [1, 65, 1];
        for (strict, committed, numbered, allowed) in [
            (false, true, true, false),
            (true, false, true, false),
            (true, true, true, false),
            (false, false, true, true),
            (true, true, false, true),
        ] {
            let mut host = FakeHost::new();
            host.registries
                .resolve_items(
                    materials
                        .iter()
                        .map(|name| Identifier::parse(name).unwrap()),
                )
                .unwrap();
            host.join(id.owner, 1);
            player_sync::configure(strict.then_some(&sync));
            let owner = (&host as &dyn Host).player(id.owner).unwrap();
            if committed {
                let snapshot = pm_profile::Profile::default().encode(id.owner).unwrap();
                host.transfer_profiles
                    .insert((id.owner, pm_profile::SECTION.clone()), (7, snapshot));
                player_sync::ready(owner, 7);
            }
            let mut contents = [&[][..]; 9];
            contents[8] = &[1];
            let saved = stage_snapshot_bag(&host, id.number, contents.into_iter(), |_| {
                Kind::Vanilla("minecraft:leather").stack(&host, 3)
            })
            .unwrap();
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, id, saved.clone()))
                .unwrap();
            let mut inputs = selected
                .inputs
                .map(|kind| kind.and_then(|k| k.stack(&host, 1)));
            if numbered {
                assign_item_id(inputs[4].as_mut().unwrap(), id).unwrap();
            }
            let level = host.level.level();
            host.level
                .block_entity(chest)
                .with_items(9)
                .items
                .as_mut()
                .unwrap()
                .slots = inputs.to_vec();
            let result = host.transaction(|host, tx| {
                let storage = level.capability(host, &ITEMS, chest, None).unwrap();
                run(
                    host,
                    tx,
                    level,
                    &storage,
                    RecipeView::Slimefun(selected),
                    |_, _, _| true,
                )
            });
            let actual = GlobalBackpacks.load(&mut host, id).unwrap().unwrap();
            let slots = &host
                .level
                .block_entity_at(chest)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots;
            let mut expected = selected.output.kind.stack(&host, 1).unwrap();
            if !allowed {
                assert_eq!(actual, saved, "strict={strict}, committed={committed}");
                assert_eq!(result, Err(()));
                assert_eq!(slots, &inputs);
                if committed {
                    // The owner can still upgrade the same backpack at a workbench.
                    crate::backpacks::check_workbench(&host, owner, &inputs).unwrap();
                    host.transaction(|host, tx| {
                        crate::backpacks::prepare_craft(host, tx, owner, &inputs, &mut expected)
                    })
                    .unwrap()
                    .unwrap();
                    let upgraded = GlobalBackpacks.load(&mut host, id).unwrap().unwrap();
                    assert_eq!(Backpack::from_nbt(&host, &upgraded).unwrap().size, 18);
                }
            } else {
                assert_eq!(result.unwrap().is_some(), numbered);
                if numbered {
                    assign_item_id(&mut expected, id).unwrap();
                    assert_eq!(Backpack::from_nbt(&host, &actual).unwrap().size, 18);
                } else {
                    assert_eq!(actual, saved);
                }
                assert_eq!(slots[0], Some(expected));
                assert!(slots[1..].iter().all(Option::is_none));
            }
        }
    }

    #[test]
    fn enhanced_crafter_restores_paper_apple_key_and_spends_only_24k_gold_blocks() {
        let mut host = FakeHost::new();
        let gold = crate::items::GOLD_24K_BLOCK;
        let apple = Kind::Vanilla("minecraft:apple");
        let result = Kind::Vanilla("minecraft:enchanted_golden_apple");
        let key = "ENCHANTED_GOLDEN_APPLE";
        host.registries
            .resolve_items(
                [gold, apple, result].map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let saved = paper_selection(&Compound::from([(
            "PublicBukkitValues".into(),
            Tag::compound([("slimefun:recipe_key", Tag::String(key.into()))]),
        )]))
        .unwrap();
        let selected = saved.recipe.as_deref().unwrap();
        let recipe = selected_recipe(&host, Variant::Enhanced, selected).unwrap();
        assert!(selected_recipe(&host, Variant::Armor, selected).is_none());
        let mut sample = result.stack(&host, 1).unwrap();
        assert!(candidates(&host, Variant::Enhanced, &sample).is_none());
        let tag = Compound::from([(
            "minecraft:custom_data".into(),
            crate::items::paper_item_data(key),
        )]);
        sample.apply_components(&tag).unwrap();
        assert_eq!(
            candidates(&host, Variant::Enhanced, &sample)
                .unwrap()
                .active(),
            key
        );
        let mut wrong = apple.stack(&host, 1).unwrap();
        wrong.apply_components(&tag).unwrap();
        assert!(candidates(&host, Variant::Enhanced, &wrong).is_none());

        let ordinary = Kind::Vanilla("minecraft:gold_block")
            .stack(&host, 8)
            .unwrap();
        let extra = gold.stack(&host, 1).unwrap();
        let inputs = vec![
            Some(ordinary.clone()),
            apple.stack(&host, 1),
            gold.stack(&host, 9),
            None,
        ];
        let level = host.level.level();
        let chest = [0, 65, 0];
        let inventory = host
            .level
            .block_entity(chest)
            .with_items(inputs.len())
            .items
            .as_mut()
            .unwrap();
        inventory.slots = inputs;
        host.transaction(|host, tx| {
            let storage = level.capability(host, &ITEMS, chest, None).unwrap();
            run(host, tx, level, &storage, recipe, |_, _, _| true)
        })
        .unwrap();
        let inventory = host
            .level
            .block_entity_at(chest)
            .unwrap()
            .items
            .as_ref()
            .unwrap();
        assert_eq!(
            inventory.slots,
            [Some(ordinary), result.stack(&host, 1), Some(extra), None]
        );
    }

    #[test]
    fn armor_crafter_restores_the_paper_key_and_produces_untagged_chainmail() {
        let mut host = FakeHost::new();
        let chain = crate::jetpack::CHAIN;
        let boots = Kind::Vanilla("minecraft:chainmail_boots");
        let boots_id = "CHAIN_BOOTS";
        let saved = paper_selection(&Compound::from([(
            "PublicBukkitValues".into(),
            Tag::compound([
                ("slimefun:recipe_key", Tag::String(boots_id.into())),
                ("slimefun:recipe_enabled", Tag::Byte(1)),
            ]),
        )]))
        .unwrap();
        assert!(saved.disabled);
        let id = ARMOR_AUTO_CRAFTER.id();
        assert_eq!(operation_cost(id), Some(32));
        assert_eq!(operation_cost(VANILLA_AUTO_CRAFTER.id()), Some(16));
        assert!(Variant::Enhanced.static_recipe(boots_id).is_none());
        assert_eq!(
            recipe(id).unwrap().inputs[4],
            Some(Kind::Vanilla("minecraft:anvil"))
        );
        let armor = Variant::from_item(id).unwrap();
        let recipe = selected_recipe(&host, armor, saved.recipe.as_deref().unwrap()).unwrap();

        host.registries
            .resolve_items([chain, boots].map(|kind| Identifier::parse(kind.material()).unwrap()))
            .unwrap();
        let raw = chain.stack(&host, 4).unwrap();
        let chest = [0, 65, 0];
        let level = host.level.level();
        let container = host
            .level
            .block_entity(chest)
            .with_items(2)
            .items
            .as_mut()
            .unwrap();
        container.slots[0] = Some(raw);
        host.transaction(|host, tx| {
            let storage = level.capability(host, &ITEMS, chest, None).unwrap();
            run(host, tx, level, &storage, recipe, |_, _, _| true)
        })
        .unwrap();
        let contents = host
            .level
            .block_entity_at(chest)
            .unwrap()
            .items
            .as_ref()
            .unwrap();
        assert_eq!(contents.slots[0].as_ref(), boots.stack(&host, 1).as_ref());
        assert!(contents.slots[1].is_none());
    }

    #[test]
    fn auto_crafter_items_keep_paper_lore_and_the_chinese_machine_tier() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        for (kind, source, station, power) in [
            (
                VANILLA_AUTO_CRAFTER,
                "&fanything that can be crafted using a",
                "&fnormal &eCrafting Table",
                "&8⇨ &e⚡ &716 J/Item",
            ),
            (
                ENHANCED_AUTO_CRAFTER,
                "&fanything that can be crafted using an",
                "&eEnhanced Crafting Table",
                "&8⇨ &e⚡ &716 J/Item",
            ),
            (
                ARMOR_AUTO_CRAFTER,
                "&fanything that can be crafted using an",
                "&eArmor Forge",
                "&8⇨ &e⚡ &732 J/Item",
            ),
        ] {
            for (stack, tier) in [
                (
                    kind.guide_stack(&host, 1, Language::ENGLISH).unwrap(),
                    "&6Advanced Machine",
                ),
                (kind.stack(&host, 1).unwrap(), "&6高级机器"),
            ] {
                let expected = [
                    "",
                    "&fPlace this machine on top of a",
                    "&fchest or similar and make it craft",
                    source,
                    station,
                    "",
                    tier,
                    power,
                ];
                let components = stack.components().unwrap().as_nbt();
                assert_eq!(
                    components.get(&"minecraft:lore".into()),
                    Some(&Tag::List(expected.into_iter().map(colored_lore).collect())),
                    "{} should preserve the styled item lore",
                    kind.id(),
                );
            }
        }
    }

    #[test]
    fn auto_crafter_recipe_controls_keep_paper_components() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["barrier", "player_head", "crafting_table"]
                    .map(|item| Identifier::parse(&format!("minecraft:{item}")).unwrap()),
            )
            .unwrap();
        let recipe = RecipeView::Slimefun(recipe(VANILLA_AUTO_CRAFTER.id()).unwrap());
        let candidate = Pages {
            recipes: vec![VANILLA_AUTO_CRAFTER.id().into()],
            index: 0,
        };
        for (language, select, enabled, disabled) in [
            (
                Language::ENGLISH,
                "&aSelect this recipe",
                [
                    "&aThis recipe is currently enabled",
                    "",
                    "&eLeft Click &7to temporarily disable the recipe",
                    "&eRight Click &7to remove this recipe",
                ],
                [
                    "&cThis recipe is currently disabled",
                    "",
                    "&eLeft Click &7to re-enable this recipe",
                    "&eRight Click &7to remove this recipe",
                ],
            ),
            (
                Language::CHINESE,
                "&a选中此合成配方",
                [
                    "&a正在使用此合成配方",
                    "",
                    "&e左键 &7停用此合成配方",
                    "&e右键 &7删除此合成配方",
                ],
                [
                    "&c此合成配方已被禁用",
                    "",
                    "&e左键 &7使用此配方",
                    "&e右键 &7删除此配方",
                ],
            ),
        ] {
            let selection = [select];
            for (pages, paused, material, lines) in [
                (None, false, "minecraft:barrier", &enabled[..]),
                (None, true, "minecraft:player_head", &disabled[..]),
                (Some(&candidate), true, "minecraft:crafting_table", &selection[..]),
            ] {
                let items = preview(&host, &recipe, Variant::Enhanced, pages, paused, 0, language);
                let control = items[49].as_ref().unwrap();
                assert_eq!(control.item().id(&host), material);
                let components = control.components().unwrap().as_nbt();
                let (&name, lore) = lines.split_first().unwrap();
                assert_eq!(
                    components.get(&"minecraft:custom_name".into()),
                    Some(&colored_lore(name)),
                );
                let expected = (!lore.is_empty())
                    .then(|| Tag::List(lore.iter().copied().map(colored_lore).collect()));
                assert_eq!(components.get(&"minecraft:lore".into()), expected.as_ref());
                let profile = (material == "minecraft:player_head")
                    .then(|| EXCLAMATION_MARK.component());
                assert_eq!(components.get(&"minecraft:profile".into()), profile.as_ref());
            }
        }
    }

    #[test]
    fn a_vanilla_saved_key_and_two_pages_remain_exact() {
        let mut host = FakeHost::new();
        let black = Kind::Vanilla("minecraft:black_stained_glass_pane");
        let lime = Kind::Vanilla("minecraft:lime_stained_glass_pane");
        host.registries
            .resolve_items([black, lime].map(|kind| Identifier::parse(kind.id()).unwrap()))
            .unwrap();
        let previous = page_icon(&host, Language::ENGLISH, PREVIOUS, 1, 2).unwrap();
        let next = page_icon(&host, Language::ENGLISH, NEXT, 1, 2).unwrap();
        assert_eq!(previous.item(), black.stack(&host, 1).unwrap().item());
        assert_eq!(next.item(), lime.stack(&host, 1).unwrap().item());
        for (slot, title, color) in [
            (PREVIOUS, "⇦ 上一页", "white"),
            (NEXT, "下一页 ⇨", "dark_gray"),
        ] {
            let icon = page_icon(&host, Language::CHINESE, slot, 2, 2).unwrap();
            assert_eq!(
                icon.components().unwrap().as_nbt().get(&"minecraft:custom_name".into()),
                Some(&text(title, color, false)),
            );
        }
        assert_eq!(
            next.components()
                .unwrap()
                .as_nbt()
                .get(&"minecraft:lore".into()),
            Some(&Tag::List(vec![
                text("", "gray", false),
                text("(1 / 2)", "gray", false),
            ])),
        );
        let saved = paper_selection(&Compound::from([(
            "PublicBukkitValues".into(),
            Tag::compound([
                (
                    "slimefun:recipe_key",
                    Tag::String("demo:processing/oak_sticks".into()),
                ),
                ("slimefun:recipe_enabled", Tag::Byte(0)),
            ]),
        )]))
        .unwrap();
        assert_eq!(saved.recipe.as_deref(), Some("demo:processing/oak_sticks"));
        assert!(saved.disabled);
        assert!(!vanilla_key("demo:INVALID"));
        let mut pages = Pages {
            recipes: vec![
                "minecraft:stick".into(),
                "demo:processing/oak_sticks".into(),
            ],
            index: 0,
        };
        assert!(!pages.turn(PREVIOUS));
        assert!(pages.turn(NEXT));
        assert_eq!(pages.active(), "demo:processing/oak_sticks");
        assert!(!pages.turn(NEXT));
        assert!(pages.turn(PREVIOUS));
        assert!(!pages.turn(CONTROL));
        assert_eq!(pages.active(), "minecraft:stick");
        let recipe = recipe("VANILLA_AUTO_CRAFTER").unwrap();
        assert_eq!(
            recipe.inputs.map(|part| part.map(Kind::id)),
            [
                None,
                Some("CARGO_MOTOR"),
                None,
                Some("minecraft:crafting_table"),
                Some("CRAFTING_MOTOR"),
                Some("minecraft:crafting_table"),
                None,
                Some("ELECTRIC_MOTOR"),
                None
            ]
        );
    }
}
