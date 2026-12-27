// SPDX-License-Identifier: GPL-3.0-only

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
};

use crate::command_permissions;
use mod_api::{
    NodeDefault, PermissionDeclaration as PermissionNodeRegistration, PermissionLevel,
    PermissionValueType,
};
use mod_api::{PermissionNode, PlayerRef, ServerHost};

#[derive(Default)]
pub(crate) struct ItemPermissions {
    rules: RwLock<BTreeMap<String, Rule>>,
    reactions: RwLock<Option<Arc<ReactionChecks>>>,
}

// These three equipment hooks run inside movement/damage processing with
// LoopContext only. They carry the actual worn stack and research, but cannot
// query a permission provider or the player's current dimension.
const REACTION_ITEMS: [&str; 7] = [
    "FARMER_SHOES",
    "ENDER_BOOTS",
    "SLIME_BOOTS",
    "SLIME_STEEL_BOOTS",
    "BEE_BOOTS",
    "BOOTS_OF_THE_STOMPER",
    "ELYTRA_CAP",
];

#[derive(Default)]
struct ReactionChecks {
    // One query per distinct configured node, even if several items share it.
    nodes: BTreeMap<Arc<str>, Vec<&'static str>>,
    players: RwLock<BTreeMap<u128, ReactionSnapshot>>,
}

struct ReactionSnapshot {
    dimension: Cow<'static, str>,
    denied: BTreeSet<&'static str>,
}

#[derive(Clone)]
struct Rule {
    node: Arc<str>,
    lore: Arc<[String]>,
}

#[derive(Clone)]
pub(crate) struct BlockedItem {
    pub(crate) lore: Arc<[String]>,
}

impl ReactionChecks {
    fn refresh(&self, host: &dyn ServerHost, player: PlayerRef, dimension: Cow<'static, str>) {
        let mut snapshot = ReactionSnapshot {
            dimension,
            denied: BTreeSet::new(),
        };
        for (node, items) in &self.nodes {
            if !valid_name(node) || !command_permissions::allowed(host, player, node) {
                snapshot.denied.extend(items.iter().copied());
            }
        }
        self.players
            .write()
            .unwrap()
            .insert(player.uuid(), snapshot);
    }
}

impl ItemPermissions {
    pub(crate) fn configure(&self, config: &toml::Table) {
        let rules: BTreeMap<_, _> = config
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
        let mut checks = ReactionChecks::default();
        for id in REACTION_ITEMS {
            if let Some(rule) = rules.get(id) {
                checks.nodes.entry(rule.node.clone()).or_default().push(id);
            }
        }
        let worlds = config.get("worlds").and_then(toml::Value::as_table);
        let needed = !checks.nodes.is_empty() || worlds.is_some_and(|worlds| !worlds.is_empty());
        *self.rules.write().unwrap() = rules;
        *self.reactions.write().unwrap() = needed.then(|| Arc::new(checks));
    }

    pub(crate) fn refresh_reactions(&self, host: &dyn ServerHost, player: PlayerRef) {
        // Never hold a lock across a potentially reentrant policy callback.
        let Some(checks) = self.reactions.read().unwrap().clone() else {
            return;
        };
        checks.refresh(host, player, Cow::Borrowed(host.dimension()));
    }

    // Pearl damage can run before PlayerChangedDimension and the next tick.
    // Use the committed destination, even if the host is still in the old level.
    pub(crate) fn pearl_landed(&self, host: &dyn ServerHost, owner: u128, dimension: &str) {
        let Some(checks) = self.reactions.read().unwrap().clone() else {
            return;
        };
        if let Some(player) = host.player(owner) {
            checks.refresh(host, player, Cow::Owned(dimension.to_owned()));
        } else {
            checks.players.write().unwrap().remove(&owner);
        }
    }

    pub(crate) fn forget_reactions(&self, player: u128) {
        if let Some(checks) = self.reactions.read().unwrap().as_ref() {
            checks.players.write().unwrap().remove(&player);
        }
    }

    pub(crate) fn clear_reactions(&self) {
        if let Some(checks) = self.reactions.read().unwrap().as_ref() {
            checks.players.write().unwrap().clear();
        }
    }

