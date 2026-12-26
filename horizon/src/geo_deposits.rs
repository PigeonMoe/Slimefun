// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::BTreeMap,
    sync::{
        RwLock,
        atomic::{AtomicU8, Ordering},
    },
};

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, Compound, Holder, Host, HostTransaction,
    LevelRef, ServerHost, Tag,
};

use crate::{
    heated_pressure::{BUCKET_OF_OIL, NETHER_ICE, SMALL_URANIUM},
    items::{Kind, SALT},
    random::Rolls,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resource {
    Oil,
    NetherIce,
    Uranium,
    Salt,
}

pub(crate) const SCANNER_RESOURCES: [Resource; 4] = [
    Resource::NetherIce,
    Resource::Oil,
    Resource::Salt,
    Resource::Uranium,
];

// Captured from Paper 26.2 with this branch's Dough KeyMap and default registrations.
pub(crate) const MINER_RESOURCES: [Resource; 3] =
    [Resource::Uranium, Resource::NetherIce, Resource::Salt];

static DISABLED: AtomicU8 = AtomicU8::new(0);
static ENVIRONMENTS: RwLock<BTreeMap<String, Environment>> = RwLock::new(BTreeMap::new());

#[derive(Clone, Copy)]
enum Environment {
    Normal,
    Nether,
    End,
    Custom,
}

impl Environment {
    fn paper_name(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Nether => "NETHER",
            Self::End => "THE_END",
            Self::Custom => "CUSTOM",
        }
    }

    fn by_dimension(environments: &BTreeMap<String, Self>, dimension: &str) -> Self {
        environments
            .get(dimension)
            .copied()
            .unwrap_or(match dimension {
                "minecraft:overworld" => Self::Normal,
                "minecraft:the_nether" => Self::Nether,
                "minecraft:the_end" => Self::End,
                _ => Self::Custom,
            })
    }
}

fn configured_environments(config: Option<&toml::Value>) -> BTreeMap<String, Environment> {
    config
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .filter_map(|(dimension, settings)| {
            let environment = match settings.get("geo-environment")?.as_str()? {
                "normal" => Environment::Normal,
                "nether" => Environment::Nether,
                "the_end" => Environment::End,
                _ => Environment::Custom,
            };
            Some((dimension.clone(), environment))
        })
        .collect()
}

impl Resource {
    fn disabled_bit(self) -> u8 {
        1 << match self {
            Self::Oil => 0,
            Self::NetherIce => 1,
            Self::Uranium => 2,
            Self::Salt => 3,
        }
    }

    pub(crate) fn enabled(self) -> bool {
        DISABLED.load(Ordering::Relaxed) & self.disabled_bit() == 0
    }

