//! Locating editable data inside a decrypted save.

use crate::container::SaveFile;
use crate::games::{Anchor, Game, Layout};
use anyhow::{bail, Result};

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub offset: usize,
    pub width: usize,
    pub value: u32,
}

#[derive(Clone, Debug)]
pub struct StatBlock {
    pub layout: Layout,
    pub base: usize,
    pub stats: Vec<Field>,
    pub level: Field,
    pub extras: Vec<Field>,
    pub score: i64,
    /// Character name read at the layout's known position (a strong check).
    pub name: Option<String>,
}

impl StatBlock {
    pub fn expected_level(&self) -> i64 {
        self.stats.iter().map(|f| f.value as i64).sum::<i64>() - self.layout.level_const
    }

    pub fn all_fields_mut(&mut self) -> impl Iterator<Item = &mut Field> {
        self.stats.iter_mut().chain(std::iter::once(&mut self.level)).chain(self.extras.iter_mut())
    }
}

pub fn read_uint(d: &[u8], off: usize, w: usize) -> Option<u32> {
    let b = d.get(off..off.checked_add(w)?)?;
    Some(match w {
        1 => b[0] as u32,
        2 => u16::from_le_bytes([b[0], b[1]]) as u32,
        4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        _ => return None,
    })
}

pub fn write_uint(d: &mut [u8], off: usize, w: usize, v: u32) -> Result<()> {
    let max = match w {
        1 => u8::MAX as u32,
        2 => u16::MAX as u32,
        4 => u32::MAX,
        _ => bail!("width must be 1, 2 or 4"),
    };
    if v > max {
        bail!("value {v} does not fit in {w} byte(s)");
    }
    let Some(slot) = off.checked_add(w).and_then(|e| d.get_mut(off..e)) else {
        bail!("offset 0x{off:X} is outside the file");
    };
    slot.copy_from_slice(&v.to_le_bytes()[..w]);
    Ok(())
}

fn find_level(d: &[u8], base: usize, layout: &Layout, want: u32) -> Option<(usize, usize, i64)> {
    if let Some(o) = layout.level_offset {
        if read_uint(d, base + o, layout.width.max(4)) == Some(want) {
            return Some((base + o, layout.width.max(4), 100));
        }
    }
    let span = layout.stats.iter().map(|(_, o)| o + layout.width).max().unwrap_or(0);
    let lo = base.saturating_sub(0x180);
    let hi = (base + span + 0x180).min(d.len());
    let mut best: Option<(usize, usize, i64)> = None;
    for &w in &layout.level_widths {
        let mut p = lo + (base - lo) % w;
        while p + w <= hi {
            let overlaps = layout.stats.iter().any(|(_, o)| p < base + o + layout.width && base + o < p + w);
            if !overlaps && read_uint(d, p, w) == Some(want) {
                let dist = (p as i64 - base as i64).abs();
                let score = 60 - dist / 16 + if w == 4 { 2 } else { 0 };
                if best.map_or(true, |b| score > b.2) {
                    best = Some((p, w, score));
                }
            }
            p += w;
        }
    }
    best
}

