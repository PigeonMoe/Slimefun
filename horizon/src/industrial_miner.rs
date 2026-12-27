// SPDX-License-Identifier: GPL-3.0-only

use std::{
    ops::Range,
    sync::{Mutex, OnceLock},
};

use mod_api::{
    BlockState, BlockUpdateFlags, Capability, ChunkRef, Host, HostBlockStates, HostTransaction,
    ITEMS, Identifier, ItemResource, ItemStack, LevelRef, ParticleKey, ParticleOptions, PlayerRef,
    Registrar, ResourceHandler, ServerHost, SoundSource, Text, TicketController, TicketOwner,
    Transaction, ValidateTicketsEvent,
};

use crate::{
    fuel_generators::BUCKET_OF_FUEL, guide::Guide, heated_pressure::BUCKET_OF_OIL, items::Kind,
    machine::{chest_half_slots, deposit_into, multiblock_interaction_cancelled},
    random::Rolls,
    recipes::Research,
};

type Pos = [i32; 3];
const UP: Pos = [0, 1, 0];
const DOWN: Pos = [0, -1, 0];

static SMOKE: OnceLock<ParticleKey> = OnceLock::new();
static TICKETS: OnceLock<TicketController> = OnceLock::new();

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let _ = SMOKE.set(registrar.particle_key("minecraft:smoke"));
    let _ = TICKETS.set(registrar.register_ticket_controller("industrial_miner", true));
}

pub(crate) fn validate_tickets(event: &mut ValidateTicketsEvent<'_>) {
    if TICKETS.get() == Some(&event.controller) {
        // A Paper mining task lives only until the server stops.
        for (pos, _) in event.validation.block_tickets() {
            event.validation.remove_block_tickets(pos);
        }
    }
}

pub(crate) const RESEARCH: Research = Research {
    id: "industrial_miner",
    name: "Industrial Mining",
    cost: 28,
};
pub(crate) const ADVANCED_RESEARCH: Research = Research {
    id: "advanced_industrial_miner",
    name: "Better Mining",
    cost: 36,
};

#[derive(Clone, Copy, Default)]
struct Rules {
    ancient_debris: bool,
    exclude_deepslate: bool,
}

