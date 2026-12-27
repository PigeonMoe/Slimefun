// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::BTreeMap, fmt::Write as _};

use mod_api::{ConfigFileError, ConfigPath, Host, Identifier, PlayerRef, ServerHost, SoundSource};
use serde::{Deserialize, Serialize};

use crate::{
    geology::GPS_EMERGENCY_TRANSMITTER,
    guide::{Guide, Language},
};

pub(crate) const MAX_PLAYER_WAYPOINTS: usize = 20;
const MAX_FILE: usize = 512 * 1024;
const MAX_RECORDS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Location {
    pub dimension: String,
    pub position: [f64; 3],
    pub rotation: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Waypoint {
    pub name: String,
    pub location: Location,
}

#[derive(Default)]
pub(crate) struct Waypoints {
    pub entries: BTreeMap<String, Waypoint>,
    // Unmounted worlds stay in the owner's file, outside the active profile
    // and the addon edit payload. Their IDs are still reserved.
    hidden: BTreeMap<String, Waypoint>,
    // Keep the saved dimension with the UUID so an intentional move by a
    // profile editor can bind the new destination instead.
    bindings: BTreeMap<String, (String, u128)>,
    imported: bool,
}

#[derive(Clone, Copy)]
pub(super) struct MountedWorld {
    pub uuid: Option<u128>,
}

impl MountedWorld {
    pub(super) fn get(host: &dyn Host, dimension: &str) -> Option<Self> {
        let level = host.level(dimension)?;
        Some(Self {
            uuid: level.world_uid(host),
        })
    }
}

pub(crate) fn point_id(name: &str) -> Option<String> {
    let mut letters = name.chars().peekable();
    let mut id = String::new();
    while let Some(letter) = letters.next() {
        if matches!(letter, '&' | '§')
            && letters.peek().is_some_and(|value| {
                matches!(value.to_ascii_lowercase(), '0'..='9' | 'a'..='f' | 'k'..='o' | 'r' | 'x')
            })
        {
            letters.next();
        } else if letter == ' ' {
            id.push('_');
        } else {
            id.extend(letter.to_uppercase());
        }
    }
    (!name.trim().is_empty() && valid_name(&id) && valid_name(name)).then_some(id)
}

fn valid_name(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
}

impl Location {
    fn valid(&self) -> bool {
        Identifier::parse(&self.dimension).is_ok()
            && self.rotation.iter().all(|angle| angle.is_finite())
            && self
                .position
                .iter()
                .zip([30_000_000.0, 20_000_000.0, 30_000_000.0])
                .all(|(&value, limit)| (-limit..limit).contains(&value))
    }
}

fn path(owner: u128, archive: bool) -> ConfigPath {
    let directory = if archive {
        "waypoints-import"
    } else {
        "waypoints"
    };
    ConfigPath::new(&format!("{directory}/{owner:032x}.toml")).unwrap()
}

fn read(host: &dyn ServerHost, owner: u128, archive: bool) -> Result<Option<Waypoints>, String> {
    match host.world_data_files().read(&path(owner, archive)) {
        Ok(bytes) => parse(owner, &bytes).map(Some),
        Err(ConfigFileError::NotFound) => Ok(None),
        Err(error) => Err(format!("Could not read the GPS waypoints: {error}")),
    }
}

pub(crate) fn load(host: &dyn ServerHost, owner: u128) -> Result<Waypoints, String> {
    let mut points = read(host, owner, false)?.unwrap_or_default();
    points.select_mounted(host);
    Ok(points)
}

pub(crate) fn save(host: &dyn ServerHost, owner: u128, points: &Waypoints) -> Result<(), String> {
    if points.entries.len() + points.hidden.len() > MAX_RECORDS {
        return Err("The GPS waypoint store is full.".into());
    }
    let mut worlds = BTreeMap::new();
    let mut bindings = points.bindings.clone();
    for (id, point) in &points.entries {
        let dimension = &point.location.dimension;
        let world = worlds
            .entry(dimension)
            .or_insert_with(|| MountedWorld::get(host, dimension));
        let Some(world) = world else {
            return Err("The GPS waypoint world is unavailable.".into());
        };
        if points.hidden.contains_key(id) || !points.matches_world(id, dimension, *world) {
            return Err("The GPS waypoint belongs to an unavailable world.".into());
        }
        match world.uuid {
            Some(uuid) => {
                bindings.insert(id.clone(), (dimension.clone(), uuid));
            }
            None => {
                bindings.remove(id);
            }
        }
    }
    let text = encode(owner, points, &bindings);
    if text.len() > MAX_FILE {
        return Err("The GPS waypoint store is full.".into());
    }
    host.world_data_files()
        .write(&path(owner, false), text.as_bytes())
        .map_err(|error| format!("Could not save the GPS waypoints: {error}"))
}

fn add(
    host: &mut dyn ServerHost,
    owner: u128,
    language: Language,
    name: &str,
    location: Location,
) -> Result<bool, String> {
    if crate::player_sync::blocked(host, owner) {
        return Ok(false);
    }
    if load(host, owner)?.entries.len() >= MAX_PLAYER_WAYPOINTS {
        return Err(language.command_message("gps.waypoint.max").to_owned());
    }
    // Paper checks capacity before the event and checks the edited name for duplicates after it.
    let context = serde_json::json!({
        "player": crate::pm_profile::uuid_string(owner),
        "deathpoint": name.starts_with("player:death "),
    });
    let proposed = Waypoint {
        name: name.to_owned(),
        location,
    };
    let json = serde_json::to_string(&proposed).map_err(|error| error.to_string())?;
    let Some(result) =
        host.edit_mod_action("slimefun:waypoint_create", &context.to_string(), &json)
    else {
        return Ok(false);
    };
    let waypoint: Waypoint =
        serde_json::from_str(&result).map_err(|_| "Invalid GPS waypoint result.")?;
    let id = point_id(&waypoint.name).ok_or("Enter a valid GPS waypoint name.")?;
    if !waypoint.location.valid() {
        return Err("Invalid GPS waypoint location.".to_owned());
    }
    // The event can run another waypoint operation. Paper iterates the live
    // profile after the listener returns. A pre-event snapshot would undo
    // changes made by that listener, including a successful nested creation.
    if crate::player_sync::blocked(host, owner) {
        return Ok(false);
    }
    let mut points = load(host, owner)?;
    if points.entries.contains_key(&id) || points.hidden.contains_key(&id) {
        return Err(language
            .command_message("gps.waypoint.duplicate")
            .replace("%waypoint%", &waypoint.name));
    }
    if points.entries.len() >= MAX_PLAYER_WAYPOINTS {
        return Err(language.command_message("gps.waypoint.max").to_owned());
    }
    points.entries.insert(id, waypoint);
    save(host, owner, &points)?;
    Ok(true)
}

pub(crate) fn create(
    guide: &Guide,
    host: &mut dyn ServerHost,
    player: PlayerRef,
    name: &str,
    location: Location,
) {
    let language = guide.player_language(host, player);
    let message = match add(host, player.uuid(), language, name, location) {
        Ok(false) => return,
        Ok(true) => {
            let _ = player.play_sound(
                host,
                "minecraft:block.note_block.pling",
                SoundSource::Players,
                1.0,
                1.0,
            );
            language.command_message("gps.waypoint.added").to_owned()
        }
        Err(error) => error,
    };
    let _ = player.tell(host, guide.prefixed_message(&message));
}

fn deathpoint_name(
    language: Language,
    [year, month, day, hour, minute]: [i32; 5],
) -> Option<String> {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = months.get(usize::try_from(month.checked_sub(1)?).ok()?)?;
    if !(1..=31).contains(&day) || !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    let hour = (hour + 11) % 12 + 1;
    let date = format!("({month} {day:02}, {year:04} @ {hour:02}:{minute:02})");
    Some(format!(
        "player:death {}",
        language
            .command_message("gps.deathpoint")
            .replace("%date%", &date)
    ))
}

pub(crate) fn deathpoint(guide: &Guide, host: &mut dyn ServerHost, uuid: u128) {
    let Some(player) = host.player(uuid) else {
        return;
    };
    let carries_transmitter = player.inventory_slots(host).is_some_and(|slots| {
        slots
            .iter()
            .any(|(slot, item)| *slot < 36 && GPS_EMERGENCY_TRANSMITTER.matches_ingredient(host, item))
    });
    if !carries_transmitter {
        return;
    }
    let (Some(death), Some(name)) = (
        player.last_death_location(host),
        deathpoint_name(
            guide.player_language(host, player),
            host.server_local_minute(),
        ),
    ) else {
        return;
    };
    let pos = death.pos();
    let location = Location {
        dimension: death.dimension().to_string(),
        position: [pos.x, pos.y, pos.z].map(f64::from),
        rotation: [0.0, 0.0],
    };
    create(guide, host, player, &name, location);
}

pub(crate) fn import(host: &dyn ServerHost, owner: u128) -> Result<(), String> {
    // Merge the complete archives before filtering. An unavailable local
    // waypoint must still win over a same-ID Paper import.
    let mut current = read(host, owner, false)?.unwrap_or_default();
    if current.imported {
        return Ok(());
    }
    if let Some(archive) = read(host, owner, true)? {
        current.merge_once(archive);
        current.select_mounted(host);
        save(host, owner, &current)?;
    }
    Ok(())
}

impl Waypoints {
    pub(super) fn world_uuid(&self, id: &str) -> Option<u128> {
        self.bindings.get(id).map(|(_, uuid)| *uuid)
    }

    fn matches_world(&self, id: &str, dimension: &str, world: MountedWorld) -> bool {
        self.bindings
            .get(id)
            .is_none_or(|(original, uuid)| original != dimension || world.uuid == Some(*uuid))
    }

    fn select_mounted(&mut self, host: &dyn Host) {
        // Resolving a level UUID can access uid.dat. Do so once per dimension.
        let mut worlds = BTreeMap::new();
        for (id, point) in std::mem::take(&mut self.entries) {
            let dimension = &point.location.dimension;
            let world = worlds
                .entry(dimension.clone())
                .or_insert_with(|| MountedWorld::get(host, dimension));
            if let Some(world) = world
                && self.matches_world(&id, dimension, *world)
            {
                // Legacy files have no UUID. Keep the observed world identity
                // for stale menu checks and persist it on the next real write.
                if let Some(uuid) = world.uuid {
                    self.bindings.insert(id.clone(), (dimension.clone(), uuid));
                }
                self.entries.insert(id, point);
            } else {
                self.hidden.insert(id, point);
            }
        }
    }

    pub(crate) fn replace_entries(&mut self, entries: BTreeMap<String, Waypoint>) -> bool {
        if entries.len() + self.hidden.len() > MAX_RECORDS
            || entries.iter().any(|(id, point)| {
                self.hidden.contains_key(id)
                    || !valid_name(id)
                    || !valid_name(&point.name)
                    || !point.location.valid()
            })
        {
            return false;
        }
        self.entries = entries;
        true
    }

    fn merge_once(&mut self, mut archive: Self) {
        if self.imported {
            return;
        }
        for (id, point) in archive.entries {
            if !self.entries.contains_key(&id) {
                if let Some(binding) = archive.bindings.remove(&id) {
                    self.bindings.insert(id.clone(), binding);
                }
                self.entries.insert(id, point);
            }
        }
        self.imported = true;
    }
}

fn number(value: &toml::Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| value.as_integer().map(|value| value as f64))
}

