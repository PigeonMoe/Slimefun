// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{LazyLock, OnceLock},
};

use mod_api::{
    Host, ItemResource, ItemStack, LevelRef, MobRef, ParticleKey, ParticleOptions, Registrar,
    ServerHost, Tag, Transaction,
};

use crate::{
    food_machines::{self, CAN, FOOD_FABRICATOR, PRODUCE},
    guide::Language,
    hologram_projector::colored_lore,
    items::{
        ELECTRIC_MOTOR, GOLD_18K, Kind, LEAD_INGOT, REINFORCED_ALLOY_INGOT, item, item_id, text,
    },
    network_recipes::BLISTERING_INGOT_3,
    network_runtime::{paper_model_data, same_paper_text},
    recipes::{CraftingRecipe, Research, Stack},
};

use super::tree_growth::MENU_SLOTS;

type Position = [i32; 3];

item!(
    AUTO_BREEDER,
    "hay_block",
    "Auto-Breeder",
    "yellow",
    None,
    None
);
item!(
    ANIMAL_GROWTH_ACCELERATOR,
    "hay_block",
    "Animal Growth Accelerator",
    "aqua",
    None,
    None
);

pub(crate) const CAPACITY: u32 = 1024;
const LOVE_DURATION: i32 = 600;
const AGE_INCREMENT: i32 = 2000;

const BREEDING: Research = Research {
    id: "auto_breeder",
    name: "Automated Feeding",
    cost: 25,
};
const GROWTH: Research = Research {
    id: "animal_growth_accelerator",
    name: "Animal Growth Manipulation",
    cost: 32,
};
pub(crate) const RESEARCHES: &[Research] = &[BREEDING, GROWTH];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Breed,
    Grow,
}

#[derive(Clone, Copy)]
pub(crate) struct Machine {
    pub item: Kind,
    pub title: &'static str,
    pub research: &'static Research,
    pub cost: u32,
    operation: Operation,
}

const MACHINES: &[Machine] = &[
    Machine {
        item: AUTO_BREEDER,
        title: "Auto-Breeder",
        research: &BREEDING,
        cost: 60,
        operation: Operation::Breed,
    },
    Machine {
        item: ANIMAL_GROWTH_ACCELERATOR,
        title: "Animal Growth Accelerator",
        research: &GROWTH,
        cost: 14,
        operation: Operation::Grow,
    },
];

pub(crate) fn machine(id: &str) -> Option<&'static Machine> {
    MACHINES.iter().find(|machine| machine.item.id() == id)
}

pub(crate) const CRAFTING: &[CraftingRecipe] = &[
    CraftingRecipe {
        inputs: [
            Some(GOLD_18K),
            Some(CAN),
            Some(GOLD_18K),
            Some(ELECTRIC_MOTOR),
            Some(Kind::Vanilla("minecraft:hay_block")),
            Some(ELECTRIC_MOTOR),
            Some(LEAD_INGOT),
            Some(FOOD_FABRICATOR),
            Some(LEAD_INGOT),
        ],
        output: Stack {
            kind: AUTO_BREEDER,
            count: 1,
        },
        research: &BREEDING,
    },
    CraftingRecipe {
        inputs: [
            None,
            Some(BLISTERING_INGOT_3),
            None,
            Some(ELECTRIC_MOTOR),
            Some(food_machines::WHEAT.food),
            Some(ELECTRIC_MOTOR),
            Some(REINFORCED_ALLOY_INGOT),
            Some(AUTO_BREEDER),
            Some(REINFORCED_ALLOY_INGOT),
        ],
        output: Stack {
            kind: ANIMAL_GROWTH_ACCELERATOR,
            count: 1,
        },
        research: &GROWTH,
    },
];

static HEART: OnceLock<ParticleKey> = OnceLock::new();
static HAPPY_VILLAGER: OnceLock<ParticleKey> = OnceLock::new();

pub(super) fn register(registrar: &mut dyn Registrar) {
    let _ = HEART.set(registrar.particle_key("minecraft:heart"));
    let _ = HAPPY_VILLAGER.set(registrar.particle_key("minecraft:happy_villager"));
}

