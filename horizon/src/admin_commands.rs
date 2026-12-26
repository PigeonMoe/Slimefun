// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    CommandArgumentValue, CommandInvocation, CommandSource, HostTransaction, ItemStack, PlayerRef,
    Players, ServerHost,
};

use crate::{
    command_permissions as permissions, factory::charging_bench, guide, items, recipes, research,
    ticker_policy::Tickers,
};

pub(crate) fn teleporter(
    guide: &crate::guide::Guide,
    host: &mut dyn ServerHost,
    source: &CommandSource,
    command: &CommandInvocation,
    transport: &crate::gps_transport::Transport,
) -> Result<(), String> {
    let language = guide.command_language(host, source);
    let CommandSource::Player { player, .. } = *source else {
        return Err(language.command_message("only-players").into());
    };
    if !permissions::allowed(host, player, permissions::TELEPORTER) {
        return Err(language.command_message("no-permission").into());
    }
    let owner = waypoint_owner(host.players(), player.uuid(), command.argument("target")).map_err(
        |name| {
            language
                .command_message("unknown-player")
                .replace("%player%", name)
        },
    )?;
    transport
        .open_admin(guide, host, player, owner)
        .map_err(str::to_owned)
}

fn waypoint_owner<'a>(
    players: &dyn Players,
    caller: u128,
    target: Option<&'a CommandArgumentValue>,
) -> Result<u128, &'a str> {
    let Some(CommandArgumentValue::String(name)) = target else {
        return Ok(caller);
    };
    players
        .known_player_uuid(name)
        .ok_or(name.as_str())
}

pub(crate) fn charge(
    host: &mut dyn ServerHost,
    source: &CommandSource,
    language: guide::Language,
) -> &'static str {
    let CommandSource::Player { player, .. } = *source else {
        return language.command_message("only-players");
    };
    if !permissions::allowed(host, player, permissions::CHARGE) {
        return language.command_message("no-permission");
    }
    let Some(slot) = player.selected_slot(host).filter(|slot| *slot < 9) else {
        return "无法读取主手物品。";
    };
    let charged = player.inventory_slots(host).and_then(|slots| {
        let (_, held) = slots.into_iter().find(|(id, _)| *id == slot as u32)?;
        charging_bench::fully_charge(host, &held)
    });
    let Some(charged) = charged else {
        return language.command_message("commands.charge.not-rechargeable");
    };
    match player.set_inventory_slot(host, slot as u32, Some(charged)) {
        Ok(()) => language.command_message("commands.charge.charge-success"),
        Err(_) => "远古工艺无法更新主手物品。",
    }
}

fn give_amount(argument: Option<&CommandArgumentValue>) -> Result<u32, String> {
    // The word form lets the plugin return Paper's localized invalid-amount
    // error for malformed input. Accept typed invocations as well.
    match argument {
        None => Ok(1),
        Some(CommandArgumentValue::Integer(n)) if *n > 0 => Ok(*n as u32),
        Some(CommandArgumentValue::Integer(n)) => Err(n.to_string()),
        Some(CommandArgumentValue::String(raw)) => raw
            .parse::<i32>()
            .ok()
            .filter(|n| *n > 0 && raw.bytes().all(|b| b.is_ascii_digit()))
            .map(|n| n as u32)
            .ok_or_else(|| raw.clone()),
        _ => Err(String::new()),
    }
}

fn give_message(language: guide::Language, id: &str, amount: u32, target: Option<&str>) -> String {
    let key = if target.is_some() {
        "give-item"
    } else {
        "given-item"
    };
    let template = language.command_message(key);
    let mut message = template
        .replace("%item%", language.item_name(id).unwrap_or(id))
        .replace("%amount%", &amount.to_string());
    if let Some(target) = target {
        if template.contains("%player%") {
            message = message.replace("%player%", target);
        } else {
            // Some stock translations omit the recipient placeholder.
            message.push_str(&format!(" &7({target})"));
        }
    }
    message
}

