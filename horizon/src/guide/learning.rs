// SPDX-License-Identifier: GPL-3.0-only

mod fireworks;

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{Compound, GameMode, Host, Identifier, PlayerRef, ServerHost, SoundSource, Tag};

use super::{Language, Page, Presentation, catalog, colored_label};
use crate::{random::Rolls, recipes::Research, research};

pub(super) use fireworks::research_rocket;
pub(crate) use fireworks::launch_random as launch_random_fireworks;
const PERSISTED: &str = "PlayerPersisted";
const PROGRESS: [(u32, u8); 6] = [(5, 0), (20, 23), (40, 44), (60, 57), (80, 92), (100, 100)];
const FULL_PROGRESS_TICKS: u32 = 10;
const SUCCESS_DISPLAY_TICKS: u32 = 25;

#[derive(Clone, Copy)]
pub(super) enum Preference {
    Fireworks,
    Animation,
}

impl Preference {
    fn key(self) -> &'static str {
        match self {
            Self::Fireworks => "slimefun:research_fireworks",
            Self::Animation => "slimefun:research_learning_animation",
        }
    }

    fn available(self, settings: Settings) -> bool {
        match self {
            Self::Fireworks => settings.enable_fireworks,
            Self::Animation => !settings.disable_animation,
        }
    }
}

#[derive(Clone, Copy)]
struct Settings {
    enable_fireworks: bool,
    free_in_creative: bool,
    disable_animation: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enable_fireworks: true,
            free_in_creative: true,
            disable_animation: false,
        }
    }
}

struct Study {
    topic: &'static Research,
    elapsed: u32,
    step: usize,
    return_path: Option<(Vec<Page>, Presentation)>,
}

#[derive(Default)]
pub(super) struct Learning {
    settings: Mutex<Settings>,
    active: Mutex<BTreeMap<u128, Study>>,
    rolls: Rolls,
    cancelled_previews: Mutex<BTreeMap<mod_api::TaskId, (PlayerRef, &'static Research)>>,
}

impl Learning {
    pub(super) fn configure(&self, config: Option<&toml::Value>) {
        let read = |key| {
            config
                .and_then(|table| table.get(key))
                .and_then(toml::Value::as_bool)
        };
        *self.settings.lock().unwrap() = Settings {
            enable_fireworks: read("enable-fireworks").unwrap_or(true),
            free_in_creative: read("free-in-creative-mode").unwrap_or(true),
            disable_animation: read("disable-learning-animation").unwrap_or(false),
        };
    }

    pub(super) fn option(
        &self,
        host: &dyn Host,
        player: PlayerRef,
        option: Preference,
    ) -> Option<bool> {
        if !research::policy::enabled() || !option.available(*self.settings.lock().unwrap()) {
            return None;
        }
        let local = player
            .persistent_data(host)
            .as_ref()
            .and_then(|data| local_preference(data, option));
        Some(local.unwrap_or_else(|| {
            let key = Identifier::parse(option.key()).expect("a Paper preference key");
            paper_preference(player.paper_persistent_value(host, &key).as_ref())
        }))
    }

    pub(super) fn toggle(&self, host: &mut dyn ServerHost, player: PlayerRef, option: Preference) {
        let Some(enabled) = self.option(host, player, option) else {
            return;
        };
        let Some(mut data) = player.persistent_data(host) else {
            return;
        };
        if set_preference(&mut data, option, !enabled) {
            let _ = player.set_persistent_data(host, data);
        }
    }

    pub(super) fn free_for(&self, host: &dyn Host, player: PlayerRef) -> bool {
        self.settings.lock().unwrap().free_in_creative && player.game_mode(host) == Some(GameMode::Creative)
    }

