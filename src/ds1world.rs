//! Dark Souls Remastered world editing: warp to any place, respawn point, event flags,
//! boss and NPC revival, questline reset.
//!
//! Layout, all found from the character's own name-checked stat block or by content:
//! * Map id: u32 just before play time (stat base - 0x88), bytes [d, c, b, a] for mAA_BB_CC_DD.
//! * Player position: `FF FF FF FF | 0 x8 | x y z (f32) | 1.0 | 0 | angle (rad)` right after
//!   the event-flag region. Checked on three real saves: each lies within a metre of the
//!   saved map's bonfire or of the player's spot (dsfp's PtDE sample and a DSR PS4 save).
//! * Death counter `| FF FF FF FF | last rested respawn point | ...`, and the event flags
//!   0x11 bytes later (sl2-analyzer's DSR flag base). The flag bit for an id follows the
//!   game's addressing (group + area*0x500 + section*128 + number/8, MSB first in a u32),
//!   as in DSR Gadget. Confirmed on the DSR save: bosses, covenant, Estus upgrades and
//!   one state flag per NPC all read back as the character's progress.

use crate::container::SaveFile;
use crate::ds1char::{self, Character};
use crate::scan::{read_uint, write_uint};
use anyhow::{anyhow, bail, ensure, Result};
use std::sync::OnceLock;

pub const FLAG_REGION: usize = 0x16D00;
const FLAGS_AFTER_DEATHS: usize = 0x11;

#[derive(Clone, Debug)]
pub struct Anchors {
    pub map: usize,
    pub deaths: usize,
    pub flags: usize,
    pub pos: usize,
}

#[derive(Clone, Debug)]
pub struct Location {
    pub map: String,
    pub area: String,
    pub kind: String,
    pub name: String,
    pub pos: [f32; 3],
    pub angle_deg: f32,
}

#[derive(Clone, Debug)]
pub struct Npc {
    pub first: u32,
    pub last: u32,
    pub start: u32,
    pub name: String,
    pub hostile: Vec<u32>,
    pub dead: Vec<u32>,
}

fn rows(src: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    src.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).map(|l| l.split('\t').collect())
}

pub fn locations() -> &'static Vec<Location> {
    static T: OnceLock<Vec<Location>> = OnceLock::new();
    T.get_or_init(|| {
        rows(include_str!("../data/ds1_locations.tsv"))
            .filter_map(|v| {
                Some(Location {
                    map: v[0].into(),
                    area: v[1].into(),
                    kind: v[2].into(),
                    name: v[3].into(),
                    pos: [v[4].parse().ok()?, v[5].parse().ok()?, v[6].parse().ok()?],
                    angle_deg: v[7].parse().ok()?,
                })
            })
            .collect()
    })
}

pub fn npcs() -> &'static Vec<Npc> {
    static T: OnceLock<Vec<Npc>> = OnceLock::new();
    let list = |s: &str| s.split(',').filter_map(|x| x.parse().ok()).collect();
    T.get_or_init(|| {
        rows(include_str!("../data/ds1_npcs.tsv"))
            .map(|v| Npc {
                first: v[0].parse().unwrap(),
                last: v[1].parse().unwrap(),
                start: v[2].parse().unwrap(),
                name: v[3].into(),
                hostile: list(v.get(4).copied().unwrap_or("")),
                dead: list(v.get(5).copied().unwrap_or("")),
            })
            .collect()
    })
}

pub fn bosses() -> &'static Vec<(u32, String)> {
    static T: OnceLock<Vec<(u32, String)>> = OnceLock::new();
    T.get_or_init(|| rows(include_str!("../data/ds1_bosses.tsv")).map(|v| (v[0].parse().unwrap(), v[1].to_string())).collect())
}

pub fn respawns() -> &'static Vec<(u32, String)> {
    static T: OnceLock<Vec<(u32, String)>> = OnceLock::new();
    T.get_or_init(|| rows(include_str!("../data/ds1_respawns.tsv")).map(|v| (v[0].parse().unwrap(), v[1].to_string())).collect())
}

/// Named event flags: (id, name, note).
pub fn named_flags() -> &'static Vec<(u32, String, String)> {
    static T: OnceLock<Vec<(u32, String, String)>> = OnceLock::new();
    T.get_or_init(|| {
        rows(include_str!("../data/ds1_flags.tsv"))
            .map(|v| (v[0].parse().unwrap(), v[1].to_string(), v.get(2).unwrap_or(&"").to_string()))
            .collect()
    })
}

