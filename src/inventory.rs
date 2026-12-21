//! Inventory discovery. Instead of hard-coding per-patch offsets, look for
//! evenly spaced runs of u32 values that are real item ids from the game's
//! item table. The item table is the oracle: random data does not form long
//! stride-aligned runs of valid, distinct item ids.

use crate::games::Game;
use crate::items::{Cat, Hit, ItemDb};
use crate::scan::{read_uint, write_uint};
use anyhow::{bail, Result};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Table {
    pub stride: usize,
    /// Offset of the first slot's id field.
    pub first: usize,
    pub slots: usize,
    pub hits: usize,
    /// Quantity field position relative to the id field.
    pub qty_delta: Option<isize>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id_off: usize,
    pub raw: u32,
    pub hit: Option<Hit>,
    pub qty: Option<u32>,
}

impl Entry {
    pub fn qty_off(&self, t: &Table) -> Option<usize> {
        t.qty_delta.and_then(|d| usize::try_from(self.id_off as isize + d).ok())
    }
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    read_uint(d, o, 4).unwrap_or(0)
}

fn lookup_with_cat_field(d: &[u8], db: &ItemDb, id_off: usize) -> Option<Hit> {
    let raw = u32_at(d, id_off);
    let hit = db.lookup(raw)?;
    // DS1 stores the category in a separate u32 just before the id.
    if !hit.tagged && db.game == Game::Ds1r && id_off >= 4 {
        let cat = u32_at(d, id_off - 4);
        if cat & 0x0FFF_FFFF == 0 && cat != 0 {
            if let Some(h) = db.lookup(cat | raw) {
                return Some(h);
            }
        }
    }
    Some(hit)
}

pub fn discover(d: &[u8], db: &ItemDb) -> Vec<Table> {
    let n = d.len() / 4;
    let hit: Vec<bool> = (0..n).map(|i| db.lookup(u32_at(d, i * 4)).is_some()).collect();
    let empty = |i: usize| {
        let v = u32_at(d, i * 4);
        v == 0 || v == u32::MAX
    };
    let mut runs: Vec<Table> = Vec::new();
    for s4 in 2..=16usize {
        let mut covered = vec![false; n];
        for i in 0..n {
            if !hit[i] || covered[i] {
                continue;
            }
            let (mut j, mut last, mut hits, mut misses) = (i, i, 0usize, 0usize);
            let mut distinct = HashSet::new();
            while j < n {
                if hit[j] {
                    hits += 1;
                    last = j;
                    misses = 0;
                    distinct.insert(u32_at(d, j * 4));
                } else if empty(j) {
                    misses += 1;
                    if misses > 8 {
                        break;
                    }
                } else {
                    break;
                }
                covered[j] = true;
                j += s4;
            }
            let slots = (last - i) / s4 + 1;
            if hits >= 6 && distinct.len() >= 4 && hits * 2 >= slots {
                runs.push(Table { stride: s4 * 4, first: i * 4, slots, hits, qty_delta: None });
            }
        }
    }
    runs.sort_by(|a, b| b.hits.cmp(&a.hits).then(a.stride.cmp(&b.stride)));
    let mut out: Vec<Table> = Vec::new();
    for r in runs {
        let end = r.first + (r.slots - 1) * r.stride + 4;
        let overlaps = out.iter().any(|t| {
            let te = t.first + (t.slots - 1) * t.stride + 4;
            r.first < te && t.first < end
        });
        if !overlaps {
            out.push(r);
        }
    }
    for t in out.iter_mut() {
        let all: Vec<usize> = (0..t.slots).map(|k| t.first + k * t.stride).filter(|&o| hit[o / 4]).collect();
        // Weapons/armor may keep durability (a float) where goods keep a count,
        // so detect the quantity field from goods when there are enough of them.
        let goods: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&o| lookup_with_cat_field(d, db, o).map_or(false, |h| h.cat == Cat::Goods))
            .collect();
        let ids = if goods.len() >= 4 { goods } else { all };
        let mut best = None;
        for delta in [4isize, 8, -4, 12, -8] {
            if delta.unsigned_abs() + 4 > t.stride {
                continue;
            }
            let ok = ids
                .iter()
                .filter(|&&o| {
                    usize::try_from(o as isize + delta).ok().map_or(false, |q| (1..=9999).contains(&u32_at(d, q)))
                })
                .count();
            if ok * 10 >= ids.len() * 4 && best.map_or(true, |(_, b)| ok > b) {
                best = Some((delta, ok));
            }
        }
        t.qty_delta = best.map(|b| b.0);
    }
    out.truncate(32);
    out
}

/// The item at an id field, as `entries` names it (DS2 shows its upgrade level).
pub fn lookup_at(d: &[u8], db: &ItemDb, id_off: usize) -> Option<Hit> {
    let mut hit = lookup_with_cat_field(d, db, id_off)?;
    if db.game == Game::Ds2 && matches!(hit.cat, Cat::Weapon | Cat::Armor) {
        if let Some(l @ 1..=10) = read_uint(d, id_off + 12, 1) {
            hit.name = format!("{} +{l}", hit.name);
        }
    }
    Some(hit)
}

pub fn entries(d: &[u8], db: &ItemDb, t: &Table) -> Vec<Entry> {
    (0..t.slots)
        .map(|k| {
            let id_off = t.first + k * t.stride;
            let hit = if t.stride == 16 { lookup_at(d, db, id_off) } else { lookup_with_cat_field(d, db, id_off) };
            let mut e = Entry { id_off, raw: u32_at(d, id_off), hit, qty: None };
            e.qty = e.qty_off(t).and_then(|q| read_uint(d, q, 4)).filter(|q| (1..=9999).contains(q));
            e
        })
        .collect()
}

