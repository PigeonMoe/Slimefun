// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

use mod_api::{
    Compound, GameMode, Host, ItemStack, LevelRef, MenuClickedEvent, MenuClosedEvent, MenuReplace,
    PlayerRef, PlayerTeleportStatus, ScheduledTaskEvent, ServerHost, Tag, TaskId, Text, UseOnEvent,
};

use crate::{
    guide::{ChatInput, Guide, Language},
    hologram_projector::{colored_label, colored_lore},
    items::{ALUMINUM_BRONZE_INGOT, ELECTRIC_MOTOR, Kind, item},
    network_runtime,
    recipes::{CraftingRecipe, Research, Stack},
    research,
};

item!(
    ELEVATOR_PLATE,
    "stone_pressure_plate",
    "Elevator Plate",
    "aqua",
    None,
    None
);
pub(crate) const RESEARCH: Research = Research {
    id: "elevator",
    name: "Elevators",
    cost: 28,
};
pub(crate) const CRAFTING: CraftingRecipe = CraftingRecipe {
    inputs: [
        None,
        Some(Kind::Vanilla("minecraft:stone_pressure_plate")),
        None,
        Some(Kind::Vanilla("minecraft:piston")),
        Some(ELECTRIC_MOTOR),
        Some(Kind::Vanilla("minecraft:piston")),
        Some(ALUMINUM_BRONZE_INGOT),
        Some(ALUMINUM_BRONZE_INGOT),
        Some(ALUMINUM_BRONZE_INGOT),
    ],
    output: Stack {
        kind: ELEVATOR_PLATE,
        count: 2,
    },
    research: &RESEARCH,
};
pub(crate) const DEFAULT_FLOOR: &str = "§fFloor #0";
type Position = [i32; 3];
const PAGE_SIZE: usize = 27;
const PREVIOUS: usize = 29;
const NEXT: usize = 33;
const NAME: usize = 4;

#[derive(Default)]
pub(crate) struct Elevators(Mutex<State>);

#[derive(Default)]
struct State {
    activations: BTreeMap<(String, u128), Position>,
    viewers: BTreeMap<u128, View>,
    journeys: BTreeMap<TaskId, Journey>,
    ready: Vec<Journey>,
    arrived: BTreeSet<u128>,
}

#[derive(Clone, Copy)]
pub(crate) struct Anchor {
    pub(crate) level: LevelRef,
    pub(crate) pos: Position,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Floor {
    y: i32,
    number: usize,
    name: String,
}

#[derive(Clone)]
struct View {
    window: i32,
    anchor: Anchor,
    menu: Menu,
}

#[derive(Clone)]
enum Menu {
    Editor,
    Selector { floors: Vec<Floor>, page: usize },
}

struct Journey {
    player: u128,
    anchor: Anchor,
    floor: Floor,
}

fn researched(host: &dyn Host, player: PlayerRef) -> bool {
    player
        .persistent_data(host)
        .as_ref()
        .is_some_and(|saved| research::unlocked(saved, &RESEARCH))
}

pub(crate) fn refuses_placement(host: &mut dyn ServerHost, event: &UseOnEvent<'_>) -> bool {
    ELEVATOR_PLATE.matches(host, event.stack)
        && !host
            .player(event.player)
            .is_some_and(|player| can_use(host, player))
}

fn can_use(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    if researched(host, player) {
        return true;
    }
    let _ = player.tell(
        host,
        colored_label("&cUnlock Elevators with /sf research elevator."),
    );
    false
}

impl Elevators {
    pub(crate) fn step(&self, dimension: &str, player: u128, pos: Position) {
        self.0
            .lock()
            .unwrap()
            .activations
            .entry((dimension.to_owned(), player))
            .or_insert(pos);
    }

    fn should_open(&self, guide: &Guide, host: &mut dyn ServerHost, player: PlayerRef) -> bool {
        // Paper checks canUse in TeleporterListener before openInterface
        // consumes the one-shot suppression for an arriving player.
        !guide.refuses_activation(host, player, ELEVATOR_PLATE.id())
            && !self.0.lock().unwrap().arrived.remove(&player.uuid())
    }

