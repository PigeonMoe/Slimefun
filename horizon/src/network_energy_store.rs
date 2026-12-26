// SPDX-License-Identifier: GPL-3.0-only

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentForm, AttachmentPolicy, AttachmentType,
    AttachmentWrite, Compound, DimensionKey, Holder, Host, HostTransaction, LevelRef, SavedBlock,
    SavedBlockAttachment, SavedBlockReadError, ServerHost, Tag,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use super::{
    BlockData, Component, NETWORK_STATE, Node, Position, accepts_carrier, dimension_name,
    is_plain_carrier, is_plain_node, plain_network, saved_id,
};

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
    inventory: Option<Compound>,
    reactor_production: bool,
}

#[derive(PartialEq)]
pub(crate) struct MenuSnapshot {
    pub(crate) generation: i64,
    revision: i64,
    pub(crate) inventory: Compound,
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

pub(super) fn tracked(component: Component, id: &str) -> bool {
    matches!(
        component,
        Component::ElectricMachine { .. }
            | Component::GpsTransmitter { .. }
            | Component::Capacitor(_)
            | Component::EnergyConnector
    ) || has_authoritative_menu(id)
}

pub(crate) fn has_authoritative_menu(id: &str) -> bool {
    crate::fuel_generators::generator(id).is_some()
        || super::reactors::cold_inventory(id)
        || id == super::reactors::REACTOR_ACCESS_PORT.id()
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
            inventory: None,
            reactor_production: data.reactor_production,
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
            inventory: match data.get(&"inventory".into()) {
                Some(Tag::Compound(menu)) if !retired => Some(menu.clone()),
                None => None,
                _ => return Err(AttachmentError::Decode),
            },
            reactor_production: match data.get(&"reactor_production".into()) {
                None => false,
                Some(Tag::Byte(1)) if !retired => true,
                _ => return Err(AttachmentError::Decode),
            },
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
        if let Some(inventory) = &self.inventory {
            encoded.insert("inventory".into(), Tag::Compound(inventory.clone()));
        }
        if self.reactor_production {
            encoded.insert("reactor_production".into(), Tag::Byte(1));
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

// A newer chunk can reach disk before the server account. Each boot verifies the
// resident block or its authoritative saved column before using the account.
// The transaction-aware witness is never persisted across boots.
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

pub(super) type ColdCandidates<'a> = Vec<(Position, &'a Node, String)>;

#[derive(Default)]
pub(super) struct ColdScan {
    next: Option<Position>,
    rejected: BTreeSet<Position>,
}

impl ColdScan {
    pub(super) fn forget(&mut self, pos: Position) {
        self.rejected.remove(&pos);
    }

    pub(super) fn connect<'a>(
        &mut self,
        host: &mut dyn ServerHost,
        candidates: ColdCandidates<'a>,
        mut budget: u32,
        connected: &mut BTreeMap<Position, (&'a Node, u32)>,
        mut read: impl FnMut(
            &dyn ServerHost,
            Position,
            SavedBlockAttachment,
            &str,
            &str,
        ) -> Result<Option<SavedBlock>, SavedBlockReadError>,
    ) {
        let start = self.next.take().map_or(0, |next| {
            candidates.partition_point(|(pos, _, _)| *pos < next)
        });
        for (pos, node, name) in candidates[start..].iter().chain(&candidates[..start]) {
            if self.rejected.contains(pos) || pending(name) {
                continue;
            }
            if budget == 0 {
                self.next = Some(*pos);
                break;
            }
            budget -= 1;
            let (target, attachment) = if is_plain_node(node.component) {
                (
                    SavedBlockAttachment::ChunkEntry(plain_network::key(*pos)),
                    plain_network::NODES.name,
                )
            } else {
                (SavedBlockAttachment::BlockEntity, NETWORK_STATE.name)
            };
            match read(host, *pos, target, NAMESPACE, attachment) {
                Ok(saved) => {
                    let marker = saved.and_then(|saved| saved_marker(node, saved));
                    let charge = marker.map(|marker| witness_saved(host, name, marker));
                    match charge {
                        Some(Ok(charge)) => {
                            connected.insert(*pos, (node, charge));
                        }
                        None | Some(Err(AttachmentError::Decode)) => {
                            // A loaded block can still establish a live witness later.
                            self.rejected.insert(*pos);
                        }
                        Some(Err(_)) => {}
                    }
                }
                Err(SavedBlockReadError::Busy) => {
                    self.next = Some(*pos);
                    break;
                }
                Err(_) => {}
            }
        }
    }
}

fn saved_marker(node: &Node, saved: SavedBlock) -> Option<BlockData> {
    if !accepts_carrier(node.component, &saved.block) {
        return None;
    }
    let marker = (NETWORK_STATE.codec.as_ref()?.decode)(&saved.attachment?).ok()?;
    (marker.id == node.id).then_some(marker)
}

fn witness_saved(
    host: &mut dyn ServerHost,
    name: &str,
    mut marker: BlockData,
) -> Result<u32, AttachmentError> {
    host.transaction(|host, _| {
        if let Checkpoint::WriteAccount = reconcile(host, name, &mut marker)? {
            if has_authoritative_menu(&marker.id) {
                // Old menus need their inventory and marker migrated together while loaded.
                return Err(AttachmentError::Decode);
            }
            checkpoint(host, name, &marker)?;
        }
        // When the account is newer, the live load will catch the marker up later.
        witness(host, name, marker.energy_generation)?;
        Ok(marker.charge)
    })
}

pub(super) fn witness_saved_port(
    host: &mut dyn ServerHost,
    name: &str,
    saved: &SavedBlock,
) -> Result<bool, AttachmentError> {
    let port = super::reactors::REACTOR_ACCESS_PORT;
    let Some(attachment) = &saved.attachment else {
        return Ok(false);
    };
    let codec = NETWORK_STATE
        .codec
        .as_ref()
        .ok_or(AttachmentError::Decode)?;
    let marker = (codec.decode)(attachment)?;
    if marker.id != port.id() {
        return Ok(false);
    }
    if saved.block != port.material() {
        return Err(AttachmentError::Decode);
    }
    witness_saved(host, name, marker)?;
    Ok(true)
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
    let inventory = has_authoritative_menu(&data.id).then(Compound::new);
    create_account(host, name, data, inventory)
}

pub(super) fn migrate_fuel_inventory(
    host: &mut dyn ServerHost,
    name: &str,
    data: &mut BlockData,
    inventory: Compound,
) -> Result<(), AttachmentError> {
    if pending(name) || get(host, name)?.is_some_and(|entry| !entry.retired) {
        return Err(AttachmentError::Decode);
    }
    create_account(host, name, data, Some(inventory))
}

fn create_account(
    host: &mut dyn ServerHost,
    name: &str,
    data: &mut BlockData,
    inventory: Option<Compound>,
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
    let mut entry = Account::marker(data);
    entry.inventory = inventory;
    entry.write(host, name)?;
    witness(host, name, data.energy_generation)
}

fn generator_account(
    host: &mut dyn ServerHost,
    name: &str,
    id: &str,
) -> Result<Account, AttachmentError> {
    if pending(name) {
        return Err(AttachmentError::Decode);
    }
    let entry = get(host, name)?
        .filter(|entry| !entry.retired && entry.id == id && entry.inventory.is_some())
        .ok_or(AttachmentError::Decode)?;
    if !witnessed(host, name, entry.generation)? {
        return Err(AttachmentError::Decode);
    }
    Ok(entry)
}

pub(super) fn fuel_inventory(host: &mut dyn ServerHost, name: &str, id: &str) -> Option<Compound> {
    generator_account(host, name, id).ok()?.inventory
}

pub(super) fn menu_snapshot(
    host: &mut dyn ServerHost,
    name: &str,
    id: &str,
) -> Option<MenuSnapshot> {
    let account = generator_account(host, name, id).ok()?;
    Some(MenuSnapshot {
        generation: account.generation,
        revision: account.revision,
        inventory: account.inventory?,
    })
}

pub(super) fn reactor_authority(
    host: &mut dyn ServerHost,
    name: &str,
    id: &str,
) -> Option<(i64, bool)> {
    let account = generator_account(host, name, id).ok()?;
    Some((account.generation, account.reactor_production))
}

pub(super) fn reactor_superseded(
    host: &mut dyn ServerHost,
    name: &str,
    id: &str,
    generation: i64,
) -> bool {
    get(host, name).is_ok_and(|entry| {
        entry.is_some_and(|entry| entry.retired || entry.id != id || entry.generation != generation)
    })
}

pub(super) fn inspect_fuel_inventory(
    host: &mut dyn ServerHost,
    name: &str,
    marker: &BlockData,
) -> Result<Compound, AttachmentError> {
    if pending(name) {
        return Err(AttachmentError::Decode);
    }
    get(host, name)?
        .filter(|entry| {
            entry.id == marker.id && entry.generation == marker.energy_generation && !entry.retired
        })
        .and_then(|entry| entry.inventory)
        .ok_or(AttachmentError::Decode)
}

pub(super) fn save_fuel_inventory(
    host: &mut dyn ServerHost,
    name: &str,
    id: &str,
    inventory: Compound,
) -> Result<(), AttachmentError> {
    let mut entry = generator_account(host, name, id)?;
    let port = id == super::reactors::REACTOR_ACCESS_PORT.id();
    if (port || super::reactors::cold_inventory(id)) && entry.inventory.as_ref() == Some(&inventory)
    {
        return Ok(());
    }
    if port {
        entry.revision = entry
            .revision
            .checked_add(1)
            .ok_or(AttachmentError::Decode)?;
    }
    entry.inventory = Some(inventory);
    entry.write(host, name)
}

pub(super) fn fuel_inventory_for_drops(
    level: &dyn mod_api::LevelHost,
    name: &str,
    id: &str,
    generation: i64,
) -> Option<Compound> {
    let entry = Account::decode(&level.server_saved_attachment(NAMESPACE, name)?).ok()?;
    (entry.id == id && entry.generation == generation && !entry.retired)
        .then_some(entry.inventory)
        .flatten()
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
    if has_authoritative_menu(&data.id) {
        let entry = get(host, name)?;
        if data.energy_generation == 0 {
            return match entry {
                None | Some(Account { retired: true, .. }) => Ok(Checkpoint::WriteAccount),
                Some(_) => Err(AttachmentError::Decode),
            };
        }
        let entry = entry
            .filter(|entry| {
                entry.generation == data.energy_generation
                    && entry.id == data.id
                    && !entry.retired
                    && entry.inventory.is_some()
            })
            .ok_or(AttachmentError::Decode)?;
        if data.energy_revision == entry.revision
            && data.charge == entry.charge
            && data.reactor_production == entry.reactor_production
        {
            return Ok(Checkpoint::Equal);
        }
        // The generator's charge and menu have a single save-wide authority.
        // The old chunk marker only binds the installed block to that account.
        data.energy_revision = entry.revision;
        data.charge = entry.charge;
        data.reactor_production = entry.reactor_production;
        return Ok(Checkpoint::WriteMarker);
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
    if has_authoritative_menu(&data.id) {
        let mut entry = generator_account(host, name, &data.id)?;
        if entry.generation != data.energy_generation || entry.revision != data.energy_revision {
            return Err(AttachmentError::Decode);
        }
        if entry.charge != data.charge || entry.reactor_production != data.reactor_production {
            entry.revision = entry
                .revision
                .checked_add(1)
                .ok_or(AttachmentError::Decode)?;
            entry.charge = data.charge;
            entry.reactor_production = data.reactor_production;
            entry.write(host, name)?;
            data.energy_revision = entry.revision;
        }
        return Ok(());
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
        inventory: None,
        reactor_production: false,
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
        .filter(|m| Component::for_item(&m.id).is_some_and(|component| tracked(component, &m.id)))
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
        let id = saved_id(&data)?;
        if !Component::for_item(&id).is_some_and(|component| tracked(component, &id)) {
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

pub(crate) fn flush_retired_before_drops(host: &mut dyn ServerHost) {
    RETIRED.lock().unwrap().retain(|name, generation| {
        // The destruction callback runs before the read-only loot callback.
        // That callback must still see the removed generator's own menu.
        get(host, name).is_ok_and(|entry| entry.is_some_and(|entry| entry.inventory.is_some()))
            || discard(host, name, *generation).is_err()
    });
}

pub(crate) fn clear_removals() {
    RETIRED.lock().unwrap().clear();
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::network_runtime::{
        Discovery, Nodes, Order, capacity_updates, connected_nodes, distribute_charge, imported,
        read_data, write_marker,
    };
    use mod_api::{
        Attachments, HostTransaction, Identifier, prelude::ModStateHost, testing::FakeHost,
    };

    const OVERWORLD: &str = "minecraft:overworld";

    fn saved_block(block: &str, marker: &BlockData) -> SavedBlock {
        SavedBlock {
            block: block.to_owned(),
            attachment: Some((NETWORK_STATE.codec.as_ref().unwrap().encode)(marker).unwrap()),
        }
    }

    #[test]
    fn a_saved_nuclear_reactor_owns_a_verified_cold_menu() {
        let mut warm = FakeHost::new();
        let root = [0, 70, 0];
        let remote = [6, 70, 0];
        let name = key(OVERWORLD, remote);
        let id = "NUCLEAR_REACTOR";
        let (reactor, mut marker) = imported(id, &toml::Table::new()).unwrap();
        let regulator = imported("ENERGY_REGULATOR", &toml::Table::new()).unwrap().0;
        create(&mut warm, &name, &mut marker).unwrap();

        let mut cold = FakeHost::new();
        cold.attachments = Attachments::from_nbt(warm.attachments.to_nbt());
        assert!(fuel_inventory(&mut cold, &name, id).is_none());
        let level = cold.level.level();
        let nodes = Nodes::from([(root, regulator), (remote, reactor)]);
        let loaded = BTreeMap::from([(root, (&nodes[&root], 0))]);
        let mut candidates = Vec::new();
        let mut connected = connected_nodes(
            &mut cold,
            level,
            &nodes,
            &loaded,
            |_, _| false,
            Some(&mut candidates),
        );
        assert!(!connected.contains_key(&remote));
        ColdScan::default().connect(&mut cold, candidates, 1, &mut connected, |_, _, _, _, _| {
            Ok(Some(saved_block("minecraft:player_head", &marker)))
        });
        assert!(connected.contains_key(&remote));
        assert_eq!(fuel_inventory(&mut cold, &name, id), Some(Compound::new()));
        assert!(level.block_state(&cold, remote).is_none());

        let replaced = marker.clone();
        create(&mut cold, &name, &mut marker).unwrap();
        let mut reopened = FakeHost::new();
        reopened.attachments = Attachments::from_nbt(cold.attachments.to_nbt());
        assert!(witness_saved(&mut reopened, &name, replaced).is_err());
        assert!(fuel_inventory(&mut reopened, &name, id).is_none());
        assert_eq!(witness_saved(&mut reopened, &name, marker), Ok(0));
        assert_eq!(
            fuel_inventory(&mut reopened, &name, id),
            Some(Compound::new())
        );
    }

    #[test]
    fn a_saved_nether_star_reactor_owns_a_verified_cold_menu() {
        let mut warm = FakeHost::new();
        let id = "NETHERSTAR_REACTOR";
        let name = key(OVERWORLD, [6, 70, 0]);
        let (_, mut marker) = imported(id, &toml::Table::new()).unwrap();
        create(&mut warm, &name, &mut marker).unwrap();

        let mut cold = FakeHost::new();
        cold.attachments = Attachments::from_nbt(warm.attachments.to_nbt());
        assert!(fuel_inventory(&mut cold, &name, id).is_none());
        assert_eq!(witness_saved(&mut cold, &name, marker), Ok(0));
        assert_eq!(fuel_inventory(&mut cold, &name, id), Some(Compound::new()));
    }

    #[test]
    fn a_saved_reactor_access_port_owns_a_generation_bound_menu() {
        let pos = [58, 74, 58];
        let id = "REACTOR_ACCESS_PORT";
        let name = key(OVERWORLD, pos);
        let (_, mut marker) = imported(id, &toml::Table::new()).unwrap();
        let mut warm = FakeHost::new();
        let legacy = saved_block("minecraft:cyan_terracotta", &marker);
        create(&mut warm, &name, &mut marker).unwrap();
        assert_eq!(fuel_inventory(&mut warm, &name, id), Some(Compound::new()));

        let menu = Compound::from([("19".into(), Tag::Compound(Compound::new()))]);
        save_fuel_inventory(&mut warm, &name, id, menu.clone()).unwrap();
        save_fuel_inventory(&mut warm, &name, id, menu.clone()).unwrap();
        assert_eq!(get(&mut warm, &name).unwrap().unwrap().revision, 1);

        let mut cold = FakeHost::new();
        cold.attachments = Attachments::from_nbt(warm.attachments.to_nbt());
        assert!(fuel_inventory(&mut cold, &name, id).is_none());
        assert!(
            witness_saved_port(&mut cold, &name, &saved_block("minecraft:stone", &marker)).is_err()
        );
        assert_eq!(
            witness_saved_port(
                &mut cold,
                &name,
                &SavedBlock {
                    block: "minecraft:cyan_terracotta".into(),
                    attachment: None
                },
            ),
            Ok(false),
        );
        assert!(witness_saved_port(&mut cold, &name, &legacy).is_err());
        assert!(fuel_inventory(&mut cold, &name, id).is_none());
        let saved = saved_block("minecraft:cyan_terracotta", &marker);
        assert_eq!(witness_saved_port(&mut cold, &name, &saved), Ok(true));
        assert_eq!(fuel_inventory(&mut cold, &name, id), Some(menu));

        let (_, mut replacement) = imported(id, &toml::Table::new()).unwrap();
        discard(&mut cold, &name, Some(marker.energy_generation)).unwrap();
        assert!(witness_saved_port(&mut cold, &name, &saved).is_err());
        create(&mut cold, &name, &mut replacement).unwrap();
        assert!(replacement.energy_generation > marker.energy_generation);
        assert!(witness_saved_port(&mut cold, &name, &saved).is_err());
        assert_eq!(fuel_inventory(&mut cold, &name, id), Some(Compound::new()));
    }

    #[test]
    fn an_access_port_menu_write_rolls_back_with_its_reactor_menu() {
        let port = key(OVERWORLD, [59, 74, 58]);
        let reactor = key(OVERWORLD, [59, 71, 58]);
        let port_id = "REACTOR_ACCESS_PORT";
        let reactor_id = "NUCLEAR_REACTOR";
        let mut host = FakeHost::new();
        for (name, id) in [(&port, port_id), (&reactor, reactor_id)] {
            let (_, mut marker) = imported(id, &toml::Table::new()).unwrap();
            create(&mut host, name, &mut marker).unwrap();
        }
        let menu = Compound::from([("25".into(), Tag::Compound(Compound::new()))]);
        save_fuel_inventory(&mut host, &port, port_id, menu.clone()).unwrap();
        let before = host.attachments.to_nbt();
        let move_menu = |host: &mut dyn ServerHost| {
            save_fuel_inventory(host, &reactor, reactor_id, menu.clone())?;
            save_fuel_inventory(host, &port, port_id, Compound::new())
        };
        assert!(
            host.transaction(|host, _| {
                move_menu(host)?;
                Err::<(), _>(AttachmentError::Decode)
            })
            .is_err()
        );
        assert_eq!(host.attachments.to_nbt(), before);
        host.transaction(|host, _| move_menu(host)).unwrap();
        assert_eq!(fuel_inventory(&mut host, &reactor, reactor_id), Some(menu));
        assert_eq!(
            fuel_inventory(&mut host, &port, port_id),
            Some(Compound::new())
        );
        assert_eq!(get(&mut host, &port).unwrap().unwrap().revision, 2);
    }

    #[test]
    fn a_legacy_nuclear_menu_migrates_once_while_resident() {
        legacy_reactor_menu_migrates(
            "NUCLEAR_REACTOR",
            [20, 70, 20],
            crate::heated_pressure::URANIUM,
        );
    }

    #[test]
    fn a_legacy_nether_star_reactor_menu_migrates_once_while_resident() {
        legacy_reactor_menu_migrates(
            "NETHERSTAR_REACTOR",
            [22, 70, 20],
            crate::items::Kind::Vanilla("minecraft:nether_star"),
        );
    }

    fn legacy_reactor_menu_migrates(id: &str, pos: [i32; 3], fuel: crate::items::Kind) {
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([
                Identifier::parse("minecraft:player_head").unwrap(),
                Identifier::parse("minecraft:nether_star").unwrap(),
            ])
            .unwrap();
        let level = host.level.level();
        let name = key(OVERWORLD, pos);
        let (_, mut marker) = imported(id, &toml::Table::new()).unwrap();
        marker.reactor_production = true;
        host.level.block_entity(pos);
        write_marker(&mut host, pos, marker.clone()).unwrap();
        let fuel = fuel.stack(&host, 2).unwrap();
        let inventory = Compound::from([("19".into(), Tag::Compound(fuel.to_nbt(&host).unwrap()))]);
        let holder = Holder::BlockEntity(pos);
        host.attachments()
            .store(
                holder,
                NAMESPACE,
                "electric_furnace",
                Arc::new(inventory.clone()),
                AttachmentForm {
                    encoded: Some(inventory.clone()),
                    write: AttachmentWrite::Set,
                    policy: AttachmentPolicy {
                        copy_on_death: false,
                        sync: false,
                    },
                },
            )
            .unwrap();
        assert!(witness_saved(&mut host, &name, marker).is_err());
        let migrated = read_data(&mut host, level, pos, true).unwrap();
        assert!(migrated.energy_generation > 0 && migrated.reactor_production);
        assert_eq!(fuel_inventory(&mut host, &name, id), Some(inventory));
        assert!(
            host.attachments()
                .saved(holder, NAMESPACE, "electric_furnace")
                .unwrap()
                .is_none()
        );

        save_fuel_inventory(&mut host, &name, id, Compound::new()).unwrap();
        let again = read_data(&mut host, level, pos, true).unwrap();
        assert_eq!(again.energy_generation, migrated.energy_generation);
        assert_eq!(again.energy_revision, migrated.energy_revision);
        assert!(again.reactor_production);
        assert_eq!(fuel_inventory(&mut host, &name, id), Some(Compound::new()));
    }

    #[test]
    fn an_unloaded_fuel_generator_still_belongs_to_its_loaded_regulator() {
        let mut host = FakeHost::new();
        let level = host.level.level();
        let root = [0, 70, 0];
        let remote = [6, 70, 0];
        let mut registration = toml::Table::new();
        registration.insert("energy-charge".into(), toml::Value::String("512".into()));
        let (generator, mut marker) = imported("LAVA_GENERATOR", &registration).unwrap();
        create(&mut host, &key(OVERWORLD, remote), &mut marker).unwrap();
        let regulator = imported("ENERGY_REGULATOR", &toml::Table::new()).unwrap().0;
        let nodes = Nodes::from([(root, regulator), (remote, generator)]);
        let loaded = BTreeMap::from([(root, (&nodes[&root], 0))]);

        let connected = connected_nodes(&mut host, level, &nodes, &loaded, |_, _| false, None);
        let mut graph = Discovery::default();
        let groups = graph.discover(&connected, 200, |_| false);
        assert_eq!(
            graph.ordered_members(root, Order::Generator, &groups[0].2),
            [remote]
        );
        assert_eq!(connected[&remote].1, 512);
    }

    #[test]
    fn a_cold_relay_connects_a_saved_capacitor_and_consumer_without_loading_them() {
        let mut initial = FakeHost::new();
        let root = [15, 70, -1];
        let relay = [21, 70, -1];
        let consumer = [22, 70, -1];
        let supply = [27, 70, -1];
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let mut nodes = Nodes::from([(root, device("ENERGY_REGULATOR").0)]);
        let mut markers = BTreeMap::new();
        for (pos, id, charge) in [
            (relay, "ENERGY_CONNECTOR", 0),
            (consumer, "HEATED_PRESSURE_CHAMBER", 0),
            (supply, "SMALL_CAPACITOR", 37),
        ] {
            let (node, mut marker) = device(id);
            marker.charge = charge;
            if pos != consumer {
                create(&mut initial, &key(OVERWORLD, pos), &mut marker).unwrap();
            }
            nodes.insert(pos, node);
            markers.insert(pos, marker);
        }
        let mut restarted = FakeHost::new();
        restarted.attachments = Attachments::from_nbt(initial.attachments.to_nbt());
        let level = restarted.level.level();
        let active = BTreeMap::from([(root, (&nodes[&root], 0))]);
        let mut scan = ColdScan::default();
        let mut scan_round = |host: &mut FakeHost, round| {
            let mut cold = Vec::new();
            let mut connected =
                connected_nodes(host, level, &nodes, &active, |_, _| false, Some(&mut cold));
            let mut requested = Vec::new();
            scan.connect(host, cold, 10, &mut connected, |_, pos, target, namespace, name| {
                assert_eq!(namespace, "slimefun");
                requested.push(pos);
                if pos == consumer {
                    assert!(matches!(target, SavedBlockAttachment::ChunkEntry(key) if key == "22,70,-1"));
                    assert_eq!(name, "plain_energy_nodes");
                    return match round {
                        0 => Err(SavedBlockReadError::Busy),
                        1 => Err(SavedBlockReadError::ReadFailed),
                        _ => Ok(Some(saved_block("minecraft:light_gray_stained_glass", &markers[&pos]))),
                    };
                }
                assert!(matches!(target, SavedBlockAttachment::BlockEntity));
                assert_eq!(name, "network_state");
                Ok(Some(saved_block("minecraft:player_head", &markers[&pos])))
            });
            (connected, requested)
        };
        let (connected, requested) = scan_round(&mut restarted, 0);
        assert_eq!(requested, [relay, consumer]);
        assert_eq!(connected.len(), 2);
        let (connected, requested) = scan_round(&mut restarted, 1);
        assert_eq!(requested, [consumer, supply]);
        assert_eq!(connected[&supply].1, 37);
        assert!(!connected.contains_key(&consumer));
        let (connected, requested) = scan_round(&mut restarted, 2);
        assert_eq!(requested, [consumer]);
        assert_eq!(connected.len(), 4);
        let mut graph = Discovery::default();
        let groups = graph.discover(&connected, 4000, |_| false);
        assert_eq!(
            graph.ordered_members(root, Order::Capacitor, &groups[0].2),
            [supply]
        );
        assert_eq!(
            graph.ordered_members(root, Order::Consumer, &groups[0].2),
            [consumer]
        );

        (&mut restarted as &mut dyn ServerHost)
            .transaction(|host, _| {
                distribute_charge(
                    host,
                    level,
                    OVERWORLD,
                    &connected,
                    &active,
                    37,
                    &[consumer, supply],
                )
            })
            .unwrap();
        let mut old_marker = markers[&consumer].clone();
        assert!(matches!(
            reconcile(&mut restarted, &key(OVERWORLD, consumer), &mut old_marker),
            Ok(Checkpoint::WriteMarker)
        ));
        assert_eq!(old_marker.charge, 37);
        assert_eq!(
            offline_charge(&mut restarted, &key(OVERWORLD, supply), "SMALL_CAPACITOR"),
            Some(0)
        );
    }

    #[test]
    fn a_legacy_lava_generator_pays_for_one_bucket_and_returns_it_while_unloaded() {
        let mut host = FakeHost::new();
        let items = [
            Identifier::parse("minecraft:lava_bucket").unwrap(),
            Identifier::parse("minecraft:bucket").unwrap(),
        ];
        host.registries.resolve_items(items.clone()).unwrap();
        let level = host.level.level();
        let root = [15, 70, 0];
        let remote = [21, 70, 0];
        let sink = [15, 71, 0];
        let name = key(OVERWORLD, remote);
        let sink_name = key(OVERWORLD, sink);
        let ordinary = "LAVA_GENERATOR";
        let capacitor = "LARGE_CAPACITOR";
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let (generator, mut legacy) = device(ordinary);
        legacy.charge = 512;
        host.level.block_entity(remote);
        write_marker(&mut host, remote, legacy.clone()).unwrap();
        let fuel = crate::items::Kind::Vanilla("minecraft:lava_bucket")
            .stack(&host, 1)
            .unwrap();
        let legacy_menu =
            Compound::from([("19".into(), Tag::Compound(fuel.to_nbt(&host).unwrap()))]);
        let holder = Holder::BlockEntity(remote);
        host.attachments()
            .store(
                holder,
                NAMESPACE,
                "electric_furnace",
                Arc::new(legacy_menu.clone()),
                AttachmentForm {
                    encoded: Some(legacy_menu.clone()),
                    write: AttachmentWrite::Set,
                    policy: AttachmentPolicy {
                        copy_on_death: false,
                        sync: false,
                    },
                },
            )
            .unwrap();
        assert!(get(&mut host, &name).unwrap().is_none());
        let marker = read_data(&mut host, level, remote, true).unwrap();
        assert!(marker.energy_generation > 0);
        assert_eq!(
            fuel_inventory(&mut host, &name, ordinary),
            Some(legacy_menu.clone())
        );
        assert!(
            host.attachments()
                .saved(holder, NAMESPACE, "electric_furnace")
                .unwrap()
                .is_none()
        );

        let tagged = crate::fuel_generators::TagFuels::default();
        let mut cold_fresh = FakeHost::new();
        cold_fresh.registries.resolve_items(items.clone()).unwrap();
        cold_fresh.attachments = Attachments::from_nbt(host.attachments.to_nbt());
        assert!(fuel_inventory(&mut cold_fresh, &name, ordinary).is_none());
        let mut saved_generator = marker.clone();
        saved_generator.charge = 0;
        assert_eq!(
            witness_saved(&mut cold_fresh, &name, saved_generator),
            Ok(512)
        );
        let cold_level = cold_fresh.level.level();
        let poll = |host: &mut FakeHost| {
            (host as &mut dyn ServerHost).transaction(|host, _| {
                crate::factory::generate(host, cold_level, remote, ordinary, 0, &tagged)
                    .map(|(energy, _)| energy)
            })
        };
        assert_eq!(poll(&mut cold_fresh), Ok(0));
        for _ in 0..80 {
            assert_eq!(poll(&mut cold_fresh), Ok(10));
        }
        assert_eq!(poll(&mut cold_fresh), Ok(0));
        assert_eq!(poll(&mut cold_fresh), Ok(0));
        let cold_menu = fuel_inventory(&mut cold_fresh, &name, ordinary).unwrap();
        assert!(!cold_menu.contains_key(&"19".into()));
        assert!(!cold_menu.contains_key(&"25".into()));
        assert!(!cold_menu.contains_key(&"has_machine_operation".into()));
        let bucket = crate::items::Kind::Vanilla("minecraft:bucket")
            .stack(&cold_fresh, 1)
            .unwrap();
        assert_eq!(
            cold_menu.get(&"24".into()),
            Some(&Tag::Compound(bucket.to_nbt(&cold_fresh).unwrap()))
        );
        assert!(cold_level.block_state(&cold_fresh, remote).is_none());

        let abort = (&mut host as &mut dyn ServerHost).transaction(|host, _| {
            assert_eq!(
                crate::factory::generate(host, level, remote, ordinary, 512, &tagged)
                    .map(|(energy, _)| energy),
                Ok(0)
            );
            Err::<(), _>(())
        });
        assert!(abort.is_err());
        assert_eq!(
            fuel_inventory(&mut host, &name, ordinary),
            Some(legacy_menu)
        );

        let (capacitor_node, mut balance) = device(capacitor);
        let nodes = Nodes::from([
            (root, device("ENERGY_REGULATOR").0),
            (remote, generator),
            (sink, capacitor_node),
        ]);
        let mut graph = Discovery::default();
        let mut run = |host: &mut FakeHost, sink_charge: Option<u32>, pretend_generator_charge| {
            let mut loaded = BTreeMap::from([(root, (&nodes[&root], 0))]);
            if let Some(sink_charge) = sink_charge {
                loaded.insert(sink, (&nodes[&sink], sink_charge));
            }
            let mut connected = connected_nodes(host, level, &nodes, &loaded, |_, _| false, None);
            if let Some(charge) = pretend_generator_charge {
                connected.get_mut(&remote).unwrap().1 = charge;
            }
            let groups = graph.discover(&connected, 200, |_| false);
            let members = &groups[0].2;
            assert_eq!(
                graph.ordered_members(root, Order::Generator, members),
                [remote]
            );
            let previous = connected[&remote].1;
            (host as &mut dyn ServerHost)
                .transaction(|host, _| {
                    let production =
                        crate::factory::generate(host, level, remote, ordinary, previous, &tagged)
                            .map(|(energy, _)| energy)?;
                    let supply = previous + production + sink_charge.unwrap_or(0);
                    distribute_charge(host, level, OVERWORLD, &connected, &loaded, supply, members)
                })
                .ok()
        };
        assert!(run(&mut host, None, None).is_some());
        let burning = fuel_inventory(&mut host, &name, ordinary).unwrap();
        assert!(!burning.contains_key(&"19".into()));
        assert_eq!(
            burning.get(&"has_machine_operation".into()),
            Some(&Tag::Byte(1))
        );
        assert_eq!(offline_charge(&mut host, &name, ordinary), Some(512));

        host.level.remove_block_entity(remote).unwrap();
        host.level.block_entity(sink);
        create(&mut host, &sink_name, &mut balance).unwrap();
        write_marker(&mut host, sink, balance).unwrap();
        assert!(run(&mut host, Some(0), None).is_some());
        let charge = |host: &mut FakeHost| offline_charge(host, &sink_name, capacitor).unwrap();
        assert_eq!(charge(&mut host), 512);
        assert!(run(&mut host, Some(511), None).is_none());
        assert_eq!(charge(&mut host), 512);
        for _ in 0..40 {
            let current = charge(&mut host);
            assert!(run(&mut host, Some(current), None).is_some());
        }
        assert_eq!(charge(&mut host), 912);

        let mut cold_running = FakeHost::new();
        cold_running
            .registries
            .resolve_items(items.clone())
            .unwrap();
        cold_running.attachments = Attachments::from_nbt(host.attachments.to_nbt());
        assert!(fuel_inventory(&mut cold_running, &name, ordinary).is_none());
        assert_eq!(
            get(&mut cold_running, &sink_name).unwrap().unwrap().charge,
            912
        );
        assert_eq!(
            witness_saved(&mut cold_running, &name, marker.clone()),
            Ok(0)
        );
        let cold_level = cold_running.level.level();
        assert!(cold_level.block_state(&cold_running, remote).is_none());
        assert_eq!(
            (&mut cold_running as &mut dyn ServerHost).transaction(|host, _| {
                crate::factory::generate(host, cold_level, remote, ordinary, 0, &tagged)
                    .map(|(energy, _)| energy)
            }),
            Ok(0),
        );
        let after_cold_start = fuel_inventory(&mut cold_running, &name, ordinary).unwrap();
        assert!(!after_cold_start.contains_key(&"19".into()));
        assert!(!after_cold_start.contains_key(&"24".into()));

        for _ in 0..40 {
            let current = charge(&mut host);
            assert!(run(&mut host, Some(current), None).is_some());
        }
        assert_eq!(charge(&mut host), 1312);
        assert_eq!(
            fuel_inventory(&mut host, &name, ordinary),
            Some(burning.clone())
        );
        assert!(run(&mut host, Some(1312), Some(10)).is_none());
        assert_eq!(charge(&mut host), 1312);
        assert_eq!(fuel_inventory(&mut host, &name, ordinary), Some(burning));

        assert!(run(&mut host, Some(1312), None).is_some());
        let done = fuel_inventory(&mut host, &name, ordinary).unwrap();
        let bucket = crate::items::Kind::Vanilla("minecraft:bucket")
            .stack(&host, 1)
            .unwrap();
        assert_eq!(
            done,
            Compound::from([("24".into(), Tag::Compound(bucket.to_nbt(&host).unwrap()))])
        );
        assert!(run(&mut host, Some(1312), None).is_some());
        assert_eq!(
            fuel_inventory(&mut host, &name, ordinary),
            Some(done.clone())
        );

        let mut restarted = FakeHost::new();
        restarted.registries.resolve_items(items).unwrap();
        restarted.attachments = Attachments::from_nbt(host.attachments.to_nbt());
        assert!(fuel_inventory(&mut restarted, &name, ordinary).is_none());
        restarted.level.block_entity(remote);
        write_marker(&mut restarted, remote, marker.clone()).unwrap();
        assert_eq!(
            read_data(&mut restarted, level, remote, true)
                .unwrap()
                .charge,
            0
        );
        assert_eq!(fuel_inventory(&mut restarted, &name, ordinary), Some(done));

        RETIRED
            .lock()
            .unwrap()
            .insert(name.clone(), Some(marker.energy_generation));
        flush_retired_before_drops(&mut restarted);
        assert!(
            get(&mut restarted, &name)
                .unwrap()
                .unwrap()
                .inventory
                .is_some()
        );
        assert!(fuel_inventory(&mut restarted, &name, ordinary).is_none());
        flush_retired(&mut restarted);
        let (_, mut replacement) = device(ordinary);
        create(&mut restarted, &name, &mut replacement).unwrap();
        assert!(replacement.energy_generation > marker.energy_generation);
        assert_eq!(
            fuel_inventory(&mut restarted, &name, ordinary),
            Some(Compound::new())
        );
        write_marker(&mut restarted, remote, marker).unwrap();
        assert!(read_data(&mut restarted, level, remote, true).is_none());
    }

    // Keep FakeHost's real transaction journal and inventories. A regulator
    // also reads weather for solar panels and a clock for the profiler.
    pub(crate) struct EnergyHost<'a>(pub(crate) &'a mut FakeHost);

    std::thread_local! {
        static FOREIGN_COLUMN: std::cell::Cell<Option<[i32; 2]>> = const { std::cell::Cell::new(None) };
        static SAVED_COLUMNS: std::cell::RefCell<Option<(i64, Vec<[i32; 2]>)>> = const { std::cell::RefCell::new(None) };
    }

    impl EnergyHost<'_> {
        pub(crate) fn set_foreign_column(pos: Option<Position>) {
            FOREIGN_COLUMN.set(pos.map(|[x, _, z]| [x >> 4, z >> 4]));
        }

        pub(crate) fn set_saved_column_tick(tick: Option<i64>) {
            SAVED_COLUMNS.replace(tick.map(|now| (now, Vec::new())));
        }
    }

    use mod_api::{
        __private::game::{BackendMutRefOf, BackendRefOf},
        Backend, BackendRef, BlockEntityRef, ItemKey, Transaction, TransactionSeal,
        prelude::{
            BlockEntitiesHost, ConfigServerHost, ItemsHost, KeysBackend, LevelsBackend,
            LevelsClientBackend, ModStateServerHost,
        },
    };
    impl Host for EnergyHost<'_> {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    impl ServerHost for EnergyHost<'_> {
        fn backend_mut(&mut self) -> Option<mod_api::BackendMutRef<'_>> {
            Some(mod_api::BackendMutRef::of(self))
        }
    }
    impl Backend for EnergyHost<'_> {}
    mod_api::impl_host_areas!(
        EnergyHost<'_>,
        except(block_entities, block_states, items, mod_state)
    );
    mod_api::impl_server_host_areas!(EnergyHost<'_>, except(config, mod_state));
    mod_api::impl_backend_areas!(EnergyHost<'_>, except(levels, keys));

    impl mod_api::BackendMut for EnergyHost<'_> {}
    mod_api::impl_backend_mut_areas!(EnergyHost<'_>, except(levels));
    impl mod_api::prelude::LevelsBackendMut for EnergyHost<'_> {
        fn level_set_block(
            &mut self,
            _: LevelRef,
            pos: Position,
            _: mod_api::BlockState,
            _: mod_api::BlockUpdateFlags,
        ) -> Result<bool, mod_api::LevelWriteError> {
            assert_eq!(pos, [40, 317, 40]);
            // A busy replacement must retry the block write only.
            Ok(false)
        }
        fn level_replace_owned_saved_full_block_with_effect(
            &mut self,
            _: LevelRef,
            [x, _, z]: Position,
            _: &mod_api::SavedBlockEntityMarker,
            _: mod_api::BlockState,
            _: mod_api::SavedBlockReplacementEffect,
        ) -> Result<mod_api::SavedBlockReplacement, mod_api::SavedBlockReadError> {
            // The real saved_full_caller checks region ownership even
            // before checking for a completed replacement receipt.
            if FOREIGN_COLUMN.get() == Some([x >> 4, z >> 4]) {
                return Err(mod_api::SavedBlockReadError::Unavailable);
            }
            Ok(mod_api::SavedBlockReplacement::Waiting)
        }
        fn level_materialize_saved_full_block(
            &mut self,
            _: LevelRef,
            _: Position,
        ) -> Result<mod_api::ExistingFullBlock, mod_api::SavedBlockReadError> {
            Err(mod_api::SavedBlockReadError::Busy)
        }
    }

    impl ConfigServerHost for EnergyHost<'_> {
        fn server_monotonic_nanos(&self) -> u64 {
            0
        }
    }
    impl LevelsClientBackend for EnergyHost<'_> {}
    impl LevelsBackend for EnergyHost<'_> {
        fn level_in_place(&self, level: LevelRef) -> bool {
            self.0.level_in_place(level)
        }
        fn level_block(&self, level: LevelRef, pos: Position) -> Option<mod_api::BlockKey> {
            self.0.level_block(level, pos)
        }
        fn level_block_state(&self, level: LevelRef, pos: Position) -> Option<mod_api::BlockState> {
            if pos[1] == 317
                && (pos[0] - 40).abs().max((pos[2] - 40).abs()) == 1
                && self.0.block_entity(level, [40, 317, 40]).is_some()
            {
                let water = mod_api::__private::parts_installation::block_key(23);
                return Some(mod_api::BlockStateRecord::new(water, 0).into());
            }
            self.0.level_block_state(level, pos)
        }
        fn level_world_uid(&self, _: LevelRef) -> Option<u128> {
            Some(1)
        }
        fn dimension_key_id(&self, _: mod_api::DimensionKey) -> Option<String> {
            Some(OVERWORLD.into())
        }
        fn level_game_time(&self, _: LevelRef) -> Option<i64> {
            Some(SAVED_COLUMNS.with_borrow(|state| state.as_ref().map_or(150, |(now, _)| *now)))
        }
        fn level_is_loaded(&self, level: LevelRef, pos: Position) -> bool {
            self.level_block_state(level, pos).is_some()
                || self.0.block_entity(level, pos).is_some()
        }
        fn level_in_world_bounds(&self, _: LevelRef, pos: Position) -> Option<bool> {
            Some((-64..320).contains(&pos[1]))
        }
        fn level_saved_block_at(
            &self,
            _: LevelRef,
            [x, _, z]: Position,
            _: mod_api::SavedBlockAttachment,
            _: &str,
            _: &str,
        ) -> Result<Option<SavedBlock>, mod_api::SavedBlockReadError> {
            let column = [x >> 4, z >> 4];
            if FOREIGN_COLUMN.get() == Some(column) {
                return Err(mod_api::SavedBlockReadError::Busy);
            }
            // Horizon admits four distinct saved columns per tick. Foreign
            // columns fail before that budget is touched.
            SAVED_COLUMNS.with_borrow_mut(|state| {
                let Some((_, columns)) = state else {
                    return Ok(None);
                };
                if !columns.contains(&column) {
                    if columns.len() == 4 {
                        return Err(mod_api::SavedBlockReadError::Busy);
                    }
                    columns.push(column);
                }
                Ok(Some(SavedBlock {
                    block: "minecraft:air".into(),
                    attachment: None,
                }))
            })
        }
        fn level_random(&self, _: LevelRef) -> Option<mod_api::LegacyRandom> {
            Some(mod_api::LegacyRandom::new(17))
        }
        fn level_day_time(&self, _: LevelRef) -> Option<i64> {
            Some(6000)
        }
        fn level_is_raining(&self, _: LevelRef) -> Option<bool> {
            Some(false)
        }
        fn level_is_thundering(&self, _: LevelRef) -> Option<bool> {
            Some(false)
        }
        fn level_brightness(
            &self,
            _: LevelRef,
            _: mod_api::LightLayer,
            _: Position,
        ) -> Option<i32> {
            Some(15)
        }
    }
    impl mod_api::prelude::BlockStatesHost for EnergyHost<'_> {
        fn block_state_id(&self, id: &str) -> Option<mod_api::BlockState> {
            assert_eq!(id, "minecraft:lava");
            Some(
                mod_api::BlockStateRecord::new(
                    mod_api::__private::parts_installation::block_key(24),
                    0,
                )
                .into(),
            )
        }
    }
    impl BlockEntitiesHost for EnergyHost<'_> {
        fn block_entity(&self, level: LevelRef, pos: Position) -> Option<BlockEntityRef> {
            self.0.block_entity(level, pos)
        }
    }
    impl KeysBackend for EnergyHost<'_> {
        fn item_key_id(&self, item: ItemKey) -> String {
            self.0.item_key_id(item)
        }
        fn block_key_id(&self, block: mod_api::BlockKey) -> String {
            if block == mod_api::__private::parts_installation::block_key(23) {
                return "minecraft:water".into();
            }
            self.0.block_key_id(block)
        }
    }
    impl ItemsHost for EnergyHost<'_> {
        fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
            self.0.item_key(id)
        }
        fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
            self.0.max_stack_size(item)
        }
        fn item_default_component(&self, item: ItemKey, name: &str) -> Option<Tag> {
            self.0.item_default_component(item, name)
        }
    }
    impl ModStateHost for EnergyHost<'_> {
        fn attachments(&mut self) -> &mut dyn mod_api::AttachmentStore {
            &mut self.0.attachments
        }
    }
    impl ModStateServerHost for EnergyHost<'_> {
        fn transaction_open(&mut self) -> TransactionSeal {
            self.0.transaction_open()
        }
        fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
            self.0.transaction_close(seal, commit);
        }
        fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
            self.0.transaction_depth(tx)
        }
    }

    fn supply(
        host: &mut FakeHost,
        connected: &mut BTreeMap<Position, (&Node, u32)>,
        loaded: &BTreeMap<Position, (&Node, u32)>,
        group: &[Position],
        round: i64,
    ) -> Option<(u64, u64)> {
        supply_in_round(
            host,
            connected,
            loaded,
            group,
            round,
            &mut Default::default(),
        )
    }

    fn supply_in_round(
        host: &mut FakeHost,
        connected: &mut BTreeMap<Position, (&Node, u32)>,
        loaded: &BTreeMap<Position, (&Node, u32)>,
        group: &[Position],
        round: i64,
        reactors: &mut crate::factory::reactors::ReactorRound,
    ) -> Option<(u64, u64)> {
        use crate::network_runtime::{Status, tick_energy};

        let level = host.level.level();
        match tick_energy(
            &mut EnergyHost(host),
            level,
            OVERWORLD,
            connected,
            loaded,
            group,
            false,
            &crate::fuel_generators::TagFuels::default(),
            &mut crate::timings::Cycle::new(OVERWORLD.into(), round),
            &mut 0,
            reactors,
        ) {
            Some(Status::Energy { supply, demand }) => Some((supply, demand)),
            None => None,
            _ => panic!("unexpected regulator status"),
        }
    }

    #[test]
    fn a_shared_reactor_excludes_only_the_network_that_detected_the_melt() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        for spare in [false, true] {
            shared_reactor_round(Some(49), spare, Site::Saved);
        }
    }

    #[test]
    fn a_second_regulator_can_advance_a_cold_reactor_ignited_this_round() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        shared_reactor_round(None, true, Site::Saved);
    }

    #[test]
    fn shared_live_melt_never_replaces_a_new_core_at_the_same_position() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        shared_reactor_round(Some(49), false, Site::Replaced);
    }

    #[test]
    fn a_failed_live_melt_cannot_repeat_the_shared_round_on_retry() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        shared_reactor_round(Some(49), false, Site::Live);
    }

    enum Site {
        Saved,
        Live,
        Replaced,
    }

    fn shared_reactor_round(progress: Option<u32>, spare: bool, site: Site) {
        use crate::factory::reactors;

        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:player_head").unwrap()])
            .unwrap();
        let level = host.level.level();
        // The core is above the last height where a port can exist. Only
        // the first polling network sees the failure at the 50th fuel step.
        let live = !matches!(site, Site::Saved);
        let core = [40, 317, 40];
        let a = [33, 317, 40];
        let b = [47, 317, 40];
        let c = [40, 317, 47];
        let mut nodes = Nodes::new();
        let mut balances = BTreeMap::new();
        let id = "NUCLEAR_REACTOR";
        for (pos, kind, charge) in [
            (core, id, 37),
            (a, "ELECTRIC_FURNACE", 0),
            (b, "ELECTRIC_FURNACE", 53),
            (c, "ELECTRIC_FURNACE", 0),
        ] {
            let (node, mut marker) = imported(kind, &toml::Table::new()).unwrap();
            marker.charge = charge;
            create(&mut host, &key(OVERWORLD, pos), &mut marker).unwrap();
            if live && pos == core {
                host.level.set_block(core, "minecraft:player_head");
                host.level.block_entity(core);
                write_marker(&mut host, core, marker).unwrap();
            }
            nodes.insert(pos, node);
            balances.insert(pos, charge);
        }
        reactors::seed_nuclear_reactor(&mut host, level, core, progress, spare);
        let mut connected = balances
            .into_iter()
            .map(|(p, charge)| (p, (&nodes[&p], charge)))
            .collect::<BTreeMap<_, _>>();
        let loaded = if live {
            BTreeMap::from([(core, connected[&core])])
        } else {
            BTreeMap::new()
        };
        let mut round = reactors::ReactorRound::default();
        let melted = progress.is_some();
        let first = supply_in_round(
            &mut host,
            &mut connected,
            &loaded,
            &[core, a],
            150,
            &mut round,
        );
        assert_eq!(first, Some((if melted { 0 } else { 37 }, 64)));
        if melted && spare {
            // A stale consumer balance makes the outer transaction roll
            // back after ignition. Retrying must still see the spare fuel.
            connected.get_mut(&b).unwrap().1 = 51;
            assert!(
                supply_in_round(
                    &mut host,
                    &mut connected,
                    &loaded,
                    &[core, b],
                    150,
                    &mut round
                )
                .is_none()
            );
            let inventory = fuel_inventory(&mut host, &key(OVERWORLD, core), id).unwrap();
            assert!(inventory.contains_key(&"19".into()));
            assert_eq!(connected[&core].1, 37);
            connected.get_mut(&b).unwrap().1 = 53;
        }
        let second = supply_in_round(
            &mut host,
            &mut connected,
            &loaded,
            &[core, b],
            150,
            &mut round,
        );
        assert_eq!(second, Some((if melted { 37 } else { 250 }, 11)));
        let third = supply_in_round(
            &mut host,
            &mut connected,
            &loaded,
            &[core, c],
            150,
            &mut round,
        );
        let supply_c = match (melted, spare) {
            (true, false) => 26,
            (true, true) => 276,
            (false, _) => 489,
        };
        assert_eq!(third, Some((supply_c, 64)));
        for (pos, expected) in [
            (a, if melted { 0 } else { 37 }),
            (b, 64),
            (c, if melted && !spare { 26 } else { 64 }),
        ] {
            assert_eq!(
                offline_charge(&mut host, &key(OVERWORLD, pos), "ELECTRIC_FURNACE"),
                Some(expected)
            );
        }
        let name = key(OVERWORLD, core);
        if matches!(site, Site::Replaced) {
            assert_eq!(read_data(&mut host, level, core, true).unwrap().charge, 0);
            let (_, mut replacement) = imported(id, &toml::Table::new()).unwrap();
            replacement.charge = 99;
            create(&mut host, &name, &mut replacement).unwrap();
            write_marker(&mut host, core, replacement).unwrap();
            round.finish(&mut EnergyHost(&mut host), level);
            assert_eq!(read_data(&mut host, level, core, true).unwrap().charge, 99);
            return;
        }
        round.finish(&mut EnergyHost(&mut host), level);
        if melted {
            // No receiver may draw from a melted buffer while the engine
            // is still retrying the lava write. Include a positive balance.
            assert_eq!(
                supply(&mut host, &mut connected, &loaded, &[core, a], 160),
                Some((0, 64))
            );
            assert_eq!(
                supply(&mut host, &mut connected, &loaded, &[core, a], 170),
                Some((0, 64))
            );
        }
        // A failed coolant check still follows an advancement. After the
        // failure only an actual spare fuel can add another draw.
        reactors::assert_pending(core, melted, if melted && !spare { 1 } else { 2 });
        assert_eq!(
            offline_charge(&mut host, &name, id),
            Some(if !melted {
                425
            } else if spare {
                212
            } else {
                0
            })
        );
        assert!(
            !fuel_inventory(&mut host, &name, id)
                .unwrap()
                .contains_key(&"19".into())
        );
    }

    #[test]
    fn two_regulators_can_feed_the_same_loaded_furnace_from_daylight() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        let furnace = [7, 70, 0];
        let solar = [7, 71, 0];
        let (machine, mut marker) = imported("ELECTRIC_FURNACE", &toml::Table::new()).unwrap();
        let panel = imported("SOLAR_GENERATOR", &toml::Table::new()).unwrap().0;
        marker.charge = 61;
        create(&mut host, &key(OVERWORLD, furnace), &mut marker).unwrap();
        host.level.block_entity(furnace);
        write_marker(&mut host, furnace, marker).unwrap();
        let loaded = BTreeMap::from([(furnace, (&machine, 61)), (solar, (&panel, 0))]);
        let mut connected = loaded.clone();
        for demand in [3, 1] {
            assert_eq!(
                supply(&mut host, &mut connected, &loaded, &[solar, furnace], 1),
                Some((2, demand))
            );
        }
        assert_eq!(connected[&furnace].1, 64);
        assert_eq!(
            read_data(&mut host, level, furnace, false).unwrap().charge,
            64
        );
    }

    #[test]
    fn a_shared_coal_generator_spends_its_buffer_once_then_advances_one_burn_per_network() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:coal").unwrap()])
            .unwrap();
        let level = host.level.level();
        let generator = [47, 69, 47];
        // Keep one resident marker (FakeHost has a single attachment map).
        // The two furnaces across the chunk edge have separate saved accounts.
        let left = [40, 69, 48];
        let right = [54, 69, 48];
        let mut nodes = Nodes::new();
        for (pos, id, charge) in [
            (generator, "COAL_GENERATOR", 8),
            (left, "ELECTRIC_FURNACE", 0),
            (right, "ELECTRIC_FURNACE", 0),
        ] {
            let (node, mut marker) = imported(id, &toml::Table::new()).unwrap();
            marker.charge = charge;
            create(&mut host, &key(OVERWORLD, pos), &mut marker).unwrap();
            if pos == generator {
                host.level.block_entity(pos);
                write_marker(&mut host, pos, marker).unwrap();
            }
            nodes.insert(pos, node);
        }
        let loaded = BTreeMap::from([(generator, (&nodes[&generator], 8))]);
        let mut connected = connected_nodes(&mut host, level, &nodes, &loaded, |_, _| false, None);
        let mut run = |host: &mut FakeHost, receiver, round| {
            supply(host, &mut connected, &loaded, &[generator, receiver], round).unwrap()
        };
        let balances = |host: &mut FakeHost| {
            [
                offline_charge(host, &key(OVERWORLD, left), "ELECTRIC_FURNACE").unwrap(),
                read_data(host, level, generator, false).unwrap().charge,
                offline_charge(host, &key(OVERWORLD, right), "ELECTRIC_FURNACE").unwrap(),
            ]
        };
        assert_eq!(run(&mut host, left, 1), (8, 64));
        assert_eq!(run(&mut host, right, 1), (0, 64));
        assert_eq!(balances(&mut host), [8, 0, 0]);

        // The first network consumes the single coal to ignite. The second
        // advances that operation; neither network has a private copy of it.
        let fuel = crate::items::Kind::Vanilla("minecraft:coal")
            .stack(&host, 1)
            .unwrap();
        let menu = Compound::from([("19".into(), Tag::Compound(fuel.to_nbt(&host).unwrap()))]);
        let name = key(OVERWORLD, generator);
        save_fuel_inventory(&mut host, &name, "COAL_GENERATOR", menu).unwrap();
        assert_eq!(run(&mut host, left, 2), (0, 56));
        assert!(
            !fuel_inventory(&mut host, &name, "COAL_GENERATOR")
                .unwrap()
                .contains_key(&"19".into())
        );
        assert_eq!(run(&mut host, right, 2), (8, 64));
        assert_eq!(balances(&mut host), [8, 0, 8]);
        assert_eq!(run(&mut host, left, 3), (8, 56));
        assert_eq!(run(&mut host, right, 3), (8, 56));
        assert_eq!(balances(&mut host), [16, 0, 16]);
    }

    #[test]
    fn independent_regulators_share_one_cold_furnace_and_publish_only_committed_charge() {
        if !crate::player_sync::isolated_test() {
            return;
        }
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        let level = host.level.level();
        // The two arms meet at a terminal, not a relay. Only the regulators'
        // chunks are loaded. Both capacitors and the furnace are in (10, 10).
        let left = [159, 70, 166];
        let right = [166, 70, 159];
        let furnace = [166, 70, 166];
        let a = [162, 70, 166];
        let b = [166, 70, 162];
        let device = |id| imported(id, &toml::Table::new()).unwrap();
        let mut nodes = Nodes::from([
            (left, device("ENERGY_REGULATOR").0),
            (right, device("ENERGY_REGULATOR").0),
        ]);
        for (pos, id, charge) in [
            (furnace, "ELECTRIC_FURNACE", 9),
            (a, "SMALL_CAPACITOR", 20),
            (b, "SMALL_CAPACITOR", 40),
        ] {
            let (node, mut marker) = device(id);
            marker.charge = charge;
            create(&mut host, &key(OVERWORLD, pos), &mut marker).unwrap();
            nodes.insert(pos, node);
        }
        let loaded = BTreeMap::from([(left, (&nodes[&left], 0)), (right, (&nodes[&right], 0))]);
        let snapshot =
            |host: &mut FakeHost| connected_nodes(host, level, &nodes, &loaded, |_, _| false, None);
        let balances = |host: &mut FakeHost| {
            [a, furnace, b]
                .map(|pos| offline_charge(host, &key(OVERWORLD, pos), &nodes[&pos].id).unwrap())
        };
        let mut graph = Discovery::default();
        let mut connected = snapshot(&mut host);
        let groups = graph.discover(&connected, 200, |_| false);
        assert_eq!(groups.len(), 2);
        let members = |root, capacitor| {
            let group = &groups.iter().find(|g| g.0 == root).unwrap().2;
            let mut ordered = graph.ordered_members(root, Order::Capacitor, group);
            assert_eq!(ordered, [capacitor]);
            ordered.extend(graph.ordered_members(root, Order::Consumer, group));
            assert_eq!(ordered, [capacitor, furnace]);
            ordered
        };
        let first = members(left, a);
        let second = members(right, b);
        let run = |host: &mut FakeHost,
                   connected: &mut BTreeMap<_, _>,
                   group: &[Position],
                   round| { supply(host, connected, &loaded, group, round) };
        assert_eq!(run(&mut host, &mut connected, &first, 1), Some((20, 55)));
        assert_eq!(balances(&mut host), [0, 29, 40]);
        assert_eq!(connected[&furnace].1, 29);

        // The furnace credit happens before the capacitor debit. A stale
        // debit must roll back that credit in both the ledger and the snapshot.
        let mut stale = connected.clone();
        stale.get_mut(&b).unwrap().1 = 41;
        assert_eq!(run(&mut host, &mut stale, &second, 1), None);
        assert_eq!(stale[&furnace].1, 29);
        assert_eq!(balances(&mut host), [0, 29, 40]);
        assert_eq!(run(&mut host, &mut connected, &second, 1), Some((40, 35)));
        assert_eq!(connected[&furnace].1, 64);
        assert_eq!(balances(&mut host), [0, 64, 5]);

        // The next round sees only the five joules that did not fit.
        let mut next = snapshot(&mut host);
        assert_eq!(run(&mut host, &mut next, &first, 2), Some((0, 0)));
        assert_eq!(run(&mut host, &mut next, &second, 2), Some((5, 0)));
        assert_eq!(balances(&mut host), [0, 64, 5]);
    }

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
            let connected = connected_nodes(host, level, &nodes, &loaded, |_, _| false, None);
            let mut graph = Discovery::default();
            let groups = graph.discover(&connected, 4000, |_| false);
            let consumers = graph.ordered_members(root, Order::Consumer, &groups[0].2);
            assert_eq!(consumers, [remote]);
            assert!(!loaded.contains_key(&remote));
            capacity_updates(40, &connected, &consumers)
        };
        assert_eq!(discover(&mut host), [(remote, 49)]);
        let connected = connected_nodes(&mut host, level, &nodes, &loaded, |_, _| false, None);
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
        assert_eq!(
            witness_saved(&mut restarted, &name, loaded_again.clone()),
            Ok(44)
        );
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
        let connected = connected_nodes(&mut host, level, &nodes, &loaded, |_, _| false, None);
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
        let (node, mut first) = imported("ELECTRIC_FURNACE", &toml::Table::new()).unwrap();
        create(&mut host, &name, &mut first).unwrap();
        update_offline(&mut host, &name, &first.id, 0, 56).unwrap();
        assert!(saved_marker(&node, saved_block("minecraft:air", &first)).is_none());
        assert!(
            saved_marker(
                &node,
                SavedBlock {
                    block: "minecraft:furnace".to_owned(),
                    attachment: None,
                }
            )
            .is_none()
        );
        assert!(offline_charge(&mut host, &key("minecraft:the_nether", pos), &first.id).is_none());
        RETIRED
            .lock()
            .unwrap()
            .insert(name.clone(), Some(first.energy_generation));
        assert!(offline_charge(&mut host, &name, &first.id).is_none());
        assert_eq!(
            witness_saved(&mut host, &name, first.clone()),
            Err(AttachmentError::Decode)
        );
        assert!(update_offline(&mut host, &name, &first.id, 56, 64).is_err());
        flush_retired(&mut host);
        assert!(!pending(&name));
        let retired_save = host.attachments.to_nbt();
        let mut restarted = FakeHost::new();
        restarted.attachments = Attachments::from_nbt(retired_save.clone());
        assert!(offline_charge(&mut restarted, &name, &first.id).is_none());
        assert_eq!(
            witness_saved(&mut restarted, &name, first.clone()),
            Err(AttachmentError::Decode)
        );
        assert!(reconcile(&mut restarted, &name, &mut first).is_err());
        let (_, mut second) = imported("ELECTRIC_FURNACE", &toml::Table::new()).unwrap();
        create(&mut restarted, &name, &mut second).unwrap();
        assert!(second.energy_generation > first.energy_generation);
        assert_eq!(
            witness_saved(&mut restarted, &name, first.clone()),
            Err(AttachmentError::Decode)
        );
        discard(&mut restarted, &name, Some(first.energy_generation)).unwrap();
        assert!(reconcile(&mut restarted, &name, &mut first).is_err());
        assert_eq!(offline_charge(&mut restarted, &name, &second.id), Some(0));
        assert!(update_offline(&mut restarted, &name, &second.id, 56, 60).is_err());
        assert!(offline_charge(&mut restarted, &name, "GPS_TRANSMITTER_2").is_none());

        let mut chunk_saved_first = FakeHost::new();
        chunk_saved_first.attachments = Attachments::from_nbt(retired_save);
        assert_eq!(witness_saved(&mut chunk_saved_first, &name, second), Ok(0));
    }
}
