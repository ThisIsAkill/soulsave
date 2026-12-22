//! Adding brand-new items. Formats from alfizari's MIT/Apache-licensed editors
//! (DS1R, DS2, DS3, Sekiro), cross-checked by our own scanners:
//!
//! * DS1R: 28-byte records `cat | id | qty | index | 1 | durability | 0`, empty =
//!   `FFFFFFFF FFFFFFFF`; two counters at fixed distances from the stat block.
//! * DS2: 16-byte records `id | unk | qty-or-durability(f32) | 0`, empty = zero.
//! * DS3 / Sekiro: 16-byte records `handle | id | qty | index`; goods/rings use a
//!   handle that mirrors the id, weapons/armor point into the gaitem table.
//!
//! Every writer refuses unless the save itself confirms the expected layout,
//! and works on a copy that is only committed after re-parsing it.

use crate::container::SaveFile;
use crate::games::Game;
use crate::inventory::{self, Entry, Table};
use crate::reinforce;
use crate::items::{db, Cat, ItemDb};
use crate::scan::{read_uint, scan_stats, write_uint};
use anyhow::{bail, ensure, Result};
use std::collections::HashMap;

fn u32_at(d: &[u8], o: usize) -> u32 {
    read_uint(d, o, 4).unwrap_or(0)
}

fn rand_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish() as u32
}

/// Index field: low 12 bits = sort position, rest = per-item random tag.
fn next_index(existing: impl Iterator<Item = u32>, nibbles: &[u32]) -> u32 {
    let next = existing.map(|i| i & 0xFFF).max().unwrap_or(0) + 1;
    let r = rand_u32();
    let nib = nibbles[(r as usize) % nibbles.len()];
    (next & 0xFFF) | (nib << 12) | (r & 0xFFFF_0000)
}

fn inc_u16(d: &mut [u8], off: usize) -> Result<()> {
    let v = read_uint(d, off, 2).ok_or_else(|| anyhow::anyhow!("counter outside file"))?;
    write_uint(d, off, 2, (v + 1) & 0xFFFF)
}

pub fn can_add(game: Game, cat: Cat) -> bool {
    !(game == Game::Sekiro && cat != Cat::Goods)
}

/// Add `id` (without category bits) to the inventory `table`.
/// Returns a description of what was written.
pub fn add(sf: &mut SaveFile, game: Game, table: &Table, cat: Cat, id: u32, qty: u32) -> Result<String> {
    add_inner(sf, game, table, cat, id, qty, 0)
}

/// Add a weapon or armor already reinforced: `infusion` and `level` must be valid
/// for the item (see `reinforce::options`).
pub fn add_reinforced(sf: &mut SaveFile, game: Game, table: &Table, cat: Cat, id: u32, qty: u32, infusion: u32, level: u32) -> Result<String> {
    if infusion == 0 && level == 0 {
        return add(sf, game, table, cat, id, qty);
    }
    let new_id = reinforce::make_id(game, cat, id, infusion, level)?;
    match game {
        Game::Ds2 => add_inner(sf, game, table, cat, new_id, qty, level),
        _ => add_inner(sf, game, table, cat, new_id, qty, 0),
    }
}

/// Current (infusion, level) of an inventory entry.
pub fn current_reinforce(d: &[u8], game: Game, e: &Entry) -> (u32, u32) {
    let Some(h) = &e.hit else { return (0, 0) };
    match game {
        Game::Ds2 => (0, read_uint(d, e.id_off + 12, 1).unwrap_or(0)),
        _ => {
            let (_, inf, lvl) = reinforce::split(game, h.cat, h.id);
            (inf, lvl)
        }
    }
}