    pub fn paper_key(self) -> &'static str {
        match self {
            Self::Oil => "slimefun-oil",
            Self::NetherIce => "slimefun-nether_ice",
            Self::Uranium => "slimefun-uranium",
            Self::Salt => "slimefun-salt",
        }
    }

    pub(crate) fn locale_key(self) -> &'static str {
        self.paper_key().strip_prefix("slimefun-").unwrap()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Oil => "Oil",
            Self::NetherIce => "Nether Ice",
            Self::Uranium => "Small Chunks of Uranium",
            Self::Salt => "Salt",
        }
    }

    pub fn item(self) -> Kind {
        match self {
            Self::Oil => BUCKET_OF_OIL,
            Self::NetherIce => NETHER_ICE,
            Self::Uranium => SMALL_URANIUM,
            Self::Salt => SALT,
        }
    }

    fn deposit(self) -> &'static AttachmentType<Reserve> {
        match self {
            Self::Oil => &OIL_DEPOSIT,
            Self::NetherIce => &NETHER_ICE_DEPOSIT,
            Self::Uranium => &URANIUM_DEPOSIT,
            Self::Salt => &SALT_DEPOSIT,
        }
    }

    fn base_supply(self, environment: Environment, biome: &str) -> u32 {
        match (self, environment) {
            (Self::Oil, Environment::Normal) => oil_supply(biome),
            (Self::NetherIce, Environment::Nether) => match biome {
                "minecraft:crimson_forest" | "minecraft:warped_forest" => 48,
                "minecraft:basalt_deltas" => 64,
                _ => 32,
            },
            (Self::Uranium, Environment::Normal) => match biome {
                "minecraft:beach" | "minecraft:desert" | "minecraft:stony_shore" => 5,
                "minecraft:jagged_peaks"
                | "minecraft:stony_peaks"
                | "minecraft:windswept_hills"
                | "minecraft:windswept_gravelly_hills" => 8,
                "minecraft:badlands"
                | "minecraft:eroded_badlands"
                | "minecraft:wooded_badlands"
                | "minecraft:dripstone_caves" => 12,
                "minecraft:basalt_deltas" => 16,
                _ => 4,
            },
            (Self::Salt, Environment::Normal | Environment::Nether) => match biome {
                "minecraft:swamp" => 20,
                "minecraft:beach"
                | "minecraft:windswept_gravelly_hills"
                | "minecraft:stony_shore"
                | "minecraft:stony_peaks"
                | "minecraft:dripstone_caves" => 40,
                "minecraft:ocean"
                | "minecraft:cold_ocean"
                | "minecraft:warm_ocean"
                | "minecraft:lukewarm_ocean"
                | "minecraft:deep_ocean"
                | "minecraft:deep_cold_ocean"
                | "minecraft:deep_lukewarm_ocean" => 60,
                _ if matches!(environment, Environment::Nether) => 8,
                _ => 6,
            },
            _ => 0,
        }
    }

    fn generate(
        self,
        environment: Environment,
        biome: &str,
        roll: impl FnOnce(u32) -> Option<u32>,
    ) -> Option<u32> {
        let base = self.base_supply(environment, biome);
        if base == 0 {
            return Some(0);
        }
        let bound = match self {
            Self::Oil => 8,
            Self::NetherIce => 6,
            Self::Uranium => 2,
            Self::Salt => 18,
        };
        Some(base + roll(bound).filter(|&deviation| deviation < bound)?)
    }
}

fn disabled_resources(config: Option<&toml::Value>) -> u8 {
    SCANNER_RESOURCES
        .into_iter()
        .filter(|resource| {
            let key = resource.locale_key();
            config
                .and_then(|table| table.get(key))
                .and_then(toml::Value::as_bool)
                == Some(false)
        })
        .fold(0, |disabled, resource| disabled | resource.disabled_bit())
}

pub(crate) fn load_config(fresh: bool, config: Option<&toml::Table>) {
    if fresh {
        DISABLED.store(
            disabled_resources(config.and_then(|table| table.get("geo-resources"))),
            Ordering::Relaxed,
        );
        *ENVIRONMENTS.write().unwrap() =
            configured_environments(config.and_then(|table| table.get("worlds")));
    }
}

pub(crate) fn registered_miner_resources() -> impl Iterator<Item = Resource> {
    miner_resources(DISABLED.load(Ordering::Relaxed))
}

fn miner_resources(disabled: u8) -> impl Iterator<Item = Resource> {
    MINER_RESOURCES
        .into_iter()
        .filter(move |resource| disabled & resource.disabled_bit() == 0)
}

const PAPER_IMPORT: &str = "paper_import";
const GENERATED_CAPACITY: &str = "generated_capacity";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Reserve {
    remaining: u32,
    paper_import: Option<u32>,
    generated_capacity: Option<u32>,
}

impl Reserve {
    fn ceiling(self) -> Option<u32> {
        self.paper_import.or(self.generated_capacity)
    }

    fn encode(self, resource: Resource) -> Result<Compound, AttachmentError> {
        let number = |n| {
            i32::try_from(n)
                .map(Tag::Int)
                .map_err(|_| AttachmentError::Decode)
        };
        let mut saved = Compound::from([(resource.paper_key().into(), number(self.remaining)?)]);
        if let Some(imported) = self.paper_import {
            saved.insert(PAPER_IMPORT.into(), number(imported)?);
        }
        if let Some(capacity) = self.generated_capacity {
            saved.insert(GENERATED_CAPACITY.into(), number(capacity)?);
        }
        Ok(saved)
    }

