// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use mod_api::{
    BlockEntityRef, Compound, Host, ItemStack, LevelRef, MenuClickedEvent, MenuClosedEvent,
    MenuReplace, MenuSlotPlace, PlayerRef, ServerHost, SoundSource, Tag, Text,
};

use crate::{
    android_items,
    android_library::{Entries, Library, Selection},
    android_machine::{self, FUEL, PAPER_SLOTS, Position},
    android_program::{self, Instruction, MAX_LENGTH, Mode, Script, Tier},
    gps_controls::{head_icon, icon},
    guide::{Guide, Language},
    hologram_projector::{colored_label, colored_lore},
    items::{HeadTexture, Kind},
    network_runtime, research,
};

#[derive(Clone, Copy)]
struct Anchor {
    level: LevelRef,
    pos: Position,
    entity: BlockEntityRef,
    mode: Mode,
}

#[derive(Clone)]
enum Screen {
    Main,
    Memory,
    Script(Script),
    Choices { script: Script, index: usize },
    Library { page: usize, rows: Arc<[Selection]> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Click {
    Activate,
    Delete,
    Duplicate,
    Vote(bool),
}

impl Screen {
    fn stale_edit(&self, slot: usize, saved: &Script, current: &Script) -> bool {
        // Opening the picker takes another machine snapshot. Don't let an old
        // draft inherit a new snapshot and overwrite a concurrent edit.
        saved != current
            && match self {
                Self::Script(script) => (1..script_return_slot(script)).contains(&slot),
                Self::Choices { .. } => true,
                _ => false,
            }
    }

    fn click(&self, event: &MenuClickedEvent) -> Option<(usize, Click)> {
        let crate::menu_click::Click { right, shift } = crate::menu_click::classify(event)?;
        let slot = usize::try_from(event.slot).ok()?;
        if slot >= 54 || (matches!(self, Self::Main) && !matches!(slot, 15..=17)) {
            return None;
        }
        // Paper only assigns special Shift actions to existing instructions
        // and uploaded scripts. All navigation and picker buttons ignore it.
        let click = match self {
            Self::Script(script) if right && (1..script.tokens().len() - 1).contains(&slot) => {
                if shift {
                    Click::Duplicate
                } else {
                    Click::Delete
                }
            }
            Self::Library { rows, .. } if slot < rows.len() => {
                if shift {
                    Click::Vote(!right)
                } else if right {
                    return None;
                } else {
                    Click::Activate
                }
            }
            _ => Click::Activate,
        };
        Some((slot, click))
    }
}

#[derive(Clone)]
struct View {
    anchor: Anchor,
    window: i32,
    screen: Screen,
    saved: Script,
}

#[derive(Default)]
pub(crate) struct Menus {
    views: Mutex<BTreeMap<u128, View>>,
    library: Library,
}

#[derive(Clone)]
pub(crate) struct Upload {
    anchor: Anchor,
    page: usize,
    script: Script,
}

impl Upload {
    pub(crate) fn level(&self) -> LevelRef {
        self.anchor.level
    }
}

const PAGE_SIZE: usize = 45;

fn storage_place(entity: BlockEntityRef, slot: usize) -> MenuSlotPlace {
    MenuSlotPlace::BlockEntityItems {
        entity,
        slot,
        allow_insert: slot == FUEL,
    }
}

fn script_return_slot(script: &Script) -> usize {
    let length = script.tokens().len();
    length - 1 + usize::from(length < MAX_LENGTH)
}

fn library_screen(page: usize) -> Screen {
    Screen::Library {
        page,
        rows: Arc::default(),
    }
}

pub(crate) fn can_manage(host: &dyn ServerHost, player: PlayerRef, owner: u128) -> bool {
    player.uuid() == owner
        || crate::command_permissions::allowed(
            host,
            player,
            crate::command_permissions::ANDROID_BYPASS,
        )
}

impl Menus {
    pub fn use_at(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        level: LevelRef,
        pos: Position,
    ) -> bool {
        let Some(mode) = network_runtime::android_at(host, level, pos) else {
            return false;
        };
        let Some(entity) = host.block_entity(level, pos) else {
            return true;
        };
        let Some(machine) = android_machine::data(host, level, pos) else {
            tell(
                host,
                player,
                "This Android's stored program is unavailable.",
            );
            return true;
        };
        if !can_manage(host, player, machine.owner) {
            let language = guide.player_language(host, player);
            let _ = player.tell(
                host,
                guide.prefixed_message(language.command_message("inventory.no-access")),
            );
            return true;
        }
        let (_, required) = android_items::kind_and_research(mode);
        if !research::can_use(host, player, required) {
            tell(
                host,
                player,
                &format!("Unlock {} to use this machine.", required.name),
            );
            return true;
        }
        self.open(
            guide,
            host,
            player,
            Anchor {
                level,
                pos,
                entity,
                mode,
            },
            Screen::Main,
        );
        true
    }

    fn open(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        anchor: Anchor,
        mut screen: Screen,
    ) {
        let Some(machine) = android_machine::data(host, anchor.level, anchor.pos) else {
            return;
        };
        let language = guide.player_language(host, player);
        let editor = || {
            colored_label(&format!(
                "&3{}",
                language.command_message("android.scripts.editor")
            ))
        };
        let (title, items) = match &mut screen {
            Screen::Main => (
                Text::literal("Programmable Android"),
                main_items(host, anchor.mode, &machine),
            ),
            Screen::Memory => (editor(), memory_items(host)),
            Screen::Script(script) => (editor(), script_items(host, script, language)),
            Screen::Choices { .. } => (editor(), choice_items(host, anchor.mode, language)),
            Screen::Library { page, rows } => {
                let entries = match self.library.load(host) {
                    Ok(entries) => entries,
                    Err(error) => {
                        tell(host, player, &error);
                        return;
                    }
                };
                let ids = entries.available(anchor.mode);
                let last = ids.len() / PAGE_SIZE;
                *page = (*page).min(last);
                let start = *page * PAGE_SIZE;
                *rows = ids[start..ids.len().min(start + PAGE_SIZE)]
                    .iter()
                    .filter_map(|&id| entries.get(id).map(|entry| entry.selection(id)))
                    .collect();
                (
                    Text::literal("Android Scripts"),
                    library_items(
                        host,
                        player,
                        anchor.mode,
                        &entries,
                        rows,
                        *page,
                        last,
                        language,
                    ),
                )
            }
        };
        let rows = (items.len() / 9) as u8;
        let mut backing = vec![MenuSlotPlace::Decoration; items.len()];
        if matches!(screen, Screen::Main) {
            for (slot, &menu) in PAPER_SLOTS.iter().enumerate() {
                backing[menu] = storage_place(anchor.entity, slot);
            }
        }
        if let Ok(Some(window)) = host.open_block_inventory_menu(
            player,
            anchor.entity,
            rows,
            title,
            items,
            MenuReplace::CloseFirst,
        ) {
            let bound = if matches!(screen, Screen::Main) {
                player.back_mod_menu_slots_with_empty_cursor(
                    host,
                    window,
                    backing,
                    PAPER_SLOTS[..FUEL].to_vec(),
                )
            } else {
                player.back_mod_menu_slots(host, window, backing)
            };
            if bound.is_err() {
                host.close_menu(player.uuid());
                return;
            }
            if matches!(screen, Screen::Library { .. }) {
                let _ = player.play_sound(
                    host,
                    "minecraft:block.note_block.hat",
                    SoundSource::Master,
                    0.7,
                    0.7,
                );
            }
            self.views.lock().unwrap().insert(
                player.uuid(),
                View {
                    anchor,
                    window,
                    screen,
                    saved: machine.script,
                },
            );
        }
    }

    pub fn clicked(
        &self,
        guide: &crate::guide::Guide,
        host: &mut dyn ServerHost,
        event: &MenuClickedEvent,
    ) {
        let Some(view) = self
            .views
            .lock()
            .unwrap()
            .get(&event.uuid)
            .cloned()
            .filter(|view| view.window == event.window)
        else {
            return;
        };
        // Only the main BlockMenu permits player-inventory actions. The
        // editor and script library are ChestMenus with a locked lower pane.
        let storage_click = matches!(event.mode, 2..=4 | 6)
            && crate::menu_click::classify(event).is_some()
            && matches!(view.screen, Screen::Main)
            && ((54..90).contains(&event.slot)
                || usize::try_from(event.slot).is_ok_and(|slot| PAPER_SLOTS.contains(&slot)));
        let action = view.screen.click(event);
        if !storage_click && action.is_none() {
            return;
        }
        // Permission listeners may close or replace a menu, including by
        // reopening the same Android with the same numeric window id.
        let special_menu = if event.mode > 1 {
            let Some(menu) = host.menu(event.uuid, event.window) else {
                return;
            };
            Some(menu)
        } else {
            None
        };
        let Some(player) = host.player(event.uuid) else {
            return;
        };
        let Anchor {
            level,
            pos,
            entity,
            mode,
        } = view.anchor;
        if player.entity().level(host) != Some(level)
            || host.block_entity(level, pos) != Some(entity)
            || network_runtime::android_at(host, level, pos) != Some(mode)
            || guide.refuses_activation(host, player, android_items::kind_and_research(mode).0.id())
        {
            host.close_menu(event.uuid);
            return;
        }
        let Some(mut machine) = android_machine::data(host, level, pos)
            .filter(|machine| can_manage(host, player, machine.owner))
        else {
            host.close_menu(event.uuid);
            return;
        };
        if storage_click {
            let Some(menu) = special_menu else {
                return;
            };
            let current = |host: &mut dyn ServerHost, index: usize| {
                let expected = mod_api::MenuSlotBacking::Place(storage_place(entity, index));
                host.menu(event.uuid, event.window) == Some(menu)
                    && menu.slot_backing(host, PAPER_SLOTS[index]) == Some(expected)
                    && host.player(event.uuid) == Some(player)
                    && player.entity().level(host) == Some(level)
                    && host.block_entity(level, pos) == Some(entity)
                    && network_runtime::android_at(host, level, pos) == Some(mode)
                    && self
                        .views
                        .lock()
                        .unwrap()
                        .get(&event.uuid)
                        .is_some_and(|live| {
                            live.window == view.window
                                && live.anchor.entity == entity
                                && matches!(live.screen, Screen::Main)
                        })
            };
            if menu.slot_count(host) != Some(90) || !current(host, FUEL) {
                return;
            }
            if matches!(event.mode, 2 | 6)
                && PAPER_SLOTS[..FUEL].contains(&(event.slot as usize))
                && menu.carried(host) != Some(None)
            {
                return;
            }
            let source = |host: &mut dyn ServerHost, slot: usize| {
                PAPER_SLOTS
                    .iter()
                    .position(|&p| p == slot)
                    .filter(|&index| current(host, index))
            };
            if matches!(event.mode, 3 | 6) {
                crate::menu_swap::cursor_click(
                    host,
                    event,
                    54,
                    None,
                    |host, slot| source(host, slot).is_some(),
                    |_, _| true,
                );
                return;
            }
            let refresh = if event.mode == 4 {
                if event.slot < 54 && source(host, event.slot as usize).is_none() {
                    return;
                }
                crate::menu_swap::throw(host, event, 54, None, |_, _| true)
            } else {
                crate::menu_swap::quick_swap(host, event, 54, None, |host, _, swap| {
                    let index = source(host, swap.slot as usize).ok_or(())?;
                    android_machine::swap_menu_slot(host, level, pos, machine.owner, index, swap)
                })
            };
            if refresh
                && current(host, FUEL)
                && let Some(latest) = android_machine::data(host, level, pos)
                && latest.owner == machine.owner
            {
                let items = main_items(host, mode, &latest);
                let _ = host.menu_set_items(event.uuid, event.window, items);
            }
            return;
        }
        let Some((slot, click)) = action else { return };
        // Only bound top-menu decorations are Android buttons. A key over
        // the player's inventory below a short script must never edit it.
        if let Some(menu) = special_menu
            && (host.menu(event.uuid, event.window) != Some(menu)
                || menu.slot_backing(host, slot)
                    != Some(mod_api::MenuSlotBacking::Place(MenuSlotPlace::Decoration)))
        {
            return;
        }
        if view.screen.stale_edit(slot, &view.saved, &machine.script) {
            tell(host, player, "The Android script changed in another menu.");
            return;
        }
        let language = guide.player_language(host, player);
        let mut changed = false;
        let mut pause_notice = None;
        let next = match view.screen {
            Screen::Main => match slot {
                15 => {
                    machine.paused = false;
                    save_or_close(
                        host,
                        player,
                        pos,
                        machine,
                        guide.prefixed_message(language.command_message("android.started")),
                    );
                    host.close_menu(event.uuid);
                    return;
                }
                17 => {
                    machine.paused = true;
                    save_or_close(
                        host,
                        player,
                        pos,
                        machine,
                        guide.prefixed_message(language.command_message("android.stopped")),
                    );
                    return;
                }
                16 => {
                    machine.paused = true;
                    changed = true;
                    pause_notice =
                        Some(guide.prefixed_message(language.command_message("android.stopped")));
                    Screen::Memory
                }
                _ => return,
            },
            Screen::Memory => match slot {
                1 => Screen::Script(machine.script.clone()),
                3 => Screen::Script(Script::default()),
                5 => library_screen(0),
                8 => Screen::Main,
                _ => return,
            },
            Screen::Script(mut script) => {
                let last = script.tokens().len() - 1;
                if slot == 0 || slot == script_return_slot(&script) {
                    Screen::Main
                } else if slot > last {
                    return;
                } else if click == Click::Activate {
                    Screen::Choices {
                        script,
                        index: slot,
                    }
                } else {
                    let edited = match click {
                        Click::Duplicate => script.duplicate(slot),
                        Click::Delete => script.edit(slot, None),
                        _ => return,
                    };
                    if edited.is_none() {
                        return;
                    }
                    machine.script = script.clone();
                    changed = true;
                    Screen::Script(script)
                }
            }
            Screen::Choices { mut script, index } => {
                let instruction = if slot == 9 {
                    None
                } else {
                    let Some(choice) = slot
                        .checked_sub(10)
                        .and_then(|offset| android_program::choices(mode).nth(offset))
                    else {
                        return;
                    };
                    Some(choice)
                };
                if script.edit(index, instruction).is_none() {
                    return;
                }
                machine.script = script.clone();
                changed = true;
                Screen::Script(script)
            }
            Screen::Library { page, rows } => {
                let next = match slot {
                    46 | 50 => {
                        let entries = match self.library.load(host) {
                            Ok(entries) => entries,
                            Err(error) => {
                                tell(host, player, &error);
                                return;
                            }
                        };
                        let Some(next) =
                            library_page(page, entries.available(mode).len(), slot == 46)
                        else {
                            return;
                        };
                        library_screen(next)
                    }
                    48 => {
                        let entries = match self.library.load(host) {
                            Ok(entries) => entries,
                            Err(error) => {
                                tell(host, player, &error);
                                return;
                            }
                        };
                        if entries.has_code(mode, &machine.script.source()) {
                            let _ = player.tell(
                                host,
                                guide.prefixed_message(
                                    language.command_message("android.scripts.already-uploaded"),
                                ),
                            );
                            return;
                        }
                        host.close_menu(event.uuid);
                        guide.prompt(
                            event.uuid,
                            crate::guide::ChatInput::Upload(Upload {
                                anchor: view.anchor,
                                page,
                                script: machine.script,
                            }),
                        );
                        for line in language.command_lines("android.scripts.enter-name") {
                            let _ = player.tell(host, colored_label(line));
                        }
                        return;
                    }
                    53 => Screen::Memory,
                    _ => {
                        let Some(selection) = rows.get(slot) else {
                            return;
                        };
                        let result = self.library.update(host, |host, entries| {
                            let id = selection.resolve(entries, mode)?;
                            if let Click::Vote(positive) = click {
                                if let Some(entry) =
                                    entries.get(id).filter(|entry| !entry.can_rate(event.uuid))
                                {
                                    let key = if entry.author == event.uuid {
                                        "android.scripts.rating.own"
                                    } else {
                                        "android.scripts.rating.already"
                                    };
                                    return Err(format!(
                                        "{}{}",
                                        guide.chat_prefix(),
                                        language.command_message(key)
                                    ));
                                }
                                entries.rate(id, event.uuid, positive)?;
                                Ok(library_screen(page))
                            } else {
                                if machine.script != view.saved {
                                    return Err(
                                        "The Android script changed in another menu.".into()
                                    );
                                }
                                let script = entries.download(id, mode)?;
                                machine.script = script;
                                if !android_machine::save(host, pos, machine) {
                                    return Err("The Android's changes could not be saved.".into());
                                }
                                Ok(Screen::Memory)
                            }
                        });
                        match result {
                            Ok(screen) => screen,
                            Err(error) => {
                                tell(host, player, &error);
                                return;
                            }
                        }
                    }
                };
                self.open(guide, host, player, view.anchor, next);
                return;
            }
        };
        if changed {
            if !matches!(next, Screen::Memory)
                && !android_machine::data(host, level, pos)
                    .is_some_and(|current| current.script == view.saved)
            {
                tell(host, player, "The Android script changed in another menu.");
                return;
            }
            if !android_machine::save(host, pos, machine) {
                tell(host, player, "The Android's changes could not be saved.");
                return;
            }
            if let Some(message) = pause_notice {
                let _ = player.tell(host, message);
            }
        }
        self.open(guide, host, player, view.anchor, next);
    }

    pub fn take_chat(
        &self,
        guide: &Guide,
        host: &mut dyn ServerHost,
        player_id: u128,
        title: &str,
        pending: Upload,
    ) -> Option<Text> {
        let player = host.player(player_id)?;
        let Anchor {
            level,
            pos,
            entity,
            mode,
        } = pending.anchor;
        if player.entity().level(host) != Some(level)
            || host.block_entity(level, pos) != Some(entity)
            || network_runtime::android_at(host, level, pos) != Some(mode)
            || guide.refuses_activation(host, player, android_items::kind_and_research(mode).0.id())
            || !android_machine::data(host, level, pos).is_some_and(|machine| {
                machine.script == pending.script && can_manage(host, player, machine.owner)
            })
        {
            return Some(Text::literal(
                "Your Android's script menu is no longer available.",
            ));
        }
        let Some(name) = player.name(host) else {
            return Some(Text::literal("The script author's name is unavailable."));
        };
        let upload = self.library.update(host, |_, entries| {
            entries.upload(mode, player_id, &name, title, &pending.script)
        });
        match upload {
            Ok(()) => {
                let language = guide.player_language(host, player);
                for line in language.command_lines("android.scripts.uploaded") {
                    let _ = player.tell(host, colored_label(line));
                }
                self.open(
                    guide,
                    host,
                    player,
                    pending.anchor,
                    library_screen(pending.page),
                );
                None
            }
            Err(error) => Some(Text::literal(error)),
        }
    }

    pub fn closed(&self, event: &MenuClosedEvent) {
        let mut views = self.views.lock().unwrap();
        if views
            .get(&event.uuid)
            .is_some_and(|view| view.window == event.window)
        {
            views.remove(&event.uuid);
        }
    }

    pub fn logout(&self, player: u128) {
        self.views.lock().unwrap().remove(&player);
    }

    pub fn clear(&self) {
        self.views.lock().unwrap().clear();
    }
}

fn save_or_close(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    pos: Position,
    machine: android_machine::Machine,
    message: Text,
) {
    if android_machine::save(host, pos, machine) {
        let _ = player.tell(host, message);
    } else {
        tell(host, player, "The Android's changes could not be saved.");
    }
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, message: &str) {
    let _ = player.tell(host, colored_label(message));
}

fn main_items(
    host: &dyn Host,
    mode: Mode,
    machine: &android_machine::Machine,
) -> Vec<Option<ItemStack>> {
    const BORDER: &[usize] = &[
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 18, 24, 25, 26, 27, 33, 35, 36, 42, 44, 45, 46, 47, 48, 49,
        50, 51, 52, 53,
    ];
    const OUT: &[usize] = &[10, 11, 12, 13, 14, 19, 23, 28, 32, 37, 38, 39, 40, 41];
    let mut items = vec![None; 54];
    for (slots, material) in [
        (BORDER, "minecraft:gray_stained_glass_pane"),
        (OUT, "minecraft:orange_stained_glass_pane"),
    ] {
        let pane = icon(host, Kind::Vanilla(material), " ", &[]);
        for &slot in slots {
            items[slot] = pane.clone();
        }
    }
    items[15] = head(host, "START", "Start/Continue", &[]);
    items[16] = head(
        host,
        "MEMORY",
        "Memory Core",
        &["Click to open the Script Editor".into()],
    );
    items[17] = head(host, "PAUSE", "Pause", &[]);
    let (fuel, examples) = match mode.tier() {
        Tier::Solid => ("solid fuel", "e.g. coal or wood"),
        Tier::Liquid => ("liquid fuel", "e.g. lava, oil or fuel"),
        Tier::Nuclear => (
            "radioactive fuel",
            "e.g. uranium, neptunium or boosted uranium",
        ),
    };
    items[34] = head(
        host,
        "FUEL",
        "⇩ Fuel Input ⇩",
        &[
            format!("This Android runs on {fuel}."),
            examples.to_owned(),
            format!("Remaining steps: {}", machine.fuel),
        ],
    );
    for (index, &slot) in PAPER_SLOTS.iter().enumerate() {
        items[slot] = android_machine::slot(host, machine, index);
    }
    items
}

fn memory_items(host: &dyn Host) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; 9];
    items[1] = head(
        host,
        "GO_FORWARD",
        "&2> Edit Script",
        &["Edits your current Script".into()],
    );
    items[3] = head(
        host,
        "NEW",
        "&4> Create new Script",
        &[
            "Deletes your current Script".into(),
            "and creates a blank one".into(),
        ],
    );
    items[5] = head(
        host,
        "GO_DOWN",
        "&6> Download a Script",
        &[
            "Download a Script from the Server".into(),
            "You can edit or simply use it".into(),
        ],
    );
    items[8] = head(
        host,
        "TURN_LEFT",
        "&6> Back",
        &["Return to the Android's interface".into()],
    );
    items
}

