// SPDX-License-Identifier: GPL-3.0-only

//! Offline PM-Sync v2 rows. Only the embedded SFP1 binds the snapshot to a player.

use std::collections::{BTreeMap, BTreeSet};

use horizon_core::{nbt::JavaString, text::parse_java_uuid};
use sha2::{Digest, Sha256};

const MAX_SNAPSHOT: usize = 64 << 20;
pub const MAX_LINE: usize = MAX_SNAPSHOT * 2 + 64;

pub struct Row {
    pub owner: String,
    pub revision: i64,
    pub bytes: Vec<u8>,
}

pub struct Envelope<'a> {
    pub health: f64,
    pub recipes: BTreeSet<String>,
    pub sections: BTreeMap<String, &'a [u8]>,
    pub bag_items: Vec<(usize, usize, &'a [u8])>,
    pub husk: &'a [u8],
}

fn owner_uuid(owner: &str) -> Result<u128, &'static str> {
    if owner.len() != 36
        || !owner.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
    {
        return Err("expected a canonical player UUID");
    }
    parse_java_uuid(owner).ok_or("invalid player UUID")
}

pub fn parse_row(line: &[u8]) -> Result<Row, String> {
    if line.len() > MAX_LINE {
        return Err("PM-Sync row too long".into());
    }
    let text = std::str::from_utf8(line).map_err(|_| "invalid TSV encoding")?;
    let text = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    let (owner, tail) = text.split_once('\t').ok_or("missing revision")?;
    owner_uuid(owner)?;
    let (number, hex) = tail.split_once('\t').ok_or("missing snapshot")?;
    let revision = number
        .parse::<i64>()
        .ok()
        .filter(|v| *v > 0 && v.to_string() == number)
        .ok_or("invalid PM-Sync revision")?;
    let (pairs, extra) = hex.as_bytes().as_chunks::<2>();
    if !extra.is_empty() || pairs.is_empty() || pairs.len() > MAX_SNAPSHOT {
        return Err("invalid PM-Sync hex length".into());
    }
    let digit = |b: u8| (b as char).to_digit(16).ok_or("invalid PM-Sync hex digit");
    let mut bytes = Vec::with_capacity(pairs.len());
    for &[hi, lo] in pairs {
        bytes.push((digit(hi)? * 16 + digit(lo)?) as u8);
    }
    Ok(Row {
        owner: owner.into(),
        revision,
        bytes,
    })
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn verified(bytes: &'a [u8], limit: usize, magic: &[u8; 4]) -> Result<Self, &'static str> {
        if !(36..=limit).contains(&bytes.len()) {
            return Err("invalid snapshot size");
        }
        let (body, checksum) = bytes.split_at(bytes.len() - 32);
        if Sha256::digest(body)[..] != *checksum {
            return Err("SHA-256 checksum mismatch");
        }
        body.strip_prefix(magic)
            .map(Self)
            .ok_or("unexpected snapshot version")
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], &'static str> {
        let (bytes, rest) = self.0.split_at_checked(n).ok_or("truncated field")?;
        self.0 = rest;
        Ok(bytes)
    }

    fn read<const N: usize>(&mut self) -> Result<[u8; N], &'static str> {
        let (value, rest) = self.0.split_first_chunk().ok_or("truncated field")?;
        self.0 = rest;
        Ok(*value)
    }

    fn count(&mut self, limit: usize) -> Result<usize, &'static str> {
        let n = u32::from_be_bytes(self.read()?) as usize;
        // Every limit is at most i32::MAX, so negative Java ints also fail.
        (n <= limit).then_some(n).ok_or("invalid count or length")
    }

    fn utf(&mut self) -> Result<String, &'static str> {
        let n = u16::from_be_bytes(self.read()?);
        JavaString::from_modified_utf8(self.take(n.into())?)
            .and_then(|s| s.to_string().ok())
            .ok_or("invalid Java modified UTF-8")
    }

    fn blob(&mut self) -> Result<&'a [u8], &'static str> {
        let n = self.count(self.0.len())?;
        if n == 0 {
            return Err("empty PM-Sync profile");
        }
        self.take(n)
    }
}

