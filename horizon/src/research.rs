// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use mod_api::{
    Compound, ConfigFileError, ConfigPath, Host, HostTransaction, Identifier, PlayerRef,
    ServerHost, Tag,
};

use crate::{guide, guide::research_name, recipes::{self, Research}};

#[path = "research_policy.rs"]
pub(crate) mod policy;
#[path = "research_command.rs"]
pub(crate) mod command;

const PERSISTED: &str = "PlayerPersisted";

pub(crate) fn can_use(host: &dyn Host, player: PlayerRef, research: &Research) -> bool {
    !policy::registered(research.id)
        || player
            .persistent_data(host)
            .as_ref()
            .is_some_and(|data| unlocked(data, research))
}

pub(crate) fn unlocked(data: &Compound, research: &Research) -> bool {
    !policy::required(research.id) || matches!(data.get(&PERSISTED.into()),
        Some(Tag::Compound(saved)) if earned(saved, research))
}

pub(crate) fn unlocked_persisted(data: Option<&Compound>, research: &Research) -> bool {
    !policy::required(research.id) || data.is_some_and(|saved| earned(saved, research))
}

fn earned(data: &Compound, research: &Research) -> bool {
    let key = format!("slimefun:{}", research.id);
    matches!(data.get(&key.as_str().into()), Some(Tag::Byte(1)))
}

pub(crate) enum Purchase {
    Started,
    GuideCancelled,
    InsufficientExperience,
    UnlockCancelled,
}

// Paper fires the guide event with the clicked item. The unlock event is shared
// by the guide, grants and tomes and carries only the player and the research key.
pub(crate) fn action_cancelled(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    key: &str,
    clicked_item: Option<&str>,
) -> bool {
    let mut payload = serde_json::json!({
        "player": crate::pm_profile::uuid_string(player.uuid()),
        "research": key,
    });
    let topic = if let Some(item) = clicked_item {
        payload["item"] = item.into();
        "slimefun:player_pre_research"
    } else {
        "slimefun:research_unlock"
    };
    host.mod_action_cancelled(topic, &payload.to_string())
}

pub(crate) fn unlock(host: &mut dyn ServerHost, player: PlayerRef, research: &Research, free: bool) -> Option<String> {
    match begin(host, player, research, free, false, None) {
        Ok(Purchase::Started) => Some(format!("已解锁“{}”。", research_name(research.id))),
        Ok(_) => None,
        Err(message) => Some(message),
    }
}

const PENDING: &str = "slimefun:pending_research";
const SYNC_GUIDE_ISSUED: &str = "slimefun:sync_guide_issued";
pub(crate) const SYNC_PROFILE_REPLACED: &str = "slimefun:sync_profile_replaced";
const SYNC_RESEARCH_PROJECTION: &str = "slimefun:sync_research_projection";
const LOCAL_RESEARCH_PROJECTION: &str = "slimefun:local_research_projection";
pub(crate) const SKIP_LEGACY_IMPORT: &str = "slimefun:skip_legacy_research_import";
const UPDATE_ERROR: &str = "远古工艺无法更新你的研究数据。";

fn saved_data(data: &mut Compound) -> Option<&mut Compound> {
    let Tag::Compound(saved) = data
        .entry(PERSISTED.into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return None;
    };
    Some(saved)
}

fn mark_learned(data: &mut Compound, research: &Research) {
    data.insert(
        format!("slimefun:{}", research.id).as_str().into(),
        Tag::Byte(1),
    );
}

#[derive(Clone, Copy)]
pub(crate) enum BulkChange {
    UnlockAll,
    Clear,
}

pub(crate) fn bulk_change(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    change: BulkChange,
) -> Result<usize, &'static str> {
    if crate::player_sync::blocked(host, player.uuid()) {
        return Err(crate::player_sync::NOT_READY);
    }
    let mut data = player.persistent_data(host).ok_or(UPDATE_ERROR)?;
    let changed = apply_bulk_change(&mut data, change, |key| !action_cancelled(host, player, key, None))?;
    player.set_persistent_data(host, data).map_err(|_| UPDATE_ERROR)?;
    Ok(changed)
}

fn apply_bulk_change(
    data: &mut Compound,
    change: BulkChange,
    mut allow_grant: impl FnMut(&str) -> bool,
) -> Result<usize, &'static str> {
    let active = pending(data).map(|(id, _)| id);
    let saved = saved_data(data).ok_or(UPDATE_ERROR)?;
    let current = recipes::researches()
        .chain(guide::research_topics())
        .filter(|topic| !topic.id.is_empty() && policy::registered(topic.id))
        .map(|topic| topic.id);
    let mut changed = 0;
    match change {
        BulkChange::UnlockAll => {
            for id in current {
                let key = format!("slimefun:{id}");
                if saved.get(&key.as_str().into()) != Some(&Tag::Byte(1)) && allow_grant(&key) {
                    saved.insert(key.as_str().into(), Tag::Byte(1));
                    if active.as_deref() == Some(id) {
                        saved.remove(&PENDING.into());
                    }
                    changed += 1;
                }
            }
        }
        BulkChange::Clear => {
            if let Some(mut projection) = local_projection(saved)? {
                for (id, number) in crate::pm_profile::paper_researches() {
                    if policy::registered(id)
                        && let Some(consumed) = projection.get_mut(&number)
                    {
                        *consumed = true;
                    }
                }
                save_local_projection(saved, projection);
            }
            saved.remove(&PENDING.into());
            let legacy = include_str!("knowledge_researches.tsv")
                .lines()
                .filter_map(|row| row.split_once('\t').map(|(id, _)| id));
            for id in current.chain(legacy).filter(|id| policy::registered(id)) {
                let key = format!("slimefun:{id}");
                changed += usize::from(saved.remove(&key.as_str().into()) == Some(Tag::Byte(1)));
            }
            saved.insert(SKIP_LEGACY_IMPORT.into(), Tag::Byte(1));
        }
    }
    Ok(changed)
}

fn store_payment(data: &mut Compound, research: &Research, delayed: bool) -> Result<(), String> {
    if unlocked(data, research) {
        return Err(format!("已解锁“{}”。", research_name(research.id)));
    }
    let saved = saved_data(data).ok_or(UPDATE_ERROR)?;
    if saved.contains_key(&PENDING.into()) {
        return Err("请先完成当前研究。".into());
    }
    if delayed {
        saved.insert(
            PENDING.into(),
            Tag::compound([
                ("id", Tag::String(research.id.into())),
                ("step", Tag::Byte(0)),
            ]),
        );
    } else {
        mark_learned(saved, research);
    }
    Ok(())
}

/// Persist the purchased topic together with its experience cost. Delayed topics
/// remain locked until the last step replaces the record with the learned flag.
pub(crate) fn begin(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    research: &Research,
    free: bool,
    delayed: bool,
    clicked_item: Option<&str>,
) -> Result<Purchase, String> {
    if crate::player_sync::blocked(host, player.uuid()) {
        return Err(crate::player_sync::NOT_READY.into());
    }
    let mut data = player
        .persistent_data(host)
        .ok_or("远古工艺无法读取你的研究数据。")?;
    store_payment(&mut data, research, delayed)?;
    let key = format!("slimefun:{}", research.id);
    if clicked_item.is_some() && action_cancelled(host, player, &key, clicked_item) {
        return Ok(Purchase::GuideCancelled);
    }
    let experience = if free {
        None
    } else {
        let experience = player
            .experience(host)
            .ok_or("远古工艺无法读取你的经验。")?;
        let cost = policy::cost(research);
        if experience.level < cost {
            if clicked_item.is_some() {
                return Ok(Purchase::InsufficientExperience);
            }
            return Err(format!(
                "解锁“{}”需要 {} 级经验。",
                research_name(research.id), cost
            ));
        }
        Some(experience.level - cost)
    };
    host.transaction(|host, _| {
        if let Some(level) = experience
            && !player.set_experience_levels(host, level)
        {
            return Err(UPDATE_ERROR);
        }
        // Paper deducts experience before the ResearchUnlockEvent is dispatched.
        if action_cancelled(host, player, &key, None) {
            return Ok(Purchase::UnlockCancelled);
        }
        player.set_persistent_data(host, data).map_err(|_| UPDATE_ERROR)?;
        Ok(Purchase::Started)
    })
    .map_err(str::to_owned)
}

pub(crate) fn pending(data: &Compound) -> Option<(String, usize)> {
    let saved = data.get(&PERSISTED.into())?;
    let record = saved.get(PENDING)?;
    let (Tag::String(id), Tag::Byte(step)) = (record.get("id")?, record.get("step")?) else {
        return None;
    };
    Some((id.to_string_lossy(), (*step).try_into().ok()?))
}

/// Return false when the pending record is gone or has already advanced. A host
/// write failure is retryable and keeps the last durable step.
pub(crate) fn advance(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    research: &Research,
    step: usize,
    next: Option<i8>,
) -> Result<bool, ()> {
    if crate::player_sync::blocked(host, player.uuid()) {
        return Err(());
    }
    let mut data = player.persistent_data(host).ok_or(())?;
    if !advance_saved(&mut data, research, step, next) {
        return Ok(false);
    }
    player.set_persistent_data(host, data).map_err(|_| ())?;
    Ok(true)
}