// ChestMenuUtils dims the outer buttons, but the downloader still wraps
// around. Paper also has an extra empty page at exact multiples of 45.
fn library_page(page: usize, total: usize, previous: bool) -> Option<usize> {
    let pages = total / PAGE_SIZE + 1;
    let next = if previous {
        (page + pages - 1) % pages
    } else {
        (page + 1) % pages
    };
    (next != page).then_some(next)
}

fn page_button(
    host: &dyn Host,
    language: Language,
    page: usize,
    last: usize,
    previous: bool,
) -> Option<ItemStack> {
    let (active, label) = if previous {
        (
            page > 0,
            format!("⇦ {}", language.message("pages.previous")),
        )
    } else {
        (page < last, format!("{} ⇨", language.message("pages.next")))
    };
    let (material, color) = if active {
        ("minecraft:lime_stained_glass_pane", "&f")
    } else {
        ("minecraft:black_stained_glass_pane", "&8")
    };
    let mut stack = Kind::Vanilla(material).stack(host, 1)?;
    stack
        .apply_components(&Compound::from([
            (
                "minecraft:custom_name".into(),
                colored_lore(&format!("{color}{label}")),
            ),
            (
                "minecraft:lore".into(),
                Tag::List(vec![
                    colored_lore(""),
                    colored_lore(&format!("&7({} / {})", page + 1, last + 1)),
                ]),
            ),
        ]))
        .ok()?;
    Some(stack)
}

