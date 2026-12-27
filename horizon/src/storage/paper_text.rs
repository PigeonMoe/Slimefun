// SPDX-License-Identifier: GPL-3.0-only

// NbtOps wraps strings in mixed lists as {"":"..."}. Horizon's SNBT parser
// rejects empty keys. Unwrap only direct lines of lore and text siblings,
// including those on items inside other items. Keep quoted bytes and escapes
// intact; the host still parses and upgrades the entire component.
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Slots,
    Slot,
    Stacks,
    Stack,
    Components,
    Lines,
    Text,
    Other,
}

impl Scope {
    fn component(name: &str) -> Self {
        match name {
            "minecraft:container" => Self::Slots,
            "minecraft:bundle_contents" | "minecraft:charged_projectiles" => Self::Stacks,
            "minecraft:lore" => Self::Lines,
            "minecraft:custom_name" | "minecraft:item_name" => Self::Text,
            _ => Self::Other,
        }
    }

    fn child(self, text: &mut &str) -> Option<Self> {
        match self {
            Self::Slots => return Some(Self::Slot),
            Self::Stacks => return Some(Self::Stack),
            Self::Lines => return Some(Self::Text),
            Self::Other => return Some(Self::Other),
            _ => {}
        }
        let (key, tail) = if text.starts_with(['\'', '"']) {
            let (key, tail) = quoted(text)?;
            (&key[1..key.len() - 1], tail)
        } else {
            let end = text.find([':', ',', '{', '}', '[', ']'])?;
            (text[..end].trim_ascii_end(), &text[end..])
        };
        *text = tail
            .trim_ascii_start()
            .strip_prefix(':')?
            .trim_ascii_start();
        Some(match (self, key) {
            (Self::Slot, "item") => Self::Stack,
            (Self::Stack, "components") => Self::Components,
            (Self::Components, name) => Self::component(name),
            (Self::Text, "extra") => Self::Lines,
            _ => Self::Other,
        })
    }

    fn container(self, open: u8) -> Self {
        let list = matches!(self, Self::Slots | Self::Stacks | Self::Lines);
        if list == (open == b'[') {
            self
        } else {
            Self::Other
        }
    }
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    let mut chars = text.char_indices();
    let (_, quote @ ('\'' | '"')) = chars.next()? else {
        return None;
    };
    while let Some((offset, ch)) = chars.next() {
        if ch == quote {
            return Some(text.split_at(offset + 1));
        }
        if ch == '\\' {
            chars.next()?;
        }
    }
    None
}

fn wrapped(text: &str) -> Option<(&str, &str)> {
    let key = text.strip_prefix('{')?.trim_ascii_start();
    let rest = key
        .strip_prefix("\"\"")
        .or_else(|| key.strip_prefix("''"))?;
    let value = rest
        .trim_ascii_start()
        .strip_prefix(':')?
        .trim_ascii_start();
    let (line, rest) = quoted(value)?;
    let tail = rest.trim_ascii_start().strip_prefix('}')?;
    tail.trim_ascii_start()
        .starts_with([',', ']'])
        .then_some((line, tail))
}

pub(super) fn normalize(name: &str, value: &str) -> Option<String> {
    let root = Scope::component(name);
    if root == Scope::Other || !(value.contains("\"\"") || value.contains("''")) {
        return None;
    }
    // Walk once, without recursion on the WASM stack. An unrelated subtree
    // stays opaque even if it contains keys named "components" or "extra".
    let mut parents: Vec<(Scope, u8)> = Vec::new();
    let mut text = value.trim_ascii_start();
    let mut remaining = value;
    let mut output = String::new();
    let mut start = true;
    while !text.is_empty() {
        let mut scope = Scope::Other;
        if start && !text.starts_with([']', '}']) {
            if let Some(&(parent, _)) = parents.last() {
                if parent == Scope::Lines
                    && let Some((line, tail)) = wrapped(text)
                {
                    output.push_str(&remaining[..remaining.len() - text.len()]);
                    output.push_str(line);
                    remaining = tail;
                    text = tail.trim_ascii_start();
                    start = false;
                    continue;
                }
                scope = parent.child(&mut text)?;
            } else {
                scope = root;
            }
        }
        start = false;
        let ch = text.chars().next()?;
        match ch {
            '\'' | '"' => {
                text = quoted(text)?.1.trim_ascii_start();
                continue;
            }
            '[' | '{' => {
                if parents.len() >= 512 {
                    return None;
                }
                parents.push((
                    scope.container(ch as u8),
                    if ch == '[' { b']' } else { b'}' },
                ));
                start = true;
            }
            ']' | '}' => {
                if parents.pop()?.1 != ch as u8 {
                    return None;
                }
                if parents.is_empty() {
                    if output.is_empty() || !text[1..].trim_ascii().is_empty() {
                        return None;
                    }
                    output.push_str(remaining);
                    return Some(output);
                }
            }
            ',' => start = true,
            _ => {}
        }
        text = text[ch.len_utf8()..].trim_ascii_start();
    }
    None
}
