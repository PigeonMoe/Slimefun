// SPDX-License-Identifier: GPL-3.0-only

use super::{Slimefun, click_fixture::POS, click_world};
use crate::{gps_waypoints::Location, guide::ChatInput};
use mod_api::{
    Attachments, Compound, Flow, GameMode, Hand, Hooks, InteractionResult, ServerChatEvent, Tag,
    Text,
    TriState::{Default, False},
};

fn chinese() -> Slimefun {
    let plugin = Slimefun::default();
    plugin.guide.configure_languages(Some(
        &toml::from_str("language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '[SF] '")
            .unwrap(),
    ));
    plugin
}

fn saved(key: &str, data: Tag) -> Attachments {
    Attachments::from_nbt(Compound::from([(
        "slimefun".into(),
        Tag::compound([(key, Tag::compound([("value", data)]))]),
    )]))
}

#[test]
fn altar_counts_pedestals_before_asking_for_a_catalyst_and_respects_block_vetoes() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = chinese();
    let mut host = click_world();
    host.blocks = &[(POS, "minecraft:enchanting_table")];
    host.game.level.block_entity(POS);
    host.game.attachments = saved(
        "ancient_altar_device",
        Tag::compound([("id", Tag::String("ANCIENT_ALTAR".into()))]),
    );
    for mode in [GameMode::Adventure, GameMode::Survival, GameMode::Creative] {
        host.mode = Some(mode);
        assert_eq!(
            host.block_click(&plugin, Hand::Main, Default, Default, false, None)
                .0,
            (Flow::Cancel, InteractionResult::Consume)
        );
        assert_eq!(
            host.handler_messages.pop().unwrap().plain(),
            "[SF] 古代基座不足. 目前已摆放的基座数: (0 / 8)"
        );
    }
    host.mode = Some(GameMode::Adventure);
    for (hand, block) in [(Hand::Main, False), (Hand::Off, Default)] {
        assert_eq!(
            host.block_click(&plugin, hand, block, Default, false, None)
                .0
                .0,
            Flow::Continue
        );
    }
    host.mode = Some(GameMode::Spectator);
    assert_eq!(
        host.block_click(&plugin, Hand::Main, Default, Default, false, None)
            .0
            .0,
        Flow::Continue
    );
    assert!(host.handler_messages.is_empty());
}

#[test]
fn projector_checks_permissions_before_spawning_a_projection_or_opening_the_menu() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = chinese();
    plugin.guide.item_permissions.configure(
        &r#"
        [item-permissions.HOLOGRAM_PROJECTOR]
        permission = "test.projector"
    "#
        .parse()
        .unwrap(),
    );
    let mut host = click_world();
    host.blocks = &[(POS, "minecraft:quartz_slab")];
    host.game.attachments = saved(
        "hologram_projectors",
        Tag::compound([(
            "0,64,0",
            Tag::compound([
                (
                    "owner",
                    Tag::String("00000000000000000000000000000001".into()),
                ),
                ("generation", Tag::Long(1)),
                ("text", Tag::String("Test".into())),
                ("offset", Tag::Long(50)),
            ]),
        )]),
    );
    let expected = crate::guide::Language::CHINESE.command_message("no-permission");
    for mode in [GameMode::Adventure, GameMode::Survival, GameMode::Creative] {
        host.mode = Some(mode);
        assert_eq!(
            host.block_click(&plugin, Hand::Main, Default, Default, false, None)
                .0,
            (Flow::Cancel, InteractionResult::Consume)
        );
        assert_eq!(host.menu_attempts, 0);
        assert_eq!(
            host.handler_messages.pop().unwrap().plain(),
            plugin.guide.prefixed_message(expected).plain()
        );
        host.block_click(&plugin, Hand::Main, False, Default, false, None);
        assert!(host.handler_messages.is_empty());
    }
}

#[test]
fn chat_only_answers_the_latest_prompt_and_never_replays_a_previous_edit() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let plugin = chinese();
    let mut host = click_world();
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .persistent_data
        .insert(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:elevator", Tag::Byte(1))]),
        );
    let waypoint = || {
        ChatInput::Waypoint(Location {
            dimension: "minecraft:overworld".into(),
            position: [0.0; 3],
            rotation: [0.0; 2],
        })
    };
    plugin.guide.prompt(1, waypoint());
    plugin.guide.prompt(2, waypoint());
    // Opening the floor editor supersedes the GPS request. The floor is then removed.
    plugin.guide.prompt(
        1,
        ChatInput::Floor(crate::elevator::Anchor {
            level: host.level,
            pos: POS,
        }),
    );
    let mut replies = Vec::new();
    let mut message = Text::literal("Lobby");
    let mut event = ServerChatEvent {
        cancelled: false,
        player_id: 1,
        player: 1,
        username: "owner",
        raw_text: "Lobby",
        message: &mut message,
        replies: &mut replies,
    };
    assert_eq!(plugin.server_chat(&mut host, &mut event), Flow::Cancel);
    assert_eq!(event.replies.len(), 1);
    assert_eq!(plugin.server_chat(&mut host, &mut event), Flow::Continue);
    plugin.guide.prompt(1, waypoint());
    plugin.player_container_open(
        &mut host,
        &mut mod_api::PlayerContainerOpenEvent {
            player: 1,
            name: "owner",
            dimension: "minecraft:overworld",
            menu: "minecraft:generic_9x1",
            pos: None,
        },
    );
    // A member name typed for a different plugin must not create a GPS point.
    assert_eq!(plugin.server_chat(&mut host, &mut event), Flow::Continue);
    assert_eq!(event.replies.len(), 1);
    assert!(matches!(
        plugin.guide.take_prompt(2),
        Some(ChatInput::Waypoint(_))
    ));
    plugin.guide.prompt(1, waypoint());
    plugin.guide.logout(1);
    assert_eq!(plugin.server_chat(&mut host, &mut event), Flow::Continue);
}