pub(crate) fn give(
    guide: &guide::Guide,
    host: &mut dyn ServerHost,
    source: &CommandSource,
    command: &CommandInvocation,
    drop_excess: bool,
) -> String {
    let language = guide.command_language(host, source);
    let chinese = language == guide::Language::CHINESE;
    let authorized = match *source {
        CommandSource::Player { player, .. } => {
            permissions::allowed(host, player, permissions::CHEAT_ITEMS)
        }
        _ => source.permission().level() >= 2,
    };
    if !authorized {
        return language.command_message("no-permission").into();
    }
    let (Some(CommandArgumentValue::String(target)), Some(CommandArgumentValue::String(raw_id))) =
        (command.argument("target"), command.argument("item"))
    else {
        return language
            .command_message("usage")
            .replace("%usage%", "/sf give <Player> <Slimefun Item> [Amount]");
    };
    let Some(player) = host.players().player_by_name(target) else {
        return language
            .command_message("not-online")
            .replace("%player%", target);
    };
    if crate::player_sync::blocked(host, player.uuid()) {
        return if chinese {
            format!("玩家 {target} 的同步档案尚未就绪。")
        } else {
            format!("The synced profile for {target} is not ready.")
        };
    }
    let id = raw_id.to_ascii_uppercase();
    let kind = match guide::command_item(&id) {
        Some(Ok(kind)) => kind,
        Some(Err(_)) => return language.message("cheat.no-multiblocks").into(),
        None => {
            return language
                .command_message("invalid-item")
                .replace("%item%", raw_id);
        }
    };
    let count = match give_amount(command.argument("amount")) {
        Ok(n) => n,
        Err(value) => {
            return language
                .command_message("invalid-amount")
                .replace("%amount%", &value);
        }
    };
    let Some(mut stack) = kind.stack(host, 1) else {
        return if chinese {
            format!("当前服务器无法生成物品 {id}。")
        } else {
            format!("Could not create {id} on this server.")
        };
    };
    let Ok(remaining) = insert(host, player, &stack, count) else {
        return if chinese {
            format!("无法写入玩家 {target} 的背包。")
        } else {
            format!("Could not update {target}'s inventory.")
        };
    };
    let stored = count - remaining;
    if stored > 0 {
        let recipient = guide.player_language(host, player);
        let message = give_message(recipient, &id, stored, None);
        let _ = player.tell(host, guide.prefixed_message(&message));
    }
    let mut feedback = if stored > 0 {
        give_message(language, &id, stored, Some(target))
    } else {
        String::new()
    };
    if remaining == 0 {
        return feedback;
    }
    let dropped = drop_excess
        && stack.set_count(remaining).is_ok()
        && player
            .entity()
            .level(host)
            .zip(player.entity().position(host))
            .is_some_and(|(level, [x, y, z])| {
                matches!(level.spawn_item(host, x, y, z, stack, 10), Ok(Some(_)))
            });
    let name = language.item_name(&id).unwrap_or(&id);
    if !feedback.is_empty() {
        feedback.push(' ');
    }
    feedback.push_str(&match (dropped, chinese) {
        (true, true) => format!("&e已在 {target} 所在位置掉落 {remaining} 个{name}。"),
        (false, true) => format!("&c未向 {target} 发放 {remaining} 个{name}。"),
        (true, false) => format!("&eDropped {remaining} {name} &eat {target}'s location."),
        (false, false) => format!("&cCould not deliver {remaining} {name} &cto {target}."),
    });
    feedback
}

pub(crate) fn insert(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    item: &ItemStack,
    count: u32,
) -> Result<u32, ()> {
    let mut slots: [Option<ItemStack>; 36] = std::array::from_fn(|_| None);
    for (index, stack) in player.inventory_slots(host).ok_or(())? {
        if let Some(slot) = slots.get_mut(index as usize) {
            *slot = Some(stack);
        }
    }
    let (changes, remaining) = plan_slots(
        &slots,
        item,
        items::stack_limit(host, item),
        count,
        |slot| host.player_inventory_slot_empty(player, slot),
    )?;
    host.transaction(|host, _| {
        for (slot, updated) in changes {
            player
                .set_inventory_slot(host, slot, Some(updated))
                .map_err(|_| ())?;
        }
        Ok(remaining)
    })
}