pub(crate) fn lore(id: &str) -> Option<Tag> {
    let machine = machine(id)?;
    let power = |amount| {
        Tag::compound([
            ("text", Tag::String("".into())),
            ("italic", Tag::Byte(0)),
            (
                "extra",
                Tag::List(vec![
                    text("⇨ ", "dark_gray", false),
                    text("⚡ ", "yellow", false),
                    text(amount, "gray", false),
                ]),
            ),
        ])
    };
    Some(Tag::List(vec![
        Tag::String("".into()),
        Tag::compound([
            ("text", Tag::String("Runs on ".into())),
            ("color", Tag::String("white".into())),
            ("italic", Tag::Byte(0)),
            (
                "extra",
                Tag::List(vec![text("Organic Food", "green", false)]),
            ),
        ]),
        Tag::String("".into()),
        text("End-Game Machine", "dark_purple", false),
        power("1024 J Buffer"),
        power(match machine.operation {
            Operation::Breed => "60 J/Animal",
            Operation::Grow => "28 J/s",
        }),
    ]))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Change {
    Love,
    Age { from: i32, to: i32 },
    BecomeAdult,
}

#[derive(Clone, Copy)]
pub(crate) struct Feeding {
    operation: Operation,
    mob: MobRef,
    position: Position,
    change: Change,
}

impl Machine {
    pub(crate) fn stage(
        self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        level: LevelRef,
        pos: Position,
    ) -> Result<Feeding, ()> {
        let [min, max] = self.operation.bounds(pos);
        stage_supply(host, tx, level, pos, is_food, |host, food| {
            level
                .entities_in(host, min, max)?
                .into_iter()
                .find_map(|entity| {
                    let mob = host.mob(entity)?;
                    let change = self.operation.change(host, mob)?;
                    let position = entity.block_position(host)?;
                    if !level.allow_inventory_transfer(host, pos, position, food) {
                        return None;
                    }
                    Some(Feeding {
                        operation: self.operation,
                        mob,
                        change,
                        position,
                    })
                })
        })
        .ok_or(())
    }
}

// All four machines consume a single item from the first eligible slot.
// Authorize exactly that unit and extract its original components only after
// finding an allowed target. A stale target can still abort the transaction.
pub(super) fn stage_supply<T>(
    host: &mut dyn ServerHost,
    tx: &Transaction,
    level: LevelRef,
    pos: Position,
    accepts: fn(&dyn ServerHost, &ItemStack) -> bool,
    select: impl FnOnce(&mut dyn ServerHost, &ItemStack) -> Option<T>,
) -> Option<T> {
    let (slot, mut unit) = (0..MENU_SLOTS.len()).find_map(|slot| {
        let place = super::place(level, pos, slot);
        let stack = place.stack(host).filter(|stack| accepts(host, stack))?;
        Some((place, stack))
    })?;
    unit.set_count(1).ok()?;
    let target = select(host, &unit)?;
    (slot.extract(host, tx, &ItemResource::of(&unit), 1) == 1).then_some(target)
}

// The two ItemStackWrapper templates used by the Paper machines are unregistered
// parents. A concrete variant has a different id, so SlimefunUtils compares the
// display name and custom model data, ignoring the variant's content lore.
static ORGANIC_NAMES: LazyLock<BTreeMap<&'static str, Vec<Tag>>> = LazyLock::new(|| {
    let mut names = BTreeMap::<_, Vec<Tag>>::new();
    for language in Language::all() {
        for parent in ["ORGANIC_FOOD", "FERTILIZER"] {
            if let Some(name) = language.item_name(parent) {
                names.entry(parent).or_default().push(colored_lore(name));
            }
        }
        // Older non-Chinese guide stacks used the content line as their title.
        // Only accept that title for the exact matching variant, since food and
        // fertilizer of the same crop have identical content lines.
        if language != Language::CHINESE {
            for id in PRODUCE
                .iter()
                .flat_map(|row| [row.food.id(), row.fertilizer.id()])
            {
                if let Some(content) = language.organic_content(id) {
                    names.entry(id).or_default().push(colored_lore(content));
                }
            }
        }
    }
    names
});

