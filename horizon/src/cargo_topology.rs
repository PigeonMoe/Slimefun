// SPDX-License-Identifier: GPL-3.0-only

use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    ops::Range,
    sync::Mutex,
};

use mod_api::{
    AttachmentError, BlockEntityItemError, BlockEntityRef, BlockItemPlacePreEvent, Compound,
    HostTransaction, ITEMS, ItemKey, ItemResource, ItemStack, LevelRef, ServerHost, StackWriteError,
    Tag, Transaction, UseOnEvent,
    java_double_to_string, java_float_to_string,
};

use super::{
    Component, Networks, Node, Position, block_data, factory_identity, item_id,
    network_paper_order::PaperLocations, parse_uuid, read_stack,
};

pub(super) const FILTER_SLOTS: [usize; 9] = [19, 20, 21, 28, 29, 30, 37, 38, 39];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CargoSettings {
    pub owner: Option<u128>,
    pub channel: u8,
    pub blacklist: bool,
    pub lore: bool,
    // AbstractFilterNode displays different defaults from ItemFilter until
    // each missing Paper field is written by its own button.
    missing_filter_type: bool,
    missing_filter_lore: bool,
    pub round_robin: bool,
    pub smart_fill: bool,
    pub imported_paper: bool,
    pub filters: BTreeMap<usize, Compound>,
}

impl CargoSettings {
    pub(super) fn legacy(channel: u8, passes_unfiltered: bool) -> Self {
        Self {
            owner: None,
            channel,
            blacklist: passes_unfiltered,
            lore: false,
            missing_filter_type: false,
            missing_filter_lore: false,
            round_robin: false,
            smart_fill: false,
            imported_paper: false,
            filters: BTreeMap::new(),
        }
    }

    pub(super) fn from_paper(metadata: &toml::Table, filter: bool) -> Result<Self, &'static str> {
        let field = |name| metadata.get(name).and_then(toml::Value::as_str);
        // Paper's NUMERIC pattern is one or more ASCII digits. Its cargo
        // ticker routes other strings on channel zero.
        let channel = match field("frequency") {
            Some(value) if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                // CargoNet ignores inputs above 15, so destinations above 15 are
                // unreachable. The Paper selector displays all of them as channel 17.
                value
                    .parse::<i32>()
                    .map_err(|_| "Invalid Paper cargo frequency.")?
                    .min(16) as u8
            }
            _ => 0,
        };
        let mut result = Self::legacy(
            channel,
            !filter || field("filter-type") != Some("whitelist"),
        );
        result.lore = filter && field("filter-lore") == Some("true");
        result.missing_filter_type = filter && !metadata.contains_key("filter-type");
        result.missing_filter_lore = filter && !metadata.contains_key("filter-lore");
        result.round_robin = field("round-robin") == Some("true");
        result.smart_fill = field("smart-fill") == Some("true");
        result.owner = match metadata.get("owner") {
            None => None,
            Some(owner) => Some(
                owner
                    .as_str()
                    .and_then(parse_uuid)
                    .ok_or("Invalid Paper cargo owner UUID.")?,
            ),
        };
        Ok(result)
    }

    pub(super) fn shows_blacklist(&self) -> bool {
        self.blacklist && !self.missing_filter_type
    }

    pub(super) fn shows_lore(&self) -> bool {
        self.lore || self.missing_filter_lore
    }

    pub(super) fn set_blacklist(&mut self, enabled: bool) {
        self.blacklist = enabled;
        self.missing_filter_type = false;
    }

    pub(super) fn set_lore(&mut self, enabled: bool) {
        self.lore = enabled;
        self.missing_filter_lore = false;
    }

    pub(super) fn merge_paper(&mut self, paper: Self) -> Result<bool, &'static str> {
        let restore_items = paper.imported_paper && self.import_filters(paper.filters)?;
        let restore_owner = self.owner.is_none() && paper.owner.is_some();
        if restore_owner {
            self.owner = paper.owner;
        }
        Ok(restore_owner || restore_items)
    }

    pub(super) fn import_filters(
        &mut self,
        filters: BTreeMap<usize, Compound>,
    ) -> Result<bool, &'static str> {
        if self.imported_paper {
            return Ok(false);
        }
        if !self.filters.is_empty() {
            return Err("Cargo inventory already contains filter items.");
        }
        self.filters = filters;
        self.imported_paper = true;
        Ok(true)
    }

    pub(super) fn save(&self) -> Compound {
        let mut data = Compound::from([
            ("channel".into(), Tag::Int(i32::from(self.channel))),
            (
                "filters".into(),
                Tag::Compound(
                    self.filters
                        .iter()
                        .map(|(slot, stack)| {
                            (
                                slot.to_string().as_str().into(),
                                Tag::Compound(stack.clone()),
                            )
                        })
                        .collect(),
                ),
            ),
        ]);
        for (name, value) in [
            ("blacklist", self.blacklist),
            ("lore", self.lore),
            ("round_robin", self.round_robin),
            ("smart_fill", self.smart_fill),
            ("paper", self.imported_paper),
        ] {
            data.insert(name.into(), Tag::Byte(i8::from(value)));
        }
        // Earlier Horizon saves already store resolved settings. Do not
        // reinterpret an explicit blacklist or disabled lore on upgrade.
        if self.missing_filter_type {
            data.insert("missing_filter_type".into(), Tag::Byte(1));
        }
        if self.missing_filter_lore {
            data.insert("missing_filter_lore".into(), Tag::Byte(1));
        }
        if let Some(owner) = self.owner {
            data.insert(
                "owner".into(),
                Tag::String(format!("{owner:032x}").as_str().into()),
            );
        }
        data
    }

    pub(super) fn load(data: &Compound) -> Result<Self, AttachmentError> {
        let Some(Tag::Int(channel)) = data.get(&"channel".into()) else {
            return Err(AttachmentError::Decode);
        };
        if !(0..=16).contains(channel) {
            return Err(AttachmentError::Decode);
        }
        let flag = |key: &str| match data.get(&key.into()) {
            None | Some(Tag::Byte(0)) => Ok(false),
            Some(Tag::Byte(1)) => Ok(true),
            _ => Err(AttachmentError::Decode),
        };
        let mut filters = BTreeMap::new();
        if let Some(items) = data.get(&"filters".into()) {
            let Tag::Compound(items) = items else {
                return Err(AttachmentError::Decode);
            };
            for (slot, item) in items {
                let slot = slot
                    .to_string()
                    .ok()
                    .and_then(|slot| slot.parse::<usize>().ok())
                    .filter(|slot| FILTER_SLOTS.contains(slot))
                    .ok_or(AttachmentError::Decode)?;
                let Tag::Compound(item) = item else {
                    return Err(AttachmentError::Decode);
                };
                if filters.insert(slot, item.clone()).is_some() {
                    return Err(AttachmentError::Decode);
                }
            }
        }
        Ok(Self {
            owner: match data.get(&"owner".into()) {
                None => None,
                Some(Tag::String(owner)) => Some(
                    parse_uuid(&owner.to_string().map_err(|_| AttachmentError::Decode)?)
                        .ok_or(AttachmentError::Decode)?,
                ),
                _ => return Err(AttachmentError::Decode),
            },
            channel: *channel as u8,
            blacklist: flag("blacklist")?,
            lore: flag("lore")?,
            missing_filter_type: flag("missing_filter_type")?,
            missing_filter_lore: flag("missing_filter_lore")?,
            round_robin: flag("round_robin")?,
            smart_fill: flag("smart_fill")?,
            imported_paper: flag("paper")?,
            filters,
        })
    }
}

pub(super) fn deny_unresearched_node(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    event: &UseOnEvent<'_>,
) -> bool {
    let Some(id) = item_id(event.stack) else {
        return false;
    };
    super::energy_or_cargo_device(&id)
        && host.player(event.player).is_some_and(|player| guide.refuses_item_research(host, player, &id))
}

pub(super) fn deny_cargo_placement(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    event: &BlockItemPlacePreEvent<'_>,
) -> bool {
    let component = item_id(event.stack).and_then(|id| Component::for_item(&id));
    if !matches!(
        component,
        Some(Component::CargoInput | Component::CargoOutput { .. })
    ) {
        return false;
    }
    let Some(level) = event.player.entity().level(host) else {
        return false;
    };
    let replaced = level
        .block_state(host, event.pos)
        .map(|state| state.block().id(host));
    if cargo_terminal_can_replace(event.pos, event.clicked_pos, replaced.as_deref()) {
        return false;
    }
    let message = guide.player_language(host, event.player).command_message("machines.CARGO_NODES.must-be-placed");
    let _ = event.player.tell(host, guide.prefixed_message(message));
    true
}

fn cargo_terminal_can_replace(pos: Position, clicked: Position, replaced: Option<&str>) -> bool {
    // Paper compares the placed and clicked heights and checks the original
    // material at the resolved destination, which may be the clicked block.
    pos[1] == clicked[1]
        && matches!(
            replaced,
            Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
        )
}

pub(super) fn item_key(host: &dyn ServerHost, id: &str) -> Option<ItemKey> {
    host.item_key(&mod_api::Identifier::parse(id).ok()?)
}

pub(super) fn read_filter(
    data: &Compound,
    key: impl FnOnce(&str) -> Option<ItemKey>,
) -> Option<ItemStack> {
    // A broken component patch cannot safely be compared as a plain vanilla item.
    if !matches!(
        data.get(&"components".into()),
        None | Some(Tag::Compound(_))
    ) {
        return None;
    }
    read_stack(data, key)
}

fn component<'a>(stack: &'a ItemStack, key: &str) -> Option<&'a Tag> {
    stack.components()?.as_nbt().get(&key.into())
}

fn paper_lore(stack: &ItemStack) -> Option<&[Tag]> {
    match component(stack, "minecraft:lore") {
        Some(Tag::List(lines)) if !lines.is_empty() => Some(lines),
        _ => None,
    }
}

pub(crate) fn paper_text(tag: &Tag) -> Option<String> {
    render_paper_text(tag, None)
}

// A control is discarded on import. Unlike ordinary item comparisons, never
// flatten an event, custom font or other non-stock data to the visible label.
// Only unwrap NbtOps entries inside lists, including the caller's lore list.
pub(crate) fn paper_control_text(tag: &Tag) -> Option<String> {
    fn literal(tag: &Tag, depth: usize) -> bool {
        if depth >= 8 {
            return false;
        }
        match tag {
            Tag::String(_) => true,
            Tag::List(children) => children
                .iter()
                .all(|child| literal(unwrap_list_item(child), depth + 1)),
            Tag::Compound(parts) => {
                parts
                    .iter()
                    .all(|(key, value)| match key.to_string().as_deref() {
                        Ok("text" | "color") => matches!(value, Tag::String(_)),
                        Ok("bold" | "italic" | "underlined" | "strikethrough" | "obfuscated") => {
                            matches!(value, Tag::Byte(0))
                        }
                        Ok("extra") => matches!(value, Tag::List(_)) && literal(value, depth + 1),
                        _ => false,
                    })
            }
            _ => false,
        }
    }
    literal(tag, 0).then(|| paper_text(tag)).flatten()
}

const MAX_LEGACY_TEXT: usize = 1 << 20;
const MAX_TEXT_DEPTH: usize = 32;

fn render_paper_text(tag: &Tag, host: Option<&dyn ServerHost>) -> Option<String> {
    let mut output = String::new();
    let mut formatted = false;
    append_paper_text(tag, &mut output, &mut formatted, host, 0)?;
    Some(output)
}

// Paper's legacy ItemMeta accessors visit literal components in order and
// preserve their color and formatting codes, ignoring hover and click events.
fn append_paper_text(
    tag: &Tag,
    output: &mut String,
    formatted: &mut bool,
    host: Option<&dyn ServerHost>,
    depth: usize,
) -> Option<()> {
    if depth >= MAX_TEXT_DEPTH {
        return None;
    }
    let (literal, color, reference) = match tag {
        Tag::List(children) => {
            for child in children {
                append_paper_text(unwrap_list_item(child), output, formatted, host, depth + 1)?;
            }
            return Some(());
        }
        Tag::String(literal) => (literal.to_string().ok()?, None, false),
        Tag::Compound(_) => {
            let (literal, reference) = match tag.get("text") {
                Some(contents) => (text_string(contents)?, false),
                None => (nonliteral_contents(host?, tag, depth)?, true),
            };
            let color = match tag.get("color") {
                Some(Tag::String(color)) => Some(color.to_string().ok()?),
                None => None,
                _ => return None,
            };
            (literal, color, reference)
        }
        _ => return None,
    };
    if let Some(color) = color {
        const COLORS: [&str; 16] = [
            "black",
            "dark_blue",
            "dark_green",
            "dark_aqua",
            "dark_red",
            "dark_purple",
            "gold",
            "gray",
            "dark_gray",
            "blue",
            "green",
            "aqua",
            "red",
            "light_purple",
            "yellow",
            "white",
        ];
        const RGB: [u32; 16] = [
            0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa,
            0x555555, 0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
        ];
        let rgb = color
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6)
            .and_then(|hex| u32::from_str_radix(hex, 16).ok());
        let legacy = COLORS
            .iter()
            .position(|&name| name == color)
            .or_else(|| RGB.iter().position(|value| Some(*value) == rgb));
        if let Some(index) = legacy {
            output.push('§');
            output.push(char::from_digit(index as u32, 16)?);
        } else {
            output.push_str("§x");
            for digit in format!("{:06X}", rgb?).chars() {
                output.push('§');
                output.push(digit);
            }
        }
        *formatted = true;
    } else if *formatted && (!literal.is_empty() || reference) {
        output.push_str("§r");
        *formatted = false;
    }
    for (style, code) in [
        ("bold", 'l'),
        ("italic", 'o'),
        ("underlined", 'n'),
        ("strikethrough", 'm'),
        ("obfuscated", 'k'),
    ] {
        if matches!(tag.get(style), Some(Tag::Byte(value)) if *value != 0) {
            output.push('§');
            output.push(code);
            *formatted = true;
        }
    }
    if host.is_some() {
        append_bounded(output, &literal)?;
    } else {
        output.push_str(&literal);
    }
    if let Some(extra) = tag.get("extra") {
        append_paper_text(extra, output, formatted, host, depth + 1)?;
    }
    Some(())
}

fn text_string(tag: &Tag) -> Option<String> {
    match tag {
        Tag::String(text) => text.to_string().ok(),
        _ => None,
    }
}

pub(crate) fn unwrap_list_item(tag: &Tag) -> &Tag {
    // Minecraft uses a one-entry compound to wrap bare items in mixed NBT lists.
    match tag {
        Tag::Compound(fields) if fields.len() == 1 => tag.get("").unwrap_or(tag),
        _ => tag,
    }
}

fn append_bounded(output: &mut String, text: &str) -> Option<()> {
    // A cropped string could pass a whitelist (or escape a blacklist).
    if output.len().saturating_add(text.len()) > MAX_LEGACY_TEXT {
        return None;
    }
    output.push_str(text);
    Some(())
}

fn nonliteral_contents(host: &dyn ServerHost, tag: &Tag, depth: usize) -> Option<String> {
    if let Some(key) = tag.get("translate") {
        let key = text_string(key)?;
        let template = host
            .server_default_translation(&key)?
            .unwrap_or_else(|| tag.get("fallback").and_then(text_string).unwrap_or(key));
        let arguments = match tag.get("with") {
            Some(Tag::List(arguments)) => arguments.as_slice(),
            None => &[],
            _ => return None,
        };
        return translate_contents(host, template, arguments, depth);
    }
    if let Some(reference) = tag.get("keybind").or_else(|| tag.get("selector")) {
        return text_string(reference);
    }
    // CraftChatMessage visits content without a command source. An unresolved
    // score or NBT reference contributes no text, but its formatting and
    // siblings still participate in the legacy display name or lore.
    // A source-less reference is malformed, not a component with empty text.
    if let Some(score) = tag.get("score") {
        return (matches!(score.get("name"), Some(Tag::String(_)))
            && matches!(score.get("objective"), Some(Tag::String(_))))
        .then(String::new);
    }
    if let Some(path) = tag.get("nbt") {
        return (matches!(path, Tag::String(_))
            && ["block", "entity", "storage"]
                .iter()
                .any(|key| matches!(tag.get(key), Some(Tag::String(_)))))
        .then(String::new);
    }
    object_contents(host, tag, depth)
}

fn object_contents(host: &dyn ServerHost, tag: &Tag, depth: usize) -> Option<String> {
    // ObjectContents visits the unstyled fallback (like a translation
    // argument), or supplies a short label for the sprite or player head.
    let label = match (tag.get("sprite"), tag.get("player")) {
        (Some(sprite), None) => {
            let sprite = text_string(sprite)?;
            let sprite = sprite.strip_prefix("minecraft:").unwrap_or(&sprite);
            let atlas = match tag.get("atlas") {
                Some(atlas) => text_string(atlas)?,
                None => "blocks".into(),
            };
            match atlas.strip_prefix("minecraft:").unwrap_or(&atlas) {
                "blocks" => format!("[{sprite}]"),
                atlas => format!("[{sprite}@{atlas}]"),
            }
        }
        (None, Some(player)) => {
            let name = match player {
                Tag::String(_) => text_string(player)?,
                Tag::Compound(_) => match player.get("name") {
                    Some(name) => text_string(name)?,
                    None => "unknown player".into(),
                },
                _ => return None,
            };
            format!("[{name} head]")
        }
        _ => return None,
    };
    if let Some(fallback) = tag.get("fallback") {
        let mut text = String::new();
        append_argument(host, fallback, &mut text, depth + 1)?;
        return Some(text);
    }
    Some(label)
}

fn append_argument(
    host: &dyn ServerHost,
    tag: &Tag,
    output: &mut String,
    depth: usize,
) -> Option<()> {
    if depth >= MAX_TEXT_DEPTH {
        return None;
    }
    let text = match tag {
        Tag::List(children) => {
            for child in children {
                append_argument(host, unwrap_list_item(child), output, depth + 1)?;
            }
            return Some(());
        }
        Tag::Byte(n) => n.to_string(),
        Tag::Short(n) => n.to_string(),
        Tag::Int(n) => n.to_string(),
        Tag::Long(n) => n.to_string(),
        Tag::Float(n) => java_float_to_string(f32::from_bits(*n)),
        Tag::Double(n) => java_double_to_string(f64::from_bits(*n)),
        Tag::String(_) => text_string(tag)?,
        Tag::Compound(_) => match tag.get("text") {
            Some(text) => text_string(text)?,
            None => nonliteral_contents(host, tag, depth)?,
        },
        _ => return None,
    };
    append_bounded(output, &text)?;
    if let Some(extra) = tag.get("extra") {
        append_argument(host, extra, output, depth + 1)?;
    }
    Some(())
}

enum TranslationPart<'a> {
    Text(&'a str),
    Argument(usize),
}

// `TranslatableContents` checks the entire template before visiting the unstyled
// arguments. One missing argument or unsupported token uses the whole raw template.
fn translate_contents(
    host: &dyn ServerHost,
    template: String,
    arguments: &[Tag],
    depth: usize,
) -> Option<String> {
    if template.len() > MAX_LEGACY_TEXT {
        return None;
    }
    let mut tokens = Vec::new();
    let mut remaining = template.as_str();
    let mut sequential = 0usize;
    while let Some((before, suffix)) = remaining.split_once('%') {
        if !before.is_empty() {
            tokens.push(TranslationPart::Text(before));
        }
        if let Some(rest) = suffix.strip_prefix('%') {
            tokens.push(TranslationPart::Text("%"));
            remaining = rest;
            continue;
        }
        let (index, rest) = if let Some(rest) = suffix.strip_prefix('s') {
            let index = sequential;
            sequential += 1;
            (index, rest)
        } else {
            let after_index = suffix.trim_start_matches(|ch: char| ch.is_ascii_digit());
            let index = &suffix[..suffix.len() - after_index.len()];
            let (Ok(index), Some(rest)) = (index.parse::<i32>(), after_index.strip_prefix("$s"))
            else {
                return Some(template);
            };
            if index <= 0 {
                return Some(template);
            }
            (index as usize - 1, rest)
        };
        if index >= arguments.len() {
            return Some(template);
        }
        tokens.push(TranslationPart::Argument(index));
        remaining = rest;
    }
    let mut rendered = String::new();
    let mut rendered_arguments = BTreeMap::new();
    for token in tokens {
        match token {
            TranslationPart::Text(text) => append_bounded(&mut rendered, text)?,
            TranslationPart::Argument(index) => {
                use std::collections::btree_map::Entry;
                let argument = match rendered_arguments.entry(index) {
                    Entry::Occupied(existing) => existing.into_mut(),
                    Entry::Vacant(slot) => {
                        let mut value = String::new();
                        append_argument(
                            host,
                            unwrap_list_item(&arguments[index]),
                            &mut value,
                            depth + 1,
                        )?;
                        slot.insert(value)
                    }
                };
                append_bounded(&mut rendered, argument)?;
            }
        }
    }
    append_bounded(&mut rendered, remaining)?;
    Some(rendered)
}

pub(crate) fn same_text(host: &dyn ServerHost, a: &Tag, b: &Tag) -> bool {
    a == b
        || matches!(
            (render_paper_text(a, Some(host)), render_paper_text(b, Some(host))),
            (Some(a), Some(b)) if a == b
        )
}

fn same_lore(host: &dyn ServerHost, a: &ItemStack, b: &ItemStack) -> bool {
    fn comparable<'a>(host: &dyn ServerHost, line: &'a Tag) -> Option<Result<String, &'a Tag>> {
        // Each lore line is itself a list element. A plain line next to a styled
        // component may acquire an NbtOps wrapper when the sample is saved.
        let line = unwrap_list_item(line);
        // SlimefunUtils.equalsLore skips the exact legacy string returned by
        // ItemMeta.getLore(), including a translated or nested component.
        let text = render_paper_text(line, Some(host));
        (text.as_deref() != Some("§7Soulbound")).then_some(text.ok_or(line))
    }
    match (paper_lore(a), paper_lore(b)) {
        (Some(a), Some(b)) => a
            .iter()
            .filter_map(|line| comparable(host, line))
            .eq(b.iter().filter_map(|line| comparable(host, line))),
        (None, None) => true,
        _ => false,
    }
}

pub(crate) fn paper_model_data(stack: &ItemStack) -> Option<i32> {
    match component(stack, "minecraft:custom_model_data")? {
        Tag::Int(value) => Some(*value),
        component => {
            let Tag::List(floats) = component.get("floats")? else {
                return None;
            };
            let Tag::Float(value) = floats.first()? else {
                return None;
            };
            Some(f32::from_bits(*value) as i32)
        }
    }
}

fn potion_type(stack: &ItemStack) -> Option<String> {
    let contents = component(stack, "minecraft:potion_contents")?;
    let Tag::String(key) = (match contents {
        Tag::String(_) => contents,
        _ => contents.get("potion")?,
    }) else {
        return None;
    };
    let key = key.to_string().ok()?;
    Some(key.strip_prefix("minecraft:").unwrap_or(&key).to_owned())
}

