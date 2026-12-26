// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    Compound, Host, ItemResource, ItemStack, LevelRef, ServerHost, SoundSource, SpawnReason, Tag,
    Text, Transaction, java_double_to_string,
};

use crate::{
    advanced_processing::matches_input,
    enchantment_machines::WITHER_PROOF_OBSIDIAN,
    hologram_projector::colored_lore,
    items::{ADVANCED_CIRCUIT_BOARD, ELECTRIC_MOTOR, Kind, REINFORCED_ALLOY_INGOT, item},
    network_recipes::{ANDROID_MEMORY_CORE, BLISTERING_INGOT_3, CARBONADO_EDGED_CAPACITOR},
    network_runtime::{paper_control_text, unwrap_list_item},
    recipes::{CraftingRecipe, Research, Stack},
};

item!(
    IRON_GOLEM_ASSEMBLER,
    "iron_block",
    "Iron Golem Assembler",
    "gold",
    None,
    None
);
item!(
    WITHER_ASSEMBLER,
    "obsidian",
    "Wither Assembler",
    "dark_purple",
    None,
    None
);
item!(
    _UI_BACKGROUND,
    "gray_stained_glass_pane",
    " ",
    "white",
    None,
    None
);

const GOLEM: Research = Research {
    id: "iron_golem_assembler",
    name: "Automated Iron Golems",
    cost: 30,
};
const WITHER: Research = Research {
    id: "wither_assembler",
    name: "Automated Wither Killer",
    cost: 35,
};
pub(crate) const RESEARCHES: &[Research] = &[GOLEM, WITHER];

const IRON: Kind = Kind::Vanilla("minecraft:iron_block");
const STAR: Kind = Kind::Vanilla("minecraft:nether_star");
pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: assembly_recipe(ADVANCED_CIRCUIT_BOARD, IRON),
        output: Stack {
            kind: IRON_GOLEM_ASSEMBLER,
            count: 1,
        },
        research: &GOLEM,
    },
    CraftingRecipe {
        inputs: assembly_recipe(STAR, WITHER_PROOF_OBSIDIAN),
        output: Stack {
            kind: WITHER_ASSEMBLER,
            count: 1,
        },
        research: &WITHER,
    },
];

const fn assembly_recipe(top: Kind, sides: Kind) -> [Option<Kind>; 9] {
    [
        Some(BLISTERING_INGOT_3),
        Some(top),
        Some(BLISTERING_INGOT_3),
        Some(sides),
        Some(ANDROID_MEMORY_CORE),
        Some(sides),
        Some(ELECTRIC_MOTOR),
        Some(REINFORCED_ALLOY_INGOT),
        Some(CARBONADO_EDGED_CAPACITOR),
    ]
}

pub(crate) const CAPACITY: u32 = 4_096;
pub(crate) const MENU_SLOTS: &[usize] = &[19, 28, 25, 34];
pub(crate) const HEAD: std::ops::Range<usize> = 0..2;
pub(crate) const BODY: std::ops::Range<usize> = 2..4;
const TICKER_PERIOD: u8 = 60;
const ENABLED: &str = "assembler_enabled";
const OFFSET: &str = "assembler_offset";
const LEGACY_TENTHS: &str = "assembler_offset_tenths";
const PAPER_CONTROLS: &str = "paper_assembler_controls";
const ENABLED_TITLE: &str = "§7Enabled: §2✔";
const ENABLED_LORE: &[&str] = &["", "§e> Click to disable this Machine"];
const DISABLED_TITLE: &str = "§7Enabled: §4✘";
const DISABLED_LORE: &[&str] = &["", "§e> Click to enable this Machine"];
const OFFSET_TITLE: &str = "§7Offset: §3";
const OFFSET_LORE: &[&str] = &["", "§fLeft Click: §7+0.1", "§fRight Click: §7-0.1"];

#[derive(Default)]
pub(crate) struct TickerPhase {
    round: Option<i64>,
    elapsed: u8,
}

impl TickerPhase {
    pub(crate) fn due(&mut self, round: i64) -> bool {
        // Paper's uniqueTick advances before the first loaded block of this item ticks.
        if self.round != Some(round) {
            self.round = Some(round);
            self.elapsed = (self.elapsed + 1) % TICKER_PERIOD;
        }
        self.elapsed == 0
    }
}