fn library_items(
    host: &dyn ServerHost,
    player: PlayerRef,
    mode: Mode,
    library: &Entries,
    rows: &[Selection],
    page: usize,
    last: usize,
    language: Language,
) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; 54];
    items[PAGE_SIZE..].fill(icon(
        host,
        Kind::Vanilla("minecraft:gray_stained_glass_pane"),
        " ",
        &[],
    ));
    items[46] = page_button(host, language, page, last, true);
    items[48] = head(
        host,
        "GO_UP",
        "Upload a Script",
        &["Click to share your current script".into()],
    );
    items[50] = page_button(host, language, page, last, false);
    items[53] = head(host, "TURN_LEFT", "> Back", &[]);
    let (kind, _) = android_items::kind_and_research(mode);
    for (slot, entry) in rows
        .iter()
        .filter_map(|row| library.get(row.id))
        .enumerate()
    {
        let author = host
            .player(entry.author)
            .and_then(|player| player.name(host));
        let mut lore = vec![
            format!("by {}", author.as_deref().unwrap_or(&entry.author_name)),
            String::new(),
            format!("Downloads: {}", entry.downloads),
            format!("Rating: {:?}% ", entry.rating()),
            format!("{} ☺ | ☹ {}", entry.positive.len(), entry.negative.len()),
            String::new(),
            "Left Click to download this Script".into(),
            "(This will override your current Script)".into(),
        ];
        if entry.can_rate(player.uuid()) {
            lore.extend([
                String::new(),
                "Shift + Left Click to leave a positive Rating".into(),
                "Shift + Right Click to leave a negative Rating".into(),
            ]);
        }
        items[slot] = icon(host, kind, &entry.name, &lore);
    }
    items
}

