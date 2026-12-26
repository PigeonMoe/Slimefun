// SPDX-License-Identifier: GPL-3.0-only
//! Offline, one-way import. The input world is never opened for writing.

mod character;
mod envelope;
mod player;
mod records;
#[cfg(test)]
mod tests;

use horizon_core::version::{DATA_VERSION, VERSION_ID};
use horizon_items::{
    husksync_packed::{
        BukkitMinecraftVersion as Version, PackedCompression as Codec, PackedLimits, PackedSnapshot,
    },
    items::Items,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX: usize = 64 << 20;
const PROFILE: &str = "horizon-mod-data/slimefun/pm-sync-import";
const USAGE: &str = "slimefun-pm-migrate {--full|--inventory-only} {json|snappy} SNAPSHOTS.tsv BASE_WORLD RESOURCES NEW_DIRECTORY";

struct Import {
    world: PathBuf,
    backpack_owners: BTreeSet<String>,
    resources: PathBuf,
    items: Items,
    codec: Codec,
    full: bool,
}

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn reject_link(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(m) if m.is_symlink() => Err(format!("refusing symlink {}", path.display()).into()),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

impl Import {
    fn new(world: &Path, resources: &Path, codec: Codec, full: bool) -> Result<Self> {
        let world = world.canonicalize()?;
        let resources = resources.canonicalize()?;
        for part in [
            "players",
            "players/data",
            "players/stats",
            "players/advancements",
        ] {
            reject_link(&world.join(part))?;
        }
        if !world.join("players/data").is_dir() {
            return Err("missing BASE_WORLD/players/data".into());
        }
        let info: Value = serde_json::from_reader(
            fs::File::open(resources.join("horizon-resources.json"))?.take(1 << 20),
        )?;
        if info["minecraft"] != "26.4.1" || VERSION_ID != "26.4.1" || DATA_VERSION != 5141 {
            return Err("expected Horizon and resources for 26.4.1".into());
        }
        let defaults = horizon_world::item_defaults::read(&resources)?;
        let items = Items::catalog(
            &resources,
            &horizon_world::loot::PackOverlay::NONE,
            &defaults,
        )?;
        Ok(Self {
            backpack_owners: player::backpack_owners(&world)?,
            world,
            resources,
            items,
            codec,
            full,
        })
    }

    fn convert(&self, output: &Path, row: envelope::Row) -> Result<Value> {
        let owner = &row.owner;
        let env = envelope::decode(owner, &row.bytes)?;
        let id = owner.replace('-', "");
        if self.backpack_owners.contains(&id) {
            return Err("prior Slimefun server backpack records for this player".into());
        }
        for relative in [
            format!("storage-import/backpacks/{id}.toml"),
            format!("research-import/{id}.txt"),
            format!("pm-sync-import/{id}.sfp1"),
        ] {
            let mut file = self.world.clone();
            for part in Path::new("horizon-mod-data/slimefun")
                .join(&relative)
                .iter()
            {
                file.push(part);
                reject_link(&file)?;
            }
            if file.try_exists()? {
                return Err(format!(
                    "existing Slimefun import conflicts with snapshot: {relative}"
                )
                .into());
            }
        }
        for &(bag, slot, bytes) in &env.bag_items {
            player::validate_bag_item(bytes, &self.items)
                .map_err(|e| format!("backpack {bag}, slot {slot}: {e}"))?;
        }
        let packed = PackedSnapshot::decode(
            env.husk,
            self.codec,
            Version::V26_4_1,
            PackedLimits {
                max_payload_bytes: MAX,
                max_json_bytes: MAX,
            },
        )
        .map_err(|e| format!("HuskSync: {e:?}"))?;
        if packed.source_version() != Version::V26_2 {
            return Err("expected a Paper 26.2 snapshot".into());
        }
        let native = packed
            .inventory(MAX)
            .and_then(|i| i.to_native(&self.items))
            .map_err(|e| format!("inventory: {e:?}"))?;
        let file = format!("players/data/{owner}.dat");
        let (mut player, original) = player::load(&self.world.join(&file))?;
        let tag = player::check(&mut player, owner)?;
        player::inventory(tag, &native, &self.items)?;
        if self.full {
            for kind in ["advancements", "stats"] {
                reject_link(&self.world.join(format!("players/{kind}/{owner}.json")))?;
            }
            character::apply(tag, &packed, &self.resources)?;
            records::apply(
                tag,
                &packed,
                &env.recipes,
                &self.resources,
                &self.world,
                output,
                owner,
            )?;
        }
        let profile = env.sections["slimefun"];
        fs::write(
            output
                .join(PROFILE)
                .join(format!("{}.sfp1", owner.replace('-', ""))),
            profile,
        )?;
        player::store(&output.join(&file), &player)?;
        // Do not interpret other plugins' sections. Keep the original export for those.
        let extra: Vec<_> = env
            .sections
            .keys()
            .filter(|k| k.as_str() != "slimefun")
            .collect();
        let unapplied: Vec<_> = packed
            .data()
            .keys()
            .filter(|key| {
                !matches!(key.as_str(), "husksync:inventory" | "husksync:ender_chest")
                    && !(self.full
                        && matches!(
                            key.as_str(),
                            "husksync:health"
                                | "husksync:hunger"
                                | "husksync:experience"
                                | "husksync:attributes"
                                | "husksync:potion_effects"
                                | "husksync:persistent_data"
                                | "husksync:statistics"
                                | "husksync:advancements"
                        ))
            })
            .collect();
        Ok(json!({
         "uuid":owner,"revision":row.revision,"snapshot_sha256":digest(&row.bytes),
         "base_dat_sha256":digest(&original),"new_dat_sha256":digest(&fs::read(output.join(file))?),
         "sfp1_sha256":digest(profile),"backpack_occupied":env.bag_items.len(),
         "inventory_occupied":native.inventory.iter().flatten().count(),
         "held_slot":native.held_item_slot,"ender_occupied":native.ender_chest.iter().flatten().count(),
         "pm_health_not_applied":env.health,"pm_recipe_count":env.recipes.len(),
         "other_pm_sections_not_applied":extra,"husk_fields_not_applied":unapplied
        }))
    }

    fn run(&self, input: &Path, destination: &Path) -> Result<usize> {
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        let destination = parent.join(destination.file_name().ok_or("missing output name")?);
        reject_link(&destination)?;
        if destination.try_exists()?
            || parent.starts_with(&self.world)
            || parent.starts_with(&self.resources)
        {
            return Err("output must be new and outside the world and resource directories".into());
        }
        if !input.symlink_metadata()?.is_file() {
            return Err("expected a regular TSV file".into());
        }
        let mut reader = BufReader::new(fs::File::open(input)?);
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let stage = builder.prefix(".pm-stage-").tempdir_in(&parent)?;
        let world = stage.path().join("world");
        fs::create_dir_all(world.join("players/data"))?;
        fs::create_dir_all(world.join(PROFILE))?;
        let mut owners = BTreeSet::new();
        let mut reports = Vec::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            if reader
                .by_ref()
                .take(envelope::MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut line)?
                == 0
            {
                break;
            }
            let n = reports.len() + 1;
            let row = envelope::parse_row(&line).map_err(|e| format!("row {n}: {e}"))?;
            if !owners.insert(row.owner.clone()) {
                return Err(format!("row {n}: duplicate player UUID").into());
            }
            reports.push(
                self.convert(&world, row)
                    .map_err(|e| format!("row {n}: {e}"))?,
            );
        }
        if reports.is_empty() {
            return Err("no snapshots".into());
        }
        let report = json!({"format":1,"target":VERSION_ID,"mode":if self.full{"full"}else{"inventory-only"},"players":reports});
        fs::write(
            stage.path().join("migration.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        publish(stage.path(), &destination)?;
        Ok(owners.len())
    }
}

// A concurrent run must never replace an existing directory (even an empty one).
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn publish(src: &Path, dst: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, src, CWD, dst, RenameFlags::NOREPLACE)?;
    Ok(())
}
#[cfg(windows)]
fn publish(src: &Path, dst: &Path) -> Result<()> {
    Ok(fs::rename(src, dst)?)
}

fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [mode, format, source, base, resources, output] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let full = match mode.to_str() {
        Some("--full") => true,
        Some("--inventory-only") => false,
        _ => return Err(USAGE.into()),
    };
    let codec = match format.to_str() {
        Some("json") => Codec::Json,
        Some("snappy") => Codec::Snappy,
        _ => return Err(USAGE.into()),
    };
    let migration = Import::new(base.as_ref(), resources.as_ref(), codec, full)?;
    let count = migration.run(source.as_ref(), output.as_ref())?;
    println!(
        "Staged {count} player(s). Review migration.json and compare with your backup before installation."
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