    pub(crate) fn tick(&self, host: &mut dyn ServerHost, level: LevelRef, guide: &Guide) {
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        let triggers: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .activations
            .extract_if(.., |(dim, _), _| dim == &dimension)
            .collect();
        for ((_, uuid), pos) in triggers {
            let Some(player) = host
                .player(uuid)
                .filter(|player| on_plate(host, *player, level, pos))
            else {
                continue;
            };
            let anchor = Anchor { level, pos };
            if network_runtime::elevator_floor(host, level, pos).is_none()
                || !self.should_open(guide, host, player)
            {
                continue;
            }
            let floors = floors(host, anchor);
            if floors.len() < 2 {
                guide.tell_use_message(host, player, "machines.ELEVATOR.no-destinations");
            } else {
                self.open(
                    guide,
                    host,
                    player,
                    anchor,
                    Menu::Selector { floors, page: 1 },
                );
            }
        }
    }

    pub(crate) fn editor(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        pos: Position,
    ) -> bool {
        let Some((owner, _)) = network_runtime::elevator_floor(host, level, pos) else {
            return false;
        };
        if guide.refuses_activation(host, player, ELEVATOR_PLATE.id()) {
            return true;
        }
        if owner != player.uuid() {
            return false;
        }
        if can_use(host, player) {
            self.open(guide, host, player, Anchor { level, pos }, Menu::Editor);
        }
        true
    }

    fn open(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        anchor: Anchor,
        menu: Menu,
    ) {
        let language = guide.player_language(host, player);
        let (rows, title, items) = match &menu {
            Menu::Editor => {
                let Some(name) = anchor.owned_name(host, player) else {
                    return;
                };
                let mut items = vec![None; 9];
                items[NAME] = icon(
                    host,
                    "minecraft:name_tag",
                    "&7Floor Name &e(Click to edit)",
                    &[String::new(), format!("&f{name}")],
                );
                (
                    1,
                    colored_label(language.command_message("machines.ELEVATOR.editor-title")),
                    items,
                )
            }
            Menu::Selector { floors, page } => (
                4,
                colored_label(language.command_message("machines.ELEVATOR.pick-a-floor")),
                selector(host, language, floors, *page, anchor.pos[1]),
            ),
        };
        if let Ok(Some(window)) =
            host.open_menu(player.uuid(), rows, title, items, MenuReplace::CloseFirst)
        {
            self.0.lock().unwrap().viewers.insert(
                player.uuid(),
                View {
                    window,
                    anchor,
                    menu,
                },
            );
        }
    }

    pub(crate) fn clicked(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        event: &MenuClickedEvent,
    ) {
        if crate::menu_click::classify(event).is_none() {
            return;
        }
        let Some(view) = self
            .0
            .lock()
            .unwrap()
            .viewers
            .get(&event.uuid)
            .filter(|view| view.window == event.window)
            .cloned()
        else {
            return;
        };
        let Some(player) = host
            .player(event.uuid)
            .filter(|player| player.entity().level(host) == Some(view.anchor.level))
        else {
            return;
        };
        let Ok(slot) = usize::try_from(event.slot) else {
            return;
        };
        if slot >= 36 || (matches!(view.menu, Menu::Editor) && slot >= 9) {
            return;
        }
        if guide.refuses_activation(host, player, ELEVATOR_PLATE.id()) {
            return;
        }
        match view.menu {
            Menu::Editor if slot == NAME && view.anchor.owned_name(host, player).is_some() => {
                host.close_menu(event.uuid);
                guide.prompt(event.uuid, ChatInput::Floor(view.anchor));
                guide.tell_use_message(host, player, "machines.ELEVATOR.enter-name");
            }
            Menu::Selector { floors, page } => {
                if let Some(page) = page_for_click(floors.len(), page, slot) {
                    self.open(
                        guide,
                        host,
                        player,
                        view.anchor,
                        Menu::Selector { floors, page },
                    );
                } else if slot < PAGE_SIZE
                    && let Some(floor) = floors
                        .get((page - 1) * PAGE_SIZE + slot)
                        .filter(|floor| floor.y != view.anchor.pos[1])
                    && let Ok(task) = host.schedule_task(0, 0)
                {
                    self.0.lock().unwrap().journeys.insert(
                        task,
                        Journey {
                            player: event.uuid,
                            anchor: view.anchor,
                            floor: floor.clone(),
                        },
                    );
                }
            }
            _ => {}
        }
    }