fn instruction_name(language: Language, instruction: Instruction) -> &'static str {
    let key = format!("android.scripts.instructions.{}", instruction.id());
    let name = language.command_message(&key);
    if name.is_empty() {
        instruction.label()
    } else {
        name
    }
}

fn script_items(host: &dyn Host, script: &Script, language: Language) -> Vec<Option<ItemStack>> {
    // ChestMenu rounds up the last populated slot to a whole row.
    let repeat = script_return_slot(script);
    let mut items = vec![None; (repeat + 1).next_multiple_of(9)];
    let back = ["Left Click to return to the Android's interface".into()];
    items[0] = head(
        host,
        "START",
        instruction_name(language, Instruction::Start),
        &back,
    );
    let last = script.tokens().len() - 1;
    if last < repeat {
        items[last] = head(host, "NEW", "> Add new Command", &[]);
    }
    items[repeat] = head(
        host,
        "REPEAT",
        instruction_name(language, Instruction::Repeat),
        &back,
    );
    let lore = [
        "Left Click to edit".into(),
        "Right Click to delete".into(),
        "Shift + Right Click to duplicate".into(),
    ];
    for (index, token) in script.tokens().iter().enumerate().take(last).skip(1) {
        let name = match Instruction::parse(token) {
            Some(instruction) => instruction_name(language, instruction),
            None => token.as_str(),
        };
        items[index] = head(host, token, name, &lore);
    }
    items
}