/// Change the upgrade level / infusion of a weapon or armor already in the inventory.
pub fn set_reinforce(sf: &mut SaveFile, game: Game, table: &Table, e: &Entry, infusion: u32, level: u32) -> Result<String> {
    let idb = db(game);
    let Some(h) = e.hit.clone() else { bail!("slot does not hold a known item") };
    ensure!(matches!(h.cat, Cat::Weapon | Cat::Armor), "only weapons and armor can be reinforced");
    ensure!(reinforce::options(game, h.cat, h.id).upgradable(), "{} can't be reinforced", h.name);
    let mut work = sf.data.clone();
    let new_id = reinforce::make_id(game, h.cat, h.id, infusion, level)?;
    ensure!(read_uint(&work, e.id_off, 4) == Some(e.raw), "inventory changed since it was read; reopen the tab");
    match game {
        Game::Ds2 => {
            ensure!(table.stride == 16, "unexpected DS2 record size");
            write_uint(&mut work, e.id_off + 12, 1, level)?;
        }
        Game::Ds1r => {
            ensure!(e.raw == h.id, "unexpected DS1 record layout");
            let ix = crate::ds1char::index_of(&work, e);
            write_uint(&mut work, e.id_off, 4, new_id)?;
            // An equipped item's id is repeated in the equipment table.
            crate::ds1char::sync_equipped(&mut work, ix, e.raw, new_id)?;
        }
        Game::Ds3 => {
            ensure!(h.cat == Cat::Weapon, "DS3 armor can't be reinforced");
            let l = ds3_locate(&work, sf, idb, table)?;
            ds3_check_links(&work, &l)?;
            let handle = u32_at(&work, e.id_off - 4);
            let rec = l.ga.recs.iter().find(|r| r.3 == 60 && r.1 == handle && r.2 == e.raw).ok_or_else(|| anyhow::anyhow!("weapon not found in the item-handle table; refusing"))?;
            write_uint(&mut work, rec.0 + 4, 4, new_id)?;
            write_uint(&mut work, e.id_off, 4, new_id)?;
            let l2 = ds3_locate(&work, sf, idb, table)?;
            ds3_check_links(&work, &l2)?;
        }
        Game::Sekiro => bail!("Sekiro items have no upgrade levels"),
    }
    let after = inventory::lookup_at(&work, idb, e.id_off).ok_or_else(|| anyhow::anyhow!("internal check failed: item unreadable after the change (nothing was changed)"))?;
    sf.data = work;
    let shown = if game == Game::Ds2 { format!("{} +{level}", after.name) } else { after.name };
    Ok(format!("{} is now {shown} (unsaved)", h.name))
}

fn add_inner(sf: &mut SaveFile, game: Game, table: &Table, cat: Cat, id: u32, qty: u32, ds2_level: u32) -> Result<String> {
    ensure!((1..=999).contains(&qty), "quantity must be 1-999");
    let idb = db(game);
    let name = idb
        .search(&id.to_string(), Some(cat), 1)
        .first()
        .map(|r| r.2.to_string())
        .or_else(|| idb.get(cat, id).map(|h| h.name))
        .ok_or_else(|| anyhow::anyhow!("{} id {id} is not in the {} item table", cat.label(), game.name()))?;
    ensure!(can_add(game, cat), "{}s cannot be added in {} yet (they live in its item-handle table)", cat.label(), game.name());
    // The caller's table may predate earlier edits; rescan it.
    let fresh = inventory::discover(&sf.data, idb).into_iter().find(|x| x.first == table.first && x.stride == table.stride);
    let table = fresh.as_ref().unwrap_or(table);
    if cat == Cat::Goods {
        let dup = inventory::entries(&sf.data, idb, table).into_iter().find(|e| e.hit.as_ref().map_or(false, |h| h.cat == cat && h.id == id));
        if dup.is_some() {
            bail!("{name} is already in this inventory; change its quantity instead");
        }
    }
    let mut work = sf.data.clone();
    let msg = match game {
        Game::Ds2 => add_ds2(&mut work, idb, table, cat, id, qty, ds2_level)?,
        Game::Ds1r => add_ds1(&mut work, idb, table, cat, id, qty)?,
        Game::Ds3 => add_ds3(&mut work, sf, idb, table, cat, id, qty)?,
        Game::Sekiro => add_sekiro(&mut work, sf, idb, table, cat, id, qty)?,
    };
    // Final check: the item must now be visible to the scanner, with nothing else lost.
    let before = inventory::entries(&sf.data, idb, table).iter().filter(|e| e.hit.is_some()).count();
    let found = inventory::discover(&work, idb)
        .into_iter()
        .map(|t| inventory::entries(&work, idb, &t))
        .find(|es| es.iter().any(|e| e.hit.as_ref().map_or(false, |h| h.cat == cat && h.id == id)) && es.iter().filter(|e| e.hit.is_some()).count() > before);
    ensure!(found.is_some(), "internal check failed: the new item does not show up after writing (nothing was changed)");
    sf.data = work;
    Ok(format!("Added {name} x{qty}: {msg} (unsaved)"))
}

// ---------------------------------------------------------------- DS2

