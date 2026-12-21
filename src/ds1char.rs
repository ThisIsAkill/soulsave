//! Dark Souls Remastered character fields beyond stats: name, play time, covenant,
//! NG+ cycle, equipment and Estus.
//!
//! Every offset is relative to the character's stat block (Vitality), found by the
//! level formula and confirmed by the character name, so nothing is read from a
//! hard-coded file position. Verified on a real DSR PS4 save (all 20 equipment
//! slots matched the inventory, max HP/stamina matched base + Ring of Favor, play
//! time matched the menu file, class matched the level constant):
//!   base-0x84 play time (ms)        base+0x68 name (UTF-16)     base+0xEC name copy
//!   base+0x8E class  base+0xD3 covenant           base+0x1E51E NG+ cycle
//!   base+0x208 equip inventory indices (20 x u32)  base+0x274 equip item ids (20 x u32)
//! Field meanings for class/covenant follow DSR Gadget's ChrData offsets
//! (memory offset + 0x60 = save offset); NG+ follows alfizari's DSR editor.

use crate::container::SaveFile;
use crate::games::Game;
use crate::inventory::{self, Entry, Table};
use crate::items::{db, Cat};
use crate::scan::{read_uint, scan_stats, write_uint};
use anyhow::{bail, ensure, Result};

pub const PLAY_TIME: isize = -0x84;
pub const NAME: usize = 0x68;
pub const NAME2: usize = 0xEC;
pub const CLASS: usize = 0x8E;
pub const COVENANT: usize = 0xD3;
pub const NG: usize = 0x1E51E;
pub const EQUIP_IDX: usize = 0x208;
pub const EQUIP_ID: usize = 0x274;
pub const NAME_MAX: usize = 13;

pub const COVENANTS: [&str; 10] = [
    "None",
    "Way of White",
    "Princess's Guard",
    "Warrior of Sunlight",
    "Darkwraith",
    "Path of the Dragon",
    "Gravelord Servant",
    "Forest Hunter",
    "Darkmoon Blade",
    "Chaos Servant",
];

pub const CLASSES: [&str; 10] = ["Warrior", "Knight", "Wanderer", "Thief", "Bandit", "Hunter", "Sorcerer", "Pyromancer", "Cleric", "Deprived"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Weapon,
    Arrow,
    Bolt,
    Armor(u32),
    Hair,
    Ring,
    Quick,
}

pub const SLOTS: [(&str, SlotKind); 20] = [
    ("Left hand 1", SlotKind::Weapon),
    ("Right hand 1", SlotKind::Weapon),
    ("Left hand 2", SlotKind::Weapon),
    ("Right hand 2", SlotKind::Weapon),
    ("Arrows 1", SlotKind::Arrow),
    ("Bolts 1", SlotKind::Bolt),
    ("Arrows 2", SlotKind::Arrow),
    ("Bolts 2", SlotKind::Bolt),
    ("Head", SlotKind::Armor(0)),
    ("Chest", SlotKind::Armor(1)),
    ("Hands", SlotKind::Armor(2)),
    ("Legs", SlotKind::Armor(3)),
    ("Hair", SlotKind::Hair),
    ("Ring 1", SlotKind::Ring),
    ("Ring 2", SlotKind::Ring),
    ("Quick item 1", SlotKind::Quick),
    ("Quick item 2", SlotKind::Quick),
    ("Quick item 3", SlotKind::Quick),
    ("Quick item 4", SlotKind::Quick),
    ("Quick item 5", SlotKind::Quick),
];

const NONE: u32 = u32::MAX;
const FISTS: u32 = 900_000;
/// Armor ids of the "naked" pieces (Head, Body, Arms, Legs).
const NAKED: [u32; 4] = [900_000, 901_000, 902_000, 903_000];

#[derive(Clone, Debug)]
pub struct Character {
    pub base: usize,
    pub name: String,
}

/// Characters whose stat block passed the name check.
pub fn characters(sf: &SaveFile) -> Vec<Character> {
    scan_stats(&sf.data, Game::Ds1r)
        .into_iter()
        .filter(|b| b.layout.labelled && b.name.is_some())
        .filter(|b| b.base >= 0x84 && b.base + NG < sf.data.len())
        .map(|b| Character { base: b.base, name: b.name.unwrap() })
        .collect()
}

pub fn slot_accepts(kind: SlotKind, cat: Cat, id: u32) -> bool {
    let ammo = (2_000_000..2_200_000).contains(&id);
    match kind {
        SlotKind::Weapon => cat == Cat::Weapon && !ammo,
        SlotKind::Arrow => cat == Cat::Weapon && (2_000_000..2_100_000).contains(&id),
        SlotKind::Bolt => cat == Cat::Weapon && (2_100_000..2_200_000).contains(&id),
        SlotKind::Armor(part) => cat == Cat::Armor && id >= 10_000 && (id / 1000) % 10 == part,
        SlotKind::Hair => false,
        SlotKind::Ring => cat == Cat::Ring,
        SlotKind::Quick => cat == Cat::Goods,
    }
}