    pub(crate) fn chat(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        anchor: Anchor,
        input: &str,
    ) -> Option<Text> {
        if guide.refuses_activation(host, player, ELEVATOR_PLATE.id()) {
            return None;
        }
        let uuid = player.uuid();
        let name = input.replace('§', "&");
        if anchor.owned_name(host, player).is_none()
            || !network_runtime::rename_elevator(host, anchor.level, anchor.pos, uuid, &name)
        {
            return Some(colored_label("&cThis elevator is no longer available."));
        }
        self.open(guide, host, player, anchor, Menu::Editor);
        let named = guide
            .player_language(host, player)
            .command_message("machines.ELEVATOR.named")
            .replace("%floor%", &name);
        Some(guide.prefixed_message(&named))
    }

    pub(crate) fn due(&self, host: &mut dyn ServerHost, event: &ScheduledTaskEvent<'_>) {
        if event.owner != "slimefun" {
            return;
        }
        let journey = self.0.lock().unwrap().journeys.remove(&event.id);
        if let Some(journey) = journey {
            if journey.anchor.level.in_place(host) {
                self.teleport(host, journey);
            } else {
                self.0.lock().unwrap().ready.push(journey);
            }
        }
    }

    pub(crate) fn tick_pre(&self, host: &mut dyn ServerHost, level: LevelRef) {
        let ready: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .ready
            .extract_if(.., |journey| journey.anchor.level == level)
            .collect();
        for journey in ready {
            self.teleport(host, journey);
        }
    }

    fn teleport(&self, host: &mut dyn ServerHost, journey: Journey) {
        let Journey {
            player,
            anchor: Anchor {
                level,
                pos: [x, _, z],
            },
            floor,
        } = journey;
        let Some(player) = host
            .player(player)
            .filter(|player| player.entity().level(host) == Some(level))
        else {
            return;
        };
        let Some((_, live_name)) = network_runtime::elevator_floor(host, level, [x, floor.y, z])
        else {
            return;
        };
        let Some([yaw, pitch]) = player.entity().rotation(host) else {
            return;
        };
        let Some(dimension) = level.dimension().id(host) else {
            return;
        };
        if player.teleport_checked(
            host,
            &dimension,
            destination([x, floor.y, z]),
            Some([flipped_yaw(yaw), pitch]),
        ) == Ok(PlayerTeleportStatus::Moved)
        {
            self.0.lock().unwrap().arrived.insert(player.uuid());
            let title = colored_label(&format!("&f{live_name}"));
            let _ = crate::player_title::show(host, player, title, Text::literal(""), [20, 60, 20]);
        }
    }

    pub(crate) fn closed(&self, event: &MenuClosedEvent) {
        let mut state = self.0.lock().unwrap();
        if state
            .viewers
            .get(&event.uuid)
            .is_some_and(|view| view.window == event.window)
        {
            state.viewers.remove(&event.uuid);
        }
    }

    pub(crate) fn logout(&self, player: u128) {
        let mut state = self.0.lock().unwrap();
        state.viewers.remove(&player);
        state.arrived.remove(&player);
        state.activations.retain(|(_, uuid), _| *uuid != player);
        state.journeys.retain(|_, journey| journey.player != player);
        state.ready.retain(|journey| journey.player != player);
    }