fn choice_items(host: &dyn Host, mode: Mode, language: Language) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; (10 + android_program::choices(mode).count()).next_multiple_of(9)];
    items[..9].fill(icon(
        host,
        Kind::Vanilla("minecraft:gray_stained_glass_pane"),
        " ",
        &[],
    ));
    items[9] = head(host, "PAUSE", "Do nothing", &[]);
    for (index, choice) in (10..).zip(android_program::choices(mode)) {
        items[index] = head(host, choice.id(), instruction_name(language, choice), &[]);
    }
    items
}

fn head(host: &dyn Host, key: &str, name: &str, lore: &[String]) -> Option<ItemStack> {
    let key = match key {
        "FARM_EXOTIC_FORWARD" => "FARM_FORWARD",
        "FARM_EXOTIC_DOWN" => "FARM_DOWN",
        key if key.starts_with("ATTACK_") => "ATTACK",
        _ => key.strip_prefix("MOVE_AND_").unwrap_or(key),
    };
    let mut stack = if let Some((_, texture)) = SKINS.iter().find(|(id, _)| *id == key) {
        head_icon(host, texture, name, lore)
    } else {
        icon(host, Kind::Vanilla("minecraft:paper"), name, lore)
    }?;
    if name.contains('&') || name.contains('§') {
        stack
            .apply_components(&Compound::from([(
                "minecraft:custom_name".into(),
                colored_lore(name),
            )]))
            .ok()?;
    }
    Some(stack)
}