pub(super) fn matches_organic(host: &dyn ServerHost, stack: &ItemStack, parent: &str) -> bool {
    if stack.item().id(host) != "minecraft:player_head" {
        return false;
    }
    let id = item_id(stack);
    if id.as_deref() == Some(parent) {
        return true;
    }
    if paper_model_data(stack).is_some() {
        return false;
    }
    let Some(name) = stack
        .components()
        .and_then(|parts| parts.as_nbt().get(&"minecraft:custom_name".into()))
    else {
        return false;
    };
    let matches_name = |key: &str| {
        ORGANIC_NAMES
            .get(key)
            .is_some_and(|names| names.iter().any(|known| same_paper_text(host, name, known)))
    };
    matches_name(parent)
        || id
            .as_deref()
            .is_some_and(|id| id.starts_with(parent) && matches_name(id))
}

fn is_food(host: &dyn ServerHost, stack: &ItemStack) -> bool {
    matches_organic(host, stack, "ORGANIC_FOOD")
}

impl Operation {
    fn bounds(self, position: Position) -> [[f64; 3]; 2] {
        let radius = match self {
            Self::Breed => [4.0, 2.0, 4.0],
            Self::Grow => [3.0; 3],
        };
        [-1.0, 1.0]
            .map(|sign| std::array::from_fn(|axis| f64::from(position[axis]) + sign * radius[axis]))
    }

    fn change(self, host: &dyn Host, mob: MobRef) -> Option<Change> {
        if !mob.living().health(host).is_some_and(|health| health > 0.0) {
            return None;
        }
        let species = mob.entity().kind(host)?.id(host);
        let age = mob.age_ticks(host);
        match self {
            Self::Breed => decision(self, age, mob.love_ticks(host), false),
            Self::Grow
                if matches!(species.as_str(), "minecraft:slime" | "minecraft:magma_cube") =>
            {
                None
            }
            Self::Grow => decision(
                self,
                age,
                None,
                age.is_none()
                    && paper_binary_age(&species)
                    && mob.living().baby(host) == Some(true),
            ),
        }
    }
}

/// Paper exposes these mobs through Ageable, with ages -1 for babies and 0 for adults.
fn paper_binary_age(species: &str) -> bool {
    matches!(
        species,
        "minecraft:zombie"
            | "minecraft:husk"
            | "minecraft:drowned"
            | "minecraft:frostbite"
            | "minecraft:zombie_villager"
            | "minecraft:zombified_piglin"
            | "minecraft:piglin"
            | "minecraft:zoglin"
    )
}

fn decision(
    operation: Operation,
    age: Option<i32>,
    love: Option<i32>,
    binary_baby: bool,
) -> Option<Change> {
    match operation {
        Operation::Breed if age == Some(0) && love == Some(0) => Some(Change::Love),
        Operation::Grow => match age {
            Some(age @ ..0) => Some(Change::Age {
                from: age,
                to: (age + AGE_INCREMENT).min(0),
            }),
            None if binary_baby => Some(Change::BecomeAdult),
            _ => None,
        },
        _ => None,
    }
}

impl Feeding {
    /// Write entity state last so refusals can still roll back food and charge.
    pub(crate) fn apply(self, host: &mut dyn ServerHost) -> Result<(), ()> {
        if self.mob.entity().block_position(host) != Some(self.position)
            || self.operation.change(host, self.mob) != Some(self.change)
        {
            return Err(());
        }
        match self.change {
            Change::Love => self.mob.set_love_ticks(host, LOVE_DURATION),
            Change::Age { to, .. } => self.mob.set_age_ticks(host, to),
            Change::BecomeAdult => self.mob.set_baby(host, false),
        }
        .then_some(())
        .ok_or(())
    }