pub(crate) fn similar(
    host: &dyn ServerHost,
    a: &ItemStack,
    b: &ItemStack,
    check_lore: bool,
) -> bool {
    compare_items(host, a, b, check_lore, false)
}

// ItemFilter wraps the sample, while CargoUtils wraps the incoming shipment.
// The wrapper is always the right operand, even when the left is also wrapped.
fn cargo_similar(
    host: &dyn ServerHost,
    subject: &ItemStack,
    wrapper: &ItemStack,
    check_lore: bool,
) -> bool {
    compare_items(host, subject, wrapper, check_lore, true)
}

fn compare_items(
    host: &dyn ServerHost,
    a: &ItemStack,
    b: &ItemStack,
    check_lore: bool,
    wrapped_sample: bool,
) -> bool {
    if a.item() != b.item() {
        return false;
    }
    let ids = (item_id(a), item_id(b));
    // Two bags of the same tier match even when their live ownership lore differs.
    if let (Some(left), Some(right)) = &ids {
        if left == right {
            return true;
        }
        // SlimefunItem.getByItem resolves the ID in the live registry. If an
        // addon is no longer installed, its wrapper still has ItemMeta and
        // SlimefunUtils compares that metadata when the raw IDs differ.
        if !wrapped_sample || crate::guide::has_stock_item_id(right) {
            return false;
        }
    }
    // Paper's hasItemMeta checks the effective item. An explicit copy of a
    // default component in a saved stack must not bypass a plain-item filter
    // or let a shipment with real custom data merge into that plain stack.
    let plain_a = ids.0.is_none() && crate::auto_crafter::plain_ingredient(host, a);
    let plain_b = ids.1.is_none() && crate::auto_crafter::plain_ingredient(host, b);
    if plain_a || plain_b {
        return plain_a && plain_b;
    }
    let template = match ids {
        // SlimefunUtils.isItemSimilar compares a vanilla subject with the registered
        // template of the second argument (filter sample or shipment). In particular,
        // renaming a shipment must not merge it into ordinary items of that name.
        (None, Some(id)) => match crate::guide::command_item(&id) {
            Some(Ok(kind @ crate::items::Kind::Slimefun(_))) => {
                let Some(template) = kind.guide_stack(host, 1, crate::guide::Language::ENGLISH)
                else {
                    return false;
                };
                if template.item() != b.item() {
                    return false;
                }
                Some(template)
            }
            _ => None,
        },
        _ => None,
    };
    let b = template.as_ref().unwrap_or(b);
    let same_name = match (
        component(a, "minecraft:custom_name"),
        component(b, "minecraft:custom_name"),
    ) {
        (Some(a), Some(b)) => same_text(host, a, b),
        (None, None) => true,
        _ => false,
    };
    same_name
        && paper_model_data(a) == paper_model_data(b)
        && (!check_lore || same_lore(host, a, b))
        && (potion_type(a) == potion_type(b)
            || !matches!(
                a.item().id(host).as_str(),
                "minecraft:potion"
                    | "minecraft:splash_potion"
                    | "minecraft:lingering_potion"
                    | "minecraft:tipped_arrow"
            ))
}

pub(super) struct Filter {
    items: Vec<ItemStack>,
    blacklist: bool,
    lore: bool,
}

impl Filter {
    fn new(host: &dyn ServerHost, filter: &CargoSettings) -> Option<Self> {
        let items = filter
            .filters
            .values()
            .map(|data| read_filter(data, |id| item_key(host, id)))
            .collect::<Option<_>>()?;
        Some(Self {
            items,
            blacklist: filter.blacklist,
            lore: filter.lore,
        })
    }

    fn accepts(&self, host: &dyn ServerHost, item: &ItemStack) -> bool {
        self.items
            .iter()
            .any(|filter| cargo_similar(host, item, filter, self.lore))
            != self.blacklist
    }
}

#[derive(Clone, Copy)]
enum InventoryKind {
    Unavailable,
    Ordinary,
    Hopper,
    Chest,
    Shulker,
    TrashCan,
    ReactorPort,
    ExperienceCollector,
    GeoMiner,
    InputOnly,
    Assembler(&'static crate::factory::assemblers::Assembler),
    Factory { smeltery: bool },
    HeatedPressure,
    Smelter,
    Brewer,
}

impl InventoryKind {
    fn from_block(id: &str) -> Option<Self> {
        Some(match id {
            "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" => Self::Smelter,
            "minecraft:brewing_stand" => Self::Brewer,
            "minecraft:chest" | "minecraft:trapped_chest" => Self::Chest,
            "minecraft:hopper" => Self::Hopper,
            "minecraft:barrel" | "minecraft:dispenser" | "minecraft:dropper" => Self::Ordinary,
            id if Self::is_shulker(id) => Self::Shulker,
            _ => return None,
        })
    }

    fn is_shulker(id: &str) -> bool {
        id == "minecraft:shulker_box"
            || (id.starts_with("minecraft:") && id.ends_with("_shulker_box"))
    }

    fn extract(self, size: usize) -> Range<usize> {
        match self {
            Self::Ordinary | Self::Hopper | Self::Chest | Self::Shulker => 0..size,
            Self::Unavailable | Self::TrashCan => 0..0,
            Self::ReactorPort => 6.min(size)..7.min(size),
            Self::ExperienceCollector => 0..3.min(size),
            Self::GeoMiner => 0..size,
            Self::InputOnly => 0..0,
            Self::Assembler(_) => 0..0,
            Self::Factory { .. } | Self::HeatedPressure => 2..4.min(size),
            Self::Smelter => 2..3.min(size),
            Self::Brewer => 0..3.min(size),
        }
    }

    fn insert(self, host: &dyn ServerHost, size: usize, stack: &ItemStack) -> Range<usize> {
        match self {
            // CargoUtils checks InvUtils.isItemAllowed before scanning any destination
            // slots, even when a block's ITEMS handler would accept another box.
            Self::Shulker if Self::is_shulker(&stack.item().id(host)) => 0..0,
            Self::Ordinary | Self::Hopper | Self::Chest | Self::Shulker | Self::TrashCan => 0..size,
            Self::Factory { smeltery: true } | Self::HeatedPressure => 0..0,
            Self::Factory { smeltery: false } => 0..2.min(size),
            Self::ReactorPort => {
                if crate::factory::reactors::coolant(host, stack) {
                    3.min(size)..6.min(size)
                } else {
                    0..3.min(size)
                }
            }
            Self::Unavailable | Self::ExperienceCollector | Self::GeoMiner => 0..0,
            Self::InputOnly => 0..size,
            Self::Assembler(spec) => {
                let carrier = stack.item().id(host);
                let slots = if carrier == spec.head.kind.material() {
                    crate::factory::assemblers::HEAD
                } else if carrier == spec.body.kind.material() {
                    crate::factory::assemblers::BODY
                } else {
                    0..0
                };
                slots.start.min(size)..slots.end.min(size)
            }
            Self::Smelter => {
                let fuel = host
                    .item_burn_time(stack.item())
                    .is_some_and(|time| time > 0);
                furnace_input_slots(size, fuel, || {
                    host.block_key(&stack.item().id(host))
                        .and_then(|block| host.block_in_tag(block, "minecraft:logs"))
                        == Some(true)
                })
            }
            Self::Brewer => match stack.item().id(host).as_str() {
                "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion" => {
                    0..3.min(size)
                }
                "minecraft:blaze_powder" => 4..5.min(size),
                _ => 3..4.min(size),
            },
        }
    }

    fn slot_position(
        self,
        host: &dyn ServerHost,
        level: LevelRef,
        pos: Position,
        size: usize,
        slot: usize,
    ) -> Option<Position> {
        if !matches!(self, Self::Chest) || size != 54 {
            return Some(pos);
        }
        let local = crate::machine::chest_half_slots(size, || level.block_property(host, pos, "type"))?;
        if local.contains(&slot) {
            return Some(pos);
        }
        // The game exposes the right half first, including when querying at the left half.
        let facing = level.block_property(host, pos, "facing")?;
        let [dx, dz] = match facing.as_str() {
            "north" => [1, 0],
            "south" => [-1, 0],
            "east" => [0, 1],
            "west" => [0, -1],
            _ => return None,
        };
        let side = if local.start == 0 { -1 } else { 1 };
        Some([
            pos[0].checked_add(side * dx)?,
            pos[1],
            pos[2].checked_add(side * dz)?,
        ])
    }
}

fn furnace_input_slots(size: usize, fuel: bool, is_log: impl FnOnce() -> bool) -> Range<usize> {
    // Paper CargoUtils fast-paths smeltability by Bukkit's block LOGS tag,
    // even for furnace variants with no recipe for those logs.
    if fuel {
        usize::from(!is_log())..2.min(size)
    } else {
        0..1.min(size)
    }
}

fn attached_block(host: &mut dyn ServerHost, level: LevelRef, mut pos: Position) -> Option<Position> {
    let (axis, delta) = match level.block_property(host, pos, "facing")?.as_str() {
        "north" => (2, 1),
        "south" => (2, -1),
        "east" => (0, -1),
        "west" => (0, 1),
        _ => return None,
    };
    pos[axis] = pos[axis].checked_add(delta)?;
    Some(pos)
}

fn inventory_kind(host: &mut dyn ServerHost, level: LevelRef, pos: Position) -> Option<InventoryKind> {
    if super::trash::registered(host, level, pos) {
        return Some(InventoryKind::TrashCan);
    }
    if let Some(id) = factory_identity(host, level, pos) {
        if crate::auto_crafter::is_machine(&id) {
            return None;
        }
        if id == crate::factory::experience_collector::XP_COLLECTOR.id() {
            return Some(InventoryKind::ExperienceCollector);
        }
        if id == crate::geology::GEO_MINER.id() {
            return Some(InventoryKind::GeoMiner);
        }
        if id == crate::factory::tree_growth::TREE_GROWTH_ACCELERATOR.id()
            || crate::factory::animal_machines::machine(&id).is_some()
            || crate::factory::crop_growth::machine(&id).is_some()
        {
            return Some(InventoryKind::InputOnly);
        }
        if let Some(spec) = crate::factory::assemblers::by_id(&id) {
            return Some(InventoryKind::Assembler(spec));
        }
        if id == crate::factory::reactors::REACTOR_ACCESS_PORT.id() {
            return Some(InventoryKind::ReactorPort);
        }
        if crate::factory::reactors::reactor(&id).is_some() {
            return None;
        }
        if matches!(
            id.as_str(),
            "HEATED_PRESSURE_CHAMBER" | "HEATED_PRESSURE_CHAMBER_2"
        ) {
            return Some(InventoryKind::HeatedPressure);
        }
        let smeltery = crate::factory::ElectricMachine::for_item(&id)
            .is_some_and(crate::factory::ElectricMachine::is_smeltery);
        return Some(InventoryKind::Factory { smeltery });
    }
    let state = level.block_state(host, pos)?;
    InventoryKind::from_block(&state.block().id(host))
}

struct PlannedNode {
    pos: Position,
    block: Option<BlockEntityRef>,
    retired: bool,
    node: Node,
}

impl PlannedNode {
    fn at(
        host: &mut dyn ServerHost,
        level: LevelRef,
        pos: Position,
        node: &Node,
        cold_channels: &BTreeMap<Position, u8>,
    ) -> (Self, u8) {
        let (block, channel) = match cold_channels.get(&pos) {
            Some(&channel) => (None, channel),
            None => (
                host.block_entity(level, pos),
                node.cargo_settings(host, level, pos).channel,
            ),
        };
        (
            Self {
                pos,
                block,
                retired: false,
                node: node.clone(),
            },
            channel,
        )
    }
}

fn terminal<'a>(
    host: &mut dyn ServerHost,
    level: LevelRef,
    planned: &PlannedNode,
    networks: &'a Mutex<Networks>,
    network: (&'a str, Position),
) -> Option<Terminal<'a>> {
    let PlannedNode { pos, node, .. } = planned;
    let pos = *pos;
    // CargoNetworkTask checks the attachment when it visits this location.
    // block_entity only resolves loaded chunks. A cold or reloaded head also
    // needs a matching marker, and must not have been replaced in the meantime.
    if planned.retired {
        return None;
    }
    let block = host.block_entity(level, pos)?;
    if planned.block.is_some_and(|old| old != block) || !node.accepts_block(host, level, pos) {
        return None;
    }
    let data = block_data(host, level, pos).filter(|data| data.id == node.id)?;
    let options = data
        .cargo
        .unwrap_or_else(|| CargoSettings::legacy(node.channel, node.passes_unfiltered));
    let inventory = networks
        .lock()
        .unwrap()
        .discoveries
        .get_mut(network.0)?
        .cargo_target(network.1, pos, block, || attached_block(host, level, pos))?;
    let kind = match inventory_kind(host, level, inventory) {
        Some(kind) => kind,
        // Paper checks an advanced node's filter before inspecting its destination inventory.
        None if matches!(node.component, Component::CargoOutput { advanced: true }) => {
            InventoryKind::Unavailable
        }
        None => return None,
    };
    let filter = if node.filters_items() {
        Some(FilterSource {
            networks,
            network,
            block,
        })
    } else {
        None
    };
    Some(Terminal {
        pos,
        inventory,
        kind,
        options,
        filter,
    })
}

pub(super) struct Plan {
    inputs: Vec<(PlannedNode, u8)>,
    outputs: BTreeMap<u8, Vec<PlannedNode>>,
}

impl Plan {
    fn terminals(&mut self) -> impl Iterator<Item = &mut PlannedNode> {
        self.inputs
            .iter_mut()
            .map(|(node, _)| node)
            .chain(self.outputs.values_mut().flatten())
    }

    pub(super) fn column_loaded(&mut self, column: [i32; 2]) {
        for node in self.terminals() {
            let [x, _, z] = node.pos;
            if [x.div_euclid(16), z.div_euclid(16)] == column {
                node.block = None;
            }
        }
    }

    pub(super) fn retire(&mut self, pos: Position) {
        // Keep the position in the channel's round-robin order, even across
        // a subsequent reload. A new installation waits for its own plan.
        for node in self.terminals().filter(|node| node.pos == pos) {
            node.retired = true;
        }
    }
}

pub(super) fn plan(
    host: &mut dyn ServerHost,
    level: LevelRef,
    connected: &BTreeMap<Position, (&Node, u32)>,
    cold_channels: &BTreeMap<Position, u8>,
    (inputs, outputs): (&[Position], &[Position]),
    world_uuid: u128,
) -> Plan {
    let mut input_map = PaperLocations::default();
    let mut input_channels = BTreeMap::new();
    for &pos in inputs {
        let node = connected[&pos].0;
        if node.component != Component::CargoInput {
            continue;
        }
        let (planned, channel) = PlannedNode::at(host, level, pos, node, cold_channels);
        if channel >= 16 {
            continue;
        }
        // Paper builds a fresh location map from its persistent input set.
        // An unattached input still affects the fresh map's bucket order.
        input_map.insert(world_uuid, pos);
        input_channels.insert(pos, (planned, channel));
    }
    let inputs = input_map
        .iter()
        .filter_map(|pos| input_channels.remove(&pos))
        .collect();
    let mut output_channels = BTreeMap::<u8, Vec<PlannedNode>>::new();
    for &pos in outputs {
        let node = connected[&pos].0;
        if !matches!(node.component, Component::CargoOutput { .. }) {
            continue;
        }
        // CargoNet groups all known outputs by frequency first. Its task advances
        // the cursor even when getAttachedBlock later skips an unloaded head.
        let (planned, channel) = PlannedNode::at(host, level, pos, node, cold_channels);
        output_channels.entry(channel).or_default().push(planned);
    }
    Plan {
        inputs,
        outputs: output_channels,
    }
}

pub(super) fn submit(
    plan: Plan,
    networks: &Mutex<Networks>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    network: (&str, Position),
    delete_excess_items: bool,
    profile: &mut crate::timings::Cycle,
) -> u64 {
    // Keep unusable positions in their original output list. They still count
    // toward Paper's round robin index even if they cannot take a stack now.
    let output_channels: BTreeMap<_, Vec<_>> = plan
        .outputs
        .into_iter()
        .map(|(channel, nodes)| {
            let nodes = nodes.into_iter().map(|node| (node, OnceCell::new())).collect();
            (channel, nodes)
        })
        .collect();
    let mut input_elapsed: u64 = 0;
    for (planned, channel) in plan.inputs {
        let (_, elapsed) = profile.measure(host, &planned.node.id, planned.pos, |host| {
            let Some(input) = terminal(host, level, &planned, networks, network) else {
                return;
            };
            let outputs = output_channels
                .get(&channel)
                .map_or(&[][..], Vec::as_slice);
            let cursor = if input.options.round_robin {
                networks
                    .lock()
                    .unwrap()
                    .cargo_cursors(network)
                    .and_then(|cursors| cursors.get(&input.pos))
                    .copied()
                    .unwrap_or(0)
            } else {
                0
            };
            let next = route_with_overflow(
                host,
                level,
                &input,
                outputs,
                |host, (planned, resolved)| {
                    // An output never visited by Paper must not cache its facing.
                    resolved.get_or_init(|| {
                        terminal(host, level, planned, networks, network)
                    }).as_ref()
                },
                cursor,
                delete_excess_items,
                |host, from, to, stack| level.allow_inventory_transfer(host, from, to, stack),
                |host, remainder| {
                    let [x, y, z] = input.inventory.map(f64::from);
                    crate::item_spawn::drop_item(
                        host,
                        level,
                        [x, y + 1.0, z],
                        remainder,
                        crate::item_spawn::Reason::CargoOverflow,
                        None,
                    )
                },
            );
            if let Some(next) = next
                && input.options.round_robin
                && let Some(cursors) = networks.lock().unwrap().cargo_cursors(network)
            {
                cursors.insert(input.pos, next);
            }
        });
        input_elapsed = input_elapsed.saturating_add(elapsed);
    }
    input_elapsed
}

struct FilterSource<'a> {
    networks: &'a Mutex<Networks>,
    network: (&'a str, Position),
    block: BlockEntityRef,
}

struct Terminal<'a> {
    pos: Position,
    inventory: Position,
    kind: InventoryKind,
    options: CargoSettings,
    filter: Option<FilterSource<'a>>,
}

impl Terminal<'_> {
    fn accepts(&self, host: &dyn ServerHost, stack: &ItemStack) -> bool {
        let Some(source) = &self.filter else {
            return true;
        };
        // Paper takes a snapshot on the first real filter check, including with a menu open.
        let snapshot = source.networks.lock().unwrap().cargo_filter(
            source.network,
            self.pos,
            source.block,
            self.options.imported_paper,
            || Filter::new(host, &self.options),
        );
        snapshot.is_some_and(|filter| filter.accepts(host, stack))
    }
}

struct Withdrawal {
    slot: usize,
    position: Position,
    resource: ItemResource,
    stack: ItemStack,
}

fn route_with_overflow<'a, O>(
    host: &mut dyn ServerHost,
    level: LevelRef,
    input: &Terminal<'_>,
    outputs: &'a [O],
    mut resolve: impl FnMut(&mut dyn ServerHost, &'a O) -> Option<&'a Terminal<'a>>,
    cursor: usize,
    delete_excess_items: bool,
    mut permit: impl FnMut(&mut dyn ServerHost, Position, Position, &ItemStack) -> bool,
    mut overflow: impl FnMut(&mut dyn ServerHost, ItemStack) -> Result<(), ()>,
) -> Option<usize> {
    let source = level.capability(host, &ITEMS, input.inventory, None)?;
    let size = source.size(host);
    let withdrawal = input.kind.extract(size).find_map(|slot| {
        let resource = source.resource(host, slot)?;
        let stack = resource.to_stack(source.amount(host, slot))?;
        let accepts = input.accepts(host, &stack);
        crate::developer_commands::log(crate::developer_commands::CARGO_INPUT_TESTING, || {
            format!("ItemFilter#test({}): {accepts}", stack.item().id(host))
        });
        if !accepts {
            return None;
        }
        let position = input
            .kind
            .slot_position(host, level, input.inventory, size, slot)?;
        Some(Withdrawal {
            slot,
            position,
            resource,
            stack,
        })
    })?;
    if outputs.is_empty() {
        // Paper checks the source filter even with no destination on its current channel.
        return None;
    }
    let original_holder = host.block_entity(level, withdrawal.position);
    let furnace = original_holder.filter(|holder| {
        matches!(input.kind, InventoryKind::Smelter)
            && size == 3
            && source.owner() == "the game"
            && holder
                .item_slot(host, withdrawal.slot as u32)
                .ok()
                .flatten()
                .as_ref()
                == Some(&withdrawal.stack)
    });
    if furnace.is_none()
        && source.capacity(host, withdrawal.slot, &withdrawal.resource) < withdrawal.stack.count()
    {
        // Keep sources without a verified write-back path in their slots during transfer.
        return distribute(
            host,
            outputs,
            &mut resolve,
            cursor,
            withdrawal.stack,
            |host, output, stack| {
                move_to_first(
                    host,
                    level,
                    input,
                    TransferSource::InPlace(withdrawal.slot),
                    output,
                    stack,
                    &mut permit,
                )
            },
        )
        .0;
    }
    let available = withdrawal.stack.count();
    host.transaction(|host, tx| {
        if source.extract(host, tx, withdrawal.slot, &withdrawal.resource, available) != available {
            return Err(());
        }
        let (next, remainder) = distribute(
            host,
            outputs,
            &mut resolve,
            cursor,
            withdrawal.stack,
            |host, output, stack| {
                move_to_first(
                    host,
                    level,
                    input,
                    TransferSource::Withdrawn(withdrawal.position),
                    output,
                    stack,
                    &mut permit,
                )
            },
        );
        if let Some(remainder) = remainder {
            if remainder.count() == available {
                // Roll back the temporary withdrawal if no shipment was authorized and accepted.
                return Err(());
            }
            let source = level
                .capability(host, &ITEMS, input.inventory, None)
                .ok_or(())?;
            if source.size(host) != size
                || input
                    .kind
                    .slot_position(host, level, input.inventory, size, withdrawal.slot)
                    != Some(withdrawal.position)
                || host.block_entity(level, withdrawal.position) != original_holder
            {
                return Err(());
            }
            let rest = if let Some(holder) = furnace {
                if source.owner() != "the game" {
                    return Err(());
                }
                let slots = [
                    holder.item_slot(host, 0).map_err(|_| ())?,
                    holder.item_slot(host, 1).map_err(|_| ())?,
                    holder.item_slot(host, 2).map_err(|_| ())?,
                ];
                restore_furnace(slots, withdrawal.slot, remainder, |slot, stack| {
                    holder.set_item_slot(host, tx, slot, Some(stack))
                })
                .map_err(|_| ())?
            } else {
                restore_withdrawal(
                    host,
                    tx,
                    &source,
                    input.kind,
                    withdrawal.slot,
                    &withdrawal.resource,
                    remainder.count(),
                    |host, slot, count| {
                        let target = input
                            .kind
                            .slot_position(host, level, input.inventory, size, slot)
                            .ok_or(())?;
                        let other = host.block_entity(level, target).ok_or(())?;
                        let stack = withdrawal.resource.to_stack(count).ok_or(())?;
                        let allowed = permit(host, withdrawal.position, target, &stack);
                        // Reject a stale pair if storage changed during the check.
                        if source.size(host) != size
                            || host.block_entity(level, withdrawal.position) != original_holder
                            || host.block_entity(level, target) != Some(other)
                            || input
                                .kind
                                .slot_position(host, level, input.inventory, size, slot)
                                != Some(target)
                        {
                            return Err(());
                        }
                        Ok(allowed)
                    },
                )?
            };
            if let Some(rest) = rest.filter(|_| !delete_excess_items) {
                overflow(host, rest)?;
            }
        }
        Ok(next)
    })
    .ok()
    .flatten()
}

