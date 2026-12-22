use mod_api::{Hooks, PlayerLoggedInEvent, ServerHost, Text};

#[derive(Default)]
struct Welcome;

#[mod_api::horizon_mod]
impl Hooks for Welcome {
    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        if let Some(joined) = host.player(event.player) {
            let line = Text::literal(format!("欢迎，{}！", event.name));
            let _ = joined.action_bar(host, line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::testing::FakeHost;

    #[test]
    fn only_the_joining_player_receives_the_message() {
        let mut host = FakeHost::default();
        let level = host.level.level();
        host.players.join(7, 1, level);
        host.players.join(8, 2, level);
        Welcome.player_logged_in(
            &mut host,
            &mut PlayerLoggedInEvent {
                player: 7,
                name: "小鸽",
            },
        );
        assert_eq!(
            host.players.get(7).unwrap().action_bar,
            [Text::literal("欢迎，小鸽！")]
        );
        assert!(host.players.get(8).unwrap().action_bar.is_empty());
    }

    #[test]
    fn a_disconnected_player_does_not_receive_a_late_message() {
        let mut host = FakeHost::default();
        let level = host.level.level();
        host.players.join(8, 2, level);
        Welcome.player_logged_in(
            &mut host,
            &mut PlayerLoggedInEvent {
                player: 9,
                name: "Gone",
            },
        );
        assert!(host.players.get(8).unwrap().action_bar.is_empty());
    }
}