    pub(crate) fn allows_reaction(&self, player: u128, id: &str) -> bool {
        if crate::player_sync::physical_blocked(player) {
            return false;
        }
        let checks = self.reactions.read().unwrap();
        let Some(checks) = checks.as_ref() else {
            // No per-player policy: do not allocate or perform any tick-time queries.
            return crate::availability::globally_enabled(id);
        };
        let players = checks.players.read().unwrap();
        players.get(&player).is_some_and(|snapshot| {
            !snapshot.denied.contains(id)
                && crate::availability::use_denial(&snapshot.dimension, id).is_none()
        })
    }

    pub(crate) fn register(&self, out: &mut Vec<PermissionNodeRegistration>) {
        let rules = self.rules.read().unwrap();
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
            out.push(PermissionNodeRegistration {
                node: PermissionNode::new(node, PermissionValueType::Boolean),
                default: NodeDefault::Level(if public {
                    PermissionLevel::All
                } else {
                    PermissionLevel::Moderators
                }),
            });
        }
    }

    // Check the same gates as Paper's canUse on each update, without
    // sending the wearer another message every tick.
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

    // Re-check at the point of effect. An activation can outlive a world change,
    // a settings reload, a research reset or the player's transfer session.
    pub(crate) fn allows_passive(
        &self,
        host: &dyn ServerHost,
        player: PlayerRef,
        id: &str,
        unlock: &crate::recipes::Research,
    ) -> bool {
        // Scheduled work (in particular a Cooler drink) can run with a
        // different level in place. Only the player's own dimension counts.
        let Some(dimension) = player.dimension(host) else {
            return false;
        };
        !crate::player_sync::blocked(host, player.uuid())
            && self.allows_worn(host, player, &dimension.to_string(), id, unlock)
    }

    pub(crate) fn configured(&self) -> bool {
        !self.rules.read().unwrap().is_empty()
    }

    pub(crate) fn denial(
        &self,
        host: &dyn ServerHost,
        player: PlayerRef,
        id: &str,
    ) -> Option<BlockedItem> {
        let rule = self.rules.read().unwrap().get(id).cloned()?;
        let allowed =
            valid_name(&rule.node) && command_permissions::allowed(host, player, &rule.node);
        if allowed {
            None
        } else {
            Some(BlockedItem { lore: rule.lore })
        }
    }
}