/// Find character stat blocks by validating them against the level formula.
pub fn scan_stats(d: &[u8], game: Game) -> Vec<StatBlock> {
    let mut out: Vec<StatBlock> = Vec::new();
    for layout in game.layouts() {
        let span = layout.stats.iter().map(|(_, o)| o + layout.width).max().unwrap_or(0);
        if d.len() < span {
            continue;
        }
        let mut base = 0;
        while base + span <= d.len() {
            let mut sum = 0i64;
            let mut ok = true;
            for (_, o) in &layout.stats {
                let v = read_uint(d, base + o, layout.width).unwrap_or(0);
                if v == 0 || v > 99 {
                    ok = false;
                    break;
                }
                sum += v as i64;
            }
            let mut lvl = sum - layout.level_const;
            let mut layout_here = layout.clone();
            if let (true, Some((lo, hi)), Some(lo_off)) = (ok, layout.level_const_range, layout.level_offset) {
                // Class-dependent constant: take the stored level if it fits the range,
                // and only keep the block when the character name is where it should be.
                if let Some(stored) = read_uint(d, base + lo_off, 4) {
                    let c = sum - stored as i64;
                    if c != layout.level_const && (lo..=hi).contains(&c) && read_name(d, base + lo_off + layout.name_after_level.unwrap_or(0)).is_some() {
                        lvl = stored as i64;
                        layout_here.level_const = c;
                    }
                }
            }
            let layout = &layout_here;
            if ok && lvl >= 1 && lvl <= game.max_level() as i64 {
                if let Some((loff, lw, mut score)) = find_level(d, base, layout, lvl as u32) {
                    if layout.labelled {
                        score += 20;
                    }
                    if out.iter().any(|b| b.base == base || (b.level.offset == loff && b.layout.labelled)) {
                        base += 1;
                        continue;
                    }
                    let stats = layout
                        .stats
                        .iter()
                        .map(|(n, o)| Field { name: n.clone(), offset: base + o, width: layout.width, value: read_uint(d, base + o, layout.width).unwrap() })
                        .collect();
                    let extras = layout
                        .extras
                        .iter()
                        .filter_map(|e| {
                            let anchor = match e.anchor { Anchor::Base => base, Anchor::Level => loff } as isize;
                            let off = usize::try_from(anchor + e.offset).ok()?;
                            Some(Field { name: e.name.into(), offset: off, width: e.width, value: read_uint(d, off, e.width)? })
                        })
                        .collect();
                    let name = layout.name_after_level.and_then(|n| read_name(d, loff + n));
                    if name.is_some() {
                        score += 30;
                    }
                    out.push(StatBlock {
                        name,
                        layout: layout.clone(),
                        base,
                        stats,
                        level: Field { name: "Level".into(), offset: loff, width: lw, value: lvl as u32 },
                        extras,
                        score,
                    });
                }
            }
            base += 1;
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then(a.base.cmp(&b.base)));
    out.truncate(64);
    out
}

/// Read a plausible UTF-16LE character name (1-16 printable chars, NUL-terminated).
pub fn read_name(d: &[u8], off: usize) -> Option<String> {
    let mut units = Vec::new();
    for i in 0..17 {
        let b = d.get(off + i * 2..off + i * 2 + 2)?;
        let u = u16::from_le_bytes([b[0], b[1]]);
        if u == 0 {
            break;
        }
        if i == 16 || u < 0x20 || (0x7F..0xA0).contains(&u) {
            return None;
        }
        units.push(u);
    }
    let s = String::from_utf16(&units).ok()?;
    (!s.trim().is_empty()).then_some(s)
}

#[derive(Clone, Debug)]
pub struct FixedBlock {
    pub label: String,
    pub fields: Vec<Field>,
}

/// Fixed-offset fields (Sekiro stats, DS2 souls) for every slot that looks right.
pub fn fixed_blocks(sf: &SaveFile, game: Game) -> Vec<FixedBlock> {
    let defs = game.fixed_fields();
    if defs.is_empty() {
        return vec![];
    }
    let mut bases: Vec<(String, usize)> = Vec::new();
    if !sf.is_bnd4 {
        bases.push(("whole file (PS4 userdata)".into(), 0));
    }
    for r in sf.regions.iter().filter(|r| r.index.is_some()) {
        // DS2 entry 0 is the menu/system entry, not a character.
        if game == Game::Ds2 && (r.index == Some(0) || r.crypto.is_none()) {
            continue;
        }
        bases.push((r.name.clone(), r.payload_start()));
    }
    bases
        .into_iter()
        .filter_map(|(label, base)| {
            let fields: Option<Vec<Field>> = defs
                .iter()
                .map(|f| {
                    let v = read_uint(&sf.data, base + f.offset, f.width)?;
                    (f.min..=f.max).contains(&v).then(|| Field { name: f.name.into(), offset: base + f.offset, width: f.width, value: v })
                })
                .collect();
            let fields = fields?;
            fields.iter().any(|f| f.value != 0).then_some(FixedBlock { label, fields })
        })
        .collect()
}

/// Offsets where `values[0]` occurs, with the nearest occurrence of every other
/// value within `window` bytes. Only clusters containing every value are returned.
#[derive(Clone, Debug)]
pub struct Cluster {
    pub offsets: Vec<usize>,
}

pub fn find_values(d: &[u8], values: &[u32], width: usize, window: usize, limit: usize) -> Vec<Cluster> {
    let Some(&first) = values.first() else { return vec![] };
    let hits = |v: u32| -> Vec<usize> {
        let bytes = v.to_le_bytes();
        let pat = &bytes[..width];
        if d.len() < width {
            return vec![];
        }
        (0..=d.len() - width).filter(|&i| &d[i..i + width] == pat).collect()
    };
    let others: Vec<Vec<usize>> = values[1..].iter().map(|&v| hits(v)).collect();
    let mut out = Vec::new();
    for p in hits(first) {
        let mut offs = vec![p];
        let mut ok = true;
        for list in &others {
            let near = list.iter().filter(|&&q| q != p && q.abs_diff(p) <= window).min_by_key(|&&q| q.abs_diff(p));
            match near {
                Some(&q) => offs.push(q),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            out.push(Cluster { offsets: offs });
            if out.len() >= limit {
                break;
            }
        }
    }
    if values.len() > 1 {
        out.sort_by_key(|c| c.offsets.iter().max().unwrap() - c.offsets.iter().min().unwrap());
    }
    out
}

pub fn find_utf16(d: &[u8], text: &str) -> Vec<usize> {
    let pat: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    if pat.is_empty() || d.len() < pat.len() {
        return vec![];
    }
    (0..=d.len() - pat.len()).filter(|&i| d[i..i + pat.len()] == pat[..]).take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &mut [u8], o: usize, v: u32) {
        d[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn ds1_sorcerer_class_constant() {
        // Sorcerer: all 99s give SL 713 (constant 79, not 82); found only with the name present.
        let mut d = vec![0u8; 0x400];
        let base = 0xA0;
        for o in [0x00, 0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x48] {
            d[base + o..base + o + 4].copy_from_slice(&99u32.to_le_bytes());
        }
        d[base + 0x50..base + 0x54].copy_from_slice(&713u32.to_le_bytes());
        assert!(scan_stats(&d, Game::Ds1r).iter().all(|b| b.base != base), "no name, no match");
        for (i, c) in "Oscar".encode_utf16().enumerate() {
            d[base + 0x68 + i * 2..base + 0x6A + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        let b = &scan_stats(&d, Game::Ds1r)[0];
        assert_eq!((b.base, b.level.value, b.name.as_deref()), (base, 713, Some("Oscar")));
        assert_eq!(b.expected_level(), 713);
    }

    #[test]
    fn finds_ds3_block() {
        let mut d = vec![0xAAu8; 0x4000];
        let base = 0x1234;
        let stats = [40u32, 20, 40, 30, 40, 10, 10, 7, 15]; // sum 212 -> SL 123
        let offs = [0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x28];
        for (s, o) in stats.iter().zip(offs) {
            put(&mut d, base + o, *s);
        }
        put(&mut d, base + 0x2C, 123);
        put(&mut d, base + 0x30, 55555);
        for (i, c) in "Ashen".encode_utf16().enumerate() {
            d[base + 0x44 + i * 2..base + 0x46 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        d[base + 0x4E..base + 0x50].fill(0);
        let blocks = scan_stats(&d, Game::Ds3);
        let b = &blocks[0];
        assert_eq!(b.base, base);
        assert_eq!(b.level.value, 123);
        assert_eq!(b.stats[0].name, "Vigor");
        assert_eq!(b.extras[0].value, 55555);
        assert_eq!(b.name.as_deref(), Some("Ashen"));
    }

    #[test]
    fn finds_ds1_block() {
        let mut d = vec![0xFFu8; 0x2000];
        let base = 0x800;
        // Deprived: all 11, SL 6
        for o in [0x00, 0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x48] {
            put(&mut d, base + o, 11);
        }
        put(&mut d, base + 0x50, 6);
        let blocks = scan_stats(&d, Game::Ds1r);
        assert_eq!(blocks[0].base, base);
        assert_eq!(blocks[0].level.value, 6);
    }

    #[test]
    fn finds_ds2_block_with_unknown_level_offset() {
        let mut d = vec![0xFFu8; 0x2000];
        let base = 0x900;
        for i in 0..9 {
            d[base + i * 2..base + i * 2 + 2].copy_from_slice(&6u16.to_le_bytes()); // Deprived, SL 1
        }
        put(&mut d, base + 0x60, 1);
        let blocks = scan_stats(&d, Game::Ds2);
        assert_eq!(blocks[0].base, base);
        assert_eq!(blocks[0].level.offset, base + 0x60);
    }

    #[test]
    fn sekiro_fixed_fields() {
        let mut d = vec![0u8; 0x100000];
        for (o, w, v) in [(0x3446Cusize, 4usize, 1200u32), (0x34488, 4, 400), (0x3449C, 1, 7), (0x344D0, 4, 5432), (0x3459A, 1, 15), (0x345B4, 4, 3)] {
            write_uint(&mut d, o, w, v).unwrap();
        }
        let sf = SaveFile::from_bytes(std::path::Path::new("userdata0000"), d).unwrap();
        let b = fixed_blocks(&sf, Game::Sekiro);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].fields[3].name, "Sen");
        assert_eq!(b[0].fields[3].value, 5432);
        let blank = SaveFile::from_bytes(std::path::Path::new("x"), vec![0xFF; 0x100000]).unwrap();
        assert!(fixed_blocks(&blank, Game::Sekiro).is_empty());
    }

    #[test]
    fn value_clusters() {
        let mut d = vec![0u8; 0x1000];
        put(&mut d, 0x100, 123456);
        put(&mut d, 0x900, 123456);
        put(&mut d, 0x910, 7);
        let c = find_values(&d, &[123456, 7], 4, 0x40, 10);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].offsets, vec![0x900, 0x910]);
    }

    #[test]
    fn write_rejects_overflow() {
        let mut d = vec![0u8; 4];
        assert!(write_uint(&mut d, 0, 2, 70000).is_err());
        assert!(write_uint(&mut d, 2, 4, 1).is_err());
        write_uint(&mut d, 0, 4, 0xDEADBEEF).unwrap();
        assert_eq!(read_uint(&d, 0, 4), Some(0xDEADBEEF));
    }
}