fn add_ds2(d: &mut [u8], idb: &ItemDb, t: &Table, cat: Cat, id: u32, qty: u32, level: u32) -> Result<String> {
    ensure!(t.stride == 16, "DS2 inventory table should have 16-byte records (found {})", t.stride);
    let mut slot = None;
    let mut example: Option<(u32, u32)> = None;
    for k in 0..3839 {
        let r = t.first + k * 16;
        let Some(rec) = d.get(r..r + 16) else { break };
        if rec.iter().all(|&b| b == 0) {
            slot.get_or_insert(r);
            continue;
        }
        match idb.lookup(u32_at(d, r)) {
            Some(h) => {
                if h.cat == cat && example.is_none() {
                    example = Some((u32_at(d, r + 4), u32_at(d, r + 8)));
                }
            }
            None => break,
        }
    }
    let Some(r) = slot else { bail!("no empty inventory slot found") };
    let (unk, third) = match cat {
        Cat::Goods => (0, qty),
        _ => example.map(|(_, dur)| (0, dur)).unwrap_or(match cat {
            Cat::Weapon => (0, 40.0f32.to_bits()),
            Cat::Armor => (0, 255.0f32.to_bits()),
            _ => (0, 120.0f32.to_bits()),
        }),
    };
    let reinf = if matches!(cat, Cat::Weapon | Cat::Armor) { level } else { 0 };
    for (i, v) in [id, unk, third, reinf].into_iter().enumerate() {
        write_uint(d, r + i * 4, 4, v)?;
    }
    Ok(format!("wrote slot @0x{r:X}"))
}

// ---------------------------------------------------------------- DS1R

fn add_ds1(d: &mut [u8], idb: &ItemDb, t: &Table, cat: Cat, id: u32, qty: u32) -> Result<String> {
    ensure!(t.stride == 28 && t.first >= 4, "DS1 inventory table should have 28-byte records (found {})", t.stride);
    // Counters live at fixed distances from the character's stat block; require
    // the block whose name check passed and which precedes this inventory.
    let block = scan_stats(d, Game::Ds1r)
        .into_iter()
        .filter(|b| b.name.is_some() && b.layout.labelled && b.base < t.first)
        .max_by_key(|b| b.base)
        .ok_or_else(|| anyhow::anyhow!("could not confirm the character's stat block (name check) before this inventory"))?;
    let c1 = block.base + 0x2C4;
    let c2 = block.base + 0xE2D0;
    let (v1, v2) = (read_uint(d, c1, 2).unwrap_or(0), read_uint(d, c2, 4).unwrap_or(u32::MAX));
    ensure!(v1 < 0xFFFF && v2 < 100_000, "inventory counters look wrong (0x{v1:X}, 0x{v2:X}); refusing");
    let start = t.first - 4;
    let mut slot = None;
    let mut indices = Vec::new();
    let mut example: Option<[u32; 3]> = None;
    for k in 0..4096 {
        let r = start + k * 28;
        if r + 28 > d.len() {
            break;
        }
        let (c, i) = (u32_at(d, r), u32_at(d, r + 4));
        if c == u32::MAX && i == u32::MAX {
            slot.get_or_insert(r);
            continue;
        }
        match idb.lookup(c | i) {
            Some(h) => {
                indices.push(u32_at(d, r + 12));
                if h.cat == cat && example.is_none() {
                    example = Some([u32_at(d, r + 16), u32_at(d, r + 20), u32_at(d, r + 24)]);
                }
            }
            None => break,
        }
    }
    let Some(r) = slot else { bail!("no empty inventory slot found") };
    let tail = example.unwrap_or([1, 0xC8, 0]);
    let index = next_index(indices.into_iter(), &[0x0, 0x2, 0x4, 0x6, 0x8, 0xA, 0xC, 0xE, 0xF]);
    let q = if cat == Cat::Goods { qty } else { 1 };
    for (i, v) in [cat.bits(), id, q, index, tail[0], tail[1], tail[2]].into_iter().enumerate() {
        write_uint(d, r + i * 4, 4, v)?;
    }
    inc_u16(d, c1)?;
    write_uint(d, c2, 4, v2 + 1)?;
    Ok(format!("wrote slot @0x{r:X}, updated counters"))
}

// ---------------------------------------------------------------- DS3

const DS3_GA_SLOTS: usize = 6144;
const DS3_WEAPON_PAYLOAD: [u8; 52] = [
    0x4B, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0,
    0x80, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0,
];
const DS3_ARMOR_PAYLOAD: [u8; 52] = [
    0x68, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0,
    0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0,
];

pub(crate) struct Ga {
    /// (offset, handle, id, size)
    pub recs: Vec<(usize, u32, u32, usize)>,
    pub end: usize,
}

/// Parse the DS3 item-handle table that starts at `start` (slot + 0x70 on PC,
/// slot + 0x6C in a PS4 userdata file).
pub(crate) fn ds3_ga(d: &[u8], start: usize, idb: &ItemDb) -> Option<Ga> {
    let mut off = start;
    let mut recs = Vec::with_capacity(DS3_GA_SLOTS);
    for _ in 0..DS3_GA_SLOTS {
        let (h, id) = (read_uint(d, off, 4)?, read_uint(d, off + 4, 4)?);
        let size = if h != 0 && matches!(h >> 28, 8 | 9) { 60 } else { 8 };
        recs.push((off, h, id, size));
        off += size;
    }
    if off > d.len() {
        return None;
    }
    let wa: Vec<_> = recs.iter().filter(|r| r.3 == 60).collect();
    let known = wa.iter().filter(|r| idb.lookup(r.2).is_some()).count();
    (!wa.is_empty() && known * 10 >= wa.len() * 9).then_some(Ga { recs, end: off })
}