fn parse(owner: u128, bytes: &[u8]) -> Result<Waypoints, String> {
    if bytes.len() > MAX_FILE {
        return Err("The GPS waypoint file is too large.".into());
    }
    let table = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .filter(|table| table.get("format").and_then(toml::Value::as_integer) == Some(1))
        .ok_or("Invalid GPS waypoint file.")?;
    let expected_owner = format!("{owner:032x}");
    if table.get("owner").and_then(toml::Value::as_str) != Some(expected_owner.as_str()) {
        return Err("The GPS waypoint file belongs to another player.".into());
    }
    let imported = table
        .get("paper_imported")
        .map_or(Some(false), toml::Value::as_bool)
        .ok_or("Invalid GPS import status.")?;
    let mut result = Waypoints {
        imported,
        ..Waypoints::default()
    };
    let records = table
        .get("waypoints")
        .map(|rows| rows.as_array().ok_or("Invalid GPS waypoint list."))
        .transpose()?;
    for row in records.into_iter().flatten() {
        let (id, point) = parse_point(row).ok_or("Invalid GPS waypoint.")?;
        if let Some(value) = row.get("world_uuid") {
            let uuid = value
                .as_str()
                .and_then(crate::network_runtime::parse_uuid)
                .ok_or("Invalid GPS world UUID.")?;
            result
                .bindings
                .insert(id.clone(), (point.location.dimension.clone(), uuid));
        }
        if result.entries.len() >= MAX_RECORDS || result.entries.insert(id, point).is_some() {
            return Err("The GPS waypoint file has too many entries or duplicate IDs.".into());
        }
    }
    Ok(result)
}

