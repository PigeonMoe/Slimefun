// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    BlockEntityRef, Compound, Hand, ItemPlace, ItemStack, LevelRef, MenuReplace, MenuSlotPlace,
    PlayerRef, ServerHost, Tag, Text,
};

use crate::{
    geo_deposits::{self, Resource, SCANNER_RESOURCES},
    guide::{Guide, Language},
    hologram_projector::{colored_label, colored_lore},
    items::{
        ADVANCED_CIRCUIT_BOARD, BASIC_CIRCUIT_BOARD, BRONZE_INGOT, CARBON, CARBONADO,
        CORINTHIAN_BRONZE_INGOT, ELECTRIC_MOTOR, ELECTRO_MAGNET, HeadTexture, Kind, NICKEL_INGOT,
        REDSTONE_ALLOY, REINFORCED_ALLOY_INGOT, SOLDER_INGOT, STEEL_INGOT, item,
    },
    network_recipes::{BLISTERING_INGOT_3, MEDIUM_CAPACITOR},
    random::Rolls,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

const REQUIRED_COMPLEXITY: u32 = 600;

// ResourceManager.scan uses HeadTexture.MINECRAFT_CHUNK in the top row.
const CHUNK_SKIN: HeadTexture = HeadTexture {
    profile: [-762316248, -1060152253, -1746547358, 1800183234],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvODQ0OWI5MzE4ZTMzMTU4ZTY0YTQ2YWIwZGUxMjFjM2Q0MDAwMGUzMzMyYzE1NzQ5MzJiM2M4NDlkOGZhMGRjMiJ9fX0=",
};

const GPS_SKIN: HeadTexture = HeadTexture {
    profile: [-1803799176, -734907139, -1390473943, -44097310],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2IwYzljMWEwMjJmNDBiNzNmMTRiNGNiYTM3YzcxOGM2YTUzM2YzYTI4NjRiNjUzNmQ1ZjQ1NjkzNGNjMWYifX19",
};
const SCANNER_SKIN: HeadTexture = HeadTexture {
    profile: [-731123774, 187709386, -1706573353, 251083501],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzJhZDhjZmViMzg3YTU2ZTNlNWJjZjg1MzQ1ZDZhNDE3YjI0MjI5Mzg4N2RiM2NlM2JhOTFmYTQwOWIyNTRiODYifX19",
};
const PUMP_SKIN: HeadTexture = HeadTexture {
    profile: [318624450, 1283537195, -1709521441, 456229524],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2FmZTFhMDQwYTQyNWUzMWE0NmQ0ZjlhOWI5ODA2ZmEyZjBjNDdlZTg0NzExY2MxOTMyZmQ4YWIzMmIyZDAzOCJ9fX0=",
};

const MINER_SKIN: HeadTexture = HeadTexture {
    profile: [1408434130, -1764738568, -1106303375, -217260035],
    value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvYTM3NzQxZjc2NGRkM2RkN2FkYWViNDNiNjNkMzk1OWViNzBlNWViMjhmMTVkNmIzNGNhYjM0YTFkMWY2MDM4NyJ9fX0=",
};

item!(
    GEO_MINER,
    "player_head",
    "GEO Miner",
    "gold",
    None,
    Some(MINER_SKIN)
);
item!(
    PORTABLE_GEO_SCANNER,
    "clock",
    "Portable Geo-Scanner",
    "aqua",
    None,
    None
);
item!(
    GPS_MARKER_TOOL,
    "redstone_torch",
    "GPS Marker Tool",
    "aqua",
    None,
    None
);

item!(
    GPS_TRANSMITTER,
    "player_head",
    "GPS Transmitter",
    "aqua",
    None,
    Some(GPS_SKIN)
);
item!(
    GPS_EMERGENCY_TRANSMITTER,
    "player_head",
    "GPS Emergency Transmitter",
    "red",
    None,
    Some(GPS_SKIN)
);
item!(
    GPS_TRANSMITTER_2,
    "player_head",
    "Advanced GPS Transmitter",
    "red",
    None,
    Some(GPS_SKIN)
);
item!(
    GPS_TRANSMITTER_3,
    "player_head",
    "Carbonado GPS Transmitter",
    "dark_red",
    None,
    Some(GPS_SKIN)
);
item!(
    GPS_TRANSMITTER_4,
    "player_head",
    "Energized GPS Transmitter",
    "yellow",
    None,
    Some(GPS_SKIN)
);
item!(
    GPS_GEO_SCANNER,
    "player_head",
    "GPS Geo-Scanner",
    "aqua",
    None,
    Some(SCANNER_SKIN)
);
item!(
    OIL_PUMP,
    "player_head",
    "Oil Pump",
    "dark_red",
    None,
    Some(PUMP_SKIN)
);

pub(crate) const GPS_SETUP: Research = Research {
    id: "gps_setup",
    name: "Basic GPS Setup",
    cost: 28,
};
pub(crate) const EMERGENCY_WAYPOINT: Research = Research {
    id: "gps_emergency_transmitter",
    name: "GPS Emergency Waypoint",
    cost: 30,
};
pub(crate) const UPGRADED: Research = Research {
    id: "better_gps_transmitters",
    name: "Upgraded Transmitters",
    cost: 36,
};
pub(crate) const ENERGIZED: Research = Research {
    id: "energized_gps_transmitter",
    name: "Top Tier Transmitter",
    cost: 44,
};
pub(crate) const SCANNING: Research = Research {
    id: "geo_scanner",
    name: "GEO-Scans",
    cost: 30,
};
pub(crate) const OIL: Research = Research {
    id: "oil",
    name: "Oil",
    cost: 30,
};

pub(crate) const MINER: Research = Research {
    id: "geo_miner",
    name: "GEO-Miner",
    cost: 24,
};

pub(crate) const RESEARCHES: &[Research] = &[
    GPS_SETUP, UPGRADED, ENERGIZED, SCANNING, OIL, MINER, EMERGENCY_WAYPOINT,
];

pub(crate) fn emergency_lore() -> Tag {
    Tag::List(vec![
        Tag::String("".into()),
        crate::items::text("Carrying this in your Inventory", "white", false),
        crate::items::text("automatically sets a Waypoint", "white", false),
        crate::items::text("at your Location when you die.", "white", false),
    ])
}

pub(crate) const MINER_CAPACITY: u32 = 512;
pub(crate) const MINER_COST: u32 = 24;
pub(crate) const MINER_WORK_TICKS: u32 = 14;
pub(crate) const MINER_OUTPUT: &[usize] = &[29, 30, 31, 32, 33, 38, 39, 40, 41, 42];
pub(crate) const MINER_SLOT_KEYS: &[&str] = &[
    "geo_29", "geo_30", "geo_31", "geo_32", "geo_33", "geo_38", "geo_39", "geo_40", "geo_41",
    "geo_42",
];
pub(crate) const MINER_BORDER: &[usize] = &[
    0, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 26, 27, 35, 36, 44, 45, 53,
];
pub(crate) const MINER_OUTPUT_BORDER: &[usize] = &[
    19, 20, 21, 22, 23, 24, 25, 28, 34, 37, 43, 46, 47, 48, 49, 50, 51, 52,
];

pub(crate) const PUMP_CAPACITY: u32 = 256;
pub(crate) const PUMP_COST: u32 = 14;
pub(crate) const PUMP_WORK_TICKS: u32 = 52;

#[derive(Clone, Copy)]
pub(crate) struct Transmitter {
    pub item: Kind,
    pub capacity: u32,
    pub cost: u32,
    scale: u32,
    base: u32,
}

const TRANSMITTERS: &[Transmitter] = &[
    Transmitter {
        item: GPS_TRANSMITTER,
        capacity: 16,
        cost: 1,
        scale: 1,
        base: 0,
    },
    Transmitter {
        item: GPS_TRANSMITTER_2,
        capacity: 64,
        cost: 3,
        scale: 4,
        base: 100,
    },
    Transmitter {
        item: GPS_TRANSMITTER_3,
        capacity: 256,
        cost: 11,
        scale: 16,
        base: 500,
    },
    Transmitter {
        item: GPS_TRANSMITTER_4,
        capacity: 1024,
        cost: 43,
        scale: 64,
        base: 2100,
    },
];

impl Transmitter {
    // GPSNetwork.openTransmitterControlPanel passes the original block Y.
    pub(crate) fn display_strength(self, y: i32) -> i64 {
        i64::from(y) * i64::from(self.scale) + i64::from(self.base)
    }

    // GPSNetwork.getNetworkComplexity clamps altitude for actual network use.
    pub(crate) fn strength(self, y: i32) -> u32 {
        (y.max(0) as u32)
            .saturating_mul(self.scale)
            .saturating_add(self.base)
    }
}

pub(crate) fn transmitter(id: &str) -> Option<&'static Transmitter> {
    TRANSMITTERS
        .iter()
        .find(|transmitter| transmitter.item.id() == id)
}