impl Rules {
    fn from_config(table: &toml::Table, section: &str) -> Self {
        let settings = table.get(section).and_then(toml::Value::as_table);
        let enabled = |name| {
            settings
                .and_then(|table| table.get(name))
                .and_then(toml::Value::as_bool)
        };
        Self {
            ancient_debris: enabled("can-mine-ancient-debris").unwrap_or(false),
            exclude_deepslate: !enabled("can-mine-deepslate-ores").unwrap_or(true),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Piston(usize, bool),
    Fuel,
    Scan,
}

use Stage::{Fuel, Piston, Scan};

// The delays are relative to the previous operation in Paper's TaskQueue.
const WARMUP: &[(i64, Stage)] = &[
    (4, Piston(0, true)),
    (10, Piston(0, false)),
    (8, Piston(1, true)),
    (10, Piston(1, false)),
    (0, Fuel),
    (6, Piston(0, true)),
    (9, Piston(0, false)),
    (4, Piston(1, true)),
    (7, Piston(1, false)),
    (3, Piston(0, true)),
    (5, Piston(0, false)),
    (2, Piston(1, true)),
    (4, Piston(1, false)),
    (1, Piston(0, true)),
    (3, Piston(0, false)),
    (1, Piston(1, true)),
    (2, Piston(1, false)),
];
const CYCLE: &[(i64, Stage)] = &[
    (1, Piston(0, true)),
    (3, Piston(0, false)),
    (1, Piston(1, true)),
    (3, Piston(1, false)),
    (0, Scan),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stopped {
    Finished,
    NoFuel,
    Denied,
    Full,
    Destroyed,
    PistonDirection,
    PistonBlocked,
}

impl Stopped {
    fn key(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::NoFuel => "no-fuel",
            Self::Denied => "no-permission",
            // The Paper translation bundles call this full-chest.
            Self::Full => "full-chest",
            Self::Destroyed => "destroyed",
            Self::PistonDirection => "piston-facing",
            Self::PistonBlocked => "piston-space",
        }
    }

    fn notify(self, host: &mut dyn ServerHost, guide: &Guide, owner: u128, mined: u32) {
        let Some(player) = host.player(owner) else {
            return;
        };
        if self == Self::Finished {
            let _ = player.play_sound(
                host,
                "minecraft:entity.arrow.hit_player",
                SoundSource::Players,
                0.4,
                1.0,
            );
        }
        let message = miner_notice(guide, host, player, self.key(), mined);
        let _ = player.tell(host, message);
    }
}

fn miner_notice(guide: &Guide, host: &dyn Host, player: PlayerRef, key: &str, mined: u32) -> Text {
    let message = guide
        .player_language(host, player)
        .command_message(&format!("machines.INDUSTRIAL_MINER.{key}"));
    guide.prefixed_message(&message.replace("%ores%", &mined.to_string()))
}

struct MinerChest {
    level: LevelRef,
    pos: Pos,
    handler: Capability<dyn ResourceHandler<ItemResource>>,
    slots: Range<usize>,
}

impl MinerChest {
    fn at(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) -> Result<Self, Stopped> {
        if !is_block(host, level, pos, "minecraft:chest") {
            return Err(Stopped::Destroyed);
        }
        let handler = level.capability(host, &ITEMS, pos, None).ok_or(Stopped::Destroyed)?;
        let slots = chest_half_slots(handler.size(host), || level.block_property(host, pos, "type"))
            .ok_or(Stopped::Destroyed)?;
        Ok(Self {
            level,
            pos,
            handler,
            slots,
        })
    }

    // Paper's Chest.getBlockInventory() returns just the half above this miner.
    fn consume_fuel(&self, host: &mut dyn ServerHost, advanced: bool) -> Result<u32, Stopped> {
        host.transaction(|host, tx| self.take_fuel(host, tx, advanced))
    }

    fn take_fuel(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        advanced: bool,
    ) -> Result<u32, Stopped> {
        let (slot, resource, fuel) = self
            .slots
            .clone()
            .find_map(|slot| {
                let resource = self.handler.resource(host, slot)?;
                let stack = resource.to_stack(1)?;
                let fuel = fuel_duration(host, &stack, advanced, |kind| {
                    crate::android_machine::matches_fuel(host, kind, &stack)
                })?;
                Some((slot, resource, fuel))
            })
            .ok_or(Stopped::NoFuel)?;
        if self.handler.extract(host, tx, slot, &resource, 1) != 1 {
            return Err(Stopped::NoFuel);
        }
        if advanced {
            let bucket = Kind::Vanilla("minecraft:bucket")
                .stack(host, 1)
                .ok_or(Stopped::Destroyed)?;
            // Oil and fuel buckets stack. Taking one may not free an empty slot.
            if self.deposit(host, tx, &bucket) != 0 {
                return Err(Stopped::Full);
            }
        }
        Ok(fuel)
    }

    fn mine(
        &self,
        host: &mut dyn ServerHost,
        advanced: bool,
        fuel: u32,
        product: &ItemStack,
        remove: impl FnOnce(&mut dyn ServerHost) -> Result<(), Stopped>,
    ) -> Result<u32, Stopped> {
        // Warm-up consumes its own fuel. A refill during mining commits only when
        // the entire drop and any returned bucket fit and the ore was removed.
        host.transaction(|host, tx| {
            let available = if fuel == 0 {
                self.take_fuel(host, tx, advanced)?
            } else {
                fuel
            };
            if self.deposit(host, tx, product) != 0 {
                return Err(Stopped::Full);
            }
            remove(host)?;
            Ok(available - 1)
        })
    }

    fn deposit(&self, host: &mut dyn ServerHost, tx: &Transaction, stack: &ItemStack) -> u32 {
        deposit_into(
            host,
            tx,
            self.level,
            self.pos,
            self.slots.clone(),
            stack,
            stack.count(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Columns {
    x: i32,
    z: i32,
    min_x: i32,
    max_x: i32,
    min_z: i32,
    max_z: i32,
}

impl Columns {
    fn square([x, _, z]: Pos, radius: i32) -> Self {
        Self {
            x: x - radius,
            z: z - radius,
            min_x: x - radius,
            max_x: x + radius,
            min_z: z - radius,
            max_z: z + radius,
        }
    }

    fn chunks(&self) -> impl Iterator<Item = [i32; 2]> + '_ {
        (self.min_x.div_euclid(16)..=self.max_x.div_euclid(16)).flat_map(|x| {
            (self.min_z.div_euclid(16)..=self.max_z.div_euclid(16)).map(move |z| [x, z])
        })
    }

    fn advance(&mut self) -> bool {
        if self.x < self.max_x {
            self.x += 1;
        } else if self.z < self.max_z {
            self.x = self.min_x;
            self.z += 1;
        } else {
            return false;
        }
        true
    }
}

struct Job {
    level: LevelRef,
    origin: Pos,
    pistons: [Pos; 2],
    owner: u128,
    advanced: bool,
    columns: Columns,
    chunks: Vec<ChunkRef>,
    fuel: u32,
    mined: u32,
    tasks: &'static [(i64, Stage)],
    next: i64,
}

#[derive(Default)]
pub(crate) struct Miners {
    running: Mutex<Vec<Job>>,
    rules: Mutex<[Rules; 2]>,
}

impl Miners {
    pub(crate) fn configure(&self, config: Option<&toml::Table>) {
        *self.rules.lock().unwrap() = config.map_or([Rules::default(); 2], |config| {
            [
                Rules::from_config(config, "industrial-miner"),
                Rules::from_config(config, "advanced-industrial-miner"),
            ]
        });
    }

    pub(crate) fn activate(
        &self,
        host: &mut dyn ServerHost,
        level: LevelRef,
        player: PlayerRef,
        pos: Pos,
        face: Pos,
        guide: &Guide,
    ) -> bool {
        let Some((advanced, pistons)) = structure(host, level, pos) else {
            return false;
        };
        let id = if advanced { "ADVANCED_INDUSTRIAL_MINER" } else { "INDUSTRIAL_MINER" };
        if multiblock_interaction_cancelled(host, player, level, id, pos, face) {
            return true;
        }
        let dimension = host.dimension();
        if guide.refuses_item_use(host, player, dimension, id) {
            return true;
        }
        let Some(now) = level.game_time(host) else {
            return true;
        };
        let mut jobs = self.running.lock().unwrap();
        if jobs
            .iter()
            .any(|job| job.level == level && job.origin == pos)
        {
            drop(jobs);
            let message = miner_notice(guide, host, player, "already-running", 0);
            let _ = player.tell(host, message);
            return true;
        }
        let columns = Columns::square(pos, if advanced { 5 } else { 3 });
        let Some(chunks) = columns
            .chunks()
            .map(|pos| level.chunk_ref(host, pos))
            .collect()
        else {
            Stopped::Destroyed.notify(host, guide, player.uuid(), 0);
            return true;
        };
        let job = Job {
            level,
            origin: pos,
            pistons,
            owner: player.uuid(),
            advanced,
            columns,
            chunks,
            fuel: 0,
            mined: 0,
            tasks: WARMUP,
            next: now.saturating_add(WARMUP[0].0),
        };
        if job.hold_chunks(host) {
            jobs.push(job);
        } else {
            Stopped::Destroyed.notify(host, guide, player.uuid(), 0);
        }
        true
    }

    pub(crate) fn tick(&self, host: &mut dyn ServerHost, level: LevelRef, rolls: &Rolls, guide: &Guide) {
        let Some(now) = level.game_time(host) else {
            return;
        };
        let jobs = self
            .running
            .lock()
            .unwrap()
            .extract_if(.., |job| job.level == level && job.next <= now)
            .collect::<Vec<_>>();
        let rules = *self.rules.lock().unwrap();
        for mut job in jobs {
            match job.step(host, rolls, rules[usize::from(job.advanced)], now) {
                Ok(()) => self.running.lock().unwrap().push(job),
                Err(reason) => {
                    job.release_chunks(host);
                    reason.notify(host, guide, job.owner, job.mined);
                }
            }
        }
    }

    pub(crate) fn unload(&self, host: &mut dyn ServerHost, dimension: &str) {
        let jobs = self
            .running
            .lock()
            .unwrap()
            .extract_if(.., |job| {
                job.level.dimension().id(host).as_deref() == Some(dimension)
            })
            .collect::<Vec<_>>();
        for job in jobs {
            job.release_chunks(host);
        }
    }

    pub(crate) fn clear(&self, host: &mut dyn ServerHost) {
        for job in std::mem::take(&mut *self.running.lock().unwrap()) {
            job.release_chunks(host);
        }
    }
}

impl Job {
    fn hold_chunks(&self, host: &mut dyn ServerHost) -> bool {
        let Some(&controller) = TICKETS.get() else {
            return false;
        };
        let owner = TicketOwner::Block(self.origin);
        let failed_at = self
            .chunks
            .iter()
            .position(|chunk| !chunk.set_mod_forced(host, controller, owner, true, false));
        if let Some(failed_at) = failed_at {
            for chunk in &self.chunks[..failed_at] {
                chunk.set_mod_forced(host, controller, owner, false, false);
            }
        }
        failed_at.is_none()
    }

    fn release_chunks(&self, host: &mut dyn ServerHost) {
        let Some(&controller) = TICKETS.get() else {
            return;
        };
        for chunk in &self.chunks {
            chunk.set_mod_forced(
                host,
                controller,
                TicketOwner::Block(self.origin),
                false,
                false,
            );
        }
    }

    fn step(
        &mut self,
        host: &mut dyn ServerHost,
        rolls: &Rolls,
        rules: Rules,
        now: i64,
    ) -> Result<(), Stopped> {
        if self.chunks.iter().any(|chunk| !chunk.loaded(host)) {
            self.next = now.saturating_add(1);
            return Ok(());
        }
        while self.next <= now {
            let (_, stage) = self.tasks[0];
            self.tasks = &self.tasks[1..];
            let delay = match stage {
                Piston(slot, extended) => {
                    self.animate(host, self.pistons[slot], extended)?;
                    if self.tasks.is_empty() { 1 } else { 0 }
                }
                Fuel => {
                    self.refuel(host)?;
                    0
                }
                Scan => {
                    if self.scan(host, rolls, rules)? {
                        4
                    } else if self.columns.advance() {
                        5
                    } else {
                        return Err(Stopped::Finished);
                    }
                }
            };
            if self.tasks.is_empty() {
                self.tasks = CYCLE;
            }
            self.next = now.saturating_add(delay + self.tasks[0].0);
        }
        Ok(())
    }

    fn animate(
        &self,
        host: &mut dyn ServerHost,
        piston: Pos,
        extended: bool,
    ) -> Result<(), Stopped> {
        if let Some(&smoke) = SMOKE.get() {
            self.level.send_particles(
                host,
                &ParticleOptions::simple(smoke),
                None,
                self.origin.map(f64::from),
                [0.7; 3],
                0.0,
                20,
            );
        }
        let above = add(piston, UP);
        let state = self
            .level
            .block_state(host, piston)
            .ok_or(Stopped::Destroyed)?;
        let name = state.block().id(host);
        let moving = name == "minecraft:moving_piston";
        if !moving && name != "minecraft:piston" {
            return Err(Stopped::Destroyed);
        }
        let metadata = host.block_states();
        if state.property(&metadata, "facing").ok().flatten() != Some("up") {
            return Err(Stopped::PistonDirection);
        }
        if moving {
            if state.property(&metadata, "type").ok().flatten() != Some("normal") {
                return Err(Stopped::Destroyed);
            }
            return clear_piston_head(host, self.level, above);
        }
        // Validate before changing the base and again after its block callbacks.
        piston_head_at(host, self.level, above)?;
        let next = state
            .with(
                &metadata,
                "extended",
                if extended { "true" } else { "false" },
            )
            .map_err(|_| Stopped::Destroyed)?;
        let flags = BlockUpdateFlags::CLIENTS | BlockUpdateFlags::KNOWN_SHAPE;
        self.level
            .set_block(host, piston, next, flags)
            .map_err(|_| Stopped::Destroyed)?;
        if extended {
            if !piston_head_at(host, self.level, above)? {
                let head = default_state(host, "minecraft:piston_head")
                    .ok_or(Stopped::Destroyed)?
                    .with(&host.block_states(), "facing", "up")
                    .map_err(|_| Stopped::Destroyed)?;
                if self.level.set_block(host, above, head, flags) != Ok(true) {
                    return Err(Stopped::PistonBlocked);
                }
            }
        } else {
            clear_piston_head(host, self.level, above)?;
        }
        let sound = if extended {
            "minecraft:block.piston.extend"
        } else {
            "minecraft:block.piston.contract"
        };
        let _ = self.level.play_sound(
            host,
            sound,
            piston.map(f64::from),
            SoundSource::Blocks,
            0.1,
            1.0,
        );
        Ok(())
    }

    // A player may leave or lose access between ignition and any later
    // deposit. Authorize the physical half before opening the transaction.
    fn chest(&self, host: &mut dyn ServerHost) -> Result<MinerChest, Stopped> {
        let position = add(self.origin, UP);
        let dimension = self.level.dimension().id(host).ok_or(Stopped::Denied)?;
        let payload = serde_json::json!({
            "player": crate::pm_profile::uuid_string(self.owner),
            "dimension": dimension,
            "position": position,
        });
        if host.mod_action_cancelled("slimefun:industrial_miner_chest", &payload.to_string()) {
            return Err(Stopped::Denied);
        }
        MinerChest::at(host, self.level, position)
    }

    fn refuel(&mut self, host: &mut dyn ServerHost) -> Result<(), Stopped> {
        self.fuel = self.chest(host)?.consume_fuel(host, self.advanced)?;
        Ok(())
    }

    fn scan(
        &mut self,
        host: &mut dyn ServerHost,
        rolls: &Rolls,
        rules: Rules,
    ) -> Result<bool, Stopped> {
        if let Some(stone) = default_state(host, "minecraft:stone") {
            let _ = self.level.block_break_effect(host, self.origin, stone);
        }
        let (min_y, _) = self.level.height(host).ok_or(Stopped::Destroyed)?;
        for y in (min_y + 1..self.origin[1]).rev() {
            let pos = [self.columns.x, y, self.columns.z];
            if !self.level.allow_device_breaking(host, self.owner, pos) {
                return Err(Stopped::Denied);
            }
            let state = self.level.block_state(host, pos).ok_or(Stopped::Denied)?;
            let name = state.block().id(host);
            let Some((material, base, range)) = ore(&name, self.advanced, rules) else {
                continue;
            };
            if crate::network_runtime::has_block_marker(host, self.level, pos) {
                continue;
            }
            let count = base
                + if range > 1 {
                    rolls
                        .next(host, self.level, range)
                        .ok_or(Stopped::Destroyed)?
                } else {
                    0
                };
            let id = Identifier::parse(material).map_err(|_| Stopped::Destroyed)?;
            let key = host.item_key(&id).ok_or(Stopped::Destroyed)?;
            let product = ItemStack::new(key, count).ok_or(Stopped::Destroyed)?;
            let chest = self.chest(host)?;
            let air = default_state(host, "minecraft:air").ok_or(Stopped::Destroyed)?;
            self.fuel = chest.mine(host, self.advanced, self.fuel, &product, |host| {
                if !self.level.allow_device_breaking(host, self.owner, pos) {
                    return Err(Stopped::Denied);
                }
                if self.level.block_state(host, pos) != Some(state)
                    || self.level.set_block(
                        host,
                        pos,
                        air,
                        BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS,
                    ) != Ok(true)
                {
                    return Err(Stopped::Destroyed);
                }
                Ok(())
            })?;
            let _ = self.level.block_break_effect(host, self.origin, state);
            let _ = self.level.play_sound(
                host,
                "minecraft:entity.arrow.hit_player",
                self.origin.map(f64::from),
                SoundSource::Blocks,
                0.2,
                1.0,
            );
            self.mined += 1;
            return Ok(true);
        }
        Ok(false)
    }
}

fn structure(host: &dyn Host, level: LevelRef, origin: Pos) -> Option<(bool, [Pos; 2])> {
    let block = |pos, id| is_block(host, level, pos, id);
    let chest = add(origin, UP);
    if !block(origin, "minecraft:blast_furnace") || !block(chest, "minecraft:chest") {
        return None;
    }
    for axis in [[0, 0, -1], [-1, 0, 0]] {
        let sides = [axis, axis.map(|c| -c)].map(|delta| add(chest, delta));
        if sides.iter().any(|&side| !block(side, "minecraft:piston")) {
            continue;
        }
        for (advanced, material) in [
            (false, "minecraft:iron_block"),
            (true, "minecraft:diamond_block"),
        ] {
            if sides.iter().all(|&side| block(add(side, DOWN), material)) {
                return Some((advanced, sides));
            }
        }
    }
    None
}

pub(crate) fn fuel_value(host: &dyn Host, stack: &ItemStack, advanced: bool) -> Option<u32> {
    fuel_duration(host, stack, advanced, |kind| {
        crate::android_machine::matches_fuel_template(host, kind, stack)
    })
}

fn fuel_duration(
    host: &dyn Host,
    stack: &ItemStack,
    advanced: bool,
    matches: impl Fn(Kind) -> bool,
) -> Option<u32> {
    let name = stack.item().id(host);
    let seconds = if advanced {
        [
            (Kind::Vanilla("minecraft:lava_bucket"), 48),
            (BUCKET_OF_OIL, 64),
            (BUCKET_OF_FUEL, 128),
        ]
        .into_iter()
        .find_map(|(kind, value)| matches(kind).then_some(value))
    } else if !crate::auto_crafter::plain_ingredient(host, stack) {
        // Basic MachineFuel entries are plain vanilla items, including the logs tag.
        None
    } else {
        match name.as_str() {
            "minecraft:coal" | "minecraft:charcoal" | "minecraft:blaze_rod" => Some(4),
            "minecraft:coal_block" => Some(40),
            "minecraft:dried_kelp_block" => Some(10),
            _ => host
                .item_block(stack.item())
                .filter(|&block| host.block_in_tag(block, "minecraft:logs") == Some(true))
                .map(|_| 1),
        }
    }?;
    // Paper's MachineFuel converts seconds to ticks. The miner spends one tick per ore.
    Some(seconds * 2)
}

fn ore(name: &str, advanced: bool, rules: Rules) -> Option<(&str, u32, u32)> {
    let local = name.strip_prefix("minecraft:")?;
    let base = match local.strip_prefix("deepslate_") {
        Some(
            ore @ ("coal_ore" | "diamond_ore" | "emerald_ore" | "redstone_ore" | "lapis_ore"
            | "copper_ore" | "iron_ore" | "gold_ore"),
        ) if !rules.exclude_deepslate => ore,
        Some(_) => return None,
        None => local,
    };
    let normal = match base {
        "coal_ore" => ("minecraft:coal", 1, 1),
        "diamond_ore" => ("minecraft:diamond", 1, 1),
        "emerald_ore" => ("minecraft:emerald", 1, 1),
        "redstone_ore" => ("minecraft:redstone", 4, 2),
        "lapis_ore" => ("minecraft:lapis_lazuli", 4, 4),
        "copper_ore" => ("minecraft:raw_copper", 1, 1),
        "iron_ore" => ("minecraft:raw_iron", 1, 1),
        "gold_ore" => ("minecraft:raw_gold", 1, 1),
        "nether_quartz_ore" => ("minecraft:quartz", 1, 1),
        "nether_gold_ore" => ("minecraft:gold_nugget", 2, 4),
        "gilded_blackstone" => (name, 1, 1),
        "ancient_debris" if rules.ancient_debris => (name, 1, 1),
        _ => return None,
    };
    Some(if advanced { (name, 1, 1) } else { normal })
}

fn add(a: Pos, b: Pos) -> Pos {
    std::array::from_fn(|i| a[i] + b[i])
}
// A moving_piston above the base can carry another block and its inventory.
// Only a stationary head that belongs to a normal, upward piston may be cleared.
fn piston_head_present(
    id: &str,
    facing: Option<&str>,
    kind: Option<&str>,
) -> Result<bool, Stopped> {
    match (id, facing, kind) {
        ("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air", _, _) => Ok(false),
        ("minecraft:piston_head", Some("up"), Some("normal")) => Ok(true),
        _ => Err(Stopped::PistonBlocked),
    }
}

fn piston_head_at(host: &dyn Host, level: LevelRef, pos: Pos) -> Result<bool, Stopped> {
    let top = level.block_state(host, pos).ok_or(Stopped::PistonBlocked)?;
    let metadata = host.block_states();
    piston_head_present(
        &top.block().id(host),
        top.property(&metadata, "facing").ok().flatten(),
        top.property(&metadata, "type").ok().flatten(),
    )
}
fn is_block(host: &dyn Host, level: LevelRef, pos: Pos, id: &str) -> bool {
    level
        .block(host, pos)
        .is_some_and(|block| block.id(host) == id)
}
fn default_state(host: &dyn Host, id: &str) -> Option<BlockState> {
    host.block_state_default(host.block_key(id)?)
}
fn clear_piston_head(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) -> Result<(), Stopped> {
    if !piston_head_at(host, level, pos)? {
        return Ok(());
    }
    let air = default_state(host, "minecraft:air").ok_or(Stopped::Destroyed)?;
    let flags = BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS;
    if level.set_block(host, pos, air, flags) == Ok(true) {
        Ok(())
    } else {
        Err(Stopped::PistonBlocked)
    }
}

pub(crate) fn recipe_description(id: &str) -> Option<String> {
    let (name, base, fuel, area) = match id.to_ascii_uppercase().as_str() {
        "INDUSTRIAL_MINER" => ("Industrial Miner", "iron", "coal or similar fuel", "7×7"),
        "ADVANCED_INDUSTRIAL_MINER" => (
            "Advanced Industrial Miner",
            "diamond",
            "lava, oil or fuel buckets",
            "11×11 with Silk Touch",
        ),
        _ => return None,
    };
    Some(format!(
        "{name} | Set a chest on a blast furnace and flank the chest with upward-facing pistons on {base} blocks. Place {fuel} in the chest and use the furnace. Mines {area}."
    ))
}

#[cfg(test)]
mod access_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miner_notices_keep_paper_colors_and_follow_the_players_language() {
        use mod_api::{Compound, Tag, prelude::PlayersHost, testing::FakeHost};

        let mut host = FakeHost::new();
        let guide = Guide::default();
        let options = toml::from_str::<toml::Value>(
            "language = \"zh-CN\"\nchat-prefix = \"&a测试 &7> \"",
        )
        .unwrap();
        guide.configure_languages(Some(&options));
        for (uuid, language, expected) in [
            (
                1,
                "zh-CN",
                [
                    "&e你的工业矿机采矿已完成! 总共开采了 7 个矿石!",
                    "&c你的工业矿机的箱子已经满了!",
                    "&c这个工业矿机正在运行!",
                ],
            ),
            (
                2,
                "en",
                [
                    "&eYour Industrial Miner has finished! It obtained a total of 7 ore(s)!",
                    "&cThe Chest of your Industrial Miner is full!",
                    "&cThis Industrial Miner is already running!",
                ],
            ),
            (
                3,
                "fi",
                [
                    "&e你的工业矿机采矿已完成! 总共开采了 7 个矿石!",
                    "&c你的工业矿机的箱子已经满了!",
                    "&c这个工业矿机正在运行!",
                ],
            ),
        ] {
            host.join(uuid, uuid as u32).persistent_data = Compound::from([(
                "PlayerPersisted".into(),
                Tag::compound([("slimefun:language", Tag::String(language.into()))]),
            )]);
            let player = host.player(uuid).unwrap();
            for (key, expected) in [Stopped::Finished.key(), Stopped::Full.key(), "already-running"]
                .into_iter()
                .zip(expected)
            {
                assert_eq!(
                    miner_notice(&guide, &host, player, key, 7),
                    crate::hologram_projector::colored_label(&format!("&a测试 &7> {expected}")),
                );
            }
            for reason in [
                Stopped::NoFuel,
                Stopped::Denied,
                Stopped::Destroyed,
                Stopped::PistonDirection,
                Stopped::PistonBlocked,
            ] {
                assert_ne!(
                    miner_notice(&guide, &host, player, reason.key(), 0),
                    guide.prefixed_message(""),
                    "{language}: {reason:?}",
                );
            }
        }
    }

    #[test]
    fn the_miner_refuels_and_deposits_only_into_its_physical_chest_block() {
        use mod_api::{__private::{ModPhase, PhaseOwner}, testing::FakeHost};

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [15, 65, 0];
        let lava = Kind::Vanilla("minecraft:lava_bucket");
        let empty_bucket = Kind::Vanilla("minecraft:bucket");
        let ore = Kind::Vanilla("minecraft:raw_iron");
        let filler = Kind::Vanilla("minecraft:dirt");
        host.registries
            .resolve_items([lava, empty_bucket, ore, filler].map(|kind| {
                Identifier::parse(kind.material()).unwrap()
            }))
            .unwrap();
        let fuel = lava.stack(&host, 1).unwrap();
        let bucket = empty_bucket.stack(&host, 1).unwrap();
        let product = ore.stack(&host, 3).unwrap();
        let filler = filler.stack(&host, 64).unwrap();

        for (size, half, local, partner) in [
            (54, "left", 27..54, Some(0)),
            (54, "right", 0..27, Some(27)),
            (27, "left", 0..27, None),
        ] {
            let storage = host.level.block_entity(pos).with_items(size);
            let stored = &mut storage.items.as_mut().unwrap().slots;
            stored.fill(None);
            if let Some(partner_slot) = partner {
                stored[partner_slot] = Some(fuel.clone());
            }
            let slots = chest_half_slots(size, || {
                assert_eq!(size, 54, "a single visible half does not need its type property");
                Some(half.to_owned())
            }).unwrap();
            assert_eq!(slots, local);
            let handler = level.capability(&mut host, &ITEMS, pos, None).unwrap();
            let chest = MinerChest {
                level,
                pos,
                handler,
                slots,
            };
            assert_eq!(chest.consume_fuel(&mut host, true), Err(Stopped::NoFuel));

            let local_fuel = local.end - 1;
            host.level.block_entity(pos).items.as_mut().unwrap().slots[local_fuel] = Some(fuel.clone());
            assert_eq!(chest.consume_fuel(&mut host, true), Ok(96));
            host.transaction(|host, tx| {
                assert_eq!(chest.deposit(host, tx, &product), 0);
                Ok::<_, ()>(())
            }).unwrap();
            let stored = &mut host.level.block_entity(pos).items.as_mut().unwrap().slots;
            assert_eq!(stored[local.start].as_ref(), Some(&bucket));
            assert_eq!(stored[local.start + 1].as_ref(), Some(&product));
            assert!(stored[local_fuel].is_none());
            if let Some(partner_slot) = partner {
                assert_eq!(stored[partner_slot].as_ref(), Some(&fuel));
                assert!(stored[partner_slot + 1].is_none());
            }

            stored[local].fill(Some(filler.clone()));
            host.transaction(|host, tx| {
                assert_eq!(chest.deposit(host, tx, &product), product.count());
                Ok::<_, ()>(())
            }).unwrap();
            if let Some(partner_slot) = partner {
                let stored = &host.level.block_entity_at(pos).unwrap().items.as_ref().unwrap().slots;
                assert_eq!(stored[partner_slot].as_ref(), Some(&fuel));
                assert!(stored[partner_slot + 1].is_none(), "a full local half cannot overflow into its partner");
            }
        }
    }

    #[test]
    fn miner_piston_animation_clears_only_an_upward_normal_head() {
        for air in ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"] {
            assert_eq!(piston_head_present(air, None, None), Ok(false));
        }
        let head = "minecraft:piston_head";
        let up = Some("up");
        let normal = Some("normal");
        assert_eq!(piston_head_present(head, up, normal), Ok(true));
        for (id, facing, kind) in [
            ("minecraft:chest", Some("east"), Some("single")),
            ("minecraft:barrel", up, None),
            ("minecraft:stone", None, None),
            ("minecraft:moving_piston", up, normal),
            (head, Some("north"), normal),
            (head, Some("down"), normal),
            (head, up, Some("sticky")),
            (head, None, normal),
            (head, up, None),
        ] {
            assert_eq!(
                piston_head_present(id, facing, kind),
                Err(Stopped::PistonBlocked),
                "{id} facing={facing:?} type={kind:?}"
            );
        }
    }

    #[test]
    fn advanced_miner_uses_verified_legacy_fuel_without_spending_it_on_a_refused_break() {
        use mod_api::{
            __private::{ModPhase, PhaseOwner},
            testing::FakeHost,
        };

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        for (fuel, ticks) in [(BUCKET_OF_OIL, 128), (BUCKET_OF_FUEL, 256)] {
            let mut host = FakeHost::new();
            let level = host.level.level();
            let pos = [0, 65, 0];
            let bucket = Kind::Vanilla("minecraft:bucket");
            let ore = Kind::Vanilla("minecraft:iron_ore");
            host.registries
                .resolve_items(
                    [fuel, bucket, ore, Kind::Vanilla("minecraft:lava_bucket")]
                        .map(|kind| Identifier::parse(kind.material()).unwrap()),
                )
                .unwrap();
            let product = ore.stack(&host, 1).unwrap();
            let mut legacy = fuel
                .guide_stack(&host, 2, crate::guide::Language::ENGLISH)
                .unwrap();
            let mut parts = legacy.components().unwrap().as_nbt().clone();
            parts.remove(&"minecraft:custom_data".into());
            legacy.set_components(parts.clone()).unwrap();
            let mut foreign = legacy.clone();
            let mut other = parts.clone();
            other.insert(
                "minecraft:custom_data".into(),
                crate::items::paper_item_data("BATTERY"),
            );
            foreign.set_components(other).unwrap();
            let mut named = legacy.clone();
            parts.remove(&"minecraft:profile".into());
            named.set_components(parts).unwrap();
            let stored = &mut host
                .level
                .block_entity(pos)
                .with_items(27)
                .items
                .as_mut()
                .unwrap()
                .slots;
            stored[0] = Some(foreign);
            stored[1] = Some(named);
            stored[2] = Some(legacy.clone());
            let mut expected = stored.clone();
            let chest = MinerChest {
                level,
                pos,
                handler: level.capability(&mut host, &ITEMS, pos, None).unwrap(),
                slots: 0..27,
            };
            let snapshot = |host: &FakeHost| {
                host.level
                    .block_entity_at(pos)
                    .unwrap()
                    .items
                    .as_ref()
                    .unwrap()
                    .slots
                    .clone()
            };
            assert_eq!(chest.consume_fuel(&mut host, false), Err(Stopped::NoFuel));
            assert_eq!(
                chest.mine(&mut host, true, 0, &product, |_| Err(Stopped::Denied)),
                Err(Stopped::Denied)
            );
            assert_eq!(snapshot(&host), expected);
            assert_eq!(
                chest.mine(&mut host, true, 0, &product, |_| Ok(())),
                Ok(ticks - 1)
            );
            expected[2] = legacy.shrink(1);
            expected[3] = bucket.stack(&host, 1);
            expected[4] = Some(product);
            assert_eq!(snapshot(&host), expected);
            assert_eq!(chest.consume_fuel(&mut host, true), Ok(ticks));
            assert_eq!(chest.consume_fuel(&mut host, true), Err(Stopped::NoFuel));
        }
    }

    #[test]
    fn advanced_refills_never_lose_a_bucket_or_spend_fuel_on_a_failed_break() {
        use mod_api::{
            __private::{ModPhase, PhaseOwner},
            testing::FakeHost,
        };

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [0, 65, 0];
        let bucket = Kind::Vanilla("minecraft:bucket");
        let ore = Kind::Vanilla("minecraft:iron_ore");
        let dirt = Kind::Vanilla("minecraft:dirt");
        host.registries
            .resolve_items(
                [BUCKET_OF_OIL, bucket, ore, dirt]
                    .map(|kind| Identifier::parse(kind.material()).unwrap()),
            )
            .unwrap();
        let fuel = BUCKET_OF_OIL.stack(&host, 2).unwrap();
        let filler = dirt.stack(&host, 64).unwrap();
        let product = ore.stack(&host, 1).unwrap();
        let stored = &mut host
            .level
            .block_entity(pos)
            .with_items(27)
            .items
            .as_mut()
            .unwrap()
            .slots;
        stored.fill(Some(filler.clone()));
        stored[2] = Some(fuel.clone());
        let chest = MinerChest {
            level,
            pos,
            handler: level.capability(&mut host, &ITEMS, pos, None).unwrap(),
            slots: 0..27,
        };
        let snapshot = |host: &FakeHost| {
            host.level
                .block_entity_at(pos)
                .unwrap()
                .items
                .as_ref()
                .unwrap()
                .slots
                .clone()
        };
        let before = snapshot(&host);
        assert_eq!(chest.consume_fuel(&mut host, true), Err(Stopped::Full));
        assert_eq!(snapshot(&host), before);

        // The empty bucket now fits, but there is no room for the mined ore.
        let one_bucket = bucket.stack(&host, 1);
        host.level.block_entity(pos).items.as_mut().unwrap().slots[5] = one_bucket;
        let before = snapshot(&host);
        assert_eq!(
            chest.mine(&mut host, true, 0, &product, |_| panic!("full chest")),
            Err(Stopped::Full)
        );
        assert_eq!(snapshot(&host), before);
        host.level.block_entity(pos).items.as_mut().unwrap().slots[8] = None;
        let before = snapshot(&host);
        for error in [Stopped::Denied, Stopped::Destroyed] {
            assert_eq!(
                chest.mine(&mut host, true, 0, &product, |_| Err(error)),
                Err(error)
            );
            assert_eq!(snapshot(&host), before);
        }
        assert_eq!(
            chest.mine(&mut host, true, 0, &product, |_| Ok(())),
            Ok(127)
        );
        let mut expected = before;
        expected[2] = BUCKET_OF_OIL.stack(&host, 1);
        expected[5] = bucket.stack(&host, 2);
        expected[8] = Some(product);
        assert_eq!(snapshot(&host), expected);

        // The last fuel frees its own slot even if every other slot is full.
        host.level.block_entity(pos).items.as_mut().unwrap().slots[5] = Some(filler);
        assert_eq!(chest.consume_fuel(&mut host, true), Ok(128));
        assert_eq!(snapshot(&host)[2], bucket.stack(&host, 1));
    }

    #[test]
    fn basic_refills_skip_custom_fuel_and_roll_back_partial_ore_deposits() {
        use mod_api::{
            __private::{ModPhase, PhaseOwner},
            Compound, Tag,
            testing::FakeHost,
        };

        mod_api::__private::initialize().unwrap();
        let _phase = PhaseOwner::scope(ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let pos = [2, 65, 0];
        let coal = Kind::Vanilla("minecraft:coal");
        let lapis = Kind::Vanilla("minecraft:lapis_lazuli");
        host.registries
            .resolve_items([coal, lapis].map(|kind| Identifier::parse(kind.material()).unwrap()))
            .unwrap();
        let mut named = coal.stack(&host, 1).unwrap();
        named
            .apply_components(&Compound::from([(
                "minecraft:custom_name".into(),
                Tag::String("Keepsake".into()),
            )]))
            .unwrap();
        let product = lapis.stack(&host, 4).unwrap();
        let mut expected = vec![lapis.stack(&host, 64); 27];
        expected[0] = Some(named);
        expected[1] = coal.stack(&host, 2);
        expected[2] = lapis.stack(&host, 63);
        host.level
            .block_entity(pos)
            .with_items(27)
            .items
            .as_mut()
            .unwrap()
            .slots = expected.clone();
        let chest = MinerChest {
            level,
            pos,
            handler: level.capability(&mut host, &ITEMS, pos, None).unwrap(),
            slots: 0..27,
        };
        assert_eq!(
            chest.mine(&mut host, false, 0, &product, |_| panic!("partial deposit")),
            Err(Stopped::Full)
        );
        let stored = &mut host.level.block_entity(pos).items.as_mut().unwrap().slots;
        assert_eq!(*stored, expected);
        stored[3] = None;
        assert_eq!(chest.mine(&mut host, false, 0, &product, |_| Ok(())), Ok(7));
        expected[1] = coal.stack(&host, 1);
        expected[2] = lapis.stack(&host, 64);
        expected[3] = lapis.stack(&host, 3);
        assert_eq!(
            host.level.block_entity(pos).items.as_ref().unwrap().slots,
            expected
        );
    }

    #[test]
    fn columns_follow_paper_scan_order_from_low_x_and_low_z() {
        let mut columns = Columns::square([7, 64, -4], 3);
        let mut visited = vec![[columns.x, columns.z]];
        while columns.advance() {
            visited.push([columns.x, columns.z]);
        }
        assert_eq!(visited.len(), 49);
        assert_eq!(
            &visited[0..8],
            &[
                [4, -7],
                [5, -7],
                [6, -7],
                [7, -7],
                [8, -7],
                [9, -7],
                [10, -7],
                [4, -6]
            ]
        );
        assert_eq!(visited[48], [10, -1]);
    }

    #[test]
    fn tickets_cover_every_chunk_once_when_the_miner_spans_boundaries() {
        let columns = Columns::square([0, 63, -16], 5);
        assert_eq!(
            columns.chunks().collect::<Vec<_>>(),
            [[-1, -2], [-1, -1], [0, -2], [0, -1]]
        );
        let columns = Columns::square([8, 63, -8], 5);
        assert_eq!(columns.chunks().collect::<Vec<_>>(), [[0, -1]]);
    }

    #[test]
    fn a_new_fuel_item_grants_one_paper_mining_use_per_fuel_tick() {
        use mod_api::{Identifier, testing::FakeHost};

        mod_api::__private::initialize().unwrap();
        let mut host = FakeHost::new();
        let fuels = [
            (Kind::Vanilla("minecraft:coal"), false, 8),
            (Kind::Vanilla("minecraft:coal_block"), false, 80),
            (Kind::Vanilla("minecraft:lava_bucket"), true, 96),
            (BUCKET_OF_OIL, true, 128),
            (BUCKET_OF_FUEL, true, 256),
        ];
        host.registries.resolve_items(fuels.map(|(kind, _, _)| {
            Identifier::parse(kind.material()).unwrap()
        })).unwrap();
        for (kind, advanced, ores) in fuels {
            let stack = kind.stack(&host, 1).unwrap();
            assert_eq!(fuel_value(&host, &stack, advanced), Some(ores));
        }
    }

    #[test]
    fn ore_dictionary_preserves_raw_drop_ranges_silk_touch_and_settings() {
        let mut rules = Rules::default();
        assert_eq!(
            ore("minecraft:deepslate_lapis_ore", false, rules),
            Some(("minecraft:lapis_lazuli", 4, 4))
        );
        assert_eq!(
            ore("minecraft:deepslate_iron_ore", true, rules),
            Some(("minecraft:deepslate_iron_ore", 1, 1))
        );
        assert_eq!(
            ore("minecraft:nether_gold_ore", false, rules),
            Some(("minecraft:gold_nugget", 2, 4))
        );
        assert_eq!(ore("minecraft:ancient_debris", true, rules), None);
        rules.ancient_debris = true;
        rules.exclude_deepslate = true;
        assert_eq!(
            ore("minecraft:ancient_debris", true, rules),
            Some(("minecraft:ancient_debris", 1, 1))
        );
        assert_eq!(ore("minecraft:deepslate_diamond_ore", true, rules), None);
        assert_eq!(
            ore("minecraft:gilded_blackstone", false, rules),
            Some(("minecraft:gilded_blackstone", 1, 1))
        );
    }
}