/// Replacing is only offered where the inventory record is self-contained:
/// DS1 (no item-handle table) and stackable goods elsewhere.
pub fn can_replace(game: Game, cat: Cat) -> bool {
    game == Game::Ds1r || cat == Cat::Goods
}

pub fn set_qty(d: &mut [u8], t: &Table, e: &Entry, qty: u32) -> Result<()> {
    let Some(q) = e.qty_off(t) else { bail!("no quantity field detected for this table") };
    if !(1..=9999).contains(&qty) {
        bail!("quantity must be 1-9999");
    }
    write_uint(d, q, 4, qty)
}

pub fn replace(d: &mut [u8], db: &ItemDb, t: &Table, e: &Entry, cat: Cat, id: u32) -> Result<()> {
    let Some(old) = &e.hit else { bail!("slot does not hold a known item") };
    if old.cat != cat {
        bail!("can only replace with an item of the same category ({})", old.cat.label());
    }
    if !can_replace(db.game, cat) {
        bail!("{} entries in this game are linked to a separate item-handle table; replacing them could corrupt the save", cat.label());
    }
    let already = entries(d, db, t).iter().any(|x| x.hit.as_ref().map_or(false, |h| h.cat == cat && h.id == id));
    if already && cat == Cat::Goods {
        bail!("that item is already in this inventory; change its quantity instead");
    }
    let new_raw = if old.tagged { cat.bits() | id } else { id };
    // A handle that mirrors the id (e.g. 0xB0000000 | goods id) must follow it.
    if e.id_off >= 4 {
        let h = u32_at(d, e.id_off - 4);
        if h >> 28 >= 8 && h & 0x0FFF_FFFF == old.id & 0x0FFF_FFFF {
            write_uint(d, e.id_off - 4, 4, (h & 0xF000_0000) | (id & 0x0FFF_FFFF))?;
        }
    }
    if db.game == Game::Ds1r {
        let ix = read_uint(d, e.id_off + 8, 4).unwrap_or(0) & 0xFFF;
        write_uint(d, e.id_off, 4, new_raw)?;
        crate::ds1char::sync_equipped(d, ix, e.raw, new_raw)?;
        return Ok(());
    }
    write_uint(d, e.id_off, 4, new_raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::db;

    fn put(d: &mut [u8], o: usize, v: u32) {
        d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// Sekiro / DS3 style records: handle | id(with category) | qty | index
    #[test]
    fn finds_and_edits_tagged_inventory() {
        let g = db(Game::Ds3);
        let mut d: Vec<u8> = (0..0x20000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let start = 0x8000;
        let goods = [500u32, 150, 117, 1003, 2000, 2001, 2002, 390];
        let goods: Vec<u32> = goods.iter().copied().filter(|&id| g.lookup(0x4000_0000 | id).is_some()).collect();
        assert!(goods.len() >= 6);
        for (k, id) in goods.iter().enumerate() {
            let o = start + k * 16;
            put(&mut d, o, 0xB000_0000 | id);
            put(&mut d, o + 4, 0x4000_0000 | id);
            put(&mut d, o + 8, 3 + k as u32);
            put(&mut d, o + 12, k as u32);
        }
        let tables = discover(&d, g);
        let t = tables.iter().find(|t| t.first == start + 4).expect("table found");
        assert_eq!(t.stride, 16);
        assert_eq!(t.qty_delta, Some(4));
        let es = entries(&d, g, t);
        assert_eq!(es[0].hit.as_ref().unwrap().name, "Ember");
        assert_eq!(es[0].qty, Some(3));
        set_qty(&mut d, t, &es[0], 99).unwrap();
        assert_eq!(u32_at(&d, start + 8), 99);
        let titanite_chunk = g.search("Titanite Chunk", Some(Cat::Goods), 1)[0].1;
        replace(&mut d, g, t, &es[0], Cat::Goods, titanite_chunk).unwrap();
        assert_eq!(u32_at(&d, start + 4), 0x4000_0000 | titanite_chunk);
        assert_eq!(u32_at(&d, start), 0xB000_0000 | titanite_chunk, "mirrored handle follows");
        assert!(replace(&mut d, g, t, &es[1], Cat::Goods, titanite_chunk).is_err(), "no duplicates");
    }

    /// DS1 style records: category | id | qty | ...
    #[test]
    fn finds_ds1_inventory_with_category_field() {
        let g = db(Game::Ds1r);
        let mut d = vec![0x5Au8; 0x10000];
        let start = 0x2000;
        let items = [(0x4000_0000u32, 200u32), (0, 100000), (0x2000_0000, 100), (0x4000_0000, 1070), (0, 309000), (0x4000_0000, 117), (0x4000_0000, 380)];
        for (k, (cat, id)) in items.iter().enumerate() {
            let o = start + k * 28;
            put(&mut d, o, *cat);
            put(&mut d, o + 4, *id);
            put(&mut d, o + 8, 1 + k as u32);
            for f in 3..7 {
                put(&mut d, o + f * 4, 0x7777_7777);
            }
        }
        let tables = discover(&d, g);
        let t = tables.iter().find(|t| t.first == start + 4).expect("table found");
        assert_eq!(t.stride, 28);
        let es = entries(&d, g, t);
        assert_eq!(es[0].hit.as_ref().unwrap().name, "Estus Flask");
        assert_eq!(es[2].hit.as_ref().unwrap().name, "Havel's Ring");
        assert_eq!(es[2].hit.as_ref().unwrap().cat, Cat::Ring);
    }

    #[test]
    fn random_data_has_no_tables() {
        let d: Vec<u8> = (0..0x40000u32).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect();
        for game in Game::ALL {
            assert!(discover(&d, db(game)).is_empty(), "{game:?}");
        }
    }
}