fn plan_slots(
    slots: &[Option<ItemStack>; 36],
    item: &ItemStack,
    limit: u32,
    mut remaining: u32,
    empty: impl Fn(u32) -> Option<bool>,
) -> Result<(Vec<(u32, ItemStack)>, u32), ()> {
    let mut changes = Vec::new();
    // Paper fills compatible partial stacks before it occupies empty slots.
    for (index, slot) in slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| {
            slot.as_ref()
                .is_some_and(|stored| stored.is_stackable_with(item))
        })
        .chain(slots.iter().enumerate().filter(|(_, slot)| slot.is_none()))
    {
        if remaining == 0 {
            break;
        }
        // A removed mod's item is not listed, but it still occupies its slot.
        if slot.is_none() && !empty(index as u32).ok_or(())? {
            continue;
        }
        let existing = slot.as_ref().map_or(0, ItemStack::count);
        let amount = limit.saturating_sub(existing).min(remaining);
        if amount == 0 {
            continue;
        }
        let mut updated = item.clone();
        updated.set_count(existing + amount).map_err(|_| ())?;
        changes.push((index as u32, updated));
        remaining -= amount;
    }
    Ok((changes, remaining))
}

// The stock Paper ranks, in the order of config.yml.
const DEFAULT_RANKS: &[&str] = &[
    "Chicken",
    "Cow",
    "Spider",
    "Villager",
    "Beginner",
    "Clumsy Student",
    "Unskilled Student",
    "Incompetent Student",
    "Student",
    "Clumsy Apprentice",
    "Apprentice",
    "Skilled Apprentice",
    "Upcoming Mage",
    "Excellent Mage",
    "Young Magician",
    "Incompetent Magician",
    "Common Magician",
    "Magician",
    "Proficient Magician",
    "Skilled Magician",
    "Accustomed Magician",
    "Great Magician",
    "Clumsy Wizard",
    "Wizard",
    "Common Wizard",
    "Skilled Wizard",
    "Great Wizard",
    "Impressive Wizard",
    "Young Master",
    "Clumsy Master",
    "Upcoming Master",
    "Competent Master",
    "Master",
    "Skilled Master",
    "Excellent Master",
    "Great Master",
    "Proficient Master",
    "The Chosen One",
];

#[derive(Default)]
pub(crate) struct ResearchRanks(Mutex<Vec<String>>);

impl ResearchRanks {
    pub(crate) fn configure(&self, value: Option<&toml::Value>) {
        let ranks = value.and_then(toml::Value::as_array).and_then(|items| {
            items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect()
        });
        *self.0.lock().unwrap() = ranks.unwrap_or_default();
    }

    fn title(&self, unlocked: usize, total: usize) -> String {
        let ranks = self.0.lock().unwrap();
        let index = |len: usize| {
            if total == 0 {
                0
            } else {
                unlocked * (len - 1) / total
            }
        };
        if ranks.is_empty() {
            DEFAULT_RANKS[index(DEFAULT_RANKS.len())].into()
        } else {
            ranks[index(ranks.len())].clone()
        }
    }