struct Ds3 {
    base: usize,
    slot_end: usize,
    ga: Ga,
    inv: usize,
}

const DS3_INV_SLOTS: usize = 0x7800 / 16;

fn ds3_locate(d: &[u8], sf: &SaveFile, idb: &ItemDb, t: &Table) -> Result<Ds3> {
    let mut cands = Vec::new();
    for (s, e) in sf.slots() {
        cands.push((s + 0x70, e));
        cands.push((s + 0x6C, e));
    }
    for (base, slot_end) in cands {
        let Some(ga) = ds3_ga(d, base, idb) else { continue };
        let inv = ga.end + 0x13F + 0x1DD;
        if t.first >= inv && t.first < inv + 0x8808 {
            return Ok(Ds3 { base, slot_end, ga, inv });
        }
    }
    bail!("could not confirm the DS3 item-handle table for this inventory; refusing to add")
}

fn ds3_check_links(d: &[u8], l: &Ds3) -> Result<(usize, usize)> {
    let ga: HashMap<u32, u32> = l.ga.recs.iter().filter(|r| r.3 == 60).map(|r| (r.1, r.2)).collect();
    let (mut linked, mut empty) = (0, 0);
    for k in 0..DS3_INV_SLOTS {
        let r = l.inv + k * 16;
        let (h, id) = (u32_at(d, r), u32_at(d, r + 4));
        if h == 0 {
            if id == 0 || id == u32::MAX {
                empty += 1;
            }
            continue;
        }
        if matches!(h >> 28, 8 | 9) {
            ensure!(ga.get(&h) == Some(&id), "inventory slot @0x{r:X} does not match the handle table; refusing");
            linked += 1;
        }
    }
    Ok((linked, empty))
}

fn ds3_first_empty(d: &[u8], inv: usize) -> Option<usize> {
    (0..DS3_INV_SLOTS).map(|k| inv + k * 16).find(|&r| u32_at(d, r) == 0 && matches!(u32_at(d, r + 4), 0 | u32::MAX))
}

fn ds3_indices(d: &[u8], inv: usize) -> impl Iterator<Item = u32> + '_ {
    (0..DS3_INV_SLOTS).map(move |k| inv + k * 16).filter(move |&r| u32_at(d, r) != 0).map(move |r| u32_at(d, r + 12))
}

