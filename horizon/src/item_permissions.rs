// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
};

use crate::command_permissions;
#[cfg(feature = "sdk-26-4")]
use mod_api::{
    NodeDefault, PermissionDeclaration as PermissionNodeRegistration, PermissionLevel,
    PermissionValueType,
};
#[cfg(not(feature = "sdk-26-4"))]
use mod_api::{PermissionContexts, PermissionNodeRegistration, PermissionTarget};
use mod_api::{PermissionNode, PlayerRef, ServerHost};

#[derive(Default)]
pub(crate) struct ItemPermissions(RwLock<BTreeMap<String, Rule>>);

#[derive(Clone)]
struct Rule {
    node: Arc<str>,
    lore: Arc<[String]>,
}

#[derive(Clone)]
pub(crate) struct BlockedItem {
    pub(crate) lore: Arc<[String]>,
}

impl ItemPermissions {
    pub(crate) fn configure(&self, config: &toml::Table) {
        let rules = config
            .get("item-permissions")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flatten()
            .filter_map(|(item, config)| {
                let node = config.get("permission")?.as_str().unwrap_or("");
                if node == "none" {
                    return None;
                }
                let lore = config
                    .get("lore")
                    .and_then(toml::Value::as_array)
                    .map_or_else(
                        || {
                            vec![
                                "&rYou do not have the permission".into(),
                                "&rto access this item.".into(),
                            ]
                        },
                        |lines| {
                            lines
                                .iter()
                                .filter_map(toml::Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        },
                    );
                Some((
                    item.clone(),
                    Rule {
                        node: node.to_lowercase().into(),
                        lore: lore.into(),
                    },
                ))
            })
            .collect();
        *self.0.write().unwrap() = rules;
    }

    pub(crate) fn register(&self, out: &mut Vec<PermissionNodeRegistration>) {
        let rules = self.0.read().unwrap();
        let nodes = rules
            .values()
            .map(|rule| rule.node.as_ref())
            .chain(command_permissions::NODES.iter().copied())
            .collect::<BTreeSet<_>>();
        for node in nodes {
            if !valid_name(node) {
                continue;
            }
            // In Paper, registered public Slimefun permissions are public;
            // any other unregistered name gets Bukkit's OP default.
            let public = matches!(
                node,
                command_permissions::GUIDE | command_permissions::SEARCH
            );
            #[cfg(feature = "sdk-26-4")]
            out.push(PermissionNodeRegistration {
                node: PermissionNode::new(node, PermissionValueType::Boolean),
                default: NodeDefault::Level(if public {
                    PermissionLevel::All
                } else {
                    PermissionLevel::Moderators
                }),
            });
            #[cfg(not(feature = "sdk-26-4"))]
            out.push(PermissionNodeRegistration::new(
                &PermissionNode::<bool>::owned(node.to_owned()),
                [],
                move |host, player, _, _| {
                    Ok(public
                        || player
                            .and_then(|p| p.permission_level(host))
                            .is_some_and(|level| level > 0))
                },
            ));
        }
    }

    // Paper's armor tasks call canUse(player, false) again on every update.
    // A denied passive effect must not send messages on each tick.
    pub(crate) fn allows_worn(
        &self,
        host: &dyn ServerHost,
        player: PlayerRef,
        dimension: &str,
        id: &str,
        unlock: &crate::recipes::Research,
    ) -> bool {
        crate::availability::use_paper_item_denial(dimension, id).is_none()
            && self.denial(host, player, id).is_none()
            && crate::research::can_use(host, player, unlock)
    }

    pub(crate) fn configured(&self) -> bool {
        !self.0.read().unwrap().is_empty()
    }

    pub(crate) fn denial(
        &self,
        host: &dyn ServerHost,
        player: PlayerRef,
        id: &str,
    ) -> Option<BlockedItem> {
        let rule = self.0.read().unwrap().get(id).cloned()?;
        #[cfg(feature = "sdk-26-4")]
        let allowed =
            valid_name(&rule.node) && command_permissions::allowed(host, player, &rule.node);
        #[cfg(not(feature = "sdk-26-4"))]
        let allowed = valid_name(&rule.node)
            && matches!(
                PermissionNode::<bool>::owned(rule.node.to_string()).query(
                    host,
                    PermissionTarget::Online(player),
                    &PermissionContexts::default(),
                ),
                Ok(true)
            );
        if allowed {
            None
        } else {
            Some(BlockedItem { lore: rule.lore })
        }
    }
}

#[cfg(feature = "sdk-26-4")]
fn valid_name(node: &str) -> bool {
    mod_api::check_node_name(node).is_ok()
}

#[cfg(not(feature = "sdk-26-4"))]
fn valid_name(node: &str) -> bool {
    !node.split('.').any(str::is_empty)
        && !node.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::guide::Guide;
    use mod_api::{
        __private::game::{BackendMutRefOf, BackendRefOf, player_ref},
        Backend, BackendMut, BackendMutRef, BackendRef, Compound, EntityRef, Host, PermissionValue,
        Tag, Text, TextFormError, WorldEpoch,
        prelude::{
            PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersHost, PlayersServerHost,
        },
    };
    #[cfg(not(feature = "sdk-26-4"))]
    use mod_api::{
        __private::permission_service::{
            PermissionDefinition, PermissionHandler, PermissionQuery, PermissionService,
        },
        PermissionKey, PermissionQueryError,
    };

    #[derive(Default)]
    struct World {
        service: PermissionService,
        permission_level: u8,
        messages: Vec<Text>,
        commands: mod_api::testing::FakeCommands,
        queries: std::cell::RefCell<Vec<String>>,
    }
    impl Host for World {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl PlayersHost for World {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            (uuid == 11).then(|| player_ref(EntityRef::new(WorldEpoch::new(1), 1), uuid))
        }
    }
    mod_api::impl_host_areas!(World, except(players));

    impl Backend for World {}
    impl PlayersBackend for World {
        fn player_name(&self, _: PlayerRef) -> Option<String> {
            Some("TestPlayer".into())
        }

        fn player_permission_level(&self, _: PlayerRef) -> Option<u8> {
            Some(self.permission_level)
        }

        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            Some(Compound::from([(
                "PlayerPersisted".into(),
                Tag::compound([
                    ("slimefun:language", Tag::String("zh-CN".into())),
                    ("slimefun:solar_panel_and_helmet", Tag::Byte(1)),
                ]),
            )]))
        }
    }
    impl PlayersClientBackend for World {}
    mod_api::impl_backend_areas!(World, except(players));

