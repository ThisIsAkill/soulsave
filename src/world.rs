//! World state: event flags (bonfires, bosses, doors, NPCs...) and NG+.
//!
//! * DS3: the save stores the game's event-flag buffer. Bit positions come from
//!   The Grand Archives cheat table (data/ds3_flags.tsv); the block is located by
//!   walking the slot layout from alfizari's DS3 editor, validating every size.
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

pub struct Ds3Blocks {
    pub ng: usize,
    pub event_flags: usize,
}

/// Walk a DS3 slot from its handle table to the event-flag block.
pub fn ds3_blocks(d: &[u8], base: usize, slot_end: usize) -> Option<Ds3Blocks> {
    let ga = ds3_ga(d, base, db(Game::Ds3))?;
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
                for base in [s, s.wrapping_sub(4)] {
                    if base > s {
                        continue;
                    }
                    let Some(b) = ds3_blocks(&sf.data, base, e) else { continue };
                    // Flag byte in the save = event-flag block - 0x12 + 0x6F + table offset.
                    let fb = b.event_flags - 0x12 + 0x6F;
                    let flags = ds3_flag_table()
                        .iter()
                        .map(|(g, n, off, bit)| Flag { group: g.clone(), name: n.clone(), offset: fb + off, mask: 1 << bit, on: 1 << bit })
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
        _ => vec![],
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
}
