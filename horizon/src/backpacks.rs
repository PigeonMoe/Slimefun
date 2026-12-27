// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex},
};

use mod_api::{
    AttachmentCodec, AttachmentType, ComponentId, Compound, ConfigFileError, ConfigPath, Hand,
    Holder, Host, HostTransaction, ITEM_ITEMS, Identifier, ItemPlace, ItemResource, ItemStack,
    MenuClosedEvent, MenuReplace, MenuSlotPlace, PermissionLevel, PlayerRef, Registrar,
    ResourceHandler, ServerHost, SoundSource, Tag, Text, Transaction,
};

use crate::{
    items::{
        ALUMINUM_INGOT, GOLD_6K, GOLD_10K, GOLD_14K, GOLD_16K, GOLD_22K, GOLD_24K, HeadTexture,
        Kind, item, item_id,
    },
    network_runtime::unwrap_list_item,
    recipes::{CraftingRecipe, Research, Stack},
    research,
    storage::decode_archived_slots,
    thermal_machines::{COOLING, COOLING_UNIT},
};

mod cooler;
mod tool;
use tool::ToolView;
#[cfg(test)]
mod menu_tests;
pub(crate) mod profile_edit;
use cooler::COOLER;
pub(crate) use cooler::CoolerFeed;

#[path = "special_backpacks.rs"]
mod special;
pub(crate) use special::{NECROMANCY, open_ender_chest};
pub(crate) use special::{ESSENCE_OF_AFTERLIFE, MAGIC_CRAFTING, NECROTIC_SKULL, keep_on_death};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct BackpackId {
    pub owner: u128,
    pub number: u32,
}

impl BackpackId {
    #[cfg(test)]
    pub(crate) fn storage_key(self) -> String {
        self.storage_key_for(None)
    }

    fn storage_key_for(self, generation: Option<u128>) -> String {
        format!("{}{}", storage_prefix(self.owner, generation), self.number)
    }

    fn lore(self) -> String {
        let owner = format!("{:032x}", self.owner);
        format!(
            "ID: {}-{}-{}-{}-{}#{}",
            &owner[..8],
            &owner[8..12],
            &owner[12..16],
            &owner[16..20],
            &owner[20..],
            self.number
        )
    }
}

fn storage_prefix(owner: u128, generation: Option<u128>) -> String {
    match generation {
        Some(id) => format!("{owner:032x}/{id:032x}#"),
        None => format!("{owner:032x}#"),
    }
}

fn parse_owner(value: &str) -> Option<u128> {
    let mut parts = value.split('-');
    let mut uuid = String::with_capacity(32);
    for length in [8, 4, 4, 4, 12] {
        let part = parts.next()?;
        if part.len() != length || !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        uuid.push_str(part);
    }
    if parts.next().is_some() {
        return None;
    }
    u128::from_str_radix(&uuid, 16).ok()
}

fn number(value: &str) -> Option<u32> {
    if value.is_empty()
        || value.len() > 10
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok().filter(|n| *n <= i32::MAX as u32)
}

const BASIC_BACKPACKS: Research = Research {
    id: "backpacks",
    name: "Backpacks",
    cost: 15,
};
const WOVEN_RESEARCH: Research = Research {
    id: "woven_backpack",
    name: "Woven Backpack",
    cost: 19,
};
const GILDED_RESEARCH: Research = Research {
    id: "gilded_backpack",
    name: "Gilded Backpack",
    cost: 22,
};
const RADIANT_RESEARCH: Research = Research {
    id: "radiant_backpack",
    name: "Radiant Backpack",
    cost: 25,
};

pub(crate) const RESEARCHES: &[Research] = &[
    BASIC_BACKPACKS,
    WOVEN_RESEARCH,
    GILDED_RESEARCH,
    RADIANT_RESEARCH,
    special::SOULBOUND_STORAGE,
    special::ENDER_STORAGE,
    special::NECROMANCY,
];

const BACKPACK_TEXTURE: HeadTexture = HeadTexture {
    profile: [1142674294, 177618442, -2100126135, -1576084528],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzQwY2IxZTY3YjUxMmFiMmQ0YmYzZDdhY2UwZWFhZjYxYzMyY2Q0NjgxZGRjMzk4N2NlYjMyNjcwNmEzM2ZhIn19fQ==",
};

item!(
    SMALL_BACKPACK,
    "player_head",
    "Small Backpack",
    "yellow",
    None,
    Some(BACKPACK_TEXTURE)
);
item!(
    MEDIUM_BACKPACK,
    "player_head",
    "Backpack",
    "yellow",
    None,
    Some(BACKPACK_TEXTURE)
);
item!(
    LARGE_BACKPACK,
    "player_head",
    "Large Backpack",
    "yellow",
    None,
    Some(BACKPACK_TEXTURE)
);
item!(
    WOVEN_BACKPACK,
    "player_head",
    "Woven Backpack",
    "yellow",
    None,
    Some(BACKPACK_TEXTURE)
);
item!(
    GILDED_BACKPACK,
    "player_head",
    "Gilded Backpack",
    "yellow",
    None,
    Some(BACKPACK_TEXTURE)
);
item!(
    RADIANT_BACKPACK,
    "player_head",
    "Radiant Backpack",
    "yellow",
    None,
    Some(BACKPACK_TEXTURE)
);
item!(
    RESTORED_BACKPACK,
    "player_head",
    "Restored Backpack",
    "yellow",
    None,
    Some(HeadTexture {
        profile: [-1425698168, -825869582, -1134229925, 1957903403],
        value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzljMzY4MWJmOGEyNzM4MjMyZmIzMDU1OTdmN2UyYTM0YTNhNWMxMzU2NzA1MjQ5ZTlhMzY1YjBiY2QwNDcwNWEifX19",
    })
);
item!(CLOTH, "paper", "Cloth", "aqua", None, None);

const LEATHER: Option<Kind> = Some(Kind::Vanilla("minecraft:leather"));

const fn casing(material: Option<Kind>, gold: Kind, center: Kind) -> [Option<Kind>; 9] {
    [
        material,
        None,
        material,
        Some(gold),
        Some(center),
        Some(gold),
        material,
        material,
        material,
    ]
}

const fn frame(gold: Kind, center: Kind) -> [Option<Kind>; 9] {
    [
        Some(gold),
        None,
        Some(gold),
        LEATHER,
        Some(center),
        LEATHER,
        Some(gold),
        None,
        Some(gold),
    ]
}

const fn recipe(
    inputs: [Option<Kind>; 9],
    kind: Kind,
    research: &'static Research,
) -> CraftingRecipe {
    CraftingRecipe {
        inputs,
        output: Stack { kind, count: 1 },
        research,
    }
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            Some(Kind::Vanilla("minecraft:white_wool")),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
        output: Stack {
            kind: CLOTH,
            count: 8,
        },
        research: &crate::food_machines::FIRST_AID,
    },
    recipe(
        casing(LEATHER, GOLD_6K, Kind::Vanilla("minecraft:chest")),
        SMALL_BACKPACK,
        &BASIC_BACKPACKS,
    ),
    recipe(
        casing(LEATHER, GOLD_10K, SMALL_BACKPACK),
        MEDIUM_BACKPACK,
        &BASIC_BACKPACKS,
    ),
    recipe(
        casing(LEATHER, GOLD_14K, MEDIUM_BACKPACK),
        LARGE_BACKPACK,
        &BASIC_BACKPACKS,
    ),
    recipe(
        casing(Some(CLOTH), GOLD_16K, LARGE_BACKPACK),
        WOVEN_BACKPACK,
        &WOVEN_RESEARCH,
    ),
    recipe(
        frame(GOLD_22K, WOVEN_BACKPACK),
        GILDED_BACKPACK,
        &GILDED_RESEARCH,
    ),
    recipe(
        frame(GOLD_24K, GILDED_BACKPACK),
        RADIANT_BACKPACK,
        &RADIANT_RESEARCH,
    ),
    recipe(
        [
            Some(CLOTH),
            Some(CLOTH),
            Some(CLOTH),
            Some(ALUMINUM_INGOT),
            Some(COOLING_UNIT),
            Some(ALUMINUM_INGOT),
            Some(ALUMINUM_INGOT),
            Some(ALUMINUM_INGOT),
            Some(ALUMINUM_INGOT),
        ],
        COOLER,
        &COOLING,
    ),
];

fn tier(id: &str) -> Option<(u32, &'static Research)> {
    Some(match id {
        "SMALL_BACKPACK" => (9, &BASIC_BACKPACKS),
        "MEDIUM_BACKPACK" => (18, &BASIC_BACKPACKS),
        "LARGE_BACKPACK" => (27, &BASIC_BACKPACKS),
        "WOVEN_BACKPACK" => (36, &WOVEN_RESEARCH),
        "GILDED_BACKPACK" => (45, &GILDED_RESEARCH),
        "RADIANT_BACKPACK" => (54, &RADIANT_RESEARCH),
        "COOLER" => (cooler::SIZE, &COOLING),
        "BOUND_BACKPACK" => (36, &special::SOULBOUND_STORAGE),
        _ => return None,
    })
}

fn text(value: &str, color: &str, italic: bool) -> Tag {
    Tag::compound([
        ("text", Tag::String(value.into())),
        ("color", Tag::String(color.into())),
        ("italic", Tag::Byte(i8::from(italic))),
    ])
}

pub(crate) fn item_lore(id: &str) -> Option<Tag> {
    if id == special::ENDER_BACKPACK.id() {
        return Some(special::ender_lore());
    }
    if id == RESTORED_BACKPACK.id() {
        return Some(Tag::List(vec![
            Tag::String("".into()),
            text("Retrieve your lost items", "gray", false),
            text("ID: <ID>", "gray", false),
            Tag::String("".into()),
            open_lore(),
        ]));
    }
    let (size, _) = tier(id)?;
    let mut label = size.to_string();
    if size == 54 {
        label.push_str(" (Double chest)");
    }
    let mut lines = Vec::new();
    if id == COOLER.id() {
        for description in [
            "Allows you to store Juices/Smoothies",
            "and automatically consumes them when you are hungry",
            "and you have this in your Inventory",
        ] {
            lines.push(text(description, "white", false));
        }
    }
    lines.extend([
        Tag::String("".into()),
        Tag::compound([
            ("text", Tag::String("Size: ".into())),
            ("color", Tag::String("gray".into())),
            ("italic", Tag::Byte(0)),
            ("extra", Tag::List(vec![text(&label, "yellow", false)])),
        ]),
        text("ID: <ID>", "gray", false),
        Tag::String("".into()),
        open_lore(),
    ]);
    Some(Tag::List(lines))
}

fn open_lore() -> Tag {
    Tag::compound([
        ("text", Tag::String("Right Click".into())),
        ("color", Tag::String("yellow".into())),
        ("italic", Tag::Byte(0)),
        ("extra", Tag::List(vec![text(" to open", "gray", false)])),
    ])
}

// Paper's SlimefunBackpack class includes Coolers and restored packs, but
// EnderBackpack only opens the player's Ender Chest.
pub(crate) fn storage_backpack_id(id: &str) -> bool {
    tier(id).is_some() || id == RESTORED_BACKPACK.id()
}

pub(crate) fn opens_menu(id: &str) -> bool {
    id == special::ENDER_BACKPACK.id() || storage_backpack_id(id)
}

fn storage_backpack(stack: &ItemStack) -> bool {
    item_id(stack).as_deref().is_some_and(storage_backpack_id)
}

fn allowed_contents(host: &dyn Host, stack: &ItemStack) -> bool {
    let material = stack.item().id(host);
    if material.is_empty()
        || matches!(material.as_str(), "minecraft:air" | "minecraft:shulker_box")
        || material
            .strip_prefix("minecraft:")
            .is_some_and(|path| path.ends_with("_shulker_box"))
    {
        return false;
    }
    !storage_backpack(stack)
}

fn allowed_in_view(host: &dyn Host, cooler: bool, stack: &ItemStack) -> bool {
    if cooler {
        crate::juice::identify(host, stack).is_some()
    } else {
        allowed_contents(host, stack)
    }
}

pub(crate) fn validate_imported_slot(
    host: &dyn Host,
    number: u32,
    slot: usize,
    stack: &ItemStack,
) -> Result<(), String> {
    if !allowed_contents(host, stack) {
        return Err(format!(
            "背包 {number} 的第 {slot} 槽包含不可存入背包的物品。"
        ));
    }
    Ok(())
}

fn append_literal(value: &Tag, output: &mut String, depth: u8) -> Option<()> {
    if depth >= 8 {
        return None;
    }
    match value {
        Tag::String(text) => {
            let text = text.to_string().ok()?;
            if output.len() + text.len() > 128 {
                return None;
            }
            output.push_str(&text);
        }
        Tag::Compound(node) => {
            append_literal(node.get(&"text".into())?, output, depth + 1)?;
            if let Some(extra) = node.get(&"extra".into()) {
                append_literal(extra, output, depth + 1)?;
            }
        }
        Tag::List(children) => {
            for child in children {
                append_literal(unwrap_list_item(child), output, depth + 1)?;
            }
        }
        _ => return None,
    }
    Some(())
}

// The Paper profile and the first-open assignment both see the same lore
// string, including when NbtOps wrapped a bare string in a mixed list.
fn id_line(line: &Tag) -> Option<String> {
    let mut literal = String::new();
    append_literal(unwrap_list_item(line), &mut literal, 0)?;
    Some(literal)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Binding {
    Blank,
    Named(BackpackId),
}

fn binding(stack: &ItemStack) -> Result<Binding, &'static str> {
    optional_binding(stack)?.ok_or("The backpack has no ID lore.")
}

fn optional_binding(stack: &ItemStack) -> Result<Option<Binding>, &'static str> {
    let Some(tags) = stack.components() else {
        return Ok(None);
    };
    let Some(Tag::List(lines)) = tags.as_nbt().get(&"minecraft:lore".into()) else {
        return Ok(None);
    };
    let mut found = None;
    for line in lines {
        let Some(literal) = id_line(line) else {
            continue;
        };
        let literal = literal.strip_prefix("§7").unwrap_or(&literal);
        let Some(value) = literal.strip_prefix("ID: ") else {
            continue;
        };
        if found.is_some() {
            return Err("The backpack has more than one ID.");
        }
        let parsed = if value == "<ID>" {
            Binding::Blank
        } else {
            let (owner, id) = value.split_once('#').ok_or("Invalid Paper backpack ID.")?;
            Binding::Named(BackpackId {
                owner: parse_owner(owner).ok_or("Invalid Paper backpack owner UUID.")?,
                number: number(id).ok_or("Invalid Paper backpack number.")?,
            })
        };
        found = Some(parsed);
    }
    Ok(found)
}

fn backpack_data(host: &dyn Host, stack: &ItemStack) -> Result<(Binding, u32), &'static str> {
    if stack.item().id(host) != "minecraft:player_head" {
        return Err("Hold a numbered Slimefun backpack.");
    }
    let capacity = item_id(stack)
        .as_deref()
        .and_then(tier)
        .map(|(size, _)| size)
        .ok_or("Hold a numbered Slimefun backpack.")?;
    Ok((binding(stack)?, capacity))
}

fn backpack_item(host: &dyn Host, stack: &ItemStack) -> Result<(Binding, u32), &'static str> {
    if stack.count() != 1 {
        return Err("Backpacks must be held one at a time.");
    }
    backpack_data(host, stack)
}

fn upgrade_source(
    host: &dyn Host,
    stack: &ItemStack,
) -> Result<Option<(BackpackId, u32)>, &'static str> {
    // The crafting grid and Auto-Crafter supply the original stack when
    // paying for one ingredient. Only blank shells may be split safely.
    match backpack_data(host, stack)? {
        (Binding::Blank, _) => Ok(None),
        (Binding::Named(id), size) if stack.count() == 1 => Ok(Some((id, size))),
        (Binding::Named(_), _) => Err("Separate numbered backpacks before upgrading them."),
    }
}

fn held_id(host: &dyn Host, stack: &ItemStack) -> Result<(BackpackId, u32), &'static str> {
    let (binding, capacity) = backpack_item(host, stack)?;
    match binding {
        Binding::Named(id) => Ok((id, capacity)),
        Binding::Blank => Err("This backpack has no existing Paper ID."),
    }
}

// A recovery head has no fixed tier. Its numbered record supplies the current capacity.
fn restored_id(host: &dyn Host, stack: &ItemStack) -> Result<BackpackId, &'static str> {
    if stack.count() != 1 || !RESTORED_BACKPACK.matches(host, stack) {
        return Err("Hold a single restored Slimefun backpack.");
    }
    match binding(stack)? {
        Binding::Named(id) => Ok(id),
        Binding::Blank => Err("A restored backpack must reference an existing backpack ID."),
    }
}

pub(crate) fn assign_item_id(stack: &mut ItemStack, id: BackpackId) -> Result<(), &'static str> {
    if binding(stack)? != Binding::Blank {
        return Err("The backpack already has a different ID.");
    }
    let mut components = stack
        .components()
        .ok_or("The backpack has no ID lore.")?
        .as_nbt()
        .clone();
    let Some(Tag::List(lines)) = components.get_mut(&"minecraft:lore".into()) else {
        return Err("The backpack has no ID lore.");
    };
    let line = lines
        .iter_mut()
        .find(|line| matches!(id_line(line).as_deref(), Some("ID: <ID>" | "§7ID: <ID>")))
        .ok_or("The backpack has no blank ID lore.")?;
    *line = text(&id.lore(), "gray", false);
    stack
        .set_components(components)
        .map_err(|_| "Could not update the backpack ID.")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Backpack {
    pub size: u32,
    pub slots: BTreeMap<u32, ItemStack>,
    paper: bool,
}

fn valid_size(size: u32) -> bool {
    (9..=54).contains(&size) && size.is_multiple_of(9)
}