    pub(crate) fn particles(self, host: &mut dyn ServerHost, level: LevelRef) {
        let particle = match self.operation {
            Operation::Breed => HEART.get(),
            Operation::Grow => HAPPY_VILLAGER.get(),
        };
        if let (Some(&particle), Some(eyes)) = (particle, self.mob.entity().eye_position(host)) {
            level.send_particles(
                host,
                &ParticleOptions::simple(particle),
                None,
                eyes,
                [0.2; 3],
                0.0,
                8,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::factory::tree_growth::is_fertilizer;
    use mod_api::{Compound, HostTransaction, Identifier, testing::FakeHost};

    fn organic_host() -> FakeHost {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items(
                ["minecraft:player_head", "minecraft:stone"]
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        host
    }

    #[test]
    fn species_readiness_and_aabb_follow_paper_bukkit_age() {
        assert_eq!(
            Operation::Breed.bounds([2, 67, -5]),
            [[-2.0, 65.0, -9.0], [6.0, 69.0, -1.0]],
        );
        assert_eq!(
            Operation::Grow.bounds([2, 67, -5]),
            [[-1.0, 64.0, -8.0], [5.0, 70.0, -2.0]],
        );
        assert_eq!(
            decision(Operation::Breed, Some(0), Some(0), false),
            Some(Change::Love)
        );
        for (age, love) in [
            (None, Some(0)),
            (Some(-1), Some(0)),
            (Some(550), Some(0)),
            (Some(0), None),
            (Some(0), Some(599)),
        ] {
            assert_eq!(decision(Operation::Breed, age, love, false), None);
        }
        assert_eq!(
            decision(Operation::Grow, Some(-24000), None, false),
            Some(Change::Age {
                from: -24000,
                to: -22000
            })
        );
        assert_eq!(
            decision(Operation::Grow, Some(-1999), None, false),
            Some(Change::Age { from: -1999, to: 0 })
        );
        assert_eq!(decision(Operation::Grow, Some(1), None, false), None);
        assert_eq!(
            decision(Operation::Grow, None, None, true),
            Some(Change::BecomeAdult)
        );
        assert!(paper_binary_age("minecraft:zombie_villager"));
        assert!(paper_binary_age("minecraft:frostbite"));
        assert!(paper_binary_age("minecraft:zoglin"));
        assert!(!paper_binary_age("minecraft:tadpole"));
    }

    #[test]
    fn the_eleven_paper_food_variants_feed_both_machines() {
        let host = organic_host();
        assert_eq!(PRODUCE.len(), 11);
        for produce in PRODUCE {
            assert!(
                is_food(&host, &produce.food.stack(&host, 1).unwrap()),
                "{}",
                produce.food.id()
            );
            assert!(
                !is_food(&host, &produce.fertilizer.stack(&host, 1).unwrap()),
                "{}",
                produce.fertilizer.id()
            );
        }
        for kind in [CAN, Kind::Vanilla("minecraft:player_head")] {
            assert!(!is_food(&host, &kind.stack(&host, 1).unwrap()));
        }
    }

    #[test]
    fn organic_wrappers_compare_the_display_name_and_model_but_not_the_content_lore() {
        let host = organic_host();
        for (kind, parent, food) in [
            (food_machines::WHEAT.food, "ORGANIC_FOOD", true),
            (food_machines::WHEAT.fertilizer, "FERTILIZER", false),
        ] {
            let check = |stack: &ItemStack, usable: bool| {
                assert_eq!(is_food(&host, stack), usable && food);
                assert_eq!(is_fertilizer(&host, stack), usable && !food);
            };
            for language in Language::all() {
                let stack = kind.guide_stack(&host, 1, language).unwrap();
                let parts = stack.components().unwrap().as_nbt();
                if let Some(name) = language.item_name(parent) {
                    let title = parts.get(&"minecraft:custom_name".into()).unwrap();
                    assert!(same_paper_text(&host, title, &colored_lore(name)));
                }
                if let Some(content) = language.organic_content(kind.id()) {
                    assert_eq!(
                        parts.get(&"minecraft:lore".into()),
                        Some(&Tag::List(vec![colored_lore(content)]))
                    );
                }
                check(&stack, true);
            }
            let title =
                |name| Compound::from([("minecraft:custom_name".into(), colored_lore(name))]);
            let mut stack = kind.stack(&host, 1).unwrap();
            stack
                .apply_components(&Compound::from([(
                    "minecraft:lore".into(),
                    Tag::List(vec![colored_lore("&7Contents from another server")]),
                )]))
                .unwrap();
            check(&stack, true);
            stack.apply_components(&title("&aReserved")).unwrap();
            check(&stack, false);
            stack
                .apply_components(&title("&7Content: &9Wheat"))
                .unwrap();
            check(&stack, true);
            stack
                .apply_components(&title("&7Content: &9Apple"))
                .unwrap();
            check(&stack, false);

            let mut plain = ItemStack::of(stack.item());
            plain
                .apply_components(&title("&7Content: &9Wheat"))
                .unwrap();
            check(&plain, false);
            let original = title(Language::ENGLISH.item_name(parent).unwrap());
            plain.apply_components(&original).unwrap();
            check(&plain, true);
            plain
                .apply_components(&Compound::from([(
                    "minecraft:custom_model_data".into(),
                    Tag::Int(5),
                )]))
                .unwrap();
            check(&plain, false);
            let mut wrong = Kind::Vanilla("minecraft:stone").stack(&host, 1).unwrap();
            wrong.apply_components(&original).unwrap();
            check(&wrong, false);
        }
    }

    #[test]
    fn organic_machines_authorize_one_unit_and_only_commit_the_first_eligible_slot() {
        type Accept = fn(&dyn ServerHost, &ItemStack) -> bool;
        let wheat = food_machines::WHEAT;
        let pos = [5, 71, -3];
        for (kind, accepts) in [
            (wheat.food, is_food as Accept),
            (wheat.fertilizer, is_fertilizer as Accept),
        ] {
            let mut host = organic_host();
            let level = host.level.level();
            let mut reserved = kind.stack(&host, 7).unwrap();
            reserved
                .apply_components(&Compound::from([(
                    "minecraft:custom_name".into(),
                    colored_lore("&aReserved"),
                )]))
                .unwrap();
            let stack = kind.stack(&host, 4).unwrap();
            let unit = kind.stack(&host, 1).unwrap();
            let inventory = &mut host
                .level
                .block_entity(pos)
                .with_items(MENU_SLOTS.len())
                .items
                .as_mut()
                .unwrap()
                .slots;
            inventory[0] = Some(reserved.clone());
            inventory[3] = Some(stack.clone());
            inventory[6] = Some(stack.clone());
            let first = super::super::place(level, pos, 3);

            // A veto must leave inventory untouched even if the caller commits.
            host.transaction(|host, tx| {
                let denied = stage_supply(host, tx, level, pos, accepts, |_, offered| {
                    assert_eq!(offered, &unit);
                    None::<()>
                });
                assert!(denied.is_none());
                Ok::<_, ()>(())
            })
            .unwrap();
            assert_eq!(first.stack(&mut host), Some(stack.clone()));
            // A callback may change the selected slot. Never consume its replacement
            // or silently switch to a later slot under the previous authorization.
            let changed = host.transaction(|host, tx| {
                let staged = stage_supply(host, tx, level, pos, accepts, |host, _| {
                    assert_eq!(first.extract(host, tx, &ItemResource::of(&stack), 4), 4);
                    assert_eq!(first.insert(host, tx, &ItemResource::of(&reserved), 7), 7);
                    Some(())
                });
                assert!(staged.is_none());
                assert_eq!(first.stack(host), Some(reserved.clone()));
                staged.ok_or(())
            });
            assert!(changed.is_err());
            assert_eq!(first.stack(&mut host), Some(stack.clone()));
            let result = host.transaction(|host, tx| {
                stage_supply(host, tx, level, pos, accepts, |host, offered| {
                    assert_eq!(offered, &unit);
                    assert_eq!(first.stack(host), Some(stack.clone()));
                    Some(())
                })
                .ok_or("no target")?;
                assert_eq!(first.stack(host).unwrap().count(), 3);
                Err::<(), _>("target changed")
            });
            assert_eq!(result, Err("target changed"));
            assert_eq!(first.stack(&mut host), Some(stack.clone()));
            host.transaction(|host, tx| {
                stage_supply(host, tx, level, pos, accepts, |_, _| Some(())).ok_or(())
            })
            .unwrap();
            assert_eq!(first.stack(&mut host), kind.stack(&host, 3));
            assert_eq!(
                super::super::place(level, pos, 0).stack(&mut host),
                Some(reserved)
            );
            assert_eq!(
                super::super::place(level, pos, 6).stack(&mut host),
                Some(stack)
            );
        }
    }
}