fn advance_saved(data: &mut Compound, research: &Research, step: usize, next: Option<i8>) -> bool {
    let Some((id, saved_step)) = pending(data) else {
        return false;
    };
    if id != research.id || saved_step != step {
        return false;
    }
    let Some(saved) = saved_data(data) else {
        return false;
    };
    if let Some(next) = next {
        if let Some(Tag::Compound(record)) = saved.get_mut(&PENDING.into()) {
            record.insert("step".into(), Tag::Byte(next));
        }
    } else {
        saved.remove(&PENDING.into());
        mark_learned(saved, research);
    }
    true
}

/// Merge a settled donor's recognized research flags without sharing their
/// settings or pending study. A matching paid study is now complete.
pub(crate) fn learned_key(data: &Compound, key: &str) -> bool {
    matches!(data.get(&PERSISTED.into()), Some(Tag::Compound(saved))
        if saved.get(&key.into()) == Some(&Tag::Byte(1)))
}

// Run live grants individually. A listener can read every earlier successful grant on the
// target player, and veto one topic without suppressing the remaining topics.
pub(crate) fn grant_live(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    data: &mut Compound,
    key: &str,
) -> Result<bool, &'static str> {
    if crate::player_sync::blocked(host, player.uuid()) {
        return Err(crate::player_sync::NOT_READY);
    }
    let saved = saved_data(data).ok_or(UPDATE_ERROR)?;
    if saved.get(&key.into()) == Some(&Tag::Byte(1)) || action_cancelled(host, player, key, None) {
        return Ok(false);
    }
    grant_shared(data, std::iter::once(key))?;
    player.set_persistent_data(host, data.clone()).map_err(|_| UPDATE_ERROR)?;
    Ok(true)
}

pub(crate) fn grant_shared(
    data: &mut Compound,
    known: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<Vec<String>, &'static str> {
    let active = pending(data).map(|(id, _)| format!("slimefun:{id}"));
    let saved = saved_data(data).ok_or(UPDATE_ERROR)?;
    let mut learned = Vec::new();
    for key in known {
        let key = key.as_ref();
        if saved.get(&key.into()) != Some(&Tag::Byte(1)) {
            saved.insert(key.into(), Tag::Byte(1));
            learned.push(key.to_owned());
            if active.as_deref() == Some(key) {
                saved.remove(&PENDING.into());
            }
        }
    }
    Ok(learned)
}

fn read_legacy(host: &dyn ServerHost, uuid: &str) -> Result<Option<String>, &'static str> {
    let path = ConfigPath::new(&format!("research-import/{uuid}.txt"))
        .expect("a hexadecimal UUID is a valid import file name");
    match host.world_data_files().read(&path) {
        Ok(bytes) if bytes.len() <= 64 * 1024 => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "The saved Paper research archive is invalid."),
        Err(ConfigFileError::NotFound) => Ok(None),
        _ => Err("The saved Paper research archive is unreadable."),
    }
}

pub(crate) fn legacy_research_flags(
    host: &dyn ServerHost,
    uuid: u128,
    stored: &BTreeSet<String>,
) -> Result<Option<Vec<String>>, &'static str> {
    let consumed: Vec<_> = SHARED_NUMBER_FLAGS
        .iter()
        .filter_map(|(&number, key)| stored.contains(key).then_some(number))
        .collect();
    let owner = format!("{uuid:032x}");
    let mut flags = read_legacy(host, &owner)?
        .map(|text| {
            legacy_research_ids(&owner, &text, &consumed)
                .ok_or("The saved Paper research archive is invalid.")
        })
        .transpose()?;
    let synchronized = crate::pm_profile::with_archive(host, uuid, |mut profile| {
        for number in &consumed {
            profile.legacy_researches.remove(number);
        }
        Ok(profile.slimefun_researches())
    })
    .map_err(|_| "The saved Slimefun sync archive is invalid.")?;
    if let Some(synchronized) = synchronized {
        flags.get_or_insert_with(Vec::new).extend(synchronized);
    }
    Ok(flags)
}

pub(crate) const IMPORT_INCOMPLETE: &str =
    "Slimefun 旧档未能完整载入，暂时无法跨服。请重新登录后再试。";

/// No file and an unchanged merge are both successful. A failed read or write
/// must not let a subsequent capture interpret absent flags as a manual reset.
pub(crate) fn import_legacy(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    let uuid = format!("{:032x}", player.uuid());
    let Some(data) = player.persistent_data(host) else {
        return false;
    };
    if has_synchronized_replacement(&data) {
        return true;
    }
    let text = match read_legacy(host, &uuid) {
        Ok(Some(text)) => text,
        Ok(None) => return true,
        Err(_) => return false,
    };
    let Some(import) = parse_legacy_import(&uuid, &text) else {
        return false;
    };
    if let Some(merged) = merge_parsed_import(data, import) {
        let stored = player.set_persistent_data(host, merged).is_ok();
        crate::developer_commands::log(crate::developer_commands::PLAYER_PROFILE_DATA, || {
            format!("Imported Paper research for {uuid}: stored={stored}")
        });
        return stored;
    }
    true
}

pub(crate) fn import_synchronized_profile(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    let Some(data) = player.persistent_data(host) else {
        return false;
    };
    if has_synchronized_replacement(&data) {
        return true;
    }
    let merged = crate::pm_profile::with_archive(host, player.uuid(), |profile| {
        Ok(merge_sfp1(data, &profile))
    });
    match merged {
        Ok(Some(Some(data))) => {
            let stored = player.set_persistent_data(host, data).is_ok();
            crate::developer_commands::log(crate::developer_commands::PLAYER_PROFILE_DATA, || {
                format!(
                    "Imported synchronized profile for {:032x}: stored={stored}",
                    player.uuid()
                )
            });
            stored
        }
        Ok(_) => true,
        Err(error) => {
            let _ = player.tell(host, mod_api::Text::literal(error));
            false
        }
    }
}

fn merge_sfp1(data: Compound, profile: &crate::pm_profile::Profile<'_>) -> Option<Compound> {
    // An explicit stock key is independent of whether its old numeric alias
    // resolved. Never turn opaque extension keys into player settings.
    let keys = profile
        .researches
        .iter()
        .filter(|key| {
            key.strip_prefix("slimefun:")
                .is_some_and(|id| RESEARCH_IDS.contains(id))
        })
        .cloned()
        .collect();
    merge_local_profile(
        data,
        Some(profile.guide_issued),
        &keys,
        Some(&profile.legacy_researches),
    )
}

// Both offline files are immutable and may be read again on every login.
// A number remains pending until its first match, then stays consumed even
// when another alias is enabled later. Foreign IDs never enter player data.
fn local_projection(saved: &Compound) -> Result<Option<BTreeMap<i32, bool>>, &'static str> {
    let Some(tag) = saved.get(&LOCAL_RESEARCH_PROJECTION.into()) else {
        return Ok(None);
    };
    let Tag::Compound(entries) = tag else {
        return Err(UPDATE_ERROR);
    };
    if entries.len() > RESEARCH_NUMBERS.len() {
        return Err(UPDATE_ERROR);
    }
    let mut result = BTreeMap::new();
    for (key, state) in entries {
        let number = research_number(&key.to_string_lossy())
            .filter(|number| RESEARCH_NUMBERS.contains(number))
            .ok_or(UPDATE_ERROR)?;
        let consumed = match state {
            Tag::Byte(0) => false,
            Tag::Byte(1) => true,
            _ => return Err(UPDATE_ERROR),
        };
        result.insert(number, consumed);
    }
    Ok(Some(result))
}

fn save_local_projection(saved: &mut Compound, numbers: BTreeMap<i32, bool>) {
    let entries = numbers
        .into_iter()
        .map(|(number, consumed)| {
            (
                number.to_string().as_str().into(),
                Tag::Byte(i8::from(consumed)),
            )
        })
        .collect();
    saved.insert(LOCAL_RESEARCH_PROJECTION.into(), Tag::Compound(entries));
}

// Offline tomes can read true flags only. Mirror consumed numbers with
// multiple aliases so an offline donor grants exactly the aliases they learned.
// A singleton can never expand into another unlock and needs no extra flag.
pub(crate) static SHARED_NUMBER_FLAGS: LazyLock<BTreeMap<i32, String>> = LazyLock::new(|| {
    let mut seen = BTreeSet::new();
    crate::pm_profile::paper_researches()
        .filter(|&(_, number)| !seen.insert(number))
        .map(|(_, number)| (number, format!("slimefun:consumed_legacy_{number}")))
        .collect()
});

