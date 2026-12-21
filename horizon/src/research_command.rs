// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{CommandSource, ServerHost, Text};

use super::{BulkChange, UPDATE_ERROR, bulk_change, grant_live, learned_key, policy};
use crate::{command_permissions as permissions, guide::Guide, pm_profile};

pub(crate) fn usage(guide: &Guide, host: &mut dyn ServerHost, source: &CommandSource) {
    let language = guide.command_language(host, source);
    let message = language
        .command_message("usage")
        .replace("%usage%", "/sf research <Player> <all/reset/Research>");
    guide.command_feedback(host, source, &message);
}

pub(crate) fn manage(
    guide: &Guide,
    host: &mut dyn ServerHost,
    source: &CommandSource,
    first: &str,
    argument: &str,
) {
    let mut words = argument.split_whitespace();
    let Some(action) = words.next() else {
        return usage(guide, host, source);
    };
    if words.next().is_some() {
        return usage(guide, host, source);
    }
    let all = action.eq_ignore_ascii_case("all");
    let reset = action.eq_ignore_ascii_case("reset");
    let legacy = matches!(first, "all" | "clear") && !all && !reset && !action.contains(':');
    let language = guide.command_language(host, source);
    let authorized = match *source {
        CommandSource::Player { player, .. } => {
            permissions::allowed(host, player, permissions::CHEAT_RESEARCHES)
        }
        _ if legacy && source.permission().level() < 2 => {
            let _ = host
                .commands()
                .feedback(Text::literal("批量管理研究需要二级管理员权限。"));
            return;
        }
        CommandSource::Console { .. } => true,
        _ => source.permission().level() > 0,
    };
    if !authorized {
        return guide.command_feedback(host, source, language.command_message("no-permission"));
    }
    if legacy {
        return legacy_bulk(guide, host, first, action);
    }
    let Some(target) = host.players().player_by_name(first) else {
        let message = language
            .command_message("not-online")
            .replace("%player%", first);
        return guide.command_feedback(host, source, &message);
    };
    let name = target.name(host).unwrap_or_else(|| first.to_owned());
    let target_language = guide.player_language(host, target);
    if reset {
        return match bulk_change(host, target, BulkChange::Clear) {
            Ok(_) => {
                guide.cancel_research_animation(target);
                let message = target_language
                    .command_message("research.reset")
                    .replace("%player%", &name);
                let _ = target.tell(host, guide.prefixed_message(&message));
            }
            Err(message) => guide.command_feedback(host, source, message),
        };
    }
    let available = pm_profile::paper_researches()
        .map(|(id, _)| id)
        .filter(|id| policy::registered(id));
    let keys = if all {
        available.map(|id| format!("slimefun:{id}")).collect()
    } else {
        let key = action.to_ascii_lowercase();
        let Some(id) = key
            .strip_prefix("slimefun:")
            .filter(|id| available.into_iter().any(|current| current == *id))
        else {
            let message = language
                .command_message("invalid-research")
                .replace("%research%", action);
            return guide.command_feedback(host, source, &message);
        };
        vec![format!("slimefun:{id}")]
    };
    let Some(mut data) = target.persistent_data(host) else {
        return guide.command_feedback(host, source, UPDATE_ERROR);
    };
    for key in keys {
        if learned_key(&data, &key) {
            continue;
        }
        let title = target_language.research(
            key.strip_prefix("slimefun:")
                .expect("registered Slimefun topic"),
        );
        let recipient_language = if all { language } else { target_language };
        let notice = recipient_language
            .command_message("give-research")
            .replace("%player%", &name)
            .replace("%research%", title);
        if all {
            guide.command_feedback(host, source, &notice);
        }
        match grant_live(host, target, &mut data, &key) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(reason) => return guide.command_feedback(host, source, reason),
        }
        guide.finish_granted_research(
            host,
            target,
            target_language,
            title,
            (!all).then_some(notice.as_str()),
        );
    }
}

