// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

use mod_api::{
    BlockDropsEvent, Command, CommandArgumentValue, CommandSource, Config, ConfigFile, ConfigKind,
    ConfigLoadingEvent, ConfigReloadingEvent, Flow, GameMode, Hand, Hooks, HostSide,
    InteractionResult, LevelHost, LevelTickPostEvent, LevelTickPreEvent,
    PlayerLoggedInEvent, RegisterCommandsEvent, RegisterConfigsEvent, RightClickBlockEvent,
    RightClickItemEvent, RunModCommandEvent, ScheduledTaskEvent, ServerHost, ServerStoppingEvent,
    Text, TriState,
};

mod admin_commands;
mod advanced_processing;
mod ancient_altar;
mod android_butchery;
mod android_fishing;
mod android_items;
mod android_library;
mod android_machine;
mod android_mining;
mod android_program;
mod android_ui;
mod android_woodcutting;
mod armor_forge;
mod auto_anvil;
mod auto_brewer;
mod auto_crafter;
mod availability;
mod item_permissions;
mod backpacks;
mod bee_wings;
mod beheading;
mod block_placer;
mod block_drops;
mod block_events;
mod block_harvest;
#[cfg(test)]
mod block_harvest_tests;
mod book_binder;
mod circuits;
mod climbing_pick;
mod command_permissions;
mod composter;
mod compressor;
mod creative_pick;
mod crucible;
mod debug_fish;
#[cfg(test)]
mod destruction_tests;
mod developer_commands;
mod electric_processing;
mod elevator;
mod explosive_tools;
mod elemental_staves;
mod enchantment_machines;
mod enchantment_rune;
mod enhanced_furnaces;
mod energy_gadgets;
mod factory;
mod food_machines;
mod fuel_generators;
mod geo_deposits;
mod geology;
mod gold_pan;
mod gps_controls;
mod gps_transport;
mod gps_waypoints;
mod player_sync;
mod player_title;
mod pm_profile;
mod profile_load;
mod grappling_hook;
mod guide;
mod hand_machine;
mod heated_pressure;
mod hologram_projector;
mod ignition_chamber;
mod inventory_destruction;
mod industrial_miner;
mod item_action;
mod item_spawn;
mod item_clicks;
mod infernal_bonemeal;
mod infused;
mod items;
mod machine_lore;
mod jet_boots;
mod jetpack;
mod juice;
mod knowledge_tome;
mod lifeskills;
mod lumber_axe;
mod machine;
mod magic_eye;
mod magic_weapons;
#[cfg(test)]
mod material_events_tests;
mod medical;
mod menu_click;
mod menu_swap;
mod multi_tool;
mod nether_goo;
mod network_recipes;
mod network_runtime;
mod networks;
mod operation_events;
mod ore_tools;
mod output_chest;
mod portable_crafter;
mod radiation;
mod rainbow;
mod random;
mod recipes;
mod research;
mod seasonal_gifts;
mod smelters_pickaxe;
mod snacks;
mod sneak_equipment;
mod spawner_repair;
mod soulbound_gear;
mod soulbound_rune;
mod seismic_axe;
mod stomper;
mod storm_staff;
mod storage;
mod talismans;
mod tape_measure;
mod teleposition_scroll;
mod thermal_machines;
mod ticker_policy;
mod timings;
mod universal_storage;
mod versions;
mod villager_rune;
mod zombie_pills;

use compressor::DelayedCrafts;
use inventory_destruction::{Drops, Protected, protected_at};
use machine::{Machine, Settings};
use random::Rolls;
use recipes::{
    ALLOY_RECIPES, COMPRESSING, CRUSHING, DOUBLING, GRINDING, JUICING, PRESSING, WASHER_DUSTS,
    WASHING, crafting, smelting,
};

struct Slimefun {
    delayed_crafts: DelayedCrafts,
    armor_schedule: Mutex<armor_forge::EquipmentSchedule>,
    radiation: radiation::Radiation,
    soulbound_rituals: soulbound_rune::Rituals,
    block_placers: block_placer::Placers,
    composters: composter::Composters,
    crucibles: crucible::Crucibles,
    industrial_miners: industrial_miner::Miners,
    solar_helmet: energy_gadgets::SolarHelmet,
    magnets: infused::Magnets,
    settings: Mutex<Settings>,
    item_clicks: item_clicks::ItemClicks,
    block_event_clicks: block_events::Clicks,
    block_event_placements: Arc<block_events::Placements>,
    block_harvest: block_harvest::Harvest,
    climbing: climbing_pick::Climbing,
    snacks: snacks::Snacks,
    jet_boots: sneak_equipment::Task<jet_boots::JetBoots>,
    jetpacks: sneak_equipment::Task<jetpack::Flight>,
    smelters_pickaxes: smelters_pickaxe::SmeltersPickaxes,
    spawners: spawner_repair::Spawners,
    pedestal_pickups: ancient_altar::PickupGuard,
    magic_weapons: magic_weapons::Weapons,
    grapple: grappling_hook::GrapplingHooks,
    multi_tools: multi_tool::MultiTools,
    beheading: beheading::Beheading,
    ore_tools: ore_tools::OreTools,
    nether_goo: nether_goo::NetherGoo,
    talismans: talismans::Talismans,
    anvil_repairs: talismans::anvil::Repairs,
    teleposition_scroll: teleposition_scroll::Scroll,
    explosive_tools: explosive_tools::ExplosiveTools,
    rolls: Rolls,
    networks: Arc<Mutex<network_runtime::Networks>>,
    gps: gps_controls::Controls,
    guide: Arc<guide::Guide>,
    incomplete_imports: Mutex<BTreeSet<u128>>,
    debug_fish: debug_fish::Fish,
    research_ranks: admin_commands::ResearchRanks,
    versions: versions::Versions,
    profiler: timings::Profiler,
    androids: android_ui::Menus,
    butcher_androids: android_butchery::Butchers,
    holograms: hologram_projector::Editors,
    transport: gps_transport::Transport,
    elevators: elevator::Elevators,
    backpacks: backpacks::BackpackMenus,
    cooler_feed: backpacks::CoolerFeed,
    bee_wings: bee_wings::BeeWings,
    universal: universal_storage::UniversalStorage,
}

impl Default for Slimefun {
    fn default() -> Self {
        let guide = Arc::new(guide::Guide::default());
        Self {
            delayed_crafts: DelayedCrafts::default(),
            armor_schedule: Mutex::default(),
            radiation: radiation::Radiation::default(),
            soulbound_rituals: soulbound_rune::Rituals::default(),
            block_placers: block_placer::Placers::default(),
            composters: composter::Composters::default(),
            crucibles: crucible::Crucibles::default(),
            industrial_miners: industrial_miner::Miners::default(),
            solar_helmet: energy_gadgets::SolarHelmet::default(),
            magnets: infused::Magnets::default(),
            settings: Mutex::new(Settings::default()),
            item_clicks: item_clicks::ItemClicks::default(),
            block_event_clicks: block_events::Clicks::default(),
            block_event_placements: Arc::default(),
            block_harvest: block_harvest::Harvest::default(),
            climbing: climbing_pick::Climbing::default(),
            snacks: snacks::Snacks::default(),
            jet_boots: sneak_equipment::Task::default(),
            jetpacks: sneak_equipment::Task::default(),
            smelters_pickaxes: smelters_pickaxe::SmeltersPickaxes::default(),
            spawners: spawner_repair::Spawners::default(),
            pedestal_pickups: ancient_altar::PickupGuard::default(),
            magic_weapons: magic_weapons::Weapons::default(),
            grapple: grappling_hook::GrapplingHooks::default(),
            multi_tools: multi_tool::MultiTools::default(),
            beheading: beheading::Beheading::default(),
            ore_tools: ore_tools::OreTools::default(),
            nether_goo: nether_goo::NetherGoo::default(),
            talismans: talismans::Talismans::new(guide.clone()),
            anvil_repairs: talismans::anvil::Repairs::default(),
            teleposition_scroll: teleposition_scroll::Scroll::default(),
            explosive_tools: explosive_tools::ExplosiveTools::default(),
            rolls: Rolls::default(),
            networks: Arc::default(),
            gps: gps_controls::Controls::default(),
            guide,
            incomplete_imports: Mutex::default(),
            debug_fish: debug_fish::Fish::default(),
            research_ranks: admin_commands::ResearchRanks::default(),
            versions: versions::Versions::default(),
            profiler: timings::Profiler::default(),
            androids: android_ui::Menus::default(),
            butcher_androids: android_butchery::Butchers::default(),
            holograms: hologram_projector::Editors::default(),
            transport: gps_transport::Transport::default(),
            elevators: elevator::Elevators::default(),
            backpacks: backpacks::BackpackMenus::default(),
            cooler_feed: backpacks::CoolerFeed::default(),
            bee_wings: bee_wings::BeeWings::default(),
            universal: universal_storage::UniversalStorage::default(),
        }
    }
}

impl Slimefun {
    fn refuses_current_use(
        &self,
        host: &mut dyn ServerHost,
        player: mod_api::PlayerRef,
        stack: &mod_api::ItemStack,
    ) -> bool {
        player_sync::blocked(host, player.uuid())
            || self.guide.refuses_stack_use(host, player, stack)
    }

    fn use_multiblock(
        &self,
        host: &mut dyn ServerHost,
        player: mod_api::PlayerRef,
        level: mod_api::LevelRef,
        pos: [i32; 3],
        face: [i32; 3],
    ) -> bool {
        if self
            .industrial_miners
            .activate(host, level, player, pos, face, &self.guide)
        {
            return true;
        }
        if let Some(machine) = hand_machine::HandMachine::at(host, level, pos) {
            let dimension = host.dimension();
            if !machine::multiblock_interaction_cancelled(
                host, player, level, machine.paper_id(), pos, face,
            ) && !self.guide.refuses_item_use(host, player, dimension, machine.paper_id()) {
                let weights = self.settings.lock().unwrap().pan_weights;
                machine.activate(
                    host,
                    player,
                    level,
                    pos,
                    &self.delayed_crafts,
                    &self.rolls,
                    &weights,
                    &self.guide,
                );
            }
            return true;
        }
        let Some((machine, dispenser)) = Machine::at(host, level, pos) else {
            return false;
        };
        if !machine::multiblock_interaction_cancelled(
            host, player, level, machine.paper_id(), pos, face,
        ) {
            let settings = *self.settings.lock().unwrap();
            machine.activate(host, player, dispenser, pos, &self.delayed_crafts, settings, &self.rolls, &self.guide);
        }
        true
    }

    fn use_device_menu(
        &self,
        host: &mut dyn ServerHost,
        player: mod_api::PlayerRef,
        level: mod_api::LevelRef,
        pos: [i32; 3],
        id: Option<&str>,
    ) -> bool {
        match id {
            Some("GPS_CONTROL_PANEL") => {
                self.gps.use_panel(&self.guide, &self.networks, host, player, level, pos)
            }
            Some("GPS_GEO_SCANNER") => {
                self.guide.refuses_activation(host, player, geology::GPS_GEO_SCANNER.id())
                    || network_runtime::open_scanner(
                        &self.guide, &self.networks, host, player, level, pos, false, &self.rolls,
                    )
            }
            Some("HOLOGRAM_PROJECTOR") => self.holograms.use_at(&self.guide, host, player, level, pos),
            Some("ELEVATOR_PLATE") => self.elevators.editor(&self.guide, host, player, level, pos),
            _ => false,
        }
    }