pub(super) fn only_controls(data: &Compound) -> bool {
    data.len()
        == [ENABLED, OFFSET, LEGACY_TENTHS, PAPER_CONTROLS]
            .into_iter()
            .filter(|&key| data.contains_key(&key.into()))
            .count()
}

#[derive(Clone, Copy)]
pub(crate) struct Assembler {
    pub item: Kind,
    pub title: &'static str,
    pub research: &'static Research,
    pub cost: u32,
    pub head: Stack,
    pub body: Stack,
    head_preview: (&'static str, &'static str),
    body_preview: (&'static str, &'static str),
    mob: &'static str,
    head_colour: &'static str,
    body_colour: &'static str,
}

const ASSEMBLERS: &[Assembler] = &[
    Assembler {
        item: IRON_GOLEM_ASSEMBLER,
        title: "Iron Golem Assembler",
        research: &GOLEM,
        cost: 2_048,
        head: Stack {
            kind: Kind::Vanilla("minecraft:carved_pumpkin"),
            count: 1,
        },
        body: Stack {
            kind: IRON,
            count: 4,
        },
        head_preview: ("§7Pumpkin Slot", "§fThis Slot accepts Pumpkins"),
        body_preview: ("§7Iron Block Slot", "§fThis Slot accepts Iron Blocks"),
        mob: "minecraft:iron_golem",
        head_colour: "minecraft:orange_stained_glass_pane",
        body_colour: "minecraft:white_stained_glass_pane",
    },
    Assembler {
        item: WITHER_ASSEMBLER,
        title: "Wither Assembler",
        research: &WITHER,
        cost: 4_096,
        head: Stack {
            kind: Kind::Vanilla("minecraft:wither_skeleton_skull"),
            count: 3,
        },
        body: Stack {
            kind: Kind::Vanilla("minecraft:soul_sand"),
            count: 4,
        },
        head_preview: (
            "§7Wither Skeleton Skull Slot",
            "§fThis Slot accepts Wither Skeleton Skulls",
        ),
        body_preview: ("§7Soul Sand Slot", "§fThis Slot accepts Soul Sand"),
        mob: "minecraft:wither",
        head_colour: "minecraft:black_stained_glass_pane",
        body_colour: "minecraft:brown_stained_glass_pane",
    },
];

pub(crate) fn by_id(id: &str) -> Option<&'static Assembler> {
    ASSEMBLERS
        .iter()
        .find(|assembler| assembler.item.id() == id)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Controls {
    enabled: Option<bool>,
    offset: Option<f64>,
}

impl Controls {
    pub(super) fn read(data: &Compound) -> Self {
        // Paper writes both defaults on placement. A legacy import may lack either field.
        let imported = data.contains_key(&PAPER_CONTROLS.into());
        Self {
            enabled: match data.get(&ENABLED.into()) {
                Some(Tag::Byte(value)) => Some(*value == 1),
                _ => (!imported).then_some(false),
            },
            offset: match (data.get(&OFFSET.into()), data.get(&LEGACY_TENTHS.into())) {
                (Some(Tag::Double(bits)), _) => Some(f64::from_bits(*bits)),
                (_, Some(Tag::Int(tenths))) => Some(f64::from(*tenths) / 10.0),
                _ => (!imported).then_some(3.0),
            },
        }
    }

    pub(super) fn write(self, data: &mut Compound) {
        if let Some(enabled) = self.enabled {
            data.insert(ENABLED.into(), Tag::Byte(i8::from(enabled)));
        } else {
            data.remove(&ENABLED.into());
        }
        data.remove(&LEGACY_TENTHS.into());
        if let Some(offset) = self.offset {
            data.insert(OFFSET.into(), Tag::Double(offset.to_bits()));
        } else {
            data.remove(&OFFSET.into());
        }
    }

    pub(super) fn click(self, slot: i32, button: i32) -> Option<Self> {
        match slot {
            22 => Some(Self {
                enabled: Some(!self.enabled.unwrap_or(false)),
                ..self
            }),
            31 => {
                // Paper adds a float literal to the double, then reparses DecimalFormat("#.##").
                let change = if button == 1 { -0.1_f32 } else { 0.1_f32 };
                let offset = self.offset? + f64::from(change);
                Some(Self {
                    offset: Some(format!("{offset:.2}").parse().ok()?),
                    ..self
                })
            }
            _ => None,
        }
    }

