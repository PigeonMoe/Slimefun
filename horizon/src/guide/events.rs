// SPDX-License-Identifier: GPL-3.0-only

use super::{CHEAT, SURVIVAL};
use mod_api::{ItemStack, PlayerRef, ServerHost};
use serde_json::json;

pub(super) fn open_layout(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    guide: &ItemStack,
) -> Option<&'static str> {
    let context = json!({
        "player": crate::pm_profile::uuid_string(player.uuid()),
        "guide": crate::item_action::described_stack_value(host, guide),
    });
    let reply = host.edit_mod_action(
        "slimefun:guide_open",
        &context.to_string(),
        &json!(SURVIVAL).to_string(),
    )?;
    match serde_json::from_str::<String>(&reply).ok()?.as_str() {
        SURVIVAL => Some(SURVIVAL),
        CHEAT => Some(CHEAT),
        _ => None,
    }
}

pub(super) fn language_change(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    previous: &str,
    new: &str,
) {
    let payload = json!({
        "player": crate::pm_profile::uuid_string(player.uuid()),
        "previous_language": previous,
        "new_language": new,
    });
    let _ = host.publish_mod_event("slimefun:player_language_change", &payload.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guide::{
        book,
        locale::{self, Language, Settings},
    };
    use mod_api::{
        BackendMutRef, BackendRef, Host, Identifier, ItemKey, Tag,
        prelude::{ItemsHost, ModStateServerHost, PlayersHost},
        testing::FakeHost,
    };
    use serde_json::Value;

    struct Observer {
        game: FakeHost,
        layout: Option<String>,
        events: Vec<(String, Value)>,
    }

    impl Host for Observer {
        fn backend(&self) -> Option<BackendRef<'_>> {
            self.game.backend()
        }
    }

    impl ServerHost for Observer {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            self.game.backend_mut()
        }
    }

    mod_api::impl_host_areas!(Observer, except(items));
    mod_api::impl_server_host_areas!(Observer, except(mod_state));

    impl ItemsHost for Observer {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.game.item_key(id)
        }

        fn item_default_component(&self, item: ItemKey, id: &str) -> Option<Tag> {
            self.game.item_default_component(item, id)
        }
    }

    impl ModStateServerHost for Observer {
        fn edit_mod_action(
            &mut self,
            topic: &str,
            context: &str,
            proposal: &str,
        ) -> Option<String> {
            assert_eq!(topic, "slimefun:guide_open");
            assert_eq!(proposal, json!(SURVIVAL).to_string());
            self.events
                .push((topic.to_owned(), serde_json::from_str(context).unwrap()));
            self.layout.clone()
        }

        fn publish_mod_event(&mut self, topic: &str, payload: &str) -> bool {
            self.events
                .push((topic.to_owned(), serde_json::from_str(payload).unwrap()));
            false // A full observation queue cannot veto a player's selection.
        }
    }

    fn fixture() -> (Observer, PlayerRef) {
        mod_api::__private::initialize().unwrap();
        let mut game = FakeHost::new();
        game.registries
            .resolve_items([Identifier::parse("minecraft:enchanted_book").unwrap()])
            .unwrap();
        game.players.join(42, 100, game.level.level());
        let player = game.player(42).unwrap();
        (
            Observer {
                game,
                layout: None,
                events: Vec::new(),
            },
            player,
        )
    }

    #[test]
    fn book_event_supplies_the_real_guide_and_accepts_only_paper_layouts() {
        let (mut host, player) = fixture();
        let guide = book(&host.game).unwrap();
        for (reply, expected) in [
            (None, None),
            (Some("not json".to_owned()), None),
            (Some(json!("ADMIN").to_string()), None),
            (Some(json!(CHEAT).to_string()), Some(CHEAT)),
            (Some(json!(SURVIVAL).to_string()), Some(SURVIVAL)),
        ] {
            host.layout = reply;
            assert_eq!(open_layout(&mut host, player, &guide), expected);
        }
        assert_eq!(host.events.len(), 5);
        assert_eq!(
            host.events[0].1,
            json!({
                "player": crate::pm_profile::uuid_string(42),
                "guide": crate::item_action::stack_value(&host.game, &guide).unwrap(),
            })
        );
    }

    #[test]
    fn a_guide_with_large_custom_data_can_still_be_opened_or_vetoed() {
        let (mut host, player) = fixture();
        let guide =
            crate::item_action::with_large_components(&host.game, book(&host.game).unwrap());
        host.layout = Some(json!(SURVIVAL).to_string());
        assert_eq!(open_layout(&mut host, player, &guide), Some(SURVIVAL));
        let proposal = &host.events[0].1;
        assert!(proposal.to_string().len() < 64 * 1024);
        assert_eq!(proposal["guide"]["components_omitted"], true);
        host.layout = None;
        assert!(open_layout(&mut host, player, &guide).is_none());
    }

    #[test]
    fn language_select_and_reset_report_the_previous_choice_without_a_veto() {
        let (mut host, player) = fixture();
        let options = toml::Value::Table("auto-detect-language = false".parse().unwrap());
        let settings = Settings::from_config(Some(&options));
        // Start from an explicit stored preference, then revert to the server default.
        let data = mod_api::Compound::from([(
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:language", Tag::String("en".into()))]),
        )]);
        player.set_persistent_data(&mut host.game, data).unwrap();
        assert_eq!(
            locale::select(&mut host, player, settings, Some(Language::CHINESE)).as_deref(),
            Some("&a成功修改语言为: &b简体中文 (中国)"),
        );
        assert_eq!(
            locale::select(&mut host, player, settings, None).as_deref(),
            Some("&aYour language was successfully set to: &b服务器默认语言"),
        );
        let disabled = Settings::from_config(Some(
            &toml::from_str("enable-translations = false").unwrap(),
        ));
        assert!(locale::select(&mut host, player, disabled, Some(Language::CHINESE)).is_none());
        assert_eq!(host.events.len(), 2);
        for ((topic, payload), (from, to)) in
            host.events.iter().zip([("en", "zh-CN"), ("zh-CN", "en")])
        {
            assert_eq!(topic, "slimefun:player_language_change");
            assert_eq!(
                *payload,
                json!({
                    "player": crate::pm_profile::uuid_string(42),
                    "previous_language": from,
                    "new_language": to,
                })
            );
        }
        assert_eq!(settings.player(&host, player), Language::ENGLISH);
    }
}