    // Paper routes portable inventory items through the same ItemUseHandler
    // for block and air clicks, including players in adventure mode.
    fn use_portable_menu(
        &self,
        host: &mut dyn ServerHost,
        player: mod_api::PlayerRef,
        hand: Hand,
        stack: &mod_api::ItemStack,
        mode: Option<GameMode>,
    ) -> bool {
        if !matches!(mode, Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure)) {
            return false;
        }
        let Some(id) = items::item_id(stack) else { return false };
        if !matches!(id.as_str(), "PORTABLE_CRAFTER" | "PORTABLE_DUSTBIN" | "PORTABLE_TELEPORTER")
            && !backpacks::opens_menu(&id)
        {
            return false;
        }
        // Permission and research gates checked the event stack. Do not start
        // a different operation if another listener has since changed the hand.
        let held = mod_api::ItemPlace::PlayerHand { player: player.uuid(), hand };
        if held.stack(host).as_ref() != Some(stack) {
            return false;
        }
        match id.as_str() {
            "PORTABLE_CRAFTER" => portable_crafter::use_held(host, player, stack),
            "PORTABLE_DUSTBIN" => network_runtime::trash::portable(host, player, hand),
            "PORTABLE_TELEPORTER" => {
                self.transport.use_portable(&self.networks, host, player, hand, &self.guide)
            }
            _ => self.backpacks.use_held(host, player, hand, stack, &self.guide),
        }
    }

    fn use_multi_tool(
        &self,
        host: &mut dyn ServerHost,
        player: mod_api::PlayerRef,
        hand: mod_api::Hand,
        stack: &mod_api::ItemStack,
        block: Option<([i32; 3], [i32; 3])>,
    ) -> bool {
        use multi_tool::Mode;

        if !multi_tool::is_tool(host, stack) {
            return false;
        }
        let Some((mode, charged)) = self.multi_tools.use_held(host, player, hand, stack, &self.guide) else {
            return true;
        };
        // Paper invokes the target's ItemUseHandler with the original tool.
        // Individual handlers still enforce their own checks, including
        // BackpackListener's explicit canUse check on the target backpack.
        let clicked = |host: &dyn ServerHost| {
            let (pos, face) = block?;
            Some((player.level(host)?, pos, face))
        };
        match mode {
            Mode::Crafter => portable_crafter::open(host, player),
            Mode::Eye => magic_eye::shoot(host, player),
            Mode::Water => elemental_staves::extinguish(host, player, &self.guide),
            Mode::Storm => storm_staff::use_multi_tool(host, player, hand, &charged, &self.guide),
            Mode::Dustbin => network_runtime::trash::open_portable(host, player),
            Mode::EnderBackpack => backpacks::open_ender_chest(host, player),
            Mode::SeismicAxe => seismic_axe::use_axe(host, player, hand, &charged, &self.rolls),
            Mode::Seeker => {
                self.ore_tools.point_to_ore(&self.guide, host, player, hand, &charged, &self.rolls);
            }
            Mode::ClimbingPick => {
                if let Some(hit) = block {
                    self.climbing.climb(host, player, (hand, &charged), hit, &self.rolls, &self.guide);
                }
            }
            Mode::Teleposition => self.teleposition_scroll.turn_nearby(host, player),
            Mode::Tome => knowledge_tome::use_multi_tool(host, player, hand, &charged, &self.guide),
            Mode::Backpack { id, .. } => {
                self.backpacks.use_multi_tool(host, player, hand, &charged, id, &self.guide);
            }
            Mode::Rag | Mode::Bandage | Mode::Splint | Mode::Vitamins => {
                medical::use_multi_tool(host, player, hand, &charged, mode.item_id());
            }
            Mode::MagicSugar => {
                snacks::use_multi_tool_sugar(host, player, hand, &charged, block.map(|(pos, _)| pos));
            }
            Mode::Flask => {
                item_clicks::fill_multi_tool_flask(host, player, hand, &charged, block.map(|(pos, _)| pos));
            }
            Mode::ChristmasPresent | Mode::EasterEgg => {
                let target = if mode == Mode::ChristmasPresent {
                    seasonal_gifts::CHRISTMAS_PRESENT
                } else {
                    seasonal_gifts::EASTER_EGG
                };
                seasonal_gifts::open_target(host, player, hand, &charged, block, &self.rolls, target);
            }
            Mode::LumberAxe => {
                if let Some((level, pos, _)) = clicked(host) {
                    lumber_axe::strip_connected(host, player, level, pos);
                }
            }
            Mode::InfernalBonemeal => {
                if let Some((level, pos, _)) = clicked(host) {
                    infernal_bonemeal::grow_wart(host, player, hand, &charged, level, pos);
                }
            }
            Mode::Wind => elemental_staves::use_wind(
                host,
                player,
                &self.guide,
                || self.settings.lock().unwrap().wind_power,
                false,
            ),
            Mode::Grapple if block.is_none() => {
                self.grapple.launch(host, player, hand, &charged);
            }
            Mode::Scanner => {
                if let Some((level, pos, _)) = clicked(host) {
                    let complexity = self.networks.lock().unwrap().gps_complexity(player.uuid());
                    geology::open_scanner(
                        &self.guide, host, player, level, pos, None, complexity, &self.rolls,
                    );
                }
            }
            Mode::Marker => {
                if let Some((level, pos, face)) = clicked(host) {
                    self.gps.prompt_waypoint(&self.guide, host, player, level, pos, face);
                }
            }
            Mode::Teleporter => {
                self.transport.activate_portable(
                    &self.networks, host, player, hand, &charged, &self.guide,
                );
            }
            Mode::TapeMeasure => {
                // Shift-click is already reserved for mode selection.
                if let Some((level, pos, _)) = clicked(host) {
                    tape_measure::measure(&self.guide, host, player, level, pos, &charged);
                }
            }
            Mode::Multimeter => {
                if let Some((level, pos, _)) = clicked(host) {
                    energy_gadgets::show_measurement(&self.guide, host, player, level, pos);
                }
            }
            Mode::GoldPan | Mode::NetherPan => {
                if let Some((level, pos, _)) = clicked(host) {
                    let _permitted = multi_tool::PanUse::new(player, level, pos);
                    let pan = &gold_pan::PANS[usize::from(mode == Mode::NetherPan)];
                    let weights = self.settings.lock().unwrap().pan_weights;
                    pan.use_on(host, player, level, pos, &self.rolls, &weights);
                }
            }
            Mode::Grapple | Mode::Registered { .. } => {}
        }
        true
    }

    fn configure_armor(&self, table: Option<&toml::Table>) {
        let options = table.and_then(|table| table.get("options"));
        let armor = armor_forge::ArmorOptions::read(options);
        self.armor_schedule.lock().unwrap().options = armor;
        self.radiation.configure(
            armor.enabled,
            options,
            table.and_then(|table| table.get("radiation")),
        );
        self.solar_helmet
            .configure(armor, table.and_then(|table| table.get("solar-helmet")));
    }

    fn read_config(&self, config: &ConfigFile, fresh: bool) {
        if config.mod_id != "slimefun" || config.file != "slimefun-server.toml" {
            return;
        }
        let mut settings = self.settings.lock().unwrap();
        if fresh {
            ticker_policy::load(true, None, &mut settings.block_ticker_delay);
            availability::configure(&toml::Table::new());
            self.guide.item_permissions.configure(&toml::Table::new());
            research::policy::configure(None);
            geo_deposits::load_config(true, None);
            player_sync::configure(None);
            *settings = Settings::default();
            self.guide.configure_machine_display(*settings);
            enchantment_machines::configure(&toml::Table::new());
            self.talismans.configure(&toml::Table::new());
            self.configure_armor(None);
            self.climbing.configure(None);
            self.grapple.configure(None);
            self.multi_tools.configure(None);
            self.nether_goo.configure(None);
            self.block_placers.configure(None);
            output_chest::configure(&toml::Table::new());
            self.crucibles.configure(false);
            self.industrial_miners.configure(None);
            self.beheading.configure(None);
            ancient_altar::configure(None);
        }
        let Ok(table) = config.text.parse::<toml::Table>() else {
            return;
        };
        if fresh {
            availability::configure(&table);
            self.guide.item_permissions.configure(&table);
        }
        geo_deposits::load_config(fresh, Some(&table));
        player_sync::configure(table.get("player-sync"));
        output_chest::configure(&table);
        research::policy::configure(table.get("researches"));
        self.guide.configure(table.get("guide"), table.get("researches"));
        self.guide.configure_languages(table.get("options"));
        self.research_ranks.configure(table.get("research-ranks"));
        self.ore_tools.configure(&table);
        self.grapple.configure(table.get("grappling-hook"));
        self.multi_tools.configure(table.get("multi-tool"));
        self.talismans.configure(&table);
        self.teleposition_scroll
            .configure(table.get("scroll-of-dimensional-teleposition"));
        self.explosive_tools.configure(&table);
        self.beheading.configure(table.get("sword-of-beheading"));
        self.configure_armor(Some(&table));
        self.block_placers.configure(
            table
                .get("block-placer")
                .and_then(|section| section.get("unplaceable-blocks"))
                .and_then(toml::Value::as_array)
                .and_then(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.as_str().map(str::to_owned))
                        .collect()
                }),
        );
        self.transport.configure(&table);
        self.industrial_miners.configure(Some(&table));
        settings.book_binder = book_binder::Rules::read_config(&table);
        settings.wind_power = elemental_staves::wind_power(table.get("wind-staff"));
        settings.jerky_saturation.read_config(table.get("items"));
        settings.pan_weights.read_config(table.get("items"));
        enchantment_machines::configure(&table);
        settings.infused = infused::Settings::read_config(&table);
        settings.android_generators = android_mining::GeneratorMode::read(table.get("miner-android"));
        if let Some(value) = table
            .get("reinforced-spawner")
            .and_then(|section| section.get("allow-spawn-eggs"))
            .and_then(toml::Value::as_bool)
        {
            self.spawners.configure(value);
        }
        if let Some(chance) = table
            .get("blade-of-vampires")
            .and_then(|section| section.get("chance"))
            .and_then(toml::Value::as_integer)
            .filter(|chance| (0..=100).contains(chance))
        {
            self.magic_weapons.configure(chance as u8);
        }
        self.magic_weapons.configure_blast(
            table
                .get("explosive-bow")
                .and_then(|section| section.get("explosion-range"))
                .and_then(toml::Value::as_integer)
                .and_then(|range| i32::try_from(range).ok()),
        );
        ancient_altar::configure(
            table
                .get("ancient-altar")
                .and_then(|section| section.get("step-delay"))
                .and_then(toml::Value::as_integer)
                .and_then(|delay| i32::try_from(delay).ok())
                .filter(|&delay| delay >= 0),
        );
        if let Some(range) = table
            .get("produce-collector")
            .and_then(|section| section.get("range"))
            .and_then(toml::Value::as_integer)
            .filter(|range| (1..=32).contains(range))
        {
            settings.produce_collector_range = range as u8;
        }
        if let Some(value) = table
            .get("crucible-allow-water-in-nether")
            .and_then(toml::Value::as_bool)
        {
            self.crucibles.configure(value);
        }
        if let Some(value) = table.get("double-ores").and_then(toml::Value::as_bool) {
            settings.double_ores = value;
        }
        if let Some(value) = table
            .get("legacy-ore-washer")
            .and_then(toml::Value::as_bool)
        {
            settings.legacy_ore_washer = value;
        }
        if let Some(value) = table
            .get("legacy-ore-grinder")
            .and_then(toml::Value::as_bool)
        {
            settings.legacy_ore_grinder = value;
        }
        if let Some(value) = table
            .get("legacy-dust-washer")
            .and_then(toml::Value::as_bool)
        {
            settings.legacy_dust_washer = value;
        }
        if let Some(values) = table
            .get("electric-gold-pan-override-output-limit")
            .and_then(toml::Value::as_array)
            && let [first, second, third] = values.as_slice()
            && let (Some(first), Some(second), Some(third)) =
                (first.as_bool(), second.as_bool(), third.as_bool())
        {
            settings.gold_pan_override_output_limit = [first, second, third];
        }
        if let Some(values) = table
            .get("freezer-use-vanilla-ratios")
            .and_then(toml::Value::as_array)
            && let [first, second, third] = values.as_slice()
            && let (Some(first), Some(second), Some(third)) =
                (first.as_bool(), second.as_bool(), third.as_bool())
        {
            settings.freezer_use_vanilla_ratios = [first, second, third];
        }
        if let Some(value) = table
            .get("fire-breaking-chance")
            .and_then(toml::Value::as_integer)
            && let Ok(value @ 0..=100) = u32::try_from(value)
        {
            settings.fire_breaking_chance = value;
        }
        if let Some(value) = table.get("drop-from-golems").and_then(toml::Value::as_bool) {
            settings.drop_from_golems = value;
        }
        settings.drop_excess_command_items = table
            .get("options")
            .and_then(|section| section.get("drop-excess-sf-give-items"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        settings.drop_block_creative = block_drops::drop_block_creative(table.get("options"));
        if let Some(value) = table
            .get("golem-drop-chance")
            .and_then(toml::Value::as_integer)
            && let Ok(value @ 0..=100) = u32::try_from(value)
        {
            settings.golem_drop_chance = value;
        }
        ticker_policy::load(fresh, table.get("URID"), &mut settings.block_ticker_delay);
        settings.solar_night_in_other_dimensions = table
            .get("solar-generator-4")
            .and_then(|section| section.get("other-dimensions-use-night-energy"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        self.climbing
            .configure(table.get("climbing-pick").and_then(toml::Value::as_table));
        self.nether_goo.configure(
            table
                .get("strange-nether-goo")
                .and_then(toml::Value::as_table),
        );
        settings.update_networks(table.get("networks"));
        self.guide.configure_machine_display(*settings);
    }
}

#[mod_api::horizon_mod]
impl Hooks for Slimefun {
    fn creative_block_pick(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::CreativeBlockPickEvent,
    ) -> Option<mod_api::ItemStack> {
        creative_pick::pick(host, event)
    }

    fn merchant_slot_click_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::MerchantSlotClickPreEvent<'_>,
    ) -> Flow {
        if player_sync::acting_blocked(host) {
            return Flow::Cancel;
        }
        if event.hotbar_swap {
            return Flow::Cancel;
        }
        if !event.item.is_some_and(guide::blocks_villager_trade) {
            return Flow::Continue;
        }
        if let Some(player) = host.players().acting_player() {
            let language = self.guide.player_language(host, player);
            let message = self
                .guide
                .prefixed_message(language.command_message("villagers.no-trading"));
            let _ = player.tell(host, message);
        }
        Flow::Cancel
    }

    fn register(&self, registrar: &mut dyn mod_api::Registrar, context: &mod_api::RegistrationContext) {
        lifeskills::register(context);
        self.versions.register(context);
        registrar.register_command_argument("debug_case", developer_commands::DebugCaseArgument);
        let dispenser = registrar.item_key("minecraft:dispenser");
        registrar.item_part(dispenser, block_placer::Placement);
        let chest = registrar.item_key("minecraft:chest");
        registrar.item_part(chest, output_chest::ChestPlacement);
        inventory_destruction::register(registrar);
        self.block_harvest.register(registrar);
        for id in network_runtime::PLACEMENT_CARRIERS
            .iter()
            .copied()
            .chain(network_runtime::PLAIN_CARRIERS.iter().copied())
        {
            let key = registrar.item_key(id);
            registrar.item_part(
                key,
                network_runtime::NetworkPlacement {
                    networks: self.networks.clone(),
                    guide: self.guide.clone(),
                },
            );
        }
        let skull = registrar.item_key("minecraft:player_head");
        registrar.item_part(skull, food_machines::Placement);
        network_runtime::register_cargo(registrar);
        gps_transport::register(registrar);
        android_machine::register(registrar);
        android_mining::register(registrar);
        crucible::register(registrar);
        industrial_miner::register(registrar);
        factory::register(registrar);
        backpacks::register(registrar);
        ancient_altar::register(registrar);
        villager_rune::register(registrar);
        self.spawners.register(registrar);
        self.magic_weapons.register(registrar);
        rainbow::register(registrar);
        hologram_projector::register(registrar);
        auto_crafter::register(registrar);
        self.universal.register(registrar);
        talismans::register(registrar);
        block_events::register(registrar, self.block_event_placements.clone());
    }

    fn register_configs(&self, _: HostSide<'_>, event: &mut RegisterConfigsEvent<'_>) {
        event.configs.push(Config::new(
            "slimefun",
            ConfigKind::Server,
            &format!("{}{}{}{}{}{}{}{}{}{}{}",
            "double-ores = true\ncrucible-allow-water-in-nether = false\nlegacy-ore-washer = false\nlegacy-dust-washer = false\nlegacy-ore-grinder = true\nelectric-gold-pan-override-output-limit = [false, false, false]\nfreezer-use-vanilla-ratios = [false, false, false]\nfire-breaking-chance = 34\noutput-chest-enabled = true\ndrop-from-golems = true\ngolem-drop-chance = 75\n\n[options]\nenable-armor-effects = true\narmor-update-interval = 10\nrainbow-armor-update-interval = 3\nenable-radiation = true\nradiation-update-interval = 1\nradiation-grace-period = 15\nlanguage = \"en\"\nchat-prefix = \"&a&lSlimefun 5&7> \"\nenable-translations = true\nauto-detect-language = true\ndrop-excess-sf-give-items = false\ndrop-block-creative = true\n\n[guide]\nshow-vanilla-recipes = true\nreceive-on-first-join = true\nshow-hidden-item-groups-in-search = false\n\n[researches]\nenable-researching = true\nfree-in-creative-mode = true\nenable-fireworks = true\ndisable-learning-animation = false\n\n[URID]\nenable-tickers = true\ncustom-ticker-delay = 10\n\n[networks]\nmax-size = 200\nenable-visualizer = true\ncargo-ticker-delay = 0\ndelete-excess-items = false\n\n[wind-staff]\npower = 4\n\n[book-binder]\nbypass-vanilla-max-level = false\nhas-custom-max-level = false\ncustom-max-level = 15\n\n[solar-generator-4]\nother-dimensions-use-night-energy = false\n\n[portable-teleporter]\nteleportation-cost = 10\n\n[produce-collector]\nrange = 2\n\n[pickaxe-of-vein-mining]\nmax-blocks = 16\n\n[pickaxe-of-the-seeker]\nmax-range = 5\n\n[blade-of-vampires]\nchance = 45\n\n[reinforced-spawner]\nallow-spawn-eggs = true\n\n[ancient-altar]\nstep-delay = 8\n\n[miner-android]\nreduced-block-updates = true\ntrigger-event-for-generators = false\n\n[industrial-miner]\ncan-mine-ancient-debris = false\ncan-mine-deepslate-ores = true\n\n[advanced-industrial-miner]\ncan-mine-ancient-debris = false\ncan-mine-deepslate-ores = true\n",
                backpacks::DEFAULT_CONFIG,
                enchantment_machines::default_config(),
                beheading::DEFAULT_CONFIG,
                explosive_tools::DEFAULT_CONFIG,
                climbing_pick::DEFAULT_CONFIG,
                teleposition_scroll::DEFAULT_CONFIG,
                nether_goo::DEFAULT_CONFIG,
                talismans::DEFAULT_CONFIG,
                thermal_machines::JERKY_CONFIG,
                grappling_hook::DEFAULT_CONFIG,
            ),
        ));
    }

    fn permission_gather_server_nodes(
        &self,
        _: &dyn ServerHost,
        event: &mut mod_api::PermissionGatherServerNodesEvent<'_>,
    ) {
        self.guide.item_permissions.register(event.nodes);
    }

    fn config_loading(&self, _: HostSide<'_>, event: &mut ConfigLoadingEvent<'_>) {
        self.read_config(event.config, true);
    }

    fn config_reloading(&self, host: HostSide<'_>, event: &mut ConfigReloadingEvent<'_>) {
        let was_strict = player_sync::strict();
        self.read_config(event.config, false);
        if !was_strict && player_sync::strict() && let HostSide::Server(host) = host {
            player_sync::recheck_online(host);
        }
    }

    #[listener(priority = -100, receive_cancelled)]
    fn break_block(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::BreakBlockEvent<'_>,
    ) -> Flow {
        if !event.cancelled
            && let Some(level) = host.level(host.dimension())
            && let Some(contents) = protected_at(host, level, event.pos, Drops::BlockLoot)
        {
            if let Some(player) = host.players().acting_player() {
                let chinese = self.guide.player_language(host, player) == guide::Language::CHINESE;
                let message = match (contents, chinese) {
                    (Protected::Pedestal, true) => {
                        "基座上的祭品无法读取。请先恢复对应的物品或备份数据，再拆除基座。"
                    }
                    (Protected::Pedestal, false) => {
                        "Unreadable offering. Restore the missing item or saved data before breaking this pedestal."
                    }
                    (Protected::Cargo, true) => {
                        "货运节点有无法读取的过滤物品。请先恢复对应的物品或备份数据，再拆除节点。"
                    }
                    (Protected::Cargo, false) => {
                        "Unreadable cargo filter. Restore the missing item or saved data before breaking this node."
                    }
                    (Protected::Machine, true) => {
                        "机器库存有无法读取的物品。请先恢复对应的物品或备份数据，再拆除机器。"
                    }
                    (Protected::Machine, false) => {
                        "Unreadable machine inventory. Restore the missing item or saved data before breaking this machine."
                    }
                };
                let _ = player.tell(host, Text::literal(message));
            }
            return Flow::Cancel;
        }
        let Some(player) = host.players().acting_player() else {
            return Flow::Continue;
        };
        if player_sync::blocked(host, player.uuid()) {
            return Flow::Cancel;
        }
        let Some(level) = player.entity().level(host) else {
            return Flow::Continue;
        };
        if !event.cancelled {
            let placed = block_events::placed_id(host, level, event.pos);
            let hand = mod_api::ItemPlace::PlayerHand {
                player: player.uuid(),
                hand: Hand::Main,
            };
            let held = hand.stack(host);
            if let Some(id) = placed
                && block_events::break_action(host, player, event.pos, event.state, id, held.as_ref())
                    == Flow::Cancel
            {
                return Flow::Cancel;
            }
            if held
                .as_ref()
                .is_some_and(|stack| self.guide.refuses_stack_use(host, player, stack))
            {
                return Flow::Cancel;
            }
        }
        self.talismans.caveman(host, player, level, event.state, &self.rolls);
        if event.cancelled {
            return Flow::Continue;
        }
        if !multi_tool::is_pan_break(player, level, event.pos)
            && multi_tool::main_hand_has_tool(host, player)
        {
            multi_tool::refuse_shears(host, player, &self.guide);
            return Flow::Cancel;
        }
        if let Some(android) = android_machine::data(host, level, event.pos)
            && !android_ui::can_manage(host, player, android.owner)
        {
            return Flow::Cancel;
        }
        if lumber_axe::allow_break(host, player) == Flow::Cancel
            || self.spawners.prepare(host, player, level, event) == Flow::Cancel
            || self.ore_tools.on_break(host, player, level, event, &self.rolls) == Flow::Cancel
            || self.explosive_tools.on_break(host, player, level, event, &self.rolls) == Flow::Cancel
        {
            return Flow::Cancel;
        }
        self.smelters_pickaxes.prepare(host, player, level, event, &self.rolls)
    }

    fn player_destroyed_block(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerDestroyedBlockEvent,
    ) {
        self.block_harvest.removed(host, event);
        if let Some(level) = host
            .players()
            .acting_player()
            .and_then(|player| player.level(host))
        {
            let carrier = event.state.block().id(host);
            factory::player_removed_operation(host, level, event.pos, &carrier);
        }
        network_runtime::flush_energy_before_drops(host);
        self.spawners.destroyed(host, event);
        let drop_block_creative = self.settings.lock().unwrap().drop_block_creative;
        self.smelters_pickaxes
            .destroyed(host, event, &self.rolls, drop_block_creative);
        lumber_axe::destroyed(host, event);
    }

    fn player_block_drops_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerBlockDropsPostEvent<'_>,
    ) {
        self.talismans.harvest_drops(
            host, event.player, event.pos, event.state, event.drops, &self.rolls,
        );
    }

    fn living_incoming_damage(
        &self,
        _: &mut dyn mod_api::LevelRandomHost,
        event: &mut mod_api::LivingIncomingDamageEvent<'_>,
    ) -> Flow {
        self.magic_weapons.incoming(event);
        Flow::Continue
    }

    fn living_damage_post(
        &self,
        _: &mut dyn mod_api::LevelRandomHost,
        event: &mut mod_api::LivingDamagePostEvent<'_>,
    ) {
        self.magic_weapons.post(event);
    }

    fn entity_shoot_bow(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityShootBowEvent<'_>,
    ) {
        self.magic_weapons
            .shot(host, event, &self.guide.item_permissions);
    }

    fn hears_projectile_impacts(&self, _: &dyn mod_api::Host, event: &mut mod_api::HearsProjectileImpactsEvent) {
        event.hears = true;
    }

    fn projectile_impact(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ProjectileImpactEvent<'_>,
    ) -> Flow {
        self.magic_weapons.impact(host, event);
        self.grapple.impact(host, event);
        Flow::Continue
    }

    fn arrow_contact_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ArrowContactPostEvent<'_>,
    ) {
        self.grapple.contact(host, event);
        self.magic_weapons.contact(host, event);
    }

    fn arrow_hit_armor_stand_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ArrowHitArmorStandPostEvent<'_>,
    ) {
        self.magic_weapons.armor_stand_hit(host, event);
    }

    fn entity_join_level(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if grappling_hook::expired_saved_entity(host, event) {
            Flow::Cancel
        } else {
            self.pedestal_pickups.joined(host, event);
            hologram_projector::protect_loaded_projection(host, event);
            Flow::Continue
        }
    }

    fn player_leash_change_pre(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::PlayerLeashChangePreEvent<'_>,
    ) -> Flow {
        if !player_sync::admitted(host, event.player)
            || (event.attach && grappling_hook::main_hand_has_hook(host, event.player))
        {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn entity_leave_level(&self, _: &mut dyn ServerHost, event: &mut mod_api::EntityLeaveLevelEvent<'_>) {
        self.pedestal_pickups.departed(event);
        self.magic_weapons.departed(event.entity);
    }

    fn block_drops(&self, level: &dyn LevelHost, event: &mut BlockDropsEvent<'_>) -> Flow {
        let shell = if self.explosive_tools.creative_sweep(event.breaker) {
            if self.settings.lock().unwrap().drop_block_creative {
                block_drops::Shell::Create
            } else {
                block_drops::Shell::Remove
            }
        } else {
            block_drops::Shell::Existing
        };
        block_drops::restore_drops(level, event, shell);
        self.smelters_pickaxes.drop_items(event);
        self.spawners.suppress_base_drops(level, event);
        Flow::Continue
    }

    fn creative_block_drops(
        &self,
        level: &dyn LevelHost,
        event: &mut mod_api::CreativeBlockDropsEvent<'_>,
    ) -> Flow {
        let drop_block_creative = self.settings.lock().unwrap().drop_block_creative;
        let shell = if drop_block_creative {
            block_drops::Shell::Create
        } else {
            block_drops::Shell::Omit
        };
        let mut drops = BlockDropsEvent {
            dimension: event.dimension.clone(),
            pos: event.pos,
            state: event.state,
            breaker: event.breaker,
            breaker_entity: event.breaker_entity,
            block_entity: event.block_entity,
            tool: event.tool,
            drops: event.drops,
            experience: event.experience,
            cancelled: event.cancelled,
        };
        block_drops::restore_drops(level, &mut drops, shell);
        if drop_block_creative {
            self.smelters_pickaxes.drop_items(&mut drops);
        }
        Flow::Continue
    }

    fn block_changed(&self, level: &dyn LevelHost, event: &mut mod_api::BlockChangedEvent) {
        factory::observe_removed_machine(level, event);
        network_runtime::observe_energy_removal(level, event);
        network_runtime::observe_saved_network_change(&self.networks, level, event);
        network_runtime::observe_plain_change(level, event);
        self.crucibles.anchor_changed(level, event);
        hologram_projector::observe_change(level, event);
        rainbow::placed::changed(level, event);
        network_runtime::observe_gps_change(&self.networks, level, event);
    }

    #[listener(priority = -100)]
    fn entity_interact(
        &self,
        host: HostSide<'_>,
        event: &mut mod_api::EntityInteractEvent<'_>,
    ) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else {
            return None;
        };
        if player_sync::acting_blocked(host) {
            return Some(InteractionResult::Consume);
        }
        if let Some(stack) = event.stack
            && let Some(player) = host.players().acting_player()
            && (self.guide.refuses_stack_use(host, player, stack)
                || gold_pan::held(host, stack).is_some_and(|pan| !pan.allows_entity_use(host, player, event.kind)))
        {
            return Some(InteractionResult::Consume);
        }
        // Paper's IronGolemListener checks the clicked hand before vanilla
        // can consume the ingot. Consume also stops the entity's own handler.
        if event.kind == "minecraft:iron_golem"
            && event.stack.is_some_and(|stack| {
                stack.item().id(host) == "minecraft:iron_ingot"
                    && guide::blocks_vanilla_station(stack)
            })
        {
            if let Some(player) = host.players().acting_player() {
                self.guide.tell_use_message(host, player, "no-iron-golem-heal");
            }
            return Some(InteractionResult::Consume);
        }
        if let Some(result) = nether_goo::interact(&self.guide, host, event)
            .or_else(|| zombie_pills::interact(host, event))
            .or_else(|| villager_rune::interact(host, event, &self.rolls))
        {
            return Some(result);
        }
        if matches!(event.kind, "minecraft:sheep" | "minecraft:snow_golem" | "minecraft:mooshroom")
            && event.stack.is_some_and(|stack| multi_tool::is_tool(host, stack))
            && let Some(player) = host.players().acting_player()
        {
            multi_tool::refuse_shears(host, player, &self.guide);
            return Some(InteractionResult::Consume);
        }
        (matches!(event.kind, "minecraft:cow" | "minecraft:mooshroom")
            && event.stack.is_some_and(|held| jet_boots::STEEL_THRUSTER.matches(host, held)))
            .then_some(InteractionResult::Consume)
    }

    fn item_picked_up(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ItemPickedUpEvent<'_>,
    ) {
        if event
            .item
            .stack(host)
            .as_ref()
            .is_some_and(ancient_altar::is_paper_probe)
        {
            *event.can_pickup = TriState::False;
        }
    }

    fn hopper_pickup_item_pre(
        &self,
        _: &dyn LevelHost,
        event: &mut mod_api::HopperPickupItemPreEvent<'_>,
    ) -> Flow {
        if self.pedestal_pickups.protects(event) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn piglin_pickup_pre(
        &self,
        _: &dyn mod_api::Host,
        event: &mut mod_api::PiglinPickupPreEvent<'_>,
    ) -> Flow {
        if nether_goo::is_stock_item(event.stack) || ancient_altar::is_paper_probe(event.stack) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn piglin_throw_item(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::PiglinThrowItemEvent<'_>,
    ) -> Option<mod_api::ItemStack> {
        self.nether_goo
            .replace_piglin_drop(host, event.piglin, &self.rolls)
    }

    #[listener(priority = -100, receive_cancelled)]
    fn entity_place(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityPlaceEvent,
    ) -> Flow {
        let Some(player) = host.players().acting_player() else {
            return Flow::Continue;
        };
        if player_sync::blocked(host, player.uuid()) {
            return Flow::Cancel;
        }
        if event.cancelled {
            return self
                .block_event_placements
                .finish(host, event, player, &self.guide);
        }
        let Some(level) = player.entity().level(host) else {
            return Flow::Continue;
        };
        let denied = match &event.placement {
            mod_api::Placement::Multi(blocks) => blocks
                .iter()
                .any(|block| ancient_altar::denies_placement(host, level, block.pos)),
            _ => ancient_altar::denies_placement(host, level, event.pos),
        };
        if denied {
            self.block_event_placements.forget(player.uuid());
            let _ = player.tell(
                host,
                Text::literal("You cannot place blocks on an Ancient Pedestal."),
            );
            Flow::Cancel
        } else {
            self.block_event_placements
                .finish(host, event, player, &self.guide)
        }
    }

    fn dispenser_selected(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::DispenserSelectedEvent<'_>,
    ) -> Flow {
        self.block_placers.selected(host, event)
    }

    fn block_dispense_pre(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::BlockDispensePreEvent<'_>,
    ) -> Flow {
        if host.level(event.dimension).is_some_and(|level| {
            ancient_altar::is_pedestal(host, level, event.pos)
                || android_machine::blocks_interface_dispense(host, level, event.pos)
        }) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn inventory_move_item(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::InventoryMoveItemEvent<'_>,
    ) -> Flow {
        if host.level(host.dimension()).is_some_and(|level| {
            [event.source, event.destination]
                .into_iter()
                .any(|pos| ancient_altar::is_pedestal(host, level, pos))
                || (!network_runtime::cargo_item_move(level, event.source, event.destination, event.item)
                    && factory::blocks_hopper_input(host, level, event.source, event.destination))
        }) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn inventory_stack_move(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::InventoryStackMoveEvent<'_>,
    ) -> Flow {
        if host.level(event.dimension).is_some_and(|level| {
            !network_runtime::cargo_stack_move(level, event.source, event.destination, event.stack)
                && guide::blocks_vanilla_station(event.stack)
                && level
                    .block(host, event.destination)
                    .is_some_and(|block| block.id(host) == "minecraft:brewing_stand")
        }) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn brewing_stand_click(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::BrewingStandClickEvent<'_>,
    ) -> Flow {
        if event.player.is_some_and(|owner| !player_sync::admitted(host, owner)) {
            return Flow::Cancel;
        }
        if event.hotbar_swap {
            return Flow::Cancel;
        }
        let offered = if event.player_slot {
            event.clicked
        } else {
            event.carried
        };
        if offered.is_some_and(guide::blocks_vanilla_station) {
            let language = event.player.and_then(|uuid| host.player(uuid))
                .map(|player| self.guide.player_language(host, player))
                .unwrap_or(guide::Language::ENGLISH);
            *event.notice = Some(self.guide.prefixed_message(language.command_message("brewing_stand.not-working")));
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn block_spread(
        &self,
        level: &dyn LevelHost,
        event: &mut mod_api::BlockSpreadEvent<'_>,
    ) -> Flow {
        let pos = [event.to.x, event.to.y, event.to.z];
        if network_runtime::protect_fluid_flow(level, event.kind, &event.dimension, pos) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn bucket_empty(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::BucketEmptyEvent<'_>,
    ) -> Flow {
        if player_sync::blocked(host, event.player) {
            return Flow::Cancel;
        }
        let Some(level) = host
            .player(event.player)
            .and_then(|player| player.level(host))
        else {
            return Flow::Continue;
        };
        if network_runtime::has_slimefun_block(host, level, event.pos) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn piston_pre(&self, level: &dyn LevelHost, event: &mut mod_api::PistonPreEvent<'_>) -> Flow {
        if network_runtime::protect_piston(level, event) || hologram_projector::piston_protected(level, event) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn firework_damage_pre(
        &self,
        _: &mut dyn ServerHost,
        event: &mut mod_api::FireworkDamagePreEvent<'_>,
    ) -> Flow {
        if guide::prevent_research_firework_damage(event.item) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn mob_death_bonus_drops(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::MobDeathBonusDropsEvent<'_>,
    ) {
        self.talismans.hunter_drops(host, event, &self.rolls);
    }

    fn living_drops(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::LivingDropsEvent<'_>,
    ) -> Flow {
        let settings = *self.settings.lock().unwrap();
        circuits::add_golem_drop(
            host,
            event,
            settings,
            &self.rolls,
            &self.guide.item_permissions,
        );
        self.beheading
            .drop_head(host, event, &self.rolls, &self.guide.item_permissions);
        Flow::Continue
    }

    fn living_destroy_block(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::LivingDestroyBlockEvent<'_>,
    ) -> Flow {
        let drops = match event.kind {
            "minecraft:wither" | "minecraft:wither_skull" => Drops::ManualReturn,
            _ => Drops::NoReturn,
        };
        if let Some(level) = host.level(host.dimension())
            && (protected_at(host, level, event.pos, drops).is_some()
                || (event.kind == "minecraft:wither"
                    && network_runtime::blast_resistant_at(host, level, event.pos, true)))
        {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn explosion_detonate(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ExplosionDetonateEvent<'_>,
    ) {
        if let Some(level) = host.level(event.dimension) {
            event
                .blocks
                .retain(|pos| !network_runtime::blast_resistant_at(host, level, *pos, false));
        }
    }

    // The final block list also covers dragon impacts and explicitly listed
    // block explosions that do not run the initial detonation hook.
    #[listener(priority = -100)]
    fn explosion_blocks(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ExplosionBlocksEvent<'_>,
    ) -> Flow {
        if let Some(level) = host.level(event.dimension) {
            // Dragon wall collisions set blocks to air directly after this
            // event. Recheck the final list in case a listener added a block.
            let drops = if event.entity_source && event.source_id == "minecraft:ender_dragon" {
                Drops::NoReturn
            } else {
                Drops::ManualReturn
            };
            event
                .blocks
                .retain(|&pos| protected_at(host, level, pos, drops).is_none());
        }
        Flow::Continue
    }

    #[listener(priority = -100)]
    fn wind_burst(&self, host: &mut dyn ServerHost, event: &mut mod_api::WindBurstEvent<'_>) {
        let Some(level) = host.level(event.dimension) else {
            return;
        };
        // Protection listeners have already filtered the burst's terrain batch.
        // Paper's explosion listener removes marked inventory blocks from the trigger list.
        event.blocks.retain(|&pos| {
            !(network_runtime::blast_resistant_at(host, level, pos, false)
                || protected_at(host, level, pos, Drops::ManualReturn).is_some()
                || inventory_destruction::break_without_shell(host, level, pos)
                || ancient_altar::break_marked_device(host, level, pos)
                || factory::break_marked_machine(host, level, pos))
        });
    }

    fn register_commands(&self, _: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.extend([
            Command::new("slimefun"),
            Command::new("sf"),
            Command::new("slimefun help"),
            Command::new("sf help"),
            Command::new("slimefun debug [test:slimefun:debug_case]"),
            Command::new("sf debug [test:slimefun:debug_case]"),
            Command::new("slimefun debug_fish"),
            Command::new("sf debug_fish"),
            Command::new("slimefun guide"),
            Command::new("sf guide"),
            Command::new("slimefun open_guide"),
            Command::new("sf open_guide"),
            Command::new("slimefun cheat"),
            Command::new("sf cheat"),
            Command::new("sf dashboard_guide"),
            Command::op("sf life_menu <target:player>", 4),
            Command::new("slimefun search [query:text]"),
            Command::new("sf search [query:text]"),
            Command::new("slimefun status"),
            Command::new("sf status"),
            Command::new("slimefun charge"),
            Command::new("sf charge"),
            Command::new("slimefun give [target:word] [item:word] [amount:word]"),
            Command::new("sf give [target:word] [item:word] [amount:word]"),
            Command::new("slimefun stats"),
            Command::new("sf stats"),
            Command::new("slimefun stats <target:word>"),
            Command::new("sf stats <target:word>"),
            Command::new("slimefun versions"),
            Command::new("sf versions"),
            Command::new("slimefun settings"),
            Command::new("sf settings"),
            Command::new("slimefun teleporter [target:word]"),
            Command::new("sf teleporter [target:word]"),
            Command::new("slimefun timings [flags:text]"),
            Command::new("sf timings [flags:text]"),
            Command::new("slimefun recipe <item:text>"),
            Command::new("sf recipe <item:text>"),
            Command::new("slimefun research [key:word] [operation:text]"),
            Command::new("sf research [key:word] [operation:text]"),
            Command::new("slimefun restore-backpack"),
            Command::new("sf restore-backpack"),
            Command::new("slimefun backpack [owner:word] [id:word]"),
            Command::new("sf backpack [owner:word] [id:word]"),
            Command::op("slimefun storage", 2),
            Command::op("sf storage", 2),
            Command::op("slimefun storage restore-universal <preset:text>", 2),
            Command::op("sf storage restore-universal <preset:text>", 2),
            Command::op("slimefun storage open-universal <preset:text>", 2),
            Command::op("sf storage open-universal <preset:text>", 2),
            Command::op(
                "slimefun storage inspect <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "sf storage inspect <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "slimefun storage restore-output <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "sf storage restore-output <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "slimefun storage restore-network <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "sf storage restore-network <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "slimefun storage restore-projector <dimension:dimension> <pos:block_pos> <stand:word>",
                2,
            ),
            Command::op(
                "sf storage restore-projector <dimension:dimension> <pos:block_pos> <stand:word>",
                2,
            ),
            Command::op(
                "slimefun storage restore-placed-product <dimension:dimension> <pos:block_pos> <product:word>",
                2,
            ),
            Command::op(
                "sf storage restore-placed-product <dimension:dimension> <pos:block_pos> <product:word>",
                2,
            ),
            Command::op(
                "slimefun storage restore-inventory <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "sf storage restore-inventory <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "slimefun storage restore-chunk <dimension:dimension> <pos:block_pos> [offset:integer]",
                2,
            ),
            Command::op(
                "sf storage restore-chunk <dimension:dimension> <pos:block_pos> [offset:integer]",
                2,
            ),
            Command::op(
                "slimefun storage restore-geo <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "sf storage restore-geo <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "slimefun storage restore-oil <dimension:dimension> <pos:block_pos>",
                2,
            ),
            Command::op(
                "sf storage restore-oil <dimension:dimension> <pos:block_pos>",
                2,
            ),

        ]);
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let mut path = event.command.literals.iter().map(String::as_str);
        if !matches!(path.next(), Some("slimefun" | "sf")) {
            return Flow::Continue;
        }
        if let CommandSource::Player { player, .. } = *event.source
            && player_sync::blocked(host, player.uuid())
        {
            let _ = host.commands().feedback(Text::literal(player_sync::NOT_READY));
            return Flow::Cancel;
        }
        let action = path.next();
        // Only the command requires open_guide. Using a physical guide has its own rules.
        let permission = match action {
            Some("guide") => Some(command_permissions::GUIDE),
            Some("open_guide" | "dashboard_guide") => Some(command_permissions::OPEN_GUIDE),
            Some("search") => Some(command_permissions::SEARCH),
            _ => None,
        };
        if let (CommandSource::Player { player, .. }, Some(node)) = (event.source, permission)
            && !command_permissions::allowed(host, *player, node)
        {
            let language = self.guide.command_language(host, event.source);
            self.guide.command_feedback(host, event.source, language.command_message("no-permission"));
            return Flow::Cancel;
        }
        let lines = match action {
            Some("charge") => {
                let language = self.guide.command_language(host, event.source);
                let message = admin_commands::charge(host, event.source, language);
                self.guide.command_feedback(host, event.source, message);
                return Flow::Cancel;
            }
            Some("give") => {
                let drop_excess = self.settings.lock().unwrap().drop_excess_command_items;
                let message = admin_commands::give(
                    &self.guide,
                    host,
                    event.source,
                    event.command,
                    drop_excess,
                );
                self.guide.command_feedback(host, event.source, &message);
                return Flow::Cancel;
            }
            Some("stats" | "research") if !research::policy::enabled() => {
                let language = self.guide.command_language(host, event.source);
                let label = language.command_message("researching-is-disabled");
                self.guide.command_feedback(host, event.source, label);
                return Flow::Cancel;
            }
            Some("stats") => {
                let language = self.guide.command_language(host, event.source);
                match self.research_ranks.stats(host, event.source, event.command, language) {
                    Ok(lines) => {
                        for line in lines {
                            let message = match event.source {
                                CommandSource::Player { .. } => hologram_projector::colored_label(&line),
                                _ => Text::literal(hologram_projector::plain_label(&line)),
                            };
                            let _ = host.commands().feedback(message);
                        }
                    }
                    Err(message) => self.guide.command_feedback(host, event.source, &message),
                }
                return Flow::Cancel;
            }
            Some("timings") => {
                let interval = self.settings.lock().unwrap().block_ticker_delay;
                self.profiler.report(host, event.source, event.command, interval)
            }
            Some(action @ ("versions" | "settings")) => {
                let allowed = match *event.source {
                    CommandSource::Player { player, .. } => command_permissions::allowed(host, player, command_permissions::VERSIONS),
                    _ => event.source.permission().level() > 0,
                };
                if allowed && action == "versions" {
                    self.versions.report(host);
                    return Flow::Cancel;
                }
                if allowed {
                    let settings = *self.settings.lock().unwrap();
                    settings.panel_report()
                } else if matches!(event.source, CommandSource::Player { .. }) {
                    let language = self.guide.command_language(host, event.source);
                    self.guide.command_feedback(
                        host,
                        event.source,
                        language.command_message("no-permission"),
                    );
                    return Flow::Cancel;
                } else {
                    // Keep the console response stable for the panel's installation probe.
                    vec!["你没有权限使用此命令。".into()]
                }
            }
            Some("teleporter") => {
                if let Err(message) =
                    admin_commands::teleporter(&self.guide, host, event.source, event.command, &self.transport)
                {
                    self.guide.command_feedback(host, event.source, &message);
                }
                return Flow::Cancel;
            }
            Some("life_menu") => {
                let (CommandSource::Console { .. }, Some(CommandArgumentValue::Player(target))) =
                    (&*event.source, event.command.argument("target"))
                else {
                    return Flow::Continue;
                };
                self.guide.open(host, *target);
                return Flow::Cancel;
            }
            Some("search") => {
                match (&*event.source, event.command.argument("query")) {
                    (CommandSource::Player { player, .. }, Some(CommandArgumentValue::String(query))) => {
                        self.guide.search(host, *player, query);
                    }
                    (CommandSource::Player { .. }, _) => {
                        let _ = host.commands().feedback(Text::literal("用法：/sf search <关键词>"));
                    }
                    _ => {
                        let _ = host.commands().feedback(Text::literal("只有玩家可以使用此命令。"));
                    }
                }
                return Flow::Cancel;
            }
            Some(action @ ("guide" | "open_guide" | "cheat" | "dashboard_guide")) => {
                if let CommandSource::Player { player, .. } = *event.source {
                    match action {
                        "guide" => guide::give(host, player),
                        "cheat" => self.guide.open_cheat(host, player),
                        "dashboard_guide" => self.guide.open_dashboard(host, player),
                        _ => self.guide.open(host, player),
                    }
                } else if action == "cheat" {
                    let language = self.guide.command_language(host, event.source);
                    let message = format!(
                        "{}{}",
                        self.guide.chat_prefix(),
                        language.command_message("only-players"),
                    );
                    let _ = host.commands().feedback(Text::literal(hologram_projector::plain_label(&message)));
                } else {
                    let _ = host.commands().feedback(Text::literal("只有玩家可以使用此命令。"));
                }
                return Flow::Cancel;
            }
            Some("storage") => storage::command(host, event, path.next(), &self.networks, &self.universal),
            Some("backpack") => {
                let language = self.guide.command_language(host, event.source);
                let message = match *event.source {
                    CommandSource::Player { player, .. } => {
                        let allowed = command_permissions::allowed(
                            host,
                            player,
                            command_permissions::BACKPACK,
                        );
                        if !allowed {
                            language.command_message("no-permission").into()
                        } else if let (
                            Some(CommandArgumentValue::String(owner)),
                            Some(CommandArgumentValue::String(id)),
                        ) = (
                            event.command.argument("owner"),
                            event.command.argument("id"),
                        ) {
                            match backpacks::recover_lost(
                                host, player, allowed, language, owner, id,
                            ) {
                                Ok(()) => language
                                    .command_message("commands.backpack.restored-backpack-given")
                                    .into(),
                                Err(error) => error,
                            }
                        } else {
                            language
                                .command_message("usage")
                                .replace("%usage%", "/sf backpack <Player> <ID>")
                        }
                    }
                    _ => language.command_message("only-players").into(),
                };
                self.guide.command_feedback(host, event.source, &message);
                return Flow::Cancel;
            }
            Some("restore-backpack") => {
                let message = match *event.source {
                    CommandSource::Player { player, .. } => match backpacks::restore_held(
                        host,
                        &backpacks::GlobalBackpacks,
                        player,
                        Hand::Main,
                        event.source.permission(),
                    ) {
                        Ok(backpacks::Restored::Installed) => "Restored the held Paper backpack.".into(),
                        Ok(backpacks::Restored::AlreadyInstalled) => "This Paper backpack is already restored.".into(),
                        Err(error) => error,
                    },
                    _ => "Hold the Paper backpack in your main hand and run this as a player.".into(),
                };
                vec![message]
            }
            Some("status") => {
                let tickers = ticker_policy::Tickers::current();
                vec![format!(
                    "远古工艺 Horizon 移植版｜磨石 {}｜增强型工作台 {}｜矿石粉碎机 {}｜压缩机 {}｜压力舱 {}｜榨汁机 {}｜洗矿机 {} 种矿粉、{} 个配方｜冶炼炉 {} 个配方｜研究 {} 项",
                    GRINDING.len(),
                    crafting().filter(|recipe| availability::recipe_registered(tickers, recipe.output.kind)).count(),
                    CRUSHING.len() + DOUBLING.len(),
                    COMPRESSING.len(),
                    PRESSING.len(),
                    JUICING.len(),
                    WASHER_DUSTS.len(),
                    WASHING.len(),
                    smelting().count() + ALLOY_RECIPES.len(),
                    guide::available_researches(tickers, None).count()
                )]
            },
            Some("recipe") => match event.command.argument("item") {
                Some(CommandArgumentValue::String(item)) => describe_recipe(item, *self.settings.lock().unwrap()),
                _ => return Flow::Continue,
            },
            Some("research") => {
                let Some(CommandArgumentValue::String(id)) = event.command.argument("key") else {
                    research::command::usage(&self.guide, host, event.source);
                    return Flow::Cancel;
                };
                if let Some(CommandArgumentValue::String(operation)) = event.command.argument("operation") {
                    research::command::manage(&self.guide, host, event.source, id, operation);
                    return Flow::Cancel;
                }
                let tickers = ticker_policy::Tickers::current();
                let dimension = host.dimension().to_owned();
                let available = || {
                    guide::available_researches(tickers, Some(&dimension))
                };
                let Some(research) = available().find(|research| research.id.eq_ignore_ascii_case(id)) else {
                    let ids = available().map(|research| research.id).collect::<Vec<_>>().join(", ");
                    let _ = host.commands().feedback(Text::literal(format!("可解锁的研究编号：{ids}")));
                    return Flow::Cancel;
                };
                match *event.source {
                    CommandSource::Player { player, .. } => self.guide.unlock_research(host, player, research).into_iter().collect(),
                    _ => vec!["研究必须由玩家本人解锁。".into()],
                }
            }
            None | Some("help") => {
                let language = self.guide.command_language(host, event.source);
                for line in developer_commands::help(language) {
                    let _ = host.commands().feedback(line);
                }
                return Flow::Cancel;
            }
            Some("debug_fish") => {
                debug_fish::give(host, event.source, &self.guide);
                return Flow::Cancel;
            }
            Some("debug") => {
                let line = developer_commands::diagnostic(host, event, &self.guide);
                let _ = host.commands().feedback(line);
                return Flow::Cancel;
            }
            _ => return Flow::Continue,
        };
        for line in lines {
            let _ = host.commands().feedback(Text::literal(line));
        }
        Flow::Cancel
    }

    #[listener(priority = -100)]
    fn player_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerCommandEvent<'_>,
    ) -> Flow {
        if player_sync::strict()
            && player_sync::command(event.command)
            && player_sync::blocked(host, event.player)
        {
            event.replies.push(Text::literal(player_sync::NOT_READY));
            return Flow::Cancel;
        }
        if !event.command.eq_ignore_ascii_case("help slimefun") {
            return Flow::Continue;
        }
        let Some(player) = host.player(event.player) else {
            return Flow::Continue;
        };
        let language = self.guide.player_language(host, player);
        event.replies.extend(developer_commands::help(language));
        Flow::Cancel
    }

    #[listener(priority = -100)]
    fn left_click_block(&self, host: &mut dyn ServerHost, event: &mut mod_api::LeftClickBlockEvent) -> Flow {
        if player_sync::acting_blocked(host) {
            return Flow::Cancel;
        }
        if let Some(player) = host.players().acting_player()
            && debug_fish::left_click(host, player, event.pos, &self.guide)
        {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    // Region/authorization hooks that veto the player's click run first.
    #[listener(priority = -100, receive_cancelled)]
    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        let HostSide::Server(host) = host else {
            return Flow::Continue;
        };
        if player_sync::blocked(host, event.click.player) {
            *event.use_block = TriState::False;
            *event.use_item = TriState::False;
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        self.block_event_placements.forget(event.click.player);
        if let Some(held) = event.click.stack
            && (grappling_hook::GRAPPLING_HOOK.matches(host, held)
                || seismic_axe::SEISMIC_AXE.matches(host, held)
                || multi_tool::is_tool(host, held))
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
        }
        let Some(player) = host.player(event.click.player) else {
            return Flow::Continue;
        };
        let target_level = player.entity().level(host);
        let mut clicked_id = None;
        let mut clicked_material = None;
        if !event
            .click
            .stack
            .is_some_and(|held| debug_fish::DEBUG_FISH.matches(host, held))
        {
            clicked_material = target_level
                .and_then(|level| level.block(host, event.click.pos))
                .map(|block| block.id(host));
            clicked_id = target_level
                .and_then(|level| block_events::placed_id(host, level, event.click.pos));
            let prior = |value| if event.cancelled { TriState::False } else { value };
            let (item, block) = block_events::block_click(
                host,
                event.click,
                clicked_material.as_deref(),
                clicked_id,
                prior(*event.use_item),
                prior(*event.use_block),
            );
            self.block_event_clicks
                .remember(host, event.click, item == TriState::False);
            if !event.cancelled {
                *event.use_item = item;
                *event.use_block = block;
                if item == TriState::False && block == TriState::False {
                    return Flow::Continue;
                }
            }
        }
        if event.cancelled {
            return Flow::Continue;
        }
        if debug_fish::held(host, event.click.hand, event.click.stack) {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, event.click.stack.unwrap());
            if *event.use_item != TriState::False && *event.use_block != TriState::False {
                self.debug_fish.right_click(host, player, event.click, &self.guide, &self.profiler);
            }
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        // SlimefunGuideListener runs at LOWEST, then AutoCrafterListener
        // (#2896) and AncientAltarListener can reserve the click before the
        // held item's own handler. Components still work as recipe samples
        // and pedestal offerings even when they cannot be placed in the world.
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && self.guide.right_click(host, player, event.click.hand, held)
        {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        let mode = player.game_mode(host);
        let survival_or_creative = matches!(mode, Some(GameMode::Survival | GameMode::Creative));
        let interactive = survival_or_creative || mode == Some(GameMode::Adventure);
        let crafter_target = clicked_id.is_some_and(auto_crafter::is_machine)
            && auto_crafter::permits_interaction(mode);
        if let Some(id) = clicked_id
            && *event.use_block != TriState::False
            && event.click.hand == Hand::Main
            && let Some(level) = target_level
        {
            let handled = if crafter_target {
                auto_crafter::use_at(&self.guide, host, player, level, event)
            } else if interactive && ancient_altar::paper_device(id).is_some() {
                let use_item = *event.use_item != TriState::False;
                ancient_altar::use_at(&self.guide, host, player, level, event.click.pos, use_item)
            } else {
                false
            };
            if handled {
                if let Some(held) = event.click.stack {
                    self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
                }
                *event.cancellation_result = InteractionResult::Consume;
                return Flow::Cancel;
            }
        }
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && self.guide.refuses_stack_use(host, player, held)
        {
            *event.use_item = TriState::False;
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
        }
        if *event.use_block != TriState::False
            && *event.use_item != TriState::False
            && matches!(clicked_material.as_deref(), Some("minecraft:cauldron" | "minecraft:water_cauldron"))
            && let Some(held) = event.click.stack
            && item_clicks::protects_armor_color(host, held)
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            self.guide.tell_use_message(host, player, "cauldron.no-discoloring");
            *event.use_block = TriState::False;
            *event.use_item = TriState::False;
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && self.guide.refuses_multiblock_item_use(host, player, held)
        {
            // Paper's NotPlaceable skips Slimefun registration. Once the
            // held item can be used, its material can still place normally.
            *event.use_item = TriState::False;
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
        }
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && items::unplaceable_component(host, held)
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            *event.use_item = TriState::False;
            *event.use_block = TriState::False;
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && let Some(material) = clicked_material.as_deref()
            && item_clicks::cancel_flask_or_cream_use(host, player, event.click.hand, held, Some(material))
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            *event.use_item = TriState::False;
            *event.use_block = TriState::False;
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if *event.use_item != TriState::False
            && let Some(stack) = event.click.stack
            && let Some(pan) = gold_pan::held(host, stack)
            && matches!(player.game_mode(host), Some(GameMode::Survival | GameMode::Creative))
            && let Some(level) = player.level(host)
        {
            if pan.can_use(host, player) {
                let weights = self.settings.lock().unwrap().pan_weights;
                pan.use_on(host, player, level, event.click.pos, &self.rolls, &weights);
                *event.cancellation_result = InteractionResult::Consume;
                return Flow::Cancel;
            }
            *event.use_item = TriState::False;
        }
        if *event.use_item != TriState::False && event.click.stack.is_some_and(|stack| {
            zombie_pills::MAGICAL_ZOMBIE_PILLS.matches(host, stack)
        }) {
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        // Paper lets an unlocked Seismic Axe also perform the normal axe use.
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && seismic_axe::SEISMIC_AXE.matches(host, held)
            && !seismic_axe::activate(host, player, event.click.hand, held, &self.rolls)
        {
            *event.use_item = TriState::False;
        }
        if *event.use_block != TriState::False
            && *event.use_item != TriState::False
            && nether_goo::stop_sign_use(host, player, event)
        {
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        let fertilizer = infernal_bonemeal::use_on(host, player, event);
        if fertilizer == Flow::Cancel {
            return fertilizer;
        }
        if *event.use_item != TriState::False && let Some(held) = event.click.stack {
            if seasonal_gifts::open(
                host,
                player,
                event.click.hand,
                held,
                Some((event.click.pos, event.click.hit.face)),
                &self.rolls,
            ) {
                self.item_clicks
                    .record_block_use(host, event.click.player, event.click.hand, held);
                *event.cancellation_result = InteractionResult::Consume;
                return Flow::Cancel;
            }
            if self.use_multi_tool(
                host, player, event.click.hand, held, Some((event.click.pos, event.click.hit.face)),
            ) {
                *event.cancellation_result = InteractionResult::Consume;
                return Flow::Cancel;
            }
            self.climbing.use_on(host, player, event, &self.rolls, &self.guide);
            if jet_boots::STEEL_THRUSTER.matches(host, held)
                || player.entity().level(host).is_some_and(|level| {
                    self.spawners.prevents_egg_use(host, level, event.click.pos, held)
                })
            {
                *event.cancellation_result = InteractionResult::Fail;
                return Flow::Cancel;
            }
            if self.ore_tools.seek(&self.guide, host, player, event.click.hand, held, &self.rolls)
                || medical::use_supply(host, player, event.click.hand, held)
                || magic_eye::use_held(host, player, held)
                || knowledge_tome::use_held(host, player, event.click.hand, held, &self.guide)
            {
                self.item_clicks
                    .record_block_use(host, event.click.player, event.click.hand, held);
                *event.cancellation_result = InteractionResult::Consume;
                return Flow::Cancel;
            }
            if let Some(cancel) = storm_staff::use_held(host, player, event.click.hand, held, &self.guide) {
                self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
                if cancel {
                    *event.cancellation_result = InteractionResult::Consume;
                    return Flow::Cancel;
                }
            }
            if self.teleposition_scroll.use_held(host, player, held)
                || snacks::use_sugar(host, player, event.click.hand, held, Some(event.click.pos))
                || elemental_staves::use_staff(host, player, held, &self.guide, || {
                    self.settings.lock().unwrap().wind_power
                })
            {
                self.item_clicks
                    .record_block_use(host, event.click.player, event.click.hand, held);
            }
        }
        // Paper runs the held tool's handler before the ordinary machine menu.
        if interactive
            && *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && let Some(level) = target_level
            && energy_gadgets::measure(&self.guide, host, player, level, event.click.pos, held)
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && self.use_portable_menu(host, player, event.click.hand, held, mode)
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if interactive
            && *event.use_item != TriState::False
            && let Some(level) = target_level
            && let Some(held) = event.click.stack
            && let Some(item) = geology::held_scanner_item(host, player, event.click.hand)
            && item.matches(host, held)
        {
            if item == geology::PORTABLE_GEO_SCANNER {
                network_runtime::open_scanner(
                    &self.guide,
                    &self.networks,
                    host,
                    player,
                    level,
                    event.click.pos,
                    true,
                    &self.rolls,
                );
            } else {
                self.gps
                    .start_waypoint(&self.guide, host, player, level, event.click.pos, event.click.hit.face);
            }
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if !interactive {
            return Flow::Continue;
        }
        if survival_or_creative
            && *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && lumber_axe::strip(host, player, held, event.click.pos) == Flow::Cancel
        {
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        if *event.use_item != TriState::False
            && let Some(held) = event.click.stack
            && tape_measure::TAPE_MEASURE.matches(host, held)
            && let Some(level) = target_level
            && tape_measure::use_at(&self.guide, host, player, level, event.click.hand, event.click.pos)
        {
            self.item_clicks.record_block_use(host, event.click.player, event.click.hand, held);
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        let dimension = network_runtime::dimension_name(&event.click.dimension);
        if *event.use_block != TriState::False
            && event.click.hand == Hand::Main
            && let Some(level) = target_level
            && refuses_placed_use(&self.guide, host, player, level, event.click.pos, dimension)
        {
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        let Some(level) = player.entity().level(host) else {
            return Flow::Continue;
        };
        if event.click.hand != Hand::Main || *event.use_block == TriState::False {
            return Flow::Continue;
        }
        if self.composters.use_at(
            &self.guide,
            host,
            player,
            level,
            event.click.pos,
            *event.use_item != TriState::False,
        ) || self.crucibles.use_at(
            &self.guide,
            host,
            player,
            level,
            event.click.pos,
            *event.use_item != TriState::False,
        ) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if self.use_device_menu(host, player, level, event.click.pos, clicked_id) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        // SlimefunItemInteractListener leaves inventory blocks to vanilla when
        // sneaking with an item. Direct block handlers still run in that case.
        let bypass_inventory =
            event.click.stack.is_some() && player.entity().is_shift_key_down(host) == Some(true);
        if !bypass_inventory && self.androids.use_at(&self.guide, host, player, level, event.click.pos) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if factory::open(
            &self.guide,
            host,
            player,
            level,
            event.click.pos,
            event.click.stack,
        ) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if network_runtime::use_node(
            &self.networks, host, player, level, event.click.pos, dimension, &self.guide, bypass_inventory,
        ) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        // Paper's MultiBlockListener also checks structures during sneak-use.
        if self.use_multiblock(host, player, level, event.click.pos, event.click.hit.face) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    #[listener(priority = -100, receive_cancelled)]
    fn right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow {
        let HostSide::Server(host) = host else {
            return Flow::Continue;
        };
        if player_sync::blocked(host, event.click.player) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        let Some(player) = host.player(event.click.player) else {
            return Flow::Continue;
        };
        let continuation = self.block_event_clicks.take(host, event.click);
        let denied = continuation == Some(true)
            || (continuation.is_none()
                && !debug_fish::DEBUG_FISH.matches(host, event.click.stack)
                && block_events::air_click(host, event.click, event.cancelled) == TriState::False);
        if event.cancelled {
            return Flow::Continue;
        }
        if denied {
            *event.cancellation_result = InteractionResult::Pass;
            return Flow::Cancel;
        }
        if debug_fish::held(host, event.click.hand, Some(event.click.stack)) {
            let blocked = self.item_clicks.consume_fallthrough(
                host, event.click.player, event.click.hand, event.click.stack,
            );
            if !blocked {
                debug_fish::in_air(host, player, &self.guide);
            }
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if self.item_clicks.consume_fallthrough(
            host, event.click.player, event.click.hand, event.click.stack,
        ) {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if self.guide.refuses_stack_use(host, player, event.click.stack) {
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        if self.guide.right_click(host, player, event.click.hand, event.click.stack)
            || seasonal_gifts::open(
                host,
                player,
                event.click.hand,
                event.click.stack,
                None,
                &self.rolls,
            )
            || self.use_multi_tool(host, player, event.click.hand, event.click.stack, None)
            || self.grapple.use_held(host, player, event.click.hand, event.click.stack)
            || self.ore_tools.seek(&self.guide, host, player, event.click.hand, event.click.stack, &self.rolls)
            || jet_boots::STEEL_THRUSTER.matches(host, event.click.stack)
            || items::unplaceable_component(host, event.click.stack)
            || item_clicks::cancel_flask_or_cream_use(host, player, event.click.hand, event.click.stack, None)
            || medical::use_supply(host, player, event.click.hand, event.click.stack)
            || magic_eye::use_held(host, player, event.click.stack)
            || knowledge_tome::use_held(
                host, player, event.click.hand, event.click.stack, &self.guide,
            )
            || self.teleposition_scroll.use_held(host, player, event.click.stack)
            || snacks::use_sugar(host, player, event.click.hand, event.click.stack, None)
            || storm_staff::use_held(
                host,
                player,
                event.click.hand,
                event.click.stack,
                &self.guide,
            ) == Some(true)
            || elemental_staves::use_staff(host, player, event.click.stack, &self.guide, || {
                self.settings.lock().unwrap().wind_power
            })
        {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        if seismic_axe::SEISMIC_AXE.matches(host, event.click.stack)
            && !seismic_axe::activate(host, player, event.click.hand, event.click.stack, &self.rolls)
        {
            *event.cancellation_result = InteractionResult::Fail;
            return Flow::Cancel;
        }
        let mode = player.game_mode(host);
        if self.use_portable_menu(host, player, event.click.hand, event.click.stack, mode)
            || (matches!(mode, Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure))
                && tape_measure::in_air(host, player, event.click.stack))
            || (matches!(mode, Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure))
                && geology::held_scanner_item(host, player, event.click.hand)
                    .is_some_and(|item| item.matches(host, event.click.stack)))
        {
            *event.cancellation_result = InteractionResult::Consume;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn player_keep_death_item(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::PlayerKeepDeathItemEvent<'_>,
    ) -> Flow {
        if soulbound_rune::is_bound(host, event.stack) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn item_toss(&self, host: &mut dyn ServerHost, event: &mut mod_api::ItemTossEvent) -> Flow {
        if player_sync::blocked(host, event.player) {
            // Horizon has already deducted the thrown stack at this point.
            let _ = event.item.return_on_cancel(host);
            return Flow::Cancel;
        }
        if self.backpacks.cancel_toss(host, event) {
            return Flow::Cancel;
        }
        self.soulbound_rituals.tossed(host, event, &self.guide);
        Flow::Continue
    }

    fn item_expire(&self, _: &mut dyn ServerHost, event: &mut mod_api::ItemExpireEvent<'_>) {
        ancient_altar::item_expire(event);
    }

    fn player_transfer_profile_capture(
        &self,
        host: &dyn ServerHost,
        event: &mut mod_api::PlayerTransferProfileCaptureEvent<'_>,
    ) {
        if player_sync::blocked(host, event.owner) {
            *event.reply = Some(Err(player_sync::NOT_READY.into()));
            return;
        }
        if self.incomplete_imports.lock().unwrap().contains(&event.owner) {
            *event.reply = Some(Err(research::IMPORT_INCOMPLETE.into()));
            return;
        }
        *event.reply = Some(pm_profile::capture_prepared(
            host,
            event.owner,
            event.id,
            event.schema,
        ));
    }

    fn player_transfer_profile_stage(
        &self,
        host: &dyn ServerHost,
        event: &mut mod_api::PlayerTransferProfileStageEvent<'_>,
    ) {
        *event.reply = Some(pm_profile::stage_received_profile(
            host,
            event.owner,
            event.id,
            event.schema,
            event.candidate,
            event.payload,
        ));
    }

    fn player_login(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerLoginEvent<'_>) -> Flow {
        if player_sync::strict() && !player_sync::expected(host, event.player) {
            *event.reason = Some(Text::literal(player_sync::NOT_READY));
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        if let Some(player) = host.player(event.player) {
            let generation = match player_sync::placed(host, player) {
                Ok(generation) => generation,
                Err(error) => {
                    let _ = player.disconnect(host, Text::literal(error));
                    return;
                }
            };
            developer_commands::log(developer_commands::PLAYER_PROFILE_DATA, || {
                format!("Getting PlayerProfile for {:032x}", player.uuid())
            });
            // Never replay an archive at export time. A failed import is a
            // session condition, not a permanent flag in the player's save.
            self.incomplete_imports.lock().unwrap().insert(event.player);
            let imported = research::import_legacy(host, player)
                && research::import_synchronized_profile(host, player);
            if !imported {
                if generation.is_some() {
                    let _ = player.disconnect(host, Text::literal(player_sync::NOT_READY));
                    return;
                }
                let _ = player.tell(host, Text::literal(research::IMPORT_INCOMPLETE));
            }
            match gps_waypoints::import(host, event.player) {
                Ok(()) if imported => profile_load::loaded(host, player),
                Ok(()) => {}
                Err(_) if generation.is_some() => {
                    let _ = player.disconnect(host, Text::literal(player_sync::NOT_READY));
                    return;
                }
                Err(error) => {
                    let _ = player.tell(host, Text::literal(error));
                }
            }
            if imported {
                if let Err(error) = self.guide.initialize_transferred_guide(host, player) {
                    let _ = player.disconnect(host, Text::literal(error));
                    return;
                }
                if generation.is_some() && !research::sync_guide_already_issued(host, player) {
                    let _ = player.disconnect(host, Text::literal(player_sync::NOT_READY));
                    return;
                }
                self.incomplete_imports.lock().unwrap().remove(&event.player);
            }
            self.guide.logged_in(host, player);
            if let Some(generation) = generation {
                player_sync::ready(player, generation);
            }
            self.anvil_repairs.resume(host, player);
            self.guide.item_permissions.refresh_reactions(host, player);
        }
    }

    fn player_first_join(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerFirstJoinEvent<'_>) {
        if player_sync::strict() || self.incomplete_imports.lock().unwrap().contains(&event.player) {
            // Never issue a second guide before the archive's state is known.
            return;
        }
        let issued = host.player(event.player).is_some_and(|player| {
            research::transferred_guide_managed(host, player)
                || research::sync_guide_already_issued(host, player)
        });
        if !issued {
            self.guide.first_join(host, event.player);
        }
    }

    fn player_logged_out(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerLoggedOutEvent<'_>,
    ) {
        player_sync::forget(event.player);
        self.incomplete_imports.lock().unwrap().remove(&event.player);
        self.guide.item_permissions.forget_reactions(event.player);
        self.item_clicks.logout(event.player);
        self.block_event_clicks.forget(event.player);
        self.block_event_placements.forget(event.player);
        self.grapple.abandon(host, event.player);
        self.jet_boots.forget(host, event.player);
        self.jetpacks.forget(host, event.player);
        self.spawners.forget(event.player);
        self.bee_wings.stop(event.player);
        self.gps.logout(event.player);
        self.guide.logout(event.player);
        self.androids.logout(event.player);
        self.backpacks.logout(event.player);
        network_runtime::trash::logout(host, event.player);
        self.magnets.stop(event.player);
        self.holograms.logout(event.player);
        self.transport.logout(event.player);
        self.elevators.logout(event.player);
    }

    #[listener(priority = -100)]
    fn server_chat(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ServerChatEvent<'_>,
    ) -> Flow {
        use guide::ChatInput;
        let Some(input) = self.guide.take_prompt(event.player) else {
            return Flow::Continue;
        };
        // A reply to a prompt is private even if the player went offline or
        // their cross-server profile stopped being writable in the meantime.
        if player_sync::blocked(host, event.player) {
            return Flow::Cancel;
        }
        let Some(player) = host.player(event.player) else {
            return Flow::Cancel;
        };
        let text = event.raw_text;
        let reply = match input {
            ChatInput::Search(prompt) => {
                self.guide.search_input(host, player, prompt, text);
                None
            }
            ChatInput::Waypoint(location) => {
                gps_waypoints::create(&self.guide, host, player, text, location);
                None
            }
            ChatInput::Upload(upload) => self.androids.take_chat(&self.guide, host, event.player, text, upload),
            ChatInput::Projector(editor) => {
                self.holograms.take_chat(host, &self.guide, player, editor, text)
            }
            ChatInput::Floor(anchor) => {
                self.elevators.chat(&self.guide, host, player, anchor, text)
            }
        };
        if let Some(reply) = reply {
            event.replies.push(reply);
        }
        Flow::Cancel
    }

    #[listener(priority = -100)]
    fn block_trigger_entity_pre(
        &self,
        level: &dyn LevelHost,
        event: &mut mod_api::BlockTriggerEntityPreEvent<'_>,
    ) -> Flow {
        if event.player.is_some_and(player_sync::physical_blocked) {
            return Flow::Cancel;
        }
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if let Some(player) = event.player
            && level
                .block_state(pos)
                .and_then(|state| level.state_block(state))
                == Some("minecraft:stone_pressure_plate")
            && let Some(id) = network_runtime::plate_marker(level, &event.dimension, pos)
        {
            let dimension = network_runtime::dimension_name(&event.dimension);
            match id.as_str() {
                "ELEVATOR_PLATE" => self.elevators.step(dimension, player, pos),
                "GPS_ACTIVATION_DEVICE_SHARED" | "GPS_ACTIVATION_DEVICE_PERSONAL" => {
                    self.transport.step(dimension, player, pos);
                }
                _ => {}
            }
        }
        Flow::Continue
    }

    fn player_changed_dimension(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerChangedDimensionEvent<'_>,
    ) {
        self.guide.item_permissions.forget_reactions(event.player);
        if let Some(player) = host.player(event.player) {
            self.guide.item_permissions.refresh_reactions(host, player);
        }
    }

    fn player_teleport_cause(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerTeleportCauseEvent<'_>,
    ) {
        if event.cause == "ender_pearl" {
            self.guide
                .item_permissions
                .pearl_landed(host, event.player, event.dimension);
        }
    }

    fn player_teleported(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerTeleportedEvent<'_>,
    ) {
        self.transport
            .teleported(&self.guide, host, event.player, event.dimension, event.to);
    }

    fn player_toggle_sneak(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerToggleSneakEvent<'_>) {
        if let Some(player) = host.player(event.player) {
            let infused = self.settings.lock().unwrap().infused;
            self.magnets
                .toggle(host, player, event.sneaking, infused, &self.guide);
            self.jetpacks
                .toggle(host, player, event.sneaking, &self.guide);
            self.jet_boots
                .toggle(host, player, event.sneaking, &self.guide);
        }
    }

    fn entity_toggle_glide(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityToggleGlideEvent<'_>,
    ) {
        if event.gliding {
            self.bee_wings.start(host, event.player, &self.guide);
        } else {
            self.bee_wings.stop(event.player);
        }
    }

    // Paper's SyncInteractionGuard runs before opening a menu or moving
    // items. The inventory screen (window 0) never sends an open event.
    #[listener(priority = -100)]
    fn container_opened(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::ContainerOpenedEvent<'_>,
    ) -> Flow {
        player_sync::inventory_access(host, event.player)
    }

    #[listener(priority = -100)]
    fn menu_input_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::MenuInputPreEvent<'_>,
    ) -> Flow {
        player_sync::inventory_access(host, event.player)
    }

    #[listener(priority = -100)]
    fn creative_slot(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::CreativeSlotEvent<'_>,
    ) -> Flow {
        player_sync::inventory_access(host, event.player)
    }

    fn player_container_open(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerContainerOpenEvent<'_>,
    ) {
        // Another menu, including a claim's member editor, can request its own
        // private reply. Never apply a later chat line to an abandoned editor.
        let abandoned = self.guide.take_prompt(event.player).is_some();
        if player_sync::blocked(host, event.player)
            && let Some(menu) = host.player(event.player).and_then(|player| player.container_menu(host))
        {
            let _ = menu.close_container(host);
        } else if abandoned && let Some(player) = host.player(event.player) {
            let message = if self.guide.player_language(host, player) == guide::Language::CHINESE {
                "已取消上一次远古工艺聊天输入。"
            } else {
                "Your previous Slimefun chat prompt has been cancelled."
            };
            let _ = player.tell(host, self.guide.prefixed_message(message));
        }
    }

    fn backed_menu_click_pre(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::BackedMenuClickPreEvent<'_>,
    ) -> Flow {
        if self.backpacks.refuses_pickup(host, event) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn menu_clicked(&self, host: &mut dyn ServerHost, event: &mut mod_api::MenuClickedEvent) {
        if player_sync::blocked(host, event.uuid) {
            host.close_menu(event.uuid);
            return;
        }
        if self.backpacks.clicked(host, event)
            || self.universal.clicked(host, event)
            || network_runtime::trash::clicked(&self.guide, host, event)
        {
            return;
        }
        self.guide.clicked(host, event);
        auto_crafter::clicked(&self.guide, host, event);
        factory::VIEWERS.clicked(&self.guide, host, event);
        self.gps.click(&self.guide, &self.networks, host, event);
        self.holograms.clicked(&self.guide, host, event);
        self.androids.clicked(&self.guide, host, event);
        self.transport.clicked(&self.guide, host, event);
        self.elevators.clicked(&self.guide, host, event);
        network_runtime::menu_click(&self.networks, &self.guide, host, event);
    }

    fn menu_closed(&self, host: &mut dyn ServerHost, event: &mut mod_api::MenuClosedEvent) {
        self.guide.closed(event);
        auto_crafter::closed(event);
        self.backpacks.closed(host, event);
        self.universal.closed(event);
        network_runtime::trash::closed(host, event);
        factory::VIEWERS.closed(event);
        self.gps.close(event);
        self.androids.closed(event);
        self.holograms.closed(event);
        self.transport.close(event);
        self.elevators.closed(event);
        network_runtime::menu_closed(&self.networks, event);
    }

    fn player_recipe_result(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::PlayerRecipeResultEvent<'_>,
    ) -> Flow {
        if event.player.is_some_and(|owner| !player_sync::admitted(host, owner)) {
            return Flow::Cancel;
        }
        let blocked = match event.menu {
            "minecraft:crafting" => {
                !items::usable_in_workbench(event.result)
                    || event
                        .inputs
                        .iter()
                        .flatten()
                        .any(|stack| !items::usable_in_workbench(stack))
            }
            "minecraft:smithing" => event
                .inputs
                .get(2)
                .and_then(Option::as_ref)
                .is_some_and(|stack| !items::usable_in_workbench(stack)),
            "minecraft:grindstone" | "minecraft:cartography_table" => event
                .inputs
                .iter()
                .flatten()
                .any(|stack| vanilla_station_blocks(host, stack)),
            _ => false,
        };
        if blocked {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn anvil_craft_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::AnvilCraftPreEvent<'_>,
    ) -> Flow {
        if player_sync::blocked(host, event.player) {
            return Flow::Cancel;
        }
        if ![event.craft.left.as_ref(), event.craft.right.as_ref()]
            .into_iter()
            .flatten()
            .any(|stack| vanilla_station_blocks(host, stack))
        {
            return Flow::Continue;
        }
        if let Some(player) = host.player(event.player) {
            self.guide.tell_use_message(host, player, "anvil.not-working");
        }
        Flow::Cancel
    }

    fn player_item_break_snapshot(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerItemBreakSnapshotEvent<'_>,
    ) {
        self.anvil_repairs.broke(
            host,
            &self.talismans,
            event.player,
            event.inventory_slot,
            event.stack,
        );
    }

    fn player_enchant_item_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerEnchantItemPreEvent<'_>,
    ) {
        if player_sync::blocked(host, event.player.uuid()) {
            return;
        }
        self.talismans.enchant(
            host,
            event.player,
            event.input,
            event.enchantments,
            event.book_enchantments,
            &self.rolls,
        );
    }

    fn food_level_changed(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::FoodLevelChangedEvent<'_>,
    ) -> Flow {
        if event.to < event.from
            && let Some(player) = host.player(event.player)
        {
            self.cooler_feed.check(host, player, &self.guide);
        }
        Flow::Continue
    }

    #[listener(priority = -100)]
    fn player_entity_damage_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerEntityDamagePreEvent<'_>,
    ) -> Flow {
        let reflected =
            event.projectile && self.talismans.whirlwind(host, event.player, &self.rolls);
        if reflected || talismans::melee::react(host, &self.talismans, event, &self.rolls) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    #[listener(priority = -100)]
    fn player_environment_damage_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerEnvironmentDamagePreEvent<'_>,
    ) -> Flow {
        let protected = match event.damage_type {
            "minecraft:fall" => self
                .talismans
                .protect_from_fall(host, event.player, &self.rolls),
            "minecraft:starve" => {
                self.cooler_feed.check(host, event.player, &self.guide);
                false
            }
            _ => self
                .talismans
                .protect_from_environment(host, event.player, event.damage_type),
        };
        if protected {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    #[listener(receive_cancelled)]
    fn player_sprint_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerSprintPreEvent,
    ) -> Flow {
        if event.sprinting {
            self.talismans.start_sprinting(host, event.player, &self.rolls);
        }
        Flow::Continue
    }

    fn player_orb_xp_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerOrbXpPreEvent,
    ) {
        event.points = self
            .talismans
            .orb_xp(host, event.player, event.points, &self.rolls);
    }

    fn living_entity_use_item_start(
        &self,
        host: HostSide<'_>,
        event: &mut mod_api::LivingEntityUseItemStartEvent<'_>,
    ) -> Flow {
        match host {
            HostSide::Server(host) => {
                if event.entity.is_none()
                    && let Some(player) = host.players().acting_player()
                    && self.refuses_current_use(host, player, event.stack)
                {
                    return Flow::Cancel;
                }
                let result = thermal_machines::start_eating_jerky(host, event);
                if result != Flow::Continue {
                    return result;
                }
                let result = medical::start(host, event);
                if result != Flow::Continue {
                    return result;
                }
                let result = snacks::start(host, event);
                if result != Flow::Continue {
                    return result;
                }
                juice::start(host, event)
            }
            _ => Flow::Continue,
        }
    }

    fn player_item_consume_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerItemConsumePreEvent<'_>,
    ) -> Flow {
        // Paper checks canUse on the stack about to be consumed. Neither the
        // player's profile nor the item components are frozen at use start.
        if host.players().acting_player() != Some(event.player)
            || self.refuses_current_use(host, event.player, event.stack)
        {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn living_entity_use_item_finish(
        &self,
        host: HostSide<'_>,
        event: &mut mod_api::LivingEntityUseItemFinishEvent<'_>,
    ) {
        if let HostSide::Server(host) = host {
            // Vanilla has already completed the use. Recheck before applying
            // Slimefun's additional effects, even when the user changed worlds.
            if event.entity.is_none()
                && let Some(player) = host.players().acting_player()
                && self.refuses_current_use(host, player, event.stack)
            {
                return;
            }
            juice::finish(host, event);
            let jerky_saturation = self.settings.lock().unwrap().jerky_saturation;
            thermal_machines::finish_eating_jerky(host, event, jerky_saturation);
            medical::finish(host, event);
            self.snacks.finish(&self.guide, host, event, &self.rolls);
        }
    }

    fn tags_updated(&self, host: HostSide<'_>, event: &mut mod_api::TagsUpdatedEvent) {
        if let mod_api::TagsUpdateCause::ServerDataLoad { reload } = event.cause {
            auto_crafter::invalidate_vanilla_recipes();
            if let HostSide::Server(host) = host
                && !reload
            {
                let registered = self.networks.lock().unwrap().register_machine_recipes(host);
                self.guide.set_registered_machine_recipes(registered);
            }
        }
    }

    fn player_footwear_reaction(
        &self,
        _: &dyn mod_api::LoopContext,
        event: &mut mod_api::PlayerFootwearReactionEvent<'_>,
    ) -> Flow {
        armor_forge::footwear(event, &self.guide.item_permissions)
    }

    fn player_bee_sting(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerBeeStingEvent,
    ) -> Flow {
        // Paper's BeeListener and ElytraImpactListener require the protective
        // armor cache populated only by the enabled SlimefunArmorTask.
        if !self.armor_schedule.lock().unwrap().options.enabled
            || player_sync::blocked(host, event.player.uuid())
        {
            return Flow::Continue;
        }
        radiation::protect_bee_sting(host, event.player, &self.rolls)
    }

    fn player_fall_reaction(
        &self,
        _: &dyn mod_api::LoopContext,
        event: &mut mod_api::PlayerFallReactionEvent<'_>,
    ) -> Flow {
        stomper::select(event, &self.guide.item_permissions)
    }

    fn player_fall_reaction_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::PlayerFallReactionPostEvent,
    ) {
        stomper::apply(host, event);
    }

    fn player_gliding_impact(
        &self,
        _: &dyn mod_api::LoopContext,
        event: &mut mod_api::PlayerGlidingImpactEvent<'_>,
    ) -> Flow {
        if !self.armor_schedule.lock().unwrap().options.enabled {
            return Flow::Continue;
        }
        armor_forge::gliding_impact(event, &self.guide.item_permissions)
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut mod_api::ServerTickEvent) {
        if let mod_api::ServerTickPhase::ServerTickStart { world_running, .. } = event.phase {
            self.networks
                .lock()
                .unwrap()
                .begin_tick(world_running.then(|| event.context.tick.get()));
            // The shared clock advances in the first level tick, after its pre hook.
            // Later dimensions already see the new time when their pre hooks run.
            let time = world_running
                .then(|| host.level(host.dimension())?.game_time(host))
                .flatten();
            let interval = self.settings.lock().unwrap().block_ticker_delay;
            self.profiler.begin_tick(time, interval);
            self.armor_schedule.lock().unwrap().begin_tick();
            self.radiation.begin_tick(|| host.server_monotonic_millis());
            self.smelters_pickaxes.begin_tick();
        }
        if let mod_api::ServerTickPhase::ServerTickEnd { .. } = event.phase {
            self.profiler.finish_tick();
        }
    }

    fn player_tick_pre(&self, host: HostSide<'_>, event: &mut mod_api::PlayerTickPreEvent) {
        if let HostSide::Server(host) = host {
            self.guide
                .item_permissions
                .refresh_reactions(host, event.player);
            self.jetpacks
                .tick(host, event.player, &self.rolls, &self.guide);
            self.jet_boots
                .tick(host, event.player, &self.rolls, &self.guide);
        }
    }

    fn player_tick_post(&self, host: HostSide<'_>, event: &mut mod_api::PlayerTickPostEvent) {
        if let HostSide::Server(host) = host {
            self.radiation.player_tick(&self.guide, host, event.player);
            self.guide.tick(host, event.player);
        }
    }

    fn player_died(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerDiedEvent<'_>) {
        self.grapple.abandon(host, event.player);
        self.jetpacks.forget(host, event.player);
        self.jet_boots.forget(host, event.player);
        self.bee_wings.stop(event.player);
        self.magnets.stop(event.player);
        gps_waypoints::deathpoint(&self.guide, host, event.player);
    }

    fn living_death_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::LivingDeathPostEvent<'_>,
    ) {
        self.radiation.death(host, event.entity);
        self.butcher_androids.death(host, event.entity);
    }

    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        if let HostSide::Server(host) = host {
            item_spawn::tick(host, event.level);
            self.delayed_crafts.tick(host, event.level);
            let settings = *self.settings.lock().unwrap();
            let mut cycle = self.profiler.after_level(host, event.level);
            self.magic_weapons
                .tick(host, event.level, &self.rolls, &self.guide.item_permissions);
            self.grapple.tick(host, event.level);
            self.butcher_androids.tick(host, event.level, &self.rolls);
            network_runtime::tick(
                &self.networks,
                host,
                event.level,
                settings,
                &self.rolls,
                &self.butcher_androids,
                cycle.as_mut(),
            );
            factory::VIEWERS.refresh(host, event.level, cycle.is_some());
            self.crucibles.tick(host, event.level);
            self.industrial_miners.tick(host, event.level, &self.rolls, &self.guide);
            self.composters.tick(host, event.level, &self.rolls);
            ancient_altar::tick(host, event.level);
            rainbow::placed::tick(host, event.level, cycle.as_mut());
            if let Some(cycle) = cycle {
                self.profiler.collect(cycle);
            }
            hologram_projector::tick(host, event.level);
            auto_crafter::refresh(host, event.level);
            let equipment = self.armor_schedule.lock().unwrap().sample();
            if let Some(equipment) = equipment {
                armor_forge::tick_equipment(host, event.level, equipment, &self.guide.item_permissions);
                self.solar_helmet.tick(host, event.level, equipment.tick, &self.guide.item_permissions);
            }
            self.magnets
                .tick(host, event.level, &self.guide.item_permissions);
            self.bee_wings.tick(host, event.level, &self.guide);
            self.transport.tick(&self.networks, host, event.level, &self.guide);
            self.elevators.tick(host, event.level, &self.guide);
        }
    }

    fn furnace_process(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::FurnaceProcessEvent<'_>,
    ) {
        enhanced_furnaces::process(host, event, &self.rolls, &self.networks);
    }

    fn level_tick_pre(&self, host: HostSide<'_>, event: &mut LevelTickPreEvent) {
        if let HostSide::Server(host) = host {
            self.block_harvest.clear_level(event.level);
            let settings = *self.settings.lock().unwrap();
            self.pedestal_pickups.refresh(host, event.level);
            network_runtime::submit_cargo(
                &self.networks,
                host,
                event.level,
                settings.cargo_delete_excess_items,
                &self.profiler,
            );
            if let Some(mut cycle) = self.profiler.before_level(host, event.level) {
                network_runtime::tick_enhanced_furnaces(
                    &self.networks,
                    host,
                    event.level,
                    &mut cycle,
                );
                self.profiler.collect(cycle);
            }
            self.soulbound_rituals.tick(host, event.level, &self.guide);
            self.elevators.tick_pre(host, event.level);
            self.block_placers.tick(host, event.level, &self.networks);
            self.debug_fish.tick(host, event.level);
        }
    }

    fn chunk_load(&self, host: &mut dyn ServerHost, event: &mut mod_api::ChunkLoadEvent<'_>) {
        self.networks
            .lock()
            .unwrap()
            .invalidate_saved_network_column(event.dimension, event.chunk);
        rainbow::placed::loaded(host, event.dimension, event.chunk);
    }

    fn chunk_unload(&self, host: &mut dyn ServerHost, event: &mut mod_api::ChunkUnloadEvent<'_>) {
        network_runtime::flush_retired_energy(host);
        rainbow::placed::unloaded(event.dimension, event.chunk);
    }

    fn level_unload(&self, host: &mut dyn ServerHost, event: &mut mod_api::LevelUnloadEvent<'_>) {
        self.pedestal_pickups.unload(event.dimension);
        self.debug_fish.unload(host, event.dimension);
        self.soulbound_rituals.unload(host, event.dimension);
        self.elevators.unload(host, event.dimension);
        self.guide.unload_prompts(host, event.dimension);
        self.gps.unload(host, event.dimension);
        self.transport.unload(host, event.dimension);
        rainbow::placed::unload_level(event.dimension);
        self.networks.lock().unwrap().unload_level(event.dimension);
        self.block_placers.unload(host, event.dimension);
        self.industrial_miners.unload(host, event.dimension);
        self.butcher_androids.unload(host, event.dimension);
        self.magic_weapons.unload(host, event.dimension);
        self.grapple.unload(host, event.dimension);
    }

    fn scheduled_task(&self, host: &mut dyn ServerHost, event: &mut ScheduledTaskEvent<'_>) {
        self.guide.scheduled_task(host, event);
        self.debug_fish.due(host, event);
        self.snacks.due(host, event);
        self.cooler_feed
            .due(host, event, &self.backpacks, &self.guide.item_permissions);
        self.climbing.due(event);
        self.jet_boots.due(event);
        self.jetpacks.due(event);
        self.smelters_pickaxes.due(host, event);
        self.soulbound_rituals.due(host, event, &self.guide);
        self.anvil_repairs.due(host, event.owner, event.id);
        self.elevators.due(host, event);
        self.block_placers.due(host, event, &self.networks);
        self.delayed_crafts.scheduled_task(host, event);
    }

    fn validate_tickets(
        &self,
        _: &mut dyn ServerHost,
        event: &mut mod_api::ValidateTicketsEvent<'_>,
    ) {
        industrial_miner::validate_tickets(event);
    }

    fn server_started(&self, host: &mut dyn ServerHost, _: &mut mod_api::ServerStartedEvent) {
        // The server's event queue opens after the initial registry and recipe load.
        let _ = host.publish_mod_event("slimefun:item_registry_finalized", "{}");
        DelayedCrafts::remove_saved_progress(host);
    }

    fn server_stopping(&self, host: &mut dyn ServerHost, _: &mut ServerStoppingEvent) {
        player_sync::clear();
        self.incomplete_imports.lock().unwrap().clear();
        self.guide.item_permissions.clear_reactions();
        network_runtime::flush_retired_energy(host);
        network_runtime::clear_energy_removals();
        self.debug_fish.clear();
        self.profiler.clear();
        self.item_clicks.clear();
        self.block_event_clicks.clear();
        self.block_event_placements.clear();
        self.block_harvest.clear();
        self.climbing.clear();
        self.snacks.clear();
        self.jet_boots.clear();
        self.jetpacks.clear();
        self.spawners.clear();
        self.magic_weapons.clear();
        self.grapple.clear(host);
        self.smelters_pickaxes.clear();
        self.soulbound_rituals.clear();
        self.pedestal_pickups.clear();
        self.anvil_repairs.clear();
        self.elevators.clear();
        self.block_placers.clear();
        self.armor_schedule.lock().unwrap().clear();
        self.radiation.clear();
        rainbow::placed::clear();
        auto_crafter::clear();
        self.backpacks.clear();
        self.cooler_feed.clear();
        self.bee_wings.clear();
        self.universal.clear();
        network_runtime::trash::stop(host);
        self.gps.clear();
        self.guide.clear();
        self.androids.clear();
        self.magnets.clear();
        self.butcher_androids.clear();
        self.holograms.clear();
        self.transport.clear();
        factory::VIEWERS.clear();
        self.networks.lock().unwrap().clear();
        self.delayed_crafts.clear(host);
        self.composters.clear();
        self.crucibles.clear();
        self.industrial_miners.clear(host);
        self.rolls.clear();
    }
}

fn vanilla_station_blocks(host: &dyn mod_api::Host, item: &mod_api::ItemStack) -> bool {
    guide::blocks_vanilla_station(item) || guide::is_guide_book(host, item)
}

fn refuses_placed_use(
    guide: &guide::Guide,
    host: &mut dyn ServerHost,
    player: mod_api::PlayerRef,
    level: mod_api::LevelRef,
    pos: [i32; 3],
    dimension: &str,
) -> bool {
    if let Some(id) = network_runtime::placed_id(host, level, pos) {
        return guide.refuses_item_use(host, player, dimension, &id);
    }
    if !availability::has_use_restrictions(dimension) && !guide.item_permissions.configured() {
        return false;
    }
    let id = rainbow::placed::placed_id(host, level, pos).or_else(|| {
        let entity = host.block_entity(level, pos)?;
        if output_chest::live_marker(host, entity) {
            Some(items::OUTPUT_CHEST.id())
        } else if block_placer::marked(host, entity) {
            Some(block_placer::BLOCK_PLACER.id())
        } else {
            None
        }
    });
    id.is_some_and(|id| guide.refuses_item_use(host, player, dimension, id))
}

fn describe_recipe(id: &str, settings: Settings) -> Vec<String> {
    describe_available_recipe(id, settings, ticker_policy::Tickers::current())
}

fn describe_available_recipe(
    id: &str,
    settings: Settings,
    tickers: ticker_policy::Tickers,
) -> Vec<String> {
    let requested_id = id.strip_prefix("minecraft:").unwrap_or(id).to_ascii_uppercase();
    if !availability::visible(tickers, None, &requested_id) {
        return vec!["This item has been disabled.".into()];
    }
    let outputs = |output: &str| {
        output.eq_ignore_ascii_case(id)
            || output
                .split_once(':')
                .is_some_and(|(_, name)| name.eq_ignore_ascii_case(id))
    };
    let mut lines = industrial_miner::recipe_description(id)
        .into_iter()
        .collect::<Vec<_>>();
    for (name, recipes, multiplier) in [
        ("Grind Stone", GRINDING, 1),
        ("Ore Crusher", CRUSHING, 1),
        ("Ore Crusher", DOUBLING, 1 + u32::from(settings.double_ores)),
        ("Compressor", COMPRESSING, 1),
        ("Pressure Chamber", PRESSING, 1),
        ("Juicer", JUICING, 1),
    ] {
        lines.extend(
            recipes
                .iter()
                .filter(|recipe| outputs(recipe.output.kind.id()) && recipe.enabled())
                .map(|recipe| {
                    format!(
                        "{name} | {} × {} -> {} × {}",
                        recipe.input.count,
                        recipe.input.kind.id(),
                        recipe.output.count * multiplier,
                        recipe.output.kind.id()
                    )
                }),
        );
    }

    for timed in electric_processing::PRESSING
        .iter()
        .filter(|timed| outputs(timed.recipe.output.kind.id()))
    {
        let recipe = timed.recipe;
        lines.push(format!(
            "Electric Press | {} × {} -> {} × {}",
            recipe.input.count,
            recipe.input.kind.id(),
            recipe.output.count,
            recipe.output.kind.id()
        ));
    }

    for &kind in WASHER_DUSTS {
        if outputs(kind.id()) {
            for machine in ["Ore Washer", "Electric Dust Washer"] {
                lines.push(format!(
                    "{machine} | 1 × SIFTED_ORE -> 1 × {} (one of nine dusts)",
                    kind.id()
                ));
            }
        }
    }
    for recipe in WASHING
        .iter()
        .filter(|recipe| outputs(recipe.output.kind.id()))
    {
        lines.push(format!(
            "Ore Washer | {} × {} -> {} × {}",
            recipe.input.count,
            recipe.input.kind.id(),
            recipe.output.count,
            recipe.output.kind.id(),
        ));
    }
    for resource in geo_deposits::registered_miner_resources() {
        let item = resource.item();
        if outputs(item.id()) || outputs(geology::GEO_MINER.id()) {
            lines.push(format!(
                "GEO Miner | 1 × {} from a scanned chunk",
                item.id()
            ));
        }
    }
    if outputs(items::SALT.id()) {
        lines.push("Electric Dust Washer | 1 × minecraft:sand -> 1 × SALT".into());
    }
    if outputs(items::PURE_ORE_CLUSTER.id()) {
        lines.push("Electric Dust Washer | 1 × PULVERIZED_ORE -> 1 × PURE_ORE_CLUSTER".into());
    }

    for recipe in ALLOY_RECIPES
        .iter()
        .chain(smelting())
        .filter(|recipe| outputs(recipe.output.kind.id()) && recipe.enabled())
    {
        let machines: &[&str] = if machine::makeshift_recipe(recipe) {
            &["Smeltery or Makeshift Smeltery", "Electric Ingot Factory"]
        } else {
            &["Smeltery"]
        };
        let inputs = recipe
            .inputs
            .iter()
            .map(|stack| format!("{} × {}", stack.count, stack.kind.id()))
            .collect::<Vec<_>>()
            .join(" + ");
        for machine in machines {
            lines.push(format!(
                "{machine} | {inputs} -> {} × {}",
                recipe.output.count,
                recipe.output.kind.id()
            ));
        }
    }
    for pan in gold_pan::PANS {
        let drops = pan.weighted_drops(&settings.pan_weights);
        let total: f64 = drops.clone().map(|(weight, _)| f64::from(weight)).sum();
        for (weight, kind) in drops {
            if outputs(kind.id()) {
                let chance = format!("{:.2}", f64::from(weight) / total * 100.0);
                let chance = chance.trim_end_matches('0').trim_end_matches('.');
                let targets = pan
                    .targets
                    .iter()
                    .map(|&(target, _)| target)
                    .collect::<Vec<_>>()
                    .join(" or ");
                for machine in [pan.research.name, "Electric Gold Pan"] {
                    lines.push(format!(
                        "{machine} | {targets} -> 1 × {} ({chance}%)",
                        kind.id()
                    ));
                }
            }
        }
    }

    for recipe in heated_pressure::RECIPES
        .iter()
        .filter(|recipe| outputs(recipe.output.kind.id()))
    {
        let inputs = recipe
            .inputs
            .iter()
            .map(|stack| format!("{} × {}", stack.count, stack.kind.id()))
            .collect::<Vec<_>>()
            .join(" + ");
        lines.push(format!(
            "Heated Pressure Chamber | {inputs} -> {} × {}",
            recipe.output.count,
            recipe.output.kind.id()
        ));
    }

    for recipe in advanced_processing::registered_smeltery_recipes()
        .filter(|recipe| outputs(recipe.output.kind.id()))
    {
        let inputs = recipe
            .inputs
            .iter()
            .map(|stack| format!("{} × {}", stack.count, stack.kind.id()))
            .collect::<Vec<_>>()
            .join(" + ");
        lines.push(format!(
            "Electric Smeltery | {inputs} -> {} × {}",
            recipe.output.count,
            recipe.output.kind.id(),
        ));
    }

    if outputs(advanced_processing::LAVA_BUCKET.id()) {
        lines.extend(advanced_processing::LAVA_INPUTS.iter().map(|recipe| format!(
            "Electrified Crucible | 1 × minecraft:bucket + {} × {} -> 1 × minecraft:lava_bucket",
            recipe.input.count, recipe.input.kind.id(),
        )));
    }
    if outputs(advanced_processing::WATER_BUCKET.id()) {
        lines.push("Electrified Crucible | 1 × minecraft:bucket + 16 × leaves -> 1 × minecraft:water_bucket".into());
    }
    if outputs(heated_pressure::BUCKET_OF_OIL.id()) {
        lines.push(
            "Oil Pump | 1 × minecraft:bucket + 1 unit of scanned oil -> 1 × BUCKET_OF_OIL".into(),
        );
    }
    if outputs(fuel_generators::BUCKET_OF_FUEL.id()) {
        lines.push("Refinery | 1 × BUCKET_OF_OIL -> 1 × BUCKET_OF_FUEL".into());
    }

    for crop in food_machines::PRODUCE {
        if outputs(crop.food.id()) {
            lines.push(format!(
                "Food Fabricator | 1 × CAN + 1 × {} -> 2 × {}",
                crop.crop.id(),
                crop.food.id()
            ));
        }
        if outputs(crop.fertilizer.id()) {
            lines.push(format!(
                "Food Composter | 1 × {} -> 2 × {}",
                crop.food.id(),
                crop.fertilizer.id()
            ));
        }
    }
    for &(ingredient, potion) in auto_brewer::AWKWARD_RECIPES {
        if outputs(potion) {
            lines.push(format!(
                "Auto Brewer | 1 × awkward potion + 1 × {ingredient} -> 1 × potion of {potion}"
            ));
        }
    }

    if outputs(items::BASIC_CIRCUIT_BOARD.id()) {
        lines.push(
            "Iron Golem | player kill | 1 × BASIC_CIRCUIT_BOARD | research basic_circuit_board"
                .into(),
        );
    }
    let workbenches = crafting()
        .map(|recipe| ("Enhanced Crafting Table", recipe))
        .chain(recipes::magic_crafting().map(|recipe| ("Magic Workbench", recipe)))
        .chain(
            armor_forge::RECIPES
                .iter()
                .map(|recipe| ("Armor Forge", recipe)),
        )
        .chain(
            ancient_altar::CRAFTING
                .iter()
                .chain(armor_forge::ALTAR_RECIPES)
                .chain(rainbow::ALTAR_RECIPES)
                .chain(soulbound_gear::ALTAR_RECIPES)
                .map(|recipe| ("Ancient Altar", recipe)),
        );
    for (workbench, recipe) in workbenches.filter(|(bench, recipe)| {
        availability::recipe_registered(tickers, recipe.output.kind)
            && (outputs(recipe.output.kind.id())
                || (*bench == "Armor Forge" && outputs(armor_forge::paper_id(recipe.output.kind))))
    }) {
        let mut header = format!(
            "{workbench} | {} × {}",
            recipe.output.count,
            recipe.output.kind.id()
        );
        if !recipe.research.id.is_empty() {
            header.push_str(&format!(" | research {}", recipe.research.id));
        }
        lines.push(header);
        lines.extend(recipe.inputs.chunks_exact(3).map(|row| {
            row.iter()
                .map(|cell| cell.map_or("-", |kind| kind.id()))
                .collect::<Vec<_>>()
                .join(" | ")
        }));
    }

    if lines.is_empty() {
        lines.push("No recipe for this item in the Horizon preview.".into());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    mod click_fixture {
        use super::*;
        use mod_api::{
            AttachmentStore, Backend, BackendMut, BackendMutRef, BackendRef,
            BlockEntityRef, BlockKey, BlockState, BlockStateRecord, DimensionKey,
            EntityRef, Host, Identifier, ItemKey, ItemPlace, ItemStack, LevelRef,
            PlayerRef, RegistryEntry, TextFormError,
            __private::{
                game::{BackendMutRefOf, BackendRefOf},
                parts_installation::block_key,
            },
            prelude::{
                BlockEntitiesHost, ConfigHost, ConfigServerHost, EntitiesBackend, ItemsBackendMut, ItemsHost,
                KeysBackend, KeysHost, LevelsBackend, ModStateHost, ModStateServerHost,
                PlayersBackend, PlayersBackendMut, PlayersClientBackend, PlayersClientBackendMut,
                PlayersHost, ServicesServerHost,
            },
            testing::FakeHost,
        };

        pub(super) const POS: [i32; 3] = [0, 64, 0];
        pub(super) const FACE: [i32; 3] = [0, 0, -1];
        const MATERIALS: &[&str] = &[
            "minecraft:crafting_table", "minecraft:dispenser", "minecraft:stonecutter",
            "minecraft:iron_block", "minecraft:smooth_stone_slab", "minecraft:blast_furnace",
            "minecraft:chest", "minecraft:piston", "minecraft:diamond_block",
            "minecraft:player_head", "minecraft:player_wall_head",
            "minecraft:hopper", "minecraft:furnace", "minecraft:smoker", "minecraft:dropper",
            "minecraft:brewing_stand",
            "minecraft:cauldron", "minecraft:water_cauldron", "minecraft:lava_cauldron",
            "minecraft:enchanting_table", "minecraft:quartz_slab",
        ];
        pub(super) const WORKBENCH: &[([i32; 3], &str)] = &[
            (POS, "minecraft:crafting_table"),
            ([0, 63, 0], "minecraft:dispenser"),
        ];
        pub(super) const SAW: &[([i32; 3], &str)] = &[
            (POS, "minecraft:stonecutter"),
            ([0, 63, 0], "minecraft:iron_block"),
            ([-1, 64, 0], "minecraft:smooth_stone_slab"),
            ([1, 64, 0], "minecraft:smooth_stone_slab"),
        ];
        pub(super) const MINER: &[([i32; 3], &str)] = &[
            (POS, "minecraft:blast_furnace"),
            ([0, 65, 0], "minecraft:chest"),
            ([-1, 65, 0], "minecraft:piston"),
            ([1, 65, 0], "minecraft:piston"),
            ([-1, 64, 0], "minecraft:diamond_block"),
            ([1, 64, 0], "minecraft:diamond_block"),
        ];
        pub(crate) struct Fixture {
            pub(crate) game: FakeHost,
            pub(super) level: LevelRef,
            pub(crate) devices: std::collections::BTreeMap<[i32; 3], mod_api::Attachments>,
            pub(crate) blocks: &'static [([i32; 3], &'static str)],
            pub(crate) mode: Option<GameMode>,
            pub(super) crouching: bool,
            pub(super) shift_key: Option<bool>,
            pub(super) veto: bool,
            pub(super) device_veto: bool,
            pub(super) device_grant: Option<&'static str>,
            pub(super) events: Vec<serde_json::Value>,
            pub(super) click_events: Vec<(serde_json::Value, serde_json::Value)>,
            pub(super) click_reply: Option<serde_json::Value>,
            pub(super) block_events: Vec<(String, serde_json::Value)>,
            pub(super) marked_output: bool,
            pub(super) marked_pedestal: bool,
            pub(super) saved_network: Option<mod_api::Compound>,
            pub(super) gps: super::gps_journeys::State,
            pub(crate) handler_messages: Vec<Text>,
            pub(super) xp_levels: i32,
            pub(super) fills: usize,
            pub(crate) breaks: usize,
            pub(crate) tasks: u64,
            pub(super) next_window: Option<i32>,
            pub(super) active_window: Option<i32>,
            pub(super) mode_on_open: Option<GameMode>,
            pub(super) menu_attempts: usize,
            pub(super) closes: usize,
        }

        impl Host for Fixture {
            fn backend(&self) -> Option<BackendRef<'_>> {
                Some(BackendRef::of(self))
            }
        }
        impl ServerHost for Fixture {
            fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
                Some(BackendMutRef::of(self))
            }
        }
        impl Backend for Fixture {}
        impl BackendMut for Fixture {}
        mod_api::impl_host_areas!(
            Fixture,
            except(block_entities, config, entities, items, keys, living, mod_state, players, tags)
        );
        mod_api::impl_server_host_areas!(Fixture, except(config, entities, menus, mod_state, services, players));
        mod_api::impl_backend_areas!(Fixture, except(entities, items, keys, levels, living, players));
        mod_api::impl_backend_mut_areas!(Fixture, except(items, levels, players));
        impl mod_api::prelude::LevelsBackendMut for Fixture {
            fn level_play_sound(
                &mut self, _: LevelRef, _: &str, _: [f64; 3], _: mod_api::SoundSource, _: f32, _: f32,
            ) -> bool {
                true
            }
        }
        impl PlayersClientBackend for Fixture {}
        impl PlayersClientBackendMut for Fixture {}

        impl mod_api::prelude::EntitiesHost for Fixture {
            fn level(&self, dimension: &str) -> Option<LevelRef> {
                match dimension {
                    "minecraft:the_nether" => Some(LevelRef::new(self.level.epoch(), DimensionKey::NETHER)),
                    _ => self.game.level(dimension),
                }
            }
        }
        impl mod_api::prelude::EntitiesServerHost for Fixture {
            fn summon(
                &mut self,
                _: &str,
                _: &str,
                _: [f64; 3],
                _: mod_api::Compound,
            ) -> Option<u32> {
                None
            }
        }
        impl BlockEntitiesHost for Fixture {
            fn block_entity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
                self.game.block_entity(level, pos)
            }

            fn block_entity_identity(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockEntityRef> {
                self.game.block_entity(level, pos)
            }

            fn block_entity_saved_attachment(
                &self, _: BlockEntityRef, namespace: &str, name: &str,
            ) -> Option<mod_api::Compound> {
                if namespace == "slimefun" && name == "network_state" {
                    return self.saved_network.clone();
                }
                if self.marked_pedestal && namespace == "slimefun" && name == "ancient_altar_device" {
                    return Some(mod_api::Compound::from([("id".into(), mod_api::Tag::String("ANCIENT_PEDESTAL".into()))]));
                }
                if namespace == "slimefun" && name == "ancient_altar_device" {
                    return self.game.attachments.persisted_value(namespace, name).ok()?.cloned();
                }
                (self.marked_output && namespace == "slimefun" && name == "output_chest")
                    .then(|| mod_api::Compound::from([("placed".into(), mod_api::Tag::Byte(1))]))
            }
        }
        impl ServicesServerHost for Fixture {
            fn players(&self) -> &dyn mod_api::Players { &self.game.players }
        }
        impl mod_api::prelude::TagsHost for Fixture {
            fn tags(&self) -> &dyn mod_api::Tags { &self.game.registries }
        }
        impl ConfigHost for Fixture {
            fn dimension(&self) -> &'static str {
                "minecraft:overworld"
            }
        }
        impl ConfigServerHost for Fixture {
            fn server_local_minute(&self) -> [i32; 5] { [2026, 12, 22, 15, 30] }
            fn world_data_files(&self) -> &dyn mod_api::ConfigFiles { &self.gps }
            fn server_monotonic_millis(&self) -> u64 { 0 }
        }
        impl mod_api::prelude::MenusServerHost for Fixture {
            fn open_menu(
                &mut self, player: u128, rows: u8, title: Text, items: Vec<Option<ItemStack>>,
                _: mod_api::MenuReplace,
            ) -> Result<Option<i32>, mod_api::StackWriteError> {
                assert!(matches!(
                    (player, rows, items.len()),
                    (1, 6, 54) | (1, 4, 36) | (1, 3, 27) | (1, 1, 9)
                ));
                self.gps.title = title.plain();
                self.gps.items = items;
                self.active_window = self.next_window.take();
                Ok(self.active_window)
            }

            fn open_block_inventory_menu(
                &mut self, player: PlayerRef, body: BlockEntityRef, rows: u8, title: Text,
                items: Vec<Option<ItemStack>>, _: mod_api::MenuReplace,
            ) -> Result<Option<i32>, mod_api::StackWriteError> {
                assert_eq!(player.uuid(), 1);
                assert_eq!(Some(body), self.game.block_entity(self.level, POS));
                match title.plain().as_str() {
                    "Trash Can" => assert_eq!((rows, items.len()), (3, 27)),
                    "脚本编辑器" => assert_eq!((rows, items.len()), (1, 9)),
                    _ => assert_eq!((rows, items.len()), (6, 54)),
                }
                self.gps.items = items;
                self.gps.title = title.plain();
                self.menu_attempts += 1;
                let opened = self.next_window.take();
                if let Some(window) = opened {
                    self.active_window = Some(window);
                    if let Some(mode) = self.mode_on_open.take() {
                        self.mode = Some(mode);
                    }
                }
                Ok(opened)
            }

            fn close_menu(&mut self, uuid: u128) {
                assert_eq!(uuid, 1);
                self.closes += 1;
                self.active_window = None;
            }
        }
        impl PlayersHost for Fixture {
            fn player(&self, uuid: u128) -> Option<PlayerRef> {
                self.game.player(uuid)
            }
        }
        impl mod_api::prelude::PlayersServerHost for Fixture {
            fn player_transfer_profile_generation(
                &self,
                owner: u128,
                id: &mod_api::Identifier,
            ) -> Result<Option<u128>, mod_api::TransferProfileReadError> {
                self.game.player_transfer_profile_generation(owner, id)
            }
            fn player_inventory_slot_empty(&self, player: PlayerRef, slot: u32) -> Option<bool> {
                self.game.player_inventory_slot_empty(player, slot)
            }
            fn permission_query_read(
                &self, node: &mod_api::PermissionNode, _: u128, _: &[mod_api::PermissionContext],
            ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
                if matches!(node.name.as_str(), "slimefun.gps.bypass" | "slimefun.inventory.bypass") {
                    return Ok(mod_api::PermissionRead {
                        value: mod_api::PermissionValue::Boolean(self.device_grant == Some(node.name.as_str())),
                        builtin: false,
                    });
                }
                assert!(matches!(node.name.as_str(), "test.crafter" | "test.projector"));
                Ok(mod_api::PermissionRead {
                    value: mod_api::PermissionValue::Boolean(false), builtin: false,
                })
            }
        }
        impl PlayersBackend for Fixture {
            fn player_selected_slot(&self, player: PlayerRef) -> Option<usize> {
                Some(self.game.players.get(player.uuid())?.selected_slot as usize)
            }

            fn player_level(&self, player: PlayerRef) -> Option<LevelRef> {
                self.game.players.get(player.uuid()).map(|_| self.level)
            }

            fn player_is_secondary_use_active(&self, _: PlayerRef) -> Option<bool> {
                Some(self.shift_key.unwrap_or(self.crouching))
            }

            fn player_game_mode(&self, _: PlayerRef) -> Option<GameMode> {
                self.mode
            }

            fn player_client_language(&self, _: PlayerRef) -> Option<String> {
                Some("en_us".into())
            }

            fn player_paper_persistent_value(&self, _: PlayerRef, _: &Identifier) -> Option<mod_api::Tag> {
                None
            }

            fn player_persistent_data(&self, player: PlayerRef) -> Option<mod_api::Compound> {
                PlayersBackend::player_persistent_data(&self.game, player)
            }

            fn player_experience(&self, _: PlayerRef) -> Option<mod_api::PlayerExperience> {
                Some(mod_api::__private::built::PlayerExperience {
                    level: self.xp_levels, progress: 0.0, total: 0,
                }.into())
            }
        }
        impl ItemsHost for Fixture {
            fn max_damage(&self, item: ItemKey) -> Option<u32> {
                self.game.max_damage(item)
            }

            fn item_default_component(&self, item: ItemKey, id: &str) -> Option<mod_api::Tag> {
                self.game.item_default_component(item, id)
            }

            fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
                self.game.max_stack_size(item)
            }

            fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
                self.game.item_key(id)
            }
        }
        impl mod_api::prelude::ItemsBackend for Fixture {
            fn container_size(&self, at: mod_api::BlockSide) -> Option<usize> {
                mod_api::prelude::ItemsBackend::container_size(&self.game, at)
            }
        }
        impl ItemsBackendMut for Fixture {
            fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
                ItemsBackendMut::game_stack(&mut self.game, place)
            }

            fn game_insert(
                &mut self, place: &ItemPlace, resource: &mod_api::ItemResource,
                amount: u32, tx: &mod_api::Transaction,
            ) -> Result<u32, mod_api::StackWriteError> {
                self.game.game_insert(place, resource, amount, tx)
            }

            fn game_extract(
                &mut self, place: &ItemPlace, resource: &mod_api::ItemResource,
                amount: u32, tx: &mod_api::Transaction,
            ) -> Result<u32, mod_api::StackWriteError> {
                // The native creative hand supplies items without consuming them.
                if self.mode == Some(GameMode::Creative)
                    && matches!(place, ItemPlace::PlayerHand { .. })
                    && let Some(held) = self.game.game_stack(place)
                    && mod_api::ItemResource::of(&held) == *resource
                {
                    return Ok(amount.min(held.count()));
                }
                self.game.game_extract(place, resource, amount, tx)
            }

            fn game_edit(
                &mut self, place: &ItemPlace, resource: &mod_api::ItemResource,
                tx: &mod_api::Transaction,
            ) -> Result<bool, mod_api::StackWriteError> {
                self.game.game_edit(place, resource, tx)
            }
        }
        impl EntitiesBackend for Fixture {
            fn entity_level(&self, entity: EntityRef) -> Option<LevelRef> {
                EntitiesBackend::entity_level(&self.game, entity)
            }

            fn entity_block_position(&self, _: EntityRef) -> Option<[i32; 3]> {
                Some(POS)
            }

            fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
                self.gps.position
            }

            fn entity_rotation(&self, _: EntityRef) -> Option<[f32; 2]> {
                Some([73.0, 18.0])
            }

            fn entity_is_crouching(&self, _: EntityRef) -> Option<bool> {
                Some(self.crouching)
            }

            fn entity_is_shift_key_down(&self, _: EntityRef) -> Option<bool> {
                Some(self.shift_key.unwrap_or(self.crouching))
            }
        }
        impl KeysHost for Fixture {
            fn block_key(&self, name: &str) -> Option<BlockKey> {
                MATERIALS.iter().position(|material| *material == name)
                    .map(|index| block_key(index as u32))
            }

            fn registry_entry(&self, registry: &str, id: &str) -> Option<RegistryEntry> {
                if registry != "minecraft:entity_type" || id != "minecraft:cave_spider" {
                    return None;
                }
                Some(RegistryEntry::new(Identifier::parse(registry).ok()?, Identifier::parse(id).ok()?))
            }
        }
        impl KeysBackend for Fixture {
            fn item_key_id(&self, key: ItemKey) -> String {
                KeysBackend::item_key_id(&self.game, key)
            }

            fn block_key_id(&self, block: BlockKey) -> String {
                MATERIALS.iter().enumerate()
                    .find(|(index, _)| block_key(*index as u32) == block)
                    .map(|(_, name)| (*name).to_owned())
                    .unwrap()
            }
        }
        impl mod_api::prelude::LevelsClientBackend for Fixture {}

        impl LevelsBackend for Fixture {
            fn level_world_uid(&self, level: LevelRef) -> Option<u128> {
                self.game.level_world_uid(level)
            }
            fn level_all_entities(&self, _: LevelRef) -> Option<Vec<EntityRef>> {
                Some(vec![])
            }
            fn level_game_time(&self, _: LevelRef) -> Option<i64> {
                Some(self.gps.now)
            }

            fn level_in_place(&self, level: LevelRef) -> bool {
                self.level == level
            }

            fn dimension_key_id(&self, _: DimensionKey) -> Option<String> {
                Some("minecraft:overworld".into())
            }

            fn level_block(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockKey> {
                assert_eq!(level, self.level);
                let material = self.blocks.iter().find(|(at, _)| *at == pos)?.1;
                self.block_key(material)
            }

            fn level_should_tick_blocks_at(&self, level: LevelRef, pos: [i32; 3]) -> Option<bool> {
                Some(self.level_is_loaded(level, pos))
            }
            fn level_is_loaded(&self, level: LevelRef, pos: [i32; 3]) -> bool {
                self.level == level && self.blocks.iter().any(|(at, _)| *at == pos)
            }

            fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
                Some(BlockStateRecord::new(self.level_block(level, pos)?, 0).into())
            }
        }
        impl ModStateServerHost for Fixture {
            fn schedule_task(
                &mut self,
                _: u32,
                _: u64,
            ) -> Result<mod_api::TaskId, mod_api::ScheduleError> {
                self.tasks += 1;
                Ok(mod_api::TaskId(self.tasks))
            }

            fn transaction_open(&mut self) -> mod_api::TransactionSeal {
                self.game.transaction_open()
            }

            fn transaction_close(&mut self, seal: &mod_api::TransactionSeal, commit: bool) {
                self.game.transaction_close(seal, commit);
            }

            fn transaction_current(&self) -> Option<mod_api::Transaction> {
                self.game.transaction_current()
            }

            fn edit_mod_action(&mut self, topic: &str, context: &str, result: &str) -> Option<String> {
                assert_eq!(topic, "slimefun:player_right_click");
                self.click_events.push((serde_json::from_str(context).unwrap(), serde_json::from_str(result).unwrap()));
                Some(self.click_reply.as_ref().map_or_else(|| result.to_owned(), serde_json::Value::to_string))
            }

            fn mod_action_cancelled(&mut self, topic: &str, payload: &str) -> bool {
                if topic == "slimefun:interact_block" {
                    self.block_events.push((topic.into(), serde_json::from_str(payload).unwrap()));
                    return self.device_veto;
                }
                if matches!(topic, "slimefun:block_place" | "slimefun:block_break") {
                    self.block_events.push((topic.into(), serde_json::from_str(payload).unwrap()));
                    return self.veto;
                }
                assert_eq!(topic, "slimefun:multiblock_interact");
                assert!(self.handler_messages.is_empty());
                self.events.push(serde_json::from_str(payload).unwrap());
                self.veto
            }
        }
        impl ModStateHost for Fixture {
            fn attachments(&mut self) -> &mut dyn AttachmentStore {
                self
            }
        }
        impl mod_api::AttachmentHost for Fixture {
            fn attachments(
                &mut self, holder: mod_api::Holder, _: mod_api::AttachmentAccess,
            ) -> Result<&mut mod_api::Attachments, mod_api::AttachmentError> {
                if let mod_api::Holder::BlockEntity(pos) = holder
                    && let Some(device) = self.devices.get_mut(&pos)
                {
                    return Ok(device);
                }
                Ok(&mut self.game.attachments)
            }
        }
        impl PlayersBackendMut for Fixture {
            fn player_set_inventory_slot(
                &mut self, player: PlayerRef, slot: u32, stack: Option<ItemStack>,
            ) -> Result<(), mod_api::PlayerDataRefusal> {
                let slot = match slot {
                    0..=35 => slot as i32,
                    40 => -106,
                    _ => return Err(mod_api::PlayerDataRefusal::Stale),
                };
                let slots = &mut self.game.players.get_mut(player.uuid())
                    .ok_or(mod_api::PlayerDataRefusal::Stale)?.slots;
                if let Some(stack) = stack {
                    slots.insert(slot, stack);
                } else {
                    slots.remove(&slot);
                }
                Ok(())
            }

            fn player_back_mod_menu_slots_with_empty_cursor(
                &mut self,
                player: PlayerRef,
                window: i32,
                places: Vec<mod_api::MenuSlotPlace>,
                outputs: Vec<usize>,
            ) -> Result<(), mod_api::MenuSlotBackRefusal> {
                assert_eq!(self.gps.title, "Programmable Android");
                assert_eq!(outputs, [20, 21, 22, 29, 30, 31]);
                self.player_back_mod_menu_slots(player, window, places)
            }

            fn player_back_mod_menu_slots(
                &mut self, _: PlayerRef, window: i32, places: Vec<mod_api::MenuSlotPlace>,
            ) -> Result<(), mod_api::MenuSlotBackRefusal> {
                assert_eq!(Some(window), self.active_window);
                if self.gps.title == "Programmable Android" {
                    assert_eq!(places.len(), 54);
                    for (slot, place) in places.iter().enumerate() {
                        if let Some(index) = crate::android_machine::PAPER_SLOTS.iter().position(|&s| s == slot) {
                            assert!(matches!(place, mod_api::MenuSlotPlace::BlockEntityItems { slot, allow_insert, .. }
                                if *slot == index && *allow_insert == (index == crate::android_machine::FUEL)));
                        } else {
                            assert!(matches!(place, mod_api::MenuSlotPlace::Decoration));
                        }
                    }
                } else if self.gps.title == "Trash Can" {
                    assert_eq!(places.len(), 27);
                    for (slot, place) in places.iter().enumerate() {
                        match (slot, place) {
                            (10..=16, mod_api::MenuSlotPlace::BlockEntityItems { entity, slot: index, allow_insert: true }) => {
                                assert_eq!(Some(*entity), self.game.block_entity(self.level, POS));
                                assert_eq!(*index, slot - 10);
                            }
                            (_, mod_api::MenuSlotPlace::Decoration) if !(10..=16).contains(&slot) => {}
                            _ => panic!("invalid trash slot {slot}"),
                        }
                    }
                } else {
                    let size = if self.gps.title == "脚本编辑器" { 9 } else { 54 };
                    assert_eq!(places.len(), size);
                    assert!(places.iter().all(|slot| matches!(slot, mod_api::MenuSlotPlace::Decoration)));
                }
                Ok(())
            }

            fn player_teleport_checked(
                &mut self, _: PlayerRef, dimension: &str, pos: [f64; 3], rotation: Option<[f32; 2]>,
            ) -> Result<mod_api::PlayerTeleportStatus, mod_api::PlayerTeleportError> {
                self.gps.moves.push((dimension.to_owned(), pos, rotation.unwrap()));
                self.gps.result.take().expect("unexpected duplicate teleport")
            }

            fn player_title_times(&mut self, _: PlayerRef, a: i32, b: i32, c: i32) -> bool {
                self.gps.times.push([a, b, c]);
                true
            }

            fn player_subtitle(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
                self.gps.subtitles.push(text);
                Ok(true)
            }

            fn player_title(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
                self.gps.titles.push(text.plain());
                Ok(true)
            }

            fn player_set_experience_levels(&mut self, _: PlayerRef, level: i32) -> bool {
                self.xp_levels = level;
                true
            }

            fn player_play_sound(
                &mut self, _: PlayerRef, sound: &str, _: mod_api::SoundSource, _: f32, _: f32,
            ) -> bool {
                if sound == "minecraft:entity.item.break" {
                    self.breaks += 1;
                }
                if sound == "minecraft:entity.experience_orb.pickup" {
                    self.fills += 1;
                }
                true
            }

            fn player_tell(&mut self, _: PlayerRef, text: Text) -> Result<bool, TextFormError> {
                self.handler_messages.push(text);
                Ok(true)
            }
        }
    }

    pub(super) fn click_world() -> click_fixture::Fixture {
        use mod_api::{Identifier, testing::FakeHost};
        let mut game = FakeHost::new();
        game.registries
            .resolve_items(
                [
                    "minecraft:iron_ingot", "minecraft:gold_ingot", "minecraft:diamond_pickaxe",
                    "minecraft:stick", zombie_pills::MAGICAL_ZOMBIE_PILLS.material(),
                    "minecraft:gray_stained_glass_pane", "minecraft:player_head",
                    "minecraft:name_tag", "minecraft:comparator", "minecraft:enchanted_book",
                    geology::GPS_MARKER_TOOL.material(), geology::PORTABLE_GEO_SCANNER.material(),
                    "minecraft:leather_boots", "minecraft:leather_chestplate",
                    gps_transport::PORTABLE_TELEPORTER.material(), backpacks::SMALL_BACKPACK.material(),
                    "minecraft:leather_helmet", "minecraft:leather_leggings",
                    items::OUTPUT_CHEST.material(), energy_gadgets::MULTIMETER.material(),
                    items::COPPER_WIRE.material(), medical::HEAVY_CREAM.material(),
                    "minecraft:smoker", "minecraft:rotten_flesh", "minecraft:leather",
                    "minecraft:cooked_chicken", "minecraft:lime_stained_glass_pane",
                    "minecraft:black_stained_glass_pane",
                    multi_tool::STEEL_MULTI_TOOL.material(),
                    factory::experience_collector::FLASK_OF_KNOWLEDGE.material(),
                    factory::experience_collector::FILLED_FLASK_OF_KNOWLEDGE.material(),
                ]
                    .into_iter()
                    .chain(spawner_repair::ALTAR.inputs.into_iter().flatten().map(items::Kind::material))
                    .map(|id| Identifier::parse(id).unwrap()),
            )
            .unwrap();
        game.join(1, 1).persistent_data.insert(
            "PlayerPersisted".into(),
            mod_api::Tag::compound([
                (format!("slimefun:{}", zombie_pills::RESEARCH.id).as_str(), mod_api::Tag::Byte(1)),
                (format!("slimefun:{}", recipes::CHEST_RESEARCH.id).as_str(), mod_api::Tag::Byte(1)),
                ("slimefun:auto_crafting", mod_api::Tag::Byte(1)),
                ("slimefun:multimeter", mod_api::Tag::Byte(1)),
                ("slimefun:copper_wire", mod_api::Tag::Byte(1)),
                ("slimefun:ancient_altar", mod_api::Tag::Byte(1)),
                ("slimefun:repaired_spawner", mod_api::Tag::Byte(1)),
                ("slimefun:ingredients_and_cheese", mod_api::Tag::Byte(1)),
                ("slimefun:flask_of_knowledge", mod_api::Tag::Byte(1)),
            ]),
        );
        click_fixture::Fixture {
            level: game.level.level(),
            game,
            devices: Default::default(),
            blocks: &[],
            mode: Some(GameMode::Survival),
            crouching: true,
            shift_key: None,
            veto: true,
            device_veto: false,
            device_grant: None,
            events: Vec::new(),
            click_events: Vec::new(),
            click_reply: None,
            block_events: Vec::new(),
            marked_output: false,
            marked_pedestal: false,
            saved_network: None,
            gps: Default::default(),
            handler_messages: Vec::new(),
            xp_levels: 2,
            fills: 0,
            breaks: 0,
            tasks: 0,
            next_window: None,
            active_window: None,
            mode_on_open: None,
            menu_attempts: 0,
            closes: 0,
        }
    }

    mod cargo_damage;
    mod pedestal_damage;
    mod machine_dialogs;
    mod gps_journeys;
    mod menu_buttons;
    mod machine_interactions;
    mod tool_interactions;
    mod paper_recipes;

    impl click_fixture::Fixture {
        fn mark_crafter(&mut self, id: &str) {
            use click_fixture::POS;
            use mod_api::{Attachments, Compound, Tag};
            self.blocks = &[(POS, "minecraft:player_head")];
            self.game.level.block_entity(POS);
            self.game.attachments = Attachments::from_nbt(Compound::from([(
                "slimefun".into(),
                Tag::compound([("network_state", Tag::compound([("value", Tag::compound([
                    ("id", Tag::String(id.into())),
                    ("charge", Tag::Int(12)),
                ]))]))]),
            )]));
        }

        fn block_click(
            &mut self,
            slimefun: &Slimefun,
            hand: Hand,
            mut use_block: TriState,
            mut use_item: TriState,
            cancelled: bool,
            stack: Option<&mod_api::ItemStack>,
        ) -> ((Flow, InteractionResult), (TriState, TriState)) {
            use click_fixture::{FACE, POS};
            use mod_api::{BlockClick, BlockHit, LevelDimension, LogicalSide};
            let click = BlockClick::from(mod_api::__private::built::BlockClick {
                side: LogicalSide::Server,
                dimension: LevelDimension::Overworld,
                pos: POS,
                hit: BlockHit::new(POS.map(f64::from), FACE, false),
                hand,
                stack,
                player: 1,
                player_entity_id: 1,
            });
            let mut result = if cancelled {
                InteractionResult::Fail
            } else {
                InteractionResult::Pass
            };
            let flow = slimefun.right_click_block(
                HostSide::Server(self),
                &mut RightClickBlockEvent {
                    click: &click,
                    use_block: &mut use_block,
                    use_item: &mut use_item,
                    cancellation_result: &mut result,
                    cancelled,
                },
            );
            ((flow, result), (use_block, use_item))
        }
    }

    #[test]
    fn stacked_backpacks_do_not_open_bind_or_repeat_feedback_after_a_block_click() {
        use click_fixture::POS;
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = Slimefun::default();
        plugin.guide.configure_languages(Some(&toml::from_str(
            "language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '[SF] '",
        ).unwrap()));
        let mut host = click_world();
        host.game.players.acting = Some(1);
        host.mode = Some(GameMode::Adventure);
        host.blocks = &[(POS, "minecraft:chest")];
        let stacked = backpacks::SMALL_BACKPACK.stack(&host, 2).unwrap();
        let player = host.game.players.get_mut(1).unwrap();
        player.persistent_data.insert(
            "PlayerPersisted".into(),
            mod_api::Tag::compound([("slimefun:backpacks", mod_api::Tag::Byte(1))]),
        );
        for (hand, slot) in [(Hand::Main, 0), (Hand::Off, -106)] {
            let player = mod_api::prelude::PlayersHost::player(&host, 1).unwrap();
            assert!(!plugin.use_portable_menu(&mut host, player, hand, &stacked, Some(GameMode::Adventure)));
            host.game.players.get_mut(1).unwrap().slots.insert(slot, stacked.clone());
            let ((flow, result), _) = host.block_click(
                &plugin, hand, TriState::Default, TriState::Default, false, Some(&stacked),
            );
            assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Consume));
            assert!(plugin.item_clicks.consume_fallthrough(&host, 1, hand, &stacked));
            assert_eq!(host.handler_messages.len(), 1);
            assert_eq!(host.handler_messages.pop().unwrap().plain(), "[SF] 你不能同时手持两个背包");
            assert_eq!(host.game.players.get(1).unwrap().slots[&slot], stacked);
        }
    }

    #[test]
    fn multi_tool_flask_uses_the_clicked_tool_once_and_needs_only_multi_tool_research() {
        use click_fixture::POS;
        use factory::{charging_bench, experience_collector::FILLED_FLASK_OF_KNOWLEDGE};
        use mod_api::{ItemClick, LevelDimension, LogicalSide, Tag};
        use multi_tool::STEEL_MULTI_TOOL;
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = Slimefun::default();
        let settings = toml::from_str("[STEEL_MULTI_TOOL.mode.0]\nitem = 'FLASK_OF_KNOWLEDGE'").unwrap();
        plugin.multi_tools.configure(Some(&settings));
        for (mode, hand, slot, other) in [
            (GameMode::Survival, Hand::Main, 0, -106),
            (GameMode::Creative, Hand::Off, -106, 0),
            (GameMode::Adventure, Hand::Off, -106, 0),
        ] {
            let mut host = click_world();
            host.game.players.acting = Some(1);
            host.mode = Some(mode);
            host.crouching = false;
            host.blocks = &[(POS, "minecraft:iron_block")];
            let empty = STEEL_MULTI_TOOL.stack(&host, 1).unwrap();
            let charged = charging_bench::recharge(&host, &empty, 0.6).unwrap();
            let paid = charging_bench::discharge(&host, &charged, 0.3).unwrap();
            let owner = host.game.players.get_mut(1).unwrap();
            owner.persistent_data.insert("PlayerPersisted".into(), Tag::compound([
                ("slimefun:multitools", Tag::Byte(1)),
            ]));
            owner.slots.insert(slot, charged.clone());
            owner.slots.insert(other, charged.clone());
            let use_air = |host: &mut click_fixture::Fixture, stack: &mod_api::ItemStack| {
                let click = ItemClick::from(mod_api::__private::built::ItemClick {
                    side: LogicalSide::Server, dimension: LevelDimension::Overworld, pos: POS,
                    hand, stack, player: 1, player_entity_id: 1,
                });
                let mut result = InteractionResult::Pass;
                let flow = plugin.right_click_item(HostSide::Server(host), &mut RightClickItemEvent {
                    click: &click, cancellation_result: &mut result, cancelled: false,
                });
                (flow, result)
            };
            let consumed = (Flow::Cancel, InteractionResult::Consume);
            let default = TriState::Default;
            // A prior veto is also honored by the predicted air packet.
            host.block_click(&plugin, hand, default, TriState::False, false, Some(&charged));
            assert_eq!(use_air(&mut host, &charged), (Flow::Cancel, InteractionResult::Pass));
            assert_eq!(host.game.players.get(1).unwrap().slots[&slot], charged);
            // A chest cancels filling, but activation still costs 0.3 J.
            host.blocks = &[(POS, "minecraft:chest")];
            assert_eq!(host.block_click(&plugin, hand, default, default, false, Some(&charged)).0, consumed);
            assert_eq!(use_air(&mut host, &paid), consumed);
            assert_eq!((host.xp_levels, host.fills), (2, 0));
            assert_eq!(host.game.players.get(1).unwrap().slots[&slot], paid);
            // Paper consumes the event stack, even when it is a creative player's tool.
            assert_eq!(use_air(&mut host, &paid), consumed);
            assert_eq!((host.xp_levels, host.fills), (1, 1));
            let slots = &host.game.players.get(1).unwrap().slots;
            assert_eq!(slots[&other], charged);
            assert!(!slots.contains_key(&slot));
            assert_eq!(slots.values().filter(|s| FILLED_FLASK_OF_KNOWLEDGE.matches(&host, s))
                .map(|s| s.count()).sum::<u32>(), 1);
            assert_eq!(use_air(&mut host, &paid), consumed);
            assert_eq!((host.xp_levels, host.fills), (1, 1));
        }
    }

    #[test]
    fn portable_teleporter_ignores_the_predicted_air_click_but_allows_the_next_use() {
        use click_fixture::POS;
        use mod_api::{ItemClick, LevelDimension, LogicalSide};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let plugin = Slimefun::default();
        plugin.guide.configure_languages(Some(&toml::from_str(
            "language = 'zh-CN'\nauto-detect-language = false",
        ).unwrap()));
        for (mode, hand, slot) in [
            (GameMode::Survival, Hand::Main, 0),
            (GameMode::Creative, Hand::Off, -106),
            (GameMode::Adventure, Hand::Main, 0),
            (GameMode::Adventure, Hand::Off, -106),
        ] {
            let mut host = click_world();
            host.game.players.acting = Some(1);
            host.mode = Some(mode);
            host.blocks = &[(POS, "minecraft:chest")];
            let held = gps_transport::PORTABLE_TELEPORTER.stack(&host, 1).unwrap();
            let player = host.game.players.get_mut(1).unwrap();
            player.slots.insert(slot, held.clone());
            player.persistent_data.insert(
                "PlayerPersisted".into(),
                mod_api::Tag::compound([("slimefun:portable_teleporter", mod_api::Tag::Byte(1))]),
            );
            let ((flow, result), _) = host.block_click(
                &plugin, hand, TriState::Default, TriState::Default, false, Some(&held),
            );
            assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Consume));
            let air = ItemClick::from(mod_api::__private::built::ItemClick {
                side: LogicalSide::Server, dimension: LevelDimension::Overworld, pos: POS,
                hand, stack: &held, player: 1, player_entity_id: 1,
            });
            assert_eq!(host.handler_messages.len(), 1);
            assert!(host.handler_messages[0].plain().contains("电量不足"));
            for count in [1, 2] {
                let mut result = InteractionResult::Pass;
                let flow = plugin.right_click_item(HostSide::Server(&mut host), &mut RightClickItemEvent {
                    click: &air, cancellation_result: &mut result, cancelled: false,
                });
                assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Consume));
                assert_eq!(host.handler_messages.len(), count);
                assert_eq!(host.game.players.get(1).unwrap().slots[&slot], held);
            }
            host.mode = Some(GameMode::Spectator);
            assert_eq!(host.block_click(&plugin, hand, TriState::Default, TriState::Default, false, Some(&held)).0.0, Flow::Continue);
            host.mode = Some(mode);
            assert_eq!(host.block_click(&plugin, hand, TriState::Default, TriState::False, false, Some(&held)).0.0, Flow::Continue);
            assert_eq!(host.handler_messages.len(), 2);
        }
    }

    #[test]
    fn cargo_and_hoppers_use_separate_rules_at_the_same_inventory_endpoints() {
        use click_fixture::POS;
        const SOURCE: [i32; 3] = [0, 65, 0];
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut host = click_world();
        host.game.level.block_entity(POS);
        let flask = factory::experience_collector::FLASK_OF_KNOWLEDGE.stack(&host, 1).unwrap();
        let item = flask.item().id(&host);
        let transfer = |host: &click_fixture::Fixture| {
            let first = slimefun.inventory_move_item(host, &mut mod_api::InventoryMoveItemEvent {
                source: SOURCE, destination: POS, item: &item, cancelled: false,
            });
            if first == Flow::Cancel {
                return first;
            }
            slimefun.inventory_stack_move(host, &mut mod_api::InventoryStackMoveEvent {
                dimension: "minecraft:overworld", source: SOURCE, destination: POS,
                stack: &flask, cancelled: false,
            })
        };
        for machine in [false, true] {
            if machine {
                host.blocks = &[(SOURCE, "minecraft:hopper"), (POS, "minecraft:furnace")];
                host.saved_network = Some(mod_api::Compound::from([
                    ("id".into(), mod_api::Tag::String("ELECTRIC_FURNACE".into())),
                ]));
            } else {
                host.blocks = &[(SOURCE, "minecraft:hopper"), (POS, "minecraft:brewing_stand")];
            }
            assert_eq!(transfer(&host), Flow::Cancel);
            network_runtime::with_cargo_check(
                host.game.level.level(), SOURCE, POS, item.clone(), &flask, || {
                    assert_eq!(transfer(&host), Flow::Continue);
                    assert_eq!(transfer(&host), Flow::Cancel);
                },
            );
            assert_eq!(transfer(&host), Flow::Cancel);
        }
    }

    #[test]
    fn hopper_insertion_checks_machine_family_carrier_and_direction() {
        use click_fixture::POS;
        const SOURCE: [i32; 3] = [0, 65, 0];
        const FURNACE: &[([i32; 3], &str)] = &[(SOURCE, "minecraft:hopper"), (POS, "minecraft:furnace")];
        const SMOKER: &[([i32; 3], &str)] = &[(SOURCE, "minecraft:hopper"), (POS, "minecraft:smoker")];
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut host = click_world();
        host.game.level.block_entity(POS);
        let transfer = |host: &click_fixture::Fixture, source, destination| {
            slimefun.inventory_move_item(host, &mut mod_api::InventoryMoveItemEvent {
                source, destination, item: "minecraft:iron_ingot", cancelled: false,
            })
        };
        host.blocks = FURNACE;
        assert_eq!(transfer(&host, SOURCE, POS), Flow::Continue);
        for id in [
            "ELECTRIC_FURNACE", "ELECTRIC_FURNACE_2", "ELECTRIC_FURNACE_3",
            "ELECTRIC_ORE_GRINDER", "ELECTRIC_ORE_GRINDER_2", "ELECTRIC_ORE_GRINDER_3",
            "ELECTRIC_INGOT_PULVERIZER", "ELECTRIC_SMELTERY", "ELECTRIC_SMELTERY_2",
            "AUTO_DRIER", "AUTO_BREWER",
        ] {
            let smoker = matches!(id, "AUTO_BREWER" | "AUTO_DRIER");
            host.saved_network = Some(mod_api::Compound::from([("id".into(), mod_api::Tag::String(id.into()))]));
            host.blocks = if smoker { SMOKER } else { FURNACE };
            assert_eq!(transfer(&host, SOURCE, POS), Flow::Cancel, "{id}");
            assert_eq!(transfer(&host, POS, SOURCE), Flow::Continue, "{id}");
            host.blocks = if smoker { FURNACE } else { SMOKER };
            assert_eq!(transfer(&host, SOURCE, POS), Flow::Continue, "{id}");
            host.blocks = if smoker {
                &[(SOURCE, "minecraft:chest"), (POS, "minecraft:smoker")]
            } else {
                &[(SOURCE, "minecraft:dropper"), (POS, "minecraft:furnace")]
            };
            assert_eq!(transfer(&host, SOURCE, POS), Flow::Continue, "{id}");
        }
        host.blocks = FURNACE;
        host.saved_network = Some(mod_api::Compound::from([("id".into(), mod_api::Tag::String("ENHANCED_FURNACE".into()))]));
        assert_eq!(transfer(&host, SOURCE, POS), Flow::Continue);
    }

    #[test]
    fn cauldron_protects_only_slimefun_leather_and_respects_prior_vetoes() {
        use TriState::{Default, False};
        use click_fixture::POS;
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        slimefun.guide.configure_languages(Some(&toml::from_str(
            "language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '[SF] '"
        ).unwrap()));
        let mut host = click_world();
        host.game.players.acting = Some(1);
        host.game.players.get_mut(1).unwrap().persistent_data.insert(
            "PlayerPersisted".into(),
            mod_api::Tag::compound([("slimefun:glowstone_armor", mod_api::Tag::Byte(1))]),
        );
        for piece in [
            armor_forge::GLOWSTONE_HELMET, armor_forge::GLOWSTONE_CHESTPLATE,
            armor_forge::GLOWSTONE_LEGGINGS, armor_forge::GLOWSTONE_BOOTS,
        ] {
            let armor = piece.stack(&host, 1).unwrap();
            let plain = items::Kind::Vanilla(piece.material()).stack(&host, 1).unwrap();
            for hand in [Hand::Main, Hand::Off] {
                for blocks in [&[(POS, "minecraft:cauldron")], &[(POS, "minecraft:water_cauldron")]] {
                    host.blocks = blocks;
                    assert_eq!(host.block_click(&slimefun, hand, Default, Default, false, Some(&armor)),
                               ((Flow::Cancel, InteractionResult::Consume), (False, False)));
                    let text = host.handler_messages.pop().unwrap().plain();
                    assert!(text.starts_with("[SF] ") && text.contains("洗去 Slimefun 物品的颜色"), "{text}");
                    for (block, item, cancelled, stack) in [
                        (Default, Default, false, &plain), (Default, False, false, &armor),
                        (False, Default, false, &armor), (Default, Default, true, &armor),
                    ] {
                        let ((flow, _), _) = host.block_click(&slimefun, hand, block, item, cancelled, Some(stack));
                        assert_eq!(flow, Flow::Continue);
                        assert!(host.handler_messages.is_empty());
                    }
                }
                host.blocks = &[(POS, "minecraft:lava_cauldron")];
                let ((flow, _), _) = host.block_click(&slimefun, hand, Default, Default, false, Some(&armor));
                assert_eq!(flow, Flow::Continue);
                assert!(host.handler_messages.is_empty());
            }
        }
    }

    #[test]
    fn golem_healing_and_piglin_barter_keep_alloys_in_either_hand_but_allow_vanilla() {
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        slimefun.guide.configure_languages(Some(&toml::from_str(
            "language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '[SF] '"
        ).unwrap()));
        let mut host = click_world();
        host.game.players.acting = Some(1);
        host.game.players.get_mut(1).unwrap().persistent_data.insert(
            "PlayerPersisted".into(),
            mod_api::Tag::compound([
                ("slimefun:steel", mod_api::Tag::Byte(1)),
                ("slimefun:gold_carats", mod_api::Tag::Byte(1)),
            ]),
        );
        for (kind, ingredient, notice) in [
            ("minecraft:iron_golem", items::STEEL_INGOT, "铁傀儡"),
            ("minecraft:piglin", items::GOLD_6K, "猪灵"),
        ] {
            let alloy = ingredient.stack(&host, 3).unwrap();
            let vanilla = items::Kind::Vanilla(ingredient.material()).stack(&host, 3).unwrap();
            for hand in [Hand::Main, Hand::Off] {
                for (stack, expected) in [
                    (None, None),
                    (Some(&vanilla), None),
                    (Some(&alloy), Some(InteractionResult::Consume)),
                ] {
                    let answer = slimefun.entity_interact(HostSide::Server(&mut host),
                        &mut mod_api::EntityInteractEvent {
                            dimension: "minecraft:overworld", entity: 2, kind, hand, stack,
                        });
                    assert_eq!(answer, expected);
                    if expected.is_some() {
                        let message = host.handler_messages.pop().unwrap().plain();
                        assert!(message.starts_with("[SF] ") && message.contains(notice), "{message}");
                    }
                    assert!(host.handler_messages.is_empty());
                }
            }
        }
    }

    #[test]
    fn adventure_auto_crafters_respect_the_hand_block_veto_and_machine_permission() {
        use TriState::{Default, False};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut host = click_world();
        host.mode = Some(GameMode::Adventure);
        host.crouching = false;
        for id in ["VANILLA_AUTO_CRAFTER", "ARMOR_AUTO_CRAFTER", "ENHANCED_AUTO_CRAFTER"] {
            host.mark_crafter(id);
            assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, None),
                ((Flow::Cancel, InteractionResult::Consume), (False, False)), "{id}");
            assert!(host.handler_messages.pop().unwrap().plain().contains("above a chest"));
        }
        for mode in [Some(GameMode::Spectator), None] {
            host.mode = mode;
            assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, None).0,
                (Flow::Continue, InteractionResult::Pass));
        }
        host.mode = Some(GameMode::Adventure);
        let pills = zombie_pills::MAGICAL_ZOMBIE_PILLS.stack(&host, 1).unwrap();
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, true, Some(&pills)).0,
            (Flow::Continue, InteractionResult::Fail));
        for (hand, block) in [(Hand::Main, False), (Hand::Off, Default)] {
            assert_eq!(host.block_click(&slimefun, hand, block, Default, false, Some(&pills)).0,
                (Flow::Cancel, InteractionResult::Fail));
        }
        host.click_reply = Some(serde_json::json!({"use_item": "default", "use_block": "deny"}));
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, Some(&pills)).0,
            (Flow::Cancel, InteractionResult::Fail));
        host.click_reply = None;
        assert!(host.handler_messages.is_empty());
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, Some(&pills)).0,
            (Flow::Cancel, InteractionResult::Consume));
        assert!(host.handler_messages.pop().unwrap().plain().contains("above a chest"));
        assert!(slimefun.item_clicks.consume_fallthrough(&host, 1, Hand::Main, &pills));

        // Losing permission denies only the block. An allowed item still
        // runs normally and the ordinary block path cannot emit a second denial.
        slimefun.guide.item_permissions.configure(&r#"
            [item-permissions.ENHANCED_AUTO_CRAFTER]
            permission = "test.crafter"
        "#.parse().unwrap());
        for mode in [GameMode::Adventure, GameMode::Survival, GameMode::Creative] {
            host.mode = Some(mode);
            assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, None),
                ((Flow::Continue, InteractionResult::Pass), (False, Default)));
            assert_eq!(host.handler_messages.len(), 1);
            assert!(!host.handler_messages.pop().unwrap().plain().contains("above a chest"));
            assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, Some(&pills)).0,
                (Flow::Cancel, InteractionResult::Fail));
            assert_eq!(host.handler_messages.len(), 1);
            host.handler_messages.clear();
        }
    }

    #[test]
    fn auto_crafter_requires_an_accepted_block_menu_before_recording_a_selection() {
        use click_fixture::{Fixture, POS};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut host = click_world();
        host.mode = Some(GameMode::Adventure);
        host.mark_crafter("ENHANCED_AUTO_CRAFTER");
        const BELOW: [i32; 3] = [0, 63, 0];
        host.blocks = &[(POS, "minecraft:player_head"), (BELOW, "minecraft:chest")];
        host.game.level.block_entity(BELOW).with_items(27);
        let meter = energy_gadgets::MULTIMETER.stack(&host, 1).unwrap();
        host.game.players.get_mut(1).unwrap().slots.insert(0, meter.clone());
        let before = host.game.attachments.to_nbt();
        let preview = |host: &mut Fixture| {
            let (answer, _) = host.block_click(
                &slimefun, Hand::Main, TriState::Default, TriState::Default, false, Some(&meter),
            );
            assert_eq!(answer, (Flow::Cancel, InteractionResult::Consume));
        };
        let control = |host: &mut Fixture, window, button, mode| {
            auto_crafter::clicked(&slimefun.guide, host, &mod_api::MenuClickedEvent {
                uuid: 1, slot: 49, button, mode, window,
            });
        };
        let confirm = |host: &mut Fixture, window| control(host, window, 0, 0);
        // An initial veto never installs a viewer. A second veto can come
        // after the preview opened, before the host has closed that preview.
        preview(&mut host);
        confirm(&mut host, 41);
        assert_eq!((host.menu_attempts, host.closes), (1, 0));
        host.next_window = Some(41);
        preview(&mut host);
        confirm(&mut host, 41);
        assert_eq!((host.menu_attempts, host.closes), (3, 1));
        assert_eq!(host.active_window, None);
        host.next_window = Some(42);
        confirm(&mut host, 41);
        assert_eq!(host.next_window, Some(42));
        assert_eq!(host.game.attachments.to_nbt(), before);
        assert!(host.handler_messages.is_empty());

        preview(&mut host);
        host.mode = Some(GameMode::Spectator);
        confirm(&mut host, 42);
        assert_eq!((host.menu_attempts, host.closes), (4, 2));
        host.mode = Some(GameMode::Adventure);
        confirm(&mut host, 42);
        assert_eq!(host.menu_attempts, 4);
        assert_eq!(host.game.attachments.to_nbt(), before);

        // A policy callback can change the player's mode while accepting
        // the replacement. Neither window may remain active or writable.
        host.next_window = Some(43);
        preview(&mut host);
        host.next_window = Some(44);
        host.mode_on_open = Some(GameMode::Spectator);
        confirm(&mut host, 43);
        assert_eq!(host.active_window, None);
        assert_eq!(host.game.attachments.to_nbt(), before);
        host.mode = Some(GameMode::Adventure);
        confirm(&mut host, 43);
        confirm(&mut host, 44);
        assert_eq!(host.menu_attempts, 6);
        host.handler_messages.clear();
        host.next_window = Some(45);
        preview(&mut host);
        host.next_window = Some(46);
        // Drag packets do not dispatch a button action. Shift-click
        // on the confirm button behaves like an ordinary click.
        control(&mut host, 45, 1, 5);
        assert_eq!(host.next_window, Some(46));
        assert_eq!(host.game.attachments.to_nbt(), before);
        control(&mut host, 45, 0, 1);
        assert_eq!(host.active_window, Some(46));
        assert_ne!(host.game.attachments.to_nbt(), before);
        assert!(host.handler_messages.pop().unwrap().plain().contains("successfully set the recipe"));
        assert_eq!(host.game.players.get(1).unwrap().slots.get(&0), Some(&meter));

        // A player can lose container access after opening the controls.
        // A veto of pause, enable or remove preserves the previous state.
        host.crouching = false;
        host.game.players.get_mut(1).unwrap().slots.remove(&0);
        let inspect = |host: &mut Fixture, window| {
            host.next_window = Some(window);
            let (answer, _) = host.block_click(
                &slimefun, Hand::Main, TriState::Default, TriState::Default, false, None,
            );
            assert_eq!(answer, (Flow::Cancel, InteractionResult::Consume));
            assert_eq!(host.active_window, Some(window));
        };
        slimefun.guide.configure_languages(Some(&toml::from_str(
            "language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '[SF] '"
        ).unwrap()));
        for (window, button, message) in [
            (47, 0, "[SF] 成功关闭了自动合成机"),
            (50, 0, "[SF] 成功重启了自动合成机"),
            (53, 1, "[SF] 成功从此机器中删除了先前的合成配方"),
        ] {
            let previous = host.game.attachments.to_nbt();
            inspect(&mut host, window);
            control(&mut host, window, button, 0);
            assert_eq!(host.active_window, None);
            assert_eq!(host.game.attachments.to_nbt(), previous);
            assert!(host.handler_messages.is_empty());
            inspect(&mut host, window + 1);
            host.next_window = Some(window + 2);
            control(&mut host, window + 1, button, 1);
            assert_eq!(host.active_window, None);
            assert_ne!(host.game.attachments.to_nbt(), previous);
            assert!(host.handler_messages.pop().unwrap().plain().contains(message));
        }
    }

    #[test]
    fn adventure_meter_uses_secondary_action_not_the_crouching_pose() {
        use TriState::{Default, False};
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut host = click_world();
        host.mark_crafter("ENHANCED_AUTO_CRAFTER");
        host.mode = Some(GameMode::Adventure);
        let meter = energy_gadgets::MULTIMETER.stack(&host, 1).unwrap();
        host.game.players.get_mut(1).unwrap().slots.insert(0, meter.clone());
        host.crouching = true;
        host.shift_key = Some(false);
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, False, false, Some(&meter)).0,
            (Flow::Continue, InteractionResult::Pass));
        assert!(host.handler_messages.is_empty());
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, Some(&meter)).0,
            (Flow::Cancel, InteractionResult::Consume));
        assert_eq!(host.handler_messages.len(), 3);
        assert!(host.handler_messages[1].plain().contains("12 J"));
        host.handler_messages.clear();
        slimefun.guide.configure_languages(Some(&toml::from_str(
            "language = 'zh-CN'\nauto-detect-language = false\nchat-prefix = '[SF] '"
        ).unwrap()));
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, Some(&meter)).0,
            (Flow::Cancel, InteractionResult::Consume));
        assert_eq!(host.handler_messages.len(), 3);
        let reading = host.handler_messages[1].plain();
        assert!(reading.starts_with("已储存的能源: 12 J / ") && reading.ends_with(" J"), "{reading}");
        assert!(!reading.contains('%'));
        host.handler_messages.clear();
        slimefun.guide.configure_languages(None);
        host.crouching = false;
        host.shift_key = Some(true);
        assert_eq!(host.block_click(&slimefun, Hand::Main, Default, Default, false, Some(&meter)),
            ((Flow::Cancel, InteractionResult::Consume), (False, False)));
        assert_eq!(host.handler_messages.len(), 1);
        assert!(host.handler_messages[0].plain().contains("above a chest"));
        assert_eq!(host.game.players.get(1).unwrap().slots.get(&0), Some(&meter));
    }

    #[test]
    fn multiblock_listener_admits_main_hand_clicks_and_respects_prior_denials() {
        use click_fixture::*;
        use mod_api::{
            BlockStateRecord, Identifier, ItemStack, LevelDimension, LogicalSide,
            prelude::{ItemsHost, KeysHost, PlayersHost},
        };
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let slimefun = Slimefun::default();
        let mut host = click_world();
        let click = |host: &mut Fixture, hand, block, item, cancelled, stack| {
            host.block_click(&slimefun, hand, block, item, cancelled, stack).0
        };
        let ordinary_stack = ItemStack::new(
            host.item_key(&Identifier::parse("minecraft:stick").unwrap())
                .unwrap(),
            1,
        )
        .unwrap();
        for (blocks, machine) in [
            (WORKBENCH, "ENHANCED_CRAFTING_TABLE"),
            (SAW, "TABLE_SAW"),
            (MINER, "ADVANCED_INDUSTRIAL_MINER"),
        ] {
            host.blocks = blocks;
            assert_eq!(
                click(
                    &mut host,
                    Hand::Main,
                    TriState::Default,
                    TriState::Default,
                    false,
                    Some(&ordinary_stack),
                ),
                (Flow::Cancel, InteractionResult::Consume)
            );
            assert!(host.handler_messages.is_empty());
            assert_eq!(host.events, [serde_json::json!({
                "player": "00000000-0000-0000-0000-000000000001",
                "dimension": "minecraft:overworld",
                "multiblock": machine,
                "position": POS,
                "face": FACE,
            })]);
            host.events.clear();
        }

        host.blocks = &[];
        assert_eq!(
            click(
                &mut host,
                Hand::Main,
                TriState::Default,
                TriState::Default,
                false,
                None,
            ),
            (Flow::Continue, InteractionResult::Pass)
        );
        host.blocks = WORKBENCH;
        for (hand, use_block, cancelled, prior) in [
            (Hand::Off, TriState::Default, false, InteractionResult::Pass),
            (Hand::Main, TriState::False, false, InteractionResult::Pass),
            (Hand::Main, TriState::Default, true, InteractionResult::Fail),
        ] {
            assert_eq!(
                click(
                    &mut host,
                    hand,
                    use_block,
                    TriState::Default,
                    cancelled,
                    Some(&ordinary_stack),
                ),
                (Flow::Continue, prior)
            );
        }
        assert!(host.events.is_empty());
        assert!(host.handler_messages.is_empty());

        let pills = zombie_pills::MAGICAL_ZOMBIE_PILLS.stack(&host, 1).unwrap();
        assert_eq!(
            click(
                &mut host,
                Hand::Main,
                TriState::Default,
                TriState::Default,
                false,
                Some(&pills),
            ),
            (Flow::Cancel, InteractionResult::Fail)
        );
        assert!(host.events.is_empty());
        assert!(host.handler_messages.is_empty());

        host.crouching = false;
        host.veto = false;
        assert_eq!(
            click(
                &mut host,
                Hand::Main,
                TriState::Default,
                TriState::False,
                false,
                Some(&ordinary_stack),
            ),
            (Flow::Cancel, InteractionResult::Consume)
        );
        assert_eq!(host.events.len(), 1);
        assert_eq!(host.handler_messages.len(), 1);

        host.events.clear();
        host.handler_messages.clear();
        host.veto = true;
        host.click_reply = Some(serde_json::json!({"use_item": "deny", "use_block": "allow"}));
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&pills)),
            (Flow::Cancel, InteractionResult::Consume));
        assert_eq!(host.events.len(), 1);
        let (context, _) = host.click_events.last().unwrap();
        assert_eq!(context["slimefun_item"], "MAGICAL_ZOMBIE_PILLS");

        host.events.clear();
        host.click_reply = Some(serde_json::json!({"use_item": "allow", "use_block": "deny"}));
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&pills)),
            (Flow::Cancel, InteractionResult::Fail));
        assert!(host.events.is_empty());
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::False, false, Some(&pills)),
            (Flow::Continue, InteractionResult::Pass));
        assert!(host.events.is_empty());

        let player = host.player(1).unwrap();
        let air = mod_api::ItemClick::from(mod_api::__private::built::ItemClick {
            side: LogicalSide::Server,
            dimension: LevelDimension::Overworld,
            pos: POS,
            hand: Hand::Main,
            stack: &pills,
            player: 1,
            player_entity_id: 1,
        });
        host.click_reply = Some(serde_json::json!({"use_item": "deny", "use_block": "allow"}));
        for continuation in [true, false] {
            let count = host.click_events.len();
            let mut result = InteractionResult::Pass;
            let flow = slimefun.right_click_item(HostSide::Server(&mut host), &mut RightClickItemEvent {
                click: &air, cancellation_result: &mut result, cancelled: false,
            });
            assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Pass));
            assert_eq!(host.click_events.len(), count + usize::from(!continuation));
        }
        let (context, proposal) = host.click_events.last().unwrap();
        assert_eq!(context["action"], "RIGHT_CLICK_AIR");
        assert_eq!(context["position"], serde_json::Value::Null);
        assert_eq!(proposal["use_block"], "deny");

        let stack = items::OUTPUT_CHEST.stack(&host, 2).unwrap();
        let state = BlockStateRecord::new(host.block_key("minecraft:chest").unwrap(), 0).into();
        let capture = mod_api::BlockItemPlacePreEvent {
            stack: &stack, player, pos: POS, clicked_pos: [0, 63, 0], state, face: mod_api::BlockFace::Up,
        };
        let mut placement = mod_api::EntityPlaceEvent {
            placer: Some(player.entity()), pos: mod_api::BlockPos::new(0, 64, 0), state,
            placed_against: state, placement: mod_api::Placement::Single, cancelled: true,
        };
        let pending = &slimefun.block_event_placements;
        pending.capture(&mut host, &capture);
        assert_eq!(pending.finish(&mut host, &placement, player, &slimefun.guide), Flow::Continue);
        placement.cancelled = false;
        assert_eq!(pending.finish(&mut host, &placement, player, &slimefun.guide), Flow::Continue);
        assert!(host.block_events.is_empty());
        pending.capture(&mut host, &capture);
        assert_eq!(pending.finish(&mut host, &placement, player, &slimefun.guide), Flow::Cancel);
        let (topic, payload) = host.block_events.last().unwrap();
        assert_eq!(topic, "slimefun:block_place");
        assert_eq!(payload["slimefun_block"], "OUTPUT_CHEST");
        assert_eq!(payload["item"]["count"], 2);

        host.blocks = &[(POS, "minecraft:chest")];
        host.game.level.block_entity(POS);
        host.game.players.acting = Some(player.uuid());
        host.marked_output = true;
        let mut experience = None;
        let mut breaking = mod_api::BreakBlockEvent { pos: POS, state, exp_to_drop: &mut experience, cancelled: true };
        assert_eq!(slimefun.break_block(&mut host, &mut breaking), Flow::Continue);
        assert_eq!(host.block_events.len(), 1);
        breaking.cancelled = false;
        assert_eq!(slimefun.break_block(&mut host, &mut breaking), Flow::Cancel);
        let (topic, payload) = host.block_events.last().unwrap();
        assert_eq!(topic, "slimefun:block_break");
        assert_eq!(payload["block"], "minecraft:chest");
        assert_eq!(payload["item"], serde_json::Value::Null);
        host.marked_output = false;
        let level = host.level;
        assert_eq!(block_events::placed_id(&mut host, level, POS), None);

        // Copper wire cannot turn into tripwire or open the clicked chest.
        // A prior cancellation or a denied item action remains authoritative.
        host.click_reply = None;
        let wire = items::COPPER_WIRE.stack(&host, 8).unwrap();
        for hand in [Hand::Main, Hand::Off] {
            assert_eq!(click(&mut host, hand, TriState::Default, TriState::Default, true, Some(&wire)),
                (Flow::Continue, InteractionResult::Fail));
            assert_eq!(click(&mut host, hand, TriState::Default, TriState::False, false, Some(&wire)),
                (Flow::Continue, InteractionResult::Pass));
            assert_eq!(click(&mut host, hand, TriState::Default, TriState::Default, false, Some(&wire)),
                (Flow::Cancel, InteractionResult::Fail));
            assert!(slimefun.item_clicks.consume_fallthrough(&host, 1, hand, &wire));
        }
        let air = mod_api::ItemClick::from(mod_api::__private::built::ItemClick {
            side: LogicalSide::Server, dimension: LevelDimension::Overworld, pos: POS,
            hand: Hand::Main, stack: &wire, player: 1, player_entity_id: 1,
        });
        let mut result = InteractionResult::Pass;
        let flow = slimefun.right_click_item(HostSide::Server(&mut host), &mut RightClickItemEvent {
            click: &air, cancellation_result: &mut result, cancelled: false,
        });
        assert_eq!((flow, result), (Flow::Cancel, InteractionResult::Consume));

        // Heavy Cream allows opening the chest, but cannot be thrown like
        // a regular snowball against a solid block or in the air.
        let use_air = |host: &mut Fixture, hand, stack: &ItemStack| {
            let air = mod_api::ItemClick::from(mod_api::__private::built::ItemClick {
                side: LogicalSide::Server, dimension: LevelDimension::Overworld, pos: POS,
                hand, stack, player: 1, player_entity_id: 1,
            });
            let mut result = InteractionResult::Pass;
            let flow = slimefun.right_click_item(HostSide::Server(host), &mut RightClickItemEvent {
                click: &air, cancellation_result: &mut result, cancelled: false,
            });
            (flow, result)
        };
        let cream = medical::HEAVY_CREAM.stack(&host, 1).unwrap();
        let consume = (Flow::Cancel, InteractionResult::Consume);
        let pass = (Flow::Continue, InteractionResult::Pass);
        let default = TriState::Default;
        host.crouching = false;
        assert_eq!(click(&mut host, Hand::Main, default, default, false, Some(&cream)), pass);
        assert_eq!(use_air(&mut host, Hand::Main, &cream), consume);
        host.blocks = &[(POS, "minecraft:iron_block")];
        assert_eq!(click(&mut host, Hand::Off, default, default, false, Some(&cream)), consume);

        // An empty flask always cancels its click. A chest, prior denial or
        // a predicted second packet must never consume a level or a bottle.
        use factory::experience_collector::{FILLED_FLASK_OF_KNOWLEDGE, FLASK_OF_KNOWLEDGE};
        let flask = FLASK_OF_KNOWLEDGE.stack(&host, 3).unwrap();
        host.game.players.get_mut(1).unwrap().slots.insert(-106, flask.clone());
        assert_eq!(click(&mut host, Hand::Off, default, TriState::False, false, Some(&flask)), pass);
        assert_eq!(use_air(&mut host, Hand::Off, &flask), (Flow::Cancel, InteractionResult::Pass));
        host.blocks = &[(POS, "minecraft:chest")];
        host.crouching = true;
        assert_eq!(click(&mut host, Hand::Off, default, default, false, Some(&flask)), consume);
        assert_eq!(use_air(&mut host, Hand::Off, &flask), consume);
        assert_eq!((host.xp_levels, host.fills), (2, 0));
        assert_eq!(host.game.players.get(1).unwrap().slots.get(&-106), Some(&flask));

        host.blocks = &[(POS, "minecraft:iron_block")];
        assert_eq!(click(&mut host, Hand::Off, default, default, false, Some(&flask)), consume);
        let remaining = FLASK_OF_KNOWLEDGE.stack(&host, 2).unwrap();
        assert_eq!((host.xp_levels, host.fills), (1, 1));
        assert_eq!(host.game.players.get(1).unwrap().slots.get(&-106), Some(&remaining));
        assert_eq!(use_air(&mut host, Hand::Off, &remaining), consume);
        assert_eq!((host.xp_levels, host.fills), (1, 1));
        assert_eq!(use_air(&mut host, Hand::Off, &remaining), consume);
        assert_eq!((host.xp_levels, host.fills), (0, 2));
        let last = FLASK_OF_KNOWLEDGE.stack(&host, 1).unwrap();
        assert_eq!(use_air(&mut host, Hand::Off, &last), consume);
        assert_eq!((host.xp_levels, host.fills), (0, 2));
        let slots = &host.game.players.get(1).unwrap().slots;
        assert_eq!(slots.get(&-106), Some(&last));
        assert_eq!(slots.values().filter(|s| FILLED_FLASK_OF_KNOWLEDGE.matches(&host, s))
            .map(ItemStack::count).sum::<u32>(), 2);
        host.game.players.get_mut(1).unwrap().slots.clear();

        // A later tagged stack takes priority over an earlier free slot or
        // an ordinary bottle of enchanting, even for a creative main hand.
        let plain = ItemStack::of(FILLED_FLASK_OF_KNOWLEDGE.stack(&host, 1).unwrap().item());
        let partial = FILLED_FLASK_OF_KNOWLEDGE.stack(&host, 63).unwrap();
        host.mode = Some(GameMode::Creative);
        host.xp_levels = 1;
        host.game.players.get_mut(1).unwrap().selected_slot = 7;
        let slots = &mut host.game.players.get_mut(1).unwrap().slots;
        slots.insert(7, last.clone());
        slots.insert(2, plain.clone());
        slots.insert(29, partial);
        assert_eq!(use_air(&mut host, Hand::Main, &last), consume);
        let slots = &host.game.players.get(1).unwrap().slots;
        assert_eq!(slots[&29].count(), 64);
        assert_eq!(slots[&2], plain);
        assert_eq!(slots.len(), 2);
        assert_eq!((host.xp_levels, host.fills), (0, 3));
        host.game.players.get_mut(1).unwrap().selected_slot = 0;
        host.mode = Some(GameMode::Survival);
        host.game.players.get_mut(1).unwrap().slots.clear();

        // The pills would normally fail a block click. A marked Auto-Crafter
        // handles them first, including the missing-storage case, and suppresses
        // the follow-up air packet. A denied use-block or off-hand click does not.
        use mod_api::{Attachments, Compound, Tag};
        host.mark_crafter("ENHANCED_AUTO_CRAFTER");
        assert_eq!(block_events::placed_id(&mut host, level, POS), Some("ENHANCED_AUTO_CRAFTER"));
        host.crouching = true;
        host.handler_messages.clear();
        for (hand, block) in [(Hand::Off, TriState::Default), (Hand::Main, TriState::False)] {
            assert_eq!(click(&mut host, hand, block, TriState::Default, false, Some(&pills)),
                (Flow::Cancel, InteractionResult::Fail));
        }
        assert!(host.handler_messages.is_empty());
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&pills)),
            (Flow::Cancel, InteractionResult::Consume));
        assert!(host.handler_messages.pop().unwrap().plain().contains("above a chest"));
        assert!(slimefun.item_clicks.consume_fallthrough(&host, 1, Hand::Main, &pills));
        assert!(!slimefun.item_clicks.consume_fallthrough(&host, 1, Hand::Main, &pills));

        // A normal click only inspects the machine. Paper never tries to
        // activate (or print a permission denial for) the held item here.
        host.crouching = false;
        slimefun.guide.item_permissions.configure(&r#"
            [item-permissions.MAGICAL_ZOMBIE_PILLS]
            permission = "test.pills"
        "#.parse().unwrap());
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&pills)),
            (Flow::Cancel, InteractionResult::Consume));
        assert_eq!(host.handler_messages.len(), 1);
        assert!(host.handler_messages[0].plain().contains("above a chest"));
        slimefun.guide.item_permissions.configure(&toml::Table::new());

        let meter = energy_gadgets::MULTIMETER.stack(&host, 1).unwrap();
        for crouching in [false, true] {
            host.crouching = crouching;
            host.handler_messages.clear();
            assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&meter)),
                (Flow::Cancel, InteractionResult::Consume));
            if crouching {
                assert_eq!(host.handler_messages.len(), 1);
                assert!(host.handler_messages[0].plain().contains("above a chest"));
            } else {
                assert_eq!(host.handler_messages.len(), 3);
                assert!(host.handler_messages[1].plain().contains("12 J"));
            }
        }
        host.game.players.get_mut(1).unwrap().slots.insert(0, wire.clone());
        host.handler_messages.clear();
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&wire)),
            (Flow::Cancel, InteractionResult::Consume));
        assert!(host.handler_messages.pop().unwrap().plain().contains("above a chest"));

        host.blocks = &[(POS, "minecraft:dispenser")];
        host.game.attachments = Attachments::from_nbt(Compound::from([(
            "slimefun".into(),
            Tag::compound([("ancient_altar_device", Tag::compound([("value", Tag::compound([
                ("id", Tag::String("ANCIENT_PEDESTAL".into())),
            ]))]))]),
        )]));
        assert_eq!(block_events::placed_id(&mut host, level, POS), Some("ANCIENT_PEDESTAL"));
        assert_eq!(click(&mut host, Hand::Main, TriState::Default, TriState::Default, false, Some(&wire)),
            (Flow::Cancel, InteractionResult::Consume));
        assert!(host.handler_messages.pop().unwrap().plain().contains("Pedestal is obstructed"));
        assert_eq!(host.game.players.get(1).unwrap().slots.get(&0), Some(&wire));
    }

    #[test]
    fn nether_pan_recipe_and_uses_have_the_paper_ingredients_and_targets() {
        assert_eq!(
            describe_recipe("NETHER_GOLD_PAN", Settings::default()),
            [
                "Enhanced Crafting Table | 1 × NETHER_GOLD_PAN | research nether_gold_pan",
                "- | - | -",
                "minecraft:nether_brick | GOLD_PAN | minecraft:nether_brick",
                "minecraft:nether_brick | minecraft:nether_brick | minecraft:nether_brick",
            ],
        );
        assert!(describe_recipe("ghast_tear", Settings::default()).iter().any(|line| line ==
            "Nether Gold Pan | minecraft:soul_sand or minecraft:soul_soil -> 1 × minecraft:ghast_tear (2%)"
        ));
        assert_eq!(recipes::NETHER_GOLD_PAN_RESEARCH.cost, 8);
    }

    #[test]
    fn recipe_lookup_reports_normalized_paper_pan_chances_and_omits_zero_weights() {
        let mut settings = Settings::default();
        let config = r#"
            [items.GOLD_PAN.chance]
            FLINT = 0
            CLAY = 1
            SIFTED_ORE = 0
            IRON_NUGGET = 7
        "#
        .parse::<toml::Table>()
        .unwrap();
        settings.pan_weights.read_config(config.get("items"));
        assert!(
            describe_recipe("clay_ball", settings)
                .iter()
                .any(|line| line
                    == "Electric Gold Pan | minecraft:gravel -> 1 × minecraft:clay_ball (12.5%)")
        );
        assert!(
            !describe_recipe("flint", settings)
                .iter()
                .any(|line| line.starts_with("Electric Gold Pan |"))
        );
    }

    #[test]
    fn disabled_cargo_manager_has_no_recipe_but_ordinary_cargo_nodes_do() {
        let tickers = ticker_policy::Tickers::disabled();
        assert_eq!(
            describe_available_recipe("cargo_manager", Settings::default(), tickers),
            ["This item has been disabled."]
        );
        assert!(
            describe_available_recipe("CARGO_NODE_INPUT", Settings::default(), tickers)
                .iter()
                .any(|line| line.contains("Enhanced Crafting Table | 2 × CARGO_NODE_INPUT"))
        );
    }

    #[test]
    fn recipe_lookup_reports_the_configured_ore_yield() {
        let normal = describe_recipe(
            "diamond",
            Settings {
                double_ores: false,
                ..Settings::default()
            },
        );
        assert!(
            normal
                .iter()
                .any(|line| line
                    == "Ore Crusher | 1 × minecraft:diamond_ore -> 1 × minecraft:diamond")
        );

        let double = describe_recipe("diamond", Settings::default());
        assert!(
            double
                .iter()
                .any(|line| line
                    == "Ore Crusher | 1 × minecraft:diamond_ore -> 2 × minecraft:diamond")
        );
    }
}