fn merge_local_profile(
    mut data: Compound,
    guide_issued: Option<bool>,
    researches: &BTreeSet<String>,
    numbers: Option<&BTreeSet<i32>>,
) -> Option<Compound> {
    if has_synchronized_replacement(&data) {
        return None;
    }
    let saved = saved_data(&mut data)?;
    let skip = saved.get(&SKIP_LEGACY_IMPORT.into()) == Some(&Tag::Byte(1));
    // Legacy v1/v2 lists carry no guide state. An explicit false in SFP1
    // requests onSyncLoaded even for a returning player with an existing .dat.
    // Never let the same offline snapshot undo a completed initialization.
    let mut changed = match guide_issued {
        Some(true) => saved.insert(SYNC_GUIDE_ISSUED.into(), Tag::Byte(1)) != Some(Tag::Byte(1)),
        Some(false) if !saved.contains_key(&SYNC_GUIDE_ISSUED.into()) => {
            saved.insert(SYNC_GUIDE_ISSUED.into(), Tag::Byte(0));
            true
        }
        _ => false,
    };
    let mut aliases = Vec::new();
    if let Some(numbers) = numbers {
        let previous = local_projection(saved).ok()?;
        let mut projection = previous.clone().unwrap_or_default();
        if !skip {
            for &number in numbers.intersection(&RESEARCH_NUMBERS) {
                projection.entry(number).or_insert(false);
            }
            // Check against the previous login for every alias. Multiple
            // registered topics may share a number on the first match.
            for (id, number) in crate::pm_profile::paper_researches() {
                if numbers.contains(&number)
                    && !previous
                        .as_ref()
                        .is_some_and(|p| p.get(&number) == Some(&true))
                    && policy::registered(id)
                {
                    aliases.push(format!("slimefun:{id}"));
                    projection.insert(number, true);
                }
            }
        }
        // Backfill the offline flags even when an older projection is unchanged.
        for (number, key) in SHARED_NUMBER_FLAGS.iter() {
            if projection.get(number) == Some(&true) {
                changed |= saved.insert(key.as_str().into(), Tag::Byte(1)) != Some(Tag::Byte(1));
            } else {
                changed |= saved.remove(&key.as_str().into()).is_some();
            }
        }
        // A pre-upgrade reset has no projection. Keep the live flags
        // authoritative, even when the archived topic is disabled now.
        if Some(&projection) != previous.as_ref() {
            save_local_projection(saved, projection);
            changed = true;
        }
    }
    if !skip {
        changed |= grant_shared(&mut data, researches.iter().chain(&aliases))
            .is_ok_and(|learned| !learned.is_empty());
    }
    changed.then_some(data)
}

fn has_synchronized_replacement(data: &Compound) -> bool {
    data.get(&PERSISTED.into())
        .and_then(|saved| saved.get(SYNC_PROFILE_REPLACED))
        == Some(&Tag::Byte(1))
}

pub(crate) fn sync_guide_already_issued(host: &dyn Host, player: PlayerRef) -> bool {
    player.persistent_data(host).is_some_and(|data| {
        data.get(&PERSISTED.into())
            .and_then(|saved| saved.get(SYNC_GUIDE_ISSUED))
            == Some(&Tag::Byte(1))
    })
}

pub(crate) fn transferred_guide_managed(host: &dyn Host, player: PlayerRef) -> bool {
    player
        .persistent_data(host)
        .as_ref()
        .is_some_and(has_synchronized_replacement)
}

/// Mark the first network guide initialization on the candidate player data.
/// The caller publishes this with any inventory change in a single transaction.
pub(crate) fn mark_transferred_guide_initialized(data: &mut Compound) -> bool {
    // The offline SFP1 import shares the guide transaction, never the
    // committed transfer marker used for strict admission.
    let pending = data
        .get(&PERSISTED.into())
        .and_then(|saved| saved.get(SYNC_GUIDE_ISSUED))
        == Some(&Tag::Byte(0));
    (has_synchronized_replacement(data) || pending)
        && saved_data(data).is_some_and(|saved| {
            saved.insert(SYNC_GUIDE_ISSUED.into(), Tag::Byte(1)) != Some(Tag::Byte(1))
        })
}

pub(crate) fn stage_replacement(
    base: &Compound,
    known: &BTreeSet<String>,
    guide_issued: bool,
) -> Result<Compound, &'static str> {
    let mut replacement = base.clone();
    let saved = saved_data(&mut replacement).ok_or(UPDATE_ERROR)?;
    // Paper separates opaque values at load time. Keep that decision with
    // this generation, even across a restart or a research config reload.
    let mut projection = Compound::new();
    for (id, _) in crate::pm_profile::paper_researches() {
        let key = format!("slimefun:{id}");
        if known.contains(&key) {
            saved.insert(key.as_str().into(), Tag::Byte(1));
            // Disabled topics project explicit keys but never claim an old number.
            projection.insert(id.into(), Tag::Byte(i8::from(policy::registered(id))));
        } else {
            saved.remove(&key.as_str().into());
        }
    }
    // An empty projection supersedes the previous generation, too.
    saved.insert(SYNC_RESEARCH_PROJECTION.into(), Tag::Compound(projection));
    saved.remove(&LOCAL_RESEARCH_PROJECTION.into());
    for key in SHARED_NUMBER_FLAGS.values() {
        saved.remove(&key.as_str().into());
    }
    saved.remove(&PENDING.into());
    // The coordinator publishes these flags with the authoritative replacement.
    // A local import must not restore research or guide state from an older archive.
    saved.insert(SYNC_PROFILE_REPLACED.into(), Tag::Byte(1));
    saved.insert(SKIP_LEGACY_IMPORT.into(), Tag::Byte(1));
    if guide_issued {
        saved.insert(SYNC_GUIDE_ISSUED.into(), Tag::Byte(1));
    } else {
        saved.remove(&SYNC_GUIDE_ISSUED.into());
    }
    Ok(replacement)
}

/// SFP1 carries unlocks, not a study in progress. An unreadable record
/// can still represent a payment, so check for the key before decoding it.
pub(crate) fn transferable_entries(
    entries: Option<&Tag>,
) -> Result<Option<&Compound>, &'static str> {
    let saved = match entries {
        Some(Tag::Compound(saved)) => Some(saved),
        Some(_) => return Err(UPDATE_ERROR),
        None => None,
    };
    if saved.is_some_and(|saved| saved.contains_key(&PENDING.into())) {
        return Err("正在进行已付费的研究，暂时无法同步档案。");
    }
    Ok(saved)
}

pub(crate) fn update_capture(
    data: &Compound,
    profile: &mut crate::pm_profile::Profile<'_>,
) -> Result<(), &'static str> {
    let saved = transferable_entries(data.get(&PERSISTED.into()))?;
    let projection = match saved.and_then(|saved| saved.get(&SYNC_RESEARCH_PROJECTION.into())) {
        Some(Tag::Compound(entries)) if has_synchronized_replacement(data) => Some(entries),
        Some(_) => return Err(UPDATE_ERROR),
        None => None,
    };
    let local = if has_synchronized_replacement(data) {
        None
    } else {
        saved.map(local_projection).transpose()?.flatten()
    };

    // The prepared caller has already completed `onSyncLoaded` (which records
    // the first guide initialization even when the guide gift is disabled).
    profile.guide_issued = true;
    for (id, legacy) in crate::pm_profile::paper_researches() {
        let key = format!("slimefun:{id}");
        let (projected_key, resolved_number) = match (projection, &local) {
            (Some(entries), _) => match entries.get(&id.into()) {
                Some(Tag::Byte(1)) => (true, true),
                Some(Tag::Byte(0)) => (true, false),
                None => (false, false),
                _ => return Err(UPDATE_ERROR),
            },
            // Live flags own stock keys. Do not re-resolve an imported number
            // against a different registry after an online config reload.
            (None, Some(numbers)) => (true, numbers.get(&legacy) != Some(&false)),
            // Preserve the old registry rule for saves without a projection.
            (None, None) => {
                let registered = policy::registered(id);
                (registered, registered)
            }
        };
        if resolved_number {
            profile.legacy_researches.remove(&legacy);
        }
        if saved.is_some_and(|saved| saved.get(&key.as_str().into()) == Some(&Tag::Byte(1))) {
            profile.researches.insert(key);
        } else if projected_key {
            profile.researches.remove(&key);
        }
    }
    Ok(())
}

fn legacy_research_ids(uuid: &str, text: &str, consumed: &[i32]) -> Option<Vec<String>> {
    let mut import = parse_legacy_import(uuid, text)?;
    for number in consumed {
        import.numbers.remove(number);
    }
    for (id, legacy) in crate::pm_profile::paper_researches() {
        if import.numbers.contains(&legacy) && policy::registered(id) {
            import.keys.push(format!("slimefun:{id}"));
        }
    }
    Some(import.keys)
}

// Explicit Paper keys survive disabled topics. Only these keys can ever
// become PlayerPersisted flags, including when consuming a normalized PM file.
static RESEARCH_IDS: LazyLock<BTreeSet<&'static str>> = LazyLock::new(|| {
    crate::pm_profile::paper_researches()
        .map(|(id, _)| id)
        .chain(recipes::researches().map(|topic| topic.id))
        .chain(guide::research_topics().map(|topic| topic.id))
        .filter(|id| !id.is_empty())
        .collect()
});