    fn decode(saved: &Compound, resource: Resource) -> Result<Self, AttachmentError> {
        let number = |key: &str| match saved.get(&key.into()) {
            Some(Tag::Int(value)) => u32::try_from(*value).map_err(|_| AttachmentError::Decode),
            _ => Err(AttachmentError::Decode),
        };
        let remaining = number(resource.paper_key())?;
        let paper_import = saved
            .contains_key(&PAPER_IMPORT.into())
            .then(|| number(PAPER_IMPORT))
            .transpose()?;
        let generated_capacity = saved
            .contains_key(&GENERATED_CAPACITY.into())
            .then(|| number(GENERATED_CAPACITY))
            .transpose()?;
        let reserve = Self {
            remaining,
            paper_import,
            generated_capacity,
        };
        if (paper_import.is_some() && generated_capacity.is_some())
            || reserve
                .ceiling()
                .is_some_and(|original| remaining > original)
        {
            return Err(AttachmentError::Decode);
        }
        Ok(reserve)
    }
}

macro_rules! deposit {
    ($attachment:ident, $name:literal, $resource:ident) => {
        static $attachment: AttachmentType<Reserve> = AttachmentType {
            namespace: "slimefun",
            name: $name,
            default: || Reserve {
                remaining: 0,
                paper_import: None,
                generated_capacity: None,
            },
            codec: Some(AttachmentCodec {
                encode: |reserve| reserve.encode(Resource::$resource),
                decode: |saved| Reserve::decode(saved, Resource::$resource),
            }),
            copy_on_death: false,
            sync: false,
        };
    };
}

// Preserve the original Horizon oil attachment and encoded fields for existing worlds.
deposit!(OIL_DEPOSIT, "geo_oil", Oil);
deposit!(NETHER_ICE_DEPOSIT, "geo_nether_ice", NetherIce);
deposit!(URANIUM_DEPOSIT, "geo_uranium", Uranium);
deposit!(SALT_DEPOSIT, "geo_salt", Salt);

// BlockStorage.getChunkInfo creates an empty entry on an oil pump lookup.
// saveChunks omits empty entries. Never let that lookup create a zero reserve.
static OIL_LOOKUP: AttachmentType<()> = AttachmentType {
    namespace: "slimefun",
    name: "geo_oil_lookup",
    default: || (),
    codec: None,
    copy_on_death: false,
    sync: false,
};

pub(crate) fn chunk([x, _, z]: [i32; 3]) -> [i32; 2] {
    [x.div_euclid(16), z.div_euclid(16)]
}

fn holder(host: &dyn Host, level: LevelRef, chunk: [i32; 2]) -> Result<Holder, &'static str> {
    if !level.in_place(host) || host.chunk(level, chunk).is_none() {
        return Err("The GEO chunk must be loaded in the active dimension.");
    }
    Ok(Holder::Chunk(chunk))
}

fn read(
    host: &mut dyn ServerHost,
    holder: Holder,
    resource: Resource,
) -> Result<Option<Reserve>, &'static str> {
    resource
        .deposit()
        .get_existing(host, holder)
        .map_err(|_| "The GEO reserve could not be read.")
}

pub(crate) fn supply(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    resource: Resource,
) -> Result<Option<u32>, &'static str> {
    let holder = holder(host, level, chunk(pos))?;
    supply_in_chunk(host, holder, resource)
}

fn supply_in_chunk(
    host: &mut dyn ServerHost,
    holder: Holder,
    resource: Resource,
) -> Result<Option<u32>, &'static str> {
    let reserve = read(host, holder, resource)?;
    if reserve.is_none() && resource == Resource::Oil {
        OIL_LOOKUP
            .get(host, holder)
            .map_err(|_| "The GEO chunk could not be opened.")?;
    }
    Ok(reserve.map(|reserve| reserve.remaining))
}

/// Call within the same transaction that records the pending machine output.
pub(crate) fn reserve_one(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    resource: Resource,
) -> Result<(), ()> {
    let holder = holder(host, level, chunk(pos)).map_err(|_| ())?;
    consume(host, holder, resource)
}

fn consume(host: &mut dyn ServerHost, holder: Holder, resource: Resource) -> Result<(), ()> {
    let mut saved = read(host, holder, resource).map_err(|_| ())?.ok_or(())?;
    if saved.ceiling().is_none() && MINER_RESOURCES.contains(&resource) {
        // Older scans only stored remaining supply. A running operation is
        // transient across restarts, so the first new debit can set its cap.
        saved.generated_capacity = Some(saved.remaining);
    }
    saved.remaining = saved.remaining.checked_sub(1).ok_or(())?;
    resource.deposit().set(host, holder, saved).map_err(|_| ())
}