    pub(super) fn from_paper(paper: &toml::Table) -> Result<Self, String> {
        let enabled = paper
            .get("enabled")
            .and_then(toml::Value::as_str)
            .map(|value| value != "false");
        let offset = paper
            .get("offset")
            .and_then(toml::Value::as_str)
            .map(|value| {
                let value = value.trim_matches(|c: char| c <= ' ');
                value
                    .strip_suffix(['f', 'F', 'd', 'D'])
                    .unwrap_or(value)
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or("Invalid Paper assembler offset.")
            })
            .transpose()?;
        Ok(Self { enabled, offset })
    }

    pub(super) fn restore(self, data: &mut Compound) -> bool {
        if [ENABLED, OFFSET, LEGACY_TENTHS, PAPER_CONTROLS]
            .iter()
            .any(|key| data.contains_key(&(*key).into()))
        {
            return false;
        }
        self.write(data);
        data.insert(PAPER_CONTROLS.into(), Tag::Byte(1));
        true
    }
}

/// BlockMenu saves these two instance-specific buttons because neither is a
/// preset slot. Recreate them from BlockStorage metadata, not from the archive.
pub(super) fn paper_control(host: &dyn Host, slot: u32, item: &ItemStack) -> bool {
    if item.count() != 1 || item.damage_component().is_some() || !matches!(slot, 22 | 31) {
        return false;
    }
    let Some(parts) = item.components().map(|components| components.as_nbt()) else {
        return false;
    };
    let Some(Tag::List(lore)) = parts.get(&"minecraft:lore".into()) else {
        return false;
    };
    let Some(title) = parts
        .get(&"minecraft:custom_name".into())
        .and_then(paper_control_text)
    else {
        return false;
    };
    let expected: &[&str] = match (slot, item.item().id(host).as_str()) {
        (22, "minecraft:gunpowder") if title == DISABLED_TITLE => DISABLED_LORE,
        (22, "minecraft:redstone") if title == ENABLED_TITLE => ENABLED_LORE,
        (31, "minecraft:piston") if paper_offset(&title) => OFFSET_LORE,
        _ => return false,
    };
    parts.len() == 2
        && lore.len() == expected.len()
        && lore.iter().zip(expected).all(|(line, &text)| {
            paper_control_text(unwrap_list_item(line)).as_deref() == Some(text)
        })
}

fn paper_offset(title: &str) -> bool {
    let Some(value) = title
        .strip_prefix(OFFSET_TITLE)
        .and_then(|title| title.strip_suffix(" Block(s)"))
    else {
        return false;
    };
    value
        .parse::<f64>()
        .is_ok_and(|offset| offset.is_finite() && java_double_to_string(offset) == value)
}

pub(super) fn menu_title(spec: &Assembler) -> Text {
    let mut title = Text::literal(spec.title);
    if let Kind::Slimefun(item) = spec.item {
        title.style.color = Some(item.color.to_owned());
    }
    title
}

fn paper_icon(
    host: &dyn Host,
    kind: Kind,
    count: u32,
    name: &str,
    lore: &[&str],
) -> Option<ItemStack> {
    let mut item = kind.stack(host, count)?;
    let mut components = Compound::from([("minecraft:custom_name".into(), colored_lore(name))]);
    if !lore.is_empty() {
        components.insert(
            "minecraft:lore".into(),
            Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
        );
    }
    item.apply_components(&components).ok()?;
    Some(item)
}

pub(super) fn menu(host: &dyn Host, data: &Compound, spec: &Assembler) -> Vec<Option<ItemStack>> {
    let mut items = vec![paper_icon(host, _UI_BACKGROUND, 1, " ", &[]); 45];
    let controls = Controls::read(data);
    let (toggle, label, lore) = if controls.enabled.unwrap_or(false) {
        ("minecraft:redstone", ENABLED_TITLE, ENABLED_LORE)
    } else {
        ("minecraft:gunpowder", DISABLED_TITLE, DISABLED_LORE)
    };
    for (slot, material, (label, hint)) in [
        (1, spec.head, spec.head_preview),
        (7, spec.body, spec.body_preview),
    ] {
        items[slot] = paper_icon(host, material.kind, material.count, label, &["", hint]);
    }
    items[13] = paper_icon(
        host,
        Kind::Vanilla("minecraft:clock"),
        1,
        "§7Cooldown: §b30 Seconds",
        &[
            "",
            "§fThis Machine takes up to half a Minute to operate",
            "§fso give it some Time!",
        ],
    );
    items[22] = paper_icon(host, Kind::Vanilla(toggle), 1, label, lore);
    items[31] = paper_icon(
        host,
        Kind::Vanilla("minecraft:piston"),
        1,
        &format!(
            "{OFFSET_TITLE}{} Block(s)",
            java_double_to_string(controls.offset.unwrap_or(3.0))
        ),
        OFFSET_LORE,
    );
    for (border, colour) in [
        (
            &[9, 10, 11, 18, 20, 27, 29, 36, 37, 38][..],
            spec.head_colour,
        ),
        (
            &[15, 16, 17, 24, 26, 33, 35, 42, 43, 44][..],
            spec.body_colour,
        ),
    ] {
        let pane = paper_icon(host, Kind::Vanilla(colour), 1, " ", &[]);
        for &index in border {
            items[index] = pane.clone();
        }
    }
    for (index, &slot) in MENU_SLOTS.iter().enumerate() {
        items[slot] = super::stack_in(host, data, index);
    }
    items
}

