// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, sync::Mutex};

use mod_api::{
    ActiveEffect, AttachmentCodec, AttachmentError, AttachmentType, Compound, GameMode, Holder,
    Identifier, ItemStack, LivingRef, PlayerRef, ServerHost, Tag,
};

use crate::{
    guide::Guide,
    hologram_projector::{colored_label, colored_lore},
};

const MAX_EXPOSURE: u8 = 100;
const TICKS_PER_SECOND: u32 = 20;
const MAX_INTERVAL_SECONDS: u32 = (i32::MAX as u32 - TICKS_PER_SECOND) / TICKS_PER_SECOND;
const HAZMAT: [&str; 4] = [
    "RUBBER_BOOTS",
    "HAZMAT_LEGGINGS",
    "HAZMAT_CHESTPLATE",
    "SCUBA_HELMET",
];
const SYMPTOMS: [(u8, &str, i32); 5] = [
    (10, "minecraft:slowness", 3),
    (25, "minecraft:wither", 0),
    (50, "minecraft:blindness", 4),
    (75, "minecraft:wither", 3),
    (100, "minecraft:instant_damage", 49),
];

static EXPOSURE: AttachmentType<u8> = AttachmentType {
    namespace: "slimefun",
    name: "radiation",
    default: || 0,
    codec: Some(AttachmentCodec {
        encode: |value| Ok(Compound::from([("level".into(), Tag::Byte(*value as i8))])),
        decode: |data| match data.get(&"level".into()) {
            Some(Tag::Byte(value @ 0..=100)) => Ok(*value as u8),
            _ => Err(AttachmentError::Decode),
        },
    }),
    // The death tail writes zero before a respawn. An End exit is not a death.
    copy_on_death: true,
    sync: false,
};

#[derive(Clone, Copy)]
struct Rules {
    enabled: bool,
    configured_ticks: u32,
    grace_ms: u64,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: true,
            configured_ticks: TICKS_PER_SECOND,
            grace_ms: 15_000,
        }
    }
}

impl Rules {
    fn read(
        armor_enabled: bool,
        options: Option<&toml::Value>,
        section: Option<&toml::Value>,
    ) -> Self {
        let defaults = Self::default();
        let enabled = section
            .and_then(|section| section.get("enabled"))
            .and_then(toml::Value::as_bool)
            .or_else(|| {
                options
                    .and_then(|options| options.get("enable-radiation"))
                    .and_then(toml::Value::as_bool)
            })
            .unwrap_or(defaults.enabled);
        let to_ticks = |value: i64| {
            u32::try_from(value)
                .ok()
                .filter(|value| *value <= MAX_INTERVAL_SECONDS)
                .map(|seconds| seconds * TICKS_PER_SECOND)
        };
        let configured_ticks = section
            .and_then(|section| section.get("interval-seconds"))
            .and_then(toml::Value::as_integer)
            .filter(|seconds| *seconds > 0)
            .and_then(to_ticks)
            .or_else(|| {
                options
                    .and_then(|options| options.get("radiation-update-interval"))
                    .and_then(toml::Value::as_integer)
                    .map_or(Some(defaults.configured_ticks), to_ticks)
            });
        if armor_enabled && enabled && configured_ticks == Some(0) {
            mod_api::log_info(
                "[Slimefun] options.radiation-update-interval = 0 is invalid, using a one-tick interval.",
            );
        }
        let grace_seconds = |table: &toml::Value, key| {
            table
                .get(key)
                .and_then(toml::Value::as_integer)
                .and_then(|seconds| u32::try_from(seconds).ok())
                .map(|seconds| u64::from(seconds) * 1000)
        };
        let grace_ms = section
            .and_then(|section| grace_seconds(section, "grace-seconds"))
            .or_else(|| {
                options.and_then(|options| grace_seconds(options, "radiation-grace-period"))
            })
            .unwrap_or(defaults.grace_ms);
        Self {
            enabled: armor_enabled && enabled && configured_ticks.is_some(),
            configured_ticks: configured_ticks.unwrap_or(defaults.configured_ticks),
            grace_ms,
        }
    }

