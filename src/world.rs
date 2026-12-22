//! World state: event flags (bonfires, bosses, doors, NPCs...) and NG+.
//!
//! * DS3: the save stores the game's event-flag buffer. Bit positions come from
//!   The Grand Archives cheat table (data/ds3_flags.tsv); the block is located by
//!   walking the slot layout from alfizari's DS3 editor, validating every size.
//! * DS3 / Sekiro / DS2: extra progress flags measured by sl2-analyzer
//!   (data/ds3_progress.tsv, data/sekiro_progress.tsv, data/ds2_bonfires.tsv).
//! * DS1R: bonfire-warp switch and warp-bonfire bytes at fixed distances from
//!   the (name-verified) stat block, from alfizari's DS1R editor.

use crate::additem::ds3_ga;
use crate::container::SaveFile;
use crate::games::Game;
use crate::items::db;
use crate::scan::{read_uint, scan_stats, write_uint};
use anyhow::{bail, Result};
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct Flag {
    pub group: String,
    pub name: String,
    /// Absolute byte offset in the working image.
    pub offset: usize,
    /// Bits this flag controls, and the value they hold when "on".
    pub mask: u8,
    pub on: u8,
}

impl Flag {
    pub fn is_on(&self, d: &[u8]) -> bool {
        d.get(self.offset).map_or(false, |b| b & self.mask == self.on)
    }
    pub fn set(&self, d: &mut [u8], on: bool) -> Result<()> {
        let Some(b) = d.get_mut(self.offset) else { bail!("flag outside file") };
        *b = (*b & !self.mask) | if on { self.on } else { 0 };
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct World {
    pub label: String,
    pub flags: Vec<Flag>,
    /// (offset, width) of the NG+ counter when known.
    pub ng: Option<(usize, usize)>,
}

fn ds3_flag_table() -> &'static Vec<(String, String, usize, u8)> {
    static T: OnceLock<Vec<(String, String, usize, u8)>> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("../data/ds3_flags.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let v: Vec<&str> = l.split('\t').collect();
                Some((v.first()?.to_string(), v.get(1)?.to_string(), usize::from_str_radix(v.get(2)?, 16).ok()?, v.get(3)?.parse().ok()?))
            })
            .collect()
    })
}

fn tsv(src: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    src.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).map(|l| l.split('\t').collect())
}

fn ds3_progress() -> &'static Vec<(String, String, usize, u8)> {
    static T: OnceLock<Vec<(String, String, usize, u8)>> = OnceLock::new();
    T.get_or_init(|| tsv(include_str!("../data/ds3_progress.tsv")).filter_map(|v| Some((v[0].into(), v.get(1)?.to_string(), v.get(2)?.parse().ok()?, v.get(3)?.parse().ok()?))).collect())
}

/// Sekiro: (group, name, flag id, slot offset, bit).
fn sekiro_progress() -> &'static Vec<(String, String, u32, usize, u8)> {
    static T: OnceLock<Vec<(String, String, u32, usize, u8)>> = OnceLock::new();
    T.get_or_init(|| {
        tsv(include_str!("../data/sekiro_progress.tsv"))
            .filter_map(|v| Some((v[0].into(), v.get(1)?.to_string(), v.get(2)?.parse().ok()?, v.get(3)?.parse().ok()?, v.get(4)?.parse().ok()?)))
            .collect()
    })
}

/// DS2 bonfires: id → (name, area).
pub fn ds2_bonfires() -> &'static Vec<(u16, String, String)> {
    static T: OnceLock<Vec<(u16, String, String)>> = OnceLock::new();
    T.get_or_init(|| tsv(include_str!("../data/ds2_bonfires.tsv")).filter_map(|v| Some((u16::from_str_radix(v[0], 16).ok()?, v.get(1)?.to_string(), v.get(2)?.to_string()))).collect())
}