    pub(crate) fn stats(
        &self,
        host: &dyn ServerHost,
        source: &CommandSource,
        command: &CommandInvocation,
        language: guide::Language,
    ) -> Result<Vec<String>, String> {
        let player = match command.argument("target") {
            Some(CommandArgumentValue::String(target)) => {
                let authorized = match *source {
                    CommandSource::Player { player, .. } => {
                        permissions::allowed(host, player, permissions::STATS_OTHERS)
                    }
                    CommandSource::Console { .. } => true,
                    _ => false,
                };
                if !authorized {
                    return Err(language.command_message("no-permission").into());
                }
                let Some(player) = host.players().player_by_name(target) else {
                    return Err(language
                        .command_message("not-online")
                        .replace("%player%", target));
                };
                player
            }
            _ => {
                let CommandSource::Player { player, .. } = *source else {
                    return Err(language.command_message("only-players").into());
                };
                player
            }
        };
        let unavailable = if language == guide::Language::CHINESE {
            "无法读取玩家的研究统计。"
        } else {
            "Could not read the player's research statistics."
        };
        let name = player.name(host).ok_or(unavailable)?;
        let data = player.persistent_data(host).ok_or(unavailable)?;
        let mut topics = BTreeMap::new();
        for topic in recipes::researches().chain(guide::research_topics()) {
            if !topic.id.is_empty() && research::policy::registered(topic.id) {
                topics.entry(topic.id).or_insert(topic);
            }
        }
        let tickers = Tickers::current();
        let (mut unlocked, mut total, mut cost) = (0, 0, 0);
        for topic in topics.into_values() {
            let researched = research::unlocked(&data, topic);
            if researched {
                cost = i32::wrapping_add(cost, research::policy::cost(topic));
            }
            if guide::research_has_enabled_items(topic.id, tickers) {
                total += 1;
                unlocked += usize::from(researched);
            }
        }
        let percent = if total == 0 {
            0.0
        } else {
            ((unlocked as f32 * 100.0 / total as f32) * 100.0).round() / 100.0
        };
        let color = match percent as u32 {
            0..16 => "&4",
            16..32 => "&c",
            32..48 => "&6",
            48..64 => "&e",
            64..80 => "&2",
            _ => "&a",
        };
        let title = self.title(unlocked, total);
        let lines = if language == guide::Language::CHINESE {
            [
                format!("&7玩家 &b{name} &7的研究统计"),
                format!("&7称号：&b{title}"),
                format!("&7研究进度：{color}{percent:.2}&r%&e（{unlocked} / {total}）"),
                format!("&7已解锁研究的经验等级合计：&b{cost}"),
            ]
        } else {
            [
                format!("&7Statistics for Player: &b{name}"),
                format!("&7Title: &b{title}"),
                format!("&7Research Progress: {color}{percent:?} &r% &e({unlocked} / {total})"),
                format!("&7Total XP Levels spent: &b{cost}"),
            ]
        };
        let [name, title, progress, cost] = lines;
        Ok(vec![
            String::new(),
            name,
            String::new(),
            title,
            progress,
            cost,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Slimefun;
    use mod_api::{
        Command, CommandArgument, Flow, Hooks, Identifier, PermissionLevel, RegisterCommandsEvent,
        RunModCommandEvent, Text, testing::FakeHost,
    };

    #[test]
    fn both_command_aliases_keep_their_authority_and_route_feedback() {
        let slimefun = Slimefun::default();
        let mut host = FakeHost::new();
        let mut commands = Vec::new();
        slimefun.register_commands(
            &mut host,
            &mut RegisterCommandsEvent {
                commands: &mut commands,
            },
        );
        let console = CommandSource::Console {
            permission: PermissionLevel::Owners,
        };
        let function = CommandSource::Function {
            id: Identifier::parse("test:no_operator").unwrap(),
            permission: PermissionLevel::All,
        };
        let dimension = host.level.level().dimension();

        for alias in ["sf", "slimefun"] {
            // A named grant for a non-op must reach the callback; execution checks its node.
            for syntax in [
                "guide",
                "open_guide",
                "search [query:text]",
                "cheat",
                "charge",
                "give [target:word] [item:word] [amount:word]",
                "stats",
                "stats <target:word>",
                "versions",
                "teleporter [target:word]",
                "timings [flags:text]",
                "backpack [owner:word] [id:word]",
            ] {
                assert!(commands.contains(&Command::new(&format!("{alias} {syntax}"))));
            }

            for (subcommand, arguments, source, feedback) in [
                ("charge", vec![], &console, "Slimefun 5> This command is only for Players"),
                ("give", vec![], &function, "Slimefun 5> You do not have the required permission to do this"),
                ("versions", vec![], &function, "你没有权限使用此命令。"),
                (
                    "teleporter",
                    vec![],
                    &console,
                    "Slimefun 5> This command is only for Players",
                ),
                (
                    "give",
                    vec![],
                    &console,
                    "Slimefun 5> Usage: /sf give <Player> <Slimefun Item> [Amount]",
                ),
            ] {
                let command = CommandInvocation::new(
                    vec![alias.into(), subcommand.into()],
                    arguments,
                    dimension,
                    [0.0; 3],
                );
                let outcome = slimefun.run_mod_command(
                    &mut host,
                    &mut RunModCommandEvent {
                        source,
                        command: &command,
                        cancelled: false,
                    },
                );
                assert_eq!(outcome, Flow::Cancel);
                assert_eq!(host.commands.feedback.pop(), Some(Text::literal(feedback)));
            }
            for (arguments, source, reason) in [
                (vec![], &console, "only-players"),
                (
                    vec![CommandArgument::new(
                        "target".into(),
                        CommandArgumentValue::String("Someone".into()),
                    )],
                    &function,
                    "no-permission",
                ),
            ] {
                let command = CommandInvocation::new(
                    vec![alias.into(), "stats".into()],
                    arguments,
                    dimension,
                    [0.0; 3],
                );
                slimefun.run_mod_command(
                    &mut host,
                    &mut RunModCommandEvent {
                        source,
                        command: &command,
                        cancelled: false,
                    },
                );
                let message = format!(
                    "{}{}",
                    slimefun.guide.chat_prefix(),
                    guide::Language::ENGLISH.command_message(reason)
                );
                assert_eq!(
                    host.commands.feedback.pop(),
                    Some(Text::literal(crate::hologram_projector::plain_label(
                        &message
                    )))
                );
            }
        }
    }

    #[test]
    fn give_and_recovery_aliases_use_the_configured_language_and_prefix_for_console_errors() {
        let plugin = Slimefun::default();
        let mut host = FakeHost::new();
        let options = toml::Value::Table("language='fr'\nchat-prefix='&a[SF] &r'".parse().unwrap());
        plugin.guide.configure_languages(Some(&options));
        let console = CommandSource::Console {
            permission: PermissionLevel::Owners,
        };
        let language = plugin.guide.command_language(&host, &console);
        for alias in ["sf", "slimefun"] {
            for action in ["give", "backpack", "teleporter"] {
                let expected = if action == "give" {
                    language
                        .command_message("usage")
                        .replace("%usage%", "/sf give <Player> <Slimefun Item> [Amount]")
                } else {
                    language.command_message("only-players").to_owned()
                };
                assert!(!expected.is_empty());
                let command = CommandInvocation::new(
                    vec![alias.into(), action.into()],
                    vec![],
                    host.level.level().dimension(),
                    [0.0; 3],
                );
                let mut event = RunModCommandEvent {
                    source: &console,
                    command: &command,
                    cancelled: false,
                };
                assert_eq!(plugin.run_mod_command(&mut host, &mut event), Flow::Cancel);
                let expected = crate::hologram_projector::plain_label(&format!("[SF] {expected}"));
                assert_eq!(host.commands.feedback.pop(), Some(Text::literal(expected)));
                assert!(host.commands.feedback.is_empty());
            }
        }
    }

    #[test]
    fn give_feedback_preserves_the_sender_recipient_and_amount_placeholders() {
        for language in [guide::Language::ENGLISH, guide::Language::CHINESE] {
            for (key, placeholders) in [
                ("give-item", &["%item%", "%amount%", "%player%"][..]),
                ("given-item", &["%item%", "%amount%"][..]),
                ("invalid-amount", &["%amount%"][..]),
                ("invalid-item", &["%item%"][..]),
                ("unknown-player", &["%player%"][..]),
            ] {
                let message = language.command_message(key);
                assert!(
                    placeholders.iter().all(|key| message.contains(key)),
                    "{key}: {message}"
                );
            }
            for key in [
                "commands.backpack.invalid-id",
                "commands.backpack.player-never-joined",
                "commands.backpack.backpack-does-not-exist",
                "commands.backpack.restored-backpack-given",
            ] {
                assert!(!language.command_message(key).is_empty(), "{key}");
            }
        }
    }

    #[test]
    fn give_amount_is_a_positive_paper_integer_and_defaults_to_one() {
        assert_eq!(give_amount(None), Ok(1));
        assert_eq!(give_amount(Some(&CommandArgumentValue::Integer(6))), Ok(6));
        for (value, count) in [("0003", 3), ("2147483647", i32::MAX as u32)] {
            assert_eq!(
                give_amount(Some(&CommandArgumentValue::String(value.into()))),
                Ok(count)
            );
        }
        for value in ["0", "-1", "+2", "2.5", "3m", "2147483648", ""] {
            let argument = CommandArgumentValue::String(value.into());
            assert_eq!(give_amount(Some(&argument)), Err(value.to_owned()));
        }
    }

    #[test]
    fn a_named_teleporter_loads_the_existing_offline_account_uuid() {
        struct AccountCache;
        impl Players for AccountCache {
            fn known_player_uuid(&self, name: &str) -> Option<u128> {
                name.eq_ignore_ascii_case("PreviousGuest").then_some(42)
            }
        }

        let named = CommandArgumentValue::String("previousguest".into());
        assert_eq!(waypoint_owner(&AccountCache, 15, None), Ok(15));
        assert_eq!(waypoint_owner(&AccountCache, 15, Some(&named)), Ok(42));
        let unknown = CommandArgumentValue::String("NoMatchingAccount".into());
        assert_eq!(
            waypoint_owner(&AccountCache, 15, Some(&unknown)),
            Err("NoMatchingAccount")
        );
    }

    #[test]
    fn give_merges_only_matching_paper_stacks_before_using_empty_slots() {
        let mut host = FakeHost::new();
        let kind = guide::command_item("FILLED_FLASK_OF_KNOWLEDGE")
            .unwrap()
            .unwrap();
        host.registries
            .resolve_items([Identifier::parse(kind.material()).unwrap()])
            .unwrap();
        let prototype = kind.stack(&host, 1).unwrap();
        let mut unrelated = ItemStack::of(prototype.item());
        unrelated.set_count(2).unwrap();
        let mut slots = std::array::from_fn(|_| Some(unrelated.clone()));
        slots[0] = None;
        slots[2] = Some(kind.stack(&host, 63).unwrap());

        let (changes, remaining) = plan_slots(&slots, &prototype, 64, 66, |_| Some(true)).unwrap();
        assert_eq!(remaining, 1);
        assert_eq!(
            changes.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
            [2, 0]
        );
        assert!(changes.iter().all(|(_, stack)| {
            stack.count() == 64
                && stack.is_stackable_with(&prototype)
                && items::item_id(stack).as_deref() == Some(kind.id())
        }));
        assert!(guide::command_item("GRIND_STONE").unwrap().is_err());
        assert!(guide::command_item("DIAMOND_BLOCK_NOT_A_SLIMEFUN_ID").is_none());
    }

    #[test]
    fn research_ranks_use_papers_truncated_fraction() {
        let ranks = ResearchRanks::default();
        assert_eq!(ranks.title(0, 0), DEFAULT_RANKS[0]);
        assert_eq!(
            ranks.title(1, 2),
            DEFAULT_RANKS[(DEFAULT_RANKS.len() - 1) / 2]
        );
        assert_eq!(ranks.title(100, 100), "The Chosen One");
        let config = "research-ranks = [\"甲\", \"乙\", \"丙\"]"
            .parse::<toml::Table>()
            .unwrap();
        ranks.configure(config.get("research-ranks"));
        assert_eq!(ranks.title(1, 2), "乙");
        ranks.configure(None);
        assert_eq!(ranks.title(100, 100), "The Chosen One");
    }
}