pub(crate) fn network_item(id: &str) -> Option<Kind> {
    match id {
        "GPS_GEO_SCANNER" => Some(GPS_GEO_SCANNER),
        "GPS_EMERGENCY_TRANSMITTER" => Some(GPS_EMERGENCY_TRANSMITTER),
        "GPS_CONTROL_PANEL" => Some(crate::gps_controls::GPS_CONTROL_PANEL),
        "OIL_PUMP" => Some(OIL_PUMP),
        "GEO_MINER" => Some(GEO_MINER),
        "PORTABLE_GEO_SCANNER" => Some(PORTABLE_GEO_SCANNER),
        "GPS_MARKER_TOOL" => Some(GPS_MARKER_TOOL),
        _ => transmitter(id).map(|transmitter| transmitter.item),
    }
}

const fn craft(
    kind: Kind,
    research: &'static Research,
    inputs: [Option<Kind>; 9],
) -> CraftingRecipe {
    CraftingRecipe {
        inputs,
        output: Stack { kind, count: 1 },
        research,
    }
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    craft(
        GPS_TRANSMITTER,
        &GPS_SETUP,
        [
            None,
            None,
            Some(ELECTRO_MAGNET),
            Some(STEEL_INGOT),
            Some(ADVANCED_CIRCUIT_BOARD),
            Some(STEEL_INGOT),
            Some(STEEL_INGOT),
            Some(ELECTRIC_MOTOR),
            Some(STEEL_INGOT),
        ],
    ),
    craft(
        GPS_EMERGENCY_TRANSMITTER,
        &EMERGENCY_WAYPOINT,
        [
            None,
            Some(ELECTRO_MAGNET),
            None,
            None,
            Some(GPS_TRANSMITTER),
            None,
            None,
            Some(crate::backpacks::ESSENCE_OF_AFTERLIFE),
            None,
        ],
    ),
    craft(
        GPS_TRANSMITTER_2,
        &UPGRADED,
        [
            Some(GPS_TRANSMITTER),
            Some(BRONZE_INGOT),
            Some(GPS_TRANSMITTER),
            Some(BRONZE_INGOT),
            Some(CARBON),
            Some(BRONZE_INGOT),
            Some(GPS_TRANSMITTER),
            Some(BRONZE_INGOT),
            Some(GPS_TRANSMITTER),
        ],
    ),
    craft(
        GPS_TRANSMITTER_3,
        &UPGRADED,
        [
            Some(GPS_TRANSMITTER_2),
            Some(CORINTHIAN_BRONZE_INGOT),
            Some(GPS_TRANSMITTER_2),
            Some(CORINTHIAN_BRONZE_INGOT),
            Some(CARBONADO),
            Some(CORINTHIAN_BRONZE_INGOT),
            Some(GPS_TRANSMITTER_2),
            Some(CORINTHIAN_BRONZE_INGOT),
            Some(GPS_TRANSMITTER_2),
        ],
    ),
    craft(
        GPS_TRANSMITTER_4,
        &ENERGIZED,
        [
            Some(GPS_TRANSMITTER_3),
            Some(BLISTERING_INGOT_3),
            Some(GPS_TRANSMITTER_3),
            Some(NICKEL_INGOT),
            Some(CARBONADO),
            Some(NICKEL_INGOT),
            Some(GPS_TRANSMITTER_3),
            Some(BLISTERING_INGOT_3),
            Some(GPS_TRANSMITTER_3),
        ],
    ),
    craft(
        GPS_GEO_SCANNER,
        &SCANNING,
        [
            None,
            None,
            Some(ELECTRO_MAGNET),
            None,
            Some(STEEL_INGOT),
            Some(STEEL_INGOT),
            Some(ELECTRO_MAGNET),
            Some(ELECTRIC_MOTOR),
            Some(ELECTRO_MAGNET),
        ],
    ),
    craft(
        OIL_PUMP,
        &OIL,
        [
            Some(STEEL_INGOT),
            Some(MEDIUM_CAPACITOR),
            Some(STEEL_INGOT),
            Some(STEEL_INGOT),
            Some(ELECTRIC_MOTOR),
            Some(STEEL_INGOT),
            None,
            Some(Kind::Vanilla("minecraft:bucket")),
            None,
        ],
    ),
    craft(
        GEO_MINER,
        &MINER,
        [
            Some(Kind::Vanilla("minecraft:diamond_pickaxe")),
            Some(MEDIUM_CAPACITOR),
            Some(Kind::Vanilla("minecraft:diamond_pickaxe")),
            Some(REINFORCED_ALLOY_INGOT),
            Some(OIL_PUMP),
            Some(REINFORCED_ALLOY_INGOT),
            None,
            Some(ELECTRIC_MOTOR),
            None,
        ],
    ),
    craft(
        GPS_MARKER_TOOL,
        &GPS_SETUP,
        [
            None,
            Some(ELECTRO_MAGNET),
            None,
            Some(Kind::Vanilla("minecraft:lapis_lazuli")),
            Some(BASIC_CIRCUIT_BOARD),
            Some(Kind::Vanilla("minecraft:lapis_lazuli")),
            Some(Kind::Vanilla("minecraft:redstone")),
            Some(REDSTONE_ALLOY),
            Some(Kind::Vanilla("minecraft:redstone")),
        ],
    ),
    craft(
        PORTABLE_GEO_SCANNER,
        &SCANNING,
        [
            Some(ELECTRO_MAGNET),
            Some(Kind::Vanilla("minecraft:compass")),
            Some(ELECTRO_MAGNET),
            Some(STEEL_INGOT),
            Some(GPS_MARKER_TOOL),
            Some(STEEL_INGOT),
            Some(SOLDER_INGOT),
            Some(ELECTRIC_MOTOR),
            Some(SOLDER_INGOT),
        ],
    ),
];