fn legacy_bulk(guide: &Guide, host: &mut dyn ServerHost, action: &str, name: &str) {
    let message = if let Some(player) = host.players().player_by_name(name) {
        let change = if action == "all" {
            BulkChange::UnlockAll
        } else {
            BulkChange::Clear
        };
        match bulk_change(host, player, change) {
            Ok(changed) => {
                if player.persistent_data(host).as_ref().and_then(super::pending).is_none() {
                    guide.cancel_research_animation(player);
                }
                let name = player.name(host).unwrap_or_else(|| name.to_owned());
                match change {
                    BulkChange::UnlockAll => {
                        format!("已为 {name} 解锁全部研究，新增 {changed} 项。")
                    }
                    BulkChange::Clear => format!("已为 {name} 清除研究，共 {changed} 项。"),
                }
            }
            Err(error) => error.to_owned(),
        }
    } else {
        format!("玩家 {name} 当前不在线。")
    };
    let _ = host.commands().feedback(Text::literal(message));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Slimefun;
    use mod_api::{
        __private::game::{BackendMutRefOf, BackendRefOf},
        BackendMutRef, BackendRef, Command, CommandArgument, CommandArgumentValue,
        CommandInvocation, Commands, Compound, Flow, Hooks, Host, PermissionLevel,
        PlayerDataRefusal, PlayerRef, Players, RegisterCommandsEvent, RunModCommandEvent, Tag, TextFormError,
        prelude::{
            PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersHost,
            ServicesServerHost,
        },
        testing::FakeHost,
    };

    struct CommandHost {
        game: FakeHost,
        #[cfg(not(feature = "sdk-26-4"))]
        permissions: mod_api::__private::permission_service::PermissionService,
        #[cfg(feature = "sdk-26-4")]
        permissions: crate::item_permissions::tests::PermissionService,
        admin: PlayerRef,
        target: PlayerRef,
        messages: Vec<(PlayerRef, Text)>,
        veto: Option<&'static str>,
    }

    impl Host for CommandHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for CommandHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl PlayersHost for CommandHost {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            self.game.player(uuid)
        }
    }
    impl mod_api::prelude::PlayersServerHost for CommandHost {
        #[cfg(feature = "sdk-26-4")]
        fn permission_query_read(
            &self,
            node: &mod_api::PermissionNode,
            uuid: u128,
            _: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            self.permissions.answer(self, node, uuid)
        }
        #[cfg(not(feature = "sdk-26-4"))]
        fn permission_value(
            &self,
            key: &mod_api::PermissionKey,
            target: mod_api::PermissionTarget,
            contexts: &mod_api::PermissionContexts,
        ) -> Result<mod_api::PermissionValue, mod_api::PermissionQueryError> {
            self.permissions.query_wire(self, key, target, contexts)
        }
    }
    mod_api::impl_host_areas!(CommandHost, except(players));
    mod_api::impl_server_host_areas!(CommandHost, except(players, services, mod_state));
    impl mod_api::prelude::ModStateServerHost for CommandHost {
        fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
            assert_eq!(topic, "slimefun:research_unlock");
            let event = serde_json::from_str::<serde_json::Value>(payload).unwrap();
            assert!(event.get("item").is_none());
            self.veto.is_some() && self.veto == event["research"].as_str()
        }
    }
    mod_api::impl_backend_areas!(CommandHost, except(players));
    mod_api::impl_backend_mut_areas!(CommandHost, except(players));
    impl mod_api::Backend for CommandHost {}
    impl mod_api::BackendMut for CommandHost {}
    impl PlayersClientBackend for CommandHost {}
    impl Players for CommandHost {
        fn player_by_name(&self, name: &str) -> Option<PlayerRef> {
            [self.admin, self.target]
                .into_iter()
                .find(|&p| self.game.player_name(p).unwrap().eq_ignore_ascii_case(name))
        }
    }
    impl ServicesServerHost for CommandHost {
        fn commands(&mut self) -> &mut dyn Commands {
            &mut self.game.commands
        }
        fn players(&self) -> &dyn Players {
            self
        }
    }
    impl PlayersBackend for CommandHost {
        fn player_permission_level(&self, player: PlayerRef) -> Option<u8> {
            Some(u8::from(player == self.admin))
        }
        fn player_name(&self, player: PlayerRef) -> Option<String> {
            self.game.player_name(player)
        }
        fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
            self.game.player_persistent_data(player)
        }
    }
    impl PlayersBackendMut for CommandHost {
        fn player_set_persistent_data(
            &mut self,
            player: PlayerRef,
            data: Compound,
        ) -> Result<(), PlayerDataRefusal> {
            self.game.player_set_persistent_data(player, data)
        }
        fn player_tell(&mut self, player: PlayerRef, line: Text) -> Result<bool, TextFormError> {
            self.messages.push((player, line));
            Ok(true)
        }
    }

    #[test]
    fn paper_commands_check_sender_and_target_deliver_each_localized_grant_once_and_preserve_legacy_aliases()
     {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut game = FakeHost::new();
        for (uuid, name, language) in [(1, "Admin", "en"), (2, "Learner", "zh-CN")] {
            let data = game.join(uuid, uuid as u32);
            data.name = name.into();
            data.persistent_data = Compound::from([(
                "PlayerPersisted".into(),
                Tag::compound([
                    ("slimefun:language", Tag::String(language.into())),
                    ("slimefun:research_fireworks", Tag::Byte(0)),
                    ("other:save", Tag::Byte(1)),
                ]),
            )]);
        }
        let admin = game.player(1).unwrap();
        let target = game.player(2).unwrap();
        let mut host = CommandHost {
            permissions: crate::item_permissions::tests::registered(
                &slimefun.guide.item_permissions,
                None,
            ),
            game,
            admin,
            target,
            messages: vec![],
            veto: None,
        };
        let console = CommandSource::Console {
            permission: PermissionLevel::Owners,
        };
        let operator = CommandSource::Player {
            player: admin,
            permission: PermissionLevel::All,
        };
        let guest = CommandSource::Player {
            player: target,
            permission: PermissionLevel::Owners,
        };
        let mut rows = vec![];
        slimefun.register_commands(
            &mut host,
            &mut RegisterCommandsEvent {
                commands: &mut rows,
            },
        );
        for alias in ["sf", "slimefun"] {
            assert!(rows.contains(&Command::new(&format!(
                "{alias} research [key:word] [operation:text]"
            ))));
        }
        let run = |host: &mut CommandHost, source: &CommandSource, first: &str, action: &str| {
            let mut args = vec![];
            for (key, value) in [("key", first), ("operation", action)] {
                if !value.is_empty() {
                    args.push(CommandArgument::new(
                        key.into(),
                        CommandArgumentValue::String(value.into()),
                    ));
                }
            }
            let cmd = CommandInvocation::new(
                vec!["sf".into(), "research".into()],
                args,
                host.game.level.level().dimension(),
                [0.0; 3],
            );
            assert_eq!(
                slimefun.run_mod_command(
                    host,
                    &mut RunModCommandEvent {
                        source,
                        command: &cmd,
                        cancelled: false
                    }
                ),
                Flow::Cancel
            );
        };
        let prefix = |message: &str| slimefun.guide.prefixed_message(message);
        run(&mut host, &guest, "Learner", "all");
        assert_eq!(
            host.game.commands.feedback.pop(),
            Some(prefix(
                crate::guide::Language::CHINESE.command_message("no-permission")
            ))
        );
        run(&mut host, &guest, "all", "Learner");
        assert_eq!(
            host.game.commands.feedback.pop(),
            Some(prefix(
                crate::guide::Language::CHINESE.command_message("no-permission")
            ))
        );
        run(&mut host, &console, "Offline", "reset");
        let console_notice = |msg: &str| {
            Text::literal(crate::hologram_projector::plain_label(&format!(
                "{}{msg}",
                slimefun.guide.chat_prefix()
            )))
        };
        let english = crate::guide::Language::ENGLISH;
        assert_eq!(
            host.game.commands.feedback.pop(),
            Some(console_notice(
                &english
                    .command_message("not-online")
                    .replace("%player%", "Offline")
            ))
        );
        run(&mut host, &operator, "Learner", "grind_stone");
        assert_eq!(
            host.game.commands.feedback.pop(),
            Some(prefix(
                &english
                    .command_message("invalid-research")
                    .replace("%research%", "grind_stone")
            ))
        );
        run(&mut host, &console, "Learner", "reset extra");
        assert_eq!(
            host.game.commands.feedback.pop(),
            Some(console_notice(&english.command_message("usage").replace(
                "%usage%",
                "/sf research <Player> <all/reset/Research>"
            )))
        );

        let chinese = crate::guide::Language::CHINESE;
        let title = chinese.research("grind_stone");
        host.veto = Some("slimefun:grind_stone");
        run(&mut host, &operator, "learner", "SLIMEFUN:GRIND_STONE");
        assert!(host.messages.is_empty());
        assert!(!learned_key(&target.persistent_data(&host).unwrap(), "slimefun:grind_stone"));
        host.veto = None;
        run(&mut host, &operator, "learner", "SLIMEFUN:GRIND_STONE");
        let give = chinese
            .command_message("give-research")
            .replace("%player%", "Learner")
            .replace("%research%", title);
        let unlocked = "&b成功解锁研究 &7\"%research%\"".replace("%research%", title);
        assert_eq!(
            host.messages,
            [(target, prefix(&unlocked)), (target, prefix(&give))]
        );
        assert!(host.game.commands.feedback.is_empty());
        run(&mut host, &console, "Learner", "slimefun:grind_stone");
        assert_eq!(host.messages.len(), 2);
        assert!(host.game.commands.feedback.is_empty());
        host.messages.clear();
        run(&mut host, &console, "Learner", "ALL");
        // Paper iterates its registration list. Each recipient sees the newly
        // granted topics in that order, including the translated display names.
        for (index, id) in ["walking_sticks", "portable_crafter", "fortune_cookie"]
            .into_iter()
            .enumerate()
        {
            let name = chinese.research(id);
            let report = english
                .command_message("give-research")
                .replace("%player%", "Learner")
                .replace("%research%", name);
            let unlocked = "&b成功解锁研究 &7\"%research%\"".replace("%research%", name);
            assert_eq!(host.game.commands.feedback[index], console_notice(&report));
            assert_eq!(host.messages[index], (target, prefix(&unlocked)));
        }
        let count = pm_profile::paper_researches().count() - 1;
        assert_eq!(host.messages.len(), count);
        assert_eq!(host.game.commands.feedback.len(), count);
        assert!(host.messages.iter().all(|(player, _)| *player == target));
        let granted_again = english
            .command_message("give-research")
            .replace("%player%", "Learner")
            .replace("%research%", title);
        assert!(
            !host
                .game
                .commands
                .feedback
                .contains(&console_notice(&granted_again))
        );
        host.messages.clear();
        host.game.commands.feedback.clear();
        run(&mut host, &console, "Learner", "Reset");
        let reset = chinese
            .command_message("research.reset")
            .replace("%player%", "Learner");
        assert_eq!(host.messages, [(target, prefix(&reset))]);
        assert!(host.game.commands.feedback.is_empty());
        let saved = host
            .game
            .players
            .get(2)
            .unwrap()
            .persistent_data
            .get(&"PlayerPersisted".into())
            .unwrap();
        assert_eq!(saved.get("slimefun:grind_stone"), None);
        assert_eq!(saved.get("other:save"), Some(&Tag::Byte(1)));
        run(&mut host, &console, "all", "Learner");
        assert_eq!(host.game.commands.feedback.len(), 1);
        run(&mut host, &console, "clear", "Learner");
        assert_eq!(host.game.commands.feedback.len(), 2);
    }
}