    impl ServerHost for World {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl PlayersServerHost for World {
        #[cfg(feature = "sdk-26-4")]
        fn permission_query_read(
            &self,
            node: &PermissionNode,
            uuid: u128,
            _: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            self.queries.borrow_mut().push(node.name.clone());
            self.service.answer(self, node, uuid)
        }
        #[cfg(not(feature = "sdk-26-4"))]
        fn permission_value(
            &self,
            key: &PermissionKey,
            player: PermissionTarget,
            contexts: &PermissionContexts,
        ) -> Result<PermissionValue, PermissionQueryError> {
            assert!(matches!(player, PermissionTarget::Online(_)));
            self.queries.borrow_mut().push(key.name.clone());
            self.service.query_wire(self, key, player, contexts)
        }
    }
    impl mod_api::prelude::ServicesServerHost for World {
        fn commands(&mut self) -> &mut dyn mod_api::Commands {
            &mut self.commands
        }
    }
    mod_api::impl_server_host_areas!(World, except(players, services));

    impl BackendMut for World {}
    impl PlayersBackendMut for World {
        fn player_tell(&mut self, _: PlayerRef, message: Text) -> Result<bool, TextFormError> {
            self.messages.push(message);
            Ok(true)
        }
    }
    mod_api::impl_backend_mut_areas!(World, except(players));

    #[cfg(not(feature = "sdk-26-4"))]
    struct GiveOnly;
    #[cfg(not(feature = "sdk-26-4"))]
    impl PermissionHandler for GiveOnly {
        fn resolve(
            &self,
            node: &PermissionDefinition,
            query: &PermissionQuery<'_>,
        ) -> Result<PermissionValue, String> {
            Ok(PermissionValue::Bool(
                query.player.is_some() && node.key().name == "slimefun.cheat.items",
            ))
        }
    }

    #[cfg(not(feature = "sdk-26-4"))]
    struct RefusingPolicy;
    #[cfg(not(feature = "sdk-26-4"))]
    impl PermissionHandler for RefusingPolicy {
        fn resolve(
            &self,
            _: &PermissionDefinition,
            _: &PermissionQuery<'_>,
        ) -> Result<PermissionValue, String> {
            Err("policy unavailable".into())
        }
    }