pub(crate) fn stage(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: [i32; 3],
    spec: &'static Assembler,
) -> Option<Spawn> {
    let storage = super::ElectricMachine::for_item(spec.item.id())?.storage(level, pos);
    let data = super::data_at(host, storage)?;
    let controls = Controls::read(&data);
    // Paper only skips a tick when the stored string is exactly "false".
    if controls.enabled == Some(false) {
        return None;
    }
    consume_resources(host, tx, level, pos, spec)?;
    Some(Spawn {
        spec,
        y_offset: controls.offset,
    })
}

fn consume_resources(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: [i32; 3],
    spec: &Assembler,
) -> Option<()> {
    // AbstractEntityAssembler checks both materials before consuming either
    // one. A machine waiting for its last head must not write its body slots.
    let mut payments = Vec::with_capacity(MENU_SLOTS.len());
    for (range, required) in [(BODY, spec.body), (HEAD, spec.head)] {
        let mut left = required.count;
        for index in range {
            let place = super::place(level, pos, index);
            let Some(stack) = place
                .stack(host)
                .filter(|stack| matches_input(host, required.kind, stack))
            else {
                continue;
            };
            let used = left.min(stack.count());
            payments.push((place, ItemResource::of(&stack), used));
            left -= used;
            if left == 0 {
                break;
            }
        }
        if left != 0 {
            return None;
        }
    }
    for (place, resource, count) in payments {
        if place.extract(host, tx, &resource, count) != count {
            return None;
        }
    }
    Some(())
}

pub(crate) struct Spawn {
    spec: &'static Assembler,
    y_offset: Option<f64>,
}