    fn duration(self) -> i32 {
        // RadiationSymptom reads the original period, even when the task
        // scheduler has clamped a zero period to a single tick.
        (self.configured_ticks + TICKS_PER_SECOND) as i32
    }
}

#[derive(Default)]
struct State {
    rules: Rules,
    ticks_until_sample: u32,
    due: bool,
    grace: BTreeMap<u128, u64>,
}

#[derive(Default)]
pub(crate) struct Radiation(Mutex<State>);

impl Radiation {
    pub(crate) fn configure(
        &self,
        armor_enabled: bool,
        options: Option<&toml::Value>,
        config: Option<&toml::Value>,
    ) {
        let mut state = self.0.lock().unwrap();
        state.rules = Rules::read(armor_enabled, options, config);
        state.ticks_until_sample = 0;
        state.due = false;
    }

    pub(crate) fn begin_tick(&self, now: impl FnOnce() -> u64) {
        let mut state = self.0.lock().unwrap();
        state.due = state.rules.enabled && state.ticks_until_sample == 0;
        if state.due {
            state.ticks_until_sample = state.rules.configured_ticks.max(1);
            if !state.grace.is_empty() {
                let now = now();
                state.grace.retain(|_, deadline| now <= *deadline);
            }
        }
        state.ticks_until_sample = state.ticks_until_sample.saturating_sub(1);
    }

    pub(crate) fn clear(&self) {
        let mut state = self.0.lock().unwrap();
        state.grace.clear();
        state.ticks_until_sample = 0;
        state.due = false;
    }

    pub(crate) fn death(&self, host: &mut dyn ServerHost, entity: u32) {
        let Some(entity) = host.entity(entity).filter(|entity| {
            entity
                .kind(host)
                .is_some_and(|kind| kind.id(host) == "minecraft:player")
        }) else {
            return;
        };
        let Some(uuid) = entity.uuid(host) else {
            return;
        };
        let Some(player) = host.player(uuid).filter(|player| player.entity() == entity) else {
            return;
        };
        // Keep an explicit zero so the original Paper tag is never imported again.
        clear_exposure(host, player);
        let now = host.server_monotonic_millis();
        let mut state = self.0.lock().unwrap();
        let deadline = now.saturating_add(state.rules.grace_ms);
        state.grace.retain(|_, deadline| now <= *deadline);
        state.grace.insert(player.uuid(), deadline);
    }

    pub(crate) fn player_tick(&self, guide: &Guide, host: &mut dyn ServerHost, player: PlayerRef) {
        let rules = {
            let state = self.0.lock().unwrap();
            if !state.due || state.grace.contains_key(&player.uuid()) {
                return;
            }
            state.rules
        };
        let living = LivingRef::new(player.entity());
        if !crate::armor_forge::active_wearer(host, player) || player.is_fake(host) == Some(true)
        {
            return;
        }
        let Some(mode) = player.game_mode(host) else {
            return;
        };
        let Some(slots) = player.inventory_slots(host) else {
            return;
        };
        let Some((before, imported)) = exposure(host, player) else {
            return;
        };
        let (dose, protected) = inventory_radiation(&slots);
        let protected = protected || matches!(mode, GameMode::Creative | GameMode::Spectator);
        let after = effective_exposure(before, if protected { 0 } else { dose });
        if (after != before || imported)
            && EXPOSURE
                .set(host, Holder::Player(player.uuid()), after)
                .is_err()
        {
            return;
        }
        if protected {
            return;
        }
        if before == 0 && dose > 0 {
            guide.tell_use_message(host, player, "radiation");
        }
        let payload = serde_json::json!({
            "player": crate::pm_profile::uuid_string(player.uuid()),
            "exposure": after,
        });
        if !host.mod_action_cancelled("slimefun:radiation_damage", &payload.to_string()) {
            for (_, effect, amplifier) in SYMPTOMS
                .into_iter()
                .filter(|(threshold, _, _)| after >= *threshold)
            {
                if let Some(effect) = host.effect_key(effect) {
                    living.add_effect(
                        host,
                        &ActiveEffect::new(effect, rules.duration(), amplifier, false, true, true),
                    );
                }
            }
        }
        if before > 0 || after > 0 {
            let label = guide
                .player_language(host, player)
                .command_message("actionbar.radiation")
                .replace("%level%", &after.to_string());
            let meter = colored_label(&label);
            let _ = player.action_bar(host, meter);
        }
    }
}