/// DS2 keeps a u16 list of bonfire ids with one "discovered" byte each 0x200 bytes
/// later (Jappi88's MapData, located by sl2-analyzer). Find the list by content:
/// the longest run of known bonfire ids, at least 16 long.
pub fn ds2_bonfire_list(d: &[u8], start: usize, end: usize) -> Option<(usize, Vec<u16>)> {
    let known: std::collections::HashSet<u16> = ds2_bonfires().iter().map(|b| b.0).collect();
    let end = end.min(d.len());
    let (mut best, mut best_len) = (0usize, 0usize);
    for parity in 0..2 {
        let (mut run, mut run_start) = (0usize, 0usize);
        let mut o = start + parity;
        while o + 2 <= end {
            if known.contains(&u16::from_le_bytes([d[o], d[o + 1]])) {
                if run == 0 {
                    run_start = o;
                }
                run += 1;
                if run > best_len {
                    best_len = run;
                    best = run_start;
                }
            } else {
                run = 0;
            }
            o += 2;
        }
    }
    if best_len < 16 {
        return None;
    }
    let mut ids = Vec::new();
    let mut o = best;
    while o + 2 <= end && ids.len() < 0x100 {
        let v = u16::from_le_bytes([d[o], d[o + 1]]);
        if v == 0 || !known.contains(&v) {
            break;
        }
        ids.push(v);
        o += 2;
    }
    (best + 0x200 + ids.len() <= end).then_some((best, ids))
}

/// Groups whose flags mean "this boss is dead".
pub fn is_boss_flag(f: &Flag) -> bool {
    (f.group == "Bosses" && (f.name.ends_with("— Defeated") || !f.name.contains(" — "))) || f.group == "Boss victory flags" || f.group == "Mini-bosses"
}

/// Clear every boss-defeated flag in a world. Returns how many were set.
pub fn revive_all_bosses(d: &mut [u8], w: &World) -> usize {
    let mut n = 0;
    for f in w.flags.iter().filter(|f| is_boss_flag(f)) {
        if f.is_on(d) && f.set(d, false).is_ok() {
            n += 1;
        }
    }
    n
}

/// A DS3 NPC from The Grand Archives' "NPCs" group: name and its state flags.
pub struct Ds3Npc<'a> {
    pub name: String,
    pub flags: Vec<&'a Flag>,
}

fn npc_state_kind(state: &str) -> Option<&'static str> {
    let s = state.to_lowercase();
    if s.contains("killed") {
        Some("Dead")
    } else if s.contains("attacked") || s.contains("hostile") {
        Some("Hostile")
    } else {
        None
    }
}

pub fn ds3_npcs(w: &World) -> Vec<Ds3Npc<'_>> {
    let mut out: Vec<Ds3Npc> = Vec::new();
    for f in w.flags.iter().filter(|f| f.group == "NPCs") {
        let name = f.name.split(" — ").next().unwrap_or(&f.name).to_string();
        match out.iter_mut().find(|n| n.name == name) {
            Some(n) => n.flags.push(f),
            None => out.push(Ds3Npc { name, flags: vec![f] }),
        }
    }
    out
}

impl Ds3Npc<'_> {
    fn state(f: &Flag) -> &str {
        f.name.split(" — ").nth(1).unwrap_or("")
    }
    pub fn status(&self, d: &[u8]) -> String {
        let on: Vec<&str> = self.flags.iter().filter(|f| f.is_on(d)).map(|f| Self::state(f)).collect();
        for kind in ["Dead", "Hostile"] {
            if on.iter().any(|s| npc_state_kind(s) == Some(kind)) {
                return kind.into();
            }
        }
        if on.is_empty() {
            "Not met / no flag set".into()
        } else {
            on.join(", ")
        }
    }
    /// Clear killed/attacked flags and set the "Friendly"/"Alive" flag when there is one.
    pub fn revive(&self, d: &mut [u8]) -> Result<()> {
        for f in &self.flags {
            if npc_state_kind(Self::state(f)).is_some() {
                f.set(d, false)?;
            }
        }
        if let Some(f) = self.flags.iter().find(|f| {
            let s = Self::state(f).to_lowercase();
            s.contains("friendly") && !s.contains("attacked") || s == "alive"
        }) {
            f.set(d, true)?;
        }
        Ok(())
    }
}