    /// Returns whether the guide should immediately redraw the current page.
    pub(super) fn start(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        topic: &'static Research,
        item: &'static str,
        path: &[Page],
        presentation: Presentation,
        guide: &super::Guide,
    ) -> bool {
        // Research.unlockFromGuide ignores further attempts until the first
        // unlock. The remaining success title is not part of that interval.
        if self
            .active
            .lock()
            .unwrap()
            .get(&player.uuid())
            .is_some_and(|study| study.step < PROGRESS.len())
        {
            return false;
        }
        let free = self.free_for(host, player);
        let delayed = !free && self.option(host, player, Preference::Animation) == Some(true);
        match research::begin(host, player, topic, free, delayed, Some(item)) {
            Ok(research::Purchase::Started) => {}
            Ok(research::Purchase::GuideCancelled) => return false,
            Ok(research::Purchase::InsufficientExperience) => {
                guide.tell_use_message(host, player, "not-enough-xp");
                return false;
            }
            Ok(research::Purchase::UnlockCancelled) => {
                if delayed && let Ok(id) = host.schedule_task(PROGRESS[0].0, 0) {
                    self.cancelled_previews.lock().unwrap().insert(id, (player, topic));
                }
                return false;
            }
            Err(message) => {
                let _ = player.tell(host, colored_label(&format!("&4{message}")));
                return false;
            }
        }
        if !delayed {
            let language = guide.player_language(host, player);
            guide.finish_granted_research(
                host,
                player,
                language,
                language.research(topic.id),
                None,
            );
            return true;
        }
        self.active.lock().unwrap().insert(
            player.uuid(),
            Study {
                topic,
                elapsed: 0,
                step: 0,
                return_path: Some((path.to_vec(), presentation)),
            },
        );
        host.close_menu(player.uuid());
        false
    }

    pub(super) fn resume(&self, host: &dyn Host, player: PlayerRef) {
        let Some((id, step)) = player
            .persistent_data(host)
            .as_ref()
            .and_then(research::pending)
        else {
            return;
        };
        let Some(elapsed) = completed_ticks(step) else {
            return;
        };
        let Some(topic) = catalog::research_topic(&id) else {
            return;
        };
        self.active
            .lock()
            .unwrap()
            .entry(player.uuid())
            .or_insert(Study {
                topic,
                elapsed,
                step,
                return_path: None,
            });
    }

    pub(super) fn tick(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        guide: &super::Guide,
    ) -> Option<(Vec<Page>, Presentation)> {
        let uuid = player.uuid();
        let (topic, step, percent) = {
            let mut active = self.active.lock().unwrap();
            let study = active.get_mut(&uuid)?;
            if study.step == PROGRESS.len() {
                study.elapsed += 1;
                let elapsed = study.elapsed - PROGRESS[PROGRESS.len() - 1].0;
                if elapsed >= FULL_PROGRESS_TICKS + SUCCESS_DISPLAY_TICKS {
                    return active.remove(&uuid)?.return_path;
                }
                if elapsed == FULL_PROGRESS_TICKS {
                    let topic = study.topic;
                    drop(active);
                    let language = guide.player_language(host, player);
                    let name = language.research(topic.id);
                    let title = colored_label(if language == Language::CHINESE { "&a解锁成功" } else { "&aResearch complete" });
                    let subtitle = colored_label(&format!("&f“{name}”"));
                    let _ = crate::player_title::show(host, player, title, subtitle, [0, SUCCESS_DISPLAY_TICKS as i32, 0]);
                }
                return None;
            }
            let (deadline, percent) = PROGRESS[study.step];
            study.elapsed = (study.elapsed + 1).min(deadline);
            if study.elapsed < deadline {
                return None;
            }
            (study.topic, study.step, percent)
        };
        let next = (step + 1 < PROGRESS.len()).then_some((step + 1) as i8);
        match research::advance(host, player, topic, step, next) {
            Ok(false) => {
                self.forget(uuid);
                None
            }
            Err(()) => None,
            Ok(true) if next.is_some() => {
                if let Some(study) = self.active.lock().unwrap().get_mut(&uuid) {
                    study.step += 1;
                }
                player.play_sound(
                    host,
                    "minecraft:entity.bat.takeoff",
                    SoundSource::Master,
                    0.7,
                    1.0,
                );
                let language = guide.player_language(host, player);
                let title = progress_title(language, topic, percent);
                let subtitle = progress_bar(language, percent);
                let _ = crate::player_title::show(host, player, title, subtitle, [0, 25, 5]);
                None
            }
            Ok(true) => {
                let language = guide.player_language(host, player);
                let name = language.research(topic.id);
                let title = progress_title(language, topic, percent);
                let subtitle = progress_bar(language, percent);
                let _ = crate::player_title::show(host, player, title, subtitle, [0, FULL_PROGRESS_TICKS as i32, 0]);
                guide.finish_granted_research(host, player, language, name, None);
                let mut active = self.active.lock().unwrap();
                if let Some(study) = active.get_mut(&uuid) {
                    study.step = PROGRESS.len();
                }
                None
            }
        }
    }