static RESEARCH_NUMBERS: LazyLock<BTreeSet<i32>> = LazyLock::new(|| {
    crate::pm_profile::paper_researches().map(|(_, number)| number).collect()
});

const NORMALIZED_PM: &str = "slimefun-research-import-v4";

#[derive(Default)]
struct LegacyImport {
    guide_issued: Option<bool>,
    keys: Vec<String>,
    numbers: BTreeSet<i32>,
    opaque_keys: BTreeSet<String>,
    opaque_ids: BTreeSet<i32>,
}

fn research_number(number: &str) -> Option<i32> {
    let id = number.parse::<i32>().ok()?;
    (id.to_string() == number).then_some(id)
}

fn parse_legacy_import(uuid: &str, text: &str) -> Option<LegacyImport> {
    let mut lines = text.lines();
    let version = lines.next()?;
    if lines.next()? != uuid {
        return None;
    }
    let (has_numbers, guide_issued) = match version {
        "slimefun-research-import-v1" => (false, None),
        "slimefun-research-import-v2" => (true, None),
        "slimefun-research-import-v3" | NORMALIZED_PM => {
            let issued = match lines.next()? {
                "pm-guide-issued=true" => Some(true),
                "pm-guide-issued=false" => Some(false),
                "pm-guide-issued=unknown" if version == NORMALIZED_PM => None,
                _ => return None,
            };
            (true, issued)
        }
        _ => return None,
    };
    let mut import = LegacyImport { guide_issued, ..LegacyImport::default() };
    let mut numbers = BTreeSet::new();
    for line in lines {
        if version == NORMALIZED_PM && let Some(key) = line.strip_prefix("pm-key=") {
            if !crate::pm_profile::valid_research_key(key)
                || key.strip_prefix("slimefun:").is_some_and(|id| RESEARCH_IDS.contains(id))
                || !import.opaque_keys.insert(key.to_owned())
            {
                return None;
            }
        } else if version == NORMALIZED_PM && let Some(number) = line.strip_prefix("pm-id=") {
            let id = research_number(number)?;
            if RESEARCH_NUMBERS.contains(&id) || !import.opaque_ids.insert(id) {
                return None;
            }
        } else if has_numbers && let Some(number) = line.strip_prefix("legacy:") {
            let id = research_number(number)?;
            if version == NORMALIZED_PM && !RESEARCH_NUMBERS.contains(&id) {
                return None;
            }
            numbers.insert(id);
        } else {
            let id = Identifier::parse(line).ok()?;
            if id.namespace() != "slimefun" || !line.starts_with("slimefun:") {
                return None;
            }
            if RESEARCH_IDS.contains(id.path()) {
                import.keys.push(line.to_owned());
            } else if version == NORMALIZED_PM {
                return None;
            }
        }
    }
    if import.opaque_keys.len() > crate::pm_profile::MAX_RESEARCHES
        || import.opaque_ids.len() > crate::pm_profile::MAX_RESEARCHES
    {
        return None;
    }
    import.numbers = numbers.intersection(&RESEARCH_NUMBERS).copied().collect();
    Some(import)
}

// Only used before the first committed generation. Never replay known unlocks
// here: the player may already have lost them to a reset or a profile edit.
pub(crate) fn include_archived_unknowns(
    host: &dyn ServerHost,
    owner: u128,
    data: &Compound,
    profile: &mut crate::pm_profile::Profile<'_>,
) -> Result<(), &'static str> {
    if has_synchronized_replacement(data) {
        return Ok(());
    }
    let uuid = format!("{owner:032x}");
    if let Some(text) = read_legacy(host, &uuid)?
        && matches!(
            text.lines().next(),
            Some("slimefun-research-import-v2" | "slimefun-research-import-v3" | NORMALIZED_PM)
        )
    {
        include_import_unknowns(&uuid, &text, data, profile)?;
    }
    Ok(())
}

fn include_import_unknowns(
    uuid: &str,
    text: &str,
    data: &Compound,
    profile: &mut crate::pm_profile::Profile<'_>,
) -> Result<(), &'static str> {
    let import = parse_legacy_import(uuid, text)
        .ok_or("The saved Paper research archive is invalid.")?;
    profile.researches.extend(import.opaque_keys);
    profile.legacy_researches.extend(import.opaque_ids);
    // Only include numbers from the source file. update_capture removes
    // those already consumed, using the same rule as for a raw SFP1.
    if !learned_key(data, SKIP_LEGACY_IMPORT)
        || data
            .get(&PERSISTED.into())
            .is_some_and(|tag| tag.get(LOCAL_RESEARCH_PROJECTION).is_some())
    {
        profile.legacy_researches.extend(import.numbers);
    }
    Ok(())
}

#[cfg(test)]
fn merge_import(data: Compound, uuid: &str, text: &str) -> Option<Compound> {
    merge_parsed_import(data, parse_legacy_import(uuid, text)?)
}