fn restore_withdrawal(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    source: &mod_api::Capability<dyn mod_api::ResourceHandler<ItemResource>>,
    kind: InventoryKind,
    original: usize,
    resource: &ItemResource,
    mut count: u32,
    mut permit_other_half: impl FnMut(&mut dyn ServerHost, usize, u32) -> Result<bool, ()>,
) -> Result<Option<ItemStack>, ()> {
    let size = source.size(host);
    if original >= size {
        return Err(());
    }
    if source.resource(host, original).is_none() {
        return (source.insert(host, tx, original, resource, count) == count)
            .then_some(None)
            .ok_or(());
    }
    if matches!(
        kind,
        InventoryKind::Ordinary
            | InventoryKind::Hopper
            | InventoryKind::Chest
            | InventoryKind::Shulker
            | InventoryKind::Smelter
            | InventoryKind::Brewer
    ) {
        // Bukkit Inventory.addItem first merges identical stacks, then fills empty slots.
        // A joined chest presents one inventory, but a fallback into its other block
        // is a separate transfer. The original shipment did not authorize that edge.
        let mut other_allowed = None;
        for merge in [true, false] {
            for slot in 0..size {
                let suitable = match source.resource(host, slot) {
                    Some(held) => merge && resource.matches(held.as_stack()),
                    None => !merge,
                };
                if !suitable {
                    continue;
                }
                if matches!(kind, InventoryKind::Chest) && size == 54 && slot / 27 != original / 27
                {
                    if other_allowed.is_none()
                        && source.amount(host, slot) < source.capacity(host, slot, resource)
                    {
                        other_allowed = Some(permit_other_half(host, slot, count)?);
                    }
                    if other_allowed != Some(true) {
                        continue;
                    }
                }
                count -= source.insert(host, tx, slot, resource, count);
                if count == 0 {
                    return Ok(None);
                }
            }
        }
        // A protection denial is not inventory overflow. Keep the original shipment
        // intact if its own half cannot take the remainder, even with deletion enabled.
        if other_allowed == Some(false) {
            return Err(());
        }
    }
    // BlockMenu restoration only writes back to the original slot.
    resource.to_stack(count).map(Some).ok_or(())
}

fn restore_furnace(
    slots: [Option<ItemStack>; 3],
    original: usize,
    mut remainder: ItemStack,
    mut write: impl FnMut(u32, ItemStack) -> Result<bool, BlockEntityItemError>,
) -> Result<Option<ItemStack>, BlockEntityItemError> {
    if slots[original].is_none() {
        return write(original as u32, remainder)?
            .then_some(None)
            .ok_or(BlockEntityItemError::Unavailable);
    }

    // Bukkit inventory insertion sees all physical slots, including fuel and output.
    let resource = ItemResource::of(&remainder);
    for merge in [true, false] {
        for (slot, held) in slots.iter().enumerate() {
            if held.is_some() != merge {
                continue;
            }
            let moved =
                insert_direct_slot(&remainder, &resource, held.clone(), |stack| {
                    match write(slot as u32, stack) {
                        Ok(false) => Err(BlockEntityItemError::Unavailable),
                        result => result,
                    }
                })?;
            let Some(rest) = remainder.shrink(moved) else {
                return Ok(None);
            };
            remainder = rest;
        }
    }
    Ok(Some(remainder))
}