    #[cfg(not(feature = "sdk-26-4"))]
    pub(crate) fn registered(rules: &ItemPermissions, policy: Option<&str>) -> PermissionService {
        let mut service = PermissionService::default();
        service
            .open(
                policy,
                |factories| {
                    factories
                        .register("policy", "fixture.give", |_| Ok(Box::new(GiveOnly)))
                        .map_err(|error| format!("{error:?}"))?;
                    factories
                        .register("policy", "fixture.policy", |_| Ok(Box::new(RefusingPolicy)))
                        .map_err(|error| format!("{error:?}"))
                },
                |registry| {
                    let mut declarations = Vec::new();
                    rules.register(&mut declarations);
                    for node in declarations {
                        registry
                            .register_wire("slimefun", node.key, node.contexts, move |query| {
                                node.default.resolve(
                                    query.host,
                                    query.player,
                                    query.uuid,
                                    query.contexts,
                                )
                            })
                            .map_err(|error| format!("{error:?}"))?;
                    }
                    Ok(())
                },
            )
            .unwrap();
        service
    }

    #[cfg(feature = "sdk-26-4")]
    #[derive(Default)]
    pub(crate) struct PermissionService {
        rules: BTreeMap<PermissionNode, NodeDefault>,
        policy: Option<String>,
    }

    #[cfg(feature = "sdk-26-4")]
    impl PermissionService {
        pub(crate) fn answer(
            &self,
            host: &dyn ServerHost,
            node: &PermissionNode,
            uuid: u128,
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            use mod_api::{PermissionError, PermissionRead};
            let player = host.player(uuid).ok_or(PermissionError::UnknownPlayer)?;
            let default = self.rules.get(node).ok_or(PermissionError::Unregistered)?;
            let grant = match self.policy.as_deref() {
                Some("fixture.give") => node.name == "slimefun.cheat.items",
                Some(_) => return Err(PermissionError::HandlerFailed),
                None => match default {
                    NodeDefault::Level(level) => player
                        .permission_level(host)
                        .is_some_and(|actual| actual >= level.level()),
                    _ => return Err(PermissionError::WrongType),
                },
            };
            Ok(PermissionRead {
                value: PermissionValue::Boolean(grant),
                builtin: self.policy.is_none(),
            })
        }
    }

    #[cfg(feature = "sdk-26-4")]
    pub(crate) fn registered(rules: &ItemPermissions, policy: Option<&str>) -> PermissionService {
        let mut declarations = Vec::new();
        rules.register(&mut declarations);
        let mut service = PermissionService {
            policy: policy.map(str::to_owned),
            ..Default::default()
        };
        for declaration in declarations {
            assert!(
                service
                    .rules
                    .insert(declaration.node, declaration.default)
                    .is_none()
            );
        }
        service
    }

    #[test]
    fn command_nodes_share_item_registration_and_follow_the_selected_policy() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let rules = ItemPermissions::default();
        rules.configure(
            &r#"
            [item-permissions.GUIDE_TEST]
            permission = "SLIMEFUN.command.guide"
            [item-permissions.A]
            permission = "slimefun.cheat.items"
            [item-permissions.B]
            permission = "slimefun.cheat.items"
        "#
            .parse()
            .unwrap(),
        );
        let mut declarations = Vec::new();
        rules.register(&mut declarations);
        assert_eq!(declarations.len(), 13);
        let mut world = World {
            service: registered(&rules, None),
            ..Default::default()
        };
        let player = world.player(11).unwrap();
        for &node in command_permissions::NODES {
            assert_eq!(
                command_permissions::allowed(&world, player, node),
                matches!(node, "slimefun.command.guide" | "slimefun.command.search"),
                "{node}",
            );
        }
        world.permission_level = 4;
        for &node in command_permissions::NODES {
            assert!(command_permissions::allowed(&world, player, node), "{node}");
        }
        world.service = registered(&rules, Some("fixture.give"));
        assert!(!command_permissions::allowed(
            &world,
            player,
            command_permissions::OPEN_GUIDE
        ));
        assert!(rules.denial(&world, player, "GUIDE_TEST").is_some());
        world.permission_level = 0;
        assert!(command_permissions::allowed(
            &world,
            player,
            command_permissions::CHEAT_ITEMS
        ));
        assert!(rules.denial(&world, player, "A").is_none());
        assert!(!command_permissions::allowed(
            &world,
            player,
            command_permissions::CHEAT_RESEARCHES
        ));
        world.permission_level = 4;
        world.service = registered(&rules, Some("fixture.policy"));
        for &node in command_permissions::NODES {
            assert!(
                !command_permissions::allowed(&world, player, node),
                "{node}"
            );
        }
    }