const SKINS: &[(&str, HeadTexture)] = &[
    (
        "ATTACK",
        HeadTexture {
            profile: [848262164, -1705363576, -1088649931, -1349646514],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2M3ZTZjNDBmNjhiNzc1ZjJlZmNkN2JkOTkxNmIzMjc4NjlkY2YyN2UyNGM4NTVkMGExOGUwN2FjMDRmZTEifX19",
        },
    ),
    (
        "CHOP_TREE",
        HeadTexture {
            profile: [-476162738, 1038692848, -1749521871, 1196710938],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzY0YmE0OTM4NGRiYTdiN2FjZGI0ZjcwZTkzNjFlNmQ1N2NiYmNiZjcyMGNmNGYxNmMyYmI4M2U0NTU3In19fQ==",
        },
    ),
    (
        "DIG_UP",
        HeadTexture {
            profile: [177738152, -712886039, -1887289086, -1381350062],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzJlNmNlMDExYWM5YTdhNzViMmZjZDQwOGFkMjFhM2FjMTcyMmY2ZTJlZWQ4NzgxY2FmZDEyNTUyMjgyYjg4In19fQ==",
        },
    ),
    (
        "DIG_FORWARD",
        HeadTexture {
            profile: [1919431423, 1855863686, -1851580769, -446152524],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2I2ZWEyMTM1ODM4NDYxNTM0MzcyZjJkYTZjODYyZDIxY2Q1ZjNkMmM3MTE5ZjJiYjY3NGJiZDQyNzkxIn19fQ==",
        },
    ),
    (
        "DIG_DOWN",
        HeadTexture {
            profile: [-77138982, -1332397099, -1746845057, 1867779294],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzhkODYyMDI0MTA4Yzc4NWJjMGVmNzE5OWVjNzdjNDAyZGJiZmNjNjI0ZTlmNDFmODNkOGFlZDhiMzlmZDEzIn19fQ==",
        },
    ),
    (
        "FUEL",
        HeadTexture {
            profile: [-1442515976, -1100268200, -1139489874, 993810157],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzkzNDNjZTU4ZGE1NGM3OTkyNGEyYzkzMzFjZmM0MTdmZThjY2JiZWE5YmU0NWE3YWM4NTg2MGE2YzczMCJ9fX0=",
        },
    ),
    (
        "CATCH_FISH",
        HeadTexture {
            profile: [614746120, 73350380, -1901274334, -1584263689],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2ZkNGZkZTUxMWY0NDU0MTAxZTRhMmE3MmJjODZmMTI5ODVkZmNkYTc2YjY0YmIyNGRjNjNhOWZhOWUzYTMifX19",
        },
    ),
    (
        "START",
        HeadTexture {
            profile: [2051923214, 1764440002, -1465804083, 1654626908],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzRhZTI5NDIyZGI0MDQ3ZWZkYjliYWMyY2RhZTVhMDcxOWViNzcyZmNjYzg4YTY2ZDkxMjMyMGIzNDNjMzQxIn19fQ==",
        },
    ),
    (
        "REPEAT",
        HeadTexture {
            profile: [781817581, 1102131614, -1748187270, 640604898],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2JjOGRlZjY3YTEyNjIyZWFkMWRlY2QzZDg5MzY0MjU3YjUzMTg5NmQ4N2U0Njk4MTMxMzFjYTIzNWI1YzcifX19",
        },
    ),
    (
        "WAIT",
        HeadTexture {
            profile: [712385068, -309118490, -1293123308, -143694330],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzJlZTE3NGY0MWU1OTRlNjRlYTMxNDFjMDdkYWY3YWNmMWZhMDQ1YzIzMGIyYjBiMGZiM2RhMTYzZGIyMmY0NTUifX19",
        },
    ),
    (
        "GO_FORWARD",
        HeadTexture {
            profile: [190581783, 516504217, -1762816564, 647721272],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2Q5YmY2ZGI0YWVkYTlkODgyMmI5ZjczNjUzOGU4YzE4YjlhNDg0NGY4NGViNDU1MDRhZGZiZmVlODdlYiJ9fX0=",
        },
    ),
    (
        "GO_UP",
        HeadTexture {
            profile: [-670096659, 758594443, -1792588429, -1893041658],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzEwNWEyY2FiOGI2OGVhNTdlM2FmOTkyYTM2ZTQ3YzhmZjlhYTg3Y2M4Nzc2MjgxOTY2ZjhjM2NmMzFhMzgifX19",
        },
    ),
    (
        "GO_DOWN",
        HeadTexture {
            profile: [-1408375074, -709478614, -2005606555, -1933638107],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2MwMTU4NmUzOWY2ZmZhNjNiNGZiMzAxYjY1Y2E3ZGE4YTkyZjczNTNhYWFiODlkMzg4NjU3OTEyNWRmYmFmOSJ9fX0=",
        },
    ),
    (
        "TURN_LEFT",
        HeadTexture {
            profile: [-306346492, -1326761251, -1640572749, -1231546449],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2ExODVjOTdkYmI4MzUzZGU2NTI2OThkMjRiNjQzMjdiNzkzYTNmMzJhOThiZTY3YjcxOWZiZWRhYjM1ZSJ9fX0=",
        },
    ),
    (
        "TURN_RIGHT",
        HeadTexture {
            profile: [-331308740, -2070925052, -1549426231, 1574221549],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzMxYzBlZGVkZDcxMTVmYzFiMjNkNTFjZTk2NjM1OGIyNzE5NWRhZjI2ZWJiNmU0NWE2NmMzNGM2OWMzNDA5MSJ9fX0=",
        },
    ),
    (
        "FARM_FORWARD",
        HeadTexture {
            profile: [185821184, -1539034433, -1957073323, 213852716],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzRkZTlhNTIyYzNkOWU3ZDg1ZjNkODJjMzc1ZGMzN2ZlY2M4NTZkYmQ4MDFlYjNiY2VkYzExNjUxOThiZiJ9fX0=",
        },
    ),
    (
        "FARM_DOWN",
        HeadTexture {
            profile: [-1628814217, 1089944264, -1437705605, -568766409],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzJkNDI5NmIzMzNkMjUzMTlhZjNmMzMwNTE3OTdmOWU2ZDgyMWNkMTlhMDE0ZmI3MTM3YmViODZhNGU5ZTk2In19fQ==",
        },
    ),
    (
        "INTERFACE_ITEMS",
        HeadTexture {
            profile: [-2123506543, 1539325144, -2064804428, -1891490068],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzkwYTRkYmY2NjI1YzQyYmU1N2E4YmEyYzMzMDk1NGE3NmJkZjIyNzg1NTQwZTg3YTVjOTY3MjY4NTIzOGVjIn19fQ==",
        },
    ),
    (
        "INTERFACE_FUEL",
        HeadTexture {
            profile: [131769886, -1323156926, -1590854046, -370301030],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzI0MzJmNTI4MmE1MDc0NWI5MTJiZTE0ZGVkYTU4MWJkNGEwOWI5NzdhM2MzMmQ3ZTk1Nzg0OTFmZWU4ZmE3In19fQ==",
        },
    ),
    (
        "NEW",
        HeadTexture {
            profile: [-1914612957, 625753127, -1372670388, 2036152987],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzE3MWQ4OTc5YzE4NzhhMDU5ODdhN2ZhZjIxYjU2ZDFiNzQ0ZjlkMDY4Yzc0Y2ZmY2RlMWVhMWVkYWQ1ODUyIn19fQ==",
        },
    ),
    (
        "PAUSE",
        HeadTexture {
            profile: [-1430806123, 377108335, -2105106683, -1825080643],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlLzE2MTM5ZmQxYzU2NTRlNTZlOWU0ZTJjOGJlN2ViMmJkNWI0OTlkNjMzNjE2NjYzZmVlZTk5Yjc0MzUyYWQ2NCJ9fX0=",
        },
    ),
    (
        "MEMORY",
        HeadTexture {
            profile: [728422456, 1251750602, -1768418679, 1199211128],
            value: "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHBzOi8vdGV4dHVyZXMubWluZWNyYWZ0Lm5ldC90ZXh0dXJlL2Q3OGYyYjdlNWU3NTYzOWVhN2ZiNzk2YzM1ZDM2NGM0ZGYyOGI0MjQzZTY2Yjc2Mjc3YWFkY2Q2MjYxMzM3In19fQ==",
        },
    ),
];