fn add_ds3(d: &mut Vec<u8>, sf: &SaveFile, idb: &ItemDb, t: &Table, cat: Cat, id: u32, qty: u32) -> Result<String> {
    let l = ds3_locate(d, sf, idb, t)?;
    let (_, empty) = ds3_check_links(d, &l)?;
    ensure!(empty >= 2, "inventory is full");
    let tagged = cat.bits() | id;
    match cat {
        Cat::Goods | Cat::Ring => {
            let r = ds3_first_empty(d, l.inv).unwrap();
            let handle = if cat == Cat::Goods { 0xB000_0000 } else { 0xA000_0000 } | (id & 0x00FF_FFFF);
            let index = next_index(ds3_indices(d, l.inv), &(0..16).collect::<Vec<_>>());
            let q = if cat == Cat::Goods { qty } else { 1 };
            for (i, v) in [handle, tagged, q, index].into_iter().enumerate() {
                write_uint(d, r + i * 4, 4, v)?;
            }
            inc_u16(d, l.inv - 4)?;
            inc_u16(d, l.inv + 0x8808)?;
            Ok(format!("wrote slot @0x{r:X}, updated counters"))
        }
        Cat::Weapon | Cat::Armor => {
            let kind = if cat == Cat::Weapon { 8 } else { 9 };
            // Upper half of the handle as the game writes it for this kind.
            let mut hi: HashMap<u32, usize> = HashMap::new();
            for r in l.ga.recs.iter().filter(|r| r.3 == 60 && r.1 >> 28 == kind) {
                *hi.entry(r.1 & 0xFFFF_0000).or_default() += 1;
            }
            let hi = hi.into_iter().max_by_key(|e| e.1).map(|e| e.0).ok_or_else(|| {
                anyhow::anyhow!("no existing {} in the handle table to copy the format from", cat.label())
            })?;
            let ga_index = l.ga.recs.iter().filter(|r| r.1 != 0).map(|r| r.1 & 0xFFFF).max().unwrap_or(0) + 1;
            ensure!(ga_index <= 0xFFFF, "handle table is out of indices");
            let handle = hi | ga_index;
            let empties: Vec<usize> = l.ga.recs.iter().filter(|r| r.1 == 0).map(|r| r.0).collect();
            ensure!(empties.len() >= 5, "item-handle table is full");
            // The slot keeps its size: 52 bytes of zero padding near its end are removed.
            let cut = l.slot_end.checked_sub(0x34 + 0xD).filter(|&c| c > l.inv + 0x8808).ok_or_else(|| anyhow::anyhow!("slot too small"))?;
            ensure!(d[cut..cut + 0x34].iter().all(|&b| b == 0), "adding a new weapon or armor piece needs 52 free bytes at the end of the character slot, and this save has none there (DS3 PS4 saves are laid out differently from PC). Nothing was changed. Goods and rings can still be added, and owned weapons can be reinforced or swapped");
            let mut rec = Vec::with_capacity(60);
            rec.extend_from_slice(&handle.to_le_bytes());
            rec.extend_from_slice(&tagged.to_le_bytes());
            rec.extend_from_slice(if cat == Cat::Weapon { &DS3_WEAPON_PAYLOAD } else { &DS3_ARMOR_PAYLOAD });
            let at = empties[0];
            d.drain(cut..cut + 0x34);
            d.splice(at..at + 8, rec);
            // Re-parse: the table must have grown by exactly 52 bytes.
            let ga2 = ds3_ga(d, l.base, idb).ok_or_else(|| anyhow::anyhow!("handle table no longer parses"))?;
            ensure!(ga2.end == l.ga.end + 52, "handle table size check failed");
            let inv = ga2.end + 0x13F + 0x1DD;
            ensure!(inv == l.inv + 52, "inventory moved unexpectedly");
            let r = ds3_first_empty(d, inv).ok_or_else(|| anyhow::anyhow!("inventory is full"))?;
            let index = next_index(ds3_indices(d, inv), &(0..16).collect::<Vec<_>>());
            for (i, v) in [handle, tagged, 1, index].into_iter().enumerate() {
                write_uint(d, r + i * 4, 4, v)?;
            }
            inc_u16(d, inv - 4)?;
            inc_u16(d, inv + 0x8808)?;
            let l2 = Ds3 { base: l.base, slot_end: l.slot_end, ga: ga2, inv };
            ds3_check_links(d, &l2)?;
            Ok(format!("handle 0x{handle:08X} added to the handle table, slot @0x{r:X}"))
        }
    }
}

// ---------------------------------------------------------------- Sekiro