    #[test]
    fn both_paper_aliases_query_the_exact_live_node_before_performing_each_action() {
        use mod_api::{
            CommandArgument, CommandArgumentValue, CommandInvocation, CommandSource, DimensionKey,
            Flow, Hooks, PermissionLevel, RunModCommandEvent,
        };

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let mut world = World {
            service: registered(&plugin.guide.item_permissions, Some("fixture.policy")),
            permission_level: 4,
            ..Default::default()
        };
        let player = world.player(11).unwrap();
        let run = |world: &mut World, alias: &str, action: &str, args: &[(&str, &str)]| {
            let command = CommandInvocation::new(
                vec![alias.into(), action.into()],
                args.iter()
                    .map(|&(key, value)| {
                        CommandArgument::new(key.into(), CommandArgumentValue::String(value.into()))
                    })
                    .collect(),
                DimensionKey::OVERWORLD,
                [0.; 3],
            );
            let source = CommandSource::Player {
                player,
                permission: PermissionLevel::Owners,
            };
            world.messages.clear();
            world.commands.feedback.clear();
            world.queries.borrow_mut().clear();
            assert_eq!(
                plugin.run_mod_command(
                    world,
                    &mut RunModCommandEvent {
                        source: &source,
                        command: &command,
                        cancelled: false,
                    }
                ),
                Flow::Cancel
            );
        };
        let denied = plugin
            .guide
            .prefixed_message(crate::guide::Language::CHINESE.command_message("no-permission"));
        for alias in ["sf", "slimefun"] {
            let cases: &[(&str, &[(&str, &str)], &str)] = &[
                ("guide", &[], "slimefun.command.guide"),
                ("open_guide", &[], "slimefun.command.open_guide"),
                ("search", &[("query", "stone")], "slimefun.command.search"),
                ("give", &[], "slimefun.cheat.items"),
                ("cheat", &[], "slimefun.cheat.items"),
                (
                    "research",
                    &[("key", "Steve"), ("operation", "all")],
                    "slimefun.cheat.researches",
                ),
                (
                    "research",
                    &[("key", "clear"), ("operation", "Steve")],
                    "slimefun.cheat.researches",
                ),
                ("stats", &[("target", "Steve")], "slimefun.stats.others"),
                (
                    "backpack",
                    &[("owner", "Steve"), ("id", "1")],
                    "slimefun.command.backpack",
                ),
                ("charge", &[], "slimefun.command.charge"),
                ("versions", &[], "slimefun.command.versions"),
                ("timings", &[], "slimefun.command.timings"),
                ("teleporter", &[], "slimefun.command.teleporter"),
                ("debug", &[], "slimefun.command.debug"),
                ("debug_fish", &[], "slimefun.debugging"),
            ];
            for &(action, args, node) in cases {
                run(&mut world, alias, action, args);
                assert_eq!(
                    world.queries.borrow().as_slice(),
                    [node],
                    "{alias} {action}"
                );
                if matches!(
                    action,
                    "guide" | "search" | "open_guide" | "research" | "stats"
                ) {
                    assert_eq!(world.commands.feedback, [denied.clone()]);
                }
            }
            run(&mut world, alias, "stats", &[]);
            assert!(world.queries.borrow().is_empty());
            assert!(world.commands.feedback.len() > 1);
        }
        run(&mut world, "sf", "dashboard_guide", &[]);
        assert_eq!(world.commands.feedback, [denied.clone()]);

        world.permission_level = 0;
        world.service = registered(&plugin.guide.item_permissions, None);
        run(&mut world, "sf", "open_guide", &[]);
        assert_eq!(world.commands.feedback, [denied]);
        world.service = registered(&plugin.guide.item_permissions, Some("fixture.give"));
        run(&mut world, "slimefun", "give", &[]);
        assert_eq!(
            world.commands.feedback,
            [Text::literal("用法：/sf give <玩家名> <物品 ID> [数量]")]
        );
    }

