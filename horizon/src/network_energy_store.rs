// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentForm, AttachmentPolicy, AttachmentType,
    AttachmentWrite, Compound, DimensionKey, Holder, Host, LevelRef, ServerHost, Tag,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use super::{BlockData, Component, Position, dimension_name, is_plain_carrier, saved_id};

const NAMESPACE: &str = "slimefun";

// The save-wide map can be written without its block's chunk or dimension being loaded.
// Both checkpoints store absolute values, with generation for replacement and revision
// for the independent on-disk ordering of the chunk and server attachment files.
struct Account {
    id: String,
    generation: i64,
    revision: i64,
    charge: u32,
    retired: bool,
}

static LAST_GENERATION: AttachmentType<i64> = AttachmentType {
    namespace: NAMESPACE,
    name: "energy_generation",
    default: || 0,
    sync: false,
    copy_on_death: false,
    codec: Some(AttachmentCodec {
        encode: |n| Ok(Compound::from([("last".into(), Tag::Long(*n))])),
        decode: |map| counter(map, "last"),
    }),
};

pub(super) fn key(dimension: &str, [x, y, z]: Position) -> String {
    format!("energy/{}/{x}/{y}/{z}", dimension.replace(':', "/"))
}

pub(super) fn level_key(
    host: &dyn Host,
    level: LevelRef,
    pos: Position,
) -> Result<String, AttachmentError> {
    let name = match level.dimension() {
        DimensionKey::OVERWORLD => "minecraft:overworld",
        DimensionKey::NETHER => "minecraft:the_nether",
        DimensionKey::END => "minecraft:the_end",
        custom => return Ok(key(&custom.id(host).ok_or(AttachmentError::Decode)?, pos)),
    };
    Ok(key(name, pos))
}

pub(super) fn tracked(component: Component) -> bool {
    matches!(
        component,
        Component::ElectricMachine { .. }
            | Component::GpsTransmitter { .. }
            | Component::Capacitor(_)
            | Component::EnergyConnector
    )
}

pub(super) fn counter(data: &Compound, field: &str) -> Result<i64, AttachmentError> {
    match data.get(&field.into()) {
        Some(Tag::Long(n)) if *n >= 0 => Ok(*n),
        _ => Err(AttachmentError::Decode),
    }
}

impl Account {
    fn marker(data: &BlockData) -> Self {
        Self {
            id: data.id.clone(),
            generation: data.energy_generation,
            revision: data.energy_revision,
            charge: data.charge,
            retired: false,
        }
    }

    fn decode(data: &Compound) -> Result<Self, AttachmentError> {
        let Some(Tag::Int(charge)) = data.get(&"charge".into()) else {
            return Err(AttachmentError::Decode);
        };
        let retired = match data.get(&"retired".into()) {
            None => false,
            Some(Tag::Byte(1)) => true,
            _ => return Err(AttachmentError::Decode),
        };
        Ok(Self {
            id: if retired {
                String::new()
            } else {
                saved_id(data).ok_or(AttachmentError::Decode)?
            },
            generation: counter(data, "generation")?,
            revision: counter(data, "revision")?,
            charge: (*charge).try_into().map_err(|_| AttachmentError::Decode)?,
            retired,
        })
    }

    fn write(&self, host: &mut dyn ServerHost, name: &str) -> Result<(), AttachmentError> {
        let mut encoded = Compound::from([
            ("id".into(), Tag::String(self.id.as_str().into())),
            ("generation".into(), Tag::Long(self.generation)),
            ("revision".into(), Tag::Long(self.revision)),
            (
                "charge".into(),
                Tag::Int(
                    self.charge
                        .try_into()
                        .map_err(|_| AttachmentError::Decode)?,
                ),
            ),
        ]);
        if self.retired {
            encoded.insert("retired".into(), Tag::Byte(1));
        }
        host.attachments().store(
            Holder::Server,
            NAMESPACE,
            name,
            Arc::new(encoded.clone()),
            AttachmentForm {
                encoded: Some(encoded),
                write: AttachmentWrite::Set,
                policy: AttachmentPolicy {
                    copy_on_death: false,
                    sync: false,
                },
            },
        )
    }
}

fn get(host: &mut dyn ServerHost, name: &str) -> Result<Option<Account>, AttachmentError> {
    let store = host.attachments();
    if let Some(value) = store.decoded(Holder::Server, NAMESPACE, name)? {
        return Account::decode(
            value
                .downcast_ref::<Compound>()
                .ok_or(AttachmentError::TypeMismatch)?,
        )
        .map(Some);
    }
    store
        .saved(Holder::Server, NAMESPACE, name)?
        .as_ref()
        .map(Account::decode)
        .transpose()
}