pub(crate) fn clear_exposure(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = EXPOSURE.set(host, Holder::Player(player.uuid()), 0);
}

fn exposure(host: &mut dyn ServerHost, player: PlayerRef) -> Option<(u8, bool)> {
    let holder = Holder::Player(player.uuid());
    if let Some(value) = EXPOSURE.get_existing(host, holder).ok()? {
        return Some((value, false));
    }
    let key = Identifier::parse("slimefun:radiation").expect("Paper radiation id");
    match player.paper_persistent_value(host, &key) {
        Some(raw) => Some((parse_paper_exposure(&raw)?, true)),
        None => Some((0, false)),
    }
}

fn parse_paper_exposure(raw: &Tag) -> Option<u8> {
    let Tag::String(text) = raw else {
        return None;
    };
    let text = text.to_string().ok()?;
    let (value, stamp) = text.split_once(';')?;
    stamp.parse::<i64>().ok()?;
    value
        .parse::<u8>()
        .ok()
        .filter(|level| *level <= MAX_EXPOSURE)
}

fn effective_exposure(before: u8, dose: u8) -> u8 {
    if dose == 0 {
        before.saturating_sub(1)
    } else {
        before.saturating_add(dose).min(MAX_EXPOSURE)
    }
}

fn exposure_weight(id: &str) -> u32 {
    match id {
        "TINY_URANIUM" => 1,
        "SMALL_URANIUM" | "NETHER_ICE" => 2,
        "URANIUM" | "NEPTUNIUM" | "BLISTERING_INGOT" => 3,
        "PLUTONIUM"
        | "BOOSTED_URANIUM"
        | "ENRICHED_NETHER_ICE"
        | "BLISTERING_INGOT_2"
        | "BLISTERING_INGOT_3" => 5,
        _ => 0,
    }
}

pub(crate) fn item_lore(id: &str) -> Option<Tag> {
    let weight = exposure_weight(id);
    let level = match weight {
        1 => "&eLOW",
        2 => "&eMODERATE",
        3 => "&6HIGH",
        5 => "&cVERY HIGH",
        _ => return None,
    };
    let mut lore = vec![
        colored_lore(""),
        colored_lore(&format!("&a☢&7 Radiation level: {level}")),
    ];
    if weight > 1 {
        lore.push(colored_lore("&8⇨ &4Hazmat Suit required!"));
    }
    Some(Tag::List(lore))
}

fn inventory_radiation(slots: &[(u32, ItemStack)]) -> (u8, bool) {
    let mut dose = 0;
    let mut pieces = 0usize;
    for (slot, item) in slots.iter().filter(|(slot, _)| *slot <= 40) {
        let Some(id) = crate::items::item_id(item) else {
            continue;
        };
        if item.count() == 0 {
            continue;
        }
        if (36..=39).contains(slot) && HAZMAT.contains(&id.as_str()) {
            pieces += 1;
        }
        let weight = exposure_weight(&id);
        dose = (dose + item.count().min(u32::from(MAX_EXPOSURE)) * weight)
            .min(u32::from(MAX_EXPOSURE));
    }
    (dose as u8, pieces == HAZMAT.len())
}