#[derive(Clone, Debug)]
pub struct Equipped {
    pub slot: usize,
    pub index: u32,
    pub id: u32,
}

pub fn equipment(d: &[u8], c: &Character) -> Vec<Equipped> {
    (0..20)
        .map(|k| Equipped {
            slot: k,
            index: read_uint(d, c.base + EQUIP_IDX + k * 4, 4).unwrap_or(NONE),
            id: read_uint(d, c.base + EQUIP_ID + k * 4, 4).unwrap_or(NONE),
        })
        .collect()
}

fn index12(d: &[u8], e: &Entry) -> u32 {
    read_uint(d, e.id_off + 8, 4).unwrap_or(0) & 0xFFF
}

/// Check that every equipped slot points at an inventory record holding that item.
pub fn check_equipment(d: &[u8], c: &Character, t: &Table) -> Result<()> {
    let es = inventory::entries(d, db(Game::Ds1r), t);
    for e in equipment(d, c) {
        if e.index == NONE || SLOTS[e.slot].1 == SlotKind::Hair {
            continue;
        }
        let ok = es.iter().any(|x| x.raw == e.id && index12(d, x) == e.index);
        ensure!(ok, "equipment slot '{}' doesn't match the inventory; refusing", SLOTS[e.slot].0);
    }
    Ok(())
}

/// Equip an inventory entry (or clear the slot with `None`).
pub fn equip(d: &mut [u8], c: &Character, t: &Table, slot: usize, entry: Option<&Entry>) -> Result<String> {
    ensure!(slot < 20, "slot must be 0-19");
    let (label, kind) = SLOTS[slot];
    ensure!(kind != SlotKind::Hair, "hair is set by the character creator");
    check_equipment(d, c, t)?;
    let idb = db(Game::Ds1r);
    let es = inventory::entries(d, idb, t);
    let (index, id, what) = match entry {
        Some(e) => {
            let h = e.hit.as_ref().ok_or_else(|| anyhow::anyhow!("empty inventory slot"))?;
            ensure!(slot_accepts(kind, h.cat, e.raw), "{} can't go in the {label} slot", h.name);
            let ix = index12(d, e);
            let shared = matches!(e.raw, FISTS) && h.cat == Cat::Weapon || h.cat == Cat::Armor && NAKED.contains(&e.raw);
            if !shared {
                if let Some(o) = equipment(d, c).iter().find(|q| q.slot != slot && q.index == ix && q.id == e.raw) {
                    bail!("{} is already equipped in '{}'", h.name, SLOTS[o.slot].0);
                }
            }
            (ix, e.raw, h.name.clone())
        }
        None => match kind {
            SlotKind::Weapon | SlotKind::Armor(_) => {
                let want = match kind {
                    SlotKind::Armor(p) => (Cat::Armor, NAKED[p as usize]),
                    _ => (Cat::Weapon, FISTS),
                };
                let e = es
                    .iter()
                    .find(|x| x.raw == want.1 && x.hit.as_ref().map_or(false, |h| h.cat == want.0))
                    .ok_or_else(|| anyhow::anyhow!("no bare-handed/naked item in the inventory to unequip with"))?;
                (index12(d, e), e.raw, "nothing".to_string())
            }
            _ => (NONE, NONE, "nothing".to_string()),
        },
    };
    write_uint(d, c.base + EQUIP_IDX + slot * 4, 4, index)?;
    write_uint(d, c.base + EQUIP_ID + slot * 4, 4, id)?;
    check_equipment(d, c, t)?;
    Ok(format!("{label}: {what} (unsaved)"))
}

