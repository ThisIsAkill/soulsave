//! Tools that work across games: backup history, presets, item bundles, save
//! comparison, character export/import, cross-game item search and the
//! load-screen roster (name and play time) for DS2 and DS3.

use crate::additem;
use crate::container::SaveFile;
use crate::games::Game;
use crate::inventory::{self, Table};
use crate::items::{db, Cat};
use crate::scan::{read_uint, scan_stats, write_uint, StatBlock};
use crate::world::{self, World};
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ backups

pub fn history_dir(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".soulsave-history");
    PathBuf::from(s)
}

/// UTC timestamp "YYYY-MM-DD_HH-MM-SS" without a date library.
fn stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Copy `bytes` (the file as it was on disk) into the history folder.
pub fn snapshot(p: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let dir = history_dir(p);
    std::fs::create_dir_all(&dir)?;
    let mut out = dir.join(stamp());
    let mut n = 1;
    while out.exists() {
        n += 1;
        out = dir.join(format!("{}-{n}", stamp()));
    }
    std::fs::write(&out, bytes)?;
    Ok(out)
}

/// Saved versions, newest first: (path, label, size).
pub fn history(p: &Path) -> Vec<(PathBuf, String, u64)> {
    let mut v: Vec<(PathBuf, String, u64)> = std::fs::read_dir(history_dir(p))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| (e.path(), format!("{} UTC", e.file_name().to_string_lossy().replace('_', " ")), m.len()))
        })
        .collect();
    let first = crate::container::backup_path(p);
    if let Ok(m) = std::fs::metadata(&first) {
        v.push((first, "original (before SoulSave's first save)".into(), m.len()));
    }
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v
}

/// Put an earlier version back. The current file goes into the history first.
pub fn restore(p: &Path, version: &Path) -> Result<String> {
    let old = std::fs::read(version)?;
    SaveFile::from_bytes(p, old.clone()).map_err(|e| anyhow!("that version does not load: {e:#}"))?;
    let cur = std::fs::read(p)?;
    let kept = snapshot(p, &cur)?;
    std::fs::write(p, &old)?;
    Ok(format!("Restored {}. The version it replaced is kept at {}", version.display(), kept.display()))
}

// ------------------------------------------------------------------ presets

/// Set every stat of a block to `value` (99 = max) and keep Soul Level consistent.
pub fn max_stats(d: &mut [u8], b: &StatBlock, game: Game, value: u32) -> Result<()> {
    for f in &b.stats {
        write_uint(d, f.offset, f.width, value)?;
    }
    let lvl = b.stats.len() as i64 * value as i64 - b.layout.level_const;
    write_uint(d, b.level.offset, b.level.width, lvl.clamp(1, game.max_level() as i64) as u32)
}

/// Groups that are "places you can travel to".
pub fn is_travel_flag(f: &world::Flag) -> bool {
    f.group.starts_with("Bonfire") || f.group.starts_with("Sculptor")
}

/// Turn on every bonfire / idol / warp flag. Returns how many changed.
pub fn unlock_travel(d: &mut [u8], w: &World) -> usize {
    let mut n = 0;
    for f in w.flags.iter().filter(|f| is_travel_flag(f)) {
        if !f.is_on(d) && f.set(d, true).is_ok() {
            n += 1;
        }
    }
    n
}

/// Mark every boss defeated (only the flags that mean "defeated").
pub fn kill_all_bosses(d: &mut [u8], w: &World) -> usize {
    let mut n = 0;
    for f in w.flags.iter().filter(|f| world::is_boss_flag(f) && f.group != "Mini-bosses") {
        if !f.is_on(d) && f.set(d, true).is_ok() {
            n += 1;
        }
    }
    n
}

// ------------------------------------------------------------------ bundles

/// Items of a category whose name contains `filter`, skipping placeholder rows.
pub fn bundle(game: Game, cat: Cat, filter: &str) -> Vec<(Cat, u32, &'static str)> {
    db(game)
        .search(filter, Some(cat), 100_000)
        .into_iter()
        .filter(|r| {
            let n = r.2.to_lowercase();
            !(n.starts_with("unused") || n.contains("[unused]") || n.contains("dummy") || n.contains("cut content") || n.is_empty() || n.starts_with('?'))
        })
        .collect()
}