// A stale server snapshot can precede a newer chunk on disk. After opening a save,
// only the first live witness can establish which revision won. This witness is
// transaction-aware but deliberately ephemeral, like Paper's in-process graph.
fn witnessed(
    host: &mut dyn ServerHost,
    name: &str,
    generation: i64,
) -> Result<bool, AttachmentError> {
    let value = host
        .attachments()
        .decoded(Holder::Server, NAMESPACE, &format!("seen/{name}"))?;
    match value {
        None => Ok(false),
        Some(value) => Ok(counter(
            value
                .downcast_ref::<Compound>()
                .ok_or(AttachmentError::TypeMismatch)?,
            "generation",
        )? == generation),
    }
}

pub(super) fn witness(
    host: &mut dyn ServerHost,
    name: &str,
    generation: i64,
) -> Result<(), AttachmentError> {
    if witnessed(host, name, generation)? {
        return Ok(());
    }
    let value = Compound::from([("generation".into(), Tag::Long(generation))]);
    host.attachments().store(
        Holder::Server,
        NAMESPACE,
        &format!("seen/{name}"),
        Arc::new(value),
        AttachmentForm {
            encoded: None,
            write: AttachmentWrite::Set,
            policy: AttachmentPolicy {
                copy_on_death: false,
                sync: false,
            },
        },
    )
}

pub(super) fn offline_charge(host: &mut dyn ServerHost, name: &str, id: &str) -> Option<u32> {
    if pending(name) {
        return None;
    }
    get(host, name)
        .ok()
        .flatten()
        .filter(|e| !e.retired && e.id == id && witnessed(host, name, e.generation) == Ok(true))
        .map(|e| e.charge)
}

pub(super) fn update_offline(
    host: &mut dyn ServerHost,
    name: &str,
    id: &str,
    expected: u32,
    charge: u32,
) -> Result<(), AttachmentError> {
    if pending(name) {
        return Err(AttachmentError::Decode);
    }
    let mut entry = get(host, name)?
        .filter(|e| !e.retired && e.id == id && e.charge == expected)
        .ok_or(AttachmentError::Decode)?;
    if !witnessed(host, name, entry.generation)? {
        return Err(AttachmentError::Decode);
    }
    entry.revision = entry
        .revision
        .checked_add(1)
        .ok_or(AttachmentError::Decode)?;
    entry.charge = charge;
    entry.write(host, name)
}

pub(super) fn create(
    host: &mut dyn ServerHost,
    name: &str,
    data: &mut BlockData,
) -> Result<(), AttachmentError> {
    let previous = get(host, name)?.map_or(0, |entry| entry.generation);
    let removed = RETIRED
        .lock()
        .unwrap()
        .get(name)
        .and_then(|entry| *entry)
        .unwrap_or(0);
    let sequence = LAST_GENERATION
        .get_existing(host, Holder::Server)?
        .unwrap_or(0);
    data.energy_generation = previous
        .max(removed)
        .max(sequence)
        .checked_add(1)
        .ok_or(AttachmentError::Decode)?;
    LAST_GENERATION.set(host, Holder::Server, data.energy_generation)?;
    Account::marker(data).write(host, name)?;
    witness(host, name, data.energy_generation)
}

pub(super) enum Checkpoint {
    Equal,
    WriteAccount,
    WriteMarker,
}

// Pure inspection: e.g. checking an invalid Paper menu must never modify a legacy save.
pub(super) fn reconcile(
    host: &mut dyn ServerHost,
    name: &str,
    data: &mut BlockData,
) -> Result<Checkpoint, AttachmentError> {
    if pending(name) {
        return Err(AttachmentError::Decode);
    }
    let Some(entry) = get(host, name)? else {
        return Ok(Checkpoint::WriteAccount);
    };
    if entry.generation < data.energy_generation {
        return Ok(Checkpoint::WriteAccount);
    }
    if entry.generation != data.energy_generation || entry.retired || entry.id != data.id {
        return Err(AttachmentError::Decode);
    }
    match entry.revision.cmp(&data.energy_revision) {
        std::cmp::Ordering::Less => Ok(Checkpoint::WriteAccount),
        std::cmp::Ordering::Greater => {
            data.charge = entry.charge;
            data.energy_revision = entry.revision;
            Ok(Checkpoint::WriteMarker)
        }
        std::cmp::Ordering::Equal if entry.charge == data.charge => Ok(Checkpoint::Equal),
        _ => Err(AttachmentError::Decode),
    }
}