impl Spawn {
    pub(crate) fn apply(self, host: &mut dyn ServerHost, level: LevelRef, pos: [i32; 3]) {
        let [x, y, z] = pos.map(f64::from);
        // Paper reads the offset after it has consumed the ingredients and energy.
        let Some(offset) = self.y_offset else { return };
        let center = [x + 0.5, y + offset, z + 0.5];
        if self.spec.item == IRON_GOLEM_ASSEMBLER {
            let _ = level.play_sound(
                host,
                "minecraft:entity.iron_golem.repair",
                center,
                SoundSource::Blocks,
                0.5,
                1.0,
            );
        }
        let _ = level.spawn_mob(host, self.spec.mob, center, SpawnReason::Triggered);
        if let Some(head) = host.block_state_id(self.spec.head.kind.material()) {
            let _ = level.block_break_effect(host, pos, head);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{HostTransaction, Identifier, testing::FakeHost};

    #[test]
    fn assembler_preflights_both_materials_and_consumes_split_stacks_in_menu_order() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ASSEMBLERS
                    .iter()
                    .flat_map(|spec| [spec.head.kind, spec.body.kind])
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let pos = [2, 62, 5];
        let level = host.level.level();
        for spec in ASSEMBLERS {
            let head = spec.head.kind;
            let body = spec.body.kind;
            let mut reserved = head.stack(&host, 4).unwrap();
            reserved
                .apply_components(&Compound::from([(
                    "minecraft:custom_name".into(),
                    colored_lore("&6Reserved"),
                )]))
                .unwrap();
            let mut slots = vec![
                head.stack(&host, spec.head.count - 1),
                Some(reserved),
                body.stack(&host, 3),
                body.stack(&host, 6),
            ];
            for ready in [false, true] {
                if ready {
                    slots[1] = head.stack(&host, 4);
                }
                host.level
                    .block_entity(pos)
                    .with_items(4)
                    .items
                    .as_mut()
                    .unwrap()
                    .slots = slots.clone();
                // Deliberately commit the no-op too, so a missing head can't
                // hide a premature body withdrawal behind outer rollback.
                host.transaction(|host, tx| {
                    let consumed = consume_resources(host, tx, level, pos, spec);
                    assert_eq!(consumed.is_some(), ready);
                    Ok::<_, ()>(())
                })
                .unwrap();
                if ready {
                    slots = vec![None, head.stack(&host, 3), None, body.stack(&host, 5)];
                }
                let after = host
                    .level
                    .block_entity_at(pos)
                    .unwrap()
                    .items
                    .as_ref()
                    .unwrap();
                assert_eq!(after.slots, slots);
            }
        }
    }

    #[test]
    fn assemblers_preserve_edits_and_consume_restored_plain_materials() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ASSEMBLERS
                    .iter()
                    .flat_map(|spec| [spec.head.kind, spec.body.kind])
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let pos = [2, 62, 5];
        let level = host.level.level();
        let limit = "minecraft:max_stack_size";
        for spec in ASSEMBLERS {
            for required in [spec.head, spec.body] {
                host.registries
                    .item_component(required.kind.material(), limit, Tag::Int(64));
            }
            let stack = |kind: Kind, count, max| {
                let mut stack = kind.stack(&host, count).unwrap();
                stack
                    .set_components(Compound::from([(limit.into(), Tag::Int(max))]))
                    .unwrap();
                Some(stack)
            };
            let reserved = stack(spec.head.kind, spec.head.count, 16);
            let head = stack(spec.head.kind, spec.head.count, 64);
            let body = stack(spec.body.kind, spec.body.count + 1, 64);
            let remainder = stack(spec.body.kind, 1, 64);
            host.level
                .block_entity(pos)
                .with_items(4)
                .items
                .as_mut()
                .unwrap()
                .slots = vec![reserved.clone(), head, body, None];
            host.transaction(|host, tx| consume_resources(host, tx, level, pos, spec).ok_or(()))
                .unwrap();
            let after = host
                .level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap();
            assert_eq!(after.slots, [reserved, None, remainder, None]);
        }
    }