/// Ids (category, base id) already in any inventory table.
pub fn owned(sf: &SaveFile, game: Game) -> std::collections::HashSet<(Cat, u32)> {
    let idb = db(game);
    let mut s = std::collections::HashSet::new();
    for t in inventory::discover(&sf.data, idb) {
        for e in inventory::entries(&sf.data, idb, &t) {
            if let Some(h) = e.hit {
                s.insert((h.cat, h.id));
                if matches!(h.cat, Cat::Weapon | Cat::Armor) && game != Game::Ds2 {
                    s.insert((h.cat, h.id - h.id % 100));
                }
            }
        }
    }
    s
}

/// Add every item of `items` the character doesn't have. Stops when the table is full.
pub fn give_all(sf: &mut SaveFile, game: Game, table: &Table, items: &[(Cat, u32, &str)], qty: u32) -> Result<(usize, usize, Option<String>)> {
    let have = owned(sf, game);
    let (mut added, mut skipped) = (0, 0);
    for (cat, id, _name) in items {
        if have.contains(&(*cat, *id)) || !additem::can_add(game, *cat) {
            skipped += 1;
            continue;
        }
        let q = if *cat == Cat::Goods { qty } else { 1 };
        match additem::add(sf, game, table, *cat, *id, q) {
            Ok(_) => added += 1,
            Err(e) => return Ok((added, skipped, Some(format!("{e:#}")))),
        }
    }
    Ok((added, skipped, None))
}

// ------------------------------------------------------------------ compare

fn inv_summary(sf: &SaveFile, game: Game) -> BTreeMap<String, u64> {
    let idb = db(game);
    let mut m = BTreeMap::new();
    for t in inventory::discover(&sf.data, idb) {
        for e in inventory::entries(&sf.data, idb, &t) {
            if let Some(h) = e.hit {
                *m.entry(h.name).or_insert(0) += e.qty.unwrap_or(1) as u64;
            }
        }
    }
    m
}

/// Human-readable differences between two saves of the same game.
pub fn compare(a: &SaveFile, b: &SaveFile, game: Game) -> Vec<String> {
    let mut out = Vec::new();
    let (ba, bb) = (scan_stats(&a.data, game), scan_stats(&b.data, game));
    for (i, (x, y)) in ba.iter().zip(&bb).enumerate() {
        let who = x.name.clone().unwrap_or_else(|| format!("block {i}"));
        for (f, g) in x.stats.iter().chain(std::iter::once(&x.level)).chain(&x.extras).zip(y.stats.iter().chain(std::iter::once(&y.level)).chain(&y.extras)) {
            if f.value != g.value {
                out.push(format!("{who}: {} {} → {}", f.name, f.value, g.value));
            }
        }
    }
    if ba.len() != bb.len() {
        out.push(format!("Characters found: {} → {}", ba.len(), bb.len()));
    }
    for (fa, fb) in crate::scan::fixed_blocks(a, game).iter().zip(crate::scan::fixed_blocks(b, game)) {
        for (f, g) in fa.fields.iter().zip(&fb.fields) {
            if f.value != g.value {
                out.push(format!("{}: {} → {}", f.name, f.value, g.value));
            }
        }
    }
    let (wa, wb) = (world::worlds(a, game), world::worlds(b, game));
    for (x, y) in wa.iter().zip(&wb) {
        for (f, g) in x.flags.iter().zip(&y.flags) {
            let (p, q) = (f.is_on(&a.data), g.is_on(&b.data));
            if p != q {
                out.push(format!("{} / {}: {}", f.group, f.name, if q { "off → on" } else { "on → off" }));
            }
        }
    }
    let (ia, ib) = (inv_summary(a, game), inv_summary(b, game));
    for (k, v) in &ib {
        match ia.get(k) {
            None => out.push(format!("Item gained: {k} x{v}")),
            Some(o) if o != v => out.push(format!("Item {k}: x{o} → x{v}")),
            _ => {}
        }
    }
    for (k, v) in &ia {
        if !ib.contains_key(k) {
            out.push(format!("Item lost: {k} x{v}"));
        }
    }
    let n = a.data.len().min(b.data.len());
    let bytes = (0..n).filter(|&i| a.data[i] != b.data[i]).count() + a.data.len().abs_diff(b.data.len());
    out.push(format!("{bytes} byte(s) differ in total"));
    out
}

// ------------------------------------------------------------------ export / import