pub(super) fn checkpoint(
    host: &mut dyn ServerHost,
    name: &str,
    data: &BlockData,
) -> Result<(), AttachmentError> {
    Account::marker(data).write(host, name)
}

pub(super) fn persist(
    host: &mut dyn ServerHost,
    name: &str,
    data: &mut BlockData,
) -> Result<(), AttachmentError> {
    if pending(name) {
        return Err(AttachmentError::Decode);
    }
    if let Some(entry) = get(host, name)? {
        if entry.generation > data.energy_generation
            || (entry.generation == data.energy_generation
                && (entry.retired || entry.id != data.id || entry.revision > data.energy_revision))
        {
            return Err(AttachmentError::Decode);
        }
        if entry.generation == data.energy_generation
            && entry.revision == data.energy_revision
            && entry.charge == data.charge
        {
            return Ok(());
        }
    }
    data.energy_revision = data
        .energy_revision
        .checked_add(1)
        .ok_or(AttachmentError::Decode)?;
    checkpoint(host, name, data)
}

static RETIRED: Mutex<BTreeMap<String, Option<i64>>> = Mutex::new(BTreeMap::new());

fn pending(name: &str) -> bool {
    RETIRED.lock().unwrap().contains_key(name)
}

fn discard(
    host: &mut dyn ServerHost,
    name: &str,
    removed_generation: Option<i64>,
) -> Result<(), AttachmentError> {
    let old = get(host, name)?;
    if old.is_none() && removed_generation.is_none() {
        return Ok(());
    }
    if let (Some(entry), Some(removed)) = (&old, removed_generation)
        && removed < entry.generation
    {
        // A delayed notification from a superseded installation has no claim on its replacement.
        return Ok(());
    }
    let seen = format!("seen/{name}");
    if host.attachments().holds(Holder::Server, NAMESPACE, &seen)? {
        host.attachments()
            .discard(Holder::Server, NAMESPACE, &seen, false)?;
    }
    if let Some(entry) = &old
        && entry.retired
        && removed_generation.is_none_or(|value| value <= entry.generation)
    {
        return Ok(());
    }
    // Retain a generation fence. A chunk from before the break can reach disk after the world.
    let dead = Account {
        id: "retired".to_owned(),
        generation: removed_generation
            .unwrap_or(0)
            .max(old.map_or(0, |entry| entry.generation)),
        revision: 0,
        charge: 0,
        retired: true,
    };
    dead.write(host, name)
}

pub(crate) fn discard_here(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
) -> Result<(), AttachmentError> {
    let name = level_key(host, level, pos)?;
    let marker = super::raw_block_data(host, level, pos);
    let generation = marker
        .filter(|m| Component::for_item(&m.id).is_some_and(tracked))
        .map(|m| m.energy_generation);
    discard(host, &name, generation)
}

pub(super) fn discard_missing(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Position,
    id: &str,
) -> Result<(), AttachmentError> {
    let name = level_key(host, level, pos)?;
    if let Some(account) = get(host, &name)?
        && !account.retired
        && account.id == id
    {
        discard(host, &name, Some(account.generation))?;
    }
    Ok(())
}

pub(crate) fn observe_removed(level: &dyn mod_api::LevelHost, event: &mod_api::BlockChangedEvent) {
    let Some(old) = level.state_block(event.old) else {
        return;
    };
    if Some(old) == level.state_block(event.new)
        || !(is_plain_carrier(old)
            || matches!(
                old,
                "minecraft:furnace"
                    | "minecraft:smoker"
                    | "minecraft:blast_furnace"
                    | "minecraft:enchanting_table"
                    | "minecraft:player_head"
                    | "minecraft:player_wall_head"
            ))
    {
        return;
    }
    let pos = [event.pos.x, event.pos.y, event.pos.z];
    let marker = if is_plain_carrier(old) {
        let [x, y, z] = pos;
        level
            .chunk_saved_attachment(
                [x.div_euclid(16), z.div_euclid(16)],
                NAMESPACE,
                super::PLAIN_NODES.name,
            )
            .and_then(
                |chunk| match chunk.get(&format!("{x},{y},{z}").as_str().into()) {
                    Some(Tag::Compound(marker)) => Some(marker.clone()),
                    _ => None,
                },
            )
    } else {
        level.block_entity_at(pos).and_then(|be| {
            level.block_entity_saved_attachment(be, NAMESPACE, super::NETWORK_STATE.name)
        })
    };
    let generation = marker.and_then(|data| {
        if !Component::for_item(&saved_id(&data)?).is_some_and(tracked) {
            return None;
        }
        Some(counter(&data, "energy_generation").unwrap_or(0))
    });
    let name = key(dimension_name(&event.dimension), pos);
    let mut pending = RETIRED.lock().unwrap();
    let entry = pending.entry(name).or_default();
    *entry = (*entry).max(generation);
}