/// After an inventory item's id changed (reinforce, swap, Estus level), update any
/// equipment slot that points at that inventory record.
pub fn sync_equipped(d: &mut [u8], index: u32, old_id: u32, new_id: u32) -> Result<usize> {
    let Ok(sf) = SaveFile::from_bytes(std::path::Path::new("x"), d.to_vec()) else { return Ok(0) };
    let mut n = 0;
    for c in characters(&sf) {
        for e in equipment(d, &c) {
            if e.index == index && e.id == old_id {
                write_uint(d, c.base + EQUIP_ID + e.slot * 4, 4, new_id)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

pub fn index_of(d: &[u8], e: &Entry) -> u32 {
    index12(d, e)
}

// ---------------------------------------------------------------- simple fields

pub fn name(d: &[u8], c: &Character) -> String {
    crate::scan::read_name(d, c.base + NAME).unwrap_or_default()
}

pub fn set_name(d: &mut [u8], c: &Character, new: &str) -> Result<()> {
    let units: Vec<u16> = new.encode_utf16().collect();
    ensure!(!new.trim().is_empty(), "name can't be empty");
    ensure!(units.len() <= NAME_MAX, "name can be at most {NAME_MAX} characters");
    ensure!(units.iter().all(|&u| u >= 0x20), "name has control characters");
    for at in [c.base + NAME, c.base + NAME2] {
        // Only rewrite a copy that currently holds the old name.
        if crate::scan::read_name(d, at).as_deref() != Some(c.name.as_str()) {
            continue;
        }
        for i in 0..=NAME_MAX {
            let u = units.get(i).copied().unwrap_or(0);
            write_uint(d, at + i * 2, 2, u as u32)?;
        }
    }
    ensure!(name(d, c) == new, "name check failed after writing");
    Ok(())
}

pub fn play_time_ms(d: &[u8], c: &Character) -> u32 {
    read_uint(d, c.base - (-PLAY_TIME) as usize, 4).unwrap_or(0)
}

pub fn set_play_time_ms(d: &mut [u8], c: &Character, ms: u32) -> Result<()> {
    ensure!(ms <= 999 * 3_600_000, "play time can be at most 999 hours");
    write_uint(d, c.base - (-PLAY_TIME) as usize, 4, ms)
}

pub fn byte(d: &[u8], c: &Character, off: usize) -> u32 {
    read_uint(d, c.base + off, 1).unwrap_or(0)
}

pub fn set_covenant(d: &mut [u8], c: &Character, v: u32) -> Result<()> {
    ensure!((v as usize) < COVENANTS.len(), "covenant must be 0-9");
    write_uint(d, c.base + COVENANT, 1, v)
}

pub fn set_ng(d: &mut [u8], c: &Character, v: u32) -> Result<()> {
    ensure!(v <= 7, "NG+ cycle must be 0-7 (7 = NG+7, the last that gets harder)");
    write_uint(d, c.base + NG, 1, v)
}

// ---------------------------------------------------------------- Estus

/// The Estus Flask entry and its (level, drained).
pub fn estus(d: &[u8], t: &Table) -> Option<(Entry, u32, bool)> {
    inventory::entries(d, db(Game::Ds1r), t)
        .into_iter()
        .find(|e| e.hit.as_ref().map_or(false, |h| h.cat == Cat::Goods && (200..=215).contains(&h.id)))
        .map(|e| {
            let id = e.raw;
            (e, (id - 200) / 2, id % 2 == 1)
        })
}

/// Set Estus reinforcement (+0..+7) and charges (1..20). Keeps the quick slot in step.
pub fn set_estus(sf: &mut SaveFile, t: &Table, level: u32, charges: u32) -> Result<String> {
    ensure!(level <= 7, "Estus goes up to +7");
    ensure!((1..=20).contains(&charges), "charges must be 1-20");
    let mut work = sf.data.clone();
    let (e, _, drained) = estus(&work, t).ok_or_else(|| anyhow::anyhow!("no Estus Flask in this inventory"))?;
    let old = e.raw;
    let new = 200 + level * 2 + drained as u32;
    let ix = index12(&work, &e);
    write_uint(&mut work, e.id_off, 4, new)?;
    inventory::set_qty(&mut work, t, &e, charges)?;
    let synced = sync_equipped(&mut work, ix, old, new)?;
    sf.data = work;
    Ok(format!("Estus Flask +{level}, {charges} charges{} (unsaved)", if synced > 0 { ", quick slot updated" } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_fields_roundtrip() {
        let mut d = vec![0u8; 0x30000];
        let base = 0xA0;
        for (i, u) in "Oscar".encode_utf16().enumerate() {
            for at in [base + NAME, base + NAME2] {
                d[at + i * 2..at + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
        }
        let c = Character { base, name: "Oscar".into() };
        set_name(&mut d, &c, "Solaire").unwrap();
        assert_eq!(name(&d, &c), "Solaire");
        assert_eq!(crate::scan::read_name(&d, base + NAME2).unwrap(), "Solaire");
        assert!(set_name(&mut d, &c, "FourteenLetter").is_err());
        set_play_time_ms(&mut d, &c, 8_850_816).unwrap();
        assert_eq!(read_uint(&d, 0x1C, 4).unwrap(), 8_850_816);
        set_covenant(&mut d, &c, 3).unwrap();
        assert_eq!(d[0x173], 3);
        assert!(set_covenant(&mut d, &c, 10).is_err());
        set_ng(&mut d, &c, 2).unwrap();
        assert_eq!(d[0x1E5BE], 2);
        assert!(set_ng(&mut d, &c, 8).is_err());
    }

    #[test]
    fn equip_slot_rules() {
        assert!(slot_accepts(SlotKind::Weapon, Cat::Weapon, 355_000));
        assert!(!slot_accepts(SlotKind::Weapon, Cat::Weapon, 2_000_000));
        assert!(slot_accepts(SlotKind::Arrow, Cat::Weapon, 2_006_000));
        assert!(slot_accepts(SlotKind::Bolt, Cat::Weapon, 2_100_000));
        assert!(slot_accepts(SlotKind::Armor(0), Cat::Armor, 220_003));
        assert!(!slot_accepts(SlotKind::Armor(0), Cat::Armor, 221_003));
        assert!(slot_accepts(SlotKind::Armor(3), Cat::Armor, 903_000));
        assert!(slot_accepts(SlotKind::Ring, Cat::Ring, 143));
        assert!(!slot_accepts(SlotKind::Quick, Cat::Ring, 143));
    }
}