/// A plain-text character file: stats, extras and inventory.
pub fn export(sf: &SaveFile, game: Game, b: &StatBlock) -> String {
    let mut s = format!("soulsave-character 1\ngame\t{}\n", game.id());
    if let Some(n) = &b.name {
        s += &format!("name\t{n}\n");
    }
    for f in b.stats.iter().chain(&b.extras) {
        s += &format!("stat\t{}\t{}\n", f.name, f.value);
    }
    let idb = db(game);
    for t in inventory::discover(&sf.data, idb) {
        for e in inventory::entries(&sf.data, idb, &t) {
            if let Some(h) = e.hit {
                s += &format!("item\t{}\t{}\t{}\t{}\n", h.cat.label(), h.id, e.qty.unwrap_or(1), h.name);
            }
        }
    }
    s
}

/// Apply an exported character to block `b`: stats by name, then add the items it lacks.
pub fn import(sf: &mut SaveFile, game: Game, b: &StatBlock, table: &Table, text: &str) -> Result<String> {
    let mut lines = text.lines();
    if !lines.next().unwrap_or("").starts_with("soulsave-character") {
        bail!("not a SoulSave character file");
    }
    let mut stats = 0;
    let mut items: Vec<(Cat, u32, u32)> = Vec::new();
    for l in lines {
        let v: Vec<&str> = l.split('\t').collect();
        match v.as_slice() {
            ["game", g] if *g != game.id() => bail!("this file is for {g}, not {}", game.id()),
            ["stat", name, val, ..] => {
                if let (Some(f), Ok(val)) = (b.stats.iter().chain(&b.extras).find(|f| f.name == *name), val.parse::<u32>()) {
                    write_uint(&mut sf.data, f.offset, f.width, val)?;
                    stats += 1;
                }
            }
            ["item", cat, id, qty, ..] => {
                let cat = match *cat {
                    "Weapon" => Cat::Weapon,
                    "Armor" => Cat::Armor,
                    "Ring" => Cat::Ring,
                    _ => Cat::Goods,
                };
                items.push((cat, id.parse()?, qty.parse().unwrap_or(1)));
            }
            _ => {}
        }
    }
    // Keep Soul Level consistent with the imported stats.
    let fresh = scan_stats(&sf.data, game).into_iter().find(|x| x.base == b.base);
    if let Some(x) = fresh {
        let lvl = x.expected_level().clamp(1, game.max_level() as i64) as u32;
        write_uint(&mut sf.data, x.level.offset, x.level.width, lvl)?;
    }
    let have = owned(sf, game);
    let (mut added, mut failed) = (0, None);
    for (cat, id, qty) in items {
        if have.contains(&(cat, id)) {
            continue;
        }
        match additem::add(sf, game, table, cat, id, qty) {
            Ok(_) => added += 1,
            Err(e) => {
                failed = Some(format!("{e:#}"));
                break;
            }
        }
    }
    Ok(format!("{stats} stat(s) set, {added} item(s) added{}", failed.map(|e| format!("; stopped: {e}")).unwrap_or_default()))
}

// ------------------------------------------------------------------ cross-game search

pub fn search_all(q: &str, limit: usize) -> Vec<(Game, Cat, u32, &'static str)> {
    Game::ALL.iter().flat_map(|g| db(*g).search(q, None, limit).into_iter().map(move |(c, i, n)| (*g, c, i, n))).take(limit * 4).collect()
}

// ------------------------------------------------------------------ load-screen roster

/// One character on the load screen (the header file: `userdata0010` on PS4 for DS3,
/// entry 0 of DS2's `.sl2`).
#[derive(Clone, Debug)]
pub struct RosterEntry {
    pub slot: usize,
    pub name: String,
    pub name_off: usize,
    pub time_off: usize,
}

fn utf16_name(d: &[u8], o: usize) -> Option<String> {
    let units: Vec<u16> = (0..16).map_while(|i| read_uint(d, o + i * 2, 2).map(|v| v as u16)).take_while(|u| *u != 0).collect();
    if units.is_empty() || units.len() > 16 {
        return None;
    }
    let s = String::from_utf16(&units).ok()?;
    s.chars().all(|c| !c.is_control()).then_some(s)
}