    pub(crate) fn unload(&self, host: &dyn Host, dimension: &str) {
        let still_open = |level: LevelRef| level.dimension().id(host).as_deref() != Some(dimension);
        let mut state = self.0.lock().unwrap();
        state
            .viewers
            .retain(|_, view| still_open(view.anchor.level));
        state
            .journeys
            .retain(|_, journey| still_open(journey.anchor.level));
        state
            .ready
            .retain(|journey| still_open(journey.anchor.level));
        state.activations.retain(|(dim, _), _| dim != dimension);
    }

    pub(crate) fn clear(&self) {
        *self.0.lock().unwrap() = State::default();
    }
}

impl Anchor {
    fn owned_name(self, host: &mut dyn ServerHost, player: PlayerRef) -> Option<String> {
        if player.entity().level(host) != Some(self.level) {
            return None;
        }
        let (owner, name) = network_runtime::elevator_floor(host, self.level, self.pos)?;
        (owner == player.uuid()).then_some(name)
    }
}

fn floors(host: &mut dyn ServerHost, anchor: Anchor) -> Vec<Floor> {
    let Some((min, height)) = anchor.level.height(host) else {
        return Vec::new();
    };
    let [x, _, z] = anchor.pos;
    enumerate_floors((min..min.saturating_add(height)).filter_map(|y| {
        let (_, name) = network_runtime::elevator_floor(host, anchor.level, [x, y, z])?;
        Some((y, name))
    }))
}

fn enumerate_floors(iter: impl Iterator<Item = (i32, String)>) -> Vec<Floor> {
    let mut floors = iter
        .enumerate()
        .map(|(number, (y, name))| Floor { y, number, name })
        .collect::<Vec<_>>();
    floors.reverse();
    floors
}

fn page_for_click(count: usize, page: usize, slot: usize) -> Option<usize> {
    let pages = 1 + count / PAGE_SIZE;
    match slot {
        PREVIOUS if page > 1 => Some(page - 1),
        NEXT if page < pages => Some(page + 1),
        _ => None,
    }
}

fn selector(
    host: &dyn Host,
    language: Language,
    floors: &[Floor],
    page: usize,
    current: i32,
) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; 36];
    for (slot, floor) in floors
        .iter()
        .skip((page - 1) * PAGE_SIZE)
        .take(PAGE_SIZE)
        .enumerate()
    {
        let (material, detail) = if floor.y == current {
            (
                "minecraft:compass",
                language.command_message("machines.ELEVATOR.current-floor"),
            )
        } else {
            (
                "minecraft:paper",
                language.command_message("machines.ELEVATOR.click-to-teleport"),
            )
        };
        items[slot] = icon(
            host,
            material,
            &format!("&7{}. &0{}", floor.number, floor.name),
            &[format!("{detail} &f{}", floor.name)],
        );
    }
    for (slot, item) in items.iter_mut().enumerate().skip(PAGE_SIZE) {
        *item = if page_for_click(floors.len(), page, slot).is_none() {
            icon(host, "minecraft:gray_stained_glass_pane", " ", &[])
        } else {
            let name = if slot == PREVIOUS {
                "&f⇦ Previous Page"
            } else {
                "&fNext Page ⇨"
            };
            icon(
                host,
                "minecraft:lime_stained_glass_pane",
                name,
                &[
                    String::new(),
                    format!("&7({page} / {})", 1 + floors.len() / PAGE_SIZE),
                ],
            )
        };
    }
    items
}

fn icon(
    host: &dyn Host,
    material: &'static str,
    name: &str,
    lines: &[String],
) -> Option<ItemStack> {
    let mut item = Kind::Vanilla(material).stack(host, 1)?;
    item.set_components(Compound::from([
        ("minecraft:custom_name".into(), colored_lore(name)),
        (
            "minecraft:lore".into(),
            Tag::List(lines.iter().map(|line| colored_lore(line)).collect()),
        ),
    ]))
    .ok()?;
    Some(item)
}