pub(crate) fn can_scan(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    if research::can_use(host, player, &SCANNING) {
        return true;
    }
    let _ = player.tell(
        host,
        Text::literal("Unlock GEO-Scans with /sf research geo_scanner."),
    );
    false
}

pub(crate) fn open_scanner(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: [i32; 3],
    entity: Option<BlockEntityRef>,
    complexity: u32,
    rolls: &Rolls,
) {
    let language = guide.player_language(host, player);
    if complexity < REQUIRED_COMPLEXITY {
        for line in language.geo_insufficient_complexity() {
            let message = line.replace("%complexity%", &REQUIRED_COMPLEXITY.to_string());
            let _ = player.tell(host, guide.prefixed_message(&message));
        }
        return;
    }
    let deposits = match geo_deposits::scan(host, level, pos, resource_order(language), rolls) {
        Ok(deposits) => deposits,
        Err(error) => {
            let _ = player.tell(host, Text::literal(error));
            return;
        }
    };
    let dimension = level.dimension().id(host).unwrap_or_default();
    let items = scan_items(
        host,
        language,
        &dimension,
        geo_deposits::chunk(pos),
        deposits,
    );
    let title = scan_title(language);
    let opened = match entity {
        Some(entity) => {
            host.open_block_inventory_menu(player, entity, 6, title, items, MenuReplace::CloseFirst)
        }
        None => host.open_menu(player.uuid(), 6, title, items, MenuReplace::CloseFirst),
    };
    if let Ok(Some(window)) = opened
        && player
            .back_mod_menu_slots(host, window, vec![MenuSlotPlace::Decoration; 54])
            .is_err()
    {
        host.close_menu(player.uuid());
    }
}