pub fn flag_name(id: u32) -> Option<&'static str> {
    named_flags().iter().find(|f| f.0 == id).map(|f| f.1.as_str())
}

// ---------------------------------------------------------------- flag addressing

/// Byte offset inside the flag region and the u32 mask for a flag id.
pub fn flag_bit(id: u32) -> Option<(usize, u32)> {
    const AREAS: [u32; 18] = [0, 100, 101, 102, 110, 120, 121, 130, 131, 132, 140, 141, 150, 151, 160, 170, 180, 181];
    if id > 99_999_999 {
        return None;
    }
    let group = id / 10_000_000;
    let area = id / 10_000 % 1000;
    let section = id / 1000 % 10;
    let number = id % 1000;
    let g = match group {
        0 => 0,
        1 => 0x500,
        5 => 0x5F00,
        6 => 0xB900,
        7 => 0x11300,
        _ => return None,
    };
    let a = AREAS.iter().position(|&x| x == area)?;
    let off = g + a * 0x500 + section as usize * 128 + (number as usize / 32) * 4;
    Some((off, 0x8000_0000u32 >> (number % 32)))
}

pub fn map_key(raw: u32) -> String {
    let b = raw.to_le_bytes();
    format!("m{:02}_{:02}_{:02}_{:02}", b[3], b[2], b[1], b[0])
}

pub fn map_raw(key: &str) -> Option<u32> {
    let p: Vec<u8> = key.trim_start_matches('m').split('_').map(|x| x.parse().ok()).collect::<Option<Vec<u8>>>()?;
    (p.len() == 4).then(|| u32::from_le_bytes([p[3], p[2], p[1], p[0]]))
}

pub fn area_name(key: &str) -> String {
    locations().iter().find(|l| l.map == key).map(|l| l.area.clone()).unwrap_or_else(|| key.to_string())
}

// ---------------------------------------------------------------- locating