    #[test]
    fn worn_items_recheck_world_settings_and_permissions_after_research() {
        const CHILD: &str = "SLIMEFUN_TEST_WORN_ITEM_RESTRICTIONS";
        if std::env::var_os(CHILD).is_none() {
            // Item settings are shared across the server. Isolate their reload here.
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "item_permissions::tests::worn_items_recheck_world_settings_and_permissions_after_research"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&run.stdout);
            assert!(
                run.status.success() && log.contains("1 passed"),
                "{log} {}",
                String::from_utf8_lossy(&run.stderr)
            );
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let rules = ItemPermissions::default();
        rules.configure(
            &r#"
            [item-permissions.SOLAR_HELMET]
            permission = "example.solar"
        "#
            .parse()
            .unwrap(),
        );
        let mut world = World {
            service: registered(&rules, None),
            permission_level: 2,
            ..World::default()
        };
        let player = world.player(11).unwrap();
        let solar = |world: &World, dimension: &str| {
            rules.allows_worn(
                world,
                player,
                dimension,
                "SOLAR_HELMET",
                &crate::recipes::SOLAR_PANEL_AND_HELMET_RESEARCH,
            )
        };
        assert!(solar(&world, "minecraft:overworld"));
        world.permission_level = 0;
        assert!(!solar(&world, "minecraft:overworld"));
        world.permission_level = 2;
        assert!(solar(&world, "minecraft:overworld"));
        crate::availability::configure(
            &r#"
            [worlds."example:sky".items]
            SOLAR_HELMET = false
        "#
            .parse()
            .unwrap(),
        );
        assert!(!solar(&world, "example:sky"));
        assert!(solar(&world, "minecraft:overworld"));
        assert!(!rules.allows_worn(
            &world,
            player,
            "minecraft:overworld",
            "SOLAR_HELMET",
            &crate::armor_forge::FORGE_RESEARCH
        ));
        crate::availability::configure(
            &"[item-settings.SOLAR_HELMET]\nenabled = false"
                .parse()
                .unwrap(),
        );
        assert!(!solar(&world, "minecraft:overworld"));
        assert!(world.messages.is_empty());
    }

    #[test]
    fn paper_item_permissions_are_checked_before_research_and_use_the_players_language() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        guide.item_permissions.configure(
            &r#"
            [item-permissions.STAFF_ELEMENTAL_STORM]
            permission = "Example.Staff"
            lore = ["&4Craftsmen only"]
            [item-permissions.DUPLICATE]
            permission = "example.staff"
            [item-permissions.PUBLIC]
            permission = "slimefun.command.guide"
            [item-permissions.UNRESTRICTED]
            permission = "none"
        "#
            .parse()
            .unwrap(),
        );
        let mut world = World {
            service: registered(&guide.item_permissions, None),
            ..World::default()
        };
        let player = world.player(11).unwrap();
        let item = "STAFF_ELEMENTAL_STORM";
        let dimension = "minecraft:overworld";
        assert!(
            guide
                .item_permissions
                .denial(&world, player, "PUBLIC")
                .is_none()
        );
        assert!(
            guide
                .item_permissions
                .denial(&world, player, "UNRESTRICTED")
                .is_none()
        );
        assert_eq!(
            guide
                .item_permissions
                .denial(&world, player, item)
                .unwrap()
                .lore
                .as_ref(),
            &["&4Craftsmen only"],
        );
        assert!(guide.refuses_item_use(&mut world, player, dimension, item));
        let permission = guide.prefixed_message("&4你没有足够的权限这么做");
        assert_eq!(world.messages, [permission.clone()]);

        world.permission_level = 4;
        world.messages.clear();
        assert!(
            guide
                .item_permissions
                .denial(&world, player, item)
                .is_none()
        );
        assert!(guide.refuses_item_use(&mut world, player, dimension, item));
        assert_eq!(world.messages.len(), 1);
        assert_ne!(world.messages[0], permission);

        world.service = registered(&guide.item_permissions, Some("fixture.policy"));
        world.messages.clear();
        assert!(guide.refuses_item_use(&mut world, player, dimension, item));
        assert_eq!(world.messages, [permission]);
    }
}