pub fn decode<'a>(owner: &str, bytes: &'a [u8]) -> Result<Envelope<'a>, String> {
    let uuid = owner_uuid(owner)?;
    let mut fields = Fields::verified(bytes, MAX_SNAPSHOT, b"PMS\x02")?;
    let health = f64::from_be_bytes(fields.read()?);
    if !health.is_finite() || health < 0.0 {
        return Err("invalid PM-Sync health".into());
    }
    let mut recipes = BTreeSet::new();
    for _ in 0..fields.count(100_000)? {
        recipes.insert(fields.utf()?);
    }
    let mut sections = BTreeMap::new();
    for _ in 0..fields.count(32)? {
        let name = fields.utf()?;
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
            || sections.insert(name, fields.blob()?).is_some()
        {
            return Err("invalid or duplicate PM-Sync section".into());
        }
    }
    let husk = fields.blob()?;
    if !fields.0.is_empty() {
        return Err("trailing PM-Sync data".into());
    }
    let profile = sections.get("slimefun").ok_or("missing Slimefun profile")?;
    let bag_items = validate_sfp(uuid, profile).map_err(|e| format!("SFP1: {e}"))?;
    Ok(Envelope {
        health,
        recipes,
        sections,
        bag_items,
        husk,
    })
}

// Check all SFP1 boundaries without converting or rewriting Paper item bytes.
fn validate_sfp(owner: u128, bytes: &[u8]) -> Result<Vec<(usize, usize, &[u8])>, &'static str> {
    let mut items = Vec::new();
    let mut fields = Fields::verified(bytes, 8 << 20, b"SFP1")?;
    if fields.read::<16>()? != owner.to_be_bytes() {
        return Err("player UUID mismatch");
    }
    if fields.read::<1>()?[0] > 1 {
        return Err("invalid guide flag");
    }
    let mut keys = BTreeSet::new();
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b);
    for _ in 0..fields.count(16_384)? {
        let key = fields.utf()?;
        let (ns, path) = key.split_once(':').ok_or("missing research namespace")?;
        if key.len() > 512
            || ns.is_empty()
            || path.is_empty()
            || !ns.bytes().all(allowed)
            || !path.bytes().all(|b| b == b'/' || allowed(b))
            || !keys.insert(key)
        {
            return Err("invalid or duplicate research key");
        }
    }
    let mut legacy = BTreeSet::new();
    for _ in 0..fields.count(16_384)? {
        if !legacy.insert(i32::from_be_bytes(fields.read()?)) {
            return Err("duplicate legacy research ID");
        }
    }
    let mut bags = BTreeSet::new();
    for _ in 0..fields.count(4096)? {
        let id = fields.count(i32::MAX as usize)?;
        let size = fields.count(54)?;
        if size == 0 || size % 9 != 0 || !bags.insert(id) {
            return Err("invalid or duplicate backpack");
        }
        for slot in 0..size {
            let n = fields.count(1 << 20)?;
            if n > 0 {
                items.push((id, slot, fields.take(n)?));
            }
        }
    }
    if !fields.0.is_empty() {
        return Err("trailing profile data");
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "8c0e7dd0-005e-48a5-9d49-28afb237bc91";
    const SFP: &[u8] = include_bytes!(concat!(
        env!("SLIMEFUN_TOOLS"),
        "/paper-storage-export/fixtures/paper-26.2-profile.sfp1"
    ));

    fn signed(mut body: Vec<u8>) -> Vec<u8> {
        body.extend_from_slice(&Sha256::digest(&body));
        body
    }

    // Matches PaperSyncedProfilesFixture.envelope, including its opaque HuskSync bytes.
    fn body(sfp: &[u8]) -> Vec<u8> {
        let mut data = b"PMS\x02".to_vec();
        data.extend(15.5f64.to_be_bytes());
        data.extend(b"\0\0\0\x01\0\x0fminecraft:stick\0\0\0\x02");
        data.extend(b"\0\x0dother-profile\0\0\0\x02\0\x05\0\x08slimefun");
        data.extend((sfp.len() as u32).to_be_bytes());
        data.extend(sfp);
        data.extend(b"\0\0\0\x02\x0c\x22");
        data
    }

    #[test]
    fn canonical_rows() {
        for end in ["", "\n", "\r\n"] {
            let row = parse_row(format!("{OWNER}\t42\taB09{end}").as_bytes()).unwrap();
            assert_eq!(row.owner, OWNER);
            assert_eq!(row.revision, 42);
            assert_eq!(row.bytes, [0xab, 9]);
        }
        for tail in [
            "0\t00",
            "+1\t00",
            "01\t00",
            "9223372036854775808\t00",
            "1\t",
            "1\t0",
            "1\txy",
            "1\t00\t0",
            "1\t00\r",
        ] {
            assert!(parse_row(format!("{OWNER}\t{tail}").as_bytes()).is_err());
        }
        assert!(parse_row(format!("{}\t1\t00", OWNER.to_uppercase()).as_bytes()).is_err());
    }

    #[test]
    fn paper_fixture_binds_owner_and_keeps_every_section() {
        let bytes = signed(body(SFP));
        let snapshot = decode(OWNER, &bytes).unwrap();
        assert_eq!(snapshot.health, 15.5);
        assert_eq!(snapshot.recipes, BTreeSet::from(["minecraft:stick".into()]));
        assert_eq!(snapshot.sections["slimefun"], SFP);
        assert_eq!(snapshot.sections["other-profile"], [0, 5]);
        assert_eq!(snapshot.husk, [12, 34]);
        assert!(decode("8c0e7dd0-005e-48a5-9d49-28afb237bc90", &bytes).is_err());
        assert!(decode(&OWNER.to_uppercase(), &bytes).is_err());
    }

    #[test]
    fn nested_checksums_and_signed_malformed_data() {
        let mut outer = signed(body(SFP));
        outer[8] ^= 1;
        assert!(decode(OWNER, &outer).is_err());
        let mut inner = SFP.to_vec();
        *inner.last_mut().unwrap() ^= 1;
        assert!(decode(OWNER, &signed(body(&inner))).is_err());

        // Version, health, recipe count, modified UTF, section count/name/size, native length.
        for (offset, value) in [
            (3, 3),
            (4, 0xff),
            (12, 0xff),
            (18, 0xff),
            (36, 33),
            (39, b'A'),
            (55, 0),
            (60, b'x'), // valid name, but no "slimefun" owner binding
            (body(SFP).len() - 3, 1),
        ] {
            let mut data = body(SFP);
            data[offset] = value;
            assert!(
                decode(OWNER, &signed(data)).is_err(),
                "PM-Sync offset {offset}"
            );
        }
        // Guide, research count/key, bag ID/capacity, slot size. Recompute both checksums.
        for (offset, value) in [(20, 2), (21, 1), (27, b'/'), (69, 0xff), (76, 8), (77, 1)] {
            let mut data = SFP[..SFP.len() - 32].to_vec();
            data[offset] = value;
            assert!(
                decode(OWNER, &signed(body(&signed(data)))).is_err(),
                "SFP1 offset {offset}"
            );
        }
    }

    #[test]
    fn rejects_duplicate_sections_and_duplicate_researches() {
        let mut data = body(SFP);
        data.splice(37..52, *b"\0\x08slimefun");
        assert!(decode(OWNER, &signed(data)).is_err());

        let mut profile = SFP[..SFP.len() - 32].to_vec();
        profile.copy_within(27..41, 43);
        assert!(decode(OWNER, &signed(body(&signed(profile)))).is_err());
    }
}