fn distribute<'a, O>(
    host: &mut dyn ServerHost,
    outputs: &'a [O],
    mut resolve: impl FnMut(&mut dyn ServerHost, &'a O) -> Option<&'a Terminal<'a>>,
    cursor: usize,
    mut stack: ItemStack,
    mut deliver: impl FnMut(&mut dyn ServerHost, &Terminal<'_>, &ItemStack) -> u32,
) -> (Option<usize>, Option<ItemStack>) {
    // Paper skips rotation when this channel has shrunk past the saved cursor.
    // Its running index still starts at the old cursor.
    let start = if cursor < outputs.len() { cursor } else { 0 };
    for offset in 0..outputs.len() {
        let index = (start + offset) % outputs.len();
        let Some(output) = resolve(host, &outputs[index]) else {
            continue;
        };
        if !output.accepts(host, &stack) || matches!(output.kind, InventoryKind::Unavailable) {
            continue;
        }
        let moved = deliver(host, output, &stack);
        // Each destination fills its first compatible stack; the next output can receive the remainder.
        if moved == stack.count() {
            return (
                Some((cursor % outputs.len() + offset + 1) % outputs.len()),
                None,
            );
        }
        if moved != 0 {
            stack = stack
                .shrink(moved)
                .expect("a partial shipment leaves items");
        }
    }
    (None, Some(stack))
}

#[cfg(test)]
fn route(
    host: &mut dyn ServerHost,
    level: LevelRef,
    input: &Terminal<'_>,
    outputs: &[Option<Terminal<'_>>],
    cursor: usize,
    permit: impl FnMut(&mut dyn ServerHost, Position, Position, &ItemStack) -> bool,
) -> Option<usize> {
    route_with_overflow(
        host,
        level,
        input,
        outputs,
        |_, output| output.as_ref(),
        cursor,
        false,
        permit,
        |_, _| Err(()),
    )
}

// Paper spreads the same item only among inputs already holding that item.
fn smeltery_slots(
    size: usize,
    mut matching: impl FnMut(usize) -> Option<(u32, u32)>,
) -> Vec<usize> {
    let inputs = crate::factory::SMELTERY_INPUT
        .into_iter()
        .filter(|&slot| slot < size);
    let mut matching_slots: Vec<_> = inputs
        .clone()
        .filter_map(|slot| matching(slot).map(|(count, capacity)| (slot, count, capacity)))
        .collect();
    if matching_slots.is_empty() {
        return inputs.collect();
    }
    // ElectricSmeltery rejects the whole group only if every match is full.
    // Otherwise Smart-Filling must still see a full stack that sorts first.
    if matching_slots
        .iter()
        .all(|&(_, count, capacity)| count >= capacity)
    {
        return Vec::new();
    }
    matching_slots.sort_by_key(|&(_, count, _)| count);
    matching_slots
        .into_iter()
        .map(|(slot, _, _)| slot)
        .collect()
}

// Paper uses its amount-sensitive similarity check here, so only
// existing stacks at least as large as this delivery participate in the sort.
fn pressure_slots(
    size: usize,
    incoming: u32,
    mut matching: impl FnMut(usize) -> Option<u32>,
) -> Vec<usize> {
    let slots = 0..2.min(size);
    let mut preferred: Vec<_> = slots
        .clone()
        .filter_map(|slot| {
            let count = matching(slot)?;
            (count >= incoming).then_some((slot, count))
        })
        .collect();
    if preferred.is_empty() {
        return slots.collect();
    }
    preferred.sort_by_key(|&(_, count)| count);
    preferred.into_iter().map(|(slot, _)| slot).collect()
}

#[derive(Clone, Copy)]
enum TransferSource {
    InPlace(usize),
    Withdrawn(Position),
}

// Paper cargo writes the target inventory directly. Horizon asks the normal
// transfer listeners first, including Slimefun's own hopper rules. Recognize
// only this synchronous pair of callbacks. Other listeners can still veto it.
struct CargoCheck {
    route: (LevelRef, Position, Position),
    item: Option<String>,
    stack: ItemStack,
}

std::thread_local! {
    static CARGO_CHECK: RefCell<Option<CargoCheck>> = const { RefCell::new(None) };
}

struct CargoScope(Option<CargoCheck>);

impl Drop for CargoScope {
    fn drop(&mut self) {
        CARGO_CHECK.set(self.0.take());
    }
}

pub(crate) fn with_cargo_check<T>(
    level: LevelRef,
    source: Position,
    destination: Position,
    item: String,
    stack: &ItemStack,
    check: impl FnOnce() -> T,
) -> T {
    let request = CargoCheck {
        route: (level, source, destination),
        item: Some(item),
        stack: stack.clone(),
    };
    let _scope = CargoScope(CARGO_CHECK.replace(Some(request)));
    check()
}

pub(crate) fn cargo_item_move(
    level: LevelRef,
    source: Position,
    destination: Position,
    item: &str,
) -> bool {
    CARGO_CHECK.with_borrow_mut(|pending| {
        let Some(check) = pending.as_mut() else {
            return false;
        };
        if check.route != (level, source, destination) || check.item.as_deref() != Some(item) {
            return false;
        }
        // The first hook carries just the registry name. Accept a stack
        // callback only after that name has matched, and only once.
        check.item = None;
        true
    })
}

pub(crate) fn cargo_stack_move(
    level: LevelRef,
    source: Position,
    destination: Position,
    stack: &ItemStack,
) -> bool {
    CARGO_CHECK.with_borrow_mut(|pending| {
        pending
            .take_if(|check| {
                check.item.is_none()
                    && check.route == (level, source, destination)
                    && &check.stack == stack
            })
            .is_some()
    })
}

fn move_to_first(
    host: &mut dyn ServerHost,
    level: LevelRef,
    input: &Terminal<'_>,
    origin: TransferSource,
    output: &Terminal<'_>,
    stack: &ItemStack,
    mut permit: impl FnMut(&mut dyn ServerHost, Position, Position, &ItemStack) -> bool,
) -> u32 {
    let source_resource = ItemResource::of(stack);
    host.transaction(|host, tx| {
        let destination = level
            .capability(host, &ITEMS, output.inventory, None)
            .ok_or(())?;
        let size = destination.size(host);
        let (from, in_place) = match origin {
            TransferSource::Withdrawn(position) => (position, None),
            TransferSource::InPlace(source_slot) => {
                let source = level
                    .capability(host, &ITEMS, input.inventory, None)
                    .ok_or(())?;
                let source_size = source.size(host);
                let from = input
                    .kind
                    .slot_position(host, level, input.inventory, source_size, source_slot)
                    .ok_or(())?;
                let shared_inventory = input.inventory == output.inventory
                    || (matches!(
                        (input.kind, output.kind),
                        (InventoryKind::Chest, InventoryKind::Chest)
                    ) && source_size == 54
                        && size == 54
                        && input
                            .kind
                            .slot_position(host, level, input.inventory, source_size, 0)
                            .is_some_and(|first| {
                                output
                                    .kind
                                    .slot_position(host, level, output.inventory, size, 0)
                                    == Some(first)
                            }));
                (from, Some((source, source_slot, shared_inventory)))
            }
        };
        let mut endpoint_allowed = BTreeMap::new();
        let machine_slots = |host: &mut dyn ServerHost| match output.kind {
            InventoryKind::Factory { smeltery: true } => smeltery_slots(size, |slot| {
                let resource = destination.resource(host, slot)?;
                let held = destination.amount(host, slot);
                let current = resource.to_stack(held)?;
                cargo_similar(host, &current, stack, true)
                    .then(|| (held, destination.capacity(host, slot, &resource)))
            }),
            InventoryKind::HeatedPressure => pressure_slots(size, stack.count(), |slot| {
                let resource = destination.resource(host, slot)?;
                let count = destination.amount(host, slot);
                let current = resource.to_stack(count)?;
                cargo_similar(host, &current, stack, true).then_some(count)
            }),
            _ => Vec::new(),
        };
        let preferred = machine_slots(host);
        let mut skipped = Vec::new();
        for slot in preferred
            .iter()
            .copied()
            .chain(output.kind.insert(host, size, stack))
        {
            let direct_ingredient = matches!(output.kind, InventoryKind::Brewer)
                && slot == 3
                && destination.owner() == "the game";
            // Paper has already withdrawn the source when it searches the destination.
            let vacated = in_place
                .as_ref()
                .is_some_and(|(_, source, shared)| *shared && slot == *source);
            let stored = if vacated {
                None
            } else {
                destination.resource(host, slot)
            };
            let mut insert_resource = &source_resource;
            let mut existing = 0;
            let mut offered = stack.count();
            if let Some(held) = &stored {
                existing = destination.amount(host, slot);
                let current = held.to_stack(existing).ok_or(())?;
                if !cargo_similar(host, &current, stack, true) {
                    if input.options.smart_fill {
                        skipped.push(slot);
                    }
                    continue;
                }
                // CargoUtils grows a matching stack up to the material's limit,
                // even if its components permit a taller stack. An empty slot
                // takes the shipment as-is. The handler still enforces lower caps.
                // An unregistered shipment may match by display metadata
                // alone. Paper adds to the resident stack, so the merged units
                // take its ID and components. Only the remainder keeps its own.
                insert_resource = held;
                let limit = host.max_stack_size(held.item()).ok_or(())?;
                offered = offered.min(limit.saturating_sub(existing));
                if offered == 0
                    || (!direct_ingredient
                        && existing >= destination.capacity(host, slot, insert_resource))
                {
                    if input.options.smart_fill {
                        return Ok(0);
                    }
                    continue;
                }
            }
            let to = output
                .kind
                .slot_position(host, level, output.inventory, size, slot)
                .ok_or(())?;
            if !*endpoint_allowed.entry(to).or_insert_with(|| {
                if matches!(output.kind, InventoryKind::Brewer)
                    || matches!(
                        (input.kind, output.kind),
                        (InventoryKind::Hopper, InventoryKind::Factory { .. })
                    )
                {
                    with_cargo_check(level, from, to, stack.item().id(host), stack, || {
                        permit(host, from, to, stack)
                    })
                } else {
                    permit(host, from, to, stack)
                }
            }) {
                continue;
            }
            // An in-place source has not yet been withdrawn. A partial delivery
            // must not debit a changed stack just because it still covers the
            // smaller amount the destination can accept.
            if let Some((source, slot, _)) = &in_place
                && (source.amount(host, *slot) != stack.count()
                    || source.resource(host, *slot).as_ref() != Some(&source_resource))
            {
                return Err(());
            }
            // A transfer listener may have changed the space we just measured.
            if !vacated
                && (destination.amount(host, slot) != existing
                    || (stored.is_some() && destination.resource(host, slot) != stored))
            {
                return Err(());
            }
            // Another slot can change which input the machine reserves, or
            // become the first Smart-Filling match while permission is checked.
            if (!preferred.is_empty() && machine_slots(host) != preferred)
                || skipped.iter().any(|&prior| {
                    destination
                        .resource(host, prior)
                        .and_then(|held| held.to_stack(destination.amount(host, prior)))
                        .is_none_or(|current| cargo_similar(host, &current, stack, true))
                })
            {
                return Err(());
            }
            if vacated && let Some((source, source_slot, _)) = &in_place {
                let source_slot = *source_slot;
                let amount = stack.count();
                if destination.capacity(host, slot, &source_resource) < amount {
                    continue;
                }
                // This slot aliases the source, including opposite halves of a double chest.
                // Withdraw and replace it in the same transaction before trying another output.
                if source.extract(host, tx, source_slot, &source_resource, amount) != amount
                    || destination.insert(host, tx, slot, &source_resource, amount) != amount
                {
                    return Err(());
                }
                return Ok(amount);
            }
            let moved = if direct_ingredient {
                // Paper writes the brewer's inventory directly. ITEMS follows hopper rules
                // and rejects non-reagents even though Paper cargo sends them to this slot.
                let brewer = host.block_entity(level, to).ok_or(())?;
                let held = brewer.item_slot(host, 3).map_err(|_| ())?;
                let incoming = source_resource.to_stack(offered).ok_or(())?;
                insert_direct_slot(&incoming, insert_resource, held, |replacement| {
                    brewer.set_item_slot(host, tx, 3, Some(replacement))
                })
                .map_err(|_| ())?
            } else {
                destination.insert(host, tx, slot, insert_resource, offered)
            };
            if moved == 0 {
                // A brewer has no other ingredient slot. A full matching stack
                // leaves the delivery available to the next destination.
                if direct_ingredient {
                    return Ok(0);
                }
                continue;
            }
            return if in_place.as_ref().is_none_or(|(source, slot, _)| {
                source.extract(host, tx, *slot, &source_resource, moved) == moved
            }) {
                Ok(moved)
            } else {
                Err(())
            };
        }
        Ok(0)
    })
    .unwrap_or(0)
}

fn insert_direct_slot(
    incoming: &ItemStack,
    resource: &ItemResource,
    held: Option<ItemStack>,
    mut write: impl FnMut(ItemStack) -> Result<bool, BlockEntityItemError>,
) -> Result<u32, BlockEntityItemError> {
    if held.as_ref().is_some_and(|held| !resource.matches(held)) {
        return Ok(0);
    }
    let existing = held.as_ref().map_or(0, ItemStack::count);
    let mut replacement = held.unwrap_or_else(|| incoming.clone());
    let mut proposed = existing.saturating_add(incoming.count());
    while proposed > existing {
        replacement
            .set_count(proposed)
            .expect("room above the existing count");
        // The API validates item components and their limit before checking the holder.
        proposed = match write(replacement.clone()) {
            Ok(true) => return Ok(proposed - existing),
            Ok(false) => return Ok(0),
            Err(BlockEntityItemError::StackRejected(StackWriteError::CountExceeded {
                maximum,
            })) if maximum < proposed => maximum,
            Err(BlockEntityItemError::StackTooLarge { limit, .. }) if limit < proposed => limit,
            Err(error) => return Err(error),
        };
    }
    Ok(0)
}

#[cfg(test)]
#[path = "cargo_return_tests.rs"]
mod return_tests;

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::network_runtime::{
        CargoDispatch, Discovery, NETWORK_STATE, Nodes, Order, SavedNetworkNodes, imported,
        write_marker,
    };
    use mod_api::{
        Identifier, SavedBlock, SavedBlockReadError,
        prelude::{BlockEntitiesHost, ItemsHost},
        testing::FakeHost,
    };

    #[test]
    fn paper_control_text_limits_wrappers_to_list_entries_and_keeps_item_comparisons() {
        let wrapped = Tag::compound([("", Tag::String("A".into()))]);
        assert_eq!(paper_control_text(&wrapped), None);
        let label = |extra| Tag::compound([("text", Tag::String("".into())), ("extra", extra)]);
        let mixed = label(Tag::List(vec![
            wrapped,
            Tag::compound([("text", Tag::String("B".into()))]),
        ]));
        assert_eq!(paper_control_text(&mixed).as_deref(), Some("AB"));
        assert_eq!(paper_control_text(&label(Tag::String("A".into()))), None);
        for field in ["click_event", "hover_event", "insertion", "font", ""] {
            let foreign = label(Tag::List(vec![Tag::compound([
                ("text", Tag::String("AB".into())),
                (field, Tag::String("unrelated".into())),
            ])]));
            assert_eq!(paper_text(&foreign).as_deref(), Some("AB"));
            assert_eq!(paper_control_text(&foreign), None);
        }
        let mut deep = Tag::String("AB".into());
        for _ in 0..8 {
            deep = Tag::List(vec![deep]);
        }
        assert_eq!(paper_text(&deep).as_deref(), Some("AB"));
        assert_eq!(paper_control_text(&deep), None);
    }

    #[test]
    fn planned_cargo_reads_the_producers_result_after_the_next_running_tick_starts() {
        let (mut host, item, mut input, outputs) = round_robin_fixture();
        let output = outputs[0].as_ref().unwrap();
        let level = host.level.level();
        let dimension = "minecraft:overworld";
        let root = [-1, 70, 0];
        let manager_pos = (dimension, root);
        let (node, mut data) = imported("CARGO_NODE_INPUT", &toml::Table::new()).unwrap();
        let (output_node, _) = imported("CARGO_NODE_OUTPUT", &toml::Table::new()).unwrap();
        let active = BTreeMap::from([(input.pos, (&node, 0)), (output.pos, (&output_node, 0))]);
        let positions = (&[input.pos][..], &[output.pos][..]);
        let mut networks = Networks::default();
        host.level.block_entity(root);
        let manager = host.block_entity(level, root).unwrap();
        input.kind = InventoryKind::Factory { smeltery: false };
        host.level.block_entity(input.inventory).with_items(4);

        networks.begin_tick(Some(10));
        let plan = plan(&mut host, level, &active, &BTreeMap::new(), positions, 0);
        networks.cargo_dispatches.insert(
            dimension.into(),
            vec![CargoDispatch {
                tick: 10,
                level,
                root,
                manager,
                round: 10,
                plan,
            }],
        );
        assert!(networks.take_ready_cargo(dimension).is_empty());

        // After cargo planning, the producer completes this round and the input
        // node is reconfigured. The old plan retains its channel.
        data.cargo.as_mut().unwrap().channel = 1;
        write_marker(&mut host, input.pos, data).unwrap();
        let mut completed = ItemStack::new(item, 1).unwrap();
        completed
            .set_components(Compound::from([(
                "minecraft:lore".into(),
                Tag::List(vec![Tag::String("原有说明".into())]),
            )]))
            .unwrap();
        host.level.block_entity(input.inventory).items.as_mut().unwrap().slots[2] =
            Some(completed.clone());

        networks.begin_tick(None);
        assert!(networks.take_ready_cargo(dimension).is_empty());
        assert_eq!(cargo_test_count(&host, output.inventory), 0);

        networks.begin_tick(Some(12));
        let mut ready = networks.take_ready_cargo(dimension).into_iter();
        let dispatch = ready.next().unwrap();
        assert!(ready.next().is_none());
        let (source, channel) = &dispatch.plan.inputs[0];
        assert_eq!((source.pos, *channel), (input.pos, 0));
        assert_eq!(node.cargo_settings(&mut host, level, input.pos).channel, 1);
        assert_eq!(dispatch.plan.outputs[&0][0].pos, output.pos);
        route(&mut host, level, &input, &outputs[..1], 0, |_, from, to, stack| {
            assert_eq!((from, to, stack), (input.inventory, output.inventory, &completed));
            true
        });
        let received = &host
            .level
            .block_entity_at(output.inventory)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots[0];
        assert_eq!(received.as_ref(), Some(&completed));
        assert!(networks.take_ready_cargo(dimension).is_empty());

        host.level.remove_block_entity(output.pos);
        let networks = Mutex::new(networks);
        assert!(
            terminal(
                &mut host,
                level,
                &dispatch.plan.outputs[&0][0],
                &networks,
                manager_pos,
            )
            .is_none()
        );
    }

    const SOURCE: Position = [-1, 70, 2];
    const PREFERRED: Position = [2, 70, -1];
    const FALLBACK: Position = [3, 70, 2];

    #[derive(Clone, Copy, PartialEq)]
    enum Change {
        StayUnloaded,
        Load,
        Reload,
        Replace,
        MissingMarker,
        DifferentNode,
        NewChannel,
        MovedManager,
        ReplacedManager,
        DamagedManager,
    }

    // Resolve the actual queued terminals with live markers and cached facings,
    // then use the fake game's transactional inventories for the transfer.
    fn dispatch_after_load(changed: Position, change: Change) -> [u32; 3] {
        let cold = matches!(
            change,
            Change::StayUnloaded | Change::Load | Change::MissingMarker
        );
        const ROOT: Position = [1, 70, 1];
        const DIM: &str = "minecraft:overworld";
        const INVENTORIES: [Position; 3] = [[-2, 70, 2], [2, 70, -2], [3, 70, 3]];
        let mut host = crate::tests::click_world();
        let level = host.game.level.level();
        host.blocks = &[
            (ROOT, "minecraft:player_head"),
            (SOURCE, "minecraft:player_wall_head"),
            (PREFERRED, "minecraft:player_wall_head"),
            (FALLBACK, "minecraft:player_wall_head"),
            (INVENTORIES[0], "minecraft:chest"),
            (INVENTORIES[1], "minecraft:chest"),
            (INVENTORIES[2], "minecraft:chest"),
        ];
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let mut nodes = Nodes::from([(ROOT, device("CARGO_MANAGER").0)]);
        host.game.level.block_entity(ROOT);
        host.devices.insert(ROOT, mod_api::Attachments::default());
        write_marker(&mut host, ROOT, device("CARGO_MANAGER").1).unwrap();
        for (pos, inventory) in [SOURCE, PREFERRED, FALLBACK].into_iter().zip(INVENTORIES) {
            let (node, marker) = device(if pos == SOURCE {
                "CARGO_NODE_INPUT"
            } else {
                "CARGO_NODE_OUTPUT"
            });
            nodes.insert(pos, node);
            host.devices.insert(pos, mod_api::Attachments::default());
            host.game.level.block_entity(pos);
            host.game.level.block_entity(inventory).with_items(1);
            write_marker(&mut host, pos, marker).unwrap();
        }
        let active = nodes.iter().map(|(&pos, node)| (pos, (node, 0))).collect();
        let mut networks = Networks::default();
        let graph = networks.discoveries.entry(DIM.into()).or_default();
        assert_eq!(graph.discover(&active, 200, |_| true).len(), 1);
        for (pos, inventory) in [SOURCE, PREFERRED, FALLBACK].into_iter().zip(INVENTORIES) {
            let block = host.block_entity(level, pos).unwrap();
            graph
                .cargo_target(ROOT, pos, block, || Some(inventory))
                .unwrap();
        }
        let mut cold_channels = BTreeMap::new();
        if cold {
            host.game.level.remove_block_entity(changed);
            cold_channels.insert(changed, 0);
        }
        let plan = plan(
            &mut host,
            level,
            &active,
            &cold_channels,
            (&[SOURCE], &[PREFERRED, FALLBACK]),
            0,
        );
        networks.cargo_dispatches.insert(
            DIM.into(),
            vec![CargoDispatch {
                tick: 1,
                level,
                root: ROOT,
                manager: host.block_entity(level, ROOT).unwrap(),
                round: 1,
                plan,
            }],
        );
        if !cold {
            host.game.level.remove_block_entity(changed);
        }
        if change != Change::StayUnloaded {
            host.game.level.block_entity(changed);
            networks.invalidate_saved_network_column(
                DIM,
                [changed[0].div_euclid(16), changed[2].div_euclid(16)],
            );
        }
        if change == Change::MissingMarker {
            host.devices.remove(&changed);
        }
        if change == Change::DifferentNode {
            write_marker(&mut host, changed, device("CARGO_NODE_INPUT").1).unwrap();
        }
        if change == Change::NewChannel {
            let mut marker = device(&nodes[&changed].id).1;
            marker.cargo.as_mut().unwrap().channel = 7;
            write_marker(&mut host, changed, marker).unwrap();
        }
        if change == Change::Replace {
            host.devices
                .insert(changed, mod_api::Attachments::default());
            let (node, data) = device(&nodes[&changed].id);
            networks.levels.insert(DIM.into(), nodes.into());
            networks
                .register(
                    &mut host,
                    level,
                    changed,
                    node,
                    data,
                    crate::network_runtime::Registration::Placement,
                )
                .unwrap();
            let block = host.block_entity(level, changed).unwrap();
            networks
                .discoveries
                .get_mut(DIM)
                .unwrap()
                .cargo_target(ROOT, changed, block, || Some(INVENTORIES[1]))
                .unwrap();
        }
        let item = item_key(&host, "minecraft:stick").unwrap();
        stock_cargo_slot(
            &mut host.game,
            INVENTORIES[0],
            ItemStack::new(item, 5).unwrap(),
        );
        networks.begin_tick(Some(2));
        match change {
            Change::DamagedManager => {
                host.devices.remove(&ROOT);
            }
            Change::MovedManager => {
                let moved = [ROOT[0] + 1, ROOT[1], ROOT[2]];
                host.game.level.remove_block_entity(ROOT);
                host.game.level.block_entity(moved);
                let marker = host.devices.remove(&ROOT).unwrap();
                host.devices.insert(moved, marker);
            }
            Change::ReplacedManager => {
                host.game.level.remove_block_entity(ROOT);
                host.game.level.block_entity(ROOT);
            }
            _ => {}
        }
        let mut ready = networks.take_ready_cargo(DIM);
        assert!(networks.cargo_dispatches.is_empty());
        assert_eq!(ready.len(), 1);
        let dispatch = ready.pop().unwrap();
        let networks = Mutex::new(networks);
        // Use the production manager check and the same working inventory
        // transfer for both the live control and the stale manager cases.
        if !dispatch.is_current(&networks, &mut host, level, DIM) {
            return INVENTORIES.map(|pos| cargo_test_count(&host.game, pos));
        }
        let plan = dispatch.plan;
        for (planned, channel) in plan.inputs {
            let Some(input) = terminal(&mut host, level, &planned, &networks, (DIM, ROOT)) else {
                continue;
            };
            let outputs = plan.outputs[&channel]
                .iter()
                .map(|out| terminal(&mut host, level, out, &networks, (DIM, ROOT)))
                .collect::<Vec<_>>();
            route(&mut host.game, level, &input, &outputs, 0, |_, _, _, _| {
                true
            });
        }
        INVENTORIES.map(|pos| cargo_test_count(&host.game, pos))
    }

    #[test]
    fn cargo_uses_the_input_loaded_between_planning_and_delivery() {
        assert_eq!(dispatch_after_load(SOURCE, Change::StayUnloaded), [5, 0, 0]);
        assert_eq!(dispatch_after_load(SOURCE, Change::Load), [0, 5, 0]);
    }

    #[test]
    fn cargo_uses_the_first_output_loaded_before_delivery() {
        assert_eq!(
            dispatch_after_load(PREFERRED, Change::StayUnloaded),
            [0, 0, 5]
        );
        assert_eq!(
            dispatch_after_load(PREFERRED, Change::MissingMarker),
            [0, 0, 5]
        );
        assert_eq!(dispatch_after_load(PREFERRED, Change::Load), [0, 5, 0]);
    }

    #[test]
    fn cargo_rebinds_a_reloaded_output_but_not_a_new_placement() {
        assert_eq!(
            dispatch_after_load(PREFERRED, Change::DifferentNode),
            [0, 0, 5]
        );
        assert_eq!(dispatch_after_load(PREFERRED, Change::Replace), [0, 0, 5]);
        assert_eq!(dispatch_after_load(PREFERRED, Change::Reload), [0, 5, 0]);
    }

    #[test]
    fn cargo_uses_the_queued_channel_across_a_terminal_reload() {
        assert_eq!(dispatch_after_load(SOURCE, Change::NewChannel), [0, 5, 0]);
        assert_eq!(
            dispatch_after_load(PREFERRED, Change::NewChannel),
            [0, 5, 0]
        );
    }

    #[test]
    fn cargo_cancels_pending_delivery_if_the_original_manager_is_gone() {
        assert_eq!(dispatch_after_load(PREFERRED, Change::Reload), [0, 5, 0]);
        for change in [
            Change::DamagedManager,
            Change::MovedManager,
            Change::ReplacedManager,
        ] {
            assert_eq!(dispatch_after_load(PREFERRED, change), [5, 0, 0]);
        }
    }

    #[test]
    fn a_cold_cargo_relay_bridges_live_terminals_and_a_vanilla_head_breaks_the_route() {
        let root = [10, 70, -1];
        let input = [10, 71, -1];
        let output = [34, 70, -1];
        let relays = [[16, 70, -1], [22, 70, -1], [28, 70, -1]];
        let middle = relays[1];
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let (relay, marker) = device("CARGO_NODE");
        let marker = (NETWORK_STATE.codec.as_ref().unwrap().encode)(&marker).unwrap();
        let mut nodes = Nodes::from([
            (root, device("CARGO_MANAGER").0),
            (input, device("CARGO_NODE_INPUT").0),
            (output, device("CARGO_NODE_OUTPUT_ADVANCED").0),
        ]);
        nodes.extend(relays.map(|pos| (pos, relay.clone())));
        let live = BTreeMap::from([
            (root, (&nodes[&root], 0)),
            (input, (&nodes[&input], 0)),
            (output, (&nodes[&output], 0)),
        ]);
        let mut warm = live.clone();
        warm.extend(relays.map(|pos| (pos, (&nodes[&pos], 0))));
        let attached = |graph: &mut Discovery, topology: &BTreeMap<Position, (&Node, u32)>| {
            let groups = graph.discover(topology, 4000, |pos| nodes.contains_key(&pos));
            graph.ordered_members(root, Order::CargoOutput, &groups[0].2)
        };
        let snapshot = |attachment| {
            Some(SavedBlock {
                block: "minecraft:player_head".into(),
                attachment,
            })
        };
        let cargo = |component| component == Component::CargoConnector;
        let mut running = SavedNetworkNodes::default();
        running.connect(
            &nodes,
            &mut warm,
            0,
            cargo,
            |_| true,
            |_| panic!("live relay read from disk"),
        );
        let mut still_warm = live.clone();
        running.connect(
            &nodes,
            &mut still_warm,
            0,
            cargo,
            |_| false,
            |_| panic!("witnessed relay read from disk"),
        );
        assert_eq!(attached(&mut Discovery::default(), &still_warm), [output]);

        let mut restarted = SavedNetworkNodes::default();
        let mut graph = Discovery::default();
        let mut connected = live.clone();
        restarted.connect(&nodes, &mut connected, 4, cargo, |_| false, |pos| {
            if pos == middle {
                Err(SavedBlockReadError::ReadFailed)
            } else {
                Ok(snapshot(Some(marker.clone())))
            }
        });
        assert!(attached(&mut graph, &connected).is_empty());
        restarted.connect(&nodes, &mut connected, 4, cargo, |_| false, |pos| {
            assert_eq!(pos, middle);
            Err(SavedBlockReadError::Busy)
        });
        assert!(attached(&mut graph, &connected).is_empty());
        restarted.connect(&nodes, &mut connected, 4, cargo, |_| false, |pos| {
            assert_eq!(pos, middle);
            Ok(snapshot(Some(marker.clone())))
        });
        assert_eq!(attached(&mut graph, &connected), [output]);
        assert!(relays.iter().all(|pos| !live.contains_key(pos)));

        restarted.forget_column([1, -1]);
        let mut replaced = live.clone();
        restarted.connect(&nodes, &mut replaced, 4, cargo, |_| false, |pos| {
            Ok(snapshot((pos != middle).then(|| marker.clone())))
        });
        assert!(!replaced.contains_key(&middle));
        assert!(attached(&mut graph, &replaced).is_empty());
    }

    #[test]
    fn cargo_keeps_the_last_live_channel_only_until_a_cold_read_completes() {
        use crate::network_runtime::network_saved_nodes::cargo_member;

        let (mut host, stone, _, mut outputs) = round_robin_fixture();
        let level = host.level.level();
        let root = [14, 70, 0];
        // World UUID 0 puts these three positions in buckets 5, 7 and 9.
        let [first, middle, last] = [10, 18, 12].map(|x| [x, 70, 0]);
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let mut nodes = Nodes::from([(root, device("CARGO_MANAGER").0)]);
        for (pos, output) in [first, middle, last].into_iter().zip(&mut outputs) {
            output.as_mut().unwrap().pos = pos;
            nodes.insert(pos, device("CARGO_NODE_OUTPUT").0);
            host.level.block_entity(pos);
        }
        let mut live: BTreeMap<_, _> = nodes.iter().map(|(&pos, node)| (pos, (node, 0))).collect();
        let mut cache = SavedNetworkNodes::default();
        let mut graph = Discovery::default();
        cache.connect(&nodes, &mut live, 0, cargo_member, |_| true, |_| panic!());
        cache.observe_channels([(first, 0), (middle, 0), (last, 0)]);
        let groups = graph.discover(&live, 200, |_| true);
        assert_eq!(
            graph.ordered_members(root, Order::CargoOutput, &groups[0].2),
            [first, middle, last]
        );
        // Replacing another head in the same column cannot invalidate
        // the observed terminal just before its chunk is unloaded.
        cache.forget([middle[0], middle[1] + 1, middle[2]]);
        live.remove(&middle);
        let loaded = |pos| pos != middle;
        for budget in [0, 1] {
            let mut connected = live.clone();
            let cold = cache.connect(&nodes, &mut connected, budget, cargo_member, loaded, |_| {
                assert_eq!(budget, 1);
                Err(SavedBlockReadError::Busy)
            });
            let groups = graph.discover(&connected, 200, |_| true);
            let order = graph.ordered_members(root, Order::CargoOutput, &groups[0].2);
            let plan = plan(&mut host, level, &connected, &cold, (&[], &order), 0);
            let destinations = &plan.outputs[&0];
            // Dropping the middle position would wrap cursor 2 to the first chest.
            let mut delivered = None;
            let (next, rest) = distribute(
                &mut host,
                destinations,
                |_, node| {
                    node.block?;
                    outputs
                        .iter()
                        .flatten()
                        .find(|output| output.pos == node.pos)
                },
                2,
                ItemStack::of(stone),
                |_, output, stack| {
                    delivered = Some(output.pos);
                    stack.count()
                },
            );
            assert_eq!(delivered, Some(last));
            assert_eq!(next, Some(0));
            assert!(rest.is_none());
            assert_eq!(destinations[1].pos, middle);
            assert!(destinations[1].block.is_none());
        }
        let saved = |id, channel| {
            let mut data = device(id).1;
            data.cargo.as_mut().unwrap().channel = channel;
            Some(SavedBlock {
                block: "minecraft:player_wall_head".into(),
                attachment: Some((NETWORK_STATE.codec.as_ref().unwrap().encode)(&data).unwrap()),
            })
        };
        let mut connected = live.clone();
        let cold = cache.connect(&nodes, &mut connected, 1, cargo_member, loaded, |_| {
            Ok(saved("CARGO_NODE_OUTPUT", 7))
        });
        assert_eq!(cold[&middle], 7);
        for invalid in [
            Ok(None),
            Ok(saved("CARGO_NODE_INPUT", 3)),
            Err(SavedBlockReadError::ReadFailed),
        ] {
            cache.forget_column([1, 0]);
            cache.observe_channels([(middle, 9)]);
            let mut connected = live.clone();
            let cold = cache.connect(
                &nodes,
                &mut connected,
                0,
                cargo_member,
                loaded,
                |_| panic!(),
            );
            assert_eq!(cold[&middle], 9);
            let mut connected = live.clone();
            let cold = cache.connect(&nodes, &mut connected, 1, cargo_member, loaded, |_| {
                invalid.clone()
            });
            assert!(!connected.contains_key(&middle));
            assert!(cold.is_empty());
            cache.connect(
                &nodes,
                &mut connected,
                0,
                cargo_member,
                loaded,
                |_| panic!(),
            );
            assert!(!connected.contains_key(&middle));
        }
    }

    #[test]
    fn cold_cargo_terminals_keep_their_channel_and_turn_without_moving_items() {
        use crate::network_runtime::network_saved_nodes::cargo_member;
        let (mut host, item, input, mut outputs) = round_robin_fixture();
        let level = host.level.level();
        let root = [14, 70, 0];
        let cold_input = [16, 70, 0];
        let cold_output = [17, 70, 0];
        let other = [18, 70, 0];
        let first = outputs[0].as_ref().unwrap().pos;
        let last = outputs[2].as_ref().unwrap().pos;
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let nodes = Nodes::from([
            (root, device("CARGO_MANAGER").0),
            (input.pos, device("CARGO_NODE_INPUT").0),
            (first, device("CARGO_NODE_OUTPUT").0),
            (last, device("CARGO_NODE_OUTPUT").0),
            (cold_input, device("CARGO_NODE_INPUT").0),
            (cold_output, device("CARGO_NODE_OUTPUT_ADVANCED").0),
            (other, device("CARGO_NODE_OUTPUT").0),
        ]);
        let live: BTreeMap<_, _> = [root, input.pos, first, last]
            .map(|pos| (pos, (&nodes[&pos], 0)))
            .into_iter()
            .collect();
        let saved = |pos: Position, channel| {
            let mut marker = device(&nodes[&pos].id).1;
            marker.cargo.as_mut().unwrap().channel = channel;
            Some(SavedBlock {
                block: "minecraft:player_wall_head".into(),
                attachment: Some((NETWORK_STATE.codec.as_ref().unwrap().encode)(&marker).unwrap()),
            })
        };
        let loaded = |pos: Position| pos[0] < 16;
        let mut cache = SavedNetworkNodes::default();
        let mut connected = live.clone();
        let cold = cache.connect(&nodes, &mut connected, 3, cargo_member, loaded, |pos| {
            Ok(saved(pos, if pos == other { 7 } else { 0 }))
        });
        assert_eq!(
            cold,
            BTreeMap::from([(cold_input, 0), (cold_output, 0), (other, 7)])
        );
        let mut cached = live.clone();
        assert_eq!(
            cache.connect(&nodes, &mut cached, 0, cargo_member, loaded, |_| panic!()),
            cold
        );
        let mut graph = Discovery::default();
        let groups = graph.discover(&cached, 500, |_| true);
        let members = &groups[0].2;
        assert_eq!(
            graph.ordered_members(root, Order::CargoInput, members),
            [cold_input]
        );
        assert_eq!(
            graph
                .ordered_members(root, Order::CargoOutput, members)
                .len(),
            2
        );
        assert!(!graph.cargo_due(root, 1));
        assert!(graph.cargo_due(root, 1));

        // Freeze a known Paper order. Removing the unloaded middle output would
        // move cursor 2 past the list and deliver to the first chest instead.
        let plan = plan(
            &mut host,
            level,
            &cached,
            &cold,
            (&[input.pos, cold_input], &[first, cold_output, other, last]),
            0,
        );
        assert_eq!(plan.inputs.len(), 2);
        assert!(
            plan.inputs
                .iter()
                .any(|(node, _)| node.pos == input.pos && node.block.is_some())
        );
        assert!(
            plan.inputs
                .iter()
                .any(|(node, _)| node.pos == cold_input && node.block.is_none())
        );
        assert_eq!(plan.outputs[&7][0].pos, other);
        let planned = &plan.outputs[&0];
        assert_eq!(planned.len(), 3);
        assert_eq!(planned[1].pos, cold_output);
        assert!(planned[1].block.is_none());
        host.level.block_entity(cold_output);
        let networks = Mutex::new(Networks::default());
        assert!(terminal(&mut host, level, &planned[1], &networks, ("world", root)).is_none());
        let destinations: Vec<_> = planned
            .iter()
            .zip(&mut outputs)
            .map(|(node, output)| node.block.and_then(|_| output.take()))
            .collect();
        host.level
            .block_entity(input.inventory)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = Some(ItemStack::of(item));
        assert_eq!(
            route(&mut host, level, &input, &destinations, 2, |_, _, _, _| {
                true
            }),
            Some(0)
        );
        assert_eq!(cargo_test_count(&host, first), 0);
        assert_eq!(cargo_test_count(&host, last), 1);

        // A live menu edit and a replacement invalidate the previous cold witness.
        assert!(
            cache
                .connect(&nodes, &mut cached, 0, cargo_member, |_| true, |_| panic!())
                .is_empty()
        );
        let mut changed = live.clone();
        let next = cache.connect(&nodes, &mut changed, 3, cargo_member, loaded, |pos| {
            Ok(saved(pos, 9))
        });
        assert_eq!(next[&cold_output], 9);
        cache.forget_column([1, 0]);
        let mut replaced = live;
        let current = cache.connect(&nodes, &mut replaced, 3, cargo_member, loaded, |pos| {
            if pos == cold_output {
                Ok(saved(cold_input, 7))
            } else {
                Ok(None)
            }
        });
        assert!(current.is_empty());
        assert!(!replaced.contains_key(&cold_output));
    }

    #[test]
    fn cargo_terminal_placement_requires_air_at_the_resolved_position() {
        let clicked = [10, 70, 5];
        assert!(!cargo_terminal_can_replace(
            clicked,
            clicked,
            Some("minecraft:short_grass")
        ));
        assert!(!cargo_terminal_can_replace(
            [10, 71, 5],
            clicked,
            Some("minecraft:air")
        ));
        for air in ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"] {
            assert!(cargo_terminal_can_replace([11, 70, 5], clicked, Some(air)));
        }
    }

    fn restored_filter(host: &dyn ServerHost, stack: &ItemStack) -> Filter {
        let mut settings = CargoSettings::legacy(0, false);
        settings.lore = true;
        settings.imported_paper = true;
        settings
            .filters
            .insert(FILTER_SLOTS[0], stack.to_nbt(host).unwrap());
        Filter::new(host, &CargoSettings::load(&settings.save()).unwrap()).unwrap()
    }

    #[test]
    fn cargo_rejects_an_unreadable_filter_instead_of_matching_a_plain_item() {
        let (host, stone, _, _) = round_robin_fixture();
        let mut sample = ItemStack::of(stone).to_nbt(&host).unwrap();
        sample.insert("components".into(), Tag::List(Vec::new()));
        for blacklist in [true, false] {
            let mut settings = CargoSettings::legacy(0, blacklist);
            settings.filters.insert(19, sample.clone());
            assert!(Filter::new(&host, &settings).is_none());
            settings
                .filters
                .insert(19, ItemStack::of(stone).to_nbt(&host).unwrap());
            let filter = Filter::new(&host, &settings).unwrap();
            assert_eq!(filter.accepts(&host, &ItemStack::of(stone)), !blacklist);
        }
    }

    #[test]
    fn paper_cargo_uses_channel_zero_for_missing_or_nonnumeric_frequency() {
        let channel = |metadata: &toml::Table| {
            CargoSettings::from_paper(metadata, false).map(|settings| settings.channel)
        };
        assert_eq!(channel(&toml::Table::new()), Ok(0));
        for (frequency, expected) in [
            ("", Ok(0)),
            ("broken", Ok(0)),
            ("-1", Ok(0)),
            ("+2", Ok(0)),
            ("０", Ok(0)),
            ("03", Ok(3)),
            ("16", Ok(16)),
            ("17", Ok(16)),
            ("0256", Ok(16)),
            ("2147483647", Ok(16)),
            ("2147483648", Err("Invalid Paper cargo frequency.")),
            ("99999999999", Err("Invalid Paper cargo frequency.")),
        ] {
            let metadata = toml::Table::from_iter([("frequency".into(), frequency.into())]);
            assert_eq!(channel(&metadata), expected, "{frequency:?}");
        }
        assert_eq!(channel(&"frequency = 1".parse().unwrap()), Ok(0));
    }

    fn round_robin_fixture<'a>() -> (FakeHost, ItemKey, Terminal<'a>, [Option<Terminal<'a>>; 3]) {
        cargo_fixture(&[])
    }

    fn cargo_fixture<'a>(
        extra: &[&str],
    ) -> (FakeHost, ItemKey, Terminal<'a>, [Option<Terminal<'a>>; 3]) {
        let mut host = FakeHost::new();
        let material = Identifier::parse("minecraft:stone").unwrap();
        let dirt = Identifier::parse("minecraft:dirt").unwrap();
        host.registries
            .resolve_items(
                [material.clone(), dirt]
                    .into_iter()
                    .chain(extra.iter().map(|id| Identifier::parse(id).unwrap())),
            )
            .unwrap();
        let item = host.item_key(&material).unwrap();
        let mut terminal = |x| {
            let pos = [x, 70, 0];
            host.level.block_entity(pos).with_items(1);
            Terminal {
                pos,
                inventory: pos,
                kind: InventoryKind::Ordinary,
                options: CargoSettings::legacy(0, true),
                filter: None,
            }
        };
        let input = terminal(0);
        let outputs = [1, 2, 3].map(|x| Some(terminal(x)));
        (host, item, input, outputs)
    }

    fn cargo_test_slot(host: &FakeHost, pos: Position) -> Option<&ItemStack> {
        host.level
            .block_entity_at(pos)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots[0]
            .as_ref()
    }

    fn cargo_test_count(host: &FakeHost, pos: Position) -> u32 {
        cargo_test_slot(host, pos).map_or(0, ItemStack::count)
    }

    fn stock_cargo_slot(host: &mut FakeHost, pos: Position, stack: ItemStack) {
        host.level.block_entity(pos).items.as_mut().unwrap().slots[0] = Some(stack);
    }

    fn overlapping_cargo_routes<'a>(
        host: &mut FakeHost,
        networks: &'a Mutex<Networks>,
        shared_input: bool,
    ) -> [(Terminal<'a>, [Option<Terminal<'a>>; 1]); 2] {
        let dimension = "minecraft:overworld";
        let level = host.level.level();
        let device = |id| imported(id, &toml::Table::new()).unwrap().0;
        let manager = device("CARGO_MANAGER");
        let input = device("CARGO_NODE_INPUT");
        let output = device("CARGO_NODE_OUTPUT_ADVANCED");
        let (middle, side) = if shared_input {
            (&input, &output)
        } else {
            (&output, &input)
        };
        // The two managers are out of each other's range. Each sees the same
        // terminal six blocks away and its own terminal one block above it.
        let active = BTreeMap::from([
            ([0, 70, 0], (&manager, 0)),
            ([12, 70, 0], (&manager, 0)),
            ([6, 70, 0], (middle, 0)),
            ([0, 71, 0], (side, 0)),
            ([12, 71, 0], (side, 0)),
        ]);
        let mut state = networks.lock().unwrap();
        let graph = state.discoveries.entry(dimension.into()).or_default();
        let groups = graph.discover(&active, 200, |_| true);
        assert_eq!(groups.len(), 2);
        [0, 1].map(|index| {
            let (root, _, members) = &groups[index];
            let mut attach = |order| {
                let positions = graph.ordered_members(*root, order, members);
                assert_eq!(positions.len(), 1);
                let pos = positions[0];
                let inventory = [pos[0], pos[1], 1];
                host.level.block_entity(pos);
                host.level.block_entity(inventory).with_items(1);
                Terminal {
                    pos,
                    inventory,
                    kind: InventoryKind::Chest,
                    options: CargoSettings::legacy(0, true),
                    filter: Some(FilterSource {
                        networks,
                        network: (dimension, *root),
                        block: host.block_entity(level, pos).unwrap(),
                    }),
                }
            };
            (
                attach(Order::CargoInput),
                [Some(attach(Order::CargoOutput))],
            )
        })
    }

    // Exercise both halves of a real shipment with settings saved by a menu click.
    pub(in crate::network_runtime) fn ships_with_filter(
        host: &mut FakeHost,
        input_filter: bool,
        settings: CargoSettings,
        stack: &ItemStack,
    ) -> bool {
        let level = host.level.level();
        let networks = Mutex::new(Networks::default());
        let [(mut input, mut outputs), _] = overlapping_cargo_routes(host, &networks, input_filter);
        let output = outputs[0].as_mut().unwrap();
        let destination = output.inventory;
        let configured = if input_filter { &mut input } else { output };
        configured.options = CargoSettings::load(&settings.save()).unwrap();
        stock_cargo_slot(host, input.inventory, stack.clone());
        let moved = route(host, level, &input, &outputs, 0, |_, _, _, _| true).is_some();
        assert_eq!(
            cargo_test_slot(host, input.inventory),
            (!moved).then_some(stack)
        );
        assert_eq!(cargo_test_slot(host, destination), moved.then_some(stack));
        moved
    }

    #[test]
    fn both_managers_deliver_to_a_shared_output_and_refresh_its_filter() {
        let (mut host, stone, _, _) = round_robin_fixture();
        let level = host.level.level();
        let networks = Mutex::new(Networks::default());
        let mut routes = overlapping_cargo_routes(&mut host, &networks, false);
        for (input, outputs) in &mut routes {
            stock_cargo_slot(
                &mut host,
                input.inventory,
                ItemStack::new(stone, 5).unwrap(),
            );
            assert_eq!(
                route(&mut host, level, input, outputs, 0, |_, _, _, _| true),
                Some(0)
            );
            assert_eq!(cargo_test_count(&host, input.inventory), 0);
            // A live edit flips the empty blacklist to an empty whitelist.
            outputs[0].as_mut().unwrap().options.blacklist = false;
        }
        let shared = routes[0].1[0].as_ref().unwrap();
        assert_eq!(cargo_test_count(&host, shared.inventory), 10);
        let filter = shared.filter.as_ref().unwrap();
        networks.lock().unwrap().invalidate_cargo_configuration(
            filter.network.0,
            shared.pos,
            filter.block,
        );
        for (input, outputs) in &routes {
            stock_cargo_slot(&mut host, input.inventory, ItemStack::of(stone));
            assert_eq!(
                route(&mut host, level, input, outputs, 0, |_, _, _, _| {
                    panic!("both networks must apply the new whitelist before transfer")
                }),
                None
            );
            assert_eq!(cargo_test_count(&host, input.inventory), 1);
        }
        assert_eq!(cargo_test_count(&host, shared.inventory), 10);
    }

    #[test]
    fn shared_cargo_input_checks_each_transfer_and_only_spends_the_live_remainder() {
        let (mut host, stone, _, _) = round_robin_fixture();
        let level = host.level.level();
        let networks = Mutex::new(Networks::default());
        let [(first, left), (second, right)] = overlapping_cargo_routes(&mut host, &networks, true);
        assert_eq!(first.inventory, second.inventory);
        let a = left[0].as_ref().unwrap().inventory;
        let b = right[0].as_ref().unwrap().inventory;
        stock_cargo_slot(
            &mut host,
            first.inventory,
            ItemStack::new(stone, 12).unwrap(),
        );
        stock_cargo_slot(&mut host, a, ItemStack::new(stone, 60).unwrap());
        let counts =
            |host: &FakeHost| [first.inventory, a, b].map(|pos| cargo_test_count(host, pos));
        assert_eq!(
            route(&mut host, level, &first, &left, 0, |_, _, _, _| true),
            None
        );
        assert_eq!(counts(&host), [8, 64, 0]);
        let mut checks = 0;
        for allowed in [false, true] {
            let next = route(
                &mut host,
                level,
                &second,
                &right,
                0,
                |_, from, to, stack| {
                    checks += 1;
                    assert_eq!((from, to, stack.count()), (second.inventory, b, 8));
                    allowed
                },
            );
            assert_eq!(next, allowed.then_some(0));
            assert_eq!(counts(&host), if allowed { [0, 64, 8] } else { [8, 64, 0] });
        }
        assert_eq!(checks, 2);
    }

    #[test]
    fn cargo_limits_merges_by_material_but_delivers_the_whole_remainder_to_an_empty_slot() {
        let pearl = "minecraft:ender_pearl";
        let limit = "minecraft:max_stack_size";
        for kind in [
            InventoryKind::Ordinary,
            InventoryKind::Factory { smeltery: false },
        ] {
            for (cap, initial, expected) in [(64, 14, 16), (8, 7, 8)] {
                let (mut host, _, source, mut outputs) = cargo_fixture(&[pearl]);
                host.registries.item_component(pearl, limit, Tag::Int(16));
                let level = host.level.level();
                outputs[0].as_mut().unwrap().kind = kind;
                let first = outputs[0].as_ref().unwrap().inventory;
                let next = outputs[1].as_ref().unwrap().inventory;
                let item = item_key(&host, pearl).unwrap();
                let stack = |count, maximum, batch| {
                    let mut stack = ItemStack::new(item, count).unwrap();
                    stack
                        .set_components(Compound::from([
                            (limit.into(), Tag::Int(maximum)),
                            (
                                "minecraft:custom_data".into(),
                                Tag::compound([("batch", Tag::Int(batch))]),
                            ),
                        ]))
                        .unwrap();
                    stack
                };
                stock_cargo_slot(&mut host, source.inventory, stack(20, 64, 1));
                stock_cargo_slot(&mut host, first, stack(initial, cap, 2));
                let mut offers = Vec::new();
                let cursor = route(&mut host, level, &source, &outputs, 0, |_, _, to, stack| {
                    offers.push((to, stack.count()));
                    true
                });
                let rest = 20 - (expected - initial);
                assert_eq!(cursor, Some(2));
                assert_eq!(offers, [(first, 20), (next, rest)]);
                assert_eq!(
                    cargo_test_slot(&host, first),
                    Some(&stack(expected, cap, 2))
                );
                assert_eq!(cargo_test_slot(&host, next), Some(&stack(rest, 64, 1)));
                assert_eq!(cargo_test_slot(&host, source.inventory), None);
            }
        }
    }

    #[test]
    fn smart_fill_stops_at_a_material_full_machine_slot_while_normal_cargo_skips_it() {
        let pearl = "minecraft:ender_pearl";
        let limit = "minecraft:max_stack_size";
        for smart_fill in [false, true] {
            let (mut host, _, mut source, mut outputs) = cargo_fixture(&[pearl]);
            host.registries.item_component(pearl, limit, Tag::Int(16));
            let level = host.level.level();
            source.options.smart_fill = smart_fill;
            let machine = outputs[0].as_mut().unwrap();
            machine.kind = InventoryKind::Factory { smeltery: false };
            let target = machine.inventory;
            let fallback = outputs[1].as_ref().unwrap().inventory;
            host.level.block_entity(target).with_items(4);
            let mut full = ItemStack::new(item_key(&host, pearl).unwrap(), 16).unwrap();
            full.set_components(Compound::from([(limit.into(), Tag::Int(64))]))
                .unwrap();
            let shipment = ItemResource::of(&full).to_stack(5).unwrap();
            stock_cargo_slot(&mut host, source.inventory, shipment.clone());
            stock_cargo_slot(&mut host, target, full.clone());
            let cursor = route(&mut host, level, &source, &outputs, 0, |_, _, _, _| true);
            assert_eq!(cursor, Some(if smart_fill { 2 } else { 1 }));
            let slots = &host
                .level
                .block_entity_at(target)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots;
            assert_eq!(slots[0], Some(full));
            assert_eq!(slots[1].as_ref(), (!smart_fill).then_some(&shipment));
            assert_eq!(
                cargo_test_slot(&host, fallback),
                smart_fill.then_some(&shipment)
            );
            assert_eq!(cargo_test_slot(&host, source.inventory), None);
        }
    }

    #[test]
    fn smeltery_smart_fill_respects_the_first_matching_stack_with_a_lower_limit() {
        for smart_fill in [false, true] {
            let (mut host, item, mut input, mut outputs) = round_robin_fixture();
            let level = host.level.level();
            input.options.smart_fill = smart_fill;
            let machine = outputs[0].as_mut().unwrap();
            machine.kind = InventoryKind::Factory { smeltery: true };
            let target = machine.inventory;
            let fallback = outputs[1].as_ref().unwrap().inventory;
            let stack = |count, limit| {
                let mut stack = ItemStack::new(item, count).unwrap();
                stack
                    .set_components(Compound::from([
                        ("minecraft:max_stack_size".into(), Tag::Int(limit)),
                        (
                            "minecraft:custom_data".into(),
                            Tag::compound([("batch", Tag::Int(9))]),
                        ),
                    ]))
                    .unwrap();
                stack
            };
            // Paper slots 10 and 11 both match the shipment. The smaller
            // stack is already at its component limit, but the other has room.
            host.level.block_entity(target).with_items(8);
            let slots = &mut host
                .level
                .block_entity(target)
                .items
                .as_mut()
                .unwrap()
                .slots;
            slots[4] = Some(stack(8, 8));
            slots[5] = Some(stack(12, 16));
            let shipment = stack(3, 16);
            stock_cargo_slot(&mut host, input.inventory, shipment.clone());
            let cursor = route(&mut host, level, &input, &outputs, 0, |_, _, _, _| true);
            assert_eq!(cursor, Some(if smart_fill { 2 } else { 1 }));
            let slots = &host
                .level
                .block_entity_at(target)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots;
            assert_eq!(slots[4], Some(stack(8, 8)));
            assert_eq!(slots[5], Some(stack(if smart_fill { 12 } else { 15 }, 16)));
            assert_eq!(slots.iter().flatten().count(), 2);
            assert_eq!(cargo_test_slot(&host, input.inventory), None);
            assert_eq!(
                cargo_test_slot(&host, fallback),
                smart_fill.then_some(&shipment)
            );
        }
    }

    #[test]
    fn smart_fill_rechecks_other_slots_that_can_change_the_delivery_order() {
        for (kind, size, changed, count) in [
            (InventoryKind::Ordinary, 2, 0, 64),
            (InventoryKind::HeatedPressure, 4, 1, 3),
            (InventoryKind::Factory { smeltery: true }, 8, 7, 1),
        ] {
            let (mut host, item, mut input, mut outputs) = round_robin_fixture();
            let level = host.level.level();
            input.options.smart_fill = true;
            let first = outputs[0].as_mut().unwrap();
            first.kind = kind;
            let target = first.inventory;
            host.level.block_entity(target).with_items(size);
            let shipment = ItemStack::new(item, 3).unwrap();
            let resource = ItemResource::of(&shipment);
            stock_cargo_slot(&mut host, input.inventory, shipment.clone());
            let dirt = ItemStack::of(item_key(&host, "minecraft:dirt").unwrap());
            if matches!(kind, InventoryKind::Ordinary) {
                stock_cargo_slot(&mut host, target, dirt.clone());
            }
            let mut checks = 0;
            let cursor = route(
                &mut host,
                level,
                &input,
                &outputs[..1],
                0,
                |host, _, to, _| {
                    checks += 1;
                    let inventory = level.capability(host, &ITEMS, to, None).unwrap();
                    assert_eq!(
                        host.transaction(|host, tx| {
                            if matches!(kind, InventoryKind::Ordinary) {
                                assert_eq!(
                                    inventory.extract(
                                        host,
                                        tx,
                                        changed,
                                        &ItemResource::of(&dirt),
                                        1
                                    ),
                                    1
                                );
                            }
                            Ok::<_, ()>(inventory.insert(host, tx, changed, &resource, count))
                        }),
                        Ok(count)
                    );
                    true
                },
            );
            assert_eq!(checks, 1);
            assert_eq!(cursor, None);
            assert_eq!(cargo_test_slot(&host, input.inventory), Some(&shipment));
            let slots = &host
                .level
                .block_entity_at(target)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots;
            let mut expected = vec![None; size];
            if matches!(kind, InventoryKind::Ordinary) {
                expected[0] = Some(dirt);
            }
            assert_eq!(slots, &expected);
        }
    }

    #[test]
    fn cargo_rejects_stale_merge_room_when_a_transfer_listener_grows_the_same_stack() {
        let (mut host, item, source, outputs) = round_robin_fixture();
        let level = host.level.level();
        let target = outputs[0].as_ref().unwrap().inventory;
        let shipment = ItemStack::new(item, 3).unwrap();
        let held = ItemStack::new(item, 61).unwrap();
        stock_cargo_slot(&mut host, source.inventory, shipment.clone());
        stock_cargo_slot(&mut host, target, held.clone());
        let cursor = route(
            &mut host,
            level,
            &source,
            &outputs[..1],
            0,
            |host, _, to, _| {
                let inventory = level.capability(host, &ITEMS, to, None).unwrap();
                let resource = ItemResource::of(&held);
                assert_eq!(
                    host.transaction(|host, tx| {
                        Ok::<_, ()>(inventory.insert(host, tx, 0, &resource, 1))
                    }),
                    Ok(1)
                );
                true
            },
        );
        assert_eq!(cursor, None);
        assert_eq!(cargo_test_slot(&host, target), Some(&held));
        assert_eq!(cargo_test_slot(&host, source.inventory), Some(&shipment));
    }

    #[test]
    fn cargo_rejects_stale_partial_debits_from_a_restricted_source() {
        let (mut host, item, input, outputs) = round_robin_fixture();
        let level = host.level.level();
        let first = outputs[0].as_ref().unwrap().inventory;
        let second = outputs[1].as_ref().unwrap().inventory;
        let shipment = ItemStack::new(item, 3).unwrap();
        let resource = ItemResource::of(&shipment);
        stock_cargo_slot(&mut host, input.inventory, shipment.clone());
        // No safe whole-stack write-back, as with an extraction-only slot.
        host.level
            .block_entity(input.inventory)
            .items
            .as_mut()
            .unwrap()
            .limit = 1;
        stock_cargo_slot(&mut host, first, ItemStack::new(item, 63).unwrap());
        let cursor = route(
            &mut host,
            level,
            &input,
            &outputs[..1],
            0,
            |host, from, to, offer| {
                assert_eq!((from, to, offer), (input.inventory, first, &shipment));
                let source = level.capability(host, &ITEMS, from, None).unwrap();
                let taken = host
                    .transaction(|host, tx| Ok::<_, ()>(source.extract(host, tx, 0, &resource, 1)));
                assert_eq!(taken, Ok(1));
                true
            },
        );
        assert_eq!(cursor, None);
        assert_eq!(cargo_test_slot(&host, input.inventory), Some(&shipment));
        assert_eq!(cargo_test_count(&host, first), 63);

        // The next output legitimately receives the two remaining items.
        let mut offers = Vec::new();
        let cursor = route(&mut host, level, &input, &outputs, 0, |_, _, to, stack| {
            offers.push((to, stack.count()));
            true
        });
        assert_eq!(offers, [(first, 3), (second, 2)]);
        assert_eq!(cursor, Some(2));
        assert_eq!(cargo_test_count(&host, input.inventory), 0);
        assert_eq!(cargo_test_count(&host, first), 64);
        assert_eq!(cargo_test_count(&host, second), 2);
    }

    #[test]
    fn cargo_skips_nested_shulkers_before_transfer_and_preserves_the_box_on_retry() {
        let boxes = ["minecraft:shulker_box", "minecraft:magenta_shulker_box"];
        for (incoming, target) in [(boxes[0], boxes[1]), (boxes[1], boxes[0])] {
            let (mut host, stone, source, mut outputs) = cargo_fixture(&boxes);
            let level = host.level.level();
            let first = outputs[0].as_mut().unwrap();
            first.kind = InventoryKind::from_block(target).unwrap();
            let shulker = first.inventory;
            let fallback = outputs[1].as_ref().unwrap().inventory;
            let mut shipment = ItemStack::of(item_key(&host, incoming).unwrap());
            shipment
                .apply_components(&Compound::from([(
                    "minecraft:custom_name".into(),
                    crate::items::text("Supplies", "yellow", false),
                )]))
                .unwrap();
            stock_cargo_slot(&mut host, source.inventory, shipment.clone());

            // An unrestricted ITEMS handler still must not create a nested shulker box.
            assert_eq!(
                route(&mut host, level, &source, &outputs[..1], 0, |_, _, _, _| {
                    panic!("Paper rejects nesting before the transfer")
                }),
                None
            );
            assert_eq!(cargo_test_slot(&host, source.inventory), Some(&shipment));
            assert_eq!(cargo_test_slot(&host, shulker), None);
            assert_eq!(
                route(&mut host, level, &source, &outputs, 0, |_, _, to, _| {
                    assert_eq!(to, fallback);
                    true
                }),
                Some(2)
            );
            assert_eq!(cargo_test_slot(&host, source.inventory), None);
            assert_eq!(cargo_test_slot(&host, fallback), Some(&shipment));

            stock_cargo_slot(&mut host, source.inventory, ItemStack::of(stone));
            assert_eq!(
                route(&mut host, level, &source, &outputs, 0, |_, _, _, _| true),
                Some(1)
            );
            assert_eq!(cargo_test_count(&host, shulker), 1);
        }
    }

    #[test]
    fn a_cargo_delivery_caches_only_the_output_facings_it_actually_visits() {
        let (mut host, item, input, outputs) = round_robin_fixture();
        let level = host.level.level();
        let mut visited = Vec::new();
        let mut attempt = |host: &mut FakeHost| {
            route_with_overflow(host, level, &input, &outputs, |_, output| {
                let t = output.as_ref()?;
                visited.push(t.pos);
                Some(t)
            }, 0, false, |_, _, _, _| true, |_, _| Err(()));
            std::mem::take(&mut visited)
        };
        assert!(attempt(&mut host).is_empty());
        let first = outputs[0].as_ref().unwrap();
        let second = outputs[1].as_ref().unwrap();
        host.level.block_entity(input.inventory).items.as_mut().unwrap().slots[0] = Some(ItemStack::of(item));
        assert_eq!(attempt(&mut host), [first.pos]);
        host.level.block_entity(first.inventory).items.as_mut().unwrap().slots[0] =
            ItemResource::of(&ItemStack::of(item)).to_stack(64);
        host.level.block_entity(input.inventory).items.as_mut().unwrap().slots[0] = Some(ItemStack::of(item));
        assert_eq!(attempt(&mut host), [first.pos, second.pos]);
    }

    #[test]
    fn cargo_routes_with_a_lazy_filter_snapshot_until_configuration_is_invalidated() {
        let (mut host, stone, mut input, mut outputs) = round_robin_fixture();
        let dirt = host
            .item_key(&Identifier::parse("minecraft:dirt").unwrap())
            .unwrap();
        let level = host.level.level();
        let dimension = "minecraft:overworld";
        // Both terminals sit on this manager's scan axis.
        let root = [-1, 70, 0];
        let network = (dimension, root);
        let networks = Mutex::new(Networks::default());
        let output = outputs[0].as_mut().unwrap();
        let manager = super::super::imported("CARGO_MANAGER", &toml::Table::new())
            .unwrap()
            .0;
        let source = super::super::imported("CARGO_NODE_INPUT", &toml::Table::new())
            .unwrap()
            .0;
        let target = super::super::imported("CARGO_NODE_OUTPUT_ADVANCED", &toml::Table::new())
            .unwrap()
            .0;
        let active = BTreeMap::from([
            (root, (&manager, 0)),
            (input.pos, (&source, 0)),
            (output.pos, (&target, 0)),
        ]);
        networks
            .lock()
            .unwrap()
            .discoveries
            .entry(dimension.to_owned())
            .or_default()
            .discover(&active, 200, |_| true);
        for terminal in [&mut input, output] {
            terminal.filter = Some(FilterSource {
                networks: &networks,
                network,
                block: host.block_entity(level, terminal.pos).unwrap(),
            });
            terminal.options.blacklist = false;
        }
        let replace_rule = |host: &FakeHost, terminal: &mut Terminal<'_>, item| {
            terminal
                .options
                .filters
                .insert(FILTER_SLOTS[0], ItemStack::of(item).to_nbt(host).unwrap());
        };
        let put = |host: &mut FakeHost, pos, item: Option<ItemKey>| {
            host.level.block_entity(pos).items.as_mut().unwrap().slots[0] = item.map(ItemStack::of);
        };
        let try_to_ship =
            |host: &mut FakeHost, input: &Terminal<'_>, outputs: &[Option<Terminal<'_>>], item| {
                let destination = outputs[0].as_ref().unwrap().inventory;
                put(host, destination, None);
                put(host, input.inventory, Some(item));
                let moved = route(host, level, input, outputs, 0, |_, from, to, _| {
                    assert_eq!((from, to), (input.inventory, destination));
                    true
                })
                .is_some();
                assert_eq!(cargo_test_count(host, input.inventory), u32::from(!moved));
                assert_eq!(cargo_test_count(host, destination), u32::from(moved));
                moved
            };

        // An empty source does not initialize either filter prematurely.
        assert_eq!(
            route(&mut host, level, &input, &outputs[..1], 0, |_, _, _, _| {
                true
            }),
            None
        );
        replace_rule(&host, &mut input, stone);
        put(&mut host, input.inventory, Some(stone));
        assert_eq!(
            route(&mut host, level, &input, &[], 0, |_, _, _, _| {
                panic!("cargo cannot move without a destination")
            }),
            None
        );
        assert_eq!(cargo_test_count(&host, input.inventory), 1);
        replace_rule(&host, &mut input, dirt);

        let output = outputs[0].as_mut().unwrap();
        replace_rule(&host, output, stone);
        output.kind = InventoryKind::Unavailable;
        assert_eq!(
            route(&mut host, level, &input, &outputs[..1], 0, |_, _, _, _| {
                panic!("cargo cannot move into an unavailable destination")
            }),
            None
        );
        assert_eq!(cargo_test_count(&host, input.inventory), 1);

        let output = outputs[0].as_mut().unwrap();
        replace_rule(&host, output, dirt);
        output.kind = InventoryKind::Ordinary;
        let [input_pos, output_pos] = [input.pos, output.pos];
        let [input_block, output_block] = [
            input.filter.as_ref().unwrap().block,
            output.filter.as_ref().unwrap().block,
        ];
        assert!(try_to_ship(&mut host, &input, &outputs[..1], stone));
        assert!(!try_to_ship(&mut host, &input, &outputs[..1], dirt));

        networks
            .lock()
            .unwrap()
            .invalidate_cargo_configuration(dimension, input_pos, input_block);
        assert!(!try_to_ship(&mut host, &input, &outputs[..1], stone));
        assert!(!try_to_ship(&mut host, &input, &outputs[..1], dirt));
        networks
            .lock()
            .unwrap()
            .invalidate_cargo_configuration(dimension, output_pos, output_block);
        assert!(try_to_ship(&mut host, &input, &outputs[..1], dirt));

        // A replacement takes a fresh snapshot even if discovery has the same classification.
        let output = outputs[0].as_mut().unwrap();
        replace_rule(&host, output, stone);
        output.filter.as_mut().unwrap().block =
            mod_api::__private::game::block_entity_ref(level, output_pos, 1);
        assert!(!try_to_ship(&mut host, &input, &outputs[..1], dirt));
        let output = outputs[0].as_mut().unwrap();
        replace_rule(&host, output, dirt);
        networks
            .lock()
            .unwrap()
            .invalidate_cargo_configuration(dimension, output_pos, output_block);
        assert!(!try_to_ship(&mut host, &input, &outputs[..1], dirt));
    }

    #[test]
    fn paper_world_uuid_orders_two_cargo_destinations_before_round_robin() {
        use super::super::{Discovery, Order};

        let uuid = 0x752d5d2e_80e8_4d64_bc4d_4c60790f6bd4;
        let manager = [9044, 245, 9121];
        let input = [9044, 245, 9122];
        let a = [9043, 245, 9121];
        let b = [9045, 245, 9121];
        let node = |id: &str| Node {
            id: id.to_owned(),
            component: Component::for_item(id).unwrap(),
            channel: 0,
            passes_unfiltered: true,
        };
        let manager_node = node("CARGO_MANAGER");
        let input_node = node("CARGO_NODE_INPUT");
        let output_node = node("CARGO_NODE_OUTPUT");
        let active = BTreeMap::from([
            (manager, (&manager_node, 0)),
            (input, (&input_node, 0)),
            (a, (&output_node, 0)),
            (b, (&output_node, 0)),
        ]);
        let mut discovery = Discovery::default();
        discovery.set_world_uuid(Some(uuid));
        let groups = discovery.discover(&active, 200, |_| true);
        let ordered = discovery.ordered_members(manager, Order::CargoOutput, &groups[0].2);
        assert_eq!(ordered, [b, a]);

        let (mut host, item, mut source, mut outputs) = round_robin_fixture();
        let level = host.level.level();
        let mut attach = |terminal: &mut Terminal, [x, y, z]: Position| {
            terminal.pos = [x, y, z];
            terminal.inventory = [x, y, z + 1];
            host.level.block_entity(terminal.inventory).with_items(1);
        };
        attach(&mut source, input);
        for (&pos, terminal) in ordered.iter().zip(&mut outputs) {
            attach(terminal.as_mut().unwrap(), pos);
        }
        let outputs = &outputs[..2];
        let restock = |host: &mut FakeHost| {
            host.level
                .block_entity(source.inventory)
                .items
                .as_mut()
                .unwrap()
                .slots[0] = ItemStack::new(item, 1);
        };
        restock(&mut host);
        let cursor = route(&mut host, level, &source, outputs, 0, |_, _, _, _| true).unwrap();
        let [a, b] = [a, b].map(|[x, y, z]| [x, y, z + 1]);
        assert_eq!((cargo_test_count(&host, a), cargo_test_count(&host, b)), (0, 1));
        restock(&mut host);
        route(&mut host, level, &source, outputs, cursor, |_, _, _, _| true).unwrap();
        assert_eq!((cargo_test_count(&host, a), cargo_test_count(&host, b)), (1, 1));
    }

    #[test]
    fn cargo_reinserts_in_the_same_chest_and_checks_transfer_permission() {
        let (mut host, item, mut input, mut outputs) = round_robin_fixture();
        let level = host.level.level();
        input.kind = InventoryKind::Chest;
        let output = outputs[0].as_mut().unwrap();
        output.inventory = input.inventory;
        output.kind = InventoryKind::Chest;
        let chest = input.inventory;
        let stock = ItemStack::new(item, 3).unwrap();
        host.level
            .block_entity(chest)
            .with_items(27)
            .items
            .as_mut()
            .unwrap()
            .slots[4] = Some(stock.clone());

        let permission = |_: &mut dyn ServerHost, from, to, stack: &ItemStack| {
            assert_eq!(from, chest);
            assert_eq!(stack, &stock);
            to == chest
        };
        assert_eq!(
            route(
                &mut host,
                level,
                &input,
                &outputs[..1],
                0,
                |_, from, to, _| {
                    assert_eq!((from, to), (chest, chest));
                    false
                }
            ),
            None
        );
        assert_eq!(cargo_test_count(&host, chest), 0);
        assert_eq!(
            route(&mut host, level, &input, &outputs[..2], 0, permission),
            Some(1)
        );
        assert_eq!(cargo_test_count(&host, chest), 3);
        assert!(
            host.level
                .block_entity_at(chest)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots[4]
                .is_none()
        );
        // Slot 0 becomes the first free slot after withdrawal on the next routing pass too.
        assert_eq!(
            route(&mut host, level, &input, &outputs[..2], 0, permission),
            Some(1)
        );
        assert_eq!(cargo_test_count(&host, chest), 3);
        assert_eq!(
            cargo_test_count(&host, outputs[1].as_ref().unwrap().inventory),
            0
        );
    }

    fn occupy_checkout(
        host: &mut dyn ServerHost,
        level: LevelRef,
        source: Position,
        blocker: &ItemResource,
    ) -> bool {
        let inventory = level.capability(host, &ITEMS, source, None).unwrap();
        assert_eq!(inventory.amount(host, 0), 0);
        assert_eq!(
            host.transaction(|host, tx| { Ok::<_, ()>(inventory.insert(host, tx, 0, blocker, 1)) }),
            Ok(1)
        );
        true
    }

    #[test]
    fn cargo_commits_only_one_real_overflow_remainder_or_rolls_back() {
        let (mut host, item, input, outputs) = round_robin_fixture();
        let level = host.level.level();
        let output = outputs[0].as_ref().unwrap().inventory;
        let position = input.inventory;
        let blocker_id = Identifier::parse("minecraft:dirt").unwrap();
        let blocker = ItemStack::new(host.item_key(&blocker_id).unwrap(), 1).unwrap();
        let blocker_resource = ItemResource::of(&blocker);
        let resource = ItemResource::of(&ItemStack::new(item, 1).unwrap());
        let slots = |host: &FakeHost, pos| -> Vec<Option<ItemStack>> {
            host.level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots
                .clone()
        };
        for delete_excess in [false, true] {
            host.level
                .block_entity(position)
                .items
                .as_mut()
                .unwrap()
                .slots[0] = resource.to_stack(3);
            host.level
                .block_entity(output)
                .items
                .as_mut()
                .unwrap()
                .slots[0] = resource.to_stack(63);
            let mut dropped = Vec::new();
            assert_eq!(
                route_with_overflow(
                    &mut host,
                    level,
                    &input,
                    &outputs[..1],
                    |_, output| output.as_ref(),
                    0,
                    delete_excess,
                    |host, from, to, _| {
                        assert_eq!((from, to), (position, output));
                        occupy_checkout(host, level, position, &blocker_resource)
                    },
                    |_, remainder| {
                        dropped.push(remainder);
                        Ok(())
                    },
                ),
                None
            );
            assert_eq!(slots(&host, position), [Some(blocker.clone())]);
            assert_eq!(slots(&host, output), [resource.to_stack(64)]);
            assert_eq!(
                dropped,
                if delete_excess {
                    vec![]
                } else {
                    vec![resource.to_stack(2).unwrap()]
                }
            );
        }
        host.level
            .block_entity(position)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = resource.to_stack(3);
        host.level
            .block_entity(output)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = resource.to_stack(63);
        assert_eq!(
            route_with_overflow(
                &mut host,
                level,
                &input,
                &outputs[..1],
                |_, output| output.as_ref(),
                0,
                false,
                |host, _, _, _| occupy_checkout(host, level, position, &blocker_resource),
                |_, remainder| {
                    assert_eq!(remainder, resource.to_stack(2).unwrap());
                    Err(())
                },
            ),
            None
        );
        assert_eq!(slots(&host, position), [resource.to_stack(3)]);
        assert_eq!(slots(&host, output), [resource.to_stack(63)]);
        assert_eq!(
            route_with_overflow(
                &mut host,
                level,
                &input,
                &outputs[..1],
                |_, output| output.as_ref(),
                0,
                false,
                |host, _, _, _| {
                    occupy_checkout(host, level, position, &blocker_resource);
                    false
                },
                |_, _| panic!("an unauthorized shipment must not overflow"),
            ),
            None
        );
        assert_eq!(slots(&host, position), [resource.to_stack(3)]);
        assert_eq!(slots(&host, output), [resource.to_stack(63)]);
    }

    #[test]
    fn cargo_returns_remainders_to_vanilla_source_partials_before_empty_slots() {
        let (mut host, item, input, outputs) = round_robin_fixture();
        let level = host.level.level();
        let output = outputs[0].as_ref().unwrap().inventory;
        let position = input.inventory;
        let blocker_id = Identifier::parse("minecraft:dirt").unwrap();
        let blocker = ItemStack::new(host.item_key(&blocker_id).unwrap(), 1).unwrap();
        let blocker_resource = ItemResource::of(&blocker);
        let resource = ItemResource::of(&ItemStack::new(item, 1).unwrap());
        let contents = &mut host
            .level
            .block_entity(position)
            .with_items(3)
            .items
            .as_mut()
            .unwrap()
            .slots;
        contents[0] = resource.to_stack(3);
        contents[2] = resource.to_stack(63);
        host.level
            .block_entity(output)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = resource.to_stack(63);
        assert_eq!(
            route_with_overflow(
                &mut host,
                level,
                &input,
                &outputs[..1],
                |_, output| output.as_ref(),
                0,
                false,
                |host, _, _, _| occupy_checkout(host, level, position, &blocker_resource),
                |_, _| panic!("available source slots must absorb the remainder"),
            ),
            None
        );
        let contents = &host
            .level
            .block_entity_at(position)
            .unwrap()
            .items
            .as_ref()
            .unwrap()
            .slots;
        assert_eq!(
            contents,
            &[Some(blocker), resource.to_stack(1), resource.to_stack(64)]
        );
        assert_eq!(cargo_test_count(&host, output), 64);
    }

    #[test]
    fn cargo_sends_the_remainder_after_a_partial_delivery_to_the_same_inventory() {
        let (mut host, item, mut input, mut outputs) = round_robin_fixture();
        let level = host.level.level();
        input.kind = InventoryKind::Factory { smeltery: false };
        let output = outputs[0].as_mut().unwrap();
        output.inventory = input.inventory;
        output.kind = input.kind;
        let machine = input.inventory;
        let slots = &mut host
            .level
            .block_entity(machine)
            .with_items(4)
            .items
            .as_mut()
            .unwrap()
            .slots;
        slots[0] = ItemStack::new(item, 63);
        slots[2] = ItemStack::new(item, 3);
        assert_eq!(
            route(&mut host, level, &input, &outputs[..2], 0, |_, _, _, _| {
                true
            }),
            Some(0)
        );
        assert_eq!(cargo_test_count(&host, machine), 64);
        assert!(
            host.level
                .block_entity_at(machine)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots[2]
                .is_none()
        );
        assert_eq!(
            cargo_test_count(&host, outputs[1].as_ref().unwrap().inventory),
            2
        );
    }

    #[test]
    fn round_robin_keeps_the_order_when_an_output_inventory_returns() {
        let (mut host, item, source, mut outputs) = round_robin_fixture();
        let level = host.level.level();
        let unavailable = outputs[0].take().unwrap();
        host.level.remove_block_entity(unavailable.inventory);
        let restock = |host: &mut FakeHost| {
            host.level
                .block_entity(source.inventory)
                .items
                .as_mut()
                .unwrap()
                .slots[0] = ItemStack::new(item, 1);
        };
        let deliver = |host: &mut FakeHost, outputs: &[Option<Terminal>], cursor| {
            route(host, level, &source, outputs, cursor, |_, _, _, _| true)
        };

        restock(&mut host);
        let cursor = deliver(&mut host, &outputs, 0).unwrap();
        assert_eq!(cursor, 2);
        assert_eq!(cargo_test_count(&host, [2, 70, 0]), 1);
        assert_eq!(cargo_test_count(&host, source.inventory), 0);

        host.level.block_entity(unavailable.inventory).with_items(1);
        outputs[0] = Some(unavailable);
        restock(&mut host);
        assert_eq!(deliver(&mut host, &outputs, cursor), Some(0));
        assert_eq!(cargo_test_count(&host, [1, 70, 0]), 0);
        assert_eq!(cargo_test_count(&host, [2, 70, 0]), 1);
        assert_eq!(cargo_test_count(&host, [3, 70, 0]), 1);
        assert_eq!(cargo_test_count(&host, source.inventory), 0);
    }

    #[test]
    fn round_robin_uses_the_previous_index_after_the_output_channel_shrinks() {
        let (mut host, item, source, outputs) = round_robin_fixture();
        let level = host.level.level();
        let outputs = &outputs[..2];
        host.level
            .block_entity(source.inventory)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = ItemStack::new(item, 2);

        assert_eq!(
            route(&mut host, level, &source, outputs, 3, |_, _, _, _| false),
            None
        );
        assert_eq!(cargo_test_count(&host, source.inventory), 2);
        let cursor = route(&mut host, level, &source, outputs, 3, |_, _, _, _| true);
        assert_eq!(cursor, Some(0));
        assert_eq!(cargo_test_count(&host, [1, 70, 0]), 2);
        assert_eq!(cargo_test_count(&host, [2, 70, 0]), 0);
        assert_eq!(cargo_test_count(&host, source.inventory), 0);
    }

    #[test]
    fn cargo_tries_burnable_logs_in_input_before_fuel_even_for_blast_and_smoking() {
        for block in [
            "minecraft:furnace",
            "minecraft:blast_furnace",
            "minecraft:smoker",
        ] {
            let kind = InventoryKind::from_block(block).unwrap();
            assert!(matches!(kind, InventoryKind::Smelter));
            assert_eq!(kind.extract(3), 2..3);
        }
        assert_eq!(furnace_input_slots(3, true, || true), 0..2);
        assert_eq!(furnace_input_slots(3, true, || false), 1..2);
        assert_eq!(furnace_input_slots(3, false, || unreachable!()), 0..1);
    }

    #[test]
    fn cargo_returns_furnace_output_to_its_original_slot_before_matching_partials() {
        let (host, item, _, _) = round_robin_fixture();
        let mut incoming = ItemStack::new(item, 3).unwrap();
        incoming
            .set_components(Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("cargo", Tag::Int(7))]),
            )]))
            .unwrap();
        let resource = ItemResource::of(&incoming);
        let original = [resource.to_stack(2), None, None];
        assert_eq!(
            restore_furnace(original.clone(), 2, incoming.clone(), |slot, stack| {
                assert_eq!((slot, stack), (2, incoming.clone()));
                Ok(true)
            }),
            Ok(None)
        );
        assert_eq!(
            restore_furnace(original, 2, incoming.clone(), |_, _| Ok(false)),
            Err(BlockEntityItemError::Unavailable)
        );
        let other = host
            .item_key(&Identifier::parse("minecraft:dirt").unwrap())
            .unwrap();
        let taken = [None, resource.to_stack(3), ItemStack::new(other, 1)];
        let mut stored = taken.clone();
        let mut written = Vec::new();
        assert_eq!(
            restore_furnace(taken, 2, incoming, |slot, stack| {
                let count = stack.count();
                if count > 4 {
                    return Err(BlockEntityItemError::StackTooLarge { count, limit: 4 });
                }
                written.push(slot);
                stored[slot as usize] = Some(stack);
                Ok(true)
            }),
            Ok(None)
        );
        assert_eq!(written, [1, 0]);
        assert_eq!(
            stored,
            [
                resource.to_stack(2),
                resource.to_stack(4),
                ItemStack::new(other, 1)
            ]
        );
    }

    #[test]
    fn cargo_furnace_overflow_keeps_components_and_rejects_a_stale_write() {
        let (_, item, _, _) = round_robin_fixture();
        let mut incoming = ItemStack::new(item, 3).unwrap();
        incoming
            .set_components(Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("cargo", Tag::Int(7))]),
            )]))
            .unwrap();
        let resource = ItemResource::of(&incoming);
        let taken = [
            ItemStack::new(item, 1),
            resource.to_stack(3),
            resource.to_stack(4),
        ];
        assert_eq!(
            restore_furnace(taken.clone(), 2, incoming.clone(), |slot, stack| {
                let count = stack.count();
                if count > 4 {
                    return Err(BlockEntityItemError::StackTooLarge { count, limit: 4 });
                }
                assert_eq!(slot, 1);
                assert_eq!(stack, resource.to_stack(4).unwrap());
                Ok(true)
            }),
            Ok(resource.to_stack(2))
        );
        assert_eq!(
            restore_furnace(taken, 2, incoming, |_, _| Err(BlockEntityItemError::Stale)),
            Err(BlockEntityItemError::Stale)
        );
    }

    #[test]
    fn cargo_policy_distinguishes_a_potion_delivery_from_hopper_insertion() {
        use crate::medical::MEDICINE;

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let id = MEDICINE.material();
        let (mut host, _, input, mut outputs) = cargo_fixture(&[id]);
        let level = host.level.level();
        let brewer = outputs[0].as_mut().unwrap();
        brewer.kind = InventoryKind::Brewer;
        let (source, target) = (input.inventory, brewer.inventory);
        host.level.block_entity(target).with_items(5);
        let medicine = MEDICINE.stack(&host, 1).unwrap();
        assert!(crate::guide::blocks_vanilla_station(&medicine));
        stock_cargo_slot(&mut host, source, medicine.clone());

        // A veto by another listener still leaves the medicine in the source.
        for allow in [false, true] {
            let mut checks = 0;
            let moved = route(
                &mut host,
                level,
                &input,
                &outputs[..1],
                0,
                |_, from, to, stack| {
                    checks += 1;
                    assert_eq!((from, to, stack), (source, target, &medicine));
                    assert!(cargo_item_move(level, from, to, id));
                    assert!(cargo_stack_move(level, from, to, stack));
                    allow
                },
            );
            assert_eq!(checks, 1);
            assert_eq!(moved, allow.then_some(0));
            assert_eq!(cargo_test_slot(&host, source), (!allow).then_some(&medicine));
            let slots = &host
                .level
                .block_entity_at(target)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots;
            assert_eq!(slots[0].as_ref(), allow.then_some(&medicine));
            assert!(!cargo_item_move(level, source, target, id));
            assert!(!cargo_stack_move(level, source, target, &medicine));
        }
    }

    #[test]
    fn cargo_policy_scopes_both_callbacks_to_the_exact_shipment() {
        let (mut host, item, mut input, mut outputs) = round_robin_fixture();
        input.kind = InventoryKind::from_block("minecraft:hopper").unwrap();
        outputs[0].as_mut().unwrap().kind = InventoryKind::Factory { smeltery: false };
        let level = host.level.level();
        let other = LevelRef::new(
            level.epoch(),
            mod_api::__private::dimension_key("minecraft:the_nether"),
        );
        let id = "minecraft:stone";
        stock_cargo_slot(&mut host, input.inventory, ItemStack::new(item, 2).unwrap());
        let moved = route(
            &mut host,
            level,
            &input,
            &outputs[..1],
            0,
            |_, from, to, selected| {
                assert!(!cargo_item_move(other, from, to, id));
                assert!(!cargo_item_move(level, to, from, id));
                assert!(!cargo_item_move(level, from, to, "minecraft:dirt"));
                assert!(!cargo_stack_move(level, from, to, selected));
                assert!(cargo_item_move(level, from, to, id));
                assert!(!cargo_item_move(level, from, to, id));

                // Simulate a nested query that is denied before its second callback.
                with_cargo_check(level, to, from, id.into(), selected, || {
                    assert!(!cargo_stack_move(level, from, to, selected));
                    assert!(cargo_item_move(level, to, from, id));
                });

                let mut marked = selected.clone();
                marked
                    .set_components(Compound::from([(
                        "minecraft:custom_name".into(),
                        Tag::String("Other shipment".into()),
                    )]))
                    .unwrap();
                assert!(!cargo_stack_move(other, from, to, selected));
                assert!(!cargo_stack_move(level, to, from, selected));
                assert!(!cargo_stack_move(level, from, to, &ItemStack::of(item)));
                assert!(!cargo_stack_move(level, from, to, &marked));
                let mut damaged = selected.clone();
                damaged.set_damage(1);
                assert!(!cargo_stack_move(level, from, to, &damaged));
                assert!(cargo_stack_move(level, from, to, selected));
                assert!(!cargo_stack_move(level, from, to, selected));
                true
            },
        );
        assert_eq!(moved, Some(0));
    }

    #[test]
    fn cargo_brewing_ingredient_preserves_components_and_retries_both_stack_limits() {
        let mut host = FakeHost::new();
        let material = Identifier::parse("minecraft:dirt").unwrap();
        host.registries.resolve_items([material.clone()]).unwrap();
        let dirt = host.item_key(&material).unwrap();
        let mut incoming = ItemStack::new(dirt, 3).unwrap();
        incoming
            .set_components(Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("cargo", Tag::Int(7))]),
            )]))
            .unwrap();
        let resource = ItemResource::of(&incoming);
        let brewer = InventoryKind::from_block("minecraft:brewing_stand").unwrap();
        assert_eq!(brewer.insert(&host, 5, &incoming), 3..4);
        assert_eq!(brewer.extract(5), 0..3);

        assert_eq!(
            insert_direct_slot(&incoming, &resource, None, |replacement| {
                assert_eq!(replacement, incoming);
                Ok(true)
            }),
            Ok(3)
        );

        let held = resource.to_stack(63);
        let mut proposals = Vec::new();
        assert_eq!(
            insert_direct_slot(&incoming, &resource, held, |replacement| {
                assert!(resource.matches(&replacement));
                let count = replacement.count();
                proposals.push(count);
                match count {
                    66 => Err(StackWriteError::CountExceeded { maximum: 65 }.into()),
                    65 => Err(BlockEntityItemError::StackTooLarge { count, limit: 64 }),
                    64 => Ok(true),
                    _ => panic!("unexpected write count {count}"),
                }
            }),
            Ok(1)
        );
        assert_eq!(proposals, [66, 65, 64]);
        assert_eq!(
            insert_direct_slot(&incoming, &resource, ItemStack::new(dirt, 1), |_| {
                panic!("a different component patch must never be overwritten")
            }),
            Ok(0)
        );
        assert_eq!(
            insert_direct_slot(&incoming, &resource, resource.to_stack(64), |stack| {
                Err(BlockEntityItemError::StackTooLarge {
                    count: stack.count(),
                    limit: 64,
                })
            }),
            Ok(0)
        );
    }

    #[test]
    fn restored_potion_filters_use_the_base_type_for_every_paper_potion_material() {
        let mut host = FakeHost::new();
        let materials = [
            "minecraft:potion",
            "minecraft:splash_potion",
            "minecraft:lingering_potion",
            "minecraft:tipped_arrow",
        ];
        host.registries
            .resolve_items(materials.map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        for material in materials {
            let make = |potion: &str, color: i32| {
                let mut stack = ItemStack::new(item_key(&host, material).unwrap(), 1).unwrap();
                stack
                    .set_components(Compound::from([(
                        "minecraft:potion_contents".into(),
                        Tag::compound([
                            ("potion", Tag::String(potion.into())),
                            ("custom_color", Tag::Int(color)),
                        ]),
                    )]))
                    .unwrap();
                stack
            };
            let filter = restored_filter(&host, &make("minecraft:poison", 0));
            assert!(filter.accepts(&host, &make("poison", 0x1e21d3)));
            assert!(!filter.accepts(&host, &make("minecraft:strong_poison", 0)));
            assert!(!filter.accepts(&host, &make("minecraft:water", 0)));
        }
    }

    #[test]
    fn restored_cargo_filters_treat_explicit_default_components_as_plain_items() {
        let (mut host, item, _, _) = round_robin_fixture();
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component("minecraft:stone", limit, Tag::Int(64));
        let plain = ItemStack::of(item);
        let mut saved = plain.clone();
        saved
            .set_components(Compound::from([(limit.into(), Tag::Int(64))]))
            .unwrap();
        let mut custom = plain.clone();
        custom
            .set_components(Compound::from([(limit.into(), Tag::Int(16))]))
            .unwrap();
        let mut filter = restored_filter(&host, &saved);
        for blacklist in [false, true] {
            filter.blacklist = blacklist;
            assert_eq!(filter.accepts(&host, &plain), !blacklist);
            assert_eq!(filter.accepts(&host, &saved), !blacklist);
            assert_eq!(filter.accepts(&host, &custom), blacklist);
        }
        assert!(restored_filter(&host, &plain).accepts(&host, &saved));
    }

    #[test]
    fn cargo_does_not_erase_custom_data_when_a_plain_partial_has_default_components() {
        let (mut host, item, input, outputs) = round_robin_fixture();
        let level = host.level.level();
        let first = outputs[0].as_ref().unwrap().inventory;
        let second = outputs[1].as_ref().unwrap().inventory;
        let limit = "minecraft:max_stack_size";
        host.registries
            .item_component("minecraft:stone", limit, Tag::Int(64));
        let mut resident = ItemStack::new(item, 60).unwrap();
        resident
            .set_components(Compound::from([(limit.into(), Tag::Int(64))]))
            .unwrap();
        let mut shipment = ItemStack::new(item, 4).unwrap();
        shipment
            .set_components(Compound::from([(
                "minecraft:custom_data".into(),
                Tag::compound([("batch", Tag::Int(51))]),
            )]))
            .unwrap();
        stock_cargo_slot(&mut host, input.inventory, shipment.clone());
        stock_cargo_slot(&mut host, first, resident.clone());
        assert_eq!(
            route(&mut host, level, &input, &outputs[..1], 0, |_, _, _, _| {
                true
            }),
            None
        );
        assert_eq!(cargo_test_slot(&host, input.inventory), Some(&shipment));
        assert_eq!(cargo_test_slot(&host, first), Some(&resident));
        assert_eq!(
            route(&mut host, level, &input, &outputs, 0, |_, _, _, _| true),
            Some(2)
        );
        assert_eq!(cargo_test_slot(&host, input.inventory), None);
        assert_eq!(cargo_test_slot(&host, first), Some(&resident));
        assert_eq!(cargo_test_slot(&host, second), Some(&shipment));
    }

    #[test]
    fn cargo_compares_vanilla_subjects_with_the_registered_sample_after_reload() {
        use crate::items::{TIN_DUST, text};

        let (host, _, _, _) = cargo_fixture(&[TIN_DUST.material()]);
        let mut sample = TIN_DUST.stack(&host, 1).unwrap();
        let renamed = Compound::from([(
            "minecraft:custom_name".into(),
            text("Warehouse", "gold", false),
        )]);
        sample.apply_components(&renamed).unwrap();
        let mut vanilla = ItemStack::of(sample.item());
        vanilla.apply_components(&renamed).unwrap();
        let mut canonical = ItemStack::of(sample.item());
        canonical
            .apply_components(&Compound::from([(
                "minecraft:custom_name".into(),
                text("Tin Dust", "gold", false),
            )]))
            .unwrap();
        let stock = TIN_DUST.stack(&host, 1).unwrap();
        let mut filter = restored_filter(&host, &sample);
        for lore in [false, true] {
            filter.lore = lore;
            for blacklist in [false, true] {
                filter.blacklist = blacklist;
                assert_eq!(filter.accepts(&host, &vanilla), blacklist);
                assert_eq!(filter.accepts(&host, &canonical), !blacklist);
                assert_eq!(filter.accepts(&host, &stock), !blacklist);
            }
        }
        // A vanilla sample has no registered template. Paper uses the live
        // metadata in this direction, even when the subject is registered.
        let reverse = restored_filter(&host, &vanilla);
        assert!(reverse.accepts(&host, &sample));
        assert!(!reverse.accepts(&host, &stock));
    }

    #[test]
    fn renamed_dust_does_not_turn_into_sugar_when_other_outputs_are_full() {
        use crate::items::{TIN_DUST, text};

        let (mut host, stone, source, outputs) = cargo_fixture(&[TIN_DUST.material()]);
        let level = host.level.level();
        let [sugar_bin, full, fallback] = outputs
            .each_ref()
            .map(|out| out.as_ref().unwrap().inventory);
        let renamed = Compound::from([(
            "minecraft:custom_name".into(),
            text("Warehouse", "gold", false),
        )]);
        let mut dust = TIN_DUST.stack(&host, 6).unwrap();
        dust.apply_components(&renamed).unwrap();
        let mut sugar = ItemStack::new(dust.item(), 61).unwrap();
        sugar.apply_components(&renamed).unwrap();
        stock_cargo_slot(&mut host, source.inventory, dust.clone());
        stock_cargo_slot(&mut host, sugar_bin, sugar.clone());
        stock_cargo_slot(&mut host, full, ItemStack::new(stone, 64).unwrap());
        assert_eq!(
            route(&mut host, level, &source, &outputs[..2], 0, |_, _, _, _| {
                true
            }),
            None
        );
        assert_eq!(cargo_test_slot(&host, sugar_bin), Some(&sugar));
        assert_eq!(cargo_test_slot(&host, source.inventory), Some(&dust));
        assert_eq!(
            route(&mut host, level, &source, &outputs, 0, |_, _, _, _| true),
            Some(0)
        );
        assert_eq!(cargo_test_slot(&host, sugar_bin), Some(&sugar));
        assert_eq!(cargo_test_slot(&host, fallback), Some(&dust));
        assert_eq!(cargo_test_slot(&host, source.inventory), None);
    }

    fn warehouse_stack(item: ItemKey, id: &str, count: u32) -> ItemStack {
        let mut stack = ItemStack::new(item, count).unwrap();
        stack
            .set_components(Compound::from([
                (
                    "minecraft:custom_data".into(),
                    Tag::compound([(
                        "PublicBukkitValues",
                        Tag::compound([("slimefun:slimefun_item", Tag::String(id.into()))]),
                    )]),
                ),
                (
                    "minecraft:custom_name".into(),
                    Tag::String("Warehouse".into()),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![Tag::String("Batch".into())]),
                ),
            ]))
            .unwrap();
        stack
    }

    #[test]
    fn cargo_filters_compare_unregistered_wrappers_by_live_meta_in_one_direction() {
        let (host, stone, _, _) = cargo_fixture(&[crate::items::TIN_DUST.material()]);
        let sugar = item_key(&host, crate::items::TIN_DUST.material()).unwrap();
        let tin = warehouse_stack(sugar, "TIN_DUST", 8);
        let old = warehouse_stack(sugar, "OLD_DUST", 1);
        let other = warehouse_stack(sugar, "LEGACY_DUST", 4);
        // A filter sample is the second argument. A registered sample refuses
        // different IDs. With a missing addon, the same comparison can reverse.
        assert!(!restored_filter(&host, &tin).accepts(&host, &old));
        assert!(
            !restored_filter(&host, &tin).accepts(&host, &warehouse_stack(sugar, "ZINC_DUST", 1))
        );
        assert!(!similar(&host, &tin, &old, true));
        assert!(!similar(&host, &other, &old, true));
        let mut filter = restored_filter(&host, &old);
        let changed = |mut stack: ItemStack, key: &str, value: Tag| {
            stack
                .apply_components(&Compound::from([(key.into(), value)]))
                .unwrap();
            stack
        };
        let different_name = changed(
            other.clone(),
            "minecraft:custom_name",
            Tag::String("Other".into()),
        );
        let different_lore = changed(other.clone(), "minecraft:lore", Tag::List(vec![]));
        let different_model = changed(other.clone(), "minecraft:custom_model_data", Tag::Int(7));
        let same_id = changed(
            old.clone(),
            "minecraft:custom_name",
            Tag::String("Renamed".into()),
        );
        for blacklist in [false, true] {
            filter.blacklist = blacklist;
            for lore in [false, true] {
                filter.lore = lore;
                for subject in [&tin, &other, &same_id] {
                    assert_eq!(filter.accepts(&host, subject), !blacklist);
                }
                for subject in [
                    &different_name,
                    &different_model,
                    &warehouse_stack(stone, "OLD_DUST", 1),
                ] {
                    assert_eq!(filter.accepts(&host, subject), blacklist);
                }
                assert_eq!(filter.accepts(&host, &different_lore), lore == blacklist);
            }
        }
    }

    #[test]
    fn cargo_partial_merge_keeps_the_resident_id_and_only_the_remainder_keeps_the_old_id() {
        let (mut host, _, input, outputs) = cargo_fixture(&[crate::items::TIN_DUST.material()]);
        let level = host.level.level();
        let sugar = item_key(&host, crate::items::TIN_DUST.material()).unwrap();
        let first = outputs[0].as_ref().unwrap().inventory;
        let second = outputs[1].as_ref().unwrap().inventory;
        for (shipment, resident, merged) in [
            ("OLD_DUST", "TIN_DUST", true),
            ("OLD_DUST", "LEGACY_DUST", true),
            ("TIN_DUST", "OLD_DUST", false),
        ] {
            stock_cargo_slot(
                &mut host,
                input.inventory,
                warehouse_stack(sugar, shipment, 8),
            );
            stock_cargo_slot(&mut host, first, warehouse_stack(sugar, resident, 61));
            host.level
                .block_entity(second)
                .items
                .as_mut()
                .unwrap()
                .slots[0] = None;
            assert_eq!(
                route(&mut host, level, &input, &outputs[..2], 0, |_, _, _, _| {
                    true
                }),
                Some(0)
            );
            assert_eq!(cargo_test_slot(&host, input.inventory), None);
            let moved = if merged { 3 } else { 0 };
            // Paper grows the destination, so only the unmerged part retains
            // the shipment's metadata, including its Slimefun ID.
            assert_eq!(
                cargo_test_slot(&host, first),
                Some(&warehouse_stack(sugar, resident, 61 + moved))
            );
            assert_eq!(
                cargo_test_slot(&host, second),
                Some(&warehouse_stack(sugar, shipment, 8 - moved))
            );
        }
    }

    #[test]
    fn a_partial_merge_refilters_the_original_remainder_before_advancing_the_cursor() {
        let networks = Mutex::new(Networks::default());
        let (mut host, _, _, [plain, _, _]) = cargo_fixture(&[crate::items::TIN_DUST.material()]);
        let [(input, [filtered]), _] = overlapping_cargo_routes(&mut host, &networks, false);
        let level = host.level.level();
        let sugar = item_key(&host, crate::items::TIN_DUST.material()).unwrap();
        let first = plain.as_ref().unwrap().inventory;
        let mut outputs = [plain, filtered];
        let node = outputs[1].as_mut().unwrap();
        let second = node.inventory;
        node.options.blacklist = false;
        node.options.filters.insert(
            FILTER_SLOTS[0],
            warehouse_stack(sugar, "TIN_DUST", 1).to_nbt(&host).unwrap(),
        );
        stock_cargo_slot(
            &mut host,
            input.inventory,
            warehouse_stack(sugar, "OLD_DUST", 8),
        );
        stock_cargo_slot(&mut host, first, warehouse_stack(sugar, "TIN_DUST", 61));

        // CargoNetworkTask passes the unmerged stack to the next filter. Only
        // the three units that fit in the first slot acquire its registered ID.
        let mut attempts = Vec::new();
        let next = route(&mut host, level, &input, &outputs, 0, |_, _, to, _| {
            attempts.push(to);
            true
        });
        assert_eq!(next, None);
        assert_eq!(attempts, [first]);
        let full = warehouse_stack(sugar, "TIN_DUST", 64);
        let remainder = warehouse_stack(sugar, "OLD_DUST", 5);
        assert_eq!(cargo_test_slot(&host, first), Some(&full));
        assert_eq!(cargo_test_slot(&host, second), None);
        assert_eq!(cargo_test_slot(&host, input.inventory), Some(&remainder));

        let node = outputs[1].as_mut().unwrap();
        node.options.blacklist = true;
        let filter = node.filter.as_ref().unwrap();
        networks.lock().unwrap().invalidate_cargo_configuration(
            filter.network.0,
            node.pos,
            filter.block,
        );
        assert_eq!(
            route(&mut host, level, &input, &outputs, 0, |_, _, _, _| true),
            Some(0)
        );
        assert_eq!(cargo_test_slot(&host, first), Some(&full));
        assert_eq!(cargo_test_slot(&host, second), Some(&remainder));
        assert_eq!(cargo_test_slot(&host, input.inventory), None);
    }

    #[test]
    fn restored_backpack_filters_keep_papers_registered_tier_shortcut() {
        use crate::backpacks::{MEDIUM_BACKPACK, SMALL_BACKPACK};

        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse(SMALL_BACKPACK.material()).unwrap()])
            .unwrap();
        let make = |kind: crate::items::Kind, label: &str| {
            let mut stack = kind.stack(&host, 1).unwrap();
            stack
                .apply_components(&Compound::from([(
                    "minecraft:lore".into(),
                    Tag::List(vec![crate::items::text(label, "gray", false)]),
                )]))
                .unwrap();
            stack
        };
        let first = make(SMALL_BACKPACK, "ID: 2728cc32-8191-44e7-86c9-2120aa3896c4#1");
        let other_owner = "ID: 23938676-252c-4992-9a7a-1879732cdbe0#8";
        let filter = restored_filter(&host, &first);
        assert!(filter.accepts(&host, &make(SMALL_BACKPACK, other_owner)));
        assert!(!filter.accepts(&host, &make(MEDIUM_BACKPACK, other_owner)));
    }

    #[test]
    fn restored_lore_filters_ignore_only_the_soulbound_line_and_use_papers_model_number() {
        let mut host = FakeHost::new();
        let id = "minecraft:stick";
        host.registries
            .resolve_items([Identifier::parse(id).unwrap()])
            .unwrap();
        let make = |lines: Vec<Tag>, model: Tag| {
            let mut stack = ItemStack::new(item_key(&host, id).unwrap(), 1).unwrap();
            stack
                .set_components(Compound::from([
                    ("minecraft:lore".into(), Tag::List(lines)),
                    ("minecraft:custom_model_data".into(), model),
                ]))
                .unwrap();
            stack
        };
        let label = crate::items::text("Cargo", "green", false);
        let gray = crate::items::text("Soulbound", "gray", false);
        let model = |primary: f32, secondary: f32| {
            Tag::compound([(
                "floats",
                Tag::List(vec![
                    Tag::Float(primary.to_bits()),
                    Tag::Float(secondary.to_bits()),
                ]),
            )])
        };
        let original = make(vec![label.clone()], model(12.0, 5.0));
        let filter = restored_filter(&host, &original);
        assert!(filter.accepts(
            &host,
            &make(vec![label.clone(), gray.clone()], model(12.9, 1.0))
        ));
        assert!(!filter.accepts(
            &host,
            &make(
                vec![label.clone(), crate::items::text("Soulbound", "red", false)],
                model(12.0, 5.0)
            )
        ));
        assert!(!filter.accepts(&host, &make(vec![label], model(13.0, 5.0))));
        let gray_only = restored_filter(&host, &make(vec![gray], model(12.0, 5.0)));
        assert!(!gray_only.accepts(&host, &make(Vec::new(), model(12.0, 5.0))));
    }

    #[test]
    fn restored_mixed_lore_keeps_whitelist_blacklist_and_smart_fill_routing() {
        let (mut host, stone, mut source, outputs) = round_robin_fixture();
        let level = host.level.level();
        let [first, fallback, _] = outputs
            .each_ref()
            .map(|out| out.as_ref().unwrap().inventory);
        let label = crate::items::text("Warehouse", "aqua", false);
        let line = |s: &str| Tag::String(s.into());
        let plain = |s: &str| Tag::compound([("text", line(s))]);
        let wrapped = |s: &str| Tag::compound([("", line(s))]);
        let make = |count, lines| {
            let mut stack = ItemStack::new(stone, count).unwrap();
            stack
                .set_components(Compound::from([(
                    "minecraft:lore".into(),
                    Tag::List(lines),
                )]))
                .unwrap();
            stack
        };
        let saved = make(
            64,
            vec![wrapped("A"), label.clone(), wrapped("§7Soulbound")],
        );
        let shipment = make(3, vec![plain("A"), label.clone()]);
        let other = make(3, vec![plain("B"), label.clone()]);
        let styled = make(3, vec![plain("A"), label.clone(), plain("§cSoulbound")]);
        let bound = make(3, vec![plain("A"), label.clone(), plain("§7Soulbound")]);
        let mut filter = restored_filter(&host, &saved);
        for blacklist in [false, true] {
            filter.blacklist = blacklist;
            assert_eq!(filter.accepts(&host, &shipment), !blacklist);
            assert_eq!(filter.accepts(&host, &bound), !blacklist);
            assert_eq!(filter.accepts(&host, &other), blacklist);
            assert_eq!(filter.accepts(&host, &styled), blacklist);
            let malformed = Tag::compound([("", line("A")), ("other", Tag::Int(1))]);
            assert_eq!(
                filter.accepts(&host, &make(1, vec![malformed, label.clone()])),
                blacklist
            );
        }

        // A full equivalent stack stops Smart-Filling on this output, even
        // when the next slot is empty. The original components travel intact.
        source.options.smart_fill = true;
        host.level.block_entity(first).with_items(2);
        stock_cargo_slot(&mut host, first, saved.clone());
        stock_cargo_slot(&mut host, source.inventory, shipment.clone());
        assert_eq!(
            route(&mut host, level, &source, &outputs, 0, |_, _, _, _| true),
            Some(2)
        );
        assert_eq!(cargo_test_slot(&host, source.inventory), None);
        assert_eq!(cargo_test_slot(&host, first), Some(&saved));
        assert_eq!(cargo_test_slot(&host, fallback), Some(&shipment));
    }

    #[test]
    fn cargo_does_not_merge_split_soulbound_text_into_a_plain_batch() {
        let (mut host, stone, input, outputs) = round_robin_fixture();
        let level = host.level.level();
        let [first, second, _] = outputs
            .each_ref()
            .map(|output| output.as_ref().unwrap().inventory);
        let batch = |last: Option<Tag>| {
            let mut stack = ItemStack::new(stone, 3).unwrap();
            let mut lines = vec![crate::items::text("Warehouse", "aqua", false)];
            lines.extend(last);
            stack
                .set_components(Compound::from([(
                    "minecraft:lore".into(),
                    Tag::List(lines),
                )]))
                .unwrap();
            stack
        };
        let resident = batch(None);
        let bound = batch(Some(crate::items::text("Soulbound", "gray", false)));
        // CraftChatMessage inserts a reset before the unstyled child. The
        // resulting §7Soul§rbound is not the line SlimefunUtils.equalsLore skips.
        let split = batch(Some(Tag::compound([
            ("text", Tag::String("Soul".into())),
            ("color", Tag::String("gray".into())),
            ("extra", Tag::List(vec![Tag::String("bound".into())])),
        ])));
        let mut filter = restored_filter(&host, &resident);
        for blacklist in [false, true] {
            filter.blacklist = blacklist;
            assert_eq!(filter.accepts(&host, &bound), !blacklist);
            assert_eq!(filter.accepts(&host, &split), blacklist);
        }
        filter.lore = false;
        assert!(!filter.accepts(&host, &split));

        stock_cargo_slot(&mut host, first, resident.clone());
        stock_cargo_slot(&mut host, input.inventory, split.clone());
        assert_eq!(
            route(&mut host, level, &input, &outputs, 0, |_, _, _, _| true),
            Some(2)
        );
        assert_eq!(cargo_test_slot(&host, input.inventory), None);
        assert_eq!(cargo_test_slot(&host, first), Some(&resident));
        assert_eq!(cargo_test_slot(&host, second), Some(&split));
    }

    #[test]
    fn cargo_filters_compare_saved_names_using_paper_legacy_components() {
        let (host, stone, _, _) = round_robin_fixture();
        let literal = |s: &str| Tag::String(s.into());
        let named = |name| {
            let mut stack = ItemStack::of(stone);
            stack
                .set_components(Compound::from([("minecraft:custom_name".into(), name)]))
                .unwrap();
            stack
        };
        // Expected legacy strings from Paper 26.2 CraftChatMessage.fromComponent.
        let cases = [
            (
                Tag::compound([("text", literal("Tin")), ("color", literal("#1ab2cd"))]),
                "§x§1§A§B§2§C§DTin",
            ),
            (
                Tag::compound([
                    (
                        "score",
                        Tag::compound([("name", literal("@s")), ("objective", literal("order"))]),
                    ),
                    ("color", literal("green")),
                    ("extra", Tag::List(vec![literal("Tin")])),
                ]),
                "§a§rTin",
            ),
            (
                Tag::compound([
                    ("nbt", literal("stage")),
                    ("storage", literal("warehouse:order")),
                    ("extra", Tag::List(vec![literal("Batch")])),
                ]),
                "Batch",
            ),
            (
                Tag::compound([("sprite", literal("minecraft:item/stone"))]),
                "[item/stone]",
            ),
            (
                Tag::compound([
                    ("sprite", literal("custom:stone")),
                    ("atlas", literal("custom:blocks")),
                ]),
                "[custom:stone@custom:blocks]",
            ),
            (
                Tag::compound([("player", literal("Henry"))]),
                "[Henry head]",
            ),
            (
                Tag::compound([(
                    "player",
                    Tag::compound([("id", Tag::IntArray(vec![1, 2, 3, 4]))]),
                )]),
                "[unknown player head]",
            ),
            (
                Tag::compound([
                    ("player", literal("Henry")),
                    ("fallback", crate::items::text("Stone", "green", false)),
                ]),
                "Stone",
            ),
        ];
        for (name, expected) in cases {
            let filter = restored_filter(&host, &named(name));
            assert!(
                filter.accepts(&host, &named(literal(expected))),
                "{expected}"
            );
            assert!(!filter.accepts(&host, &named(literal(&format!("{expected}!")))));
        }
        // A missing source cannot turn a malformed reference into its visible suffix.
        let filter = restored_filter(&host, &named(literal("Batch")));
        let no_source = Tag::compound([
            ("nbt", literal("stage")),
            ("extra", Tag::List(vec![literal("Batch")])),
        ]);
        assert!(!filter.accepts(&host, &named(no_source)));
    }

    #[test]
    fn restored_filter_compares_paper_text_instead_of_the_component_tag_shape() {
        let mut host = FakeHost::new();
        let id = "minecraft:stick";
        host.registries
            .resolve_items([Identifier::parse(id).unwrap()])
            .unwrap();
        let make = |name: Tag, line: Tag| {
            let mut stack = ItemStack::new(item_key(&host, id).unwrap(), 1).unwrap();
            stack
                .set_components(Compound::from([
                    ("minecraft:custom_name".into(), name),
                    ("minecraft:lore".into(), Tag::List(vec![line])),
                ]))
                .unwrap();
            stack
        };
        let original = make(
            Tag::String("Archived Cargo".into()),
            crate::items::text("Restricted", "green", false),
        );
        let name = Tag::compound([
            ("text", Tag::String("Archived Cargo".into())),
            ("italic", Tag::Byte(0)),
        ]);
        let equivalent = Tag::compound([
            ("text", Tag::String("".into())),
            (
                "extra",
                Tag::List(vec![Tag::compound([
                    ("text", Tag::String("Restricted".into())),
                    ("color", Tag::String("#55ff55".into())),
                ])]),
            ),
        ]);
        let filter = restored_filter(&host, &original);
        assert!(filter.accepts(&host, &make(name.clone(), equivalent)));
        assert!(!filter.accepts(
            &host,
            &make(name, crate::items::text("Restricted", "aqua", false))
        ));

        let literal = |text: &str| Tag::String(text.into());
        let colored_lore = |contents_field, color| {
            Tag::compound([
                (contents_field, literal("warehouse.control.key")),
                ("color", literal(color)),
                ("extra", Tag::List(vec![literal(" 后缀")])),
            ])
        };
        let original = make(
            crate::items::text("@s", "gray", false),
            colored_lore("text", "aqua"),
        );
        let filter = restored_filter(&host, &original);
        let selector = Tag::compound([("selector", literal("@s")), ("color", literal("gray"))]);
        let keybind = colored_lore("keybind", "aqua");
        assert_eq!(
            render_paper_text(&keybind, Some(&host)).as_deref(),
            Some("§bwarehouse.control.key§r 后缀")
        );
        assert!(filter.accepts(&host, &make(selector.clone(), keybind)));
        assert!(!filter.accepts(&host, &make(selector, colored_lore("keybind", "gray"))));
    }

    #[test]
    fn cargo_compares_translatable_item_meta_using_paper_formatting() {
        use mod_api::{
            BackendRef, Host,
            prelude::{ConfigServerHost, ItemsHost},
        };

        struct TestServer {
            game: FakeHost,
            language_available: bool,
        }
        impl Host for TestServer {
            fn backend(&self) -> Option<BackendRef<'_>> {
                self.game.backend()
            }
        }
        impl ServerHost for TestServer {}
        mod_api::impl_host_areas!(TestServer, except(items));
        mod_api::impl_server_host_areas!(TestServer, except(config));
        impl ItemsHost for TestServer {
            fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
                self.game.item_key(id)
            }
            fn item_default_component(&self, item: ItemKey, component: &str) -> Option<Tag> {
                self.game.item_default_component(item, component)
            }
        }
        impl ConfigServerHost for TestServer {
            fn server_default_translation(&self, key: &str) -> Option<Option<String>> {
                self.language_available.then(|| match key {
                    "item.minecraft.apple" => Some("Apple".into()),
                    "chat.type.text" => Some("<%s> %s".into()),
                    _ => None,
                })
            }
        }

        let mut host = TestServer {
            game: FakeHost::new(),
            language_available: true,
        };
        let id = Identifier::parse("minecraft:stick").unwrap();
        host.game.registries.resolve_items([id.clone()]).unwrap();
        let item = host.item_key(&id).unwrap();
        let stack = |name: Tag, line: Tag| {
            let mut stack = ItemStack::new(item, 1).unwrap();
            stack
                .set_components(Compound::from([
                    ("minecraft:custom_name".into(), name),
                    ("minecraft:lore".into(), Tag::List(vec![line])),
                ]))
                .unwrap();
            stack
        };
        let literal = |value: &str| Tag::String(value.into());
        let apple = Tag::compound([
            ("translate", literal("item.minecraft.apple")),
            ("fallback", literal("苹果")),
        ]);
        let lore = Tag::compound([
            ("translate", literal("chat.type.text")),
            ("color", literal("aqua")),
            (
                "with",
                Tag::List(vec![crate::items::text("雪", "red", false), apple.clone()]),
            ),
            (
                "extra",
                Tag::List(vec![Tag::compound([("", literal(" 后缀"))])]),
            ),
        ]);
        assert_eq!(
            render_paper_text(&lore, Some(&host)).as_deref(),
            Some("§b<雪> Apple§r 后缀")
        );
        let archive = stack(literal("Apple"), literal("§b<雪> Apple§r 后缀"));
        let filter = restored_filter(&host, &archive);
        let translated = stack(apple.clone(), lore.clone());
        assert!(filter.accepts(&host, &translated));
        assert_eq!(
            component(&translated, "minecraft:custom_name"),
            Some(&apple)
        );
        assert_eq!(paper_lore(&translated), Some([lore].as_slice()));

        let unmatched = literal("warehouse.item.missing");
        for (fallback, with, expected) in [
            (None, vec![], "warehouse.item.missing"),
            (Some("锡粉"), vec![], "锡粉"),
            (
                Some("%2$s / %1$s / %s / %%"),
                vec![literal("雪"), literal("锡")],
                "锡 / 雪 / 雪 / %",
            ),
            (Some("Value %s!"), vec![], "Value %s!"),
            (Some("Value %d!"), vec![Tag::Int(9)], "Value %d!"),
            (
                Some("%s / %s / %s / %s"),
                vec![
                    Tag::Byte(1),
                    Tag::compound([("", Tag::Float(123.0f32.to_bits()))]),
                    Tag::Double(1.0e20f64.to_bits()),
                    Tag::Int(9),
                ],
                "1 / 123.0 / 1.0E20 / 9",
            ),
        ] {
            let mut tag = Compound::from([
                ("translate".into(), unmatched.clone()),
                ("with".into(), Tag::List(with)),
            ]);
            if let Some(fallback) = fallback {
                tag.insert("fallback".into(), literal(fallback));
            }
            assert_eq!(
                render_paper_text(&Tag::Compound(tag), Some(&host)).as_deref(),
                Some(expected)
            );
        }

        let too_long = Tag::compound([
            ("translate", unmatched),
            ("fallback", literal("%1$s%1$s")),
            (
                "with",
                Tag::List(vec![literal(&"x".repeat(MAX_LEGACY_TEXT / 2 + 1))]),
            ),
        ]);
        assert!(render_paper_text(&too_long, Some(&host)).is_none());

        host.language_available = false;
        assert!(!filter.accepts(&host, &translated));
        assert!(restored_filter(&host, &translated).accepts(&host, &translated));
    }

    #[test]
    fn smeltery_cargo_prefers_existing_partial_stacks_and_refuses_full_matching_inputs() {
        assert_eq!(smeltery_slots(8, |_| None), [4, 5, 0, 1, 6, 7]);
        assert_eq!(
            smeltery_slots(8, |slot| match slot {
                4 => Some((12, 64)),
                0 => Some((3, 64)),
                6 => Some((64, 64)),
                _ => None,
            }),
            [0, 4, 6]
        );
        assert!(smeltery_slots(8, |slot| (slot == 4).then_some((64, 64))).is_empty());
    }

    #[test]
    fn a_heated_pressure_chamber_preserves_the_empty_second_ingredient_slot() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let material = Identifier::parse("minecraft:sugar").unwrap();
        host.registries.resolve_items([material.clone()]).unwrap();
        let item = host.item_key(&material).unwrap();
        let source = [3, 70, 4];
        let target = [5, 70, 4];
        host.level.block_entity(source).with_items(1);
        host.level.block_entity(target).with_items(4);
        let terminal = |pos, kind| Terminal {
            pos,
            inventory: pos,
            kind,
            options: CargoSettings::legacy(0, true),
            filter: None,
        };
        let input = terminal(source, InventoryKind::Ordinary);
        let output = terminal(target, InventoryKind::HeatedPressure);
        let put = |host: &mut FakeHost, pos, slot, count| {
            host.level.block_entity(pos).items.as_mut().unwrap().slots[slot] =
                ItemStack::new(item, count);
        };
        let count = |host: &FakeHost, pos, slot: usize| {
            host.level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots[slot]
                .as_ref()
                .map_or(0, ItemStack::count)
        };
        let incoming = ItemStack::new(item, 2).unwrap();
        let deliver = |host: &mut FakeHost| {
            move_to_first(
                host,
                level,
                &input,
                TransferSource::InPlace(0),
                &output,
                &incoming,
                |_, from, to, _| {
                    assert_eq!((from, to), (source, target));
                    true
                },
            )
        };

        // Both Paper tiers expose input 19 and 20 as internal slots 0 and 1.
        // A full matching stack in 20 reserves 19 for the other ingredient.
        put(&mut host, source, 0, 2);
        put(&mut host, target, 1, 64);
        assert_eq!(deliver(&mut host), 0);
        assert_eq!(
            (
                count(&host, source, 0),
                count(&host, target, 0),
                count(&host, target, 1)
            ),
            (2, 0, 64)
        );
        // Space made in a matching stack is used before the earlier empty slot.
        put(&mut host, target, 1, 20);
        assert_eq!(deliver(&mut host), 2);
        assert_eq!((count(&host, target, 0), count(&host, target, 1)), (0, 22));
        // A stack smaller than the incoming stack does not take part in the preference.
        put(&mut host, source, 0, 2);
        put(&mut host, target, 1, 1);
        assert_eq!(deliver(&mut host), 2);
        assert_eq!((count(&host, target, 0), count(&host, target, 1)), (2, 1));
        assert_eq!(
            pressure_slots(4, 2, |slot| [Some(12), Some(3)][slot]),
            [1, 0]
        );
    }

    #[test]
    fn cargo_preserves_resident_metadata_when_merging_paper_similar_stacks() {
        use crate::items::{TIN_DUST, ZINC_DUST, text};

        let mut host = FakeHost::new();
        let level = host.level.level();
        host.registries
            .resolve_items(
                [TIN_DUST.material(), "minecraft:stone"].map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let source = [3, 70, 4];
        let target = [5, 70, 4];
        let terminal = |pos| Terminal {
            pos,
            inventory: pos,
            kind: InventoryKind::Ordinary,
            options: CargoSettings::legacy(0, true),
            filter: None,
        };
        let input = terminal(source);
        let mut smart_input = terminal(source);
        smart_input.options.smart_fill = true;
        let output = terminal(target);

        let paper_data = |batch: &'static str| {
            Tag::compound([(
                "PublicBukkitValues",
                Tag::compound([
                    ("slimefun:slimefun_item", Tag::String("TIN_DUST".into())),
                    ("pigeonqa:batch", Tag::String(batch.into())),
                ]),
            )])
        };
        let mut incoming = TIN_DUST.stack(&host, 8).unwrap();
        incoming
            .apply_components(&Compound::from([
                (
                    "minecraft:custom_name".into(),
                    text("Tin Dust", "gold", false),
                ),
                (
                    "minecraft:lore".into(),
                    Tag::List(vec![text("Paper warehouse", "gray", false)]),
                ),
                ("minecraft:custom_data".into(), paper_data("source")),
                // The original stack's own limit must not be used for the held target.
                ("minecraft:max_stack_size".into(), Tag::Int(16)),
            ]))
            .unwrap();
        let mut held = TIN_DUST.stack(&host, 60).unwrap();
        held.apply_components(&Compound::from([
            (
                "minecraft:lore".into(),
                Tag::List(vec![text("锡粉仓库", "gray", false)]),
            ),
            ("minecraft:custom_data".into(), paper_data("target")),
        ]))
        .unwrap();
        assert!(
            paper_text(component(&held, "minecraft:custom_name").unwrap())
                .unwrap()
                .contains("锡粉")
        );
        assert!(similar(&host, &held, &incoming, true));
        assert!(!ItemResource::of(&incoming).matches(&held));
        let blocker = ItemStack::new(item_key(&host, "minecraft:stone").unwrap(), 64).unwrap();
        host.level.block_entity(source).with_items(1);
        let slots = &mut host
            .level
            .block_entity(target)
            .with_items(4)
            .items
            .as_mut()
            .unwrap()
            .slots;
        slots.fill(Some(blocker));
        let put = |host: &mut FakeHost, pos, stack| {
            host.level.block_entity(pos).items.as_mut().unwrap().slots[0] = Some(stack);
        };
        let slot = |host: &FakeHost, pos| {
            host.level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots[0]
                .clone()
        };
        let deliver = |host: &mut FakeHost, input: &Terminal, stack: &ItemStack| {
            move_to_first(
                host,
                level,
                input,
                TransferSource::InPlace(0),
                &output,
                stack,
                |_, from, to, offered| {
                    assert_eq!((from, to, offered), (source, target, stack));
                    true
                },
            )
        };
        let remaining = incoming.clone().shrink(4).unwrap();
        let target_resource = ItemResource::of(&held);
        let full = target_resource.to_stack(64);
        for input in [&input, &smart_input] {
            put(&mut host, source, incoming.clone());
            put(&mut host, target, held.clone());
            assert_eq!(deliver(&mut host, input, &incoming), 4);
            assert_eq!(slot(&host, source), Some(remaining.clone()));
            assert_eq!(slot(&host, target), full);
        }

        // An offer made before the partial shipment cannot draw from the remainder.
        let partly_empty = ItemResource::of(&held).to_stack(58).unwrap();
        put(&mut host, target, partly_empty.clone());
        assert_eq!(deliver(&mut host, &input, &incoming), 0);
        assert_eq!(slot(&host, source), Some(remaining.clone()));
        assert_eq!(slot(&host, target), Some(partly_empty));

        // Refuse to copy the earlier target's components into a newly emptied slot.
        put(&mut host, target, held.clone());
        assert_eq!(
            move_to_first(
                &mut host,
                level,
                &input,
                TransferSource::InPlace(0),
                &output,
                &remaining,
                |host, _, _, _| {
                    let removed = host
                        .transaction(|host, tx| {
                            let storage = level.capability(host, &ITEMS, target, None).unwrap();
                            Ok::<_, ()>(storage.extract(host, tx, 0, &target_resource, 60))
                        })
                        .unwrap();
                    assert_eq!(removed, 60);
                    true
                }
            ),
            0
        );
        assert_eq!(slot(&host, source), Some(remaining.clone()));
        assert_eq!(slot(&host, target), Some(held.clone()));

        let zinc = ZINC_DUST.stack(&host, 60).unwrap();
        put(&mut host, target, zinc.clone());
        assert_eq!(deliver(&mut host, &input, &remaining), 0);
        assert_eq!(slot(&host, source), Some(remaining.clone()));
        assert_eq!(slot(&host, target), Some(zinc));

        host.level
            .block_entity(target)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = None;
        assert_eq!(deliver(&mut host, &input, &remaining), 4);
        assert_eq!(slot(&host, source), None);
        assert_eq!(slot(&host, target), Some(remaining));

        let vanilla = |count, batch, lore| {
            let mut stack = ItemStack::new(incoming.item(), count).unwrap();
            stack
                .apply_components(&Compound::from([
                    ("minecraft:custom_name".into(), text("货单", "gold", false)),
                    (
                        "minecraft:lore".into(),
                        Tag::List(vec![text(lore, "gray", false)]),
                    ),
                    (
                        "minecraft:custom_data".into(),
                        Tag::compound([(
                            "PublicBukkitValues",
                            Tag::compound([("pigeonqa:batch", Tag::Int(batch))]),
                        )]),
                    ),
                ]))
                .unwrap();
            stack
        };
        let vanilla_source = vanilla(8, 1, "原有说明");
        let vanilla_target = vanilla(60, 2, "原有说明");
        assert!(similar(&host, &vanilla_target, &vanilla_source, true));
        assert!(!ItemResource::of(&vanilla_source).matches(&vanilla_target));
        for input in [&input, &smart_input] {
            put(&mut host, source, vanilla_source.clone());
            put(&mut host, target, vanilla_target.clone());
            assert_eq!(deliver(&mut host, input, &vanilla_source), 4);
            assert_eq!(slot(&host, source), Some(vanilla(4, 1, "原有说明")));
            assert_eq!(slot(&host, target), Some(vanilla(64, 2, "原有说明")));
        }

        let different_lore = vanilla(60, 2, "不同说明");
        put(&mut host, source, vanilla_source.clone());
        put(&mut host, target, different_lore.clone());
        assert_eq!(deliver(&mut host, &input, &vanilla_source), 0);
        assert_eq!(slot(&host, source), Some(vanilla_source));
        assert_eq!(slot(&host, target), Some(different_lore));
    }

    #[test]
    fn only_the_moved_amount_leaves_source_and_a_stale_source_rolls_back_destination() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let material = Identifier::parse("minecraft:stone").unwrap();
        host.registries.resolve_items([material.clone()]).unwrap();
        let item = host.item_key(&material).unwrap();
        let source = [3, 70, 4];
        let target = [5, 70, 4];
        host.level
            .block_entity(source)
            .with_items(1)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = ItemStack::new(item, 3);
        host.level
            .block_entity(target)
            .with_items(1)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = ItemStack::new(item, 63);
        let terminal = |pos| Terminal {
            pos,
            inventory: pos,
            kind: InventoryKind::Ordinary,
            options: CargoSettings::legacy(0, true),
            filter: None,
        };
        let (input, output) = (terminal(source), terminal(target));
        let stack = ItemStack::new(item, 3).unwrap();
        let permit = |_: &mut dyn ServerHost, from, to, _: &ItemStack| {
            assert_eq!((from, to), (source, target));
            true
        };
        assert_eq!(
            move_to_first(&mut host, level, &input, TransferSource::InPlace(0), &output, &stack, permit),
            1
        );
        let count = |host: &FakeHost, pos| {
            host.level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots[0]
                .as_ref()
                .map_or(0, ItemStack::count)
        };
        assert_eq!((count(&host, source), count(&host, target)), (2, 64));
        host.level
            .block_entity(target)
            .items
            .as_mut()
            .unwrap()
            .slots[0] = None;
        assert_eq!(
            move_to_first(&mut host, level, &input, TransferSource::InPlace(0), &output, &stack, permit),
            0
        );
        assert_eq!((count(&host, source), count(&host, target)), (2, 0));
    }
}