pub(super) fn placed(name: &str) {
    RETIRED.lock().unwrap().remove(name);
}

pub(crate) fn flush_retired(host: &mut dyn ServerHost) {
    RETIRED
        .lock()
        .unwrap()
        .retain(|name, generation| discard(host, name, *generation).is_err());
}

pub(crate) fn clear_removals() {
    RETIRED.lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network_runtime::{
        Discovery, Nodes, Order, capacity_updates, connected_nodes, distribute_charge, imported,
    };
    use mod_api::{Attachments, HostTransaction, testing::FakeHost};

    const OVERWORLD: &str = "minecraft:overworld";

    #[test]
    fn the_loaded_regulator_charges_a_remote_consumer_and_uses_its_post_restart_balance_once() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let root = [0, 70, 0];
        let remote = [96, 70, 0];
        let name = key(OVERWORLD, remote);
        let mut nodes = Nodes::new();
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        nodes.insert(root, device("ENERGY_REGULATOR").0);
        for x in (6..96).step_by(6) {
            let pos = [x, 70, 0];
            let (relay, mut marker) = device("ENERGY_CONNECTOR");
            create(&mut host, &key(OVERWORLD, pos), &mut marker).unwrap();
            nodes.insert(pos, relay);
        }
        let supply = [90, 71, 0];
        let (capacitor, mut capacitor_marker) = device("SMALL_CAPACITOR");
        capacitor_marker.charge = 40;
        create(&mut host, &key(OVERWORLD, supply), &mut capacitor_marker).unwrap();
        nodes.insert(supply, capacitor);
        let (furnace, mut old_chunk) = device("ELECTRIC_FURNACE");
        old_chunk.charge = 9;
        nodes.insert(remote, furnace);
        // Only the chunk attachment exists when migrating a legacy installation.
        assert!(matches!(
            reconcile(&mut host, &name, &mut old_chunk),
            Ok(Checkpoint::WriteAccount)
        ));
        assert!(get(&mut host, &name).unwrap().is_none());
        checkpoint(&mut host, &name, &old_chunk).unwrap();
        witness(&mut host, &name, old_chunk.energy_generation).unwrap();
        let loaded = BTreeMap::from([(root, (&nodes[&root], 0))]);
        let discover = |host: &mut FakeHost| {
            let connected = connected_nodes(host, level, &nodes, &loaded, |_, _| false);
            let mut graph = Discovery::default();
            let groups = graph.discover(&connected, 4000, |_| false);
            let consumers = graph.ordered_members(root, Order::Consumer, &groups[0].2);
            assert_eq!(consumers, [remote]);
            assert!(!loaded.contains_key(&remote));
            capacity_updates(40, &connected, &consumers)
        };
        assert_eq!(discover(&mut host), [(remote, 49)]);
        let connected = connected_nodes(&mut host, level, &nodes, &loaded, |_, _| false);
        let mut graph = Discovery::default();
        let groups = graph.discover(&connected, 4000, |_| false);
        let members = &groups[0].2;
        assert_eq!(
            graph.ordered_members(root, Order::Capacitor, members),
            [supply]
        );
        let distribute = |host: &mut dyn ServerHost, connected: &BTreeMap<_, _>| {
            host.transaction(|host, _| {
                distribute_charge(host, level, OVERWORLD, connected, &loaded, 40, members)
            })
        };
        let mut stale = connected.clone();
        stale.insert(supply, (&nodes[&supply], 41));
        assert!(distribute(&mut host, &stale).is_err());
        assert_eq!(
            offline_charge(&mut host, &name, "ELECTRIC_FURNACE"),
            Some(9)
        );
        assert_eq!(
            offline_charge(&mut host, &key(OVERWORLD, supply), "SMALL_CAPACITOR"),
            Some(40)
        );
        distribute(&mut host, &connected).unwrap();
        assert_eq!(
            offline_charge(&mut host, &key(OVERWORLD, supply), "SMALL_CAPACITOR"),
            Some(0)
        );
        let server_saved = host.attachments.to_nbt();
        let mut restarted = FakeHost::new();
        restarted.attachments = Attachments::from_nbt(server_saved.clone());
        assert!(offline_charge(&mut restarted, &name, "ELECTRIC_FURNACE").is_none());
        assert!(update_offline(&mut restarted, &name, "ELECTRIC_FURNACE", 49, 64).is_err());
        let mut loaded_again = old_chunk.clone();
        assert!(matches!(
            reconcile(&mut restarted, &name, &mut loaded_again),
            Ok(Checkpoint::WriteMarker)
        ));
        assert_eq!(loaded_again.charge, 49);
        assert!(matches!(
            reconcile(&mut restarted, &name, &mut loaded_again),
            Ok(Checkpoint::Equal)
        ));
        loaded_again.charge -= 5;
        persist(&mut restarted, &name, &mut loaded_again).unwrap();
        let mut stale_chunk = old_chunk.clone();
        reconcile(&mut restarted, &name, &mut stale_chunk).unwrap();
        assert_eq!(stale_chunk.charge, 44);
        // Conversely, a chunk saved after spending power wins over an older save-wide file.
        restarted.attachments = Attachments::from_nbt(server_saved);
        assert!(matches!(
            reconcile(&mut restarted, &name, &mut loaded_again),
            Ok(Checkpoint::WriteAccount)
        ));
        assert_eq!(loaded_again.charge, 44);
        checkpoint(&mut restarted, &name, &loaded_again).unwrap();
        witness(&mut restarted, &name, loaded_again.energy_generation).unwrap();
        let mut contradictory = loaded_again.clone();
        contradictory.charge = 64;
        assert!(reconcile(&mut restarted, &name, &mut contradictory).is_err());
        let aborted = (&mut restarted as &mut dyn ServerHost).transaction(|host, _| {
            update_offline(host, &name, "ELECTRIC_FURNACE", 44, 64).unwrap();
            Err::<(), _>(())
        });
        assert!(aborted.is_err());
        assert_eq!(
            offline_charge(&mut restarted, &name, "ELECTRIC_FURNACE"),
            Some(44)
        );
        assert_eq!(discover(&mut host), [(remote, 64)]);
        discard(&mut host, &key(OVERWORLD, [42, 70, 0]), None).unwrap();
        let connected = connected_nodes(&mut host, level, &nodes, &loaded, |_, _| false);
        let mut graph = Discovery::default();
        let groups = graph.discover(&connected, 4000, |_| false);
        assert!(
            graph
                .ordered_members(root, Order::Consumer, &groups[0].2)
                .is_empty()
        );
    }

    #[test]
    fn a_retirement_survives_restart_and_a_replacement_never_inherits_its_predecessors_charge() {
        let mut host = FakeHost::new();
        let pos = [-17, 70, 32];
        let name = key(OVERWORLD, pos);
        let (_, mut first) = imported("ELECTRIC_FURNACE", &toml::Table::new()).unwrap();
        create(&mut host, &name, &mut first).unwrap();
        update_offline(&mut host, &name, &first.id, 0, 56).unwrap();
        assert!(offline_charge(&mut host, &key("minecraft:the_nether", pos), &first.id).is_none());
        RETIRED
            .lock()
            .unwrap()
            .insert(name.clone(), Some(first.energy_generation));
        assert!(offline_charge(&mut host, &name, &first.id).is_none());
        assert!(update_offline(&mut host, &name, &first.id, 56, 64).is_err());
        flush_retired(&mut host);
        assert!(!pending(&name));
        let mut restarted = FakeHost::new();
        restarted.attachments = Attachments::from_nbt(host.attachments.to_nbt());
        assert!(offline_charge(&mut restarted, &name, &first.id).is_none());
        assert!(reconcile(&mut restarted, &name, &mut first).is_err());
        let (_, mut second) = imported("ELECTRIC_FURNACE", &toml::Table::new()).unwrap();
        create(&mut restarted, &name, &mut second).unwrap();
        assert!(second.energy_generation > first.energy_generation);
        discard(&mut restarted, &name, Some(first.energy_generation)).unwrap();
        assert!(reconcile(&mut restarted, &name, &mut first).is_err());
        assert_eq!(offline_charge(&mut restarted, &name, &second.id), Some(0));
        assert!(update_offline(&mut restarted, &name, &second.id, 56, 60).is_err());
        assert!(offline_charge(&mut restarted, &name, "GPS_TRANSMITTER_2").is_none());
    }
}