fn valid_name(node: &str) -> bool {
    mod_api::check_node_name(node).is_ok()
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

    #[derive(Default)]
    pub(crate) struct World {
        service: PermissionService,
        permission_level: u8,
        dimension: Option<&'static str>,
        equipment: mod_api::testing::FakeHost,
        extra_research: Vec<&'static str>,
        tasks: Vec<u32>,
        messages: Vec<Text>,
        deny_interact: bool,
        interactions: Vec<serde_json::Value>,
        commands: mod_api::testing::FakeCommands,
        queries: std::cell::RefCell<Vec<String>>,
    }
    impl World {
        pub(crate) fn carrying(
            rules: &ItemPermissions,
            slots: &[(i32, crate::items::Kind)],
            extra_research: Vec<&'static str>,
        ) -> Self {
            let mut world = Self {
                service: registered(rules, None),
                extra_research,
                ..Self::default()
            };
            let materials: BTreeSet<_> = slots.iter().map(|(_, kind)| kind.material()).collect();
            world
                .equipment
                .registries
                .resolve_items(
                    materials
                        .into_iter()
                        .map(|id| mod_api::Identifier::parse(id).unwrap()),
                )
                .unwrap();
            world.equipment.join(11, 1);
            for &(slot, kind) in slots {
                let stack = kind.stack(&world.equipment, 1).unwrap();
                world
                    .equipment
                    .players
                    .get_mut(11)
                    .unwrap()
                    .slots
                    .insert(slot, stack);
            }
            world
        }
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
    impl mod_api::prelude::ConfigHost for World {
        fn dimension(&self) -> &'static str {
            self.dimension.unwrap_or("minecraft:overworld")
        }
    }
    impl mod_api::prelude::ItemsHost for World {
        fn item_key(&self, id: &mod_api::Identifier) -> Option<mod_api::ItemKey> {
            self.equipment.item_key(id)
        }
    }
    mod_api::impl_host_areas!(World, except(players, config, items));

    impl Backend for World {}
    impl PlayersBackend for World {
        fn player_dimension(&self, _: PlayerRef) -> Option<mod_api::Identifier> {
            mod_api::Identifier::parse(self.dimension.unwrap_or("minecraft:overworld")).ok()
        }

        fn player_name(&self, _: PlayerRef) -> Option<String> {
            Some("TestPlayer".into())
        }

        fn player_permission_level(&self, _: PlayerRef) -> Option<u8> {
            Some(self.permission_level)
        }

        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            let mut data = Compound::from([
                ("slimefun:language".into(), Tag::String("zh-CN".into())),
                ("slimefun:solar_panel_and_helmet".into(), Tag::Byte(1)),
            ]);
            for id in &self.extra_research {
                data.insert(format!("slimefun:{id}").as_str().into(), Tag::Byte(1));
            }
            Some(Compound::from([(
                "PlayerPersisted".into(),
                Tag::Compound(data),
            )]))
        }

        fn player_inventory_slots(&self, _: PlayerRef) -> Option<Vec<(u32, mod_api::ItemStack)>> {
            Some(
                self.equipment
                    .players
                    .get(11)?
                    .slots
                    .iter()
                    .map(|(slot, stack)| {
                        (if *slot == -106 { 40 } else { *slot as u32 }, stack.clone())
                    })
                    .collect(),
            )
        }

        fn player_is_secondary_use_active(&self, _: PlayerRef) -> Option<bool> {
            Some(true)
        }
    }
    impl PlayersClientBackend for World {}
    impl mod_api::prelude::LivingClientBackend for World {}
    impl mod_api::prelude::LivingBackend for World {
        fn living_health(&self, _: mod_api::LivingRef) -> Option<f32> {
            Some(20.0)
        }
    }
    mod_api::impl_backend_areas!(World, except(players, living));

    impl ServerHost for World {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl PlayersServerHost for World {
        fn permission_query_read(
            &self,
            node: &PermissionNode,
            uuid: u128,
            _: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            self.queries.borrow_mut().push(node.name.clone());
            self.service.answer(self, node, uuid)
        }
    }
    impl mod_api::prelude::ServicesServerHost for World {
        fn commands(&mut self) -> &mut dyn mod_api::Commands {
            &mut self.commands
        }
    }
    impl mod_api::prelude::ModStateServerHost for World {
        fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
            assert_eq!(topic, "slimefun:interact_block");
            self.interactions
                .push(serde_json::from_str(payload).unwrap());
            self.deny_interact
        }

        fn schedule_task(
            &mut self,
            delay: u32,
            _: u64,
        ) -> Result<mod_api::TaskId, mod_api::ScheduleError> {
            self.tasks.push(delay);
            Ok(mod_api::TaskId(self.tasks.len() as _))
        }

        fn cancel_task(&mut self, _: mod_api::TaskId) -> bool {
            true
        }
    }
    mod_api::impl_server_host_areas!(World, except(players, services, mod_state));

    impl BackendMut for World {}
    impl PlayersBackendMut for World {
        fn player_tell(&mut self, _: PlayerRef, message: Text) -> Result<bool, TextFormError> {
            self.messages.push(message);
            Ok(true)
        }
    }
    impl mod_api::prelude::ItemsBackendMut for World {
        fn game_stack(&mut self, place: &mod_api::ItemPlace) -> Option<mod_api::ItemStack> {
            self.equipment.game_stack(place)
        }
    }
    mod_api::impl_backend_mut_areas!(World, except(players, items));

    #[derive(Default)]
    pub(crate) struct PermissionService {
        rules: BTreeMap<PermissionNode, NodeDefault>,
        policy: Option<String>,
    }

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
                Some("fixture.cargo") => node.name == "slimefun.cargo.bypass",
                Some("fixture.robots") => node.name == "slimefun.android.bypass",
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
        assert_eq!(declarations.len(), 18);
        assert!(
            declarations
                .iter()
                .any(|entry| entry.node.name == "slimefun.android.upload-script")
        );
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
    fn device_protection_uses_the_exact_live_permission_and_paper_denial_messages() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        let rules = &guide.item_permissions;
        let mut world = World {
            service: registered(rules, None),
            dimension: Some("minecraft:the_nether"),
            deny_interact: true,
            ..Default::default()
        };
        let player = world.player(11).unwrap();
        let pos = [-13, 64, 3];
        for (id, node) in [
            ("CARGO_NODE_INPUT", "slimefun.cargo.bypass"),
            ("CARGO_NODE_OUTPUT", "slimefun.cargo.bypass"),
            ("CARGO_NODE_OUTPUT_ADVANCED", "slimefun.cargo.bypass"),
            ("GPS_CONTROL_PANEL", "slimefun.gps.bypass"),
            ("GPS_GEO_SCANNER", "slimefun.gps.bypass"),
            ("OIL_PUMP", "slimefun.inventory.bypass"),
            ("TRASH_CAN_BLOCK", "slimefun.inventory.bypass"),
            ("REACTOR_ACCESS_PORT", "slimefun.inventory.bypass"),
            ("COMPOSTER", "slimefun.inventory.bypass"),
            ("CRUCIBLE", "slimefun.inventory.bypass"),
        ] {
            world.permission_level = 0;
            assert!(guide.refuses_device_interaction(&mut world, player, pos, id));
            assert_eq!(world.queries.take(), [node]);
            assert_eq!(
                world.interactions.pop().unwrap(),
                serde_json::json!({
                    "player": "00000000-0000-0000-0000-00000000000b",
                    "dimension": "minecraft:the_nether",
                    "position": pos,
                    "slimefun_block": id,
                })
            );
            assert_eq!(
                world.messages.is_empty(),
                matches!(id, "COMPOSTER" | "CRUCIBLE")
            );
            world.messages.clear();
            world.permission_level = 4;
            assert!(!guide.refuses_device_interaction(&mut world, player, pos, id));
            assert_eq!(world.queries.take(), [node]);
            assert!(world.interactions.is_empty() && world.messages.is_empty());
        }
    }

    #[test]
    fn a_cargo_grant_never_grants_gps_or_skips_the_outer_item_permission() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let guide = Guide::default();
        let rules = &guide.item_permissions;
        rules.configure(
            &r#"
            [item-permissions.CARGO_NODE_INPUT]
            permission = "example.item"
        "#
            .parse()
            .unwrap(),
        );
        let mut world = World {
            service: registered(rules, Some("fixture.cargo")),
            deny_interact: true,
            ..Default::default()
        };
        let player = world.player(11).unwrap();
        let cargo = "CARGO_NODE_INPUT";
        let pos = [2, 40, 3];
        assert!(guide.refuses_item_permission(&mut world, player, cargo));
        assert!(!guide.refuses_device_interaction(&mut world, player, pos, cargo));
        assert!(world.interactions.is_empty());
        assert!(guide.refuses_device_interaction(&mut world, player, pos, "GPS_GEO_SCANNER"));
        assert!(guide.refuses_device_interaction(&mut world, player, pos, "TRASH_CAN_BLOCK"));
        for provider in [Some("fixture.give"), Some("fixture.policy")] {
            world.service = registered(rules, provider);
            assert!(guide.refuses_device_interaction(&mut world, player, pos, cargo));
        }
        assert_eq!(world.interactions.len(), 4);
        world.deny_interact = false;
        world.service = registered(rules, None);
        assert!(!guide.refuses_device_interaction(&mut world, player, pos, cargo));
        assert_eq!(world.interactions.len(), 5);
        // The same UUID with a different live entity is never an authorised player.
        let stale = player_ref(EntityRef::new(WorldEpoch::new(1), 7), 11);
        world.permission_level = 4;
        assert!(guide.refuses_device_interaction(&mut world, stale, pos, cargo));
        assert_eq!(world.interactions.len(), 5);
    }

    #[test]
    fn android_owners_keep_access_and_only_the_live_bypass_grant_allows_other_players() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let rules = ItemPermissions::default();
        let mut world = World {
            service: registered(&rules, None),
            ..Default::default()
        };
        let player = world.player(11).unwrap();
        let access = crate::android_ui::can_manage;
        assert!(access(&world, player, 11));
        assert!(world.queries.borrow().is_empty());
        assert!(!access(&world, player, 12));
        world.service = registered(&rules, Some("fixture.robots"));
        assert!(access(&world, player, 12));
        world.permission_level = 4;
        for provider in ["fixture.give", "fixture.policy"] {
            world.service = registered(&rules, Some(provider));
            assert!(!access(&world, player, 12));
            assert!(access(&world, player, 11));
        }
        world.service = registered(&rules, None);
        assert!(access(&world, player, 12));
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
                ("settings", &[], "slimefun.command.versions"),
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
                    "guide"
                        | "search"
                        | "open_guide"
                        | "research"
                        | "stats"
                        | "give"
                        | "backpack"
                        | "teleporter"
                        | "versions"
                        | "settings"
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
            [plugin.guide.prefixed_message(
                &crate::guide::Language::CHINESE
                    .command_message("usage")
                    .replace("%usage%", "/sf give <Player> <Slimefun Item> [Amount]")
            )]
        );
    }

    #[test]
    fn a_revoked_jetpack_never_pays_or_reschedules_and_a_fresh_crouch_can_retry() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let guide = &plugin.guide;
        let rules = &guide.item_permissions;
        rules.configure(
            &r#"
            [item-permissions.DURALUMIN_JETPACK]
            permission = "example.flight"
        "#
            .parse()
            .unwrap(),
        );
        let mut world = World::carrying(
            rules,
            &[(102, crate::jetpack::DURALUMIN_JETPACK)],
            vec!["jetpacks"],
        );
        let pack = world.equipment.players.get(11).unwrap().slots[&102].clone();
        let player = world.player(11).unwrap();
        let task = &plugin.jetpacks;
        task.toggle(&mut world, player, true, guide);
        assert!(world.tasks.is_empty());
        assert_eq!(world.messages.len(), 1);
        task.tick(&mut world, player, &plugin.rolls, guide);
        assert_eq!(world.messages.len(), 1);
        task.toggle(&mut world, player, false, guide);
        world.permission_level = 2;
        task.toggle(&mut world, player, true, guide);
        assert_eq!(world.tasks, [0]);
        world.permission_level = 0;
        task.due(&mod_api::ScheduledTaskEvent {
            owner: "slimefun",
            id: mod_api::TaskId(1),
            token: 0,
        });
        task.tick(&mut world, player, &plugin.rolls, guide);
        assert_eq!(world.tasks, [0]);
        assert_eq!(world.messages.len(), 1);
        assert_eq!(world.queries.borrow().len(), 3);
        assert_eq!(world.equipment.players.get(11).unwrap().slots[&102], pack);
        world.permission_level = 2;
        task.tick(&mut world, player, &plugin.rolls, guide);
        assert_eq!(world.tasks, [0]);
        task.toggle(&mut world, player, false, guide);
        task.toggle(&mut world, player, true, guide);
        assert_eq!(world.tasks, [0, 0]);
    }

    fn teleport(plugin: &crate::Slimefun, world: &mut World, cause: &str, dimension: &str) {
        mod_api::Hooks::player_teleport_cause(
            plugin,
            world,
            &mut mod_api::PlayerTeleportCauseEvent {
                player: 11,
                name: "Pearl",
                from: [1.0; 3],
                to: [5.0; 3],
                dimension,
                cause,
            },
        );
    }

    #[test]
    fn pearl_damage_uses_the_landing_world_before_the_dimension_change_notification() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let rules = &plugin.guide.item_permissions;
        let config = r#"
            [worlds."example:sky".items]
            ENDER_BOOTS = false
        "#
        .parse()
        .unwrap();
        crate::availability::configure(&config);
        rules.configure(&config);
        let mut world = World::default();
        let player = world.player(11).unwrap();
        let mut items = mod_api::testing::FakeHost::new();
        items
            .registries
            .resolve_items([mod_api::Identifier::parse("minecraft:leather_boots").unwrap()])
            .unwrap();
        let boots = crate::armor_forge::ENDER_BOOTS.stack(&items, 1).unwrap();
        let saved = Compound::from([("slimefun:ender_armor".into(), Tag::Byte(1))]);
        let check = |expected, persisted: Option<&Compound>| {
            let mut sound = None;
            assert_eq!(
                crate::armor_forge::footwear(
                    &mut mod_api::PlayerFootwearReactionEvent {
                        actor: (11, mod_api::GameMode::Survival),
                        action: "ender_pearl_damage",
                        boots: &boots,
                        persisted,
                        sound: &mut sound,
                        cancelled: false,
                    },
                    rules
                ),
                expected
            );
            assert!(sound.is_none());
        };
        rules.refresh_reactions(&world, player);
        check(mod_api::Flow::Cancel, Some(&saved));
        teleport(&plugin, &mut world, "ender_pearl", "example:sky");
        check(mod_api::Flow::Continue, Some(&saved));
        assert!(rules.allows_reaction(11, "BEE_BOOTS"));
        world.dimension = Some("example:sky");
        rules.refresh_reactions(&world, player);
        teleport(&plugin, &mut world, "ender_pearl", "minecraft:overworld");
        check(mod_api::Flow::Continue, None);
        check(mod_api::Flow::Cancel, Some(&saved));
        assert!(world.queries.borrow().is_empty());
    }

    #[test]
    fn a_pearl_rechecks_same_tick_permission_changes_only_on_its_own_teleport() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = crate::Slimefun::default();
        let rules = &plugin.guide.item_permissions;
        let mut world = World::default();
        let dimension = "minecraft:overworld";
        teleport(&plugin, &mut world, "ender_pearl", dimension);
        assert!(world.queries.borrow().is_empty());
        rules.configure(
            &r#"
            [item-permissions.ENDER_BOOTS]
            permission = "example.gear"
            [item-permissions.SLIME_BOOTS]
            permission = "example.gear"
        "#
            .parse()
            .unwrap(),
        );
        world.service = registered(rules, None);
        rules.refresh_reactions(&world, world.player(11).unwrap());
        assert!(!rules.allows_reaction(11, "ENDER_BOOTS"));
        world.permission_level = 2;
        teleport(&plugin, &mut world, "command", dimension);
        assert_eq!(world.queries.borrow().len(), 1);
        teleport(&plugin, &mut world, "ender_pearl", dimension);
        assert!(rules.allows_reaction(11, "ENDER_BOOTS"));
        assert!(rules.allows_reaction(11, "SLIME_BOOTS"));
        world.permission_level = 0;
        teleport(&plugin, &mut world, "ender_pearl", dimension);
        assert!(!rules.allows_reaction(11, "ENDER_BOOTS"));
        assert_eq!(world.queries.borrow().len(), 3);
    }

    #[test]
    fn cached_or_default_reactions_require_an_admitted_transfer_session() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let world = World::default();
        let player = world.player(11).unwrap();
        let rules = ItemPermissions::default();
        crate::player_sync::configure(Some(&toml::from_str("enabled = true").unwrap()));
        for config in ["", "[worlds.test]"] {
            rules.configure(&config.parse().unwrap());
            rules.refresh_reactions(&world, player);
            for item in REACTION_ITEMS {
                assert!(!rules.allows_reaction(11, item));
            }
            crate::player_sync::ready(player, 47);
            for item in REACTION_ITEMS {
                assert!(rules.allows_reaction(11, item));
            }
            crate::player_sync::forget(11);
            assert!(!rules.allows_reaction(11, "ENDER_BOOTS"));
        }
    }

    #[test]
    fn loop_reactions_use_the_wearers_live_policy_and_forget_old_sessions() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let rules = ItemPermissions::default();
        let mut world = World::default();
        let player = world.player(11).unwrap();
        rules.refresh_reactions(&world, player);
        assert!(rules.allows_reaction(11, "SLIME_BOOTS"));
        assert!(world.queries.borrow().is_empty());
        let config = r#"
            [item-permissions.SLIME_BOOTS]
            permission = "example.gear"
            [item-permissions.BOOTS_OF_THE_STOMPER]
            permission = "EXAMPLE.GEAR"
            [item-permissions.ELYTRA_CAP]
            permission = "example.gear"
            [item-permissions.SOLAR_HELMET]
            permission = "example.other"
        "#
        .parse()
        .unwrap();
        rules.configure(&config);
        world.service = registered(&rules, None);
        assert!(!rules.allows_reaction(11, "SLIME_BOOTS"));
        rules.refresh_reactions(&world, player);
        assert_eq!(*world.queries.borrow(), ["example.gear"]);
        assert!(rules.allows_reaction(11, "BEE_BOOTS"));
        assert!(!rules.allows_reaction(11, "ELYTRA_CAP"));
        let mut items = mod_api::testing::FakeHost::new();
        items
            .registries
            .resolve_items(
                ["minecraft:leather_boots", "minecraft:leather_helmet"]
                    .map(|id| mod_api::Identifier::parse(id).unwrap()),
            )
            .unwrap();
        let boots = crate::armor_forge::SLIME_BOOTS.stack(&items, 1).unwrap();
        let stomp = crate::armor_forge::BOOTS_OF_THE_STOMPER
            .stack(&items, 1)
            .unwrap();
        let cap = crate::armor_forge::ELYTRA_CAP.stack(&items, 1).unwrap();
        let saved = Compound::from([
            ("slimefun:slime_armor".into(), Tag::Byte(1)),
            ("slimefun:boots_of_the_stomper".into(), Tag::Byte(1)),
            ("slimefun:elytra_cap".into(), Tag::Byte(1)),
        ]);
        let check = |expected: mod_api::Flow, persisted: Option<&Compound>| {
            let actor = (11, mod_api::GameMode::Survival);
            let mut sound = None;
            assert_eq!(
                crate::armor_forge::footwear(
                    &mut mod_api::PlayerFootwearReactionEvent {
                        actor,
                        action: "fall_damage",
                        boots: &boots,
                        persisted,
                        sound: &mut sound,
                        cancelled: false,
                    },
                    &rules
                ),
                expected
            );
            assert_eq!(sound.is_some(), expected == mod_api::Flow::Cancel);
            let mut effect = (0, None);
            assert_eq!(
                crate::stomper::select(
                    &mut mod_api::PlayerFallReactionEvent {
                        actor,
                        boots: &stomp,
                        persisted,
                        damage: 5.0,
                        effect: &mut effect,
                        cancelled: false,
                    },
                    &rules
                ),
                expected
            );
            assert_eq!(effect.0 != 0, expected == mod_api::Flow::Cancel);
            let mut reaction = (None, false);
            assert_eq!(
                crate::armor_forge::gliding_impact(
                    &mut mod_api::PlayerGlidingImpactEvent {
                        actor,
                        action: "fly_into_wall",
                        helmet: &cap,
                        persisted,
                        reaction: &mut reaction,
                        cancelled: false,
                    },
                    &rules
                ),
                expected
            );
            assert_eq!(reaction.1, expected == mod_api::Flow::Cancel);
        };
        check(mod_api::Flow::Continue, Some(&saved));
        world.permission_level = 2;
        rules.refresh_reactions(&world, player);
        check(mod_api::Flow::Continue, None);
        check(mod_api::Flow::Cancel, Some(&saved));
        assert!(!rules.allows_reaction(12, "ELYTRA_CAP"));
        world.permission_level = 0;
        rules.refresh_reactions(&world, player);
        check(mod_api::Flow::Continue, Some(&saved));
        assert_eq!(world.queries.borrow().len(), 3);
        world.permission_level = 2;
        rules.refresh_reactions(&world, player);
        rules.forget_reactions(11);
        check(mod_api::Flow::Continue, Some(&saved));
        rules.refresh_reactions(&world, player);
        rules.configure(&config);
        check(mod_api::Flow::Continue, Some(&saved));
        rules.refresh_reactions(&world, player);
        rules.clear_reactions();
        check(mod_api::Flow::Continue, Some(&saved));
        assert!(world.messages.is_empty());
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

        let config = r#"
            [worlds."example:sky".items]
            FARMER_SHOES = false
            ENDER_BOOTS = false
            COOLER = false
            [item-settings.BEE_BOOTS]
            enabled = false
        "#
        .parse()
        .unwrap();
        let reactions = ItemPermissions::default();
        reactions.configure(&config);
        crate::availability::configure(&config);
        world
            .extra_research
            .push(crate::thermal_machines::COOLING.id);
        for (dimension, allowed) in [
            ("minecraft:overworld", true),
            ("example:sky", false),
            ("minecraft:the_end", true),
        ] {
            world.dimension = Some(dimension);
            reactions.refresh_reactions(&world, player);
            assert_eq!(reactions.allows_reaction(11, "FARMER_SHOES"), allowed);
            assert_eq!(
                reactions.allows_passive(
                    &world,
                    player,
                    "COOLER",
                    &crate::thermal_machines::COOLING,
                ),
                allowed
            );
            assert_eq!(reactions.allows_reaction(11, "ENDER_BOOTS"), allowed);
            assert!(!reactions.allows_reaction(11, "BEE_BOOTS"));
        }
        let global = ItemPermissions::default();
        assert!(!global.allows_reaction(11, "BEE_BOOTS"));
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