fn parse_point(value: &toml::Value) -> Option<(String, Waypoint)> {
    let row = value.as_table()?;
    let string = |field| row.get(field)?.as_str();
    let id = string("id").filter(|name| valid_name(name))?.to_owned();
    let name = string("name").filter(|name| valid_name(name))?.to_owned();
    let dimension = string("dimension")?.to_owned();
    let [x, y, z] = row.get("position")?.as_array()?.as_slice() else {
        return None;
    };
    let [yaw, pitch] = row.get("rotation")?.as_array()?.as_slice() else {
        return None;
    };
    let location = Location {
        dimension,
        position: [number(x)?, number(y)?, number(z)?],
        rotation: [number(yaw)? as f32, number(pitch)? as f32],
    };
    location
        .valid()
        .then_some((id, Waypoint { name, location }))
}

fn encode(owner: u128, rules: &Waypoints, bindings: &BTreeMap<String, (String, u128)>) -> String {
    let mut text = format!(
        "format = 1\nowner = \"{owner:032x}\"\npaper_imported = {}\n",
        rules.imported
    );
    for (id, point) in rules.entries.iter().chain(&rules.hidden) {
        let Location {
            dimension,
            position,
            rotation,
        } = &point.location;
        writeln!(
            text,
            "\n[[waypoints]]\nid = {}\nname = {}\ndimension = {}\nposition = {position:?}\nrotation = {rotation:?}",
            quote(id), quote(&point.name), quote(dimension),
        ).unwrap();
        if let Some((_, uuid)) = bindings.get(id) {
            writeln!(
                text,
                "world_uuid = \"{}\"",
                crate::pm_profile::uuid_string(*uuid)
            )
            .unwrap();
        }
    }
    text
}