fn f32_at(d: &[u8], o: usize) -> Option<f32> {
    Some(f32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn density(d: &[u8]) -> f64 {
    d.iter().map(|b| b.count_ones() as u64).sum::<u64>() as f64 / (d.len() as f64 * 8.0)
}

pub fn locate(d: &[u8], c: &Character) -> Result<Anchors> {
    let map = c.base.checked_sub(0x88).ok_or_else(|| anyhow!("character block too early in file"))?;
    let raw = read_uint(d, map, 4).unwrap_or(0);
    let area = raw >> 24;
    ensure!((10..=18).contains(&area), "map id {} doesn't look like a DS1 map", map_key(raw));

    let ids: Vec<u32> = respawns().iter().map(|r| r.0).collect();
    let hi = d.len().saturating_sub(FLAG_REGION + 0x40);
    let scan = |lo: usize, hi: usize, allow_unset: bool| -> Vec<usize> {
        (lo..hi.max(lo))
            .filter(|&o| d[o + 4..o + 8] == [0xFF; 4])
            .filter(|&o| {
                let deaths = read_uint(d, o, 4).unwrap_or(u32::MAX);
                let last = read_uint(d, o + 8, 4).unwrap_or(0);
                deaths < 10_000_000 && (ids.contains(&last) || (allow_unset && last == u32::MAX))
            })
            .filter(|&o| density(&d[o + FLAGS_AFTER_DEATHS..o + FLAGS_AFTER_DEATHS + FLAG_REGION]) < 0.05)
            .collect()
    };
    let mut hits = scan(c.base, hi, false);
    if hits.is_empty() {
        // A character that never rested has no respawn point yet: look only where DSR keeps it.
        hits = scan(c.base + 0x1F000, (c.base + 0x1F300).min(hi), true);
    }
    ensure!(hits.len() == 1, "event-flag region not found ({} candidates); refusing", hits.len());
    let deaths = hits[0];
    let flags = deaths + FLAGS_AFTER_DEATHS;

    let tail: [u8; 8] = [0, 0, 0x80, 0x3F, 0, 0, 0, 0];
    let from = flags + FLAG_REGION;
    let to = (from + 0x1000).min(d.len().saturating_sub(40));
    let pos: Vec<usize> = (from..to)
        .filter(|&o| d[o..o + 4] == [0xFF; 4] && d[o + 4..o + 12] == [0; 8] && d[o + 24..o + 32] == tail)
        .map(|o| o + 12)
        .filter(|&o| (0..3).all(|i| f32_at(d, o + i * 4).map_or(false, |v| v.is_finite() && v.abs() < 5000.0)))
        .collect();
    ensure!(pos.len() == 1, "player position not found ({} candidates); refusing", pos.len());
    Ok(Anchors { map, deaths, flags, pos: pos[0] })
}

/// The first named character and its anchors.
pub fn open(sf: &SaveFile, n: usize) -> Result<(Character, Anchors)> {
    let c = ds1char::characters(sf).into_iter().nth(n).ok_or_else(|| anyhow!("no DS1 character found"))?;
    let a = locate(&sf.data, &c)?;
    Ok((c, a))
}

// ---------------------------------------------------------------- reading / writing

pub fn get_flag(d: &[u8], a: &Anchors, id: u32) -> Option<bool> {
    let (o, m) = flag_bit(id)?;
    Some(read_uint(d, a.flags + o, 4)? & m != 0)
}

pub fn set_flag(d: &mut [u8], a: &Anchors, id: u32, on: bool) -> Result<()> {
    let (o, m) = flag_bit(id).ok_or_else(|| anyhow!("flag {id} is outside the DS1 flag space"))?;
    let v = read_uint(d, a.flags + o, 4).ok_or_else(|| anyhow!("flag outside file"))?;
    write_uint(d, a.flags + o, 4, if on { v | m } else { v & !m })
}

pub fn deaths(d: &[u8], a: &Anchors) -> u32 {
    read_uint(d, a.deaths, 4).unwrap_or(0)
}


pub fn respawn(d: &[u8], a: &Anchors) -> u32 {
    read_uint(d, a.deaths + 8, 4).unwrap_or(u32::MAX)
}

pub fn set_respawn(d: &mut [u8], a: &Anchors, id: u32) -> Result<()> {
    ensure!(respawns().iter().any(|r| r.0 == id), "unknown respawn point {id}");
    write_uint(d, a.deaths + 8, 4, id)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub map: u32,
    pub pos: [f32; 3],
    pub angle: f32,
}

pub fn place(d: &[u8], a: &Anchors) -> Place {
    let f = |o| f32_at(d, o).unwrap_or(0.0);
    Place { map: read_uint(d, a.map, 4).unwrap_or(0), pos: [f(a.pos), f(a.pos + 4), f(a.pos + 8)], angle: f(a.pos + 0x14) }
}

pub fn set_place(d: &mut [u8], a: &Anchors, p: Place) -> Result<()> {
    ensure!((10..=18).contains(&(p.map >> 24)), "not a DS1 map");
    ensure!(p.pos.iter().all(|v| v.is_finite() && v.abs() < 5000.0), "coordinates out of range");
    write_uint(d, a.map, 4, p.map)?;
    for (i, v) in p.pos.iter().enumerate() {
        write_uint(d, a.pos + i * 4, 4, v.to_bits())?;
    }
    write_uint(d, a.pos + 0x14, 4, p.angle.to_bits())
}

/// Warp to a named location. The game loads you there next time you continue.
pub fn warp(d: &mut [u8], a: &Anchors, l: &Location) -> Result<String> {
    let map = map_raw(&l.map).ok_or_else(|| anyhow!("bad map key {}", l.map))?;
    // Stand a little above the point so you land on the floor rather than in it.
    let pos = [l.pos[0], l.pos[1] + 0.3, l.pos[2]];
    set_place(d, a, Place { map, pos, angle: l.angle_deg.to_radians() })?;
    Ok(format!("Warped to {} — {} (unsaved). Load the save and you'll be there.", l.area, l.name))
}

pub fn find_location(q: &str) -> Result<&'static Location> {
    let ql = q.to_lowercase();
    let all = locations();
    if let Some(l) = all.iter().find(|l| l.name.to_lowercase() == ql) {
        return Ok(l);
    }
    let m: Vec<&Location> = all.iter().filter(|l| format!("{} {}", l.area, l.name).to_lowercase().contains(&ql)).collect();
    match m.len() {
        0 => bail!("no location matches '{q}' (try `soulsave locations`)"),
        1 => Ok(m[0]),
        _ => bail!("'{q}' matches {} locations: {}", m.len(), m.iter().take(8).map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")),
    }
}

// ---------------------------------------------------------------- bosses and NPCs

pub fn boss_dead(d: &[u8], a: &Anchors, flag: u32) -> bool {
    get_flag(d, a, flag).unwrap_or(false)
}

/// Bring a boss back (clear its defeated flag), or mark it defeated.
pub fn set_boss(d: &mut [u8], a: &Anchors, flag: u32, dead: bool) -> Result<()> {
    set_flag(d, a, flag, dead)
}

/// Flags currently on in an NPC's state block.
pub fn npc_state(d: &[u8], a: &Anchors, n: &Npc) -> Vec<u32> {
    (n.first..=n.last).filter(|&f| get_flag(d, a, f).unwrap_or(false)).collect()
}

pub fn npc_status(d: &[u8], a: &Anchors, n: &Npc) -> String {
    let on = npc_state(d, a, n);
    if on.iter().any(|f| n.dead.contains(f)) {
        "Dead".into()
    } else if on.iter().any(|f| n.hostile.contains(f)) {
        "Hostile".into()
    } else if on.is_empty() {
        "Not met (resets on load)".into()
    } else if on == [n.start] {
        "Start".into()
    } else {
        on.iter().map(|&f| flag_name(f).map(String::from).unwrap_or_else(|| format!("state {f}"))).collect::<Vec<_>>().join(", ")
    }
}

/// Per-map hostility event flags that Absolution clears (common event 770).
const HOSTILITY_EVENTS: [u32; 17] = [11000501, 11010501, 11020501, 11100501, 11200501, 11300501, 11310501, 11320501, 11400501, 11410501, 11500501, 11510501, 11600501, 11700501, 11800501, 11810501, 11210501];

fn clear_hostility_events(d: &mut [u8], a: &Anchors) -> Result<()> {
    for &s in &HOSTILITY_EVENTS {
        let end = if s == 11020501 { s + 28 } else { s + 18 };
        for f in s..=end {
            set_flag(d, a, f, false)?;
        }
    }
    Ok(())
}

/// Sin and covenant betrayal flags cleared when nobody is hostile any more (as Absolution does).
fn clear_sin_if_peaceful(d: &mut [u8], a: &Anchors) -> Result<()> {
    let any_hostile = npcs().iter().any(|n| n.hostile.iter().chain(&n.dead).any(|&f| get_flag(d, a, f).unwrap_or(false)));
    if !any_hostile {
        for f in [744, 742, 743, 745, 746] {
            set_flag(d, a, f, false)?;
        }
    }
    Ok(())
}

/// Revive an NPC: clear hostile and dead flags and keep its quest progress. If that leaves
/// the block empty, or the NPC has no known hostile/dead flags, it goes back to its start.
pub fn revive_npc(d: &mut [u8], a: &Anchors, n: &Npc) -> Result<String> {
    let before = npc_status(d, a, n);
    if n.hostile.is_empty() && n.dead.is_empty() {
        restart_npc(d, a, n)?;
    } else {
        for &f in n.hostile.iter().chain(&n.dead) {
            set_flag(d, a, f, false)?;
        }
        if npc_state(d, a, n).is_empty() {
            set_flag(d, a, n.start, true)?;
        }
        clear_hostility_events(d, a)?;
        clear_sin_if_peaceful(d, a)?;
    }
    Ok(format!("{}: {} → {}", n.name, before, npc_status(d, a, n)))
}

/// Restart an NPC's questline from the beginning (as on a new game).
pub fn restart_npc(d: &mut [u8], a: &Anchors, n: &Npc) -> Result<String> {
    let before = npc_status(d, a, n);
    for f in n.first..=n.last {
        set_flag(d, a, f, false)?;
    }
    set_flag(d, a, n.start, true)?;
    clear_hostility_events(d, a)?;
    clear_sin_if_peaceful(d, a)?;
    Ok(format!("{}: {} → questline restarted", n.name, before))
}

pub fn find_npc(q: &str) -> Result<&'static Npc> {
    let ql = q.to_lowercase();
    let mut m: Vec<&Npc> = npcs().iter().filter(|n| n.name.to_lowercase().starts_with(&ql)).collect();
    if m.is_empty() {
        m = npcs().iter().filter(|n| n.name.to_lowercase().contains(&ql)).collect();
    }
    match m.len() {
        1 => Ok(m[0]),
        0 => bail!("no NPC matches '{q}'"),
        _ => bail!("'{q}' matches: {}", m.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ")),
    }
}

pub fn find_boss(q: &str) -> Result<(u32, &'static str)> {
    let ql = q.to_lowercase();
    let mut m: Vec<&(u32, String)> = bosses().iter().filter(|b| b.1.to_lowercase().starts_with(&ql)).collect();
    if m.is_empty() {
        m = bosses().iter().filter(|b| b.1.to_lowercase().contains(&ql)).collect();
    }
    match m.len() {
        1 => Ok((m[0].0, m[0].1.as_str())),
        0 => bail!("no boss matches '{q}'"),
        _ => bail!("'{q}' matches: {}", m.iter().map(|b| b.1.as_str()).collect::<Vec<_>>().join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_addressing_matches_known_offsets() {
        // sl2-analyzer's hand-checked table (offset into the region, mask).
        assert_eq!(flag_bit(11010901), Some((3952, 67108864)));
        assert_eq!(flag_bit(11410410), Some((15408, 32)));
        assert_eq!(flag_bit(11810900), Some((23152, 134217728)));
        assert_eq!(flag_bit(16), Some((0, 0x8000)));
        assert_eq!(flag_bit(50000082).unwrap().0, 0x5F08);
        assert_eq!(flag_bit(12345678), None);
    }

    #[test]
    fn map_ids() {
        assert_eq!(map_key(0x0A02_0000), "m10_02_00_00");
        assert_eq!(map_raw("m12_00_00_01"), Some(0x0C00_0001));
        for l in locations() {
            assert!(map_raw(&l.map).is_some(), "{}", l.map);
        }
    }

    #[test]
    fn tables_load() {
        assert!(locations().len() > 150);
        assert!(locations().iter().any(|l| l.kind == "Bonfire" && l.name.contains("Firelink")));
        assert_eq!(npcs().len(), 42);
        assert!(npcs().iter().all(|n| (n.first..=n.last).contains(&n.start)));
        assert_eq!(bosses().len(), 26);
        assert!(respawns().iter().any(|r| r.0 == 1022960));
    }

    /// Synthetic slot: character block, flag region and position block in DSR order.
    #[test]
    fn locate_and_edit_synthetic() {
        let mut d = vec![0u8; 0x40000];
        let base = 0xA0;
        for (i, u) in "Oscar".encode_utf16().enumerate() {
            d[base + ds1char::NAME + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        write_uint(&mut d, base - 0x88, 4, 0x0A02_0000).unwrap();
        let deaths = 0x1F1DC;
        write_uint(&mut d, deaths, 4, 3).unwrap();
        write_uint(&mut d, deaths + 4, 4, u32::MAX).unwrap();
        write_uint(&mut d, deaths + 8, 4, 1022960).unwrap();
        let pos = deaths + 0x11 + FLAG_REGION + 0x100;
        write_uint(&mut d, pos - 12, 4, u32::MAX).unwrap();
        for (i, v) in [-49.5f32, -60.1, 57.9, 1.0].iter().enumerate() {
            write_uint(&mut d, pos + i * 4, 4, v.to_bits()).unwrap();
        }
        let c = Character { base, name: "Oscar".into() };
        let a = locate(&d, &c).unwrap();
        assert_eq!((a.deaths, a.flags, a.pos), (deaths, deaths + 0x11, pos));

        let l = find_location("Anor Londo (Interior Bonfire)").unwrap();
        warp(&mut d, &a, l).unwrap();
        let p = place(&d, &a);
        assert_eq!(map_key(p.map), "m15_01_00_00");
        assert!((p.pos[0] - l.pos[0]).abs() < 0.01);

        set_respawn(&mut d, &a, 1512961).unwrap();
        assert_eq!(respawn(&d, &a), 1512961);

        let solaire = find_npc("Solaire").unwrap();
        set_flag(&mut d, &a, 1005, true).unwrap();
        assert_eq!(npc_status(&d, &a, solaire), "Dead");
        revive_npc(&mut d, &a, solaire).unwrap();
        assert_eq!(npc_state(&d, &a, solaire), vec![1000]);

        let (taurus, _) = find_boss("Taurus").unwrap();
        set_boss(&mut d, &a, taurus, true).unwrap();
        assert!(boss_dead(&d, &a, taurus));
        set_boss(&mut d, &a, taurus, false).unwrap();
        assert!(!boss_dead(&d, &a, taurus));
    }
}