    pub(super) fn celebrate(&self, host: &mut dyn ServerHost, player: PlayerRef) {
        if self.option(host, player, Preference::Fireworks) == Some(true) {
            fireworks::launch_random(host, player, &self.rolls, 1);
        }
    }

    pub(super) fn cancelled_preview(
        &self,
        host: &mut dyn ServerHost,
        event: &mod_api::ScheduledTaskEvent<'_>,
        guide: &super::Guide,
    ) {
        if event.owner != "slimefun" {
            return;
        }
        let preview = self.cancelled_previews.lock().unwrap().remove(&event.id);
        if let Some((player, topic)) = preview && player.name(host).is_some() {
            let language = guide.player_language(host, player);
            player.play_sound(host, "minecraft:entity.bat.takeoff", SoundSource::Master, 0.7, 1.0);
            let _ = crate::player_title::show(
                host, player, progress_title(language, topic, 0), progress_bar(language, 0), [0, 25, 5],
            );
        }
    }

    pub(super) fn forget(&self, player: u128) {
        self.active.lock().unwrap().remove(&player);
    }

    pub(super) fn clear(&self) {
        self.cancelled_previews.lock().unwrap().clear();
        self.rolls.clear();
        self.active.lock().unwrap().clear();
    }
}

fn progress_title(language: Language, topic: &Research, percent: u8) -> mod_api::Text {
    let name = language.research(topic.id);
    let title = if language == Language::CHINESE {
        format!("&b正在解锁“{name}”")
    } else {
        language.research_message("progress").replace("%research%", name)
            .replace("%progress%", &format!("{percent}%"))
    };
    colored_label(&title)
}

fn progress_bar(language: Language, percent: u8) -> mod_api::Text {
    const WIDTH: usize = 20;
    let filled = usize::from(percent) * WIDTH / 100;
    let label = if language == Language::CHINESE { "&7进度 " } else { "" };
    colored_label(&format!(
        "{label}&a{}&7{}",
        "■".repeat(filled),
        "□".repeat(WIDTH - filled),
    ))
}

fn completed_ticks(step: usize) -> Option<u32> {
    if step < PROGRESS.len() {
        Some(
            step.checked_sub(1)
                .map_or(0, |previous| PROGRESS[previous].0),
        )
    } else {
        None
    }
}

fn local_preference(data: &Compound, option: Preference) -> Option<bool> {
    let value = data.get(&PERSISTED.into())?.get(option.key())?;
    match value {
        Tag::Byte(value) => Some(*value == 1),
        _ => None,
    }
}

fn paper_preference(value: Option<&Tag>) -> bool {
    !matches!(value, Some(Tag::Byte(value)) if *value != 1)
}

fn set_preference(data: &mut Compound, option: Preference, enabled: bool) -> bool {
    let Tag::Compound(saved) = data
        .entry(PERSISTED.into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return false;
    };
    saved.insert(option.key().into(), Tag::Byte(i8::from(enabled)));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    use mod_api::{
        __private::{
            built,
            game::{BackendMutRefOf, BackendRefOf},
        },
        BackendMutRef, BackendRef, PlayerDataRefusal, PlayerExperience, Text, TextFormError,
        TransactionSeal,
        prelude::{
            MenusServerHost, ModStateServerHost, PlayersBackend, PlayersBackendMut, PlayersClientBackend,
            PlayersHost,
        },
        testing::{FakeHost, FakeJournal},
        text::TextContent,
    };

    struct StudyHost {
        state: (Compound, i32),
        journal: FakeJournal<(Compound, i32)>,
        deny_experience_write: bool,
        veto_topic: Option<&'static str>,
        actions: Vec<(String, serde_json::Value, i32)>,
        timers: Vec<u32>,
        sounds: usize,
        messages: Vec<String>,
        titles: Vec<(String, String)>,
        title_times: Vec<[i32; 3]>,
        pending_subtitle: Option<Text>,
        permission: u8,
    }

    impl StudyHost {
        fn new(levels: i32) -> Self {
            Self {
                state: (Compound::new(), levels),
                journal: FakeJournal::default(),
                deny_experience_write: false,
                veto_topic: None,
                actions: vec![],
                timers: vec![],
                sounds: 0,
                messages: vec![],
                titles: vec![],
                title_times: vec![],
                pending_subtitle: None,
                permission: 0,
            }
        }
    }

    fn chinese_guide() -> crate::guide::Guide {
        let guide = crate::guide::Guide::default();
        guide.configure_languages(Some(
            &toml::from_str(
                "language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '&a[SF] '",
            )
            .unwrap(),
        ));
        guide
    }

    impl Host for StudyHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }

    impl ServerHost for StudyHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }

    impl PlayersHost for StudyHost {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            let mut identity = FakeHost::new();
            identity.join(1, 100);
            identity.player(uuid)
        }
    }
    mod_api::impl_host_areas!(StudyHost, except(players));
    mod_api::impl_server_host_areas!(StudyHost, except(mod_state, menus, players));
    impl mod_api::prelude::PlayersServerHost for StudyHost {
        fn permission_query_read(
            &self,
            key: &mod_api::PermissionNode,
            uuid: u128,
            _: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            assert_eq!(key.name, "slimefun.cheat.items");
            assert_eq!(uuid, 1);
            Ok(mod_api::PermissionRead {
                value: mod_api::PermissionValue::Boolean(self.permission > 0),
                builtin: false,
            })
        }
    }
    mod_api::impl_backend_areas!(StudyHost, except(players));
    mod_api::impl_backend_mut_areas!(StudyHost, except(players));
    impl mod_api::Backend for StudyHost {}
    impl mod_api::BackendMut for StudyHost {}
    impl PlayersClientBackend for StudyHost {}
    impl MenusServerHost for StudyHost {
        fn close_menu(&mut self, _: u128) {}
    }

    impl PlayersBackend for StudyHost {
        fn player_client_language(&self, _: PlayerRef) -> Option<String> {
            Some("en_us".into())
        }

        fn player_name(&self, _: PlayerRef) -> Option<String> {
            Some("Learner".into())
        }

        fn player_permission_level(&self, _: PlayerRef) -> Option<u8> {
            Some(self.permission)
        }

        fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
            Some(GameMode::Survival)
        }

        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            Some(self.state.0.clone())
        }

        fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
            None
        }

        fn player_experience(&self, _: PlayerRef) -> Option<PlayerExperience> {
            Some(
                built::PlayerExperience {
                    level: self.state.1,
                    progress: 0.0,
                    total: 0,
                }
                .into(),
            )
        }
    }

    fn title_line(text: &Text) -> String {
        text.children.iter().filter_map(|child| match &child.content {
            TextContent::Literal(text) => Some(text.as_str()),
            _ => None,
        }).collect()
    }

    impl PlayersBackendMut for StudyHost {
        fn player_set_persistent_data(
            &mut self,
            _: PlayerRef,
            data: Compound,
        ) -> Result<(), PlayerDataRefusal> {
            self.state.0 = data;
            Ok(())
        }

        fn player_set_experience_levels(&mut self, _: PlayerRef, level: i32) -> bool {
            if self.deny_experience_write {
                return false;
            }
            self.state.1 = level;
            true
        }

        fn player_tell(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
            self.messages.push(text.plain());
            Ok(true)
        }

        fn player_title_times(&mut self, _: PlayerRef, fade_in: i32, stay: i32, fade_out: i32) -> bool {
            assert_eq!(self.title_times.len(), self.titles.len());
            self.title_times.push([fade_in, stay, fade_out]);
            true
        }

        fn player_subtitle(&mut self, _: PlayerRef, subtitle: Text) -> Result<bool, TextFormError> {
            assert_eq!(self.title_times.len(), self.titles.len() + 1, "timing must precede subtitle");
            assert!(self.pending_subtitle.replace(subtitle).is_none());
            Ok(true)
        }

        fn player_title(&mut self, _: PlayerRef, title: Text) -> Result<bool, TextFormError> {
            let subtitle = self.pending_subtitle.take().expect("subtitle must precede title");
            self.titles.push((title_line(&title), title_line(&subtitle)));
            Ok(true)
        }

        fn player_play_sound(
            &mut self,
            _: PlayerRef,
            _: &str,
            _: SoundSource,
            _: f32,
            _: f32,
        ) -> bool {
            self.sounds += 1;
            true
        }
    }

    impl ModStateServerHost for StudyHost {
        fn schedule_task(&mut self, delay: u32, _: u64) -> Result<mod_api::TaskId, mod_api::ScheduleError> {
            self.timers.push(delay);
            Ok(mod_api::TaskId(self.timers.len() as u64))
        }

        fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
            self.actions.push((topic.to_owned(), serde_json::from_str(payload).unwrap(), self.state.1));
            self.veto_topic == Some(topic)
        }

        fn transaction_open(&mut self) -> TransactionSeal {
            self.journal.open(self.state.clone())
        }

        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            if let Some(state) = self.journal.close(seal, commit) {
                self.state = state;
            }
        }
    }

    #[test]
    fn configured_research_cost_registration_and_existing_progress_follow_paper() {
        use mod_api::{CommandInvocation, CommandSource, Flow, Hooks, PermissionLevel, RunModCommandEvent};
        use crate::{Slimefun, ticker_policy::Tickers};

        // Configuration belongs to a whole server. Give this test a process of
        // its own so concurrently running stock-config tests never see the overrides.
        const NAME: &str = "guide::learning::tests::configured_research_cost_registration_and_existing_progress_follow_paper";
        const CHILD: &str = "SLIMEFUN_RESEARCH_CONFIG_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            assert!(std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME])
                .env(CHILD, "1")
                .status().unwrap().success());
            return;
        }

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut identity = FakeHost::new();
        identity.join(1, 100);
        let player = identity.player(1).unwrap();
        let topic = catalog::research_topic("grind_stone").unwrap();
        let entry = catalog::lookup("GRIND_STONE").unwrap();
        let slimefun = Slimefun::default();
        let player_source = CommandSource::Player { player, permission: PermissionLevel::All };
        let command = |name: &str| CommandInvocation::new(
            vec!["sf".into(), name.into()], vec![], identity.level.level().dimension(), [0.0; 3],
        );
        let stats = command("stats");
        let research_command = command("research");
        let configure = |settings: &str| {
            let table: toml::Table = settings.parse().unwrap();
            research::policy::configure(Some(&toml::Value::Table(table)));
        };
        let mut host = StudyHost::new(7);
        let mut profile = crate::pm_profile::Profile {
            guide_issued: false,
            researches: Default::default(),
            legacy_researches: Default::default(),
            backpacks: Default::default(),
        };
        let (_, legacy) = crate::pm_profile::paper_researches().find(|(id, _)| *id == topic.id).unwrap();
        profile.legacy_researches.insert(legacy);
        configure("[slimefun.grind_stone]\ncost = 8");
        assert!(research::begin(&mut host, player, topic, false, false, None).is_err());
        assert_eq!(host.state, (Compound::new(), 7));
        let guide = chinese_guide();
        assert!(!guide.learning.start(
            &mut host,
            player,
            topic,
            "GRIND_STONE",
            &[Page::Main],
            Presentation::Book,
            &guide,
        ));
        assert_eq!(host.messages.pop().unwrap(), "[SF] 你没有足够的经验来解锁这个研究");
        assert_eq!(host.state, (Compound::new(), 7));
        assert_eq!(host.actions.len(), 1);
        assert_eq!(host.actions.pop().unwrap().0, "slimefun:player_pre_research");
        assert!(host.timers.is_empty());
        assert!(!super::super::unlocked(None, entry));
        assert!(!research::unlocked_persisted(None, topic));
        assert!(super::super::research_available(topic.id, Tickers::current(), None));
        configure("[slimefun.grind_stone]\ncost = 3");
        research::begin(&mut host, player, topic, false, false, None).unwrap();
        assert_eq!(host.state.1, 4);
        assert!(research::unlocked(&host.state.0, topic));
        identity.join(1, 100).persistent_data = host.state.0.clone();
        assert_eq!(slimefun.research_ranks.stats(&identity, &player_source, &stats, Language::CHINESE).unwrap().last().unwrap(), "&7已解锁研究的经验等级合计：&b3");
        let english = slimefun.research_ranks.stats(&identity, &player_source, &stats, Language::ENGLISH).unwrap();
        assert_eq!(english.len(), 6);
        assert!(english[0].is_empty() && english[2].is_empty());
        assert!(english[1].starts_with("&7Statistics for Player: &b"));
        assert!(english[3].starts_with("&7Title: &b"));
        assert!(english[4].starts_with("&7Research Progress: &4"));
        assert_eq!(english[5], "&7Total XP Levels spent: &b3");
        configure("[slimefun.grind_stone]\nenabled = false");
        assert!(!research::policy::registered(topic.id));
        assert!(research::unlocked(&Compound::new(), topic));
        assert!(super::super::unlocked(None, entry));
        assert!(research::unlocked_persisted(None, topic));
        assert!(!super::super::research_available(topic.id, Tickers::current(), None));
        assert_eq!(slimefun.research_ranks.stats(&identity, &player_source, &stats, Language::CHINESE).unwrap().last().unwrap(), "&7已解锁研究的经验等级合计：&b0");
        assert_eq!(research::bulk_change(&mut host, player, research::BulkChange::Clear).unwrap(), 0);
        assert!(!profile.slimefun_researches().contains("slimefun:grind_stone"));
        research::update_capture(&host.state.0, &mut profile).unwrap();
        assert!(profile.legacy_researches.contains(&legacy));
        assert!(profile.researches.contains("slimefun:grind_stone"));
        configure("enable-researching = false");
        assert!(research::policy::registered(topic.id));
        assert!(!research::policy::required(topic.id));
        assert!(!super::super::research_available(topic.id, Tickers::current(), None));
        assert_eq!(slimefun.guide.learning.option(&host, player, Preference::Animation), None);
        assert!(profile.slimefun_researches().contains("slimefun:grind_stone"));
        assert!(research::begin(&mut host, player, topic, false, false, None).is_err());
        assert_eq!(host.state.1, 4);
        identity.join(1, 100).persistent_data = Compound::from([(
            PERSISTED.into(), Tag::compound([("slimefun:language", Tag::String("zh-CN".into()))]),
        )]);
        let console = CommandSource::Console { permission: PermissionLevel::Owners };
        let label = "researching-is-disabled";
        let console_message = Text::literal(crate::hologram_projector::plain_label(&format!(
            "{}{}", slimefun.guide.chat_prefix(), slimefun.guide.command_language(&identity, &console).command_message(label),
        )));
        let player_message = slimefun.guide.prefixed_message(Language::CHINESE.command_message(label));
        for (source, expected) in [(&player_source, player_message), (&console, console_message)] {
            for command in [&stats, &research_command] {
                assert_eq!(slimefun.run_mod_command(&mut identity, &mut RunModCommandEvent {
                    source, command, cancelled: false,
                }), Flow::Cancel);
                assert_eq!(identity.commands.feedback.pop(), Some(expected.clone()));
            }
        }
        configure("[slimefun.grind_stone]\ncost = 0");
        let earned = std::mem::take(&mut host.state.0);
        assert!(research::unlocked(&earned, topic));
        assert!(!research::unlocked(&host.state.0, topic));
        research::begin(&mut host, player, topic, false, false, None).unwrap();
        assert_eq!(host.state.1, 4);
    }

    #[test]
    fn guide_veto_is_before_experience_and_unlock_veto_keeps_only_the_payment() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut identity = FakeHost::new();
        identity.join(1, 100);
        let player = identity.player(1).unwrap();
        let topic = catalog::research_topic("grind_stone").unwrap();
        let mut host = StudyHost::new(0);
        host.veto_topic = Some("slimefun:player_pre_research");
        assert!(matches!(research::begin(&mut host, player, topic, false, true, Some("GRIND_STONE")), Ok(research::Purchase::GuideCancelled)));
        assert_eq!(host.actions.len(), 1);
        assert_eq!(host.actions[0].1, serde_json::json!({
            "item": "GRIND_STONE", "research": "slimefun:grind_stone",
            "player": "00000000-0000-0000-0000-000000000001"
        }));
        host.state.1 = topic.cost + 3;
        host.veto_topic = Some("slimefun:research_unlock");
        host.actions.clear();
        assert!(matches!(research::begin(&mut host, player, topic, false, true, Some("GRIND_STONE")), Ok(research::Purchase::UnlockCancelled)));
        assert_eq!(host.actions[0].2, topic.cost + 3);
        assert_eq!((host.actions[1].0.as_str(), host.actions[1].2), ("slimefun:research_unlock", 3));
        assert!(host.actions[1].1.get("item").is_none());
        assert_eq!(host.state.1, 3);
        assert!(host.state.0.is_empty());

        let guide = crate::guide::Guide::default();
        host.state.1 = topic.cost + 3;
        assert!(!guide.learning.start(
            &mut host,
            player,
            topic,
            "GRIND_STONE",
            &[Page::Main],
            Presentation::Book,
            &guide
        ));
        assert_eq!(host.timers, [5]);
        assert!(host.messages.is_empty());
        let due = mod_api::ScheduledTaskEvent { owner: "slimefun", id: mod_api::TaskId(1), token: 0 };
        guide.scheduled_task(&mut host, &due);
        guide.scheduled_task(&mut host, &due);
        assert_eq!(host.titles.len(), 1);
        assert_eq!(host.title_times, [[0, 25, 5]]);
        assert_eq!(host.sounds, 1);
        assert!(guide.learning.active.lock().unwrap().is_empty());
        assert!(host.state.0.is_empty());

        host.veto_topic = None;
        host.actions.clear();
        assert!(matches!(research::begin(&mut host, player, topic, true, false, None), Ok(research::Purchase::Started)));
        assert_eq!(host.actions.len(), 1);
        assert_eq!(host.actions[0].0, "slimefun:research_unlock");
        assert!(research::unlocked(&host.state.0, topic));
    }

    #[test]
    fn guide_research_notices_use_the_item_name_or_id_and_the_players_current_language() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = StudyHost::new(20);
        let player = host.player(1).unwrap();
        let guide = chinese_guide();
        let topic = catalog::research_topic("grind_stone").unwrap();
        assert!(guide.refuses_item_research(&mut host, player, "GRIND_STONE"));
        guide.tell_missing_research(&mut host, player, "ADDON_OUTPUT");
        assert_eq!(
            host.messages,
            [
                r#"[SF] 你的知识还不足以理解这个物品. 你需要先解锁 "磨石""#,
                r#"[SF] 你的知识还不足以理解这个物品. 你需要先解锁 "ADDON_OUTPUT""#,
            ]
        );
        host.messages.clear();
        host.state.0.insert(
            PERSISTED.into(),
            Tag::compound([("slimefun:language", Tag::String("en".into()))]),
        );
        guide.learning.configure(Some(
            &toml::from_str("disable-learning-animation = true\nenable-fireworks = false").unwrap(),
        ));
        assert!(guide.learning.start(
            &mut host,
            player,
            topic,
            "GRIND_STONE",
            &[Page::Main],
            Presentation::Book,
            &guide,
        ));
        assert!(research::unlocked(&host.state.0, topic));
        assert!(!guide.refuses_item_research(&mut host, player, "GRIND_STONE"));
        assert_eq!(host.messages, [r#"[SF] You have unlocked "Grind Stone""#]);
        assert!(host.titles.is_empty());
        assert!(guide.learning.active.lock().unwrap().is_empty());
    }

    #[test]
    fn guide_search_prompt_uses_the_players_language_and_server_prefix() {
        use crate::guide::{Action, ChatInput, View};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = StudyHost::new(0);
        let guide = chinese_guide();
        let mut actions = vec![None; 54];
        actions[7] = Some(Action::SearchPrompt);
        guide.readers.lock().unwrap().entry(1).or_default().view = Some(View {
            window: 5,
            path: vec![Page::Main],
            presentation: Presentation::Book,
            actions,
            vanilla_rotation: None,
        });
        guide.clicked(
            &mut host,
            &mod_api::MenuClickedEvent {
                uuid: 1,
                window: 5,
                slot: 7,
                mode: 0,
                button: 0,
            },
        );
        assert_eq!(host.messages, ["[SF] 今天要搜些什么?"]);
        assert!(matches!(guide.take_prompt(1), Some(ChatInput::Search(_))));
    }

    #[test]
    fn failed_payment_rolls_back_and_resume_only_finishes_the_already_paid_research() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut identity = FakeHost::new();
        identity.join(1, 100);
        let player = identity.player(1).unwrap();
        let topic = catalog::research_topic("grind_stone").unwrap();
        let mut host = StudyHost::new(topic.cost + 4);
        host.deny_experience_write = true;
        assert!(!super::super::can_cheat(&host, player));
        host.permission = 1;
        assert!(super::super::can_cheat(&host, player));

        let guide = chinese_guide();
        assert!(!guide.learning.start(
            &mut host,
            player,
            topic,
            "GRIND_STONE",
            &[Page::Main],
            Presentation::Book,
            &guide
        ));
        assert_eq!(host.state, (Compound::new(), topic.cost + 4));
        assert_eq!(host.journal.closed(), [(1, false)]);
        host.messages.clear();

        host.deny_experience_write = false;
        assert!(!guide.learning.start(
            &mut host,
            player,
            topic,
            "GRIND_STONE",
            &[Page::Main],
            Presentation::Book,
            &guide
        ));
        assert_eq!(host.state.1, 4);
        for _ in 0..20 {
            assert!(guide.learning.tick(&mut host, player, &guide).is_none());
        }
        assert_eq!(host.sounds, 2);
        assert_eq!(research::pending(&host.state.0), Some((topic.id.into(), 2)));
        assert!(!research::unlocked(&host.state.0, topic));

        let reopened = chinese_guide();
        let config: toml::Table = "[researches]\nenable-fireworks = false".parse().unwrap();
        reopened.learning.configure(config.get("researches"));
        reopened.learning.resume(&host, player);
        host.actions.clear();
        assert!(!reopened.learning.start(
            &mut host,
            player,
            topic,
            "GRIND_STONE",
            &[Page::Main],
            Presentation::Book,
            &reopened
        ));
        assert!(host.messages.is_empty());
        assert!(host.actions.is_empty());
        for _ in 0..79 {
            assert!(
                reopened
                    .learning
                    .tick(&mut host, player, &reopened)
                    .is_none()
            );
        }
        assert!(!research::unlocked(&host.state.0, topic));
        assert!(
            reopened
                .learning
                .tick(&mut host, player, &reopened)
                .is_none()
        );
        assert!(research::unlocked(&host.state.0, topic));
        assert_eq!(research::pending(&host.state.0), None);
        assert_eq!(host.state.1, 4);
        assert_eq!(host.sounds, 5);
        let name = Language::CHINESE.research(topic.id);
        assert_eq!(host.messages, [format!(r#"[SF] 成功解锁研究 "{name}""#)]);
        assert_eq!(host.titles[0], (format!("正在解锁“{name}”"), format!("进度 {}", "□".repeat(20))));
        assert_eq!(host.titles[1].1, format!("进度 {}{}", "■".repeat(4), "□".repeat(16)));
        let full = (format!("正在解锁“{name}”"), format!("进度 {}", "■".repeat(20)));
        assert_eq!(host.titles.last(), Some(&full));
        for _ in 1..FULL_PROGRESS_TICKS {
            assert!(
                reopened
                    .learning
                    .tick(&mut host, player, &reopened)
                    .is_none()
            );
        }
        assert_eq!(host.titles.last(), Some(&full));
        assert!(reopened.learning.tick(&mut host, player, &reopened).is_none());
        assert_eq!(host.titles.last(), Some(&("解锁成功".into(), format!("“{name}”"))));
        assert_eq!(host.title_times[..5], [[0, 25, 5]; 5]);
        assert_eq!(host.title_times[5..], [[0, 10, 0], [0, 25, 0]]);
    }

    #[test]
    fn reads_a_paper_preference_and_keeps_other_saved_settings_when_changed() {
        assert!(paper_preference(None));
        assert!(paper_preference(Some(&Tag::Int(0))));
        assert!(paper_preference(Some(&Tag::Byte(1))));
        assert!(!paper_preference(Some(&Tag::Byte(0))));
        assert!(!paper_preference(Some(&Tag::Byte(2))));

        let mut data = Compound::from([(
            PERSISTED.into(),
            Tag::compound([("some-mod:setting", Tag::Byte(1))]),
        )]);
        let animation = Preference::Animation;
        assert_eq!(local_preference(&data, animation), None);
        assert!(set_preference(&mut data, animation, false));
        assert_eq!(local_preference(&data, animation), Some(false));
        assert!(set_preference(&mut data, animation, true));
        assert_eq!(local_preference(&data, animation), Some(true));
        assert!(set_preference(&mut data, Preference::Fireworks, false));
        assert_eq!(local_preference(&data, Preference::Fireworks), Some(false));
        assert_eq!(local_preference(&data, animation), Some(true));
        assert_eq!(
            data.get(&PERSISTED.into()).unwrap().get("some-mod:setting"),
            Some(&Tag::Byte(1))
        );
    }

    #[test]
    fn recovered_learning_progress_resumes_from_the_last_paper_milestone() {
        assert_eq!(
            (0..PROGRESS.len()).map(completed_ticks).collect::<Vec<_>>(),
            [Some(0), Some(5), Some(20), Some(40), Some(60), Some(80)],
        );
        assert_eq!(PROGRESS[5].0, 100);
        assert_eq!(completed_ticks(PROGRESS.len()), None);
    }
}