pub(crate) fn quote(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        BackendRef, ConfigEntry, ConfigFiles, ConfigStat, DimensionKey, Host, LevelRef,
        prelude::{ConfigServerHost, EntitiesHost, ModStateServerHost},
        testing::FakeHost,
    };
    use std::sync::Mutex;

    #[derive(Default)]
    struct WaypointHost {
        game: FakeHost,
        nether_unloaded: bool,
        archive: Option<Vec<u8>>,
        data: Mutex<Option<Vec<u8>>>,
        requests: Vec<(serde_json::Value, Waypoint)>,
        response: Option<String>,
        listener_write: Option<Vec<u8>>,
    }

    impl Host for WaypointHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            self.game.backend()
        }
    }
    impl ServerHost for WaypointHost {}
    mod_api::impl_host_areas!(WaypointHost, except(entities));
    impl EntitiesHost for WaypointHost {
        fn level(&self, dimension: &str) -> Option<LevelRef> {
            if dimension == "minecraft:the_nether" && !self.nether_unloaded {
                Some(LevelRef::new(
                    self.game.level.level().epoch(),
                    DimensionKey::NETHER,
                ))
            } else {
                self.game.level(dimension)
            }
        }
    }
    mod_api::impl_server_host_areas!(WaypointHost, except(config, mod_state));
    impl ConfigServerHost for WaypointHost {
        fn world_data_files(&self) -> &dyn ConfigFiles {
            self
        }
    }
    impl ConfigFiles for WaypointHost {
        fn read(&self, file: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
            if file == &path(31, true) {
                return self.archive.clone().ok_or(ConfigFileError::NotFound);
            }
            assert_eq!(file, &path(31, false));
            self.data
                .lock()
                .unwrap()
                .clone()
                .ok_or(ConfigFileError::NotFound)
        }
        fn write(&self, file: &ConfigPath, bytes: &[u8]) -> Result<(), ConfigFileError> {
            assert_eq!(file, &path(31, false));
            *self.data.lock().unwrap() = Some(bytes.to_vec());
            Ok(())
        }
        fn delete(&self, file: &ConfigPath) -> Result<(), ConfigFileError> {
            if matches!(file.as_str(), "" | "waypoints") {
                return Err(ConfigFileError::NotAFile);
            }
            if file != &path(31, false) {
                return Err(ConfigFileError::NotFound);
            }
            self.data
                .lock()
                .unwrap()
                .take()
                .map(|_| ())
                .ok_or(ConfigFileError::NotFound)
        }
        fn list(
            &self,
            _: &ConfigPath,
            _: Option<&str>,
            _: u32,
        ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
            panic!("waypoints are opened by owner")
        }
        fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
            panic!("waypoints use direct reads")
        }
    }
    impl ModStateServerHost for WaypointHost {
        fn edit_mod_action(
            &mut self,
            topic: &str,
            context: &str,
            proposed: &str,
        ) -> Option<String> {
            assert_eq!(topic, "slimefun:waypoint_create");
            self.requests.push((
                serde_json::from_str(context).unwrap(),
                serde_json::from_str(proposed).unwrap(),
            ));
            if let Some(data) = self.listener_write.take() {
                self.write(&path(31, false), &data).unwrap();
            }
            self.response.clone()
        }
    }

    fn point(name: &str, dimension: &str) -> Waypoint {
        Waypoint {
            name: name.into(),
            location: Location {
                dimension: dimension.into(),
                position: [-3.25, 72.0, 8.5],
                rotation: [90.0, -3.0],
            },
        }
    }

    #[test]
    fn unmounted_points_survive_local_and_addon_edits_without_using_the_creation_limit() {
        let mut host = WaypointHost::default();
        let mut points = Waypoints::default();
        let away = point("Away", "minecraft:the_nether");
        let home = point("Home", "minecraft:overworld");
        points.entries.insert("AWAY".into(), away.clone());
        for i in 1..MAX_PLAYER_WAYPOINTS {
            points.entries.insert(i.to_string(), home.clone());
        }
        save(&host, 31, &points).unwrap();
        host.nether_unloaded = true;
        let mut visible = load(&host, 31).unwrap();
        assert_eq!(visible.entries.len(), MAX_PLAYER_WAYPOINTS - 1);
        assert!(!visible.entries.contains_key("AWAY"));
        let saved = host.data.lock().unwrap().clone();
        // A listener cannot shadow an unavailable point by renaming a new one.
        host.response = Some(serde_json::to_string(&point("Away", "minecraft:overworld")).unwrap());
        assert!(
            add(
                &mut host,
                31,
                Language::ENGLISH,
                "Other",
                home.location.clone()
            )
            .is_err()
        );
        assert_eq!(*host.data.lock().unwrap(), saved);
        host.response = Some(serde_json::to_string(&home).unwrap());
        assert!(
            add(
                &mut host,
                31,
                Language::ENGLISH,
                "Home",
                home.location.clone()
            )
            .unwrap()
        );
        visible = load(&host, 31).unwrap();
        assert_eq!(visible.entries.len(), MAX_PLAYER_WAYPOINTS);
        assert!(
            add(
                &mut host,
                31,
                Language::ENGLISH,
                "Full",
                home.location.clone()
            )
            .is_err()
        );

        // The panel only removes a visible entry. An addon may replace the
        // visible map completely, but cannot claim a hidden ID.
        visible.entries.remove("HOME");
        save(&host, 31, &visible).unwrap();
        let mut edited = load(&host, 31).unwrap();
        let _before = std::mem::take(&mut edited.entries);
        assert!(!edited.replace_entries(BTreeMap::from([("AWAY".into(), home.clone())])));
        assert!(edited.replace_entries(BTreeMap::new()));
        save(&host, 31, &edited).unwrap();
        assert!(load(&host, 31).unwrap().entries.is_empty());
        host.nether_unloaded = false;
        assert_eq!(
            load(&host, 31).unwrap().entries,
            BTreeMap::from([("AWAY".into(), away)])
        );
    }

    #[test]
    fn unmounted_local_ids_win_over_paper_import_and_new_hidden_points_return_on_mount() {
        let mut host = WaypointHost::default();
        let mut local = Waypoints::default();
        let away = point("Away", "minecraft:the_nether");
        local.entries.insert("AWAY".into(), away.clone());
        save(&host, 31, &local).unwrap();
        host.nether_unloaded = true;
        let other = point("Other", "minecraft:the_nether");
        let mut archive = Waypoints::default();
        archive
            .entries
            .insert("AWAY".into(), point("Stale", "minecraft:overworld"));
        archive.entries.insert("OTHER".into(), other.clone());
        host.archive = Some(encode(31, &archive, &archive.bindings).into_bytes());
        import(&host, 31).unwrap();
        assert!(load(&host, 31).unwrap().entries.is_empty());
        host.nether_unloaded = false;
        import(&host, 31).unwrap();
        let points = load(&host, 31).unwrap();
        assert!(points.imported);
        assert_eq!(
            points.entries,
            BTreeMap::from([("AWAY".into(), away), ("OTHER".into(), other)])
        );
    }

    #[test]
    fn paper_uuid_survives_first_import_into_a_different_overworld() {
        let mut host = WaypointHost::default();
        host.game.level.world_uuid = Some(8);
        host.archive = Some(
            br#"format = 1
owner = "0000000000000000000000000000001f"
[[waypoints]]
id = "HOME"
name = "Home"
dimension = "minecraft:overworld"
position = [12.5, 64.0, 4.0]
rotation = [0.0, 0.0]
world_uuid = "00000000-0000-0000-0000-000000000007"
"#
            .to_vec(),
        );
        import(&host, 31).unwrap();
        let points = load(&host, 31).unwrap();
        assert!(points.imported && points.entries.is_empty());
        assert_eq!(points.world_uuid("HOME"), Some(7));

        host.archive = None;
        host.game.level.world_uuid = Some(7);
        let restored = load(&host, 31).unwrap();
        assert_eq!(
            restored.entries["HOME"].location.position,
            [12.5, 64.0, 4.0]
        );
    }

    #[test]
    fn legacy_points_bind_on_write_and_never_retarget_a_recreated_world() {
        let mut host = WaypointHost::default();
        let mut legacy = Waypoints::default();
        let home = point("Home", "minecraft:overworld");
        legacy.entries.insert("HOME".into(), home.clone());
        save(&host, 31, &legacy).unwrap();
        let raw = host.data.lock().unwrap().clone().unwrap();
        assert!(!std::str::from_utf8(&raw).unwrap().contains("world_uuid"));

        host.game.level.world_uuid = Some(7);
        let original = load(&host, 31).unwrap();
        assert_eq!(original.world_uuid("HOME"), Some(7));
        assert_eq!(host.data.lock().unwrap().as_deref(), Some(raw.as_slice()));
        save(&host, 31, &original).unwrap();
        host.game.level.world_uuid = Some(8);
        assert!(save(&host, 31, &original).is_err());
        let mut next = load(&host, 31).unwrap();
        assert!(next.entries.is_empty());
        next.entries.insert("NEW".into(), home.clone());
        save(&host, 31, &next).unwrap();
        assert_eq!(load(&host, 31).unwrap().entries, next.entries);
        host.game.level.world_uuid = None;
        assert!(load(&host, 31).unwrap().entries.is_empty());
        host.game.level.world_uuid = Some(7);
        assert_eq!(load(&host, 31).unwrap().entries, legacy.entries);

        let invalid = format!(
            "{}world_uuid = \"invalid\"\n",
            std::str::from_utf8(&raw).unwrap()
        );
        assert!(parse(31, invalid.as_bytes()).is_err());
    }

    #[test]
    fn waypoint_listener_edits_or_cancels_before_duplicate_checks_and_world_data_writes() {
        let mut host = WaypointHost::default();
        let origin = Location {
            dimension: "minecraft:overworld".into(),
            position: [8.0, 64.0, 4.0],
            rotation: [0.0, 0.0],
        };
        let edited = Waypoint {
            name: "&bWest Gate".into(),
            location: Location {
                dimension: "minecraft:the_nether".into(),
                position: [-3.25, 72.0, 8.5],
                rotation: [90.0, -3.0],
            },
        };
        assert!(!add(&mut host, 31, Language::ENGLISH, "Canceled", origin.clone()).unwrap());
        assert!(host.data.lock().unwrap().is_none());
        assert_eq!(host.requests[0].0["deathpoint"], false);
        let death = "player:death First";
        host.response = Some(serde_json::to_string(&edited).unwrap());
        assert!(add(&mut host, 31, Language::ENGLISH, death, origin.clone()).unwrap());
        let (context, proposed) = &host.requests[1];
        assert_eq!(
            context,
            &serde_json::json!({
                "player": "00000000-0000-0000-0000-00000000001f", "deathpoint": true
            })
        );
        assert_eq!(proposed.name, death);
        assert_eq!(proposed.location, origin);
        assert_eq!(load(&host, 31).unwrap().entries["WEST_GATE"], edited);
        let saved = host.data.lock().unwrap().clone();
        assert!(
            add(
                &mut host,
                31,
                Language::ENGLISH,
                "Another Name",
                origin.clone()
            )
            .unwrap_err()
            .contains("&bWest Gate")
        );
        host.response = Some("{}".into());
        assert!(add(&mut host, 31, Language::ENGLISH, "Invalid", origin.clone()).is_err());
        assert_eq!(*host.data.lock().unwrap(), saved);
        let mut full = load(&host, 31).unwrap();
        for index in 1..MAX_PLAYER_WAYPOINTS {
            full.entries
                .insert(format!("OTHER_{index}"), edited.clone());
        }
        save(&host, 31, &full).unwrap();
        let calls = host.requests.len();
        assert!(
            add(&mut host, 31, Language::ENGLISH, "Full", origin)
                .unwrap_err()
                .contains("maximum amount of waypoints")
        );
        assert_eq!(host.requests.len(), calls);
    }

    #[test]
    fn waypoint_callbacks_cannot_overwrite_new_points_revive_deleted_ones_or_exceed_capacity() {
        let location = Location {
            dimension: "minecraft:overworld".to_owned(),
            position: [-25.0, 65.0, 99.0],
            rotation: [0.0, 0.0],
        };
        let point = |name: &str| Waypoint {
            name: name.into(),
            location: location.clone(),
        };
        let mut host = WaypointHost::default();
        let mut old = Waypoints::default();
        old.entries.insert("REMOVED".into(), point("Removed"));
        save(&host, 31, &old).unwrap();
        let mut nested = Waypoints::default();
        nested.entries.insert("HOME".into(), point("Home"));
        nested.imported = true;
        host.listener_write = Some(encode(31, &nested, &nested.bindings).into_bytes());
        host.response = Some(serde_json::to_string(&point("Spawn")).unwrap());
        assert!(add(&mut host, 31, Language::ENGLISH, "Spawn", location.clone()).unwrap());
        let result = load(&host, 31).unwrap();
        assert!(result.imported);
        assert_eq!(result.entries.len(), 2);
        assert_eq!(result.entries["HOME"], point("Home"));
        assert_eq!(result.entries["SPAWN"], point("Spawn"));

        for duplicate in [true, false] {
            let mut changed = Waypoints::default();
            if duplicate {
                changed.entries.insert("WEST".into(), point("West"));
            } else {
                for n in 0..MAX_PLAYER_WAYPOINTS {
                    changed.entries.insert(n.to_string(), point(&n.to_string()));
                }
            }
            let snapshot = encode(31, &changed, &changed.bindings).into_bytes();
            host.listener_write = Some(snapshot.clone());
            host.response = Some(serde_json::to_string(&point("West")).unwrap());
            assert!(
                add(
                    &mut host,
                    31,
                    Language::ENGLISH,
                    "Destination",
                    location.clone()
                )
                .is_err()
            );
            assert_eq!(host.data.lock().unwrap().as_ref(), Some(&snapshot));
        }
        host.listener_write = Some(b"not a waypoint archive".to_vec());
        host.response = Some(serde_json::to_string(&point("West")).unwrap());
        save(&host, 31, &old).unwrap();
        assert!(add(&mut host, 31, Language::ENGLISH, "West", location).is_err());
        assert_eq!(
            host.data.lock().unwrap().as_deref(),
            Some(&b"not a waypoint archive"[..])
        );
    }

    #[test]
    fn deathpoint_names_keep_the_original_paper_prefix_and_civil_minute() {
        let name = deathpoint_name(Language::ENGLISH, [2026, 11, 19, 13, 7]).unwrap();
        assert_eq!(name, "player:death &4Deathpoint &7(Nov 19, 2026 @ 01:07)");
        assert_eq!(
            point_id(&name).as_deref(),
            Some("PLAYER:DEATH_DEATHPOINT_(NOV_19,_2026_@_01:07)")
        );
        assert_eq!(
            deathpoint_name(Language::CHINESE, [2026, 11, 19, 13, 7]).unwrap(),
            "player:death &4死亡点 &7(Nov 19, 2026 @ 01:07)"
        );
        let midnight = deathpoint_name(Language::ENGLISH, [2027, 1, 1, 0, 0]).unwrap();
        assert!(midnight.ends_with("(Jan 01, 2027 @ 12:00)"));
        assert_eq!(
            deathpoint_name(Language::ENGLISH, [2026, 0, 24, 1, 0]),
            None
        );
    }

    #[test]
    fn waypoint_ids_keep_paper_unicode_uppercase_and_color_stripping() {
        assert_eq!(point_id("&aStraße §b家").as_deref(), Some("STRASSE_家"));
        assert_eq!(point_id("Mine  Exit").as_deref(), Some("MINE__EXIT"));
        assert_eq!(point_id("&a"), None);
        assert_eq!(point_id("\n"), None);
    }

    #[test]
    fn waypoint_archive_keeps_coordinates_owner_and_replay_safety() {
        let point = Waypoint {
            name: "家 \"Queens\\Road\"".into(),
            location: Location {
                dimension: "minecraft:the_nether".into(),
                position: [-18.75, 64.0, -0.25],
                rotation: [66.0, -4.0],
            },
        };
        let mut archive = Waypoints::default();
        archive.entries.insert("家".into(), point.clone());
        let bytes = encode(31, &archive, &archive.bindings);
        assert_eq!(
            parse(31, bytes.as_bytes()).unwrap().entries.get("家"),
            Some(&point)
        );
        assert!(parse(32, bytes.as_bytes()).is_err());
        let mut current = Waypoints::default();
        current.merge_once(archive);
        assert_eq!(current.entries.remove("家"), Some(point));
        let mut reread = parse(31, encode(31, &current, &current.bindings).as_bytes()).unwrap();
        reread.merge_once(parse(31, bytes.as_bytes()).unwrap());
        assert!(reread.entries.is_empty());
    }
}