pub(crate) fn on_plate(host: &dyn Host, player: PlayerRef, level: LevelRef, pos: Position) -> bool {
    if player.entity().level(host) != Some(level)
        || player.game_mode(host) == Some(GameMode::Spectator)
    {
        return false;
    }
    player
        .entity()
        .bounding_box(host)
        .is_some_and(|bounds| touches_plate(bounds, pos))
}

// Horizon's plate_signal_strength tests the player's bounding box. Its
// center can be over the neighboring block or above the actual sensor.
fn touches_plate([min, max]: [[f64; 3]; 2], pos: Position) -> bool {
    let [x, y, z] = pos.map(f64::from);
    let plate_min = [x + 0.0625, y, z + 0.0625];
    let plate_max = [x + 0.9375, y + 0.25, z + 0.9375];
    (0..3).all(|axis| min[axis] < plate_max[axis] && max[axis] > plate_min[axis])
}

fn destination(pos: Position) -> [f64; 3] {
    let [x, y, z] = pos.map(f64::from);
    [x + 0.5, y + 0.4, z + 0.5]
}

fn flipped_yaw(yaw: f32) -> f32 {
    let rotated = yaw + 180.0;
    if rotated > 180.0 {
        rotated - 360.0
    } else {
        rotated
    }
}

pub(crate) fn decorate(id: &str, components: &mut Compound) {
    if id == ELEVATOR_PLATE.id() {
        components.insert(
            "minecraft:lore".into(),
            Tag::List(
                [
                    "",
                    "&fPlace an Elevator Plate on every floor",
                    "&fand you will be able to teleport between them.",
                    "",
                    "&eRight Click this Block &7to name it",
                ]
                .into_iter()
                .map(colored_lore)
                .collect(),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::item_permissions::tests::World;
    use mod_api::{Identifier, prelude::PlayersHost, testing::FakeHost};

    use super::*;

    #[test]
    fn floor_buttons_schedule_the_displayed_destination_for_hotkeys_but_never_drags() {
        use mod_api::Hooks;

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = crate::tests::click_world();
        host.game
            .players
            .get_mut(1)
            .unwrap()
            .persistent_data
            .insert(
                "PlayerPersisted".into(),
                Tag::compound([("slimefun:elevator", Tag::Byte(1))]),
            );
        let plugin = crate::Slimefun::default();
        let anchor = Anchor {
            level: host.game.level.level(),
            pos: [0, 64, 0],
        };
        let floors = enumerate_floors([(64, "Lobby".into()), (83, "Roof".into())].into_iter());
        plugin.elevators.0.lock().unwrap().viewers.insert(
            1,
            View {
                window: 52,
                anchor,
                menu: Menu::Selector { floors, page: 1 },
            },
        );
        let click = |window, slot, mode, button| MenuClickedEvent {
            uuid: 1,
            window,
            slot,
            mode,
            button,
        };
        for (window, slot, mode, button) in [
            (51, 0, 2, 1),
            (52, 1, 2, 1),
            (52, 2, 4, 0),
            (52, 0, 2, 9),
            (52, 0, 5, 1),
        ] {
            plugin.menu_clicked(&mut host, &mut click(window, slot, mode, button));
            assert_eq!(host.tasks, 0);
        }
        plugin.menu_clicked(&mut host, &mut click(52, 0, 2, 1));
        assert_eq!(host.tasks, 1);
        let state = plugin.elevators.0.lock().unwrap();
        let trip = &state.journeys[&TaskId(1)];
        assert_eq!(
            (trip.player, trip.floor.y, trip.floor.name.as_str()),
            (1, 83, "Roof")
        );
    }

    #[test]
    fn elevator_checks_permission_before_consuming_the_arrival_suppression() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        guide.item_permissions.configure(
            &"[item-permissions.ELEVATOR_PLATE]\npermission = 'test.elevator'"
                .parse()
                .unwrap(),
        );
        let mut host = World::carrying(&guide.item_permissions, &[], vec![RESEARCH.id]);
        let player = host.player(11).unwrap();
        let elevators = Elevators::default();
        assert!(!elevators.should_open(&guide, &mut host, player));
        elevators.0.lock().unwrap().arrived.insert(11);
        assert!(!elevators.should_open(&guide, &mut host, player));
        guide.item_permissions.configure(&toml::Table::new());
        assert!(!elevators.should_open(&guide, &mut host, player));
        assert!(elevators.should_open(&guide, &mut host, player));
    }

    #[test]
    fn gps_and_elevator_plates_detect_body_overlap_but_not_a_jump_above_the_sensor() {
        let pos = [-2, 64, 3];
        // The player's center is on x = -2.1 in block -3, but a foot is on the plate.
        assert!(touches_plate([[-2.4, 64.0, 3.2], [-1.8, 65.8, 3.8]], pos));
        assert!(!touches_plate([[-2.6, 64.0, 3.2], [-2.0, 65.8, 3.8]], pos));
        assert!(!touches_plate(
            [[-1.8, 64.25, 3.2], [-1.2, 66.05, 3.8]],
            pos
        ));
        assert!(touches_plate([[-1.8, 64.24, 3.2], [-1.2, 66.04, 3.8]], pos));
    }

    #[test]
    fn the_lowest_floor_is_zero_and_the_selector_shows_the_highest_floor_first() {
        let floors = enumerate_floors(
            [
                (-63, "&7Basement".to_owned()),
                (20, "&fLobby".to_owned()),
                (275, "&aRoof".to_owned()),
            ]
            .into_iter(),
        );
        assert_eq!(
            floors
                .iter()
                .map(|floor| (floor.number, floor.y))
                .collect::<Vec<_>>(),
            [(2, 275), (1, 20), (0, -63)]
        );
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:paper",
                    "minecraft:compass",
                    "minecraft:gray_stained_glass_pane",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let items = selector(&host, Language::ENGLISH, &floors, 1, 20);
        assert_eq!(items.len(), 36);
        assert_eq!(
            items[0].as_ref().unwrap().item().id(&host),
            "minecraft:paper"
        );
        assert_eq!(
            items[1].as_ref().unwrap().item().id(&host),
            "minecraft:compass"
        );
        let chinese = selector(&host, Language::CHINESE, &floors, 1, 20);
        for (slot, message) in [
            (0, "&e单击 &7传送至楼层: &f&aRoof"),
            (1, "&e你现在所在的楼层: &f&fLobby"),
        ] {
            let item = chinese[slot].as_ref().unwrap();
            assert_eq!(
                item.components()
                    .unwrap()
                    .as_nbt()
                    .get(&"minecraft:lore".into()),
                Some(&Tag::List(vec![colored_lore(message)])),
            );
        }
        assert!(items[3].is_none());
        assert_eq!(
            items[NEXT].as_ref().unwrap().item().id(&host),
            "minecraft:gray_stained_glass_pane"
        );
    }

    #[test]
    fn paper_pages_keep_the_extra_page_and_travel_keeps_the_original_coordinates_and_yaw() {
        assert_eq!(page_for_click(26, 1, NEXT), None);
        assert_eq!(page_for_click(27, 1, NEXT), Some(2));
        assert_eq!(page_for_click(27, 2, PREVIOUS), Some(1));
        assert_eq!(page_for_click(27, 2, NEXT), None);
        assert_eq!(destination([-20, 251, 7]), [-19.5, 251.4, 7.5]);
        assert_eq!(flipped_yaw(0.0), 180.0);
        assert_eq!(flipped_yaw(94.0), -86.0);
        assert_eq!(flipped_yaw(-95.0), 85.0);
        assert_eq!(CRAFTING.output.count, 2);
        assert_eq!(CRAFTING.inputs[4], Some(ELECTRIC_MOTOR));
        assert_eq!(CRAFTING.research.cost, 28);
    }
}