/// The Paper Hazmat armor listener wears each real piece and changes an accepted sting to zero damage.
pub(crate) fn protect_bee_sting(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    rolls: &crate::random::Rolls,
) -> mod_api::Flow {
    use mod_api::HostTransaction;

    let Some(dimension) = player.dimension(host) else {
        return mod_api::Flow::Continue;
    };
    let Some(level) = host.level(&dimension.to_string()) else {
        return mod_api::Flow::Continue;
    };
    let Some(slots) = player.inventory_slots(host) else {
        return mod_api::Flow::Continue;
    };
    let worn: Vec<_> = slots
        .into_iter()
        .filter(|(slot, item)| {
            (36..=39).contains(slot)
                && item.count() > 0
                && crate::items::item_id(item).is_some_and(|id| HAZMAT.contains(&id.as_str()))
        })
        .collect();
    if worn.len() != HAZMAT.len() {
        return mod_api::Flow::Continue;
    }
    let wear = host.transaction(|host, _| -> Result<(), ()> {
        for (slot, item) in worn {
            let max = host.max_damage(item.item()).ok_or(())?;
            // Dough reads Damageable.getDamage(), including the prototype,
            // but compares against the material's original maximum.
            let current =
                crate::items::effective_damage(host, &mod_api::ItemResource::of(&item)).ok_or(())?;
            let enchants =
                crate::enchantment_machines::levels(host, &item, "minecraft:enchantments")
                    .ok_or(())?;
            let unbreaking = enchants
                .get(&"minecraft:unbreaking".into())
                .and_then(crate::enchantment_machines::level);
            let damage = match unbreaking {
                Some(level_of_enchant) => {
                    let roll = rolls.next(host, level, 100).ok_or(())?;
                    sting_wear_amount(level_of_enchant as u32, roll)
                }
                None => 1,
            };
            if damage == 0 {
                continue;
            }
            let replacement = sting_durability(item, current, max, damage);
            player
                .set_inventory_slot(host, slot, replacement)
                .map_err(|_| ())?;
        }
        Ok(())
    });
    if wear.is_ok() {
        mod_api::Flow::Cancel
    } else {
        mod_api::Flow::Continue
    }
}

fn sting_wear_amount(unbreaking: u32, roll: u32) -> u32 {
    let chance_to_save = 60 + 40 / (unbreaking + 1);
    u32::from(roll >= chance_to_save)
}

