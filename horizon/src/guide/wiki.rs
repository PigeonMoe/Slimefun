// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::LazyLock};

use super::{Action, Host, Language, Menu, catalog, icon};

// PostSetup.setupWiki looks up the exact registered ID. Some names in
// wiki.json predate the current registry and intentionally have no match.
static PAGES: LazyLock<BTreeMap<&str, &str>> =
    LazyLock::new(|| serde_json::from_str(include_str!("wiki.json")).expect("Paper wiki pages"));

fn page(id: &str) -> Option<&'static str> {
    let group = catalog::group_for_item(id)?;
    PAGES.get(id).copied().or_else(|| {
        // Talisman and EnderTalisman set this before the per-item overrides.
        matches!(group.key, "talismans" | "ender_talismans").then_some("Talismans")
    })
}

pub(super) fn add_button(host: &dyn Host, menu: &mut Menu, id: &str, language: Language) {
    let Some(page) = page(id) else {
        return;
    };
    let title = format!("&f{}", language.message("tooltips.wiki"));
    let hint = format!("&7⇨ &a{}", language.message("tooltips.open-itemgroup"));
    let url = format!("https://github.com/Slimefun/Slimefun4/wiki/{page}");
    menu.set(
        8,
        icon(host, "minecraft:knowledge_book", &title, &["", &hint]),
        Some(Action::Link(url)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guide::{Availability, Page, colored_lore, lookup, render};
    use mod_api::{Identifier, testing::FakeHost};

    #[test]
    fn original_ids_and_talisman_defaults_resolve_without_guessing_retired_ids() {
        assert_eq!(PAGES.len(), 508);
        let registered = include_str!("stock.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t').map(|(id, _)| id))
            .filter(|id| page(id).is_some())
            .count();
        assert_eq!(registered, 516);
        assert_eq!(page("ANVIL_TALISMAN"), Some("Talismans"));
        assert_eq!(page("ENDER_ANVIL_TALISMAN"), Some("Talismans"));
        assert_eq!(
            page("COMMON_TALISMAN"),
            Some("Magical-Items#common-talisman")
        );
        assert_eq!(page("SMELTERS_PICKAXE"), Some("Smelter's-Pickaxe"));
        assert_eq!(page("AIR_RUNE"), None);
        assert_eq!(page("ANCIENT_RUNE_AIR"), None);
        assert_eq!(page("MAKESHIFT_SMELTERY"), None);
        assert!(PAGES.values().all(|page| {
            !page.is_empty()
                && page
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b"_-#'".contains(&ch))
        }));
    }

    #[test]
    fn localized_links_stay_in_the_recipe_header_across_processing_pages() {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:knowledge_book").unwrap()])
            .unwrap();
        for (language, title) in [
            (
                Language::ENGLISH,
                "View this Item on the official Slimefun Wiki",
            ),
            (Language::CHINESE, "在官方 Slimefun 维基上查看此物品"),
        ] {
            let availability = Availability {
                language,
                ..Availability::for_dimension("minecraft:overworld")
            };
            let entry = lookup("GOLD_PAN").unwrap();
            for screen in [Page::Recipe(entry), Page::ProcessingRecipes(entry, 1)] {
                let menu = render(&host, None, &screen, 1, false, availability, false);
                let book = menu.slots[8].as_ref().unwrap();
                let fields = book.components().unwrap().as_nbt();
                assert_eq!(
                    fields.get(&"minecraft:custom_name".into()),
                    Some(&colored_lore(&format!("&f{title}")))
                );
                assert!(matches!(&menu.actions[8], Some(Action::Link(url))
                    if url == "https://github.com/Slimefun/Slimefun4/wiki/Gold-Pan"));
            }
            let unmapped = Page::Recipe(lookup("MAKESHIFT_SMELTERY").unwrap());
            let menu = render(&host, None, &unmapped, 1, false, availability, false);
            assert!(menu.slots[8].is_none() && menu.actions[8].is_none());
        }
    }
}