impl Backpack {
    pub(crate) fn to_nbt(&self, host: &dyn Host) -> Result<Compound, &'static str> {
        // The world store and the player's handover checkpoint are both local.
        self.encode_items(host, ItemStack::to_saved_nbt)
    }

    fn encode_items(
        &self,
        host: &dyn Host,
        encode: impl Fn(&ItemStack, &dyn Host) -> Option<Compound>,
    ) -> Result<Compound, &'static str> {
        let mut items = Compound::new();
        if !valid_size(self.size) {
            return Err("Invalid backpack size.");
        }
        for (&slot, stack) in &self.slots {
            if slot >= self.size || !allowed_contents(host, stack) {
                return Err("The backpack contains an invalid slot or a prohibited item.");
            }
            let item = encode(stack, host).ok_or("Cannot save the backpack item.")?;
            items.insert(slot.to_string().as_str().into(), Tag::Compound(item));
        }
        Ok(Compound::from([
            ("size".into(), Tag::Int(self.size as i32)),
            ("slots".into(), Tag::Compound(items)),
            ("paper".into(), Tag::Byte(i8::from(self.paper))),
        ]))
    }

    pub(crate) fn from_nbt(host: &dyn Host, data: &Compound) -> Result<Self, &'static str> {
        let Some(Tag::Int(size)) = data.get(&"size".into()) else {
            return Err("The saved backpack has no size.");
        };
        let size = u32::try_from(*size)
            .ok()
            .filter(|size| valid_size(*size))
            .ok_or("Invalid backpack size.")?;
        let Some(Tag::Compound(items)) = data.get(&"slots".into()) else {
            return Err("The saved backpack has no slot data.");
        };
        let Some(Tag::Byte(paper @ (0 | 1))) = data.get(&"paper".into()) else {
            return Err("The saved backpack has no recognized origin.");
        };
        let mut slots = BTreeMap::new();
        for (key, item) in items {
            let slot = key
                .to_string()
                .ok()
                .and_then(|key| number(&key))
                .filter(|&slot| slot < size)
                .ok_or("Invalid saved backpack slot.")?;
            let Tag::Compound(data) = item else {
                return Err("Invalid saved backpack item.");
            };
            let stack = ItemStack::from_saved_nbt(host, data)
                .filter(|stack| allowed_contents(host, stack))
                .ok_or("The saved backpack contains an invalid or prohibited item.")?;
            slots.insert(slot, stack);
        }
        Ok(Self {
            size,
            slots,
            paper: *paper == 1,
        })
    }
}

pub(crate) fn stage_snapshot_bag<'a>(
    host: &dyn Host,
    number: u32,
    contents: impl ExactSizeIterator<Item = &'a [u8]>,
    mut decode: impl FnMut(&[u8]) -> Option<ItemStack>,
) -> Result<Compound, String> {
    let size = u32::try_from(contents.len())
        .ok()
        .filter(|&size| valid_size(size))
        .ok_or("同步档案中的背包容量无效。")?;
    let mut slots = BTreeMap::new();
    for (slot, bytes) in contents.enumerate() {
        if !bytes.is_empty() {
            let item = decode(bytes)
                .ok_or_else(|| format!("无法解码同步档案中背包 {number} 的第 {slot} 槽。"))?;
            slots.insert(slot as u32, item);
        }
    }
    // A transfer imports item values. Stack identities belong to the source server.
    Backpack {
        size,
        slots,
        paper: false,
    }
    .encode_items(host, ItemStack::to_nbt)
    .map_err(|error| format!("无法保存同步档案中的背包 {number}。{error}"))
}

fn archived_records(
    profile: &toml::Table,
    owner: u128,
) -> Result<BTreeMap<u32, &toml::Table>, String> {
    if profile.get("format").and_then(toml::Value::as_integer) != Some(1) {
        return Err("Unsupported archived Paper backpack format.".into());
    }
    let owner = format!("{owner:032x}");
    if profile.get("player").and_then(toml::Value::as_str) != Some(owner.as_str()) {
        return Err("The archived Paper profile has a different owner UUID.".into());
    }
    if profile
        .get("paper_profile")
        .and_then(toml::Value::as_str)
        .is_none()
    {
        return Err("The original Paper profile is absent from this archive.".into());
    }
    if let Some(issues) = profile.get("paper_profile_issues") {
        let issues = issues
            .as_array()
            .ok_or("Invalid Paper profile diagnostics.")?;
        if let Some(first) = issues.first() {
            let first = first.as_str().ok_or("Invalid Paper profile diagnostic.")?;
            return Err(format!("The Paper profile is ambiguous. {first}"));
        }
    }
    let entries = profile
        .get("backpacks")
        .and_then(toml::Value::as_array)
        .ok_or("The Paper profile has no restorable backpack records.")?;
    let mut found = BTreeMap::new();
    for entry in entries {
        let entry = entry.as_table().ok_or("Invalid Paper backpack record.")?;
        let number = entry
            .get("id")
            .and_then(toml::Value::as_integer)
            .and_then(|n| i32::try_from(n).ok())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("Invalid archived Paper backpack number.")?;
        if found.insert(number, entry).is_some() {
            return Err(format!(
                "The Paper profile repeats backpack number {number}."
            ));
        }
    }
    Ok(found)
}

fn archived_backpack(
    profile: &toml::Table,
    id: BackpackId,
    expected_size: Option<u32>,
) -> Result<Option<(&toml::Table, u32)>, String> {
    let records = archived_records(profile, id.owner)?;
    let Some(&entry) = records.get(&id.number) else {
        return Ok(None);
    };
    let size = archived_size(entry).ok_or("The archived Paper backpack has an invalid size.")?;
    if expected_size.is_some_and(|expected| size != expected) {
        return Err("The Paper backpack size does not match the held backpack tier.".into());
    }
    Ok(Some((entry, size)))
}

fn archived_size(entry: &toml::Table) -> Option<u32> {
    entry
        .get("size")
        .and_then(toml::Value::as_integer)
        .and_then(|size| u32::try_from(size).ok())
        .filter(|&size| valid_size(size))
}

pub(crate) fn read_profile(
    host: &dyn ServerHost,
    owner: u128,
) -> Result<Option<toml::Table>, String> {
    let path = ConfigPath::new(&format!("storage-import/backpacks/{owner:032x}.toml"))
        .expect("hexadecimal UUID is a valid archive path");
    let bytes = match host.world_data_files().read(&path) {
        Ok(bytes) => bytes,
        Err(ConfigFileError::NotFound) => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Could not read the archived Paper backpack: {error}"
            ));
        }
    };
    let text =
        std::str::from_utf8(&bytes).map_err(|_| "The Paper backpack archive must be UTF-8.")?;
    text.parse()
        .map(Some)
        .map_err(|_| "The Paper backpack archive contains invalid TOML.".into())
}

fn load_paper(
    host: &dyn ServerHost,
    id: BackpackId,
    expected_size: Option<u32>,
) -> Result<Backpack, String> {
    load_paper_for_recovery(host, id, expected_size, None)
}

// The command localizes absent records. Keep format, ownership, and decoding
// errors distinct so a damaged archive is never mistaken for an absent bag.
fn load_paper_for_recovery(
    host: &dyn ServerHost,
    id: BackpackId,
    expected_size: Option<u32>,
    missing: Option<&str>,
) -> Result<Backpack, String> {
    if crate::pm_profile::committed_generation(host, id.owner)?.is_some() {
        return Err(missing
            .unwrap_or("本服当前的同步档案不包含这个背包。")
            .into());
    }
    if let Some(profile) = read_profile(host, id.owner)? {
        let (row, size) = archived_backpack(&profile, id, expected_size)?.ok_or_else(|| {
            missing.unwrap_or("The Paper profile does not contain this backpack number.")
        })?;
        let slots = decode_archived_slots(host, row, size)?;
        return Ok(Backpack {
            size,
            slots,
            paper: true,
        });
    }
    crate::pm_profile::with_archive(host, id.owner, |profile| {
        let contents = profile
            .backpacks
            .get(&id.number)
            .ok_or_else(|| missing.unwrap_or("同步档案中没有此背包编号。"))?;
        let size = contents.len() as u32;
        if expected_size.is_some_and(|expected| expected != size) {
            return Err("同步档案中的背包容量与当前背包不一致。".into());
        }
        let mut slots = BTreeMap::new();
        for (slot, encoded) in contents.iter().enumerate() {
            if !encoded.is_empty() {
                let item = host
                    .item_from_saved_gzip_nbt(encoded.to_vec())
                    .ok_or_else(|| format!("无法解码同步背包第 {slot} 槽的 Paper 物品。"))?;
                slots.insert(slot as u32, item);
            }
        }
        Ok(Backpack {
            size,
            slots,
            paper: true,
        })
    })?
    .ok_or_else(|| {
        missing
            .unwrap_or("There is no Paper archive for this backpack owner.")
            .into()
    })
}

/// The canonical record store is shared across dimensions and its writes join the item transaction.
pub(crate) trait BackpackStore: Send + Sync {
    fn load(&self, host: &mut dyn ServerHost, id: BackpackId) -> Result<Option<Compound>, String>;
    fn save(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        id: BackpackId,
        data: Compound,
    ) -> Result<(), String>;
}

static RECORDS: AttachmentType<Compound> = AttachmentType {
    namespace: "slimefun",
    name: "backpacks",
    default: Compound::new,
    codec: Some(AttachmentCodec {
        encode: |value| Ok(value.clone()),
        decode: |value| Ok(value.clone()),
    }),
    copy_on_death: false,
    sync: false,
};
static RECORDS_ID: LazyLock<Identifier> = LazyLock::new(|| {
    Identifier::parse("slimefun:backpacks").expect("the Slimefun backpack attachment ID")
});

pub(crate) struct GlobalBackpacks;

pub(crate) const DEFAULT_CONFIG: &str = "\n[player-sync]\nenabled = false\n";

fn available_generation(host: &dyn ServerHost, player: u128) -> Result<Option<u128>, String> {
    require_unfrozen_owner(host, player)?;
    crate::player_sync::active_generation(host, player)
}

fn check_owner(
    host: &dyn ServerHost,
    actor: u128,
    actor_generation: Option<u128>,
    owner: u128,
    strict: bool,
) -> Result<Option<u128>, String> {
    if actor == owner {
        return Ok(actor_generation);
    }
    if strict || actor_generation.is_some() || available_generation(host, owner)?.is_some() {
        return Err("网络模式下只能使用或升级本人的背包。".into());
    }
    Ok(None)
}

fn accessible_generation(
    host: &dyn ServerHost,
    actor: u128,
    owner: u128,
) -> Result<Option<u128>, String> {
    let actor_generation = available_generation(host, actor)?;
    check_owner(
        host,
        actor,
        actor_generation,
        owner,
        crate::player_sync::strict(),
    )
}

pub(crate) fn check_workbench(
    host: &dyn ServerHost,
    player: PlayerRef,
    slots: &[Option<ItemStack>; 9],
) -> Result<(), String> {
    check_workbench_access(host, player, slots, crate::player_sync::strict())
}