fn scan_items(
    host: &dyn mod_api::Host,
    language: Language,
    dimension: &str,
    [x, z]: [i32; 2],
    deposits: impl IntoIterator<Item = (Resource, u32)>,
) -> Vec<Option<ItemStack>> {
    let mut filler = Kind::Vanilla("minecraft:gray_stained_glass_pane").stack(host, 1);
    if let Some(pane) = &mut filler {
        describe(pane, " ", &[]);
    }
    let mut items = vec![None; 54];
    for slot in [
        0, 1, 2, 3, 5, 6, 7, 8, 9, 17, 18, 26, 27, 35, 36, 44, 45, 46, 48, 49, 50, 52, 53,
    ] {
        items[slot] = filler.clone();
    }
    items[4] = Kind::Vanilla("minecraft:player_head").stack(host, 1);
    if let Some(stack) = &mut items[4] {
        let _ = stack.apply_components(&Compound::from([(
            "minecraft:profile".into(),
            CHUNK_SKIN.component(),
        )]));
        describe(
            stack,
            &format!("&e{}", language.geo_tooltip("chunk")),
            &[
                "",
                &format!("&8⇨ &7{}: {dimension}", language.geo_tooltip("world")),
                &format!("&8⇨ &7X: {x} Z: {z}"),
            ],
        );
    }
    // The four stock resources always fit on one page, including with disabled resources.
    for (slot, name) in [
        (47, format!("&8⇦ {}", language.message("pages.previous"))),
        (51, format!("&8{} ⇨", language.message("pages.next"))),
    ] {
        items[slot] = Kind::Vanilla("minecraft:black_stained_glass_pane").stack(host, 1);
        if let Some(pane) = &mut items[slot] {
            describe(pane, &name, &["", "&7(1 / 1)"]);
        }
    }
    for (slot, (resource, remaining)) in (10..).zip(deposits) {
        let Some(mut item) = resource.item().stack(host, 1) else {
            continue;
        };
        let limit = crate::factory::max_stack(host, &mod_api::ItemResource::of(&item));
        let _ = item.set_count(remaining.clamp(1, limit.max(1)));
        // These are read-only menu overlays. The resource's inventory item keeps its original lore.
        describe(
            &mut item,
            &format!("&f{}", resource_name(language, resource)),
            &[&resource_amount(language, remaining)],
        );
        items[slot] = Some(item);
    }
    items
}