    #[test]
    fn mixed_paper_assembler_button_accepts_wrapped_list_entries_only() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:redstone").unwrap()])
            .unwrap();
        let mut item = paper_icon(
            &host,
            Kind::Vanilla("minecraft:redstone"),
            1,
            ENABLED_TITLE,
            ENABLED_LORE,
        )
        .unwrap();
        let mut parts = item.components().unwrap().as_nbt().clone();
        let Some(Tag::List(lore)) = parts.get_mut(&"minecraft:lore".into()) else {
            panic!("toggle lore")
        };
        lore[0] = Tag::compound([("", Tag::String("".into()))]);
        item.set_components(parts.clone()).unwrap();
        assert!(paper_control(&host, 22, &item));
        let mut damaged = item.clone();
        damaged.set_damage(1);
        assert!(!paper_control(&host, 22, &damaged));
        parts.insert(
            "minecraft:custom_name".into(),
            Tag::compound([("", Tag::String(ENABLED_TITLE.into()))]),
        );
        item.set_components(parts).unwrap();
        assert!(!paper_control(&host, 22, &item));
    }

    #[test]
    fn assembler_windows_show_paper_previews_controls_and_coloured_panes() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:gray_stained_glass_pane",
                    "minecraft:orange_stained_glass_pane",
                    "minecraft:white_stained_glass_pane",
                    "minecraft:black_stained_glass_pane",
                    "minecraft:brown_stained_glass_pane",
                    "minecraft:carved_pumpkin",
                    "minecraft:iron_block",
                    "minecraft:wither_skeleton_skull",
                    "minecraft:soul_sand",
                    "minecraft:redstone",
                    "minecraft:gunpowder",
                    "minecraft:piston",
                    "minecraft:clock",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();

        for (id, name, color, controls, head, body, panes) in [
            (
                "IRON_GOLEM_ASSEMBLER",
                "Iron Golem Assembler",
                "gold",
                Controls {
                    enabled: Some(false),
                    offset: Some(2.7),
                },
                (
                    "minecraft:carved_pumpkin",
                    1,
                    "§7Pumpkin Slot",
                    "§fThis Slot accepts Pumpkins",
                ),
                (
                    "minecraft:iron_block",
                    4,
                    "§7Iron Block Slot",
                    "§fThis Slot accepts Iron Blocks",
                ),
                (
                    "minecraft:orange_stained_glass_pane",
                    "minecraft:white_stained_glass_pane",
                ),
            ),
            (
                "WITHER_ASSEMBLER",
                "Wither Assembler",
                "dark_purple",
                Controls {
                    enabled: Some(true),
                    offset: Some(3.4),
                },
                (
                    "minecraft:wither_skeleton_skull",
                    3,
                    "§7Wither Skeleton Skull Slot",
                    "§fThis Slot accepts Wither Skeleton Skulls",
                ),
                (
                    "minecraft:soul_sand",
                    4,
                    "§7Soul Sand Slot",
                    "§fThis Slot accepts Soul Sand",
                ),
                (
                    "minecraft:black_stained_glass_pane",
                    "minecraft:brown_stained_glass_pane",
                ),
            ),
        ] {
            let spec = by_id(id).unwrap();
            let mut expected_title = Text::literal(name);
            expected_title.style.color = Some(color.into());
            assert_eq!(menu_title(spec), expected_title);

            let mut data = Compound::new();
            controls.write(&mut data);
            let existing = spec.head.kind.stack(&host, 2).unwrap();
            assert!(super::super::write_slot(
                &host,
                &mut data,
                "19",
                Some(existing.clone())
            ));
            let menu = menu(&host, &data, spec);
            assert_eq!(menu.len(), 45);
            for (slot, (material, count, name, lore)) in [(1, head), (7, body)] {
                check_icon(
                    &host,
                    menu[slot].as_ref().unwrap(),
                    material,
                    count,
                    name,
                    &["", lore],
                );
            }
            check_icon(
                &host,
                menu[13].as_ref().unwrap(),
                "minecraft:clock",
                1,
                "§7Cooldown: §b30 Seconds",
                &[
                    "",
                    "§fThis Machine takes up to half a Minute to operate",
                    "§fso give it some Time!",
                ],
            );
            for (slot, material) in [
                (0, "minecraft:gray_stained_glass_pane"),
                (9, panes.0),
                (44, panes.1),
            ] {
                check_icon(&host, menu[slot].as_ref().unwrap(), material, 1, " ", &[]);
            }
            assert_eq!(
                crate::items::item_id(menu[0].as_ref().unwrap()).as_deref(),
                Some("_UI_BACKGROUND")
            );
            assert_eq!(menu[19], Some(existing));
            assert!(MENU_SLOTS[1..].iter().all(|&slot| menu[slot].is_none()));
            assert_eq!(menu.iter().filter(|slot| slot.is_none()).count(), 3);
            assert!(paper_control(&host, 22, menu[22].as_ref().unwrap()));
            assert!(paper_control(&host, 31, menu[31].as_ref().unwrap()));
        }
    }

    fn check_icon(
        host: &dyn Host,
        item: &ItemStack,
        material: &str,
        count: u32,
        name: &str,
        lore: &[&str],
    ) {
        assert_eq!(item.item().id(host), material);
        assert_eq!(item.count(), count);
        let parts = item.components().unwrap().as_nbt();
        assert_eq!(
            parts
                .get(&"minecraft:custom_name".into())
                .and_then(paper_control_text)
                .as_deref(),
            Some(name)
        );
        match parts.get(&"minecraft:lore".into()) {
            Some(Tag::List(lines)) => assert_eq!(
                lines
                    .iter()
                    .map(|line| paper_control_text(line).unwrap())
                    .collect::<Vec<_>>(),
                lore,
            ),
            None => assert!(lore.is_empty()),
            _ => panic!("invalid lore component"),
        }
    }

    #[test]
    fn paper_controls_survive_import_and_a_repeat_keeps_local_changes() {
        let paper = "enabled = 'true'\noffset = '4.1'".parse().unwrap();
        let controls = Controls::from_paper(&paper).unwrap();
        let mut data = Compound::new();
        assert!(controls.restore(&mut data));
        let changed = Controls::read(&data)
            .click(22, 0)
            .unwrap()
            .click(31, 1)
            .unwrap();
        changed.write(&mut data);
        assert!(!controls.restore(&mut data));
        let active = Controls::read(&data);
        assert_eq!(active.enabled, Some(false));
        assert_eq!(active.offset, Some(4.0));
        assert_eq!(MENU_SLOTS, [19, 28, 25, 34]);
        assert!(Controls::from_paper(&"offset = 'NaN'".parse().unwrap()).is_err());
    }

    #[test]
    fn old_horizon_tenths_upgrade_on_edit_and_reimports_leave_them_alone() {
        let mut stored = Compound::from([
            (ENABLED.into(), Tag::Byte(1)),
            (LEGACY_TENTHS.into(), Tag::Int(-21)),
        ]);
        let old = Controls::read(&stored);
        assert_eq!(old.offset, Some(-2.1));
        assert!(
            !Controls::from_paper(&toml::Table::new())
                .unwrap()
                .restore(&mut stored)
        );
        let edited = old.click(31, 0).unwrap();
        edited.write(&mut stored);
        assert!(only_controls(&stored));
        assert!(!stored.contains_key(&LEGACY_TENTHS.into()));
        assert_eq!(
            stored.get(&OFFSET.into()),
            Some(&Tag::Double((-2.0_f64).to_bits()))
        );
        assert_eq!(Controls::read(&stored), edited);
    }

    #[test]
    fn imported_offsets_keep_the_original_double_until_a_paper_menu_click() {
        // Expected values from AbstractEntityAssembler's Double.toString and
        // NumberUtils.reparseDouble(double +/- 0.1F), including ties either side of zero.
        for (raw, name, left, right) in [
            ("3.14159", "3.14159", 3.24, 3.04),
            ("-2.345", "-2.345", -2.24, -2.45),
            ("1.125", "1.125", 1.23, 1.02),
            ("0.005", "0.005", 0.11, -0.1),
            ("-0.0", "-0.0", 0.1, -0.1),
            ("4.0E-9", "4.0E-9", 0.1, -0.1),
            ("3.4028235E15", "3.4028235E15", 3.4028235e15, 3.4028235e15),
        ] {
            let paper = format!("offset = '{raw}'").parse().unwrap();
            let mut data = Compound::new();
            assert!(Controls::from_paper(&paper).unwrap().restore(&mut data));
            let controls = Controls::read(&data);
            let offset = controls.offset.unwrap();
            assert_eq!(offset.to_bits(), raw.parse::<f64>().unwrap().to_bits());
            assert_eq!(java_double_to_string(offset), name);
            assert!(paper_offset(&format!("{OFFSET_TITLE}{name} Block(s)")));
            assert_eq!(controls.click(31, 0).unwrap().offset, Some(left));
            assert_eq!(controls.click(31, 1).unwrap().offset, Some(right));
        }
        for noncanonical in ["3.00", "01.0", "3.2E1", "0.000000004"] {
            assert!(!paper_offset(&format!(
                "{OFFSET_TITLE}{noncanonical} Block(s)"
            )));
        }
    }

    #[test]
    fn missing_paper_controls_stay_distinct_from_fresh_placement_across_restart() {
        let fresh = Controls::read(&Compound::new());
        assert_eq!(
            fresh,
            Controls {
                enabled: Some(false),
                offset: Some(3.0)
            }
        );
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [1, 64, 1];
        let machine = super::super::ElectricMachine::for_item("IRON_GOLEM_ASSEMBLER").unwrap();
        let storage = machine.storage(level, pos);
        super::super::restore_paper_assembler_controls(
            &mut host,
            level,
            pos,
            machine.id,
            &toml::Table::new(),
        )
        .unwrap();
        let data = super::super::data_at(&mut host, storage).unwrap();
        let missing = Controls::read(&data);
        assert_eq!(
            missing,
            Controls {
                enabled: None,
                offset: None
            }
        );
        assert_eq!(missing.click(22, 0).unwrap().enabled, Some(true));
        assert!(missing.click(31, 0).is_none());

        for (raw, expected) in [
            ("false", false),
            ("FALSE", true),
            ("0", true),
            ("", true),
            ("true", true),
        ] {
            let paper = format!("enabled = '{raw}'").parse().unwrap();
            let mut data = Compound::new();
            assert!(Controls::from_paper(&paper).unwrap().restore(&mut data));
            let loaded = Controls::read(&data);
            assert_eq!(loaded.enabled, Some(expected));
            assert_eq!(loaded.click(22, 0).unwrap().enabled, Some(!expected));
        }
    }
}
