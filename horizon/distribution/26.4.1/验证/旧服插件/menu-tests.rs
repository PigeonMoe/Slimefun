#[cfg(test)]
mod menu_for_candidate_tests {
    use super::*;
    use mod_api::prelude::{ItemsHost, MenusServerHost, PlayersHost};
    use mod_api::{
        BackendMutRef, BackendRef, Identifier, ItemKey, MenuClickedEvent, MenuItemsRefusal,
        StackWriteError, testing::FakeHost,
    };
    const OWNER: u128 = 77;
    struct MenuHost {
        game: FakeHost,
        window: i32,
        rows: u8,
        writes: usize,
        icons: Vec<bool>,
    }
    impl Host for MenuHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    use mod_api::__private::game::BackendRefOf;
    impl mod_api::prelude::PlayersClientBackend for MenuHost {}
    impl mod_api::Backend for MenuHost {}
    mod_api::impl_backend_areas!(MenuHost, except(players));
    impl mod_api::prelude::PlayersBackend for MenuHost {
        fn player_persistent_data(&self, player: PlayerRef) -> Option<mod_api::Compound> {
            self.game.player_persistent_data(player)
        }
        fn player_experience(&self, _player: PlayerRef) -> Option<mod_api::PlayerExperience> {
            Some(
                mod_api::__private::built::PlayerExperience {
                    level: 0,
                    progress: 0.0,
                    total: 0,
                }
                .into(),
            )
        }
        fn player_inventory_slots(&self, player: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
            assert_eq!(player.uuid(), OWNER);
            Some(Vec::new())
        }
        fn player_game_mode(&self, player: PlayerRef) -> Option<GameMode> {
            assert_eq!(player.uuid(), OWNER);
            Some(GameMode::Survival)
        }
        fn player_inventory(&self, player: PlayerRef) -> Option<Vec<ItemStack>> {
            self.game.player_inventory(player)
        }
    }
    impl ServerHost for MenuHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            self.game.backend_mut()
        }
    }
    mod_api::impl_host_areas!(MenuHost, except(players, items));
    impl PlayersHost for MenuHost {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            self.game.player(uuid)
        }
    }
    impl ItemsHost for MenuHost {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.game.item_key(id)
        }
        fn max_stack_size(&self, id: ItemKey) -> Option<u32> {
            self.game.max_stack_size(id)
        }
        fn item_default_component(&self, item: ItemKey, component: &str) -> Option<mod_api::Tag> {
            self.game.item_default_component(item, component)
        }
    }
    mod_api::impl_server_host_areas!(MenuHost, except(menus));
    impl MenusServerHost for MenuHost {
        fn open_menu(
            &mut self,
            uuid: u128,
            rows: u8,
            _title: Text,
            items: Vec<Option<ItemStack>>,
            _replace: MenuReplace,
        ) -> Result<Option<i32>, StackWriteError> {
            assert_eq!(uuid, OWNER);
            assert!((1..=6).contains(&rows));
            assert_eq!(items.len(), rows as usize * 9);
            self.window += 1;
            self.rows = rows;
            self.icons = items.iter().map(|s| s.is_some()).collect();
            Ok(Some(self.window))
        }
        fn menu_set_items(
            &mut self,
            uuid: u128,
            window: i32,
            items: Vec<Option<ItemStack>>,
        ) -> Result<(), MenuItemsRefusal> {
            assert_eq!(uuid, OWNER);
            assert_eq!(self.window, window);
            assert_eq!(items.len(), self.rows as usize * 9);
            self.icons = items.iter().map(|s| s.is_some()).collect();
            self.writes += 1;
            Ok(())
        }
    }
    fn setup() -> (Mod, MenuHost, PlayerRef) {
        let mut game = FakeHost::new();
        let level = game.level.level();
        game.players.join(OWNER, 1, level);
        game.players.join(99, 2, level);
        game.registries
            .resolve_items(
                [
                    "stick",
                    "arrow",
                    "gray_dye",
                    "paper",
                    "brewing_stand",
                    "writable_book",
                    "book",
                    "enchanted_book",
                    "anvil",
                    "flint",
                    "cookie",
                    "potion",
                    "amethyst_shard",
                ]
                .map(|id| Identifier::parse(&format!("minecraft:{id}")).unwrap()),
            )
            .unwrap();
        let player = game.player(OWNER).unwrap();
        (
            Mod::default(),
            MenuHost {
                game,
                window: 0,
                rows: 0,
                writes: 0,
                icons: vec![],
            },
            player,
        )
    }
    fn event(uuid: u128, window: i32, slot: i32) -> MenuClickedEvent {
        MenuClickedEvent {
            uuid,
            window,
            slot,
            button: 0,
            mode: 0,
        }
    }
    fn first_action(m: &Mod) -> usize {
        let views = m.views.lock().unwrap();
        match views[&OWNER].actions[0] {
            Some(Action::Open(Page::Detail(index))) => index,
            _ => panic!("first slot missing recipe detail"),
        }
    }
    #[test]
    fn simulated_player_without_ui_can_reach_each_recipe_group() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (m, mut h, player) = setup();
        for skill in score::PRODUCTION {
            show(&m, &mut h, player, Page::Group(skill));
            let views = m.views.lock().unwrap();
            let view = &views[&OWNER];
            assert_eq!(h.rows, 5);
            assert_eq!(view.title, score::NAMES[skill]);
            assert!(!view.merchant);
            assert_eq!(view.actions.len(), 45);
            assert!(matches!(view.actions[36], Some(Action::Open(Page::Skills))) && h.icons[36]);
            assert!(matches!(
                view.actions[0],
                Some(Action::Open(Page::Detail(_)))
            ));
            if skill == 6 {
                assert!(
                    matches!(view.actions[39], Some(Action::Open(Page::Brew(_)))) && h.icons[39]
                );
                assert!(
                    matches!(view.actions[42], Some(Action::Open(Page::Saved(0)))) && h.icons[42]
                );
            }
        }
    }
    #[test]
    fn checked_pages_use_same_window_and_cannot_be_changed_by_another_player() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let (m, mut h, player) = setup();
        let skill = score::PRODUCTION
            .into_iter()
            .find(|k| craft::recipes_for(*k).count() > RECIPE_PAGE_SIZE)
            .unwrap();
        show(&m, &mut h, player, Page::Group(skill));
        let window = h.window;
        let first = first_action(&m);
        let second = craft::recipes_for(skill).nth(RECIPE_PAGE_SIZE).unwrap().0;
        assert_ne!(first, second);
        assert!(h.icons[43]);
        click(&m, &mut h, &event(99, window, 43));
        click(&m, &mut h, &event(OWNER, window + 1, 43));
        click(&m, &mut h, &event(OWNER, window, -1));
        assert_eq!(first_action(&m), first);
        assert_eq!(h.writes, 0);
        click(&m, &mut h, &event(OWNER, window, 43));
        assert_eq!(first_action(&m), second);
        assert_eq!(h.writes, 1);
        assert!(h.icons[37]);
        click(&m, &mut h, &event(OWNER, window, 37));
        assert_eq!(first_action(&m), first);
        assert_eq!(h.writes, 2);
        click(&m, &mut h, &event(OWNER, window, 0));
        assert_eq!(h.rows, 3);
        assert_ne!(h.window, window);
        assert!(!m.views.lock().unwrap().contains_key(&99));
    }
}