/// Return a mining debit in the same transaction that discards its operation.
pub(crate) fn refund_one(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    resource: Resource,
) -> Result<(), ()> {
    let holder = holder(host, level, chunk(pos)).map_err(|_| ())?;
    refund(host, holder, resource)
}

fn refund(host: &mut dyn ServerHost, holder: Holder, resource: Resource) -> Result<(), ()> {
    let Some(mut saved) = read(host, holder, resource).map_err(|_| ())? else {
        return Ok(());
    };
    if saved
        .ceiling()
        .is_some_and(|ceiling| saved.remaining < ceiling)
    {
        saved.remaining += 1;
        resource
            .deposit()
            .set(host, holder, saved)
            .map_err(|_| ())?;
    }
    Ok(())
}

pub(crate) fn restore(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    entries: &[(Resource, u32)],
) -> Result<Vec<(Resource, u32)>, &'static str> {
    let holder = holder(host, level, chunk(pos))?;
    restore_entries(host, holder, entries)
}

fn restore_entries(
    host: &mut dyn ServerHost,
    holder: Holder,
    entries: &[(Resource, u32)],
) -> Result<Vec<(Resource, u32)>, &'static str> {
    host.transaction(|host, _| {
        let mut result = Vec::with_capacity(entries.len());
        for &(resource, imported) in entries {
            let remaining = if let Some(saved) = read(host, holder, resource)? {
                imported_remaining(saved, imported)?
            } else {
                resource
                    .deposit()
                    .set(
                        host,
                        holder,
                        Reserve {
                            remaining: imported,
                            paper_import: Some(imported),
                            generated_capacity: None,
                        },
                    )
                    .map_err(|_| "The Paper GEO reserve could not be saved.")?;
                imported
            };
            result.push((resource, remaining));
        }
        Ok(result)
    })
}

fn imported_remaining(previous: Reserve, imported: u32) -> Result<u32, &'static str> {
    match previous.paper_import {
        Some(original) if original == imported => Ok(previous.remaining),
        _ => Err("This chunk already has a different GEO reserve."),
    }
}

fn oil_supply(biome: &str) -> u32 {
    match biome {
        "minecraft:beach" | "minecraft:stony_shore" => 6,
        "minecraft:river" => 16,
        "minecraft:swamp" => 20,
        "minecraft:ice_spikes"
        | "minecraft:frozen_ocean"
        | "minecraft:frozen_river"
        | "minecraft:frozen_peaks"
        | "minecraft:snowy_slopes" => 24,
        "minecraft:badlands" | "minecraft:wooded_badlands" | "minecraft:eroded_badlands" => 40,
        "minecraft:desert" => 45,
        "minecraft:ocean"
        | "minecraft:cold_ocean"
        | "minecraft:warm_ocean"
        | "minecraft:lukewarm_ocean" => 64,
        "minecraft:deep_ocean" | "minecraft:deep_cold_ocean" | "minecraft:deep_lukewarm_ocean" => {
            72
        }
        "minecraft:windswept_hills"
        | "minecraft:windswept_gravelly_hills"
        | "minecraft:jagged_peaks" => 20,
        "minecraft:snowy_plains" | "minecraft:snowy_taiga" => 16,
        "minecraft:mushroom_fields" => 20,
        _ => 10,
    }
}

pub(crate) fn scan(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
    resources: [Resource; 4],
    rolls: &Rolls,
) -> Result<Vec<(Resource, u32)>, &'static str> {
    let [x, z] = chunk(pos);
    let holder = holder(host, level, [x, z])?;
    let mut sample = None;
    scan_reserves(
        host,
        holder,
        resources.into_iter().filter(|resource| resource.enabled()),
        |host, resource| {
            if sample.is_none() {
                let biome = level
                    .biome_at(host, [x * 16, pos[1], z * 16])
                    .ok_or("The GEO biome sample is not loaded.")?;
                let dimension = level
                    .dimension()
                    .id(host)
                    .ok_or("The GEO dimension is unknown.")?;
                let environment =
                    Environment::by_dimension(&ENVIRONMENTS.read().unwrap(), &dimension);
                sample = Some((dimension, environment, biome));
            }
            let (dimension, environment, biome) = sample.as_ref().unwrap();
            let generated = resource
                .generate(*environment, biome, |bound| rolls.next(host, level, bound))
                .ok_or("Could not sample a GEO reserve.")?;
            let context = serde_json::json!({
                "dimension": dimension,
                "environment": environment.paper_name(),
                "chunk": [x, z],
                "biome": biome,
                "resource": format!("slimefun:{}", resource.locale_key()),
            });
            Ok(geo_supply_result(
                generated,
                host.edit_mod_action(
                    "slimefun:geo_resource_generation",
                    &context.to_string(),
                    &generated.to_string(),
                )
                .as_deref(),
            ))
        },
    )
}