/// Layout per game: (first name offset, stride, play-time offset in the record,
/// occupancy byte offset or none). From sl2-analyzer's measured roster tables.
fn roster_layout(game: Game) -> Option<(usize, usize, usize, Option<usize>)> {
    match game {
        Game::Ds3 => Some((4254, 554, 38, Some(4244))),
        Game::Ds2 => Some((1286, 496, 66, None)),
        _ => None,
    }
}

/// Find the roster in any region of the file (or the whole file), trying small
/// framing shifts, and require every listed slot to hold a readable name.
pub fn roster(sf: &SaveFile, game: Game) -> Vec<RosterEntry> {
    let Some((first, stride, time, occ)) = roster_layout(game) else { return vec![] };
    let mut starts: Vec<usize> = sf.regions.iter().map(|r| r.payload_start()).collect();
    starts.push(0);
    starts.dedup();
    let mut best: Vec<RosterEntry> = Vec::new();
    for s in starts {
        // -296: DS2's PS4 header (userdata0000) has the list 296 bytes earlier than the PC .sl2,
        // measured on a decrypted PS4 save.
        for shift in [0isize, -4, 4, 16, -16, -296] {
            // Shift the layout, not the region start: a negative shift is fine while the
            // first record still lands inside the file.
            let Some(first) = first.checked_add_signed(shift) else { continue };
            let occ = occ.and_then(|o| o.checked_add_signed(shift));
            let base = s;
            let mut v = Vec::new();
            let mut bad = false;
            for i in 0..10 {
                let o = base + first + stride * i;
                let used = match occ {
                    Some(oc) => match read_uint(&sf.data, base + oc + i, 1) {
                        Some(1) => true,
                        Some(0) => false,
                        _ => {
                            bad = true;
                            break;
                        }
                    },
                    None => utf16_name(&sf.data, o).is_some(),
                };
                if !used {
                    continue;
                }
                match utf16_name(&sf.data, o) {
                    Some(name) if read_uint(&sf.data, o + time, 4).is_some() => v.push(RosterEntry { slot: i, name, name_off: o, time_off: o + time }),
                    _ => {
                        bad = true;
                        break;
                    }
                }
            }
            if !bad && v.len() > best.len() {
                best = v;
            }
        }
    }
    best
}

pub fn set_roster_name(d: &mut [u8], e: &RosterEntry, name: &str) -> Result<()> {
    let units: Vec<u16> = name.encode_utf16().collect();
    if units.is_empty() || units.len() > 15 {
        bail!("name must be 1-15 characters");
    }
    for i in 0..16 {
        write_uint(d, e.name_off + i * 2, 2, *units.get(i).unwrap_or(&0) as u32)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_shape() {
        let s = stamp();
        assert_eq!(s.len(), 19);
        assert!(s.starts_with("20"));
    }

    #[test]
    fn history_and_restore() {
        let dir = std::env::temp_dir().join(format!("soulsave-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("userdata0000");
        std::fs::write(&p, vec![1u8; 4096]).unwrap();
        let snap = snapshot(&p, &[1u8; 4096]).unwrap();
        std::fs::write(&p, vec![2u8; 4096]).unwrap();
        assert_eq!(history(&p).len(), 1);
        restore(&p, &snap).unwrap();
        assert_eq!(std::fs::read(&p).unwrap()[0], 1);
        assert_eq!(history(&p).len(), 2, "the replaced version is kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ds3_roster_found() {
        let mut d = vec![0u8; 0x8000];
        d[4244 + 2] = 1;
        let o = 4254 + 554 * 2;
        for (i, u) in "Oscar".encode_utf16().enumerate() {
            d[o + i * 2..o + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        d[o + 38..o + 42].copy_from_slice(&3600u32.to_le_bytes());
        let sf = SaveFile::from_bytes(Path::new("userdata0010"), d).unwrap();
        let r = roster(&sf, Game::Ds3);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].slot, r[0].name.as_str()), (2, "Oscar"));
        assert_eq!(read_uint(&sf.data, r[0].time_off, 4), Some(3600));
    }

    #[test]
    fn search_spans_games() {
        let r = search_all("Estus", 50);
        assert!(r.iter().any(|x| x.0 == Game::Ds1r) && r.iter().any(|x| x.0 == Game::Ds3));
    }

    #[test]
    fn bundle_skips_placeholders() {
        let rings = bundle(Game::Ds1r, Cat::Ring, "");
        assert!(rings.len() > 30);
        assert!(rings.iter().all(|r| !r.2.to_lowercase().starts_with("unused")));
    }
}