pub(crate) fn held_scanner_item(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    hand: Hand,
) -> Option<Kind> {
    let stack = ItemPlace::PlayerHand {
        player: player.uuid(),
        hand,
    }
    .stack(host)?;
    [PORTABLE_GEO_SCANNER, GPS_MARKER_TOOL]
        .into_iter()
        .find(|item| item.matches(host, &stack))
}

fn resource_name(language: Language, resource: Resource) -> &'static str {
    language
        .geo_resource(resource.locale_key())
        .unwrap_or(resource.name())
}

fn resource_order(language: Language) -> [Resource; 4] {
    let mut resources = SCANNER_RESOURCES;
    resources.sort_by_cached_key(|&resource| {
        // Paper compares lowercase Java strings by UTF-16 code unit.
        resource_name(language, resource)
            .to_lowercase()
            .encode_utf16()
            .collect::<Vec<_>>()
    });
    resources
}

fn resource_amount(language: Language, remaining: u32) -> String {
    let key = if remaining == 1 { "unit" } else { "units" };
    format!("&8⇨ &e{remaining} {}", language.geo_tooltip(key))
}

fn scan_title(language: Language) -> Text {
    colored_label(&format!("&4{}", language.geo_tooltip("results")))
}

fn describe(item: &mut ItemStack, name: &str, lore: &[&str]) {
    let _ = item.apply_components(&Compound::from([
        ("minecraft:custom_name".into(), colored_lore(name)),
        (
            "minecraft:lore".into(),
            Tag::List(lore.iter().map(|line| colored_lore(line)).collect()),
        ),
    ]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_frame_has_the_chunk_profile_empty_center_and_localized_inactive_page_buttons() {
        use mod_api::{Identifier, testing::FakeHost};

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:player_head",
                    "minecraft:gray_stained_glass_pane",
                    "minecraft:black_stained_glass_pane",
                    "minecraft:sugar",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let items = scan_items(
            &host,
            Language::CHINESE,
            "minecraft:overworld",
            [-2, 5],
            [(Resource::Salt, 77), (Resource::Uranium, 0)],
        );
        let stack = |slot: usize| items[slot].as_ref().unwrap();
        let tags = |slot| stack(slot).components().unwrap().as_nbt();
        assert_eq!(stack(4).item().id(&host), "minecraft:player_head");
        assert_eq!(
            tags(4).get(&"minecraft:profile".into()),
            Some(&CHUNK_SKIN.component())
        );
        assert_eq!(stack(10).count(), 64);
        assert_eq!(stack(11).count(), 1);
        assert_eq!(items.iter().flatten().count(), 28);
        for (slot, name) in [(47, "&8⇦ 上一页"), (51, "&8下一页 ⇨")] {
            assert_eq!(
                stack(slot).item().id(&host),
                "minecraft:black_stained_glass_pane"
            );
            assert_eq!(
                tags(slot).get(&"minecraft:custom_name".into()),
                Some(&colored_lore(name))
            );
            assert_eq!(
                tags(slot).get(&"minecraft:lore".into()),
                Some(&Tag::List(vec![
                    colored_lore(""),
                    colored_lore("&7(1 / 1)")
                ]))
            );
        }
        for row in 1..=4 {
            for col in 1..=7 {
                let slot = row * 9 + col;
                assert_eq!(items[slot].is_some(), matches!(slot, 10 | 11));
            }
        }
    }

    #[test]
    fn scan_uses_paper_localized_titles_amounts_and_order_for_existing_or_new_reserves() {
        use mod_api::{prelude::PlayersHost, testing::FakeHost};

        let mut host = FakeHost::new();
        let guide = Guide::default();
        for (uuid, language, title, names, singular, plural) in [
            (
                1,
                "en",
                "GEO-Scan Results",
                ["Nether Ice", "Oil", "Salt", "Uranium"],
                "Unit",
                "Units",
            ),
            (
                2,
                "zh-CN",
                "区块中的自然资源扫描结果",
                ["下界冰", "原油", "盐", "铀"],
                "单位",
                "单位",
            ),
            (
                3,
                "de",
                "GEO-Scan Ergebnisse",
                ["Nether-Eis", "Salz", "Uran", "Öl"],
                "Einheit",
                "Einheiten",
            ),
        ] {
            host.join(uuid, uuid as u32).persistent_data = Compound::from([(
                "PlayerPersisted".into(),
                Tag::compound([("slimefun:language", Tag::String(language.into()))]),
            )]);
            let language = guide.player_language(&host, host.player(uuid).unwrap());
            assert_eq!(scan_title(language), colored_label(&format!("&4{title}")));
            assert_eq!(
                resource_order(language).map(|resource| resource_name(language, resource)),
                names
            );
            assert_eq!(resource_amount(language, 0), format!("&8⇨ &e0 {plural}"));
            assert_eq!(resource_amount(language, 1), format!("&8⇨ &e1 {singular}"));
        }
        assert_eq!(Language::CHINESE.geo_tooltip("chunk"), "已扫描的区块");
        assert_eq!(Language::CHINESE.geo_tooltip("world"), "世界");
        assert_eq!(Language::CHINESE.geo_insufficient_complexity().count(), 3,);
        assert_eq!(
            Language::CHINESE.geo_scan_required(),
            "&4需要先进行自然资源扫描! &c请先使用自然资源扫描器!",
        );
    }

    #[test]
    fn transmitter_signal_and_penalties_match_the_four_paper_tiers() {
        let stats: Vec<_> = TRANSMITTERS
            .iter()
            .map(|spec| {
                (
                    spec.capacity,
                    spec.cost,
                    spec.strength(-4),
                    spec.strength(125),
                )
            })
            .collect();
        assert_eq!(
            stats,
            [
                (16, 1, 0, 125),
                (64, 3, 100, 600),
                (256, 11, 500, 2500),
                (1024, 43, 2100, 10100)
            ]
        );
    }
}