fn geo_supply_result(original: u32, response: Option<&str>) -> u32 {
    // Paper's GEO event has a nonnegative int setter and cannot cancel generation.
    response
        .and_then(|json| serde_json::from_str::<i32>(json).ok())
        .and_then(|amount| u32::try_from(amount).ok())
        .unwrap_or(original)
}

fn scan_reserves(
    host: &mut dyn ServerHost,
    holder: Holder,
    resources: impl IntoIterator<Item = Resource>,
    mut generate: impl FnMut(&mut dyn ServerHost, Resource) -> Result<u32, &'static str>,
) -> Result<Vec<(Resource, u32)>, &'static str> {
    host.transaction(|host, _| {
        let mut result = Vec::with_capacity(SCANNER_RESOURCES.len());
        for resource in resources {
            let remaining = if let Some(saved) = read(host, holder, resource)? {
                saved.remaining
            } else {
                let remaining = generate(host, resource)?;
                resource
                    .deposit()
                    .set(
                        host,
                        holder,
                        Reserve {
                            remaining,
                            paper_import: None,
                            generated_capacity: MINER_RESOURCES
                                .contains(&resource)
                                .then_some(remaining),
                        },
                    )
                    .map_err(|_| "Could not save the GEO reserve.")?;
                remaining
            };
            result.push((resource, remaining));
        }
        Ok(result)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mining {
    Unscanned,
    Exhausted,
    Available(Resource),
}

pub(crate) fn mining(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [i32; 3],
) -> Result<Mining, &'static str> {
    let holder = holder(host, level, chunk(pos))?;
    mining_in_chunk(host, holder, registered_miner_resources())
}

fn mining_in_chunk(
    host: &mut dyn ServerHost,
    holder: Holder,
    resources: impl Iterator<Item = Resource>,
) -> Result<Mining, &'static str> {
    // GEOMiner.tick checks hasChunkInfo before start. With any mineable
    // resource, choose already distinguishes an empty chunk on the first read.
    let mut resources = resources.peekable();
    if resources.peek().is_none() {
        let unavailable = |_| "The GEO chunk could not be read.";
        for resource in SCANNER_RESOURCES {
            if resource.deposit().has(host, holder).map_err(unavailable)? {
                return Ok(Mining::Exhausted);
            }
        }
        return Ok(if OIL_LOOKUP.has(host, holder).map_err(unavailable)? {
            Mining::Exhausted
        } else {
            Mining::Unscanned
        });
    }
    choose(resources, |resource| {
        read(host, holder, resource).map(|saved| saved.map(|saved| saved.remaining))
    })
}