pub struct Ds3Blocks {
    pub ng: usize,
    pub event_flags: usize,
}

/// Walk a DS3 slot from its handle table to the event-flag block.
/// `start` is where the item-handle table begins (slot + 0x70 on PC, + 0x6C on PS4).
pub fn ds3_blocks(d: &[u8], start: usize, slot_end: usize) -> Option<Ds3Blocks> {
    let ga = ds3_ga(d, start, db(Game::Ds3))?;
    let u32_at = |o: usize| read_uint(d, o, 4);
    let inv = ga.end + 0x13F + 0x1DD;
    let above_storage = inv + 0x8808 + 0x11C;
    let n1 = u32_at(above_storage)? as usize;
    if n1 > 0x10000 {
        return None;
    }
    let storage_box = above_storage + 4 + n1 * 8 + 0x18C + 4; // storage box (0x8800 bytes)
    let gesture_end = storage_box + 0x8800 + 0xC + 0xA4;
    let n2 = u32_at(gesture_end)? as usize;
    if n2 > 0x10000 {
        return None;
    }
    let ng = gesture_end + 4 + n2 * 4 + 0x92;
    let event_flags = ng + 0xBCC;
    (event_flags + 0x33E5E <= slot_end).then_some(Ds3Blocks { ng, event_flags })
}

pub fn worlds(sf: &SaveFile, game: Game) -> Vec<World> {
    match game {
        Game::Ds3 => {
            let mut out = Vec::new();
            for (s, e) in sf.slots() {
                for start in [s + 0x70, s + 0x6C] {
                    let base = s;
                    let Some(b) = ds3_blocks(&sf.data, start, e) else { continue };
                    // Flag byte in the save = event-flag block - 0x12 + 0x6F + table offset.
                    let fb = b.event_flags - 0x12 + 0x6F;
                    let region = b.event_flags - 0x12;
                    let flags = ds3_flag_table()
                        .iter()
                        .map(|(g, n, off, bit)| Flag { group: g.clone(), name: n.clone(), offset: fb + off, mask: 1 << bit, on: 1 << bit })
                        .chain(ds3_progress().iter().map(|(g, n, dist, bit)| Flag { group: g.clone(), name: n.clone(), offset: region + dist, mask: 1 << bit, on: 1 << bit }))
                        .filter(|f| f.offset < e)
                        .collect();
                    out.push(World { label: format!("slot @0x{base:X}"), flags, ng: Some((b.ng, 2)) });
                    break;
                }
            }
            out
        }
        Game::Ds1r => scan_stats(&sf.data, Game::Ds1r)
            .into_iter()
            .filter(|b| b.name.is_some() && b.layout.labelled)
            .filter_map(|b| {
                let magic = b.base + 375;
                let warp = magic + 0x1F015;
                (warp < sf.data.len()).then(|| World {
                    label: format!("{} @0x{:X}", b.name.clone().unwrap_or_default(), b.base),
                    flags: vec![
                        Flag { group: "Bonfires".into(), name: "Bonfire warping enabled (Lordvessel)".into(), offset: warp, mask: 0xFF, on: 0x22 },
                        Flag { group: "Bonfires".into(), name: "Warp bonfires (group 1)".into(), offset: magic + 0x1EFD4, mask: 0xFF, on: 0xFF },
                        Flag { group: "Bonfires".into(), name: "Warp bonfires (group 2)".into(), offset: magic + 0x1EFD3, mask: 0xFF, on: 0xFF },
                        Flag { group: "Bonfires".into(), name: "Warp bonfires (group 3)".into(), offset: magic + 0x1EFD2, mask: 0xF0, on: 0xF0 },
                    ],
                    ng: None,
                })
            })
            .collect(),
        Game::Sekiro => crate::scan::fixed_blocks(sf, Game::Sekiro)
            .into_iter()
            .filter_map(|blk| {
                let base = blk.fields.first()?.offset - 0x3446C;
                let flags: Vec<Flag> = sekiro_progress()
                    .iter()
                    .filter(|r| base + r.3 < sf.data.len())
                    .map(|(g, n, _id, off, bit)| Flag { group: g.clone(), name: n.clone(), offset: base + off, mask: 1 << bit, on: 1 << bit })
                    .collect();
                (!flags.is_empty()).then(|| World { label: blk.label.clone(), flags, ng: Some((base + 0x33F34, 1)) })
            })
            .collect(),
        Game::Ds2 => {
            let mut out = Vec::new();
            let mut ranges: Vec<(String, usize, usize)> = sf.regions.iter().map(|r| (r.name.clone(), r.payload_start(), r.payload_end(&sf.data))).collect();
            if ranges.is_empty() {
                ranges.push(("file".into(), 0, sf.data.len()));
            }
            for (label, s, e) in ranges {
                let Some((at, ids)) = ds2_bonfire_list(&sf.data, s, e) else { continue };
                let names = ds2_bonfires();
                let flags = ids
                    .iter()
                    .enumerate()
                    .map(|(i, id)| {
                        let (n, area) = names.iter().find(|b| b.0 == *id).map(|b| (b.1.clone(), b.2.clone())).unwrap_or_default();
                        Flag { group: format!("Bonfires — {}", if area.is_empty() { "Other" } else { &area }), name: n, offset: at + 0x200 + i, mask: 0xFF, on: 1 }
                    })
                    .collect();
                out.push(World { label: format!("{label} (world data)"), flags, ng: None });
            }
            out
        }
    }
}