fn add_sekiro(d: &mut [u8], sf: &SaveFile, idb: &ItemDb, t: &Table, cat: Cat, id: u32, qty: u32) -> Result<String> {
    ensure!(cat == Cat::Goods, "only goods can be added in Sekiro (tools and arts live in the handle table)");
    let base = sf
        .slots()
        .into_iter()
        .map(|s| s.0)
        .find(|&b| t.first == b + 0x8F70C + 4 || (t.first > b + 0x8F70C && t.first < b + 0x8F70C + 0x7000))
        .ok_or_else(|| anyhow::anyhow!("this inventory is not at Sekiro's known position; refusing"))?;
    let inv = base + 0x8F70C;
    // Copy the id representation of existing goods (tagged or not, mirrored handle).
    let mut tagged = None;
    let mut slot = None;
    let mut indices = Vec::new();
    for k in 0..0x7000 / 16 {
        let r = inv + k * 16;
        let (h, i) = (u32_at(d, r), u32_at(d, r + 4));
        if h == 0 {
            if slot.is_none() && matches!(i, 0 | u32::MAX) {
                slot = Some(r);
            }
            continue;
        }
        indices.push(u32_at(d, r + 12));
        if h >> 28 == 0xB && tagged.is_none() && idb.lookup(i).is_some() {
            ensure!(h & 0x00FF_FFFF == i & 0x00FF_FFFF, "goods handle format not as expected; refusing");
            tagged = Some(i >> 28 == 4);
        }
    }
    let tagged = tagged.ok_or_else(|| anyhow::anyhow!("no existing goods to copy the record format from"))?;
    let r = slot.ok_or_else(|| anyhow::anyhow!("inventory is full"))?;
    let handle = 0xB000_0000 | (id & 0x00FF_FFFF);
    let raw = if tagged { 0x4000_0000 | id } else { id };
    let index = next_index(indices.into_iter(), &(0..16).collect::<Vec<_>>());
    for (i, v) in [handle, raw, qty, index].into_iter().enumerate() {
        write_uint(d, r + i * 4, 4, v)?;
    }
    inc_u16(d, base + 0x8F700)?;
    Ok(format!("wrote slot @0x{r:X}, updated counter"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn put(d: &mut [u8], o: usize, v: u32) {
        d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn ds2_add_goods_and_weapon_on_real_layout() {
        let g = db(Game::Ds2);
        let mut d = vec![0u8; 0x12000];
        let first = 0x1E2C;
        let goods: Vec<u32> = g.search("", Some(Cat::Goods), 8).iter().map(|r| r.1).collect();
        for (k, id) in goods.iter().enumerate() {
            let r = first + k * 16;
            put(&mut d, r, *id);
            put(&mut d, r + 8, 5);
        }
        let sword = g.search("Broadsword", Some(Cat::Weapon), 1)[0].1;
        put(&mut d, first + 8 * 16, sword);
        put(&mut d, first + 8 * 16 + 8, 60.0f32.to_bits());
        let mut sf = SaveFile::from_bytes(Path::new("USERDATA_01"), d).unwrap();
        let t = inventory::discover(&sf.data, g).into_iter().find(|t| t.first == first).unwrap();
        let lifegem = g.search("Lifegem", Some(Cat::Goods), 1)[0].1;
        add(&mut sf, Game::Ds2, &t, Cat::Goods, lifegem, 20).unwrap();
        assert_eq!(u32_at(&sf.data, first + 9 * 16), lifegem);
        assert_eq!(u32_at(&sf.data, first + 9 * 16 + 8), 20);
        let club = g.search("Club", Some(Cat::Weapon), 1)[0].1;
        add(&mut sf, Game::Ds2, &t, Cat::Weapon, club, 1).unwrap();
        assert_eq!(u32_at(&sf.data, first + 10 * 16 + 8), 60.0f32.to_bits(), "durability copied from an existing weapon");
        assert!(add(&mut sf, Game::Ds2, &t, Cat::Goods, lifegem, 3).is_err(), "duplicate goods refused");
    }

    /// Build a DS3-style slot: gaitem table at +0x70, inventory after it, zero tail.
    pub fn ds3_slot_pub() -> (Vec<u8>, usize) {
        ds3_slot(db(Game::Ds3))
    }

    fn ds3_slot(g: &ItemDb) -> (Vec<u8>, usize) {
        let mut d = vec![0u8; 0x60000];
        let mut off = 0x70;
        let swords: Vec<u32> = g.search("Longsword", Some(Cat::Weapon), 3).iter().map(|r| r.1).collect();
        let mut ga = Vec::new();
        for (k, id) in swords.iter().enumerate() {
            let h = 0x8080_0000 | (k as u32 + 1);
            put(&mut d, off, h);
            put(&mut d, off + 4, *id);
            off += 60;
            ga.push((h, *id));
        }
        off += (DS3_GA_SLOTS - swords.len()) * 8;
        let inv = off + 0x13F + 0x1DD;
        let goods = [500u32, 150, 117, 1003, 2000, 390];
        let mut k = 0;
        for (h, id) in &ga {
            let r = inv + k * 16;
            put(&mut d, r, *h);
            put(&mut d, r + 4, *id);
            put(&mut d, r + 8, 1);
            put(&mut d, r + 12, k as u32 + 1);
            k += 1;
        }
        for id in goods.iter().filter(|&&i| g.lookup(0x4000_0000 | i).is_some()) {
            let r = inv + k * 16;
            put(&mut d, r, 0xB000_0000 | id);
            put(&mut d, r + 4, 0x4000_0000 | id);
            put(&mut d, r + 8, 3);
            put(&mut d, r + 12, k as u32 + 1);
            k += 1;
        }
        put(&mut d, inv - 4, k as u32);
        put(&mut d, inv + 0x8808, k as u32);
        // something non-zero after the inventory so we can see it shift
        d[inv + 0x9000] = 0x77;
        (d, inv)
    }

    #[test]
    fn ds3_add_ring_and_weapon_with_handle_table() {
        let g = db(Game::Ds3);
        let (d, inv) = ds3_slot(g);
        let len = d.len();
        let mut sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let t = inventory::discover(&sf.data, g).into_iter().find(|t| t.first == inv + 4).expect("table");

        let ring = g.search("Life Ring", Some(Cat::Ring), 1)[0].1;
        add(&mut sf, Game::Ds3, &t, Cat::Ring, ring, 1).unwrap();
        let c = read_uint(&sf.data, inv - 4, 2).unwrap();

        let dagger = g.search("Dagger", Some(Cat::Weapon), 1)[0].1;
        add(&mut sf, Game::Ds3, &t, Cat::Weapon, dagger, 1).unwrap();
        assert_eq!(sf.data.len(), len, "slot size unchanged");
        let inv2 = inv + 52;
        assert_eq!(sf.data[inv + 0x9000 + 52], 0x77, "data after the table shifted by 52");
        assert_eq!(read_uint(&sf.data, inv2 - 4, 2).unwrap(), c + 1);
        // The new weapon is in the gaitem table and linked from the inventory.
        let ga = ds3_ga(&sf.data, 0x70, g).unwrap();
        let rec = ga.recs.iter().find(|r| r.2 == dagger).expect("in handle table");
        assert_eq!(rec.1 & 0xFFFF_0000, 0x8080_0000);
        let inv_rec = (0..DS3_INV_SLOTS).map(|k| inv2 + k * 16).find(|&r| u32_at(&sf.data, r + 4) == dagger).unwrap();
        assert_eq!(u32_at(&sf.data, inv_rec), rec.1);
    }

    #[test]
    fn ds3_reinforce_added_and_existing_weapon() {
        let g = db(Game::Ds3);
        let (d, inv) = ds3_slot(g);
        let mut sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let t = inventory::discover(&sf.data, g).into_iter().find(|t| t.first == inv + 4).expect("table");
        let ls = g.search("Long Sword", Some(Cat::Weapon), 1)[0].1;
        add_reinforced(&mut sf, Game::Ds3, &t, Cat::Weapon, ls, 1, 2, 7).unwrap(); // Sharp +7
        let want = ls + 207;
        let ga = ds3_ga(&sf.data, 0x70, g).unwrap();
        let rec = *ga.recs.iter().find(|r| r.2 == want).expect("reinforced id in handle table");
        let t = inventory::discover(&sf.data, g).into_iter().find(|t| t.first == inv + 52 + 4).expect("table after insert");
        let e = inventory::entries(&sf.data, g, &t).into_iter().find(|e| e.raw == want).expect("in inventory");
        assert_eq!(current_reinforce(&sf.data, Game::Ds3, &e), (2, 7));
        // Re-infuse to Chaos +10: both the inventory record and the handle-table record change.
        set_reinforce(&mut sf, Game::Ds3, &t, &e, 7, 10).unwrap();
        assert_eq!(u32_at(&sf.data, e.id_off), ls + 710);
        assert_eq!(u32_at(&sf.data, rec.0 + 4), ls + 710);
        let e2 = inventory::entries(&sf.data, g, &t).into_iter().find(|x| x.id_off == e.id_off).unwrap();
        assert!(set_reinforce(&mut sf, Game::Ds3, &t, &e2, 7, 11).is_err(), "+11 refused");
    }

    #[test]
    fn ds3_refuses_when_tail_is_not_padding() {
        let g = db(Game::Ds3);
        let (mut d, inv) = ds3_slot(g);
        let n = d.len();
        d[n - 0xD - 1] = 1;
        let mut sf = SaveFile::from_bytes(Path::new("userdata0000"), d).unwrap();
        let t = inventory::discover(&sf.data, g).into_iter().find(|t| t.first == inv + 4).unwrap();
        let before = sf.data.clone();
        let dagger = g.search("Dagger", Some(Cat::Weapon), 1)[0].1;
        assert!(add(&mut sf, Game::Ds3, &t, Cat::Weapon, dagger, 1).is_err());
        assert_eq!(sf.data, before, "nothing changed");
    }

    #[test]
    fn ds1_add_uses_counters_relative_to_stat_block() {
        let g = db(Game::Ds1r);
        let mut d = vec![0u8; 0x20000];
        let base = 0xA0; // PS4 layout: name at 0x108
        for o in [0x00, 0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x48] {
            put(&mut d, base + o, 11);
        }
        put(&mut d, base + 0x50, 6);
        for (i, c) in "Chosen\0".encode_utf16().enumerate() {
            d[base + 0x68 + i * 2..base + 0x6A + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        let start = 0xA60;
        let items = [(0x4000_0000u32, 200u32), (0, 100000), (0x2000_0000, 100), (0x4000_0000, 1070), (0, 309000), (0x4000_0000, 117)];
        for (k, (c, id)) in items.iter().enumerate() {
            let r = start + k * 28;
            for (i, v) in [*c, *id, 1, k as u32 + 1, 1, 0xC8, 0].into_iter().enumerate() {
                put(&mut d, r + i * 4, v);
            }
        }
        for k in items.len()..items.len() + 20 {
            d[start + k * 28..start + k * 28 + 8].fill(0xFF);
        }
        put(&mut d, base + 0xE2D0, 6);
        let mut sf = SaveFile::from_bytes(Path::new("x"), d).unwrap();
        let t = inventory::discover(&sf.data, g).into_iter().find(|t| t.first == start + 4).unwrap();
        let ring = g.search("Ring of Favor", Some(Cat::Ring), 1)[0].1;
        add(&mut sf, Game::Ds1r, &t, Cat::Ring, ring, 1).unwrap();
        let r = start + items.len() * 28;
        assert_eq!(u32_at(&sf.data, r), 0x2000_0000);
        assert_eq!(u32_at(&sf.data, r + 4), ring);
        assert_eq!(u32_at(&sf.data, r + 12) & 0xFFF, items.len() as u32 + 1);
        assert_eq!(u32_at(&sf.data, base + 0xE2D0), 7);
        assert_eq!(read_uint(&sf.data, base + 0x2C4, 2), Some(1));
    }
}

#[cfg(test)]
mod real_save {
    use super::*;
    use crate::scan::scan_stats;
    use std::path::Path;

    const DS2: &[u8] = include_bytes!("../tests/fixtures/ds2_USERDATA_01");

    #[test]
    fn real_ds2_stats_inventory_and_add() {
        let mut sf = SaveFile::from_bytes(Path::new("USERDATA_01"), DS2.to_vec()).unwrap();
        let b = &scan_stats(&sf.data, Game::Ds2)[0];
        assert_eq!(b.name.as_deref(), Some("Nele"));
        assert_eq!(b.level.value, 370);
        assert_eq!(b.stats.iter().map(|f| f.value).collect::<Vec<_>>(), [50, 50, 56, 50, 50, 50, 50, 50, 17]);
        assert_eq!(b.extras[0].value, 181487, "souls");

        let g = db(Game::Ds2);
        let t = inventory::discover(&sf.data, g).into_iter().next().unwrap();
        assert_eq!((t.first, t.stride, t.qty_delta), (0x1E2C, 16, Some(8)));
        let es = inventory::entries(&sf.data, g, &t);
        assert_eq!(es[0].hit.as_ref().unwrap().name, "Darksign");
        assert_eq!(es[23].hit.as_ref().unwrap().name, "Homeward Bone");
        assert_eq!(es[23].qty, Some(14));

        let mlgs = g.search("Moonlight Greatsword", Some(Cat::Weapon), 1)[0].1;
        let before = es.iter().filter(|e| e.hit.is_some()).count();
        add(&mut sf, Game::Ds2, &t, Cat::Weapon, mlgs, 1).unwrap();
        let after = inventory::entries(&sf.data, g, &inventory::discover(&sf.data, g)[0]).iter().filter(|e| e.hit.is_some()).count();
        assert_eq!(after, before + 1);
        assert_eq!(scan_stats(&sf.data, Game::Ds2)[0].level.value, 370, "nothing else disturbed");

        // Reinforce: DS2 keeps the level in the record, not the id.
        let claymore = g.search("Claymore", Some(Cat::Weapon), 1)[0].1;
        let t = inventory::discover(&sf.data, g).into_iter().next().unwrap();
        add_reinforced(&mut sf, Game::Ds2, &t, Cat::Weapon, claymore, 1, 0, 5).unwrap();
        let es = inventory::entries(&sf.data, g, &t);
        let e = es.iter().find(|e| e.raw == claymore).unwrap();
        assert_eq!(e.hit.as_ref().unwrap().name, "Claymore +5");
        assert!(add_reinforced(&mut sf, Game::Ds2, &t, Cat::Weapon, claymore, 1, 0, 11).is_err(), "normal weapons stop at +10");
        set_reinforce(&mut sf, Game::Ds2, &t, e, 0, 10).unwrap();
        assert_eq!(sf.data[e.id_off + 12], 10);
        // An existing weapon keeps its infusion byte when its level changes.
        let sun = es.iter().find(|e| e.hit.as_ref().map_or(false, |h| h.name == "Sun Sword")).unwrap();
        let infusion = sf.data[sun.id_off + 13];
        set_reinforce(&mut sf, Game::Ds2, &t, sun, 0, 3).unwrap();
        assert_eq!((sf.data[sun.id_off + 12], sf.data[sun.id_off + 13]), (3, infusion));
    }
}

#[cfg(test)]
mod fixture {
    /// `SOULSAVE_DS3_FIXTURE=/path cargo test write_ds3_fixture` writes a fake DS3 PS4 slot.
    #[test]
    fn write_ds3_fixture() {
        let Ok(path) = std::env::var("SOULSAVE_DS3_FIXTURE") else { return };
        let (mut d, _) = super::tests::ds3_slot_pub();
        let base = 0x40000;
        for (o, v) in [0x00usize, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x28].iter().zip([20u32, 10, 15, 15, 15, 10, 10, 7, 15]) {
            d[base + o..base + o + 4].copy_from_slice(&v.to_le_bytes());
        }
        d[base + 0x2C..base + 0x30].copy_from_slice(&28u32.to_le_bytes());
        for (i, c) in "Unkindled\0".encode_utf16().enumerate() {
            d[base + 0x44 + i * 2..base + 0x46 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        std::fs::write(path, d).unwrap();
    }
}