fn choose(
    resources: impl IntoIterator<Item = Resource>,
    mut supply: impl FnMut(Resource) -> Result<Option<u32>, &'static str>,
) -> Result<Mining, &'static str> {
    for resource in resources {
        match supply(resource)? {
            None => return Ok(Mining::Unscanned),
            Some(0) => {}
            Some(_) => return Ok(Mining::Available(resource)),
        }
    }
    Ok(Mining::Exhausted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_geo_settings_skip_disabled_resources_without_requiring_their_reserves() {
        let config = toml::Value::Table(
            "nether_ice = false\nuranium = false\nsalt = true\noil = 0"
                .parse::<toml::Table>()
                .unwrap(),
        );
        let mask = disabled_resources(Some(&config));
        assert_eq!(disabled_resources(None), 0);
        assert_eq!(
            mask,
            Resource::NetherIce.disabled_bit() | Resource::Uranium.disabled_bit()
        );
        assert_eq!(
            choose(miner_resources(mask), |resource| {
                assert_eq!(resource, Resource::Salt);
                Ok(Some(2))
            }),
            Ok(Mining::Available(Resource::Salt))
        );
    }

    #[test]
    fn a_miner_without_registered_ores_still_checks_for_chunk_info() {
        for oil in [true, false] {
            let mut host = mod_api::testing::FakeHost::new();
            let holder = Holder::Chunk([4, -2]);
            let config = format!("nether_ice=false\nuranium=false\nsalt=false\noil={oil}")
                .parse::<toml::Table>()
                .unwrap();
            let mask = disabled_resources(Some(&toml::Value::Table(config)));
            let status =
                |host: &mut dyn ServerHost| mining_in_chunk(host, holder, miner_resources(mask));
            assert_eq!(status(&mut host), Ok(Mining::Unscanned));
            assert_eq!(status(&mut host), Ok(Mining::Unscanned));
            if oil {
                assert_eq!(supply_in_chunk(&mut host, holder, Resource::Oil), Ok(None));
                assert_eq!(status(&mut host), Ok(Mining::Exhausted));
            }
            for resource in SCANNER_RESOURCES {
                assert!(read(&mut host, holder, resource).unwrap().is_none());
            }
            let resources = SCANNER_RESOURCES
                .into_iter()
                .filter(|r| r.disabled_bit() & mask == 0);
            let scanned = scan_reserves(&mut host, holder, resources, |_, r| {
                assert_eq!(r, Resource::Oil);
                Ok(7)
            })
            .unwrap();
            if oil {
                assert_eq!(scanned, [(Resource::Oil, 7)]);
                assert_eq!(status(&mut host), Ok(Mining::Exhausted));
            } else {
                assert!(scanned.is_empty());
                assert_eq!(status(&mut host), Ok(Mining::Unscanned));
            }
        }
    }

    #[test]
    fn partial_geo_imports_preserve_scan_priority_without_generating_reserves() {
        let mut host = mod_api::testing::FakeHost::new();
        let holder = Holder::Chunk([3, -5]);
        restore_entries(&mut host, holder, &[(Resource::Oil, 0)]).unwrap();
        let status =
            |host: &mut dyn ServerHost, mask| mining_in_chunk(host, holder, miner_resources(mask));
        assert_eq!(status(&mut host, u8::MAX), Ok(Mining::Exhausted));
        assert_eq!(status(&mut host, 0), Ok(Mining::Unscanned));
        restore_entries(&mut host, holder, &[(Resource::Uranium, 2)]).unwrap();
        assert_eq!(
            status(&mut host, 0),
            Ok(Mining::Available(Resource::Uranium))
        );
        assert_eq!(
            status(&mut host, Resource::Uranium.disabled_bit()),
            Ok(Mining::Unscanned)
        );
        assert_eq!(
            read(&mut host, holder, Resource::Uranium)
                .unwrap()
                .unwrap()
                .remaining,
            2
        );
        assert!(
            read(&mut host, holder, Resource::NetherIce)
                .unwrap()
                .is_none()
        );
        assert!(read(&mut host, holder, Resource::Salt).unwrap().is_none());
    }

    #[test]
    fn reserve_rolls_back_with_operation_and_multiresource_import_is_atomic() {
        let mut host = mod_api::testing::FakeHost::new();
        let holder = Holder::Chunk([-1, 2]);
        let salt = Resource::Salt;
        let uranium = Resource::Uranium;
        let ice = Resource::NetherIce;
        let initial = [(salt, 8), (uranium, 0)];
        assert_eq!(
            restore_entries(&mut host, holder, &initial),
            Ok(initial.to_vec())
        );
        let refused: Result<(), ()> = host.transaction(|host, _| {
            consume(host, holder, salt)?;
            Err(())
        });
        assert_eq!(refused, Err(()));
        assert_eq!(read(&mut host, holder, salt).unwrap().unwrap().remaining, 8);
        assert_eq!(consume(&mut host, holder, salt), Ok(()));
        assert_eq!(consume(&mut host, holder, uranium), Err(()));
        assert_eq!(
            restore_entries(&mut host, holder, &initial),
            Ok(vec![(salt, 7), (uranium, 0)])
        );
        assert!(restore_entries(&mut host, holder, &[(ice, 6), (salt, 5)]).is_err());
        assert!(read(&mut host, holder, ice).unwrap().is_none());
        assert_eq!(read(&mut host, holder, salt).unwrap().unwrap().remaining, 7);
    }

    #[test]
    fn resource_tables_follow_paper_and_one_sided_exclusive_deviation() {
        assert_eq!(chunk([-1, 80, -17]), [-1, -2]);
        let ow = Environment::Normal;
        let nether = Environment::Nether;
        let end = Environment::End;
        for (resource, dimension, biome, base, bound) in [
            (Resource::Oil, ow, "minecraft:plains", 10, 8),
            (Resource::Oil, ow, "minecraft:stony_shore", 6, 8),
            (Resource::Oil, ow, "minecraft:snowy_taiga", 16, 8),
            (Resource::Oil, ow, "minecraft:jagged_peaks", 20, 8),
            (Resource::Oil, ow, "minecraft:frozen_ocean", 24, 8),
            (Resource::Oil, ow, "minecraft:badlands", 40, 8),
            (Resource::Oil, ow, "minecraft:desert", 45, 8),
            (Resource::Oil, ow, "minecraft:warm_ocean", 64, 8),
            (Resource::Oil, ow, "minecraft:deep_cold_ocean", 72, 8),
            (
                Resource::NetherIce,
                nether,
                "minecraft:nether_wastes",
                32,
                6,
            ),
            (
                Resource::NetherIce,
                nether,
                "minecraft:warped_forest",
                48,
                6,
            ),
            (
                Resource::NetherIce,
                nether,
                "minecraft:basalt_deltas",
                64,
                6,
            ),
            (Resource::Uranium, ow, "minecraft:plains", 4, 2),
            (Resource::Uranium, ow, "minecraft:beach", 5, 2),
            (Resource::Uranium, ow, "minecraft:stony_peaks", 8, 2),
            (Resource::Uranium, ow, "minecraft:dripstone_caves", 12, 2),
            (Resource::Salt, ow, "minecraft:plains", 6, 18),
            (Resource::Salt, nether, "minecraft:basalt_deltas", 8, 18),
            (Resource::Salt, ow, "minecraft:swamp", 20, 18),
            (Resource::Salt, ow, "minecraft:stony_shore", 40, 18),
            (Resource::Salt, ow, "minecraft:warm_ocean", 60, 18),
        ] {
            let values: Vec<_> = (0..bound)
                .map(|value| {
                    resource
                        .generate(dimension, biome, |actual| {
                            assert_eq!(actual, bound);
                            Some(value)
                        })
                        .unwrap()
                })
                .collect();
            assert_eq!(values, (base..base + bound).collect::<Vec<_>>());
        }
        for (resource, dimension) in [
            (Resource::Oil, nether),
            (Resource::Uranium, nether),
            (Resource::NetherIce, ow),
            (Resource::Salt, end),
            (Resource::Salt, Environment::Custom),
        ] {
            assert_eq!(
                resource.generate(dimension, "minecraft:desert", |_| unreachable!()),
                Some(0)
            );
        }
    }

    #[test]
    fn paper_environment_generation_distinguishes_mapped_worlds_and_reuses_saved_reserves() {
        use mod_api::{Attachments, testing::FakeHost};

        let config = r#"
            [worlds."pigeon:normal"]
            geo-environment = "normal"

            [worlds."pigeon:nether"]
            geo-environment = "nether"

            [worlds."pigeon:end"]
            geo-environment = "the_end"

            [worlds."pigeon:custom"]
            geo-environment = "custom"

            [worlds."pigeon:unknown"]
            geo-environment = "unknown"
        "#
        .parse::<toml::Table>()
        .unwrap();
        let environments = configured_environments(config.get("worlds"));
        let holder = Holder::Chunk([3, 1]);
        let oil = Resource::Oil;
        for (dimension, expected) in [
            ("minecraft:overworld", 10),
            ("pigeon:normal", 10),
            ("pigeon:nether", 0),
            ("pigeon:end", 0),
            ("pigeon:custom", 0),
            ("pigeon:unknown", 0),
            ("pigeon:unspecified", 0),
        ] {
            let mut host = FakeHost::new();
            let environment = Environment::by_dimension(&environments, dimension);
            let generated = scan_reserves(&mut host, holder, [oil], |_, resource| {
                Ok(resource
                    .generate(environment, "minecraft:plains", |_| Some(0))
                    .unwrap())
            });
            assert_eq!(generated, Ok(vec![(oil, expected)]), "{dimension}");
            let mut restarted = FakeHost::new();
            restarted.attachments = Attachments::from_nbt(host.attachments.to_nbt());
            assert_eq!(
                scan_reserves(&mut restarted, holder, [oil], |_, _| unreachable!()),
                generated,
            );
        }
        let nether = Environment::by_dimension(&environments, "pigeon:nether");
        assert_eq!(
            Resource::NetherIce.base_supply(nether, "minecraft:nether_wastes"),
            32
        );

        let mut imported = FakeHost::new();
        let initial = [(oil, 0), (Resource::Salt, 8)];
        assert_eq!(
            restore_entries(&mut imported, holder, &initial),
            Ok(initial.to_vec())
        );
        let mut restarted = FakeHost::new();
        restarted.attachments = Attachments::from_nbt(imported.attachments.to_nbt());
        assert_eq!(
            scan_reserves(
                &mut restarted,
                holder,
                [Resource::Salt, oil],
                |_, _| unreachable!()
            ),
            Ok(vec![(Resource::Salt, 8), (oil, 0)]),
        );
    }

    #[test]
    fn paper_exhaustion_is_distinct_from_unscanned_and_reimport_cannot_refill() {
        for resource in SCANNER_RESOURCES {
            let exhausted = Reserve {
                remaining: 0,
                paper_import: Some(8),
                generated_capacity: None,
            };
            let serialized = exhausted.encode(resource).unwrap();
            assert_eq!(
                serialized.get(&resource.paper_key().into()),
                Some(&Tag::Int(0))
            );
            assert_eq!(Reserve::decode(&serialized, resource), Ok(exhausted));
            assert_eq!(imported_remaining(exhausted, 8), Ok(0));
            assert!(imported_remaining(exhausted, 9).is_err());
            let generated = Reserve {
                remaining: 8,
                paper_import: None,
                generated_capacity: None,
            };
            assert!(imported_remaining(generated, 8).is_err());
        }
        assert_eq!(OIL_DEPOSIT.name, "geo_oil");
        let legacy = Compound::from([("slimefun-oil".into(), Tag::Int(0))]);
        assert_eq!(
            Reserve::decode(&legacy, Resource::Oil).unwrap().remaining,
            0
        );
        assert_eq!(choose(MINER_RESOURCES, |_| Ok(None)), Ok(Mining::Unscanned));
        assert_eq!(
            choose(MINER_RESOURCES, |_| Ok(Some(0))),
            Ok(Mining::Exhausted)
        );
        assert_eq!(
            choose(MINER_RESOURCES, |_| Ok(Some(1))),
            Ok(Mining::Available(Resource::Uranium))
        );
        assert_eq!(
            choose(MINER_RESOURCES, |resource| match resource {
                Resource::Uranium => Ok(Some(0)),
                Resource::NetherIce => Ok(Some(1)),
                _ => unreachable!(),
            }),
            Ok(Mining::Available(Resource::NetherIce)),
        );
    }

    #[test]
    fn the_first_debit_adopts_a_legacy_reserve_cap_and_refunds_do_not_exceed_it() {
        let mut host = mod_api::testing::FakeHost::new();
        let holder = Holder::Chunk([3, -4]);
        let resource = Resource::Salt;
        resource
            .deposit()
            .set(
                &mut host as &mut dyn ServerHost,
                holder,
                Reserve {
                    remaining: 4,
                    paper_import: None,
                    generated_capacity: None,
                },
            )
            .unwrap();
        consume(&mut host, holder, resource).unwrap();
        consume(&mut host, holder, resource).unwrap();
        assert_eq!(
            read(&mut host, holder, resource)
                .unwrap()
                .unwrap()
                .ceiling(),
            Some(4)
        );
        for _ in 0..3 {
            refund(&mut host, holder, resource).unwrap();
        }
        let saved = read(&mut host, holder, resource).unwrap().unwrap();
        assert_eq!((saved.remaining, saved.generated_capacity), (4, Some(4)));
        assert_eq!(
            Reserve::decode(&saved.encode(resource).unwrap(), resource),
            Ok(saved)
        );
    }
}