fn check_workbench_access(
    host: &dyn ServerHost,
    player: PlayerRef,
    slots: &[Option<ItemStack>; 9],
    strict: bool,
) -> Result<(), String> {
    let actor = player.uuid();
    let generation = available_generation(host, actor)?;
    for stack in slots
        .iter()
        .flatten()
        .filter(|stack| storage_backpack(stack))
    {
        match binding(stack) {
            Ok(Binding::Named(id)) => {
                check_owner(host, actor, generation, id.owner, strict)?;
            }
            Err(error) if strict || generation.is_some() => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

fn require_unfrozen_owner(host: &dyn ServerHost, owner: u128) -> Result<(), String> {
    if host.player_frozen_handover(owner).is_some() {
        return Err("背包所有者正在换服，暂时无法操作这个背包。".into());
    }
    Ok(())
}

// Committed owners keep their edits in the same player checkpoint as their
// inventory. An absent entry may still live in an older world save or SFP1.
// A refused read, malformed entry, or empty bag must never revive those items.
fn player_bag_entries(
    host: &dyn ServerHost,
    owner: u128,
    generation: u128,
    key: &str,
) -> Result<Compound, String> {
    host.player_transfer_profile_entries(owner, &crate::pm_profile::SECTION, generation, key)
        .map_err(|_| "无法读取本次交接的玩家背包记录。".into())
}

fn write_bag_records(
    host: &mut dyn ServerHost,
    owner: u128,
    generation: Option<u128>,
    records: impl IntoIterator<Item = (u32, Compound)>,
) -> Result<(), String> {
    if let Some(generation) = generation {
        let entries = records
            .into_iter()
            .map(|(number, bag)| (number.to_string().as_str().into(), Tag::Compound(bag)))
            .collect();
        return host
            .player_update_transfer_profile_entries(
                owner,
                &crate::pm_profile::SECTION,
                generation,
                entries,
            )
            .map_err(|_| "无法保存本次交接的玩家背包记录。".into());
    }

    // Local owners can still lend a bag to someone else, including offline.
    let mut data = RECORDS
        .get_existing(host, Holder::Server)
        .map_err(|_| "The global backpack store is unavailable.")?
        .unwrap_or_default();
    for (number, bag) in records {
        let key = BackpackId { owner, number }.storage_key_for(None);
        data.insert(key.as_str().into(), Tag::Compound(bag));
    }
    RECORDS
        .set(host, Holder::Server, data)
        .map_err(|_| "Could not write the global backpack record.".into())
}

impl BackpackStore for GlobalBackpacks {
    fn load(&self, host: &mut dyn ServerHost, id: BackpackId) -> Result<Option<Compound>, String> {
        let generation = crate::pm_profile::committed_generation(host, id.owner)?;
        if let Some(generation) = generation {
            let key = id.number.to_string();
            let mut entries = player_bag_entries(host, id.owner, generation, &key)?;
            if !entries.is_empty() {
                return match entries.remove(&key.as_str().into()) {
                    Some(Tag::Compound(record)) if entries.is_empty() => Ok(Some(record)),
                    _ => Err("玩家背包记录损坏。".into()),
                };
            }
        }
        let key = id.storage_key_for(generation);
        let lookup = |data: &Compound| data.get(&key.as_str().into()).cloned();
        let decoded = RECORDS
            .with_decoded(host, Holder::Server, |data| data.map(lookup))
            .map_err(|_| "The global backpack store is unavailable.")?;
        let record = match decoded {
            Some(record) => record,
            None => RECORDS
                .get_existing(host, Holder::Server)
                .map_err(|_| "The global backpack store is unavailable.")?
                .as_ref()
                .and_then(lookup),
        };
        match record {
            Some(Tag::Compound(record)) => Ok(Some(record)),
            Some(_) => Err("The global backpack record is corrupt.".into()),
            None => {
                let Some(generation) = generation else {
                    return Ok(None);
                };
                crate::pm_profile::with_committed_profile(host, id.owner, generation, |profile| {
                    profile
                        .backpacks
                        .get(&id.number)
                        .map(|slots| {
                            stage_snapshot_bag(
                                host,
                                id.number,
                                slots.iter().map(std::borrow::Cow::as_ref),
                                |bytes| host.item_from_saved_gzip_nbt(bytes.to_vec()),
                            )
                        })
                        .transpose()
                })
            }
        }
    }

    fn save(
        &self,
        host: &mut dyn ServerHost,
        _: &Transaction,
        id: BackpackId,
        record: Compound,
    ) -> Result<(), String> {
        // A recovered head may be held by another player while its owner transfers.
        require_unfrozen_owner(host, id.owner)?;
        let generation = crate::pm_profile::committed_generation(host, id.owner)?;
        write_bag_records(host, id.owner, generation, [(id.number, record)])
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CaptureBags<'a> {
    Legacy(Option<&'a toml::Table>),
    Committed(u128),
}

fn live_bag_records(
    host: &dyn ServerHost,
    owner: u128,
    generation: Option<u128>,
    limit: usize,
) -> Result<BTreeMap<u32, Compound>, String> {
    let prefix = storage_prefix(owner, generation);
    let records = host
        .server_attachment_entries(&RECORDS_ID, &prefix, limit as u32)
        .map_err(|_| "无法读取全局背包存档。")?;
    let mut live = decode_bag_records(records, &prefix)?;
    if let Some(generation) = generation {
        let entries = player_bag_entries(host, owner, generation, "")?;
        // Upgrade lazily. Old same-generation entries remain as a fallback
        // only until a player checkpoint shadows them, including empty bags.
        live.extend(decode_bag_records(entries, "")?);
        if live.len() > limit {
            return Err("Slimefun 同步档案的背包数量超出允许范围。".into());
        }
    }
    Ok(live)
}

fn decode_bag_records(records: Compound, prefix: &str) -> Result<BTreeMap<u32, Compound>, String> {
    let mut live = BTreeMap::new();
    for (key, record) in records {
        let number = key
            .to_string()
            .ok()
            .and_then(|key| key.strip_prefix(prefix).and_then(number))
            .ok_or("存档中有无效的背包编号。")?;
        let Tag::Compound(record) = record else {
            return Err("无法读取存档中的背包。".into());
        };
        if live.insert(number, record).is_some() {
            return Err("存档中有重复的背包编号。".into());
        }
    }
    Ok(live)
}

pub(crate) fn visit_snapshot_bags(
    host: &dyn ServerHost,
    owner: u128,
    bags: CaptureBags<'_>,
    limit: usize,
    mut visit: impl FnMut(&dyn ServerHost, u32, Backpack) -> Result<(), String>,
) -> Result<(), String> {
    let (generation, paper) = match bags {
        CaptureBags::Legacy(paper) => (None, paper),
        CaptureBags::Committed(generation) => (Some(generation), None),
    };
    if crate::pm_profile::committed_generation(host, owner)? != generation {
        return Err("采集期间背包档案版本已更换。".into());
    }
    let live = live_bag_records(host, owner, generation, limit)?;
    let archived = paper
        .map(|paper| archived_records(paper, owner))
        .transpose()?;
    let new_bags = archived.as_ref().map_or(0, |bags| {
        bags.keys().filter(|id| !live.contains_key(*id)).count()
    });
    if live.len() + new_bags > limit {
        return Err("Slimefun 同步档案的背包数量超出允许范围。".into());
    }
    for (id, row) in archived.into_iter().flatten() {
        if live.contains_key(&id) {
            continue;
        }
        let size = archived_size(row).ok_or("存档中的背包容量无效。")?;
        let slots = decode_archived_slots(host, row, size)?;
        // Transfer capture and profile-load edits can consume a normalized
        // Paper bag before its first restore into the live attachment.
        for (&slot, stack) in &slots {
            validate_imported_slot(host, id, slot as usize, stack)?;
        }
        visit(
            host,
            id,
            Backpack {
                size,
                slots,
                paper: true,
            },
        )?;
    }
    for (id, record) in live {
        visit(host, id, Backpack::from_nbt(host, &record)?)?;
    }
    Ok(())
}

const BAG_LIMIT: &str = "Slimefun 同步档案的背包数量已达上限，无法创建新背包。";

/// Paper assigns the next ID after the last backpack in the owner's profile.
fn next_number(
    host: &mut dyn ServerHost,
    owner: u128,
    archived: Option<&[u32]>,
) -> Result<u32, String> {
    use crate::pm_profile::{MAX_BACKPACKS, with_committed_profile};

    let maximum = if let Some(generation) = crate::pm_profile::committed_generation(host, owner)? {
        // Match export's union of sparse IDs. An edited or emptied incoming
        // bag still occupies exactly one entry in this generation's profile.
        let live = live_bag_records(host, owner, Some(generation), MAX_BACKPACKS)?;
        with_committed_profile(host, owner, generation, |profile| {
            let incoming = &profile.backpacks;
            let added = live.keys().filter(|id| !incoming.contains_key(id)).count();
            if incoming.len() + added >= MAX_BACKPACKS {
                return Err(BAG_LIMIT.into());
            }
            let last = incoming.keys().next_back().max(live.keys().next_back());
            Ok(last.copied())
        })?
    } else {
        // A standalone player with no import keeps Paper's unrestricted local
        // allocation. An explicit empty archive still represents a sync profile.
        let mut maximum = archived.and_then(|ids| ids.last().copied());
        let mut count = archived.map_or(0, <[u32]>::len);
        if count >= MAX_BACKPACKS {
            return Err(BAG_LIMIT.into());
        }
        let prefix = storage_prefix(owner, None);
        let mut scan = |records: &Compound| -> Result<(), String> {
            for key in records.keys() {
                let Ok(key) = key.to_string() else { continue };
                let Some(suffix) = key.strip_prefix(&prefix) else {
                    continue;
                };
                let current = number(suffix)
                    .ok_or("The owner already has an invalid live backpack number.")?;
                maximum = maximum.max(Some(current));
                if archived.is_some_and(|ids| ids.binary_search(&current).is_err()) {
                    count += 1;
                    if count >= MAX_BACKPACKS {
                        return Err(BAG_LIMIT.into());
                    }
                }
            }
            Ok(())
        };
        // Only IDs are needed. Borrow the decoded store instead of cloning
        // every player's items just to check the next number.
        let decoded = RECORDS
            .with_decoded(host, Holder::Server, |data| data.map(&mut scan))
            .map_err(|_| "The global backpack store is unavailable.")?;
        if let Some(result) = decoded {
            result?;
        } else if let Some(records) = RECORDS
            .get_existing(host, Holder::Server)
            .map_err(|_| "The global backpack store is unavailable.")?
        {
            scan(&records)?;
        }
        maximum
    };
    match maximum {
        None => Ok(0),
        Some(last) if last < i32::MAX as u32 => Ok(last + 1),
        Some(_) => Err("This owner's backpack numbers are exhausted.".into()),
    }
}

// Keep only sorted IDs. Local checkpoints may shadow any of the sparse
// entries before the first transfer. Match the archive order in capture_state.
fn archived_ids(host: &dyn ServerHost, owner: u128) -> Result<Option<Vec<u32>>, String> {
    if crate::pm_profile::committed_generation(host, owner)?.is_some() {
        // next_number reads this generation under the item transaction.
        return Ok(None);
    }
    if let Some(profile) = read_profile(host, owner)? {
        return Ok(Some(
            archived_records(&profile, owner)?.into_keys().collect(),
        ));
    }
    crate::pm_profile::with_archive(host, owner, |profile| {
        Ok(profile.backpacks.into_keys().collect())
    })
}

fn create_record(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    owner: u128,
    size: u32,
    reserved: Option<&[u32]>,
) -> Result<BackpackId, String> {
    let id = BackpackId {
        owner,
        number: next_number(host, owner, reserved)?,
    };
    if GlobalBackpacks.load(host, id)?.is_some() {
        return Err("A backpack already has the new identity.".into());
    }
    let record = Backpack {
        size,
        slots: BTreeMap::new(),
        paper: false,
    }
    .to_nbt(host)?;
    GlobalBackpacks.save(host, tx, id, record)?;
    Ok(id)
}

fn initialize_held(
    host: &mut dyn ServerHost,
    place: &ItemPlace,
    owner: u128,
    reserved: Option<&[u32]>,
) -> Result<(BackpackId, u32), String> {
    let stack = place
        .stack(host)
        .ok_or("The backpack left the player's hand.")?;
    let (binding, size) = backpack_item(host, &stack)?;
    if binding != Binding::Blank {
        return Err("The held backpack already has an ID.".into());
    }
    initialize_blank(host, place, owner, reserved, &stack, size).map(|id| (id, size))
}

fn initialize_blank(
    host: &mut dyn ServerHost,
    place: &ItemPlace,
    owner: u128,
    reserved: Option<&[u32]>,
    stack: &ItemStack,
    size: u32,
) -> Result<BackpackId, String> {
    host.transaction(|host, tx| {
        if stack.count() != 1 || place.stack(host).as_ref() != Some(stack) {
            return Err("The held item changed before binding.".into());
        }
        let id = create_record(host, tx, owner, size, reserved)?;
        let mut bound = stack.clone();
        assign_item_id(&mut bound, id)?;
        // BackpackListener.setBackpackId changes only the held item's lore.
        // Exchanging it would leave the blank shell in a creative player's hand.
        let mut assigned = false;
        if !place.edit(host, tx, |live| {
            if live == stack {
                *live = bound.clone();
                assigned = true;
            }
        }) || !assigned
        {
            return Err("Could not bind the backpack in the player's hand.".into());
        }
        let current = place
            .stack(host)
            .ok_or("The bound backpack is missing from the hand.")?;
        if current != bound || binding(&current) != Ok(Binding::Named(id)) {
            return Err("The hand did not keep the bound backpack.".into());
        }
        Ok(id)
    })
}

// A numbered output must fit as a separate item even when a blank template
// could have stacked. For newly allocated records there are no open views.
// Paper closes all views of the same PlayerBackpack on upgrade. The engine
// returns cursor items on close, so only the caller that committed the
// inventory and output transaction may finish this operation.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct NumberedCraft {
    views: Vec<(u128, i32, mod_api::MenuRef)>,
}

impl NumberedCraft {
    fn capture(host: &dyn ServerHost, id: BackpackId, generation: Option<u128>) -> Self {
        let candidates: Vec<_> = VIEWERS
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, view)| view.id == id && view.generation == generation)
            .map(|(&viewer, view)| (viewer, view.window))
            .collect();
        // Release the viewer lock before calling the host. Window numbers
        // can be reused, so retain the actual menu generation as well.
        let views = candidates
            .into_iter()
            .filter_map(|(uuid, window)| Some((uuid, window, host.menu(uuid, window)?)))
            .collect();
        Self { views }
    }

    pub(crate) fn complete(self, host: &mut dyn ServerHost) {
        for (uuid, window, menu) in self.views {
            if host.menu(uuid, window) == Some(menu) {
                host.close_menu(uuid);
            }
        }
    }
}

fn upgrade_bound(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    id: BackpackId,
    old_size: u32,
    size: u32,
) -> Result<NumberedCraft, String> {
    if !valid_size(size) || size < old_size {
        return Err("A backpack upgrade cannot shrink its capacity.".into());
    }
    require_unfrozen_owner(host, id.owner)?;
    let mut record =
        live_bag(host, id, old_size)?.ok_or("Restore this Paper backpack before upgrading it.")?;
    let generation = crate::pm_profile::committed_generation(host, id.owner)?;
    let upgrade = NumberedCraft::capture(host, id, generation);
    if !upgrade.views.is_empty() && host.transaction_depth(tx) != Some(0) {
        return Err("A viewed backpack cannot be upgraded inside another transaction.".into());
    }
    if size != old_size {
        record.size = size;
        let saved = record.to_nbt(host)?;
        GlobalBackpacks.save(host, tx, id, saved)?;
    }
    Ok(upgrade)
}

pub(crate) fn prepare_craft(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    player: PlayerRef,
    slots: &[Option<ItemStack>; 9],
    output: &mut ItemStack,
) -> Result<Option<NumberedCraft>, String> {
    let Some((size, _)) = item_id(output).as_deref().and_then(tier) else {
        return Ok(None);
    };
    let input = slots
        .iter()
        .flatten()
        .find(|item| item_id(item).as_deref().and_then(tier).is_some());
    let source = input
        .map(|stack| upgrade_source(host, stack))
        .transpose()?
        .flatten();
    let (id, craft) = if let Some((id, old_size)) = source {
        (id, upgrade_bound(host, tx, id, old_size, size)?)
    } else {
        let reserved = archived_ids(host, player.uuid())?;
        (
            create_record(host, tx, player.uuid(), size, reserved.as_deref())?,
            NumberedCraft { views: Vec::new() },
        )
    };
    assign_item_id(output, id)?;
    if let Some(source) = input {
        crate::soulbound_rune::carry_backpack_binding(host, source, output)?;
    }
    Ok(Some(craft))
}

pub(crate) fn prepare_automated_craft<'a>(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    mut inputs: impl Iterator<Item = &'a ItemStack>,
    output: &mut ItemStack,
) -> Result<Option<NumberedCraft>, String> {
    let Some((size, _)) = item_id(output).as_deref().and_then(tier) else {
        return Ok(None);
    };
    let Some(source) = inputs.find(|stack| item_id(stack).as_deref().and_then(tier).is_some())
    else {
        return Ok(None);
    };
    let upgrade = if let Some((id, old_size)) = upgrade_source(host, source)? {
        // An Auto-Crafter cannot establish ownership, even when the engine
        // can write the online owner's committed profile.
        if crate::player_sync::strict()
            || crate::pm_profile::committed_generation(host, id.owner)?.is_some()
        {
            return Err("网络模式下请由背包所有者在工作台手动升级。".into());
        }
        let upgrade = upgrade_bound(host, tx, id, old_size, size)?;
        assign_item_id(output, id)?;
        Some(upgrade)
    } else {
        None
    };
    crate::soulbound_rune::carry_backpack_binding(host, source, output)?;
    Ok(upgrade)
}

const SOULBOUND_KEY: &str = "slimefun:soulbound";

fn soulbound_marker(source: &ItemStack) -> Option<Tag> {
    let components = source.components()?;
    let flag = components
        .as_nbt()
        .get(&"minecraft:custom_data".into())
        .and_then(|data| data.get("PublicBukkitValues"))
        .and_then(|data| data.get(SOULBOUND_KEY))
        .filter(|tag| matches!(tag, Tag::Byte(_)))
        .cloned();
    if flag.is_some() {
        return flag;
    }
    let has_lore = components
        .as_nbt()
        .get(&"minecraft:lore".into())
        .is_some_and(|lore| {
            matches!(lore, Tag::List(lines) if lines.iter().any(|line| {
                crate::soulbound_rune::is_soulbound_lore(unwrap_list_item(line))
            }))
        });
    has_lore.then_some(Tag::Byte(1))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Restored {
    Installed,
    AlreadyInstalled,
}

fn bind_paper(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    store: &dyn BackpackStore,
    id: BackpackId,
    expected_size: Option<u32>,
    load: impl FnOnce(&dyn ServerHost, BackpackId, Option<u32>) -> Result<Backpack, String>,
) -> Result<Restored, String> {
    if let Some(data) = store.load(host, id)? {
        let current = Backpack::from_nbt(host, &data)?;
        // SFP1 carries the bag IDs but not the local Paper recovery flag.
        // A committed ID remains installed after inventory edits or upgrades.
        // Newly created bags in the same generation are not part of that import.
        let installed = match crate::pm_profile::committed_generation(host, id.owner)? {
            Some(generation) => {
                crate::pm_profile::with_committed_profile(host, id.owner, generation, |profile| {
                    Ok(profile.backpacks.contains_key(&id.number))
                })?
            }
            None => current.paper,
        };
        return if installed && expected_size.is_none_or(|size| current.size == size) {
            Ok(Restored::AlreadyInstalled)
        } else {
            Err("A different live backpack already has this identity.".into())
        };
    }
    let imported = load(host, id, expected_size)?;
    if !imported.paper || expected_size.is_some_and(|size| imported.size != size) {
        return Err("The archived backpack does not match this item.".into());
    }
    // Manually recovered Paper and SFP1 archives also create new local stacks.
    let data = imported.encode_items(host, ItemStack::to_nbt)?;
    store.save(host, tx, id, data)?;
    Ok(Restored::Installed)
}

fn may_restore(id: BackpackId, holder: u128, permissions: PermissionLevel) -> bool {
    id.owner == holder || permissions.level() >= PermissionLevel::Gamemasters.level()
}

pub(crate) fn restore_held(
    host: &mut dyn ServerHost,
    store: &dyn BackpackStore,
    player: PlayerRef,
    hand: Hand,
    permission: PermissionLevel,
) -> Result<Restored, String> {
    host.transaction(|host, tx| {
        let hand = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        let stack = hand
            .stack(host)
            .ok_or("Hold the Paper backpack to restore it.")?;
        let (id, size) = if RESTORED_BACKPACK.matches(host, &stack) {
            (restored_id(host, &stack)?, None)
        } else if stack.count() == 1 && crate::multi_tool::is_tool(host, &stack) {
            let Binding::Named(id) = binding(&stack)? else {
                return Err("This tool has no existing Paper backpack ID.".into());
            };
            (id, None)
        } else {
            let (id, size) = held_id(host, &stack)?;
            (id, Some(size))
        };
        if !may_restore(id, player.uuid(), permission) {
            return Err(
                "The original owner or a level-2 operator must restore this backpack.".into(),
            );
        }
        require_unfrozen_owner(host, id.owner)?;
        bind_paper(host, tx, store, id, size, load_paper)
    })
}

pub(crate) fn recover_lost(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    authorized: bool,
    language: crate::guide::Language,
    owner: &str,
    number: &str,
) -> Result<(), String> {
    if !authorized {
        return Err(language.command_message("no-permission").into());
    }
    let number = (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| number.parse::<i32>().ok())
        .flatten()
        .ok_or_else(|| language.command_message("commands.backpack.invalid-id"))?
        as u32;
    let owner = parse_owner(owner)
        .or_else(|| host.players().known_player_uuid(owner))
        .ok_or_else(|| language.command_message("commands.backpack.player-never-joined"))?;
    let missing = language.command_message("commands.backpack.backpack-does-not-exist");
    issue_recovered(
        host,
        player,
        BackpackId { owner, number },
        |host, id, size| load_paper_for_recovery(host, id, size, Some(missing)),
    )
}

fn issue_recovered(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    id: BackpackId,
    load: impl FnOnce(&dyn ServerHost, BackpackId, Option<u32>) -> Result<Backpack, String>,
) -> Result<(), String> {
    require_unfrozen_owner(host, id.owner)?;
    let mut head = RESTORED_BACKPACK
        .stack(host, 1)
        .ok_or("Could not create the restored backpack head.")?;
    assign_item_id(&mut head, id)?;
    let resource = ItemResource::of(&head);
    let maximum = max_slot(host, &resource);
    if maximum == 0 {
        return Err("Could not determine the restored backpack stack size.".into());
    }
    host.transaction(|host, tx| {
        if load_bag(host, id)?.is_none() {
            bind_paper(host, tx, &GlobalBackpacks, id, None, load)?;
        }
        let mut first_empty = None;
        for slot in 0..36 {
            let place = ItemPlace::PlayerSlot {
                player: player.uuid(),
                slot,
            };
            match place.stack(host) {
                Some(stack) if stack.count() < maximum && resource.matches(&stack) => {
                    if place.insert(host, tx, &resource, 1) == 1 {
                        return Ok(());
                    }
                }
                None if first_empty.is_none()
                    && host.player_inventory_slot_empty(player, slot as u32) == Some(true) =>
                {
                    first_empty = Some(place);
                }
                _ => {}
            }
        }
        first_empty
            .is_some_and(|place| place.insert(host, tx, &resource, 1) == 1)
            .then_some(())
            .ok_or_else(|| "Make room in your inventory for the restored backpack.".into())
    })
}

fn load_bag(host: &mut dyn ServerHost, id: BackpackId) -> Result<Option<Backpack>, String> {
    GlobalBackpacks.load(host, id)?.map_or(Ok(None), |data| {
        Backpack::from_nbt(host, &data)
            .map(Some)
            .map_err(str::to_owned)
    })
}

fn live_bag(
    host: &mut dyn ServerHost,
    id: BackpackId,
    size: u32,
) -> Result<Option<Backpack>, String> {
    let Some(bag) = load_bag(host, id)? else {
        return Ok(None);
    };
    if bag.size != size {
        return Err("The live backpack size does not match the held backpack tier.".into());
    }
    Ok(Some(bag))
}

fn held_record(host: &mut dyn ServerHost, stack: &ItemStack) -> Option<(BackpackId, Backpack)> {
    if RESTORED_BACKPACK.matches(host, stack) {
        let id = restored_id(host, stack).ok()?;
        return Some((id, load_bag(host, id).ok()??));
    }
    let (id, size) = held_id(host, stack).ok()?;
    Some((id, live_bag(host, id, size).ok()??))
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    special::register(registrar);
    for item in ["minecraft:player_head", "minecraft:shears"] {
        registrar.item_capability(&ITEM_ITEMS, item, |host, at| {
            Some(Box::new(BackpackInventory::held(host, at)?))
        });
    }
}

struct BackpackInventory {
    at: ItemPlace,
    tool: Option<ToolView>,
    id: BackpackId,
    generation: Option<u128>,
    size: u32,
    cooler: bool,
}

impl BackpackInventory {
    // HeldItem resolves ITEM_ITEMS through the numbered PlayerSlot so creative
    // hands cannot supply an extra stack. A saved handler must stop working
    // as soon as that hotbar slot is no longer selected.
    fn holder(host: &dyn Host, at: &ItemPlace) -> Option<u128> {
        match *at {
            ItemPlace::PlayerHand { player, .. } | ItemPlace::PlayerSlot { player, slot: -106 } => {
                Some(player)
            }
            ItemPlace::PlayerSlot {
                player,
                slot: slot @ 0..=8,
            } if host.player(player)?.selected_slot(host)? == slot as usize => Some(player),
            _ => None,
        }
    }

    fn held(host: &mut dyn ServerHost, at: &ItemPlace) -> Option<Self> {
        let player = Self::holder(host, at)?;
        let stack = at.stack(host)?;
        if crate::multi_tool::is_tool(host, &stack) {
            return ToolView::inventory(host, at, player, &stack);
        }
        let (id, bag) = held_record(host, &stack)?;
        Some(Self {
            at: at.clone(),
            tool: None,
            id,
            generation: accessible_generation(host, player, id.owner).ok()?,
            size: bag.size,
            cooler: COOLER.matches(host, &stack),
        })
    }

    fn accepts(&self, host: &dyn Host, stack: &ItemStack) -> bool {
        // Don't insert a numbered tool into a bag (possibly its own).
        // Existing Paper records remain readable so it can be removed.
        if crate::multi_tool::is_tool(host, stack)
            && matches!(binding(stack), Ok(Binding::Named(_)))
        {
            return false;
        }
        allowed_in_view(host, self.cooler, stack)
    }

    fn read(&self, host: &mut dyn ServerHost) -> Option<Backpack> {
        if !self.current_generation(host) {
            return None;
        }
        let held = self.at.stack(host)?;
        if let Some(tool) = self.tool {
            return tool
                .matches(host, &self.at, &held, self.id)
                .then(|| live_bag(host, self.id, self.size).ok().flatten())?;
        }
        let (id, bag) = held_record(host, &held)?;
        (id == self.id && bag.size == self.size && self.cooler == COOLER.matches(host, &held))
            .then_some(bag)
    }

    fn write(&self, host: &mut dyn ServerHost, tx: &Transaction, bag: &Backpack) -> bool {
        if !self.current_generation(host) {
            return false;
        }
        if let Some(tool) = self.tool
            && !self
                .at
                .stack(host)
                .is_some_and(|held| tool.matches(host, &self.at, &held, self.id))
        {
            return false;
        }
        let Ok(data) = bag.to_nbt(host) else {
            return false;
        };
        GlobalBackpacks.save(host, tx, self.id, data).is_ok()
    }

    fn swap(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        mut bag: Backpack,
        slot: u32,
        incoming: Option<ItemStack>,
    ) -> Result<Option<ItemStack>, ()> {
        if slot >= bag.size {
            return Err(());
        }
        // BackpackListener checks only what enters the top inventory on
        // NUMBER_KEY / SWAP_OFFHAND. Old cooler contents may still leave.
        let outgoing = if let Some(stack) = incoming {
            if !self.accepts(host, &stack)
                || stack.count() > max_slot(host, &ItemResource::of(&stack))
            {
                return Err(());
            }
            bag.slots.insert(slot, stack)
        } else {
            bag.slots.remove(&slot)
        };
        self.write(host, tx, &bag).then_some(outgoing).ok_or(())
    }

    fn current_generation(&self, host: &dyn ServerHost) -> bool {
        let Some(player) = Self::holder(host, &self.at) else {
            return false;
        };
        if !accessible_generation(host, player, self.id.owner)
            .is_ok_and(|active| active == self.generation)
        {
            return false;
        }
        let open = VIEWERS.lock().unwrap().get(&player).copied();
        if let Some(tool) = self.tool {
            return open.is_some_and(|view| {
                view.tool == Some(tool) && view.id == self.id && view.generation == self.generation
            });
        }
        !open.is_some_and(|open| {
            open.id == self.id
                && open.generation != self.generation
                && host.menu(player, open.window).is_some()
        })
    }
}

fn max_slot(host: &dyn Host, resource: &ItemResource) -> u32 {
    let key = ComponentId::new("minecraft:max_stack_size").expect("built-in item component");
    match resource.value(host, &key) {
        Some(Tag::Int(max @ 1..=99)) => (max as u32).min(64),
        _ => host.max_stack_size(resource.item()).unwrap_or(0).min(64),
    }
}

impl ResourceHandler<ItemResource> for BackpackInventory {
    fn size(&self, host: &mut dyn ServerHost) -> usize {
        self.read(host).map_or(0, |bag| bag.size as usize)
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        let slot = u32::try_from(index).ok()?;
        Some(ItemResource::of(self.read(host)?.slots.get(&slot)?))
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        let Ok(slot) = u32::try_from(index) else {
            return 0;
        };
        self.read(host)
            .and_then(|bag| bag.slots.get(&slot).map(ItemStack::count))
            .unwrap_or(0)
    }

    fn capacity(&self, host: &mut dyn ServerHost, index: usize, resource: &ItemResource) -> u32 {
        if index >= self.size as usize
            || !self.accepts(host, resource.as_stack())
            || self.read(host).is_none()
        {
            return 0;
        }
        max_slot(host, resource)
    }

    fn insert(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let Ok(slot) = u32::try_from(index) else {
            return 0;
        };
        let Some(mut bag) = self.read(host) else {
            return 0;
        };
        if slot >= bag.size || !self.accepts(host, resource.as_stack()) {
            return 0;
        }
        let resident = bag.slots.get(&slot);
        if resident.is_some_and(|stack| !resource.matches(stack)) {
            return 0;
        }
        let count = resident.map_or(0, ItemStack::count);
        let moved = max_slot(host, resource).saturating_sub(count).min(amount);
        if moved == 0 {
            return 0;
        }
        // As in Horizon's item containers, a top-up grows the resident stack.
        // Only an empty slot takes the incoming stack's identity.
        let stack = bag
            .slots
            .entry(slot)
            .or_insert_with(|| resource.as_stack().clone());
        if stack.set_count(count + moved).is_err() {
            return 0;
        }
        if self.write(host, tx, &bag) { moved } else { 0 }
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let Ok(slot) = u32::try_from(index) else {
            return 0;
        };
        let Some(mut bag) = self.read(host) else {
            return 0;
        };
        let Some(stack) = bag
            .slots
            .get_mut(&slot)
            .filter(|stack| resource.matches(stack))
        else {
            return 0;
        };
        let moved = stack.count().min(amount);
        if moved == 0 {
            return 0;
        }
        if moved == stack.count() {
            bag.slots.remove(&slot);
        } else if stack.set_count(stack.count() - moved).is_err() {
            return 0;
        }
        if self.write(host, tx, &bag) { moved } else { 0 }
    }
}

#[derive(Clone, Copy)]
struct OpenBackpack {
    id: BackpackId,
    tool: Option<ToolView>,
    cooler: bool,
    window: i32,
    generation: Option<u128>,
}

static VIEWERS: Mutex<BTreeMap<u128, OpenBackpack>> = Mutex::new(BTreeMap::new());
const BACKPACK_SOUND: &str = "minecraft:entity.horse.armor";
const MISSING_BACKPACK: &str =
    "Restore this Paper backpack with /sf restore-backpack while holding it in your main hand.";
type MenuTarget = (BackpackId, u32, Option<ToolView>);

#[derive(Default)]
pub(crate) struct BackpackMenus;

impl BackpackMenus {
    pub(crate) fn clear(&self) {
        VIEWERS.lock().unwrap().clear();
        crate::pm_profile::clear_committed_cache();
    }

    pub(crate) fn logout(&self, player: u128) {
        VIEWERS.lock().unwrap().remove(&player);
    }

    // BackpackListener checks getCurrentItem() in both panes for normal
    // clicks. Number/offhand swaps use the incoming stack instead.
    pub(crate) fn refuses_pickup(
        &self,
        host: &dyn Host,
        event: &mod_api::BackedMenuClickPreEvent<'_>,
    ) -> bool {
        let view = VIEWERS.lock().unwrap().get(&event.player).copied();
        view.is_some_and(|view| {
            view.window == event.window && !allowed_in_view(host, view.cooler, event.stack)
        })
    }

    pub(crate) fn clicked(
        &self,
        host: &mut dyn ServerHost,
        event: &mod_api::MenuClickedEvent,
    ) -> bool {
        let view = VIEWERS.lock().unwrap().get(&event.uuid).copied();
        let Some(view) = view.filter(|v| v.window == event.window) else {
            return false;
        };
        if !matches!(event.mode, 2..=4 | 6) {
            return true;
        }
        let Some(menu) = host.menu(event.uuid, event.window) else {
            return true;
        };
        let Some(mod_api::MenuSlotBacking::Place(MenuSlotPlace::HeldItem { hand, slot: 0 })) =
            menu.slot_backing(host, 0)
        else {
            return true;
        };
        let place = ItemPlace::PlayerHand {
            player: event.uuid,
            hand,
        };
        let Some(inventory) = BackpackInventory::held(host, &place) else {
            return true;
        };
        if inventory.id != view.id
            || inventory.generation != view.generation
            || menu.slot_count(host) != Some(inventory.size as usize + 36)
        {
            return true;
        }
        let locked = match hand {
            Hand::Off => 40,
            Hand::Main => {
                let Some(index @ 0..=8) =
                    host.player(event.uuid).and_then(|p| p.selected_slot(host))
                else {
                    return true;
                };
                index as u32
            }
        };
        if matches!(event.mode, 3 | 6) {
            crate::menu_swap::cursor_click(
                host,
                event,
                inventory.size,
                Some(locked),
                |host, slot| {
                    menu.slot_backing(host, slot)
                        == Some(mod_api::MenuSlotBacking::Place(MenuSlotPlace::HeldItem {
                            hand,
                            slot,
                        }))
                },
                |host, stack| inventory.accepts(host, stack),
            );
            return true;
        }
        let refresh = if event.mode == 4 {
            // BackpackListener checks getCurrentItem() for both inventories
            // on DROP / CONTROL_DROP, including legacy items in a cooler.
            if let Ok(slot) = usize::try_from(event.slot)
                && slot < inventory.size as usize
                && menu.slot_backing(host, slot)
                    != Some(mod_api::MenuSlotBacking::Place(MenuSlotPlace::HeldItem {
                        hand,
                        slot,
                    }))
            {
                return true;
            }
            crate::menu_swap::throw(host, event, inventory.size, Some(locked), |host, stack| {
                inventory.accepts(host, stack)
            })
        } else {
            crate::menu_swap::quick_swap(
                host,
                event,
                inventory.size,
                Some(locked),
                |host, tx, swap| {
                    let slot = swap.slot;
                    let at = slot as usize;
                    let expected = MenuSlotPlace::HeldItem { hand, slot: at };
                    if menu.slot_backing(host, at)
                        != Some(mod_api::MenuSlotBacking::Place(expected))
                    {
                        return Err(());
                    }
                    let bag = inventory.read(host).ok_or(())?;
                    let stack = swap.checked_incoming(host, bag.slots.get(&slot))?;
                    inventory.swap(host, tx, bag, slot, stack)
                },
            )
        };
        if refresh
            && host.menu(event.uuid, event.window) == Some(menu)
            && let Some(mut bag) = inventory.read(host)
        {
            let slots = (0..bag.size).map(|slot| bag.slots.remove(&slot)).collect();
            let _ = host.menu_set_items(event.uuid, event.window, slots);
        }
        true
    }

    pub(crate) fn cancel_toss(
        &self,
        host: &mut dyn ServerHost,
        event: &mod_api::ItemTossEvent,
    ) -> bool {
        if !VIEWERS.lock().unwrap().contains_key(&event.player) {
            return false;
        }
        // BackpackListener.onItemDrop protects every storage backpack during
        // a view. Horizon already removed the stack, so only veto once the
        // engine has agreed to give it back.
        event
            .item
            .stack(host)
            .as_ref()
            .is_some_and(storage_backpack)
            && event.item.return_on_cancel(host)
    }

    fn opened(&self, host: &mut dyn ServerHost, player: PlayerRef, view: OpenBackpack) {
        VIEWERS.lock().unwrap().insert(player.uuid(), view);
        Self::open_sound(host, player);
    }

    fn open_sound(host: &mut dyn ServerHost, player: PlayerRef) {
        let entity = player.entity();
        if let (Some(level), Some(pos)) = (entity.level(host), entity.position(host)) {
            let _ = level.play_sound(host, BACKPACK_SOUND, pos, SoundSource::Players, 1.0, 1.0);
        }
    }

    pub(crate) fn closed(&self, host: &mut dyn ServerHost, event: &MenuClosedEvent) {
        {
            let mut viewers = VIEWERS.lock().unwrap();
            if !viewers
                .get(&event.uuid)
                .is_some_and(|open| event.window == open.window)
            {
                return;
            }
            viewers.remove(&event.uuid);
        }
        if let Some(player) = host.player(event.uuid) {
            let _ = player.play_sound(host, BACKPACK_SOUND, SoundSource::Players, 1.0, 1.0);
        }
    }

    fn refresh_cooler(&self, host: &mut dyn ServerHost, id: BackpackId) {
        let viewer = VIEWERS
            .lock()
            .unwrap()
            .iter()
            .find_map(|(&viewer, &open)| (open.id == id).then_some((viewer, open)));
        if let Some((viewer, open)) = viewer
            && host.menu(viewer, open.window).is_some()
            && accessible_generation(host, viewer, id.owner)
                .is_ok_and(|active| active == open.generation)
            && let Ok(Some(mut bag)) = live_bag(host, id, cooler::SIZE)
        {
            let slots = (0..bag.size).map(|slot| bag.slots.remove(&slot)).collect();
            let _ = host.menu_set_items(viewer, open.window, slots);
        }
    }

    pub(crate) fn use_held(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        hand: Hand,
        stack: &ItemStack,
        guide: &crate::guide::Guide,
    ) -> bool {
        let place = ItemPlace::PlayerHand {
            player: player.uuid(),
            hand,
        };
        if special::open_ender(host, player, stack) {
            return true;
        }
        let Some(item) = item_id(stack) else {
            return false;
        };
        if storage_backpack_id(&item) && stack.count() != 1 {
            guide.tell_use_message(host, player, "backpack.no-stack");
            return true;
        }
        let target = if item == RESTORED_BACKPACK.id() {
            restored_id(host, stack)
                .map_err(str::to_owned)
                .and_then(|id| {
                    accessible_generation(host, player.uuid(), id.owner)?;
                    let bag = load_bag(host, id)?.ok_or(MISSING_BACKPACK)?;
                    Ok((id, bag.size))
                })
        } else if let Some((_, required)) = tier(&item) {
            backpack_item(host, stack)
                .map_err(str::to_owned)
                .and_then(|(binding, size)| {
                    if !research::can_use(host, player, required) {
                        return Err(format!(
                            "Unlock this research with /sf research {}.",
                            required.id
                        ));
                    }
                    let owner = match binding {
                        Binding::Named(id) => id.owner,
                        Binding::Blank => player.uuid(),
                    };
                    accessible_generation(host, player.uuid(), owner)?;
                    let id = match binding {
                        Binding::Named(id) => id,
                        Binding::Blank => {
                            let reserved = archived_ids(host, player.uuid())?;
                            initialize_held(host, &place, player.uuid(), reserved.as_deref())?.0
                        }
                    };
                    live_bag(host, id, size)?.ok_or(MISSING_BACKPACK)?;
                    Ok((id, size))
                })
        } else {
            return false;
        };
        self.present(
            host,
            player,
            hand,
            stack,
            guide,
            target.map(|(id, size)| (id, size, None)),
        );
        true
    }

    fn present(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        hand: Hand,
        stack: &ItemStack,
        guide: &crate::guide::Guide,
        target: Result<MenuTarget, String>,
    ) {
        let result = target.and_then(|(id, size, tool)| {
            let place = ItemPlace::PlayerHand {
                player: player.uuid(),
                hand,
            };
            let mut expected = stack.clone();
            if binding(stack) == Ok(Binding::Blank) {
                assign_item_id(&mut expected, id)?;
            }
            let generation = accessible_generation(host, player.uuid(), id.owner)?;
            {
                let mut viewers = VIEWERS.lock().unwrap();
                // The acting player's current menu can be hidden while their
                // inventory is swapped in. CloseFirst will close it below.
                viewers.retain(|uuid, open| {
                    *uuid == player.uuid() || host.menu(*uuid, open.window).is_some()
                });
                if viewers.iter().any(|(&uuid, open)| {
                    open.id == id && open.generation == generation && uuid != player.uuid()
                }) {
                    drop(viewers);
                    guide.tell_use_message(host, player, "backpack.already-open");
                    return Ok(());
                }
            }
            let window = host
                .open_menu(
                    player.uuid(),
                    (size / 9) as u8,
                    Text::literal(format!("Backpack [{size} Slots]")),
                    Vec::new(),
                    MenuReplace::CloseFirst,
                )
                .map_err(|_| "Could not open the backpack menu.")?;
            let Some(window) = window else { return Ok(()) };
            // Closing the previous menu runs listeners before HeldItem captures
            // the hand. Never attach a replacement backpack to the old ID.
            if place.stack(host).as_ref() != Some(&expected)
                || binding(&expected) != Ok(Binding::Named(id))
                || tool.is_some_and(|t| !t.matches(host, &place, &expected, id))
                || accessible_generation(host, player.uuid(), id.owner) != Ok(generation)
            {
                host.close_menu(player.uuid());
                return Err("The held backpack could not be bound to its menu.".into());
            }
            let view = OpenBackpack {
                id,
                tool,
                cooler: tool.map_or_else(|| COOLER.matches(host, &expected), |tool| tool.cooler),
                window,
                generation,
            };
            // HeldItem resolves its inventory synchronously here. During
            // the acting player's turn host.menu cannot see this window yet.
            if tool.is_some() {
                VIEWERS.lock().unwrap().insert(player.uuid(), view);
            }
            let slots = (0..size as usize)
                .map(|slot| MenuSlotPlace::HeldItem { hand, slot })
                .collect();
            let backed = player.back_mod_menu_slots(host, window, slots);
            if let Some(tool) = tool {
                let mut viewers = VIEWERS.lock().unwrap();
                // A close or replacement during binding invalidates this session.
                // Leave the newer window and its provider alone.
                if !viewers
                    .get(&player.uuid())
                    .is_some_and(|v| v.tool == Some(tool))
                {
                    return Ok(());
                }
                if backed.is_err() {
                    viewers.remove(&player.uuid());
                }
            }
            if backed.is_err() {
                host.close_menu(player.uuid());
                return Err("The held backpack could not be bound to its menu.".into());
            }
            self.opened(host, player, view);
            Ok(())
        });
        if let Err(message) = result {
            let _ = player.tell(host, Text::literal(message));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, testing::FakeHost};

    const OWNER_UUID: &str = "341da016-f646-4030-af46-6e652265fa34";
    const OWNER: u128 = 0x341da016f6464030af466e652265fa34;
    const ID: BackpackId = BackpackId {
        owner: OWNER,
        number: 3,
    };
    const RECIPIENT: u128 = 1;

    fn string(text: &str) -> Tag {
        Tag::String(text.into())
    }

    fn material(host: &dyn Host, name: &str, count: u32) -> ItemStack {
        let id = Identifier::parse(name).unwrap();
        ItemStack::new(host.item_key(&id).unwrap(), count).unwrap()
    }

    fn fixture() -> FakeHost {
        let mut host = FakeHost::new();
        let ids = [
            "minecraft:player_head",
            "minecraft:diamond",
            "minecraft:red_shulker_box",
            "minecraft:bundle",
        ]
        .map(|id| Identifier::parse(id).unwrap());
        host.registries.resolve_items(ids).unwrap();
        host
    }

    fn bag(host: &dyn Host, id: &str, lines: Vec<Tag>) -> ItemStack {
        let mut stack = material(host, "minecraft:player_head", 1);
        stack
            .set_components(Compound::from([
                (
                    "minecraft:custom_data".into(),
                    Tag::compound([(
                        "PublicBukkitValues",
                        Tag::compound([(crate::items::ID_KEY, string(id))]),
                    )]),
                ),
                ("minecraft:lore".into(), Tag::List(lines)),
            ]))
            .unwrap();
        stack
    }

    fn tagged_lines() -> Vec<Tag> {
        vec![
            string("Size: 9"),
            Tag::compound([
                ("text", string("")),
                (
                    "extra",
                    Tag::List(vec![Tag::compound([
                        ("text", string(&format!("ID: {OWNER_UUID}#3"))),
                        ("color", string("gray")),
                    ])]),
                ),
            ]),
        ]
    }

    #[test]
    fn borrowed_backpack_transfers_are_rolled_back_while_its_owner_is_frozen() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let borrower = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let diamond = material(&host, "minecraft:diamond", 2);
        let resource = ItemResource::of(&diamond);
        let record = Backpack {
            size: 9,
            slots: BTreeMap::from([(8, diamond.clone())]),
            paper: false,
        };
        let saved = record.to_nbt(&host).unwrap();
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, saved.clone()))
            .unwrap();
        recover_lost(
            &mut host,
            borrower,
            true,
            crate::guide::Language::ENGLISH,
            OWNER_UUID,
            "3",
        )
        .unwrap();
        let bag = BackpackInventory {
            at: ItemPlace::PlayerHand {
                player: RECIPIENT,
                hand: Hand::Main,
            },
            id: ID,
            generation: None,
            size: 9,
            cooler: false,
            tool: None,
        };
        let source = ItemPlace::PlayerSlot {
            player: RECIPIENT,
            slot: 1,
        };
        let destination = ItemPlace::PlayerSlot {
            player: RECIPIENT,
            slot: 2,
        };
        host.players
            .get_mut(RECIPIENT)
            .unwrap()
            .slots
            .insert(1, diamond.clone());

        // The borrower already has a valid backing inventory when the owner freezes.
        assert_eq!(bag.amount(&mut host, 8), 2);
        host.join(OWNER, 6);
        host.frozen_player_handovers.insert(OWNER, 41);
        let refusal = require_unfrozen_owner(&host, OWNER).unwrap_err();
        assert_eq!(
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, Compound::new())),
            Err(refusal.clone())
        );
        assert_eq!(
            recover_lost(
                &mut host,
                borrower,
                true,
                crate::guide::Language::ENGLISH,
                OWNER_UUID,
                "3"
            ),
            Err(refusal.clone())
        );
        assert_eq!(
            restore_held(
                &mut host,
                &GlobalBackpacks,
                borrower,
                Hand::Main,
                PermissionLevel::Gamemasters
            ),
            Err(refusal)
        );

        let withdraw = |host: &mut FakeHost| {
            host.transaction(|host, tx| {
                // Quick-move inserts at the destination first and aborts if extraction fails.
                let moved = destination.insert(host, tx, &resource, 2);
                assert_eq!(moved, 2);
                (bag.extract(host, tx, 8, &resource, moved) == moved)
                    .then_some(())
                    .ok_or(())
            })
        };
        let deposit = |host: &mut FakeHost| {
            host.transaction(|host, tx| {
                let moved = bag.insert(host, tx, 0, &resource, 2);
                (moved == 0 || source.extract(host, tx, &resource, moved) == moved)
                    .then_some(moved)
                    .ok_or(())
            })
        };
        assert_eq!(withdraw(&mut host), Err(()));
        assert_eq!(deposit(&mut host), Ok(0));
        assert_eq!(source.stack(&mut host), Some(diamond.clone()));
        assert_eq!(destination.stack(&mut host), None);
        assert!(GlobalBackpacks.load(&mut host, ID).is_err());

        host.frozen_player_handovers.remove(&OWNER);
        assert_eq!(GlobalBackpacks.load(&mut host, ID).unwrap(), Some(saved));
        assert_eq!(withdraw(&mut host), Ok(()));
        assert_eq!(deposit(&mut host), Ok(2));
        assert_eq!(source.stack(&mut host), None);
        assert_eq!(destination.stack(&mut host), Some(diamond));
        assert_eq!(bag.amount(&mut host, 8), 0);
        assert_eq!(bag.amount(&mut host, 0), 2);
    }

    #[test]
    fn repeated_restore_recognizes_only_bags_in_the_current_transfer() {
        let mut host = fixture();
        let held = bag(&host, "SMALL_BACKPACK", tagged_lines());
        host.join(OWNER, 6).slots.insert(0, held.clone());
        let owner = (&host as &dyn Host).player(OWNER).unwrap();
        let restore = |host: &mut FakeHost| {
            restore_held(
                host,
                &GlobalBackpacks,
                owner,
                Hand::Main,
                PermissionLevel::All,
            )
        };
        let conflict = Err("A different live backpack already has this identity.".into());
        let diamond = material(&host, "minecraft:diamond", 2);
        let local = Backpack {
            size: 9,
            paper: false,
            slots: BTreeMap::from([(8, diamond.clone())]),
        }
        .to_nbt(&host)
        .unwrap();
        let save = |host: &mut FakeHost| {
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, local.clone()))
                .unwrap();
        };
        save(&mut host);
        assert_eq!(restore(&mut host), conflict);

        let key = (OWNER, Identifier::parse("slimefun:profile").unwrap());
        let snapshot = crate::pm_profile::Profile {
            backpacks: BTreeMap::from([(ID.number, vec![std::borrow::Cow::Borrowed(&[][..]); 9])]),
            ..Default::default()
        };
        host.transfer_profiles
            .insert(key.clone(), (301, snapshot.encode(OWNER).unwrap()));
        let before = host.attachments.to_nbt();
        assert_eq!(restore(&mut host), Ok(Restored::AlreadyInstalled));
        assert_eq!(before, host.attachments.to_nbt());
        assert!(load_bag(&mut host, ID).unwrap().unwrap().slots.is_empty());

        // The player edited the incoming bag. Retrying must not reset its live slots.
        save(&mut host);
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        let before = host.attachments.to_nbt();
        assert_eq!(restore(&mut host), Ok(Restored::AlreadyInstalled));
        let wrong_tier = bag(&host, "MEDIUM_BACKPACK", tagged_lines());
        host.players
            .get_mut(OWNER)
            .unwrap()
            .slots
            .insert(0, wrong_tier);
        assert_eq!(restore(&mut host), conflict);
        assert_eq!(before, host.attachments.to_nbt());
        assert_eq!(
            live_bag(&mut host, ID, 9).unwrap().unwrap().slots[&8],
            diamond
        );

        // Another transfer without this number cannot vouch for a locally created bag.
        host.players.get_mut(OWNER).unwrap().slots.insert(0, held);
        host.transfer_profiles.insert(
            key,
            (
                302,
                crate::pm_profile::Profile::default().encode(OWNER).unwrap(),
            ),
        );
        save(&mut host);
        assert_eq!(restore(&mut host), conflict);
        assert_eq!(GlobalBackpacks.load(&mut host, ID).unwrap(), Some(local));
    }

    #[test]
    fn player_only_checkpoint_never_duplicates_a_withdrawn_stack() {
        check_checkpoint_after_move(true);
    }

    #[test]
    fn player_only_checkpoint_never_loses_a_deposited_stack() {
        check_checkpoint_after_move(false);
    }

    #[test]
    fn local_bag_and_player_checkpoint_keep_the_bundle_and_its_child_origins() {
        use crate::pm_profile::{Profile, SECTION};

        for generation in [None, Some(912)] {
            let mut host = fixture();
            let contents = Tag::List(vec![Tag::Compound(
                material(&host, "minecraft:diamond", 3)
                    .to_nbt(&host)
                    .unwrap(),
            )]);
            let mut bundle = material(&host, "minecraft:bundle", 1);
            let patch = Compound::from([("minecraft:bundle_contents".into(), contents)]);
            bundle.set_components(patch.clone()).unwrap();
            let mut tracked = bundle.to_nbt(&host).unwrap();
            tracked.insert("horizon:provenance".into(), Tag::LongArray(vec![712, 713]));
            tracked.insert("horizon:provenance_binding".into(), Tag::Compound(patch));
            let stack = ItemStack::from_saved_nbt(&host, &tracked).unwrap();
            assert_eq!(stack.to_saved_nbt(&host).as_ref(), Some(&tracked));
            let held = bag(&host, "SMALL_BACKPACK", tagged_lines());
            host.join(OWNER, 7).slots.insert(0, held);
            if let Some(generation) = generation {
                host.transfer_profiles.insert(
                    (OWNER, SECTION.clone()),
                    (generation, Profile::default().encode(OWNER).unwrap()),
                );
            }
            let record = Backpack {
                size: 9,
                paper: false,
                slots: BTreeMap::new(),
            }
            .to_nbt(&host)
            .unwrap();
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, record))
                .unwrap();
            let hand = ItemPlace::PlayerHand {
                player: OWNER,
                hand: Hand::Main,
            };
            let inventory = BackpackInventory::held(&mut host, &hand).unwrap();
            host.transaction(|host, tx| {
                assert_eq!(
                    inventory.insert(host, tx, 8, &ItemResource::of(&stack), 1),
                    1
                );
                Ok::<_, ()>(())
            })
            .unwrap();
            let mut restarted = fixture();
            restarted.players = host.players;
            restarted.transfer_profiles = host.transfer_profiles;
            restarted.transfer_profile_entries = host.transfer_profile_entries;
            restarted.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
            let reopened = BackpackInventory::held(&mut restarted, &hand).unwrap();
            let saved = reopened.resource(&mut restarted, 8).unwrap();
            assert_eq!(
                saved.as_stack().to_saved_nbt(&restarted).as_ref(),
                Some(&tracked),
                "storage generation {generation:?}"
            );
        }
    }

    #[test]
    fn topping_up_and_partly_emptying_a_bag_slot_keep_the_resident_origin() {
        let mut host = fixture();
        let held = bag(&host, "SMALL_BACKPACK", tagged_lines());
        host.join(OWNER, 7).slots.insert(0, held);
        let hand = ItemPlace::PlayerHand {
            player: OWNER,
            hand: Hand::Main,
        };
        let tracked = |origin| {
            let mut data = material(&host, "minecraft:diamond", 1)
                .to_nbt(&host)
                .unwrap();
            data.insert("horizon:provenance".into(), Tag::LongArray(vec![origin]));
            ItemResource::of(&ItemStack::from_saved_nbt(&host, &data).unwrap())
        };
        let resident = tracked(716);
        let incoming = tracked(717);
        let record = Backpack {
            size: 9,
            paper: false,
            slots: BTreeMap::from([(8, resident.to_stack(62).unwrap())]),
        }
        .to_nbt(&host)
        .unwrap();
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, record))
            .unwrap();
        let inventory = BackpackInventory::held(&mut host, &hand).unwrap();
        let check = |host: &mut dyn ServerHost, resource: &ItemResource, count| {
            let current = inventory.resource(host, 8).unwrap();
            assert_eq!(inventory.amount(host, 8), count);
            assert_eq!(
                current.as_stack().to_saved_nbt(host),
                resource.as_stack().to_saved_nbt(host)
            );
        };
        host.transaction(|host, tx| {
            assert_eq!(inventory.insert(host, tx, 8, &incoming, 5), 2);
            check(host, &resident, 64);
            assert_eq!(inventory.extract(host, tx, 8, &resident, 1), 1);
            check(host, &resident, 63);
            assert_eq!(inventory.extract(host, tx, 8, &resident, 64), 63);
            assert!(inventory.resource(host, 8).is_none());
            assert_eq!(inventory.insert(host, tx, 8, &incoming, 3), 3);
            check(host, &incoming, 3);
            Ok::<_, ()>(())
        })
        .unwrap();
    }

    #[test]
    fn incoming_bag_does_not_adopt_source_server_item_origins() {
        let mut host = fixture();
        let plain = material(&host, "minecraft:diamond", 1)
            .to_nbt(&host)
            .unwrap();
        let mut remote = plain.clone();
        remote.insert("horizon:provenance".into(), Tag::LongArray(vec![799]));
        let contents: [&[u8]; 9] = [b"item", b"", b"", b"", b"", b"", b"", b"", b""];
        let record = stage_snapshot_bag(&host, 3, contents.into_iter(), |_| {
            ItemStack::from_saved_nbt(&host, &remote)
        })
        .unwrap();
        let loaded = Backpack::from_nbt(&host, &record).unwrap();
        assert_eq!(loaded.slots[&0].to_saved_nbt(&host), Some(plain.clone()));
        let recovered = host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |host, _, _| {
                let stack = ItemStack::from_saved_nbt(host, &remote).unwrap();
                Ok(Backpack {
                    size: 9,
                    paper: true,
                    slots: BTreeMap::from([(0, stack)]),
                })
            })
        });
        assert_eq!(recovered, Ok(Restored::Installed));
        let restored = load_bag(&mut host, ID).unwrap().unwrap();
        assert_eq!(restored.slots[&0].to_saved_nbt(&host), Some(plain));
    }

    fn check_checkpoint_after_move(withdraw: bool) {
        use crate::pm_profile::{Profile, SECTION};

        let mut host = fixture();
        let diamond = material(&host, "minecraft:diamond", 2);
        let resource = ItemResource::of(&diamond);
        let held = bag(&host, "SMALL_BACKPACK", tagged_lines());
        let player = host.join(OWNER, 6);
        player.slots.insert(0, held);
        if !withdraw {
            player.slots.insert(1, diamond.clone());
        }
        let generation = 811;
        let snapshot = Profile::default().encode(OWNER).unwrap();
        host.transfer_profiles
            .insert((OWNER, SECTION.clone()), (generation, snapshot));

        // Last world save from before the upgrade. On restart this record
        // will still contain the pre-transfer count, even for an empty bag.
        let old_bag = Backpack {
            size: 9,
            paper: false,
            slots: if withdraw {
                BTreeMap::from([(8, diamond.clone())])
            } else {
                BTreeMap::new()
            },
        };
        let old_key = format!("{OWNER:032x}/{generation:032x}#3");
        let old_record = Tag::Compound(old_bag.to_nbt(&host).unwrap());
        RECORDS
            .set(
                &mut host.attachments,
                Holder::Server,
                Compound::from([(old_key.as_str().into(), old_record)]),
            )
            .unwrap();
        let world = host.attachments.to_nbt();
        let hand = ItemPlace::PlayerHand {
            player: OWNER,
            hand: Hand::Main,
        };
        let slot = ItemPlace::PlayerSlot {
            player: OWNER,
            slot: 1,
        };
        let bag = BackpackInventory::held(&mut host, &hand).unwrap();
        let move_items = |host: &mut FakeHost, commit: bool| {
            host.transaction(|host, tx| {
                if withdraw {
                    assert_eq!(slot.insert(host, tx, &resource, 2), 2);
                    assert_eq!(bag.extract(host, tx, 8, &resource, 2), 2);
                } else {
                    assert_eq!(bag.insert(host, tx, 8, &resource, 2), 2);
                    assert_eq!(slot.extract(host, tx, &resource, 2), 2);
                }
                commit.then_some(()).ok_or(())
            })
        };
        assert!(move_items(&mut host, false).is_err());
        assert_eq!(bag.amount(&mut host, 8), if withdraw { 2 } else { 0 });
        assert_eq!(slot.stack(&mut host), (!withdraw).then(|| diamond.clone()));
        move_items(&mut host, true).unwrap();

        // Player data was saved on disconnect. No world autosave followed.
        let mut restarted = fixture();
        restarted.players = host.players;
        restarted.transfer_profiles = host.transfer_profiles;
        restarted.transfer_profile_entries = host.transfer_profile_entries;
        restarted.attachments = mod_api::Attachments::from_nbt(world);
        let bag = BackpackInventory::held(&mut restarted, &hand).unwrap();
        assert_eq!(
            slot.stack(&mut restarted),
            withdraw.then(|| diamond.clone())
        );
        assert_eq!(bag.amount(&mut restarted, 8), if withdraw { 0 } else { 2 });
        let live = live_bag_records(&restarted, OWNER, Some(generation), 1).unwrap();
        let saved = Backpack::from_nbt(&restarted, &live[&3]).unwrap();
        assert_eq!(saved.slots.get(&8), (!withdraw).then_some(&diamond));
        assert_eq!(next_number(&mut restarted, OWNER, None), Ok(4));
    }

    #[test]
    fn offline_recovery_can_read_a_player_checkpoint_but_cannot_edit_or_bypass_it() {
        use crate::pm_profile::{Profile, SECTION};

        let mut host = fixture();
        let key = (OWNER, SECTION.clone(), 812);
        let empty = Profile::default().encode(OWNER).unwrap();
        host.transfer_profiles
            .insert((OWNER, SECTION.clone()), (812, empty));
        let record = Backpack {
            size: 18,
            paper: false,
            slots: BTreeMap::new(),
        }
        .to_nbt(&host)
        .unwrap();
        host.transfer_profile_entries.insert(
            key.clone(),
            Compound::from([("3".into(), Tag::Compound(record.clone()))]),
        );
        host.join(RECIPIENT, 7);
        let operator = (&host as &dyn Host).player(RECIPIENT).unwrap();
        recover_lost(
            &mut host,
            operator,
            true,
            crate::guide::Language::ENGLISH,
            OWNER_UUID,
            "3",
        )
        .unwrap();
        let held = host.players.get(RECIPIENT).unwrap().slots[&0].clone();
        assert_eq!(restored_id(&host, &held), Ok(ID));
        assert!(
            host.transaction(|host, tx| upgrade_bound(host, tx, ID, 18, 27))
                .is_err()
        );
        assert_eq!(GlobalBackpacks.load(&mut host, ID), Ok(Some(record)));
        assert!(host.attachments.to_nbt().is_empty());

        // A corrupt player entry is an error, not permission to return to the
        // same generation's world record or the empty original SFP1.
        host.transfer_profile_entries
            .get_mut(&key)
            .unwrap()
            .insert("3".into(), Tag::Int(1));
        assert!(GlobalBackpacks.load(&mut host, ID).is_err());
        assert!(live_bag_records(&host, OWNER, Some(812), 10).is_err());
    }

    #[test]
    fn standalone_allocation_keeps_paper_semantics_until_an_archive_is_present() {
        use crate::pm_profile::MAX_BACKPACKS;

        let mut host = fixture();
        let empty = Backpack {
            size: 9,
            slots: BTreeMap::new(),
            paper: false,
        }
        .to_nbt(&host)
        .unwrap();
        let records = (0..MAX_BACKPACKS as u32)
            .map(|number| {
                let key = BackpackId {
                    owner: OWNER,
                    number,
                }
                .storage_key();
                (key.as_str().into(), Tag::Compound(empty.clone()))
            })
            .collect();
        RECORDS
            .set(&mut host.attachments, Holder::Server, records)
            .unwrap();
        assert_eq!(
            next_number(&mut host, OWNER, None),
            Ok(MAX_BACKPACKS as u32)
        );
        assert!(next_number(&mut host, OWNER, Some(&[])).is_err());
        assert_eq!(next_number(&mut host, RECIPIENT, Some(&[])), Ok(0));
    }

    #[test]
    fn offline_bag_limit_counts_only_distinct_ids_and_preserves_existing_bags() {
        use crate::pm_profile::{MAX_BACKPACKS, Profile};
        use mod_api::{ConfigEntry, ConfigFiles, ConfigStat, TransferProfileReadError};

        struct Archive {
            sfp1: Vec<u8>,
            paper: Option<Vec<u8>>,
        }
        impl Host for Archive {
            fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
                None
            }
        }
        impl ServerHost for Archive {}
        mod_api::impl_host_areas!(Archive);
        mod_api::impl_server_host_areas!(Archive, except(config, players));
        impl mod_api::prelude::PlayersServerHost for Archive {
            fn player_transfer_profile_generation(
                &self,
                _: u128,
                _: &Identifier,
            ) -> Result<Option<u128>, TransferProfileReadError> {
                Ok(None)
            }
            fn player_saved_true_flags(
                &self,
                _: u128,
                _: &[Identifier],
            ) -> Result<Option<Vec<Identifier>>, mod_api::PlayerFlagReadError> {
                Ok(None)
            }
        }
        impl mod_api::prelude::ConfigServerHost for Archive {
            fn world_data_files(&self) -> &dyn ConfigFiles {
                self
            }
        }
        impl ConfigFiles for Archive {
            fn read(&self, path: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
                if path.as_str() == format!("storage-import/backpacks/{OWNER:032x}.toml") {
                    self.paper.clone().ok_or(ConfigFileError::NotFound)
                } else {
                    assert_eq!(path.as_str(), format!("pm-sync-import/{OWNER:032x}.sfp1"));
                    Ok(self.sfp1.clone())
                }
            }
            fn write(&self, _: &ConfigPath, _: &[u8]) -> Result<(), ConfigFileError> {
                unreachable!()
            }
            fn delete(&self, _: &ConfigPath) -> Result<(), ConfigFileError> {
                unreachable!()
            }
            fn list(
                &self,
                _: &ConfigPath,
                _: Option<&str>,
                _: u32,
            ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
                unreachable!()
            }
            fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
                unreachable!()
            }
        }

        let mut profile = Profile {
            backpacks: (0..MAX_BACKPACKS as u32 - 1)
                .map(|i| (2 * i, vec![Default::default(); 9]))
                .collect(),
            ..Default::default()
        };
        let last = *profile.backpacks.last_key_value().unwrap().0;
        let mut paper = format!("format = 1\nplayer = \"{OWNER:032x}\"\npaper_profile = \"old\"\n");
        for id in profile.backpacks.keys() {
            paper.push_str(&format!("[[backpacks]]\nid = {id}\nsize = 9\n"));
        }
        let sfp1 = profile.encode(OWNER).unwrap();
        profile
            .backpacks
            .insert(last + 10, vec![Default::default(); 9]);
        let full = profile.encode(OWNER).unwrap();
        for source in [
            Archive { sfp1, paper: None },
            // A normalized archive replaces the older, already full SFP1.
            Archive {
                sfp1: full.clone(),
                paper: Some(paper.into_bytes()),
            },
        ] {
            let mut host = fixture();
            let blank = SMALL_BACKPACK.stack(&host, 1).unwrap();
            let hand = ItemPlace::PlayerHand {
                player: OWNER,
                hand: Hand::Main,
            };
            host.join(OWNER, 6).slots.insert(0, blank.clone());
            let first = BackpackId {
                owner: OWNER,
                number: 0,
            };
            let existing = Backpack {
                size: 9,
                paper: true,
                slots: BTreeMap::from([(8, material(&host, "minecraft:diamond", 7))]),
            };
            let checkpoint = existing.to_nbt(&host).unwrap();
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, first, checkpoint))
                .unwrap();
            let reserved = archived_ids(&source, OWNER).unwrap();
            let (new, _) = initialize_held(&mut host, &hand, OWNER, reserved.as_deref()).unwrap();
            assert_eq!(new.number, last + 1);
            host.players
                .get_mut(OWNER)
                .unwrap()
                .slots
                .insert(0, blank.clone());
            let before = host.attachments.to_nbt();
            assert!(initialize_held(&mut host, &hand, OWNER, reserved.as_deref()).is_err());
            assert_eq!(hand.stack(&mut host), Some(blank));
            assert_eq!(host.attachments.to_nbt(), before);
            assert_eq!(load_bag(&mut host, first).unwrap(), Some(existing));
            assert_eq!(live_bag(&mut host, new, 9).unwrap().unwrap().size, 9);
        }
        let mut host = fixture();
        let source = Archive {
            sfp1: full,
            paper: None,
        };
        let reserved = archived_ids(&source, OWNER).unwrap();
        assert!(next_number(&mut host, OWNER, reserved.as_deref()).is_err());
    }

    #[test]
    fn transferred_bag_limit_counts_distinct_ids_and_keeps_a_full_profile_exportable() {
        use crate::pm_profile::{MAX_BACKPACKS, Profile, SECTION, capture_prepared};

        let mut host = fixture();
        let owner = OWNER + 801;
        let key = (owner, SECTION.clone());
        let hand = ItemPlace::PlayerHand {
            player: owner,
            hand: Hand::Main,
        };
        let blank = SMALL_BACKPACK.stack(&host, 1).unwrap();
        host.join(owner, 6).slots.insert(0, blank.clone());
        let incoming = Profile {
            backpacks: (0..MAX_BACKPACKS as u32 - 1)
                .map(|i| (2 * i, vec![std::borrow::Cow::Borrowed(&[][..]); 9]))
                .collect(),
            ..Default::default()
        };
        let last = *incoming.backpacks.last_key_value().unwrap().0;
        host.transfer_profiles
            .insert(key.clone(), (801, incoming.encode(owner).unwrap()));
        // Upgrading an existing bag shadows a snapshot entry without adding an ID.
        let first = BackpackId { owner, number: 0 };
        host.transaction(|host, tx| upgrade_bound(host, tx, first, 9, 18))
            .unwrap();
        let reserved = archived_ids(&host, owner).unwrap();
        let (new, _) = initialize_held(&mut host, &hand, owner, reserved.as_deref()).unwrap();
        assert_eq!(new.number, last + 1);

        host.players
            .get_mut(owner)
            .unwrap()
            .slots
            .insert(0, blank.clone());
        let before = host.attachments.to_nbt();
        assert!(initialize_held(&mut host, &hand, owner, reserved.as_deref()).is_err());
        assert_eq!(hand.stack(&mut host), Some(blank.clone()));
        assert_eq!(host.attachments.to_nbt(), before);
        host.transaction(|host, tx| upgrade_bound(host, tx, first, 18, 27))
            .unwrap();
        let exported = capture_prepared(&host, owner, &SECTION, 1).unwrap();
        let saved = Profile::decode(owner, &exported).unwrap();
        assert_eq!(saved.backpacks.len(), MAX_BACKPACKS);
        assert_eq!(saved.backpacks[&0].len(), 27);
        assert_eq!(saved.backpacks[&new.number].len(), 9);

        // A completely lazy full profile also refuses one more bag. A later
        // generation with room may reuse the previous generation's number.
        host.transfer_profiles.insert(key.clone(), (802, exported));
        let player = (&host as &dyn Host).player(owner).unwrap();
        let mut output = blank.clone();
        let slots = Default::default();
        assert!(
            host.transaction(|host, tx| prepare_craft(host, tx, player, &slots, &mut output))
                .is_err()
        );
        assert_eq!(output, blank);
        host.transfer_profiles
            .insert(key, (803, incoming.encode(owner).unwrap()));
        let (reused, _) = initialize_held(&mut host, &hand, owner, reserved.as_deref()).unwrap();
        assert_eq!(reused, new);
        assert_eq!(load_bag(&mut host, first).unwrap().unwrap().size, 9);
    }

    #[test]
    fn missing_committed_bags_never_revive_a_standalone_inventory() {
        use crate::pm_profile::{Profile, SECTION, capture_prepared, stage_received_profile};
        let mut host = fixture();
        // Neither offline guide import nor an admin research reset takes
        // ownership of the backpack store.
        host.join(OWNER, 7).persistent_data = Compound::from([(
            "PlayerPersisted".into(),
            Tag::compound([
                ("slimefun:sync_guide_issued", Tag::Byte(1)),
                ("slimefun:skip_legacy_research_import", Tag::Byte(1)),
            ]),
        )]);
        let old = Backpack {
            size: 9,
            slots: BTreeMap::from([(8, material(&host, "minecraft:diamond", 2))]),
            paper: true,
        };
        let saved = old.to_nbt(&host).unwrap();
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, saved))
            .unwrap();
        assert_eq!(load_bag(&mut host, ID).unwrap(), Some(old));

        // A completed transfer has an empty bag with the same number.
        let incoming = Profile {
            backpacks: BTreeMap::from([(ID.number, vec![Default::default(); 9])]),
            ..Default::default()
        }
        .encode(OWNER)
        .unwrap();
        let entries =
            stage_received_profile(&host, OWNER, &SECTION, 1, &Compound::new(), &incoming).unwrap();
        host.players.get_mut(OWNER).unwrap().persistent_data =
            Compound::from([("PlayerPersisted".into(), Tag::Compound(entries))]);
        let key = (OWNER, SECTION.clone());
        host.transfer_profiles.insert(key.clone(), (54, incoming));
        assert!(load_bag(&mut host, ID).unwrap().unwrap().slots.is_empty());
        let fresh = capture_prepared(&host, OWNER, &SECTION, 1).unwrap();

        // An incomplete restore has kept PlayerPersisted but lost the section.
        let committed = host.transfer_profiles.remove(&key).unwrap();
        let before = host.attachments.to_nbt();
        let load = load_bag(&mut host, ID);
        assert!(
            load.is_err(),
            "old contents returned after transfer: {load:?}"
        );
        assert!(next_number(&mut host, OWNER, None).is_err());
        assert!(
            capture_prepared(&host, OWNER, &SECTION, 1)
                .unwrap_err()
                .contains("已接管")
        );
        assert!(
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, Compound::new()))
                .is_err()
        );
        assert_eq!(host.attachments.to_nbt(), before);
        let mut offline = fixture();
        offline.attachments = mod_api::Attachments::from_nbt(before);
        offline.join(RECIPIENT, 8);
        assert_eq!(accessible_generation(&offline, RECIPIENT, OWNER), Ok(None));
        offline.offline_persistent_data.insert(
            OWNER,
            host.players.get(OWNER).unwrap().persistent_data.clone(),
        );
        assert!(accessible_generation(&offline, RECIPIENT, OWNER).is_err());
        assert!(load_bag(&mut offline, ID).is_err());
        host.transfer_profiles.insert(key, committed);
        assert!(load_bag(&mut host, ID).unwrap().unwrap().slots.is_empty());
        assert_eq!(capture_prepared(&host, OWNER, &SECTION, 1).unwrap(), fresh);
    }

    #[test]
    fn committed_generations_keep_bags_and_allocations_separate_from_old_records() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let borrower = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let diamond = material(&host, "minecraft:diamond", 2);
        let record = Backpack {
            size: 9,
            slots: BTreeMap::from([(8, diamond.clone())]),
            paper: false,
        }
        .to_nbt(&host)
        .unwrap();
        let unrelated = BackpackId {
            owner: OWNER + 1,
            number: ID.number,
        };
        host.transaction(|host, tx| {
            GlobalBackpacks.save(host, tx, ID, record.clone())?;
            GlobalBackpacks.save(host, tx, BackpackId { number: 70, ..ID }, record.clone())?;
            GlobalBackpacks.save(host, tx, unrelated, record.clone())
        })
        .unwrap();
        recover_lost(
            &mut host,
            borrower,
            true,
            crate::guide::Language::ENGLISH,
            OWNER_UUID,
            "3",
        )
        .unwrap();

        let held = ItemPlace::PlayerHand {
            player: RECIPIENT,
            hand: Hand::Main,
        };
        let old_handle = BackpackInventory {
            at: held.clone(),
            id: ID,
            generation: None,
            size: 9,
            cooler: false,
            tool: None,
        };
        assert_eq!(old_handle.amount(&mut host, 8), 2);
        let section = Identifier::parse("slimefun:profile").unwrap();
        let snapshot = |numbers: &[u32]| {
            crate::pm_profile::Profile {
                backpacks: numbers
                    .iter()
                    .map(|&number| (number, vec![std::borrow::Cow::Borrowed(&[][..]); 9]))
                    .collect(),
                ..Default::default()
            }
            .encode(OWNER)
            .unwrap()
        };

        // A committed generation is authoritative, even when its owner is offline.
        // A local borrower cannot acquire a fresh handle for that generation.
        host.transfer_profiles
            .insert((OWNER, section.clone()), (41, snapshot(&[ID.number, 14])));
        assert_eq!(old_handle.size(&mut host), 0);
        assert!(load_bag(&mut host, ID).unwrap().unwrap().slots.is_empty());
        assert_eq!(next_number(&mut host, OWNER, Some(&[14])).unwrap(), 15);
        let missing = BackpackId { number: 70, ..ID };
        assert!(load_bag(&mut host, missing).unwrap().is_none());
        assert!(
            load_paper(&host, missing, None)
                .unwrap_err()
                .contains("当前的同步档案")
        );

        let denied = BackpackInventory {
            at: held.clone(),
            id: ID,
            generation: Some(41),
            size: 9,
            cooler: false,
            tool: None,
        };
        assert_eq!(denied.amount(&mut host, 8), 0);
        assert_eq!(
            host.transaction(|host, tx| Ok::<_, ()>(denied.insert(
                host,
                tx,
                8,
                &ItemResource::of(&diamond),
                2
            ))),
            Ok(0)
        );
        let head = held.stack(&mut host).unwrap();
        host.join(OWNER, 8);
        host.players.get_mut(OWNER).unwrap().slots.insert(0, head);
        let active = BackpackInventory {
            at: ItemPlace::PlayerHand {
                player: OWNER,
                hand: Hand::Main,
            },
            id: ID,
            generation: Some(41),
            size: 9,
            cooler: false,
            tool: None,
        };
        assert_eq!(
            host.transaction(|host, tx| Ok::<_, ()>(active.insert(
                host,
                tx,
                8,
                &ItemResource::of(&diamond),
                2
            ))),
            Ok(2)
        );
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        assert_eq!(active.amount(&mut host, 8), 2);

        host.transfer_profiles
            .insert((OWNER, section), (42, snapshot(&[ID.number])));
        assert_eq!(active.size(&mut host), 0);
        assert!(load_bag(&mut host, ID).unwrap().unwrap().slots.is_empty());
        assert_eq!(
            next_number(&mut host, OWNER, Some(&[ID.number])).unwrap(),
            4
        );
        assert_eq!(
            GlobalBackpacks.load(&mut host, unrelated).unwrap(),
            Some(record.clone())
        );
        host.transfer_profile_refusals
            .insert(OWNER, mod_api::TransferProfileReadError::Away);
        assert!(GlobalBackpacks.load(&mut host, ID).is_err());
        assert!(
            host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, record))
                .is_err()
        );
    }

    #[test]
    fn lost_backpack_command_issues_the_same_live_id_and_tracks_its_size() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let operator = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let diamond = material(&host, "minecraft:diamond", 2);
        let record = Backpack {
            size: 9,
            slots: BTreeMap::from([(8, diamond.clone())]),
            paper: false,
        };
        let saved = record.to_nbt(&host).unwrap();
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, saved))
            .unwrap();

        assert!(
            recover_lost(
                &mut host,
                operator,
                false,
                crate::guide::Language::ENGLISH,
                OWNER_UUID,
                "3"
            )
            .is_err()
        );
        let language = crate::guide::Language::CHINESE;
        assert_eq!(
            recover_lost(&mut host, operator, true, language, OWNER_UUID, "-3"),
            Err(language
                .command_message("commands.backpack.invalid-id")
                .to_owned())
        );
        assert!(host.players.get(RECIPIENT).unwrap().slots.is_empty());

        recover_lost(
            &mut host,
            operator,
            true,
            crate::guide::Language::ENGLISH,
            OWNER_UUID,
            "03",
        )
        .unwrap();
        let head = host.players.get(RECIPIENT).unwrap().slots[&0].clone();
        assert_eq!(item_id(&head).as_deref(), Some("RESTORED_BACKPACK"));
        assert_eq!(restored_id(&host, &head), Ok(ID));
        assert!(held_id(&host, &head).is_err());
        assert_eq!(held_record(&mut host, &head), Some((ID, record)));

        let slots = &mut host.players.get_mut(RECIPIENT).unwrap().slots;
        slots.remove(&0);
        slots.insert(12, head.clone());
        recover_lost(
            &mut host,
            operator,
            true,
            crate::guide::Language::ENGLISH,
            OWNER_UUID,
            "3",
        )
        .unwrap();
        let slots = &host.players.get(RECIPIENT).unwrap().slots;
        assert!(!slots.contains_key(&0));
        assert_eq!(slots[&12].count(), 2);
        let stacked = slots[&12].clone();
        assert!(held_record(&mut host, &stacked).is_none());

        host.transaction(|host, tx| upgrade_bound(host, tx, ID, 9, 18))
            .unwrap();
        let paper_token = bag(&host, "RESTORED_BACKPACK", vec![string(&ID.lore())]);
        for token in [head, paper_token] {
            let (id, bag) = held_record(&mut host, &token).unwrap();
            assert_eq!(id, ID);
            assert_eq!(bag.size, 18);
            assert_eq!(bag.slots[&8], diamond);
        }
        let blank = RESTORED_BACKPACK.stack(&host, 1).unwrap();
        assert!(held_record(&mut host, &blank).is_none());
    }

    #[test]
    fn lost_paper_recovery_rolls_back_a_full_inventory_and_never_refills() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let operator = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let diamond = material(&host, "minecraft:diamond", 2);
        let archive = |_: &dyn ServerHost, id, size| {
            assert_eq!(id, ID);
            assert_eq!(size, None);
            Ok(Backpack {
                size: 27,
                slots: BTreeMap::from([(26, diamond.clone())]),
                paper: true,
            })
        };
        assert!(
            issue_recovered(&mut host, operator, ID, |_, _, _| Err(
                "The owner has no such backpack record.".into()
            ))
            .is_err()
        );
        assert!(host.players.get(RECIPIENT).unwrap().slots.is_empty());

        let slots = &mut host.players.get_mut(RECIPIENT).unwrap().slots;
        slots.extend((0..36).map(|slot| (slot, diamond.clone())));
        let mut full = RESTORED_BACKPACK.stack(&host, 64).unwrap();
        assign_item_id(&mut full, ID).unwrap();
        host.players
            .get_mut(RECIPIENT)
            .unwrap()
            .slots
            .insert(12, full);
        assert!(issue_recovered(&mut host, operator, ID, archive).is_err());
        assert!(load_bag(&mut host, ID).unwrap().is_none());
        assert_eq!(host.players.get(RECIPIENT).unwrap().slots.len(), 36);
        assert!(host.players.get(RECIPIENT).unwrap().given.is_empty());

        host.players.get_mut(RECIPIENT).unwrap().slots.remove(&0);
        issue_recovered(&mut host, operator, ID, archive).unwrap();
        let inventory = BackpackInventory {
            at: ItemPlace::PlayerHand {
                player: RECIPIENT,
                hand: Hand::Main,
            },
            id: ID,
            generation: None,
            size: 27,
            cooler: false,
            tool: None,
        };
        assert_eq!(inventory.size(&mut host), 27);
        host.transaction(|host, tx| {
            assert_eq!(
                inventory.extract(host, tx, 26, &ItemResource::of(&diamond), 2),
                2
            );
            Ok::<_, ()>(())
        })
        .unwrap();
        host.players.get_mut(RECIPIENT).unwrap().slots.remove(&0);
        issue_recovered(&mut host, operator, ID, |_, _, _| {
            panic!("keep the live record")
        })
        .unwrap();
        assert_eq!(inventory.size(&mut host), 27);
        assert_eq!(inventory.amount(&mut host, 26), 0);
    }

    #[test]
    fn first_open_binds_the_held_item_after_every_reserved_paper_id() {
        let mut host = fixture();
        let blank = SMALL_BACKPACK.stack(&host, 1).unwrap();
        assert_eq!(binding(&blank), Ok(Binding::Blank));
        let place = ItemPlace::PlayerHand {
            player: OWNER,
            hand: Hand::Main,
        };
        host.join(OWNER, 6).slots.insert(0, blank);
        let (first, size) = initialize_held(&mut host, &place, OWNER, Some(&[11])).unwrap();
        assert_eq!(size, 9);
        assert_eq!(
            first,
            BackpackId {
                owner: OWNER,
                number: 12
            }
        );
        let bound = place.stack(&mut host).unwrap();
        assert_eq!(held_id(&host, &bound), Ok((first, 9)));
        assert!(
            live_bag(&mut host, first, size)
                .unwrap()
                .unwrap()
                .slots
                .is_empty()
        );
        assert!(initialize_held(&mut host, &place, OWNER, Some(&[11])).is_err());
        assert_eq!(next_number(&mut host, OWNER, Some(&[11])), Ok(13));
        assert!(next_number(&mut host, OWNER, Some(&[i32::MAX as u32])).is_err());

        // Dropping or handing over the physical item leaves the original ID valid.
        host.players.get_mut(OWNER).unwrap().slots.remove(&0);
        host.join(RECIPIENT, 7).slots.insert(-106, bound);
        let off_hand = ItemPlace::PlayerHand {
            player: RECIPIENT,
            hand: Hand::Off,
        };
        let transferred = off_hand.stack(&mut host).unwrap();
        assert_eq!(held_id(&host, &transferred), Ok((first, 9)));
        assert!(GlobalBackpacks.load(&mut host, first).unwrap().is_some());
    }

    #[test]
    fn magic_workbench_keeps_the_paper_special_backpack_shapes_and_research() {
        let recipe = |id| {
            crate::recipes::magic_crafting()
                .find(|recipe| recipe.output.kind.id() == id)
                .unwrap()
        };
        let ender = recipe("ENDER_BACKPACK");
        assert_eq!(ender.research.id, "ender_backpack");
        assert_eq!(ender.research.cost, 4);
        assert_eq!(ender.output.count, 1);
        assert_eq!(
            ender.inputs.map(|kind| kind.map(Kind::id)),
            [
                Some("ENDER_LUMP_2"),
                Some("minecraft:leather"),
                Some("ENDER_LUMP_2"),
                Some("minecraft:leather"),
                Some("minecraft:chest"),
                Some("minecraft:leather"),
                Some("ENDER_LUMP_2"),
                Some("minecraft:leather"),
                Some("ENDER_LUMP_2"),
            ]
        );
        let bound = recipe("BOUND_BACKPACK");
        assert_eq!(bound.research.id, "bound_backpack");
        assert_eq!(bound.research.cost, 22);
        assert_eq!(bound.output.count, 1);
        assert_eq!(
            bound.inputs.map(|kind| kind.map(Kind::id)),
            [
                Some("ENDER_LUMP_2"),
                None,
                Some("ENDER_LUMP_2"),
                Some("ESSENCE_OF_AFTERLIFE"),
                Some("WOVEN_BACKPACK"),
                Some("ESSENCE_OF_AFTERLIFE"),
                Some("ENDER_LUMP_2"),
                None,
                Some("ENDER_LUMP_2"),
            ]
        );
        assert_eq!(recipe("NECROTIC_SKULL").research.id, "essence_of_afterlife");
        assert!(crate::recipes::crafting().all(|recipe| {
            !matches!(recipe.output.kind.id(), "BOUND_BACKPACK" | "ENDER_BACKPACK")
        }));
    }

    #[test]
    fn binding_a_woven_pack_keeps_id_and_contents_without_adding_a_second_rune() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let player = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let diamond = material(&host, "minecraft:diamond", 2);
        let mut lore = tagged_lines();
        lore.push(string("§7Soulbound"));
        let mut inputs = [const { None }; 9];
        inputs[4] = Some(bag(&host, "WOVEN_BACKPACK", lore));
        let mut output = special::BOUND_BACKPACK.stack(&host, 1).unwrap();
        assert!(
            host.transaction(|host, tx| prepare_craft(host, tx, player, &inputs, &mut output))
                .is_err()
        );
        host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(36), |_, _, _| {
                Ok(Backpack {
                    size: 36,
                    paper: true,
                    slots: BTreeMap::from([(35, diamond.clone())]),
                })
            })
        })
        .unwrap();
        let previous = host.attachments.to_nbt();
        host.transaction(|host, tx| prepare_craft(host, tx, player, &inputs, &mut output))
            .unwrap();
        assert_eq!(held_id(&host, &output), Ok((ID, 36)));
        assert_eq!(soulbound_marker(&output), None);
        assert!(keep_on_death(&host, &output));
        assert_eq!(
            live_bag(&mut host, ID, 36).unwrap().unwrap().slots[&35],
            diamond
        );
        assert_eq!(host.attachments.to_nbt(), previous);

        let mut ender = special::ENDER_BACKPACK.stack(&host, 1).unwrap();
        let portable = ender.clone();
        host.transaction(|host, tx| prepare_craft(host, tx, player, &inputs, &mut ender))
            .unwrap();
        assert_eq!(ender, portable);
        assert_eq!(host.attachments.to_nbt(), previous);
    }

    #[test]
    fn upgrading_closes_only_original_views_after_the_inventory_commit() {
        use mod_api::{
            __private::game::menu_ref, BackendMutRef, BackendRef, MenuRef, TransactionSeal,
            prelude::ModStateServerHost,
        };
        // VIEWERS belongs to one server. Other tests run independent hosts
        // with the same Paper UUIDs and no native menu implementation.
        const CHILD: &str = "SLIMEFUN_BACKPACK_VIEW_TEST";
        if std::env::var_os(CHILD).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "backpacks::tests::upgrading_closes_only_original_views_after_the_inventory_commit",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && log.contains("1 passed"),
                "{log}{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        struct Menus {
            game: FakeHost,
            open: BTreeMap<u128, MenuRef>,
            closed: Vec<u128>,
        }
        impl Host for Menus {
            fn backend(&self) -> Option<BackendRef<'_>> {
                self.game.backend()
            }
        }
        impl ServerHost for Menus {
            fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
                self.game.backend_mut()
            }
        }
        mod_api::impl_host_areas!(Menus, except(mod_state));
        impl mod_api::prelude::ModStateHost for Menus {
            fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
                &mut self.game.attachments
            }
        }
        mod_api::impl_server_host_areas!(Menus, except(menus, mod_state, players));
        impl mod_api::prelude::PlayersServerHost for Menus {
            fn player_transfer_profile_generation(
                &self,
                _: u128,
                _: &Identifier,
            ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
                Ok(None)
            }
            fn player_saved_true_flags(
                &self,
                owner: u128,
                keys: &[Identifier],
            ) -> Result<Option<Vec<Identifier>>, mod_api::PlayerFlagReadError> {
                self.game.player_saved_true_flags(owner, keys)
            }
            fn player_frozen_handover(&self, _: u128) -> Option<u128> {
                None
            }
        }
        impl ModStateServerHost for Menus {
            fn transaction_open(&mut self) -> TransactionSeal {
                self.game.transaction_open()
            }
            fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
                self.game.transaction_close(seal, commit)
            }
            fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
                self.game.transaction_depth(tx)
            }
        }
        impl mod_api::prelude::MenusServerHost for Menus {
            fn menu(&self, uuid: u128, window: i32) -> Option<MenuRef> {
                self.open.get(&uuid).filter(|_| window == 42).copied()
            }
            fn close_menu(&mut self, uuid: u128) {
                assert!(self.game.transaction_current().is_none());
                self.open.remove(&uuid).unwrap();
                self.closed.push(uuid);
                VIEWERS.lock().unwrap().remove(&uuid);
            }
        }
        let mut host = Menus {
            game: fixture(),
            open: BTreeMap::new(),
            closed: Vec::new(),
        };
        let record = Backpack {
            size: 9,
            slots: BTreeMap::new(),
            paper: true,
        };
        let data = record.to_nbt(&host).unwrap();
        host.transaction(|host, tx| GlobalBackpacks.save(host, tx, ID, data))
            .unwrap();
        let base = OpenBackpack {
            id: ID,
            tool: None,
            cooler: false,
            window: 42,
            generation: None,
        };
        let viewers = [
            (701, base),
            (702, base),
            (
                703,
                OpenBackpack {
                    id: BackpackId { number: 4, ..ID },
                    ..base
                },
            ),
            (
                704,
                OpenBackpack {
                    generation: Some(8),
                    ..base
                },
            ),
            (
                705,
                OpenBackpack {
                    id: BackpackId {
                        owner: RECIPIENT,
                        ..ID
                    },
                    ..base
                },
            ),
        ];
        for (uuid, view) in viewers {
            host.game.join(uuid, uuid as u32);
            let player = (&host.game as &dyn Host).player(uuid).unwrap();
            host.open.insert(uuid, menu_ref(player, view.window, 1));
            VIEWERS.lock().unwrap().insert(uuid, view);
        }
        let failed = host.transaction(|host, tx| {
            let upgrade = upgrade_bound(host, tx, ID, 9, 18)?;
            assert_eq!(upgrade.views.len(), 2);
            Err::<(), String>("output rejected".into())
        });
        assert!(failed.is_err());
        assert_eq!(load_bag(&mut host, ID).unwrap(), Some(record));
        assert_eq!(host.open.len(), 5);
        assert!(host.closed.is_empty());
        let upgrade = host
            .transaction(|host, tx| upgrade_bound(host, tx, ID, 9, 18))
            .unwrap();
        assert!(host.closed.is_empty());
        let player = (&host.game as &dyn Host).player(702).unwrap();
        host.open.insert(702, menu_ref(player, 42, 2));
        upgrade.complete(&mut host);
        assert_eq!(host.closed, [701]);
        assert_eq!(host.open.len(), 4);
    }

    #[test]
    fn auto_crafting_splits_only_blank_stacks_and_retains_numbered_contents() {
        let mut host = fixture();
        let blank = SMALL_BACKPACK.stack(&host, 2).unwrap();
        assert!(backpack_item(&host, &blank).is_err());
        let mut output = MEDIUM_BACKPACK.stack(&host, 1).unwrap();
        let empty = host.attachments.to_nbt();
        host.transaction(|host, tx| {
            prepare_automated_craft(host, tx, [&blank].into_iter(), &mut output)
        })
        .unwrap();
        assert_eq!(binding(&output), Ok(Binding::Blank));
        assert_eq!(host.attachments.to_nbt(), empty);

        let gem = material(&host, "minecraft:diamond", 3);
        host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |_, _, _| {
                Ok(Backpack {
                    size: 9,
                    slots: BTreeMap::from([(8, gem.clone())]),
                    paper: true,
                })
            })
        })
        .unwrap();
        let mut numbered = bag(&host, "SMALL_BACKPACK", tagged_lines());
        numbered.set_count(2).unwrap();
        let saved = host.attachments.to_nbt();
        let failed = host.transaction(|host, tx| {
            prepare_automated_craft(host, tx, [&numbered].into_iter(), &mut output)
        });
        assert!(failed.is_err());
        assert_eq!(host.attachments.to_nbt(), saved);
        assert_eq!(binding(&output), Ok(Binding::Blank));

        numbered.set_count(1).unwrap();
        host.transaction(|host, tx| {
            prepare_automated_craft(host, tx, [&numbered].into_iter(), &mut output)
        })
        .unwrap();
        assert_eq!(held_id(&host, &output), Ok((ID, 18)));
        assert_eq!(live_bag(&mut host, ID, 18).unwrap().unwrap().slots[&8], gem);
    }

    #[test]
    fn ordinary_upgrade_keeps_the_previous_uuid_slots_and_soulbound_marker() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let player = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let diamond = material(&host, "minecraft:diamond", 2);
        let mut lore = tagged_lines();
        lore.push(string("§7Soulbound"));
        let source = bag(&host, "SMALL_BACKPACK", lore);
        let mut inputs = [const { None }; 9];
        inputs[4] = Some(source);
        let mut output = MEDIUM_BACKPACK.stack(&host, 1).unwrap();
        assert!(
            host.transaction(|host, tx| prepare_craft(host, tx, player, &inputs, &mut output))
                .is_err()
        );
        assert!(GlobalBackpacks.load(&mut host, ID).unwrap().is_none());
        assert_eq!(binding(&output), Ok(Binding::Blank));

        host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |_, _, _| {
                Ok(Backpack {
                    size: 9,
                    paper: true,
                    slots: BTreeMap::from([(8, diamond.clone())]),
                })
            })
        })
        .unwrap();
        let failed = host.transaction(|host, tx| {
            let mut output = MEDIUM_BACKPACK.stack(host, 1).unwrap();
            prepare_craft(host, tx, player, &inputs, &mut output).unwrap();
            Err::<(), _>("no space for the result")
        });
        assert!(failed.is_err());
        assert!(live_bag(&mut host, ID, 18).is_err());
        assert_eq!(
            live_bag(&mut host, ID, 9).unwrap().unwrap().slots[&8],
            diamond
        );

        host.transaction(|host, tx| prepare_craft(host, tx, player, &inputs, &mut output))
            .unwrap();
        assert_eq!(held_id(&host, &output), Ok((ID, 18)));
        assert_eq!(
            live_bag(&mut host, ID, 18).unwrap().unwrap().slots[&8],
            diamond
        );
        assert!(live_bag(&mut host, ID, 9).is_err());
        assert_eq!(
            output
                .components()
                .unwrap()
                .as_nbt()
                .get(&"minecraft:custom_data".into())
                .unwrap()
                .get("PublicBukkitValues")
                .unwrap()
                .get("slimefun:soulbound"),
            Some(&Tag::Byte(1))
        );
        assert!(
            host.transaction(|host, tx| bind_paper(
                host,
                tx,
                &GlobalBackpacks,
                ID,
                Some(9),
                |_, _, _| panic!("an old item may not refill or downsize the upgraded record")
            ))
            .is_err()
        );
    }

    #[test]
    fn crafting_chain_preserves_the_paper_tier_and_component_requirements() {
        let expected = [
            "minecraft:chest",
            "SMALL_BACKPACK",
            "MEDIUM_BACKPACK",
            "LARGE_BACKPACK",
            "WOVEN_BACKPACK",
            "GILDED_BACKPACK",
        ];
        assert_eq!(CRAFTING[0].output.count, 8);
        assert_eq!(CRAFTING[0].inputs[0].unwrap().id(), "minecraft:white_wool");
        let tiers = CRAFTING[1..]
            .iter()
            .filter(|recipe| recipe.output.kind != COOLER);
        assert_eq!(tiers.clone().count(), expected.len());
        for (index, (center, recipe)) in expected.into_iter().zip(tiers).enumerate() {
            assert_eq!(recipe.inputs[4].unwrap().id(), center);
            assert_eq!(
                tier(recipe.output.kind.id()).map(|(size, _)| size),
                Some(9 * (index as u32 + 1))
            );
        }
    }

    #[test]
    fn mixed_paper_lore_can_bind_reopen_and_upgrade_the_same_populated_backpack() {
        let mut host = fixture();
        let wrap = |s: &str| Tag::compound([("", string(s))]);
        let size = text("Size: 9", "gray", false);
        let blank = bag(
            &host,
            "SMALL_BACKPACK",
            vec![size.clone(), wrap("§7ID: <ID>"), wrap("§7Soulbound")],
        );
        let hand = ItemPlace::PlayerHand {
            player: OWNER,
            hand: Hand::Main,
        };
        host.join(OWNER, 6).slots.insert(0, blank);
        assert_eq!(
            initialize_held(&mut host, &hand, OWNER, Some(&[2])),
            Ok((ID, 9))
        );
        let first = hand.stack(&mut host).unwrap();
        assert_eq!(held_id(&host, &first), Ok((ID, 9)));
        assert!(crate::soulbound_rune::is_bound(&host, &first));
        let inventory = BackpackInventory {
            at: hand.clone(),
            id: ID,
            generation: None,
            size: 9,
            cooler: false,
            tool: None,
        };
        let diamond = material(&host, "minecraft:diamond", 3);
        let resource = ItemResource::of(&diamond);
        host.transaction(|host, tx| {
            assert_eq!(inventory.insert(host, tx, 8, &resource, 3), 3);
            Ok::<_, ()>(())
        })
        .unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());

        // A later Paper export may split the same ID across mixed literal components.
        let split = Tag::compound([
            ("text", string("ID: ")),
            ("color", string("gray")),
            (
                "extra",
                Tag::List(vec![
                    wrap(OWNER_UUID),
                    Tag::compound([("text", string("#3"))]),
                ]),
            ),
        ]);
        for line in [wrap(&format!("§7{}", ID.lore())), split] {
            let old = bag(
                &host,
                "SMALL_BACKPACK",
                vec![size.clone(), line, wrap("§7Soulbound")],
            );
            host.players
                .get_mut(OWNER)
                .unwrap()
                .slots
                .insert(0, old.clone());
            assert_eq!(inventory.amount(&mut host, 8), 3);
            assert_eq!(hand.stack(&mut host), Some(old));
        }
        host.transaction(|host, tx| {
            assert_eq!(inventory.extract(host, tx, 8, &resource, 1), 1);
            Ok::<_, ()>(())
        })
        .unwrap();
        let old = hand.stack(&mut host).unwrap();
        let mut upgraded = MEDIUM_BACKPACK.stack(&host, 1).unwrap();
        host.transaction(|host, tx| {
            prepare_automated_craft(host, tx, [&old].into_iter(), &mut upgraded)
        })
        .unwrap();
        assert_eq!(held_id(&host, &upgraded), Ok((ID, 18)));
        assert_eq!(soulbound_marker(&upgraded), Some(Tag::Byte(1)));
        assert_eq!(
            live_bag(&mut host, ID, 18).unwrap().unwrap().slots[&8].count(),
            2
        );
        assert_eq!(next_number(&mut host, OWNER, None), Ok(4));
    }

    #[test]
    fn wrapped_backpack_ids_cannot_hide_a_duplicate_or_add_unrelated_fields() {
        let host = fixture();
        let named = string(&format!("§7{}", ID.lore()));
        let duplicate = vec![
            text("ID: <ID>", "gray", false),
            Tag::compound([("", named.clone())]),
        ];
        let mut item = bag(&host, "SMALL_BACKPACK", duplicate);
        let original = item.clone();
        assert!(assign_item_id(&mut item, ID).is_err());
        assert_eq!(item, original);
        let malformed = Tag::compound([("", named), ("other", Tag::Int(1))]);
        assert!(binding(&bag(&host, "SMALL_BACKPACK", vec![malformed])).is_err());
    }

    #[test]
    fn paper_identity_uses_uuid_and_number_without_accepting_ambiguous_lore() {
        let host = fixture();
        let mut current = bag(&host, "SMALL_BACKPACK", tagged_lines());
        assert_eq!(held_id(&host, &current), Ok((ID, 9)));
        assert_eq!(
            (0..=5)
                .zip([
                    "SMALL_BACKPACK",
                    "MEDIUM_BACKPACK",
                    "LARGE_BACKPACK",
                    "WOVEN_BACKPACK",
                    "GILDED_BACKPACK",
                    "RADIANT_BACKPACK"
                ])
                .map(|(i, id)| tier(id).map(|(size, _)| size) == Some(9 * (i + 1)))
                .collect::<Vec<_>>(),
            [true; 6],
        );
        current.set_count(2).unwrap();
        assert!(held_id(&host, &current).is_err());
        assert_eq!(
            held_id(&host, &bag(&host, "BOUND_BACKPACK", tagged_lines())),
            Ok((ID, 36))
        );
        assert!(
            held_id(
                &host,
                &bag(&host, "SMALL_BACKPACK", vec![string("ID: <ID>")])
            )
            .is_err()
        );
        let mut duplicate = tagged_lines();
        duplicate.push(string(&format!("§7ID: {OWNER_UUID}#3")));
        assert!(held_id(&host, &bag(&host, "SMALL_BACKPACK", duplicate)).is_err());
        for malformed in ["-1", "01", "2147483648", "3#4"] {
            let line = string(&format!("ID: {OWNER_UUID}#{malformed}"));
            assert!(held_id(&host, &bag(&host, "SMALL_BACKPACK", vec![line])).is_err());
        }
        assert!(may_restore(ID, OWNER, PermissionLevel::All));
        assert!(may_restore(ID, RECIPIENT, PermissionLevel::Gamemasters));
        assert!(!may_restore(ID, RECIPIENT, PermissionLevel::Moderators));
    }

    #[test]
    fn backpack_upgrades_carry_only_papers_exact_legacy_soulbound_marker() {
        let host = fixture();
        for (line, bound) in [
            (string("Soulbound"), false),
            (text("Soulbound", "red", false), false),
            (text("Soulbound", "gray", true), false),
            (text("Soulbound", "gray", false), true),
            (string("§7Soulbound"), true),
        ] {
            let mut lore = tagged_lines();
            lore.push(line);
            let source = bag(&host, "SMALL_BACKPACK", lore);
            assert_eq!(keep_on_death(&host, &source), bound);
            let mut output = MEDIUM_BACKPACK.stack(&host, 1).unwrap();
            crate::soulbound_rune::carry_backpack_binding(&host, &source, &mut output).unwrap();
            assert_eq!(soulbound_marker(&output), bound.then_some(Tag::Byte(1)));
            assert_eq!(keep_on_death(&host, &output), bound);
        }
    }

    #[test]
    fn paper_bound_backpacks_keep_the_original_identity_and_recognize_legacy_runes() {
        let mut host = fixture();
        let bound = bag(&host, "BOUND_BACKPACK", tagged_lines());
        assert!(keep_on_death(&host, &bound));
        assert_eq!(held_id(&host, &bound), Ok((ID, 36)));
        assert!(!keep_on_death(
            &host,
            &bag(&host, "SMALL_BACKPACK", tagged_lines())
        ));

        let mut marked = tagged_lines();
        marked.push(string("§7Soulbound"));
        assert!(keep_on_death(
            &host,
            &bag(&host, "SMALL_BACKPACK", marked.clone())
        ));
        assert!(!keep_on_death(&host, &bag(&host, "UNKNOWN_HEAD", marked)));

        let item = material(&host, "minecraft:diamond", 2);
        let record = Backpack {
            size: 36,
            slots: BTreeMap::from([(35, item.clone())]),
            paper: true,
        };
        host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(36), |_, _, _| {
                Ok(record)
            })
        })
        .unwrap();
        assert_eq!(
            live_bag(&mut host, ID, 36).unwrap().unwrap().slots[&35],
            item
        );
    }

    #[test]
    fn archive_checks_owner_shape_slot_count_and_rejects_ambiguous_profiles() {
        let host = fixture();
        let row = "[[backpacks]]\nid = 3\nsize = 9\ninventory_slots = 0\npaper_items = []\n";
        let header =
            format!("format = 1\nplayer = '{OWNER:032x}'\npaper_profile = 'original yaml'\n");
        let valid: toml::Table = format!("{header}{row}").parse().unwrap();
        let (found, size) = archived_backpack(&valid, ID, None).unwrap().unwrap();
        assert_eq!(size, 9);
        assert!(
            decode_archived_slots(&host, found, size)
                .unwrap()
                .is_empty()
        );
        assert!(archived_backpack(&valid, ID, Some(18)).is_err());
        assert!(
            archived_backpack(
                &valid,
                BackpackId {
                    owner: RECIPIENT,
                    ..ID
                },
                Some(9)
            )
            .is_err()
        );
        let repeated: toml::Table = format!("{header}{row}{row}").parse().unwrap();
        assert!(
            archived_backpack(&repeated, ID, Some(9))
                .unwrap_err()
                .contains("repeats")
        );
        let ambiguous: toml::Table =
            format!("{header}paper_profile_issues=['duplicated alias']\n{row}")
                .parse()
                .unwrap();
        assert!(
            archived_backpack(&ambiguous, ID, Some(9))
                .unwrap_err()
                .contains("duplicated alias")
        );
        let out_of_bounds: toml::Table = "inventory_slots=1\npaper_items=[{ slot=9, id='minecraft:diamond', data_version=4903, count=1, components={} }]".parse().unwrap();
        assert!(
            decode_archived_slots(&host, &out_of_bounds, 9)
                .unwrap_err()
                .contains("slot")
        );
    }

    #[test]
    fn ender_chest_openers_survive_paper_and_sync_while_nested_inventories_are_rejected() {
        let mut host = fixture();
        let ender = special::ENDER_BACKPACK.stack(&host, 1).unwrap();
        let diamond = material(&host, "minecraft:diamond", 3);
        let snapshot = |host: &dyn Host, second: &ItemStack| {
            let contents: [&[u8]; 9] = [b"gem", b"", b"", b"", b"", b"", b"", b"", b"head"];
            stage_snapshot_bag(host, ID.number, contents.into_iter(), |bytes| match bytes {
                b"gem" => Some(diamond.clone()),
                b"head" => Some(second.clone()),
                _ => None,
            })
        };
        let staged = snapshot(&host, &ender).unwrap();
        let mut imported = Backpack::from_nbt(&host, &staged).unwrap();
        assert!(!imported.paper);
        assert_eq!(imported.slots[&0], diamond);
        assert_eq!(imported.slots[&8], ender);
        for invalid in [
            SMALL_BACKPACK.stack(&host, 1).unwrap(),
            COOLER.stack(&host, 1).unwrap(),
            special::BOUND_BACKPACK.stack(&host, 1).unwrap(),
            RESTORED_BACKPACK.stack(&host, 1).unwrap(),
            material(&host, "minecraft:red_shulker_box", 1),
        ] {
            assert!(snapshot(&host, &invalid).is_err());
            let failed = host.transaction(|host, tx| {
                bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |_, _, _| {
                    Ok(Backpack {
                        size: 9,
                        slots: BTreeMap::from([(0, diamond.clone()), (8, invalid)]),
                        paper: true,
                    })
                })
            });
            assert!(failed.is_err());
            assert!(GlobalBackpacks.load(&mut host, ID).unwrap().is_none());
        }
        imported.paper = true;
        host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |_, _, _| {
                Ok(imported)
            })
        })
        .unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        let record = live_bag(&mut host, ID, 9).unwrap().unwrap();
        assert!(record.paper);
        assert_eq!(record.slots, BTreeMap::from([(0, diamond), (8, ender)]));
    }

    #[test]
    fn transferred_bag_uses_the_origins_canonical_slots_and_retries_cannot_refill() {
        let mut host = fixture();
        let held = bag(&host, "SMALL_BACKPACK", tagged_lines());
        let shell = ItemPlace::PlayerHand {
            player: OWNER,
            hand: Hand::Main,
        };
        host.join(OWNER, 6).slots.insert(0, held.clone());
        host.join(RECIPIENT, 7);
        let mut diamond = material(&host, "minecraft:diamond", 2);
        diamond
            .set_components(Compound::from([(
                "minecraft:custom_name".into(),
                string("Saved Diamond"),
            )]))
            .unwrap();
        let input = || {
            Ok(Backpack {
                size: 9,
                paper: true,
                slots: BTreeMap::from([(8, diamond.clone())]),
            })
        };
        let declined = host.transaction(|host, tx| {
            assert_eq!(
                bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |_, _, _| input()),
                Ok(Restored::Installed)
            );
            Err::<(), _>(())
        });
        assert!(declined.is_err());
        assert!(GlobalBackpacks.load(&mut host, ID).unwrap().is_none());

        host.transaction(|host, tx| {
            bind_paper(host, tx, &GlobalBackpacks, ID, Some(9), |_, _, _| input())
        })
        .unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        assert_eq!(
            live_bag(&mut host, ID, 9).unwrap().unwrap().slots.get(&8),
            Some(&diamond)
        );
        let original = BackpackInventory {
            at: shell,
            id: ID,
            generation: None,
            size: 9,
            cooler: false,
            tool: None,
        };
        assert_eq!(original.amount(&mut host, 8), 2);
        host.players.get_mut(OWNER).unwrap().slots.remove(&0);
        host.players
            .get_mut(RECIPIENT)
            .unwrap()
            .slots
            .insert(0, held.clone());
        assert_eq!(original.size(&mut host), 0);

        let transferred = BackpackInventory {
            at: ItemPlace::PlayerHand {
                player: RECIPIENT,
                hand: Hand::Main,
            },
            id: ID,
            generation: None,
            size: 9,
            cooler: false,
            tool: None,
        };
        assert_eq!(transferred.amount(&mut host, 8), 2);
        let recipient = (&host as &dyn Host).player(RECIPIENT).unwrap();
        assert!(
            restore_held(
                &mut host,
                &GlobalBackpacks,
                recipient,
                Hand::Main,
                PermissionLevel::All
            )
            .unwrap_err()
            .contains("owner")
        );
        let boxed = material(&host, "minecraft:red_shulker_box", 1);
        let ender = special::ENDER_BACKPACK.stack(&host, 1).unwrap();
        host.transaction(|host, tx| {
            assert_eq!(
                transferred.insert(host, tx, 1, &ItemResource::of(&boxed), 1),
                0
            );
            assert_eq!(
                transferred.insert(host, tx, 1, &ItemResource::of(&held), 1),
                0
            );
            assert_eq!(
                transferred.insert(host, tx, 1, &ItemResource::of(&ender), 1),
                1
            );
            assert_eq!(
                transferred.extract(host, tx, 8, &ItemResource::of(&diamond), 2),
                2
            );
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(
            host.transaction(|host, tx| bind_paper(
                host,
                tx,
                &GlobalBackpacks,
                ID,
                Some(9),
                |_, _, _| panic!("already imported")
            )),
            Ok(Restored::AlreadyInstalled)
        );
        assert_eq!(transferred.amount(&mut host, 8), 0);
        assert_eq!(
            live_bag(&mut host, ID, 9).unwrap().unwrap().slots[&1],
            ender
        );
    }

    #[test]
    fn synchronized_workbenches_check_every_backpack_and_local_tables_keep_borrowing() {
        let mut host = fixture();
        host.join(RECIPIENT, 7);
        let player = (&host as &dyn Host).player(RECIPIENT).unwrap();
        let mut slots = [const { None }; 9];
        let mut own = SMALL_BACKPACK.stack(&host, 1).unwrap();
        assign_item_id(
            &mut own,
            BackpackId {
                owner: RECIPIENT,
                number: 1,
            },
        )
        .unwrap();
        slots[0] = Some(own);
        slots[4] = Some(SMALL_BACKPACK.stack(&host, 1).unwrap());
        slots[8] = Some(bag(&host, "SMALL_BACKPACK", tagged_lines()));

        assert!(check_workbench_access(&host, player, &slots, false).is_ok());
        assert!(check_workbench_access(&host, player, &slots, true).is_err());
        let section = Identifier::parse("slimefun:profile").unwrap();
        host.transfer_profiles
            .insert((OWNER, section.clone()), (11, Vec::new()));
        assert!(check_workbench_access(&host, player, &slots, false).is_err());
        host.transfer_profiles.remove(&(OWNER, section.clone()));
        host.transfer_profiles
            .insert((RECIPIENT, section), (12, Vec::new()));
        assert!(check_workbench_access(&host, player, &slots, false).is_err());
        slots[8] = None;
        assert!(check_workbench_access(&host, player, &slots, true).is_ok());
        assert_eq!(
            accessible_generation(&host, RECIPIENT, RECIPIENT),
            Ok(Some(12))
        );

        host.frozen_player_handovers.insert(RECIPIENT, 13);
        assert!(check_workbench_access(&host, player, &[const { None }; 9], false).is_err());
        host.frozen_player_handovers.remove(&RECIPIENT);
        host.transfer_profile_refusals
            .insert(RECIPIENT, mod_api::TransferProfileReadError::Away);
        assert!(check_workbench_access(&host, player, &slots, true).is_err());
    }
}