#[cfg(test)]
#[path = "android_swap_tests.rs"]
mod swap_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn downloader_buttons_dim_at_the_edges_but_wrap_like_paper() {
        let mut host = FakeHost::new();
        let dark = "minecraft:black_stained_glass_pane";
        let bright = "minecraft:lime_stained_glass_pane";
        host.registries
            .resolve_items([dark, bright].map(|id| Identifier::parse(id).unwrap()))
            .unwrap();
        for (page, previous, block, title) in [
            (0, true, dark, "&8⇦ 上一页"),
            (0, false, bright, "&f下一页 ⇨"),
            (1, true, bright, "&f⇦ 上一页"),
            (1, false, dark, "&8下一页 ⇨"),
        ] {
            let button = page_button(&host, Language::CHINESE, page, 1, previous).unwrap();
            assert_eq!(button.item().id(&host), block);
            let parts = button.components().unwrap().as_nbt();
            assert_eq!(
                parts.get(&"minecraft:custom_name".into()),
                Some(&colored_lore(title))
            );
            assert_eq!(
                parts.get(&"minecraft:lore".into()),
                Some(&Tag::List(vec![
                    colored_lore(""),
                    colored_lore(&format!("&7({} / 2)", page + 1))
                ]))
            );
            assert_eq!(library_page(page, 45, previous), Some(1 - page));
        }
        assert_eq!(library_page(0, 44, false), None);
        assert_eq!(library_page(0, 0, true), None);
        assert_eq!(library_page(0, 90, true), Some(2));
        assert_eq!(library_page(2, 90, false), Some(0));
    }

    #[test]
    fn a_stale_script_cannot_be_rebased_by_opening_the_instruction_picker() {
        let saved = Script::parse("START-WAIT-REPEAT").unwrap();
        let changed = Script::parse("START-GO_FORWARD-REPEAT").unwrap();
        for draft in [saved.clone(), Script::default()] {
            let editor = Screen::Script(draft.clone());
            let picker = Screen::Choices {
                script: draft.clone(),
                index: 1,
            };
            assert!(!editor.stale_edit(1, &saved, &saved));
            assert!(editor.stale_edit(1, &saved, &changed));
            assert!(editor.stale_edit(draft.tokens().len() - 1, &saved, &changed));
            assert!(!editor.stale_edit(0, &saved, &changed));
            assert!(!editor.stale_edit(script_return_slot(&draft), &saved, &changed));
            assert!(picker.stale_edit(10, &saved, &changed));
            assert!(!picker.stale_edit(10, &saved, &saved));
        }
    }

    #[test]
    fn editor_rows_follow_papers_last_slot_and_the_instruction_uses_the_players_language() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                [
                    "minecraft:player_head",
                    "minecraft:paper",
                    "minecraft:gray_stained_glass_pane",
                ]
                .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        assert_eq!(memory_items(&host).len(), 9);
        for (length, size, repeat) in [(2, 9, 2), (8, 9, 8), (9, 18, 9), (53, 54, 53), (54, 54, 53)]
        {
            let code = format!("START-{}REPEAT", "WAIT-".repeat(length - 2));
            let script = Script::parse(&code).unwrap();
            let items = script_items(&host, &script, Language::CHINESE);
            assert_eq!(items.len(), size);
            assert_eq!(script_return_slot(&script), repeat);
            assert!(items[repeat].is_some());
            assert_eq!(items.iter().flatten().count(), repeat + 1);
        }
        let normal = Mode::Normal(Tier::Solid);
        let choices = choice_items(&host, normal, Language::CHINESE);
        assert_eq!(choices.len(), 18);
        assert_eq!(
            choice_items(&host, Mode::Miner, Language::ENGLISH).len(),
            27
        );
        let wait = choices[10].as_ref().unwrap().components().unwrap().as_nbt();
        assert_eq!(
            wait.get(&"minecraft:custom_name".into()),
            Some(&colored_lore("&e等待 0.5s"))
        );
        assert_eq!(
            instruction_name(Language::ENGLISH, Instruction::Wait),
            "&eWait 0.5s"
        );
    }

    #[test]
    fn shift_activates_android_controls_and_leaves_inventory_slots_to_the_host() {
        let script = Script::parse("START-WAIT-REPEAT").unwrap();
        let choices = Screen::Choices {
            script: script.clone(),
            index: 1,
        };
        let library = library_screen(0);
        for mode in [0, 1] {
            for button in [0, 1] {
                let event = |slot| MenuClickedEvent {
                    uuid: 1,
                    window: 2,
                    slot,
                    button,
                    mode,
                };
                for (screen, slots) in [
                    (&Screen::Main, &[15, 16, 17][..]),
                    (&Screen::Memory, &[1, 3, 5, 8]),
                    (&Screen::Script(script.clone()), &[0, 2, 3]),
                    (&choices, &[9, 10]),
                    (&library, &[46, 48, 50, 53]),
                ] {
                    for &slot in slots {
                        assert_eq!(
                            screen.click(&event(slot)),
                            Some((slot as usize, Click::Activate))
                        );
                    }
                }
                for slot in PAPER_SLOTS
                    .map(|slot| slot as i32)
                    .into_iter()
                    .chain([-999, 54, 89])
                {
                    assert_eq!(Screen::Main.click(&event(slot)), None);
                }
            }
        }
    }

    #[test]
    fn only_existing_instructions_and_library_entries_have_special_shift_actions() {
        let script = Screen::Script(Script::parse("START-WAIT-REPEAT").unwrap());
        let mut entries = Entries::default();
        entries
            .upload(Mode::Farmer, 1, "Test", "Turn", &Script::default())
            .unwrap();
        entries
            .upload(
                Mode::Farmer,
                2,
                "Test",
                "Wait",
                &Script::parse("START-WAIT-REPEAT").unwrap(),
            )
            .unwrap();
        let library = Screen::Library {
            page: 0,
            rows: (0..2)
                .map(|id| entries.get(id).unwrap().selection(id))
                .collect(),
        };
        for (mode, button, instruction, entry) in [
            (0, 0, Some(Click::Activate), Some(Click::Activate)),
            (1, 0, Some(Click::Activate), Some(Click::Vote(true))),
            (0, 1, Some(Click::Delete), None),
            (1, 1, Some(Click::Duplicate), Some(Click::Vote(false))),
            (1, 2, None, None),
            (2, 1, Some(Click::Activate), Some(Click::Activate)),
            (2, 40, Some(Click::Activate), Some(Click::Activate)),
            (3, 2, Some(Click::Activate), Some(Click::Activate)),
            (4, 1, Some(Click::Activate), Some(Click::Activate)),
            (5, 0, None, None),
            (6, 1, Some(Click::Activate), Some(Click::Activate)),
        ] {
            let event = MenuClickedEvent {
                uuid: 1,
                window: 2,
                slot: 1,
                button,
                mode,
            };
            assert_eq!(script.click(&event), instruction.map(|click| (1, click)));
            assert_eq!(library.click(&event), entry.map(|click| (1, click)));
        }
    }
}