fn merge_parsed_import(data: Compound, import: LegacyImport) -> Option<Compound> {
    // Use the same owner-local merge as SFP1. A manual research reset leaves
    // guide initialization intact, while a committed transfer owns both.
    merge_local_profile(
        data,
        import.guide_issued,
        &import.keys.into_iter().collect(),
        (!import.numbers.is_empty()).then_some(&import.numbers),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::LUMPS;

    const ID: &str = "00000000000000000000000000000001";

    #[test]
    fn synchronized_research_does_not_regrant_manually_cleared_research_or_a_guide() {
        let flags = BTreeSet::from(["slimefun:lumps".to_owned()]);
        let imported = merge_local_profile(Compound::new(), Some(true), &flags, None).unwrap();
        assert!(unlocked(&imported, &LUMPS));
        assert!(merge_local_profile(imported.clone(), Some(true), &flags, None).is_none());

        let mut cleared = imported;
        apply_bulk_change(&mut cleared, BulkChange::Clear, |_| true).unwrap();
        assert!(!unlocked(&cleared, &LUMPS));
        assert_eq!(
            cleared
                .get(&PERSISTED.into())
                .unwrap()
                .get(SYNC_GUIDE_ISSUED),
            Some(&Tag::Byte(1))
        );
        assert!(merge_local_profile(cleared, Some(true), &flags, None).is_none());
    }

    #[test]
    fn bulk_research_changes_preserve_preferences_and_do_not_resume_a_cancelled_study() {
        let mut data = Compound::new();
        store_payment(&mut data, &LUMPS, true).unwrap();
        let unrelated = "slimefun:research_fireworks";
        saved_data(&mut data).unwrap().insert(unrelated.into(), Tag::Byte(1));
        assert!(apply_bulk_change(&mut data, BulkChange::UnlockAll, |key| key != "slimefun:lumps").unwrap() > 200);
        assert_eq!(pending(&data), Some((LUMPS.id.to_owned(), 0)));
        assert!(!unlocked(&data, &LUMPS));
        assert_eq!(apply_bulk_change(&mut data, BulkChange::UnlockAll, |_| true), Ok(1));
        assert_eq!(apply_bulk_change(&mut data, BulkChange::UnlockAll, |_| true), Ok(0));
        assert!(unlocked(&data, &LUMPS));
        assert!(pending(&data).is_none());
        assert!(apply_bulk_change(&mut data, BulkChange::Clear, |_| true).unwrap() > 200);
        assert!(!unlocked(&data, &LUMPS));
        assert!(pending(&data).is_none());
        let saved = data.get(&PERSISTED.into()).unwrap();
        assert_eq!(saved.get(unrelated), Some(&Tag::Byte(1)));
        assert_eq!(saved.get(SKIP_LEGACY_IMPORT), Some(&Tag::Byte(1)));
    }
    const IMPORT: &str = concat!(
        "slimefun-research-import-v1\n",
        "00000000000000000000000000000001\n",
        "slimefun:lumps\n"
    );

    #[test]
    fn legacy_import_merges_without_erasing_other_data() {
        let old = Compound::from([(
            PERSISTED.into(),
            Tag::compound([("other:flag", Tag::Byte(1))]),
        )]);
        let merged = merge_import(old, ID, IMPORT).unwrap();
        assert!(unlocked(&merged, &LUMPS));
        assert_eq!(
            merged.get(&PERSISTED.into()).unwrap().get("other:flag"),
            Some(&Tag::Byte(1))
        );
        assert!(merge_import(merged, ID, IMPORT).is_none());
    }

    #[test]
    fn steel_plating_accepts_legacy_number_and_named_research_without_a_second_payment() {
        let mut topics =
            guide::available_researches(crate::ticker_policy::Tickers::current(), None)
                .filter(|topic| topic.id == "steel_plate");
        let plate = topics.next().unwrap();
        assert_eq!((plate.name, plate.cost), ("Steel Plating", 14));
        assert!(topics.next().is_none());
        for source in ["legacy:22", "slimefun:steel_plate"] {
            let import = format!("slimefun-research-import-v2\n{ID}\n{source}\n");
            let mut data = Compound::new();
            let flags = saved_data(&mut data).unwrap();
            flags.insert("slimefun:steel".into(), Tag::Byte(1));
            flags.insert("other:keep".into(), Tag::Int(42));
            assert!(!unlocked(&data, plate));
            let merged = merge_import(data, ID, &import).unwrap();
            assert!(unlocked(&merged, plate));
            assert!(learned_key(&merged, "slimefun:steel_plate"));
            assert!(learned_key(&merged, "slimefun:steel"));
            assert_eq!(
                merged.get(&PERSISTED.into()).unwrap().get("other:keep"),
                Some(&Tag::Int(42))
            );
            assert!(merge_import(merged.clone(), ID, &import).is_none());
            let mut copy = merged.clone();
            assert!(store_payment(&mut copy, plate, false).is_err());
            assert_eq!(copy, merged);
        }
    }

    #[test]
    fn legacy_import_only_grants_research_even_when_settings_are_mixed_in() {
        let language = Tag::String("zh-CN".into());
        let mut original = Compound::new();
        let saved = saved_data(&mut original).unwrap();
        saved.insert("slimefun:language".into(), language.clone());
        saved.insert("slimefun:research_fireworks".into(), Tag::Byte(0));
        for (version, meta) in [(1, ""), (2, "legacy:0\n"), (3, "pm-guide-issued=true\n")] {
            let text = format!(
                "slimefun-research-import-v{version}\n{ID}\n{meta}slimefun:lumps\n\
                 slimefun:language\nslimefun:research_fireworks\n{PENDING}\n{SKIP_LEGACY_IMPORT}\n\
                 {SYNC_GUIDE_ISSUED}\n{SYNC_PROFILE_REPLACED}\nslimefun:future_topic\n"
            );
            let imported = merge_import(original.clone(), ID, &text).unwrap();
            let saved = imported.get(&PERSISTED.into()).unwrap();
            assert_eq!(saved.get("slimefun:language"), Some(&language));
            assert_eq!(
                saved.get("slimefun:research_fireworks"),
                Some(&Tag::Byte(0))
            );
            for key in [
                PENDING,
                SKIP_LEGACY_IMPORT,
                SYNC_PROFILE_REPLACED,
                "slimefun:future_topic",
            ] {
                assert!(saved.get(key).is_none(), "{key}");
            }
            assert_eq!(learned_key(&imported, SYNC_GUIDE_ISSUED), version == 3);
            assert!(unlocked(&imported, &LUMPS));
            assert_eq!(
                learned_key(&imported, "slimefun:walking_sticks"),
                version == 2
            );
            assert!(merge_import(imported, ID, &text).is_none());
        }
    }

    #[test]
    fn an_unissued_sfp1_guide_initializes_once_for_a_returning_player() {
        use crate::pm_profile::Profile;

        let bytes = Profile::default().encode(1).unwrap();
        let profile = Profile::decode(1, &bytes).unwrap();
        check_unissued_guide(|data| merge_sfp1(data, &profile));
    }

    #[test]
    fn an_unissued_normalized_guide_initializes_once_for_a_returning_player() {
        let archive = format!("slimefun-research-import-v3\n{ID}\npm-guide-issued=false\n");
        check_unissued_guide(|data| merge_import(data, ID, &archive));
        assert!(legacy_research_ids(ID, &archive, &[]).unwrap().is_empty());
        assert!(merge_import(Compound::new(), "different", &archive).is_none());
        let replacement = stage_replacement(&Compound::new(), &BTreeSet::new(), false).unwrap();
        assert!(merge_import(replacement, ID, &archive).is_none());
        let mixed = format!("{archive}slimefun:lumps\nlegacy:269\n");
        let mut imported = merge_import(Compound::new(), ID, &mixed).unwrap();
        assert!(unlocked(&imported, &LUMPS));
        assert!(mark_transferred_guide_initialized(&mut imported));
        assert!(merge_import(imported, ID, &mixed).is_none());
    }

    fn check_unissued_guide(merge: impl Fn(Compound) -> Option<Compound>) {
        use mod_api::testing::FakeHost;

        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut host = FakeHost::new();
        host.registries
            .resolve_items([Identifier::parse("minecraft:enchanted_book").unwrap()])
            .unwrap();
        host.players.join(1, 1, host.level.level());
        let player = (&host as &dyn Host).player(1).unwrap();
        let guide = guide::Guide::default();
        // A player with a previous .dat has no first-join callback. A plain
        // research list must not opt that player into the PM-Sync lifecycle.
        let mut old = merge_import(Compound::new(), ID, IMPORT).unwrap();
        assert!(!mark_transferred_guide_initialized(&mut old));
        let data = merge(old).expect("empty profiles still record guide initialization");
        assert!(merge(data.clone()).is_none());
        // A guide already issued by another snapshot takes precedence even
        // if its research list is empty and the two files arrive in reverse.
        let issued = format!("slimefun-research-import-v3\n{ID}\npm-guide-issued=true\n");
        let marked = merge_import(data.clone(), ID, &issued).unwrap();
        assert!(learned_key(&marked, SYNC_GUIDE_ISSUED));
        assert!(merge(marked).is_none());
        player.set_persistent_data(&mut host, data).unwrap();
        assert!(!transferred_guide_managed(&host, player));
        assert!(!sync_guide_already_issued(&host, player));
        host.frozen_player_handovers.insert(1, 17);
        assert!(
            guide
                .initialize_transferred_guide(&mut host, player)
                .is_err()
        );
        assert!(host.players.get(1).unwrap().slots.is_empty());
        assert!(!sync_guide_already_issued(&host, player));
        host.frozen_player_handovers.remove(&1);
        guide
            .initialize_transferred_guide(&mut host, player)
            .unwrap();
        assert!(sync_guide_already_issued(&host, player));
        let saved = player.persistent_data(&host).unwrap();
        assert!(unlocked(&saved, &LUMPS));
        assert!(merge(saved).is_none());
        guide
            .initialize_transferred_guide(&mut host, player)
            .unwrap();
        let slots = &host.players.get(1).unwrap().slots;
        assert_eq!(slots.len(), 1);
        assert!(guide::is_guide_book(&host, &slots[&0]));
        assert_eq!(slots[&0].count(), 1);
    }

    #[test]
    fn normalized_guide_state_is_owner_bound_and_never_a_research_unlock() {
        let header = format!("slimefun-research-import-v3\n{ID}\n");
        let guide = format!("{header}pm-guide-issued=true\n");
        let mixed = format!("{guide}slimefun:lumps\nlegacy:269\n");
        assert!(legacy_research_ids(ID, &guide, &[]).unwrap().is_empty());
        assert_eq!(
            legacy_research_ids(ID, &mixed, &[]),
            legacy_research_ids(
                ID,
                &format!("slimefun-research-import-v2\n{ID}\nslimefun:lumps\nlegacy:269\n"),
                &[],
            )
        );
        let imported = merge_import(Compound::new(), ID, &guide).unwrap();
        assert!(learned_key(&imported, SYNC_GUIDE_ISSUED));
        assert!(!unlocked(&imported, &LUMPS));
        assert!(merge_import(imported.clone(), ID, &guide).is_none());
        let mut granted = merge_import(imported, ID, &mixed).unwrap();
        assert!(unlocked(&granted, &LUMPS));
        apply_bulk_change(&mut granted, BulkChange::Clear, |_| true).unwrap();
        assert!(merge_import(granted.clone(), ID, &mixed).is_none());
        let replaced = stage_replacement(&granted, &BTreeSet::new(), false).unwrap();
        assert!(merge_import(replaced, ID, &mixed).is_none());
        assert!(merge_import(Compound::new(), "different", &guide).is_none());
        assert!(merge_import(Compound::new(), ID, &header).is_none());
        assert!(
            merge_import(Compound::new(), ID, &format!("{header}pm-guide-issued=1\n")).is_none()
        );
        assert!(
            merge_import(
                Compound::new(),
                ID,
                &format!("{guide}pm-guide-issued=true\n")
            )
            .is_none()
        );
    }

    #[test]
    fn normalized_pm_unknown_research_round_trips_without_granting_flags() {
        use crate::pm_profile::Profile;
        let archive = format!(
            "{NORMALIZED_PM}\n{ID}\npm-guide-issued=unknown\nslimefun:lumps\n\
             pm-key=addon:research\npm-key={SYNC_PROFILE_REPLACED}\npm-key={PENDING}\n\
             pm-id=-2147483648\npm-id=2147483647\n"
        );
        assert_eq!(
            legacy_research_ids(ID, &archive, &[]).unwrap(),
            ["slimefun:lumps"]
        );
        let mut data = merge_import(Compound::new(), ID, &archive).unwrap();
        assert!(unlocked(&data, &LUMPS));
        assert_eq!(
            data.get(&PERSISTED.into()),
            Some(&Tag::compound([("slimefun:lumps", Tag::Byte(1))]))
        );

        apply_bulk_change(&mut data, BulkChange::Clear, |_| true).unwrap();
        assert!(merge_import(data.clone(), ID, &archive).is_none());
        let mut profile = Profile::default();
        include_import_unknowns(ID, &archive, &data, &mut profile).unwrap();
        update_capture(&data, &mut profile).unwrap();
        let bytes = profile.encode(1).unwrap();
        let received = Profile::decode(1, &bytes).unwrap();
        assert_eq!(
            received.researches,
            BTreeSet::from(["addon:research".into(), SYNC_PROFILE_REPLACED.into(), PENDING.into()])
        );
        assert_eq!(received.legacy_researches, BTreeSet::from([i32::MIN, i32::MAX]));
        assert!(received.slimefun_researches().is_empty());
        let replacement = stage_replacement(&data, &received.slimefun_researches(), true).unwrap();
        assert!(merge_import(replacement.clone(), ID, &archive).is_none());
        assert!(!unlocked(&replacement, &LUMPS));
        let saved = replacement.get(&PERSISTED.into()).unwrap();
        assert!(saved.get("addon:research").is_none());
        assert!(saved.get(PENDING).is_none());
        // A transferred profile must not consult a local archive on retry.
        let mut current = Profile::default();
        include_archived_unknowns(&mod_api::testing::FakeHost::new(), 1, &replacement, &mut current)
            .unwrap();
        assert!(current.researches.is_empty() && current.legacy_researches.is_empty());
    }

    fn stage_profile(base: &Compound, profile: &crate::pm_profile::Profile<'_>) -> Compound {
        crate::pm_profile::stage_apply(
            &mod_api::testing::FakeHost::new(),
            1,
            base,
            &profile.encode(1).unwrap(),
        )
        .unwrap()
        .player_data
    }

    #[test]
    fn old_replacements_use_the_registry_but_invalid_projections_block_export() {
        let mut profile = crate::pm_profile::Profile {
            researches: BTreeSet::from(["slimefun:lumps".into(), "addon:opaque".into()]),
            legacy_researches: BTreeSet::from([8, -72]),
            ..Default::default()
        };
        let mut old = Compound::new();
        let saved = saved_data(&mut old).unwrap();
        saved.insert(SYNC_PROFILE_REPLACED.into(), Tag::Byte(1));
        saved.insert(SKIP_LEGACY_IMPORT.into(), Tag::Byte(1));
        update_capture(&old, &mut profile).unwrap();
        assert_eq!(profile.researches, BTreeSet::from(["addon:opaque".into()]));
        assert_eq!(profile.legacy_researches, BTreeSet::from([-72]));
        saved_data(&mut old)
            .unwrap()
            .insert(SYNC_RESEARCH_PROJECTION.into(), Tag::Byte(1));
        assert_eq!(update_capture(&old, &mut profile), Err(UPDATE_ERROR));
    }

    #[test]
    fn reset_before_disabling_a_topic_does_not_replay_its_key_or_alias() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let mut profile = Profile {
            researches: BTreeSet::from(["slimefun:lumps".into(), "addon:opaque".into()]),
            legacy_researches: BTreeSet::from([8, 173, -72]),
            ..Default::default()
        };
        let mut data = stage_profile(&Compound::new(), &profile);
        assert_eq!(apply_bulk_change(&mut data, BulkChange::Clear, |_| true), Ok(3));
        grant_shared(&mut data, ["slimefun:walking_sticks"]).unwrap();
        let disabled = toml::Value::Table(
            "slimefun.lumps.enabled = false\nslimefun.coal_generator.enabled = false\n\
             slimefun.bio_reactor.enabled = false"
                .parse()
                .unwrap(),
        );
        policy::configure(Some(&disabled));
        update_capture(&data, &mut profile).unwrap();
        assert_eq!(profile.legacy_researches, BTreeSet::from([-72]));
        assert_eq!(
            profile.researches,
            BTreeSet::from(["addon:opaque".into(), "slimefun:walking_sticks".into()])
        );
        policy::configure(None);
        let next = stage_profile(&data, &profile);
        assert!(!learned_key(&next, "slimefun:lumps"));
        assert!(learned_key(&next, "slimefun:walking_sticks"));
    }

    #[test]
    fn a_new_generation_keeps_unresolved_numbers_across_reenable() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let mut profile = Profile {
            legacy_researches: BTreeSet::from([8, 173]),
            ..Default::default()
        };
        let previous = stage_profile(&Compound::new(), &profile);
        assert!(learned_key(&previous, "slimefun:lumps"));
        let disabled = toml::Value::Table(
            "slimefun.lumps.enabled = false\nslimefun.coal_generator.enabled = false"
                .parse()
                .unwrap(),
        );
        policy::configure(Some(&disabled));
        let data = stage_profile(&previous, &profile);
        assert!(!learned_key(&data, "slimefun:lumps"));
        assert!(!learned_key(&data, "slimefun:coal_generator"));
        assert!(learned_key(&data, "slimefun:bio_reactor"));
        policy::configure(None);
        update_capture(&data, &mut profile).unwrap();
        assert_eq!(profile.legacy_researches, BTreeSet::from([8]));
        assert_eq!(profile.researches, BTreeSet::from(["slimefun:bio_reactor".into()]));
        let next = stage_profile(&data, &profile);
        assert!(learned_key(&next, "slimefun:lumps"));
        assert!(!learned_key(&next, "slimefun:coal_generator"));

        // Even a completely empty projection must replace prior registrations.
        policy::configure(Some(&disabled));
        profile.researches.clear();
        let empty = stage_profile(&next, &profile);
        policy::configure(None);
        update_capture(&empty, &mut profile).unwrap();
        assert_eq!(profile.legacy_researches, BTreeSet::from([8]));
        assert!(profile.researches.is_empty());

        // A disabled topic's explicit key and its unresolved number are independent.
        policy::configure(Some(&disabled));
        profile.researches.insert("slimefun:lumps".into());
        let explicit = stage_profile(&empty, &profile);
        assert!(learned_key(&explicit, "slimefun:lumps"));
        policy::configure(None);
        update_capture(&explicit, &mut profile).unwrap();
        assert_eq!(profile.legacy_researches, BTreeSet::from([8]));
        assert_eq!(profile.researches, BTreeSet::from(["slimefun:lumps".into()]));
    }

    #[test]
    fn first_transfer_keeps_unresolved_numbers_until_a_backend_can_register_them() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let disabled = toml::Value::Table(
            "slimefun.lumps.enabled = false\nslimefun.coal_generator.enabled = false"
                .parse()
                .unwrap(),
        );
        for (version, metadata) in [
            (2, ""),
            (3, "pm-guide-issued=true\n"),
            (4, "pm-guide-issued=false\npm-id=99999\n"),
        ] {
            policy::configure(Some(&disabled));
            let archive = format!(
                "slimefun-research-import-v{version}\n{ID}\n{metadata}legacy:8\nlegacy:173\n"
            );
            let data = merge_import(Compound::new(), ID, &archive).unwrap();
            assert!(!learned_key(&data, "slimefun:lumps"));
            assert!(!learned_key(&data, "slimefun:coal_generator"));
            assert!(learned_key(&data, "slimefun:bio_reactor"));
            let mut outgoing = Profile::default();
            include_import_unknowns(ID, &archive, &data, &mut outgoing).unwrap();
            update_capture(&data, &mut outgoing).unwrap();
            let bytes = outgoing.encode(1).unwrap();
            let transferred = Profile::decode(1, &bytes).unwrap();
            assert!(transferred.legacy_researches.contains(&8), "v{version}");
            assert!(!transferred.legacy_researches.contains(&173));
            assert_eq!(transferred.legacy_researches.contains(&99999), version == 4);
            assert_eq!(
                transferred.slimefun_researches(),
                BTreeSet::from(["slimefun:bio_reactor".into()])
            );
            policy::configure(None);
            let restored = transferred.slimefun_researches();
            assert_eq!(
                restored,
                BTreeSet::from(["slimefun:bio_reactor".into(), "slimefun:lumps".into()])
            );
            let received = stage_replacement(&Compound::new(), &restored, true).unwrap();
            let mut next = transferred.clone();
            update_capture(&received, &mut next).unwrap();
            assert!(!next.legacy_researches.contains(&8));
            assert!(next.researches.contains("slimefun:lumps"));
            assert!(!next.researches.contains("slimefun:coal_generator"));

            let mut cleared = merge_import(Compound::new(), ID, &archive).unwrap();
            apply_bulk_change(&mut cleared, BulkChange::Clear, |_| true).unwrap();
            policy::configure(Some(&disabled));
            let mut outgoing = Profile::default();
            include_import_unknowns(ID, &archive, &cleared, &mut outgoing).unwrap();
            update_capture(&cleared, &mut outgoing).unwrap();
            policy::configure(None);
            assert!(outgoing.slimefun_researches().is_empty());
            assert_eq!(outgoing.legacy_researches.contains(&99999), version == 4);
        }
    }

    #[test]
    fn normalized_pm_import_rejects_invalid_or_ambiguous_opaque_data() {
        let header = format!("{NORMALIZED_PM}\n{ID}\npm-guide-issued=false\nslimefun:lumps\n");
        for row in [
            "pm-key=slimefun:lumps", "pm-id=8", "pm-id=-2147483649", "pm-id=2147483648",
            "pm-id=+99999", "pm-id=099999", "pm-id=99999\npm-id=99999", "pm-key=addon:Mixed",
            "pm-key=addon:research\npm-key=addon:research", "pm-key=invalid", "legacy:99999",
            "slimefun:sync_profile_replaced", "pm-guide-issued=true",
        ] {
            let bad = format!("{header}{row}\n");
            assert!(merge_import(Compound::new(), ID, &bad).is_none(), "{row}");
            let mut profile = crate::pm_profile::Profile::default();
            assert!(include_import_unknowns(ID, &bad, &Compound::new(), &mut profile).is_err());
            assert!(profile.researches.is_empty() && profile.legacy_researches.is_empty());
        }
        let valid = format!("{header}pm-key=addon:research\n");
        assert!(parse_legacy_import("another", &valid).is_none());
        assert!(parse_legacy_import(ID, &valid.replace("-v4", "-v3")).is_none());
        assert!(parse_legacy_import(ID, &format!("{header}pm-key=a:{}\n", "b".repeat(511))).is_none());
        let data = merge_import(Compound::new(), ID, &valid).unwrap();
        assert_eq!(data.get(&PERSISTED.into()).unwrap().get(SYNC_GUIDE_ISSUED), Some(&Tag::Byte(0)));
    }

    #[test]
    fn normalized_paper_unlock_settles_the_same_pending_paid_study_as_sync() {
        let mut data = Compound::new();
        store_payment(&mut data, &LUMPS, true).unwrap();
        assert!(pending(&data).is_some());
        let learned = merge_import(data, ID, IMPORT).unwrap();
        assert!(unlocked(&learned, &LUMPS));
        assert!(pending(&learned).is_none());
        assert!(!learned_key(&learned, SYNC_GUIDE_ISSUED));
    }

    #[test]
    fn unresolved_paper_numeric_research_matches_every_registered_alias() {
        let mut aliases = std::collections::BTreeMap::<i32, Vec<String>>::new();
        for (id, number) in crate::pm_profile::paper_researches() {
            aliases.entry(number).or_default().push(format!("slimefun:{id}"));
        }
        let (number, expected) = aliases.into_iter().find(|(_, keys)| keys.len() > 1).unwrap();
        let header = format!("slimefun-research-import-v2\n{ID}\n");
        assert_eq!(
            legacy_research_ids(ID, &format!("{header}legacy:{number}\n"), &[]).unwrap(),
            expected
        );
        assert!(legacy_research_ids(ID, &format!("{header}legacy:+{number}\n"), &[]).is_none());
        assert!(legacy_research_ids(ID, &format!("{IMPORT}legacy:{number}\n"), &[]).is_none());
    }

    #[test]
    fn a_transferred_replacement_ignores_both_older_local_imports() {
        let old_research = BTreeSet::from(["slimefun:lumps".to_owned()]);
        let old = merge_local_profile(Compound::new(), Some(true), &old_research, None).unwrap();
        let replaced = stage_replacement(&old, &BTreeSet::new(), false).unwrap();

        assert!(!unlocked(&replaced, &LUMPS));
        assert_eq!(
            replaced.get(&PERSISTED.into()).unwrap().get(SYNC_GUIDE_ISSUED),
            None
        );
        assert!(merge_import(replaced.clone(), ID, IMPORT).is_none());
        assert!(merge_local_profile(replaced, Some(true), &old_research, None).is_none());
    }

    #[test]
    fn paid_research_remains_locked_at_each_saved_step_until_completion() {
        let mut data = Compound::new();
        store_payment(&mut data, &LUMPS, true).unwrap();
        assert!(!unlocked(&data, &LUMPS));
        assert_eq!(pending(&data), Some((LUMPS.id.into(), 0)));
        let original = data.clone();
        assert!(store_payment(&mut data, &LUMPS, false).is_err());
        assert!(!advance_saved(&mut data, &LUMPS, 1, Some(2)));
        assert_eq!(data, original);
        for step in 0..5 {
            assert!(advance_saved(
                &mut data,
                &LUMPS,
                step,
                Some((step + 1) as i8)
            ));
            assert!(!unlocked(&data, &LUMPS));
            assert_eq!(pending(&data), Some((LUMPS.id.into(), step + 1)));
        }
        assert!(advance_saved(&mut data, &LUMPS, 5, None));
        assert!(pending(&data).is_none());
        assert!(unlocked(&data, &LUMPS));
        assert!(!advance_saved(&mut data, &LUMPS, 5, None));
    }

    #[test]
    fn shared_flags_merge_without_overwriting_other_data_or_finishing_an_unrelated_study() {
        let mut data = Compound::from([(
            PERSISTED.into(),
            Tag::compound([("slimefun:research_fireworks", Tag::Byte(0))]),
        )]);
        store_payment(&mut data, &LUMPS, true).unwrap();
        let brewing = BTreeSet::from(["slimefun:auto_brewer".to_owned()]);
        assert_eq!(
            grant_shared(&mut data, &brewing).unwrap(),
            ["slimefun:auto_brewer"]
        );
        assert_eq!(pending(&data), Some((LUMPS.id.into(), 0)));
        assert!(grant_shared(&mut data, &brewing).unwrap().is_empty());
        let matching = BTreeSet::from(["slimefun:lumps".to_owned()]);
        assert_eq!(
            grant_shared(&mut data, &matching).unwrap(),
            ["slimefun:lumps"]
        );
        assert!(unlocked(&data, &LUMPS));
        assert!(pending(&data).is_none());
        assert_eq!(
            data.get(&PERSISTED.into())
                .unwrap()
                .get("slimefun:research_fireworks"),
            Some(&Tag::Byte(0))
        );
    }

    #[test]
    fn legacy_import_rejects_the_wrong_uuid_or_foreign_keys() {
        assert!(merge_import(Compound::new(), "other-player", IMPORT).is_none());
        assert!(merge_import(Compound::new(), ID, &format!("{IMPORT}other:flag\n")).is_none());
    }

    #[test]
    fn first_transfer_after_reenable_keeps_only_numbers_unresolved_at_login() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let disabled = toml::Value::Table(
            "slimefun.lumps.enabled = false\nslimefun.coal_generator.enabled = false"
                .parse()
                .unwrap(),
        );
        for (version, metadata) in [
            (2, ""),
            (3, "pm-guide-issued=true\n"),
            (4, "pm-guide-issued=false\npm-key=addon:opaque\npm-id=-72\n"),
        ] {
            for shared in [true, false] {
                policy::configure(Some(&disabled));
                let alias = if shared { "legacy:173\n" } else { "" };
                let archive = format!(
                    "slimefun-research-import-v{version}\n{ID}\n{metadata}legacy:8\n{alias}"
                );
                let data = merge_import(Compound::new(), ID, &archive).unwrap_or_default();
                assert!(!learned_key(&data, "slimefun:lumps"));
                assert!(!learned_key(&data, "slimefun:coal_generator"));
                assert_eq!(learned_key(&data, "slimefun:bio_reactor"), shared);

                // The player stays online while the server re-enables both
                // topics. 173 already matched Bio-Reactor, but 8 matched none.
                policy::configure(None);
                let mut profile = Profile::default();
                include_import_unknowns(ID, &archive, &data, &mut profile).unwrap();
                update_capture(&data, &mut profile).unwrap();
                assert!(
                    profile.legacy_researches.contains(&8),
                    "v{version} {shared}"
                );
                assert!(!profile.legacy_researches.contains(&173));
                assert_eq!(profile.legacy_researches.contains(&-72), version == 4);
                assert_eq!(profile.researches.contains("addon:opaque"), version == 4);
                let next = stage_profile(&Compound::new(), &profile);
                assert!(learned_key(&next, "slimefun:lumps"));
                assert_eq!(learned_key(&next, "slimefun:bio_reactor"), shared);
                assert!(!learned_key(&next, "slimefun:coal_generator"));
                update_capture(&next, &mut profile).unwrap();
                assert!(!profile.legacy_researches.contains(&8));
                assert!(profile.researches.contains("slimefun:lumps"));
            }
        }
    }

    #[test]
    fn first_transfer_after_reset_and_reload_does_not_replay_offline_research() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let archive = format!(
            "{NORMALIZED_PM}\n{ID}\npm-guide-issued=true\nlegacy:8\nlegacy:173\n\
             pm-key=addon:opaque\npm-id=-72\n"
        );
        let mut data = merge_import(Compound::new(), ID, &archive).unwrap();
        assert_eq!(
            apply_bulk_change(&mut data, BulkChange::Clear, |_| true),
            Ok(3)
        );
        grant_shared(&mut data, ["slimefun:walking_sticks"]).unwrap();
        let disabled = toml::Value::Table(
            "slimefun.lumps.enabled = false\nslimefun.coal_generator.enabled = false\n\
             slimefun.bio_reactor.enabled = false"
                .parse()
                .unwrap(),
        );
        policy::configure(Some(&disabled));
        let mut profile = Profile::default();
        include_import_unknowns(ID, &archive, &data, &mut profile).unwrap();
        update_capture(&data, &mut profile).unwrap();
        assert_eq!(profile.legacy_researches, BTreeSet::from([-72]));
        assert_eq!(
            profile.researches,
            BTreeSet::from(["addon:opaque".into(), "slimefun:walking_sticks".into()])
        );
        policy::configure(None);
        let next = stage_profile(&Compound::new(), &profile);
        for id in ["lumps", "coal_generator", "bio_reactor"] {
            assert!(!learned_key(&next, &format!("slimefun:{id}")));
        }
        assert!(learned_key(&next, "slimefun:walking_sticks"));
    }

    #[test]
    fn cleared_raw_sfp1_cannot_replay_recognized_aliases_after_a_reload() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let mut profile = Profile {
            guide_issued: true,
            researches: BTreeSet::from(["slimefun:lumps".into(), "addon:other".into()]),
            legacy_researches: BTreeSet::from([8, 173, -72]),
            ..Default::default()
        };
        let mut data = merge_sfp1(Compound::new(), &profile).unwrap();
        assert_eq!(
            apply_bulk_change(&mut data, BulkChange::Clear, |_| true),
            Ok(3)
        );
        policy::configure(Some(&toml::Value::Table(
            "slimefun.lumps.enabled=false\nslimefun.bio_reactor.enabled=false\nslimefun.coal_generator.enabled=false"
                .parse()
                .unwrap(),
        )));
        update_capture(&data, &mut profile).unwrap();
        assert_eq!(profile.legacy_researches, BTreeSet::from([-72]));
        assert_eq!(profile.researches, BTreeSet::from(["addon:other".into()]));
        policy::configure(None);
        let next = stage_profile(&data, &profile);
        assert!(profile.slimefun_researches().is_empty());
        assert!(!learned_key(&next, "slimefun:lumps"));
    }

    #[test]
    fn offline_sfp1_preserves_explicit_keys_and_unmatched_numbers_independently() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let disabled: toml::Table =
            "slimefun.lumps.enabled=false\nslimefun.coal_generator.enabled=false"
                .parse()
                .unwrap();
        policy::configure(Some(&toml::Value::Table(disabled)));
        let mut raw = Profile {
            guide_issued: false,
            researches: BTreeSet::from(["slimefun:lumps".into(), "addon:future".into()]),
            legacy_researches: BTreeSet::from([8, 173, -72]),
            ..Default::default()
        };
        let data = merge_sfp1(Compound::new(), &raw).unwrap();
        assert!(learned_key(&data, "slimefun:lumps"));
        assert!(learned_key(&data, "slimefun:bio_reactor"));
        assert!(!learned_key(&data, "slimefun:coal_generator"));
        assert!(!learned_key(&data, "addon:future"));
        assert!(merge_sfp1(data.clone(), &raw).is_none());
        policy::configure(None);
        update_capture(&data, &mut raw).unwrap();
        assert_eq!(raw.legacy_researches, BTreeSet::from([8, -72]));
        assert_eq!(
            raw.researches,
            BTreeSet::from([
                "slimefun:lumps".into(),
                "slimefun:bio_reactor".into(),
                "addon:future".into(),
            ])
        );
        let next = stage_profile(&data, &raw);
        assert!(
            next.get(&PERSISTED.into())
                .unwrap()
                .get(LOCAL_RESEARCH_PROJECTION)
                .is_none()
        );
        assert!(learned_key(&next, "slimefun:lumps"));
        assert!(!learned_key(&next, "slimefun:coal_generator"));

        // A relog actually loads the archive again, so the previously
        // unresolved number can now be consumed. A live reset also clears it.
        let reloaded = merge_sfp1(data.clone(), &raw).unwrap();
        let mut next_export = raw.clone();
        update_capture(&reloaded, &mut next_export).unwrap();
        assert_eq!(next_export.legacy_researches, BTreeSet::from([-72]));
        let mut cleared = data;
        apply_bulk_change(&mut cleared, BulkChange::Clear, |_| true).unwrap();
        update_capture(&cleared, &mut raw).unwrap();
        assert_eq!(raw.legacy_researches, BTreeSet::from([-72]));
        assert_eq!(raw.researches, BTreeSet::from(["addon:future".into()]));
    }

    #[test]
    fn a_malformed_local_research_projection_cannot_be_exported() {
        for record in [
            Tag::Byte(1),
            Tag::compound([("8", Tag::Byte(2))]),
            Tag::compound([("08", Tag::Byte(1))]),
            Tag::compound([("2147483647", Tag::Byte(0))]),
        ] {
            let data = Compound::from([(
                PERSISTED.into(),
                Tag::compound([(LOCAL_RESEARCH_PROJECTION, record)]),
            )]);
            let mut archive = crate::pm_profile::Profile::default();
            assert_eq!(update_capture(&data, &mut archive), Err(UPDATE_ERROR));
            assert!(archive.legacy_researches.is_empty());
            assert!(!archive.guide_issued);
        }
    }

    #[test]
    fn consumed_number_flags_are_local_to_the_donor_and_backfilled_on_login() {
        use crate::pm_profile::Profile;
        let marker = &SHARED_NUMBER_FLAGS[&173];
        let archive = format!("{NORMALIZED_PM}\n{ID}\npm-guide-issued=true\nlegacy:173\n");
        let mut data = merge_import(Compound::new(), ID, &archive).unwrap();
        assert!(learned_key(&data, marker));
        // An older player file has the numeric projection but no byte flag.
        saved_data(&mut data)
            .unwrap()
            .remove(&marker.as_str().into());
        let current = merge_import(data, ID, &archive).unwrap();
        assert!(learned_key(&current, marker));
        assert!(merge_import(current.clone(), ID, &archive).is_none());
        let mut profile = Profile::default();
        update_capture(&current, &mut profile).unwrap();
        assert!(!profile.researches.contains(marker));
        // Even a foreign opaque key with the same name cannot set this flag.
        profile.researches.insert(marker.clone());
        let received = stage_profile(&current, &profile);
        assert!(!learned_key(&received, marker));
    }

    #[test]
    fn reading_the_original_archive_on_rejoin_cannot_consume_a_shared_id_again() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let original = Profile {
            guide_issued: true,
            legacy_researches: BTreeSet::from([8, 173]),
            ..Default::default()
        };
        let archive =
            format!("{NORMALIZED_PM}\n{ID}\npm-guide-issued=true\nlegacy:8\nlegacy:173\n");
        for raw in [false, true] {
            let join = |data| {
                if raw {
                    merge_sfp1(data, &original)
                } else {
                    merge_import(data, ID, &archive)
                }
            };
            policy::configure(Some(&toml::Value::Table(
                "slimefun.lumps.enabled=false\nslimefun.coal_generator.enabled=false"
                    .parse()
                    .unwrap(),
            )));
            let data = join(Compound::new()).unwrap();
            assert!(learned_key(&data, "slimefun:bio_reactor"));
            assert!(!learned_key(&data, "slimefun:coal_generator"));
            policy::configure(Some(&toml::Value::Table(
                "slimefun.lumps.enabled=false\nslimefun.bio_reactor.enabled=false\nslimefun.coal_generator.enabled=false".parse().unwrap(),
            )));
            let data = join(data.clone()).unwrap_or(data);
            policy::configure(None);
            let mut exported = original.clone();
            update_capture(&data, &mut exported).unwrap();
            assert_eq!(exported.legacy_researches, BTreeSet::from([8]));
            let data = join(data).unwrap();
            assert!(learned_key(&data, "slimefun:lumps"));
            assert!(!learned_key(&data, "slimefun:coal_generator"));
            assert!(join(data).is_none());
        }
    }

    #[test]
    fn an_old_reset_prevents_raw_archive_replay_after_upgrading() {
        use crate::pm_profile::Profile;
        if !crate::player_sync::isolated_test() {
            return;
        }
        let old = Compound::from([(
            PERSISTED.into(),
            Tag::compound([
                (SKIP_LEGACY_IMPORT, Tag::Byte(1)),
                (SYNC_GUIDE_ISSUED, Tag::Byte(1)),
            ]),
        )]);
        let mut raw = Profile {
            guide_issued: true,
            researches: BTreeSet::from(["slimefun:lumps".into(), "addon:future".into()]),
            legacy_researches: BTreeSet::from([8, -72]),
            ..Default::default()
        };
        policy::configure(Some(&toml::Value::Table(
            "slimefun.lumps.enabled=false".parse().unwrap(),
        )));
        let data = merge_sfp1(old.clone(), &raw).unwrap_or(old);
        update_capture(&data, &mut raw).unwrap();
        policy::configure(None);
        assert_eq!(raw.researches, BTreeSet::from(["addon:future".into()]));
        assert_eq!(raw.legacy_researches, BTreeSet::from([-72]));
    }
}