pub fn set_ng(d: &mut [u8], w: &World, v: u32) -> Result<()> {
    let Some((o, width)) = w.ng else { bail!("NG+ counter not known for this game") };
    if v > 7 {
        bail!("NG+ cycle must be 0-7");
    }
    write_uint(d, o, width, v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn ds3_flag_table_loads() {
        let t = ds3_flag_table();
        assert!(t.len() > 300);
        let iudex = t.iter().find(|r| r.0 == "Bosses" && r.1.contains("Iudex")).unwrap();
        // alfizari's editor writes Iudex Gundyr at save offset 23254 = table offset + 0x6F
        assert_eq!(iudex.2 + 0x6F, 23254);
    }

    #[test]
    fn ds3_blocks_walk_and_flag_toggle() {
        // Build a slot: empty handle table except one weapon, then the block chain.
        let mut d = vec![0u8; 0x80000];
        let sword = db(Game::Ds3).search("Longsword", Some(crate::items::Cat::Weapon), 1)[0].1;
        d[0x70..0x74].copy_from_slice(&0x8080_0001u32.to_le_bytes());
        d[0x74..0x78].copy_from_slice(&sword.to_le_bytes());
        let sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let ws = worlds(&sf, Game::Ds3);
        assert_eq!(ws.len(), 1);
        let w = &ws[0];
        let ga_end = 0x70 + 60 + 6143 * 8;
        let ef = ga_end + 0x13F + 0x1DD + 0x8808 + 0x11C + 4 + 0x18C + 4 + 0x8800 + 0xC + 0xA4 + 4 + 0x92 + 0xBCC;
        let f = w.flags.iter().find(|f| f.group == "Bonfires" && f.name.ends_with("Firelink Shrine")).unwrap();
        assert_eq!(f.offset, ef - 0x12 + 0x6F + 0x5A03);
        let mut data = sf.data.clone();
        assert!(!f.is_on(&data));
        f.set(&mut data, true).unwrap();
        assert!(f.is_on(&data));
        assert_eq!(data[f.offset], 0x80, "bit 7");
        f.set(&mut data, false).unwrap();
        assert_eq!(data[f.offset], 0);
    }

    #[test]
    fn sekiro_flags_and_revive() {
        // Gyoubu's flag 9301: global block 9 → 52 + 9*128, word 9, byte 2, bit 2.
        let g = sekiro_progress().iter().find(|r| r.1.contains("Gyoubu")).unwrap();
        assert_eq!((g.2, g.3, g.4), (9301, 52 + 9 * 128 + 36 + 2, 2));
        assert!(sekiro_progress().iter().filter(|r| r.0.starts_with("Sculptor")).count() > 50);
        let mut d = vec![0u8; 0x100000];
        for (o, w, v) in [(0x3446Cusize, 4usize, 1200u32), (0x34488, 4, 400), (0x3449C, 1, 7), (0x344D0, 4, 5432), (0x3459A, 1, 15), (0x345B4, 4, 3)] {
            write_uint(&mut d, o, w, v).unwrap();
        }
        let sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let ws = worlds(&sf, Game::Sekiro);
        assert_eq!(ws.len(), 1);
        let mut data = sf.data.clone();
        let f = ws[0].flags.iter().find(|f| f.name.contains("Gyoubu")).unwrap();
        f.set(&mut data, true).unwrap();
        assert_eq!(data[g.3], 1 << 2);
        assert_eq!(revive_all_bosses(&mut data, &ws[0]), 1);
        assert_eq!(data[g.3], 0);
    }

    #[test]
    fn ds2_bonfire_list_found() {
        let mut d = vec![0u8; 0x4000];
        let ids: Vec<u16> = ds2_bonfires().iter().take(40).map(|b| b.0).collect();
        for (i, id) in ids.iter().enumerate() {
            d[0x1000 + i * 2..0x1002 + i * 2].copy_from_slice(&id.to_le_bytes());
        }
        d[0x1200] = 1;
        let sf = SaveFile::from_bytes(Path::new("userdata0011"), d).unwrap();
        let ws = worlds(&sf, Game::Ds2);
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].flags.len(), 40);
        assert!(ws[0].flags[0].is_on(&sf.data));
        assert!(!ws[0].flags[1].is_on(&sf.data));
    }

    #[test]
    fn ds3_npc_revive() {
        let mut d = vec![0u8; 0x80000];
        let sword = db(Game::Ds3).search("Longsword", Some(crate::items::Cat::Weapon), 1)[0].1;
        d[0x70..0x74].copy_from_slice(&0x8080_0001u32.to_le_bytes());
        d[0x74..0x78].copy_from_slice(&sword.to_le_bytes());
        let sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let w = &worlds(&sf, Game::Ds3)[0];
        assert!(w.flags.iter().any(|f| f.group == "Boss victory flags"));
        let npcs = ds3_npcs(w);
        let hawk = npcs.iter().find(|n| n.name == "Hawkwood").unwrap();
        let mut data = sf.data.clone();
        hawk.flags.iter().find(|f| f.name.ends_with("Killed")).unwrap().set(&mut data, true).unwrap();
        assert_eq!(hawk.status(&data), "Dead");
        hawk.revive(&mut data).unwrap();
        assert_eq!(hawk.status(&data), "Friendly");
    }

    #[test]
    fn ds3_ps4_handle_table_at_0x6c() {
        // A decrypted PS4 userdata file has no 4-byte length prefix: the table starts at 0x6C.
        let mut d = vec![0u8; 0x80000];
        let sword = db(Game::Ds3).search("Longsword", Some(crate::items::Cat::Weapon), 1)[0].1;
        d[0x6C..0x70].copy_from_slice(&0x8080_0001u32.to_le_bytes());
        d[0x70..0x74].copy_from_slice(&sword.to_le_bytes());
        let sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let ws = worlds(&sf, Game::Ds3);
        assert_eq!(ws.len(), 1);
        let ga_end = 0x6C + 60 + 6143 * 8;
        let ef = ga_end + 0x13F + 0x1DD + 0x8808 + 0x11C + 4 + 0x18C + 4 + 0x8800 + 0xC + 0xA4 + 4 + 0x92 + 0xBCC;
        let f = ws[0].flags.iter().find(|f| f.name.ends_with("Firelink Shrine")).unwrap();
        assert_eq!(f.offset, ef - 0x12 + 0x6F + 0x5A03);
    }
}