fn sting_durability(
    mut item: ItemStack,
    current: u32,
    maximum: u32,
    wear: u32,
) -> Option<ItemStack> {
    let damage = current.saturating_add(wear);
    if damage > maximum {
        return None;
    }
    item.set_damage(damage);
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{armor_forge, heated_pressure, items::Kind, network_recipes};
    use mod_api::{
        __private::game::{BackendMutRefOf, BackendRefOf},
        AttachmentStore, Attachments, Backend, BackendMut, BackendMutRef, BackendRef, EffectKey,
        Host, Text, TextFormError,
        prelude::{
            KeysHost, LivingBackend, LivingClientBackend, ModStateHost, ModStateServerHost,
            PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersClientBackendMut,
            PlayersHost,
        },
        testing::FakeHost,
    };
    use std::cell::RefCell;

    struct RadiationHost {
        attachments: Attachments,
        item: ItemStack,
        cancelled: bool,
        samples: Vec<(serde_json::Value, u8)>,
        requested_effects: RefCell<Vec<String>>,
        meters: Vec<Text>,
        warnings: Vec<Text>,
    }

    impl Host for RadiationHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }

    impl ServerHost for RadiationHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
    }
    impl Backend for RadiationHost {}
    impl BackendMut for RadiationHost {}
    mod_api::impl_host_areas!(RadiationHost, except(keys, mod_state));
    mod_api::impl_server_host_areas!(RadiationHost, except(mod_state));
    mod_api::impl_backend_areas!(RadiationHost, except(living, players));
    mod_api::impl_backend_mut_areas!(RadiationHost, except(players));
    impl LivingClientBackend for RadiationHost {}
    impl PlayersClientBackend for RadiationHost {}
    impl PlayersClientBackendMut for RadiationHost {}

    impl ModStateHost for RadiationHost {
        fn attachments(&mut self) -> &mut dyn AttachmentStore {
            &mut self.attachments
        }
    }

    impl ModStateServerHost for RadiationHost {
        fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
            assert_eq!(topic, "slimefun:radiation_damage");
            let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
            let holder = Holder::Player(1);
            let saved = EXPOSURE
                .get_existing(&mut self.attachments, holder)
                .unwrap()
                .unwrap();
            self.samples.push((payload, saved));
            self.cancelled
        }
    }

    impl KeysHost for RadiationHost {
        fn effect_key(&self, id: &str) -> Option<EffectKey> {
            self.requested_effects.borrow_mut().push(id.to_owned());
            None
        }
    }

    impl LivingBackend for RadiationHost {
        fn living_health(&self, _: LivingRef) -> Option<f32> {
            Some(20.0)
        }
    }

    impl PlayersBackend for RadiationHost {
        fn player_is_fake(&self, _: PlayerRef) -> Option<bool> {
            Some(false)
        }

        fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
            Some(GameMode::Survival)
        }

        fn player_inventory_slots(&self, _: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
            Some(vec![(0, self.item.clone())])
        }

        fn player_persistent_data(&self, _: PlayerRef) -> Option<Compound> {
            Some(Compound::new())
        }

        fn player_client_language(&self, _: PlayerRef) -> Option<String> {
            Some("zh_cn".into())
        }

        fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<Tag> {
            None
        }
    }

    impl PlayersBackendMut for RadiationHost {
        fn player_tell(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
            self.warnings.push(text);
            Ok(true)
        }

        fn player_action_bar(&mut self, _: PlayerRef, meter: Text) -> Result<bool, TextFormError> {
            self.meters.push(meter);
            Ok(true)
        }
    }

    #[test]
    fn radiation_veto_preserves_the_committed_exposure_and_meter() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut game = FakeHost::new();
        let uranium = heated_pressure::TINY_URANIUM;
        game.registries
            .resolve_items([Identifier::parse(uranium.material()).unwrap()])
            .unwrap();
        game.join(1, 1);
        let player = game.player(1).unwrap();
        let mut host = RadiationHost {
            attachments: Attachments::default(),
            item: uranium.stack(&game, 25).unwrap(),
            cancelled: true,
            samples: Vec::new(),
            requested_effects: RefCell::new(Vec::new()),
            meters: Vec::new(),
            warnings: Vec::new(),
        };
        let radiation = Radiation::default();
        let guide = Guide::default();
        guide.configure_languages(Some(&toml::from_str("chat-prefix = '[SF] '").unwrap()));
        radiation.begin_tick(|| 0);
        radiation.player_tick(&guide, &mut host, player);
        assert_eq!(
            host.samples,
            [(
                serde_json::json!({
                    "player": "00000000-0000-0000-0000-000000000001",
                    "exposure": 25,
                }),
                25
            )],
        );
        assert!(host.requested_effects.borrow().is_empty());
        assert_eq!(host.meters.len(), 1);
        assert_eq!(host.meters[0].plain(), "辐射暴露等级：25/100");
        assert_eq!(host.warnings.len(), 1);
        assert!(
            host.warnings[0]
                .plain()
                .starts_with("[SF] 你已经暴露在致命的辐射之下")
        );

        host.cancelled = false;
        for _ in 0..20 {
            radiation.begin_tick(|| 0);
        }
        radiation.player_tick(&guide, &mut host, player);
        assert_eq!(host.samples[1].1, 50);
        assert_eq!(host.samples[1].0["exposure"], 50);
        assert_eq!(
            *host.requested_effects.borrow(),
            [
                "minecraft:slowness",
                "minecraft:wither",
                "minecraft:blindness"
            ],
        );
        assert_eq!(host.meters.len(), 2);
        assert_eq!(host.meters[1].plain(), "辐射暴露等级：50/100");
        assert_eq!(host.warnings.len(), 1);
    }

    #[test]
    fn counts_paper_item_ids_and_actual_carried_stacks_but_requires_worn_hazmat() {
        let mut host = FakeHost::new();
        let suit = [
            armor_forge::RUBBER_BOOTS,
            armor_forge::HAZMAT_LEGGINGS,
            armor_forge::HAZMAT_CHESTPLATE,
            armor_forge::SCUBA_HELMET,
        ];
        let tiny = heated_pressure::TINY_URANIUM;
        let blistering = network_recipes::BLISTERING_INGOT_3;
        let vanilla = Kind::Vanilla("minecraft:gold_ingot");
        host.registries
            .resolve_items(
                suit.into_iter()
                    .chain([tiny, blistering, vanilla])
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let mut slots = vec![
            (0, tiny.stack(&host, 3).unwrap()),
            (40, blistering.stack(&host, 2).unwrap()),
            (35, vanilla.stack(&host, 64).unwrap()),
            (41, blistering.stack(&host, 6).unwrap()),
        ];
        assert_eq!(inventory_radiation(&slots), (13, false));
        slots.extend(
            suit.iter()
                .enumerate()
                .map(|(index, kind)| (36 + index as u32, kind.stack(&host, 1).unwrap())),
        );
        assert_eq!(inventory_radiation(&slots), (13, true));
        slots.last_mut().unwrap().0 = 30;
        assert_eq!(inventory_radiation(&slots), (13, false));
        slots.push((1, blistering.stack(&host, 64).unwrap()));
        assert_eq!(inventory_radiation(&slots), (100, false));
    }

    #[test]
    fn paper_status_import_decay_and_the_saved_death_reset_keep_exact_doses() {
        assert_eq!(parse_paper_exposure(&Tag::String("25;0".into())), Some(25));
        assert_eq!(
            parse_paper_exposure(&Tag::String("100;0".into())),
            Some(100)
        );
        assert_eq!(parse_paper_exposure(&Tag::String("101;0".into())), None);
        assert_eq!(parse_paper_exposure(&Tag::String("75".into())), None);
        assert_eq!(effective_exposure(93, 13), 100);
        assert_eq!(effective_exposure(3, 0), 2);
        assert_eq!(effective_exposure(0, 0), 0);

        let mut host = FakeHost::new();
        let holder = Holder::Player(1);
        EXPOSURE.set(&mut host.attachments, holder, 76).unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        assert_eq!(
            EXPOSURE.get_existing(&mut host.attachments, holder),
            Ok(Some(76))
        );
        // A kept inventory or copied Player attachment cannot bring the old dose back.
        EXPOSURE.set(&mut host.attachments, holder, 0).unwrap();
        host.attachments = mod_api::Attachments::from_nbt(host.attachments.to_nbt());
        assert_eq!(
            EXPOSURE.get_existing(&mut host.attachments, holder),
            Ok(Some(0))
        );
    }

    #[test]
    fn death_grace_is_elapsed_time_inclusive_and_does_not_survive_stopping() {
        let radiation = Radiation::default();
        radiation.0.lock().unwrap().grace.insert(1, 15_000);
        radiation.begin_tick(|| 15_000);
        assert!(radiation.0.lock().unwrap().grace.contains_key(&1));
        for _ in 0..20 {
            radiation.begin_tick(|| 15_001);
        }
        assert!(!radiation.0.lock().unwrap().grace.contains_key(&1));

        radiation.0.lock().unwrap().grace.insert(1, 40_000);
        radiation.clear();
        assert!(radiation.0.lock().unwrap().grace.is_empty());
        assert_eq!(Rules::default().duration(), 40);
    }

    #[test]
    fn zero_radiation_interval_samples_every_tick_with_twenty_tick_symptoms() {
        let options = toml::from_str("radiation-update-interval = 0").unwrap();
        let radiation = Radiation::default();
        radiation.configure(true, Some(&options), None);
        for _ in 0..=20 {
            radiation.begin_tick(|| 0);
            let state = radiation.0.lock().unwrap();
            assert!(state.due);
            assert_eq!(state.rules.duration(), 20);
        }
        let legacy = toml::from_str("interval-seconds = 2").unwrap();
        radiation.configure(true, Some(&options), Some(&legacy));
        for tick in 0..=40 {
            radiation.begin_tick(|| 0);
            let state = radiation.0.lock().unwrap();
            assert_eq!(state.due, tick % 40 == 0);
            assert_eq!(state.rules.duration(), 60);
        }
        radiation.configure(false, Some(&options), None);
        radiation.begin_tick(|| 0);
        assert!(!radiation.0.lock().unwrap().due);
    }

    #[test]
    fn paper_radiation_duration_must_be_positive_and_fit_a_java_int() {
        let read = |seconds: i64| {
            let options =
                toml::from_str(&format!("radiation-update-interval = {seconds}")).unwrap();
            Rules::read(true, Some(&options), None)
        };
        let max = read(107_374_181);
        assert!(max.enabled);
        assert_eq!(max.duration(), 2_147_483_640);
        assert!(!read(107_374_182).enabled);
        assert!(!read(-1).enabled);
    }

    #[test]
    fn sampling_respects_paper_settings_and_legacy_horizon_overrides() {
        let options = toml::from_str(
            "enable-radiation = false\nradiation-update-interval = 2\nradiation-grace-period = 8",
        )
        .unwrap();
        let legacy = toml::from_str("enabled = true\ngrace-seconds = 3").unwrap();
        let radiation = Radiation::default();
        radiation.configure(true, Some(&options), None);
        radiation.begin_tick(|| 0);
        assert!(!radiation.0.lock().unwrap().due);
        assert_eq!(radiation.0.lock().unwrap().rules.grace_ms, 8_000);

        radiation.configure(true, Some(&options), Some(&legacy));
        let mut sample_ticks = Vec::new();
        for tick in 0..=82 {
            radiation.begin_tick(|| 0);
            if radiation.0.lock().unwrap().due {
                sample_ticks.push(tick);
            }
        }
        assert_eq!(sample_ticks, [0, 40, 80]);
        assert_eq!(radiation.0.lock().unwrap().rules.grace_ms, 3_000);

        radiation.configure(false, Some(&options), Some(&legacy));
        radiation.begin_tick(|| 0);
        assert!(!radiation.0.lock().unwrap().due);
    }

    #[test]
    fn bee_wear_uses_doughs_unbreaking_odds_and_removes_at_the_next_point() {
        assert_eq!(sting_wear_amount(1, 79), 0);
        assert_eq!(sting_wear_amount(1, 80), 1);
        assert_eq!(sting_wear_amount(3, 69), 0);
        assert_eq!(sting_wear_amount(3, 70), 1);

        let mut host = FakeHost::new();
        let cap = armor_forge::SCUBA_HELMET;
        host.registries
            .resolve_items([Identifier::parse(cap.material()).unwrap()])
            .unwrap();
        let mut item = cap.stack(&host, 1).unwrap();
        item.set_damage(54);
        let last_point = sting_durability(item, 54, 55, 1).unwrap();
        assert_eq!(last_point.damage(), 55);
        assert_eq!(
            crate::items::item_id(&last_point).as_deref(),
            Some("SCUBA_HELMET")
        );
        assert!(sting_durability(last_point, 55, 55, 1).is_none());
    }
}

#[cfg(test)]
#[path = "radiation_protection_tests.rs"]
mod protection_tests;
