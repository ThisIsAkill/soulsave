//! Item ID → name tables (generated into data/*.tsv by tools/gen_items.py
//! from soulsmods/Paramdex, plus curated Sekiro names).

use crate::games::Game;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cat {
    Weapon,
    Armor,
    Ring,
    Goods,
}

impl Cat {
    pub fn label(self) -> &'static str {
        match self {
            Cat::Weapon => "Weapon",
            Cat::Armor => "Armor",
            Cat::Ring => "Ring",
            Cat::Goods => "Goods",
        }
    }
    /// The category nibble FromSoft packs into the top 4 bits of an item id.
    pub fn bits(self) -> u32 {
        match self {
            Cat::Weapon => 0x0000_0000,
            Cat::Armor => 0x1000_0000,
            Cat::Ring => 0x2000_0000,
            Cat::Goods => 0x4000_0000,
        }
    }
    fn from_bits(n: u32) -> Option<Cat> {
        match n {
            1 => Some(Cat::Armor),
            2 => Some(Cat::Ring),
            4 => Some(Cat::Goods),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub cat: Cat,
    /// Id without category bits.
    pub id: u32,
    pub name: String,
    /// The raw value carried category bits.
    pub tagged: bool,
}

pub struct ItemDb {
    pub game: Game,
    rows: Vec<(Cat, u32, &'static str)>,
    by_id: HashMap<u32, Vec<usize>>,
}

impl ItemDb {
    fn parse(game: Game, text: &'static str) -> Self {
        let mut rows = Vec::new();
        for line in text.lines() {
            if line.starts_with('#') {
                continue;
            }
            let mut it = line.splitn(3, '\t');
            let (Some(c), Some(id), Some(name)) = (it.next(), it.next(), it.next()) else { continue };
            let cat = match c {
                "W" => Cat::Weapon,
                "A" => Cat::Armor,
                "R" => Cat::Ring,
                "G" => Cat::Goods,
                _ => continue,
            };
            if let Ok(id) = id.parse() {
                rows.push((cat, id, name));
            }
        }
        let mut by_id: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            by_id.entry(r.1).or_default().push(i);
        }
        ItemDb { game, rows, by_id }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    fn row(&self, id: u32, cat: Option<Cat>) -> Option<&(Cat, u32, &'static str)> {
        self.by_id.get(&id)?.iter().map(|&i| &self.rows[i]).find(|r| cat.map_or(true, |c| r.0 == c))
    }

    /// Interpret a raw u32 from the save as an item, if it is one.
    pub fn lookup(&self, raw: u32) -> Option<Hit> {
        if raw == 0 || raw == u32::MAX {
            return None;
        }
        let (cat, id) = if self.game == Game::Ds2 {
            (None, raw)
        } else {
            match Cat::from_bits(raw >> 28) {
                Some(c) => (Some(c), raw & 0x0FFF_FFFF),
                None if raw >> 28 == 0 => (None, raw),
                None => return None,
            }
        };
        let tagged = cat.is_some();
        if let Some(r) = self.row(id, cat) {
            return Some(Hit { cat: r.0, id, name: r.2.to_string(), tagged });
        }
        // Weapons (and DS1 armor) encode the upgrade level in the low digits.
        if self.game != Game::Ds2 && matches!(cat, None | Some(Cat::Armor)) {
            let base = id - id % 100;
            let level = id % 100;
            if level <= 15 {
                if let Some(r) = self.row(base, cat).filter(|r| matches!(r.0, Cat::Weapon | Cat::Armor)) {
                    return Some(Hit { cat: r.0, id, name: format!("{} +{level}", r.2), tagged });
                }
            }
        }
        None
    }

    /// Look up an item by category and id (DS2 ids carry no category bits).
    pub fn get(&self, cat: Cat, id: u32) -> Option<Hit> {
        self.lookup(if self.game == Game::Ds2 { id } else { cat.bits() | id })
    }

    pub fn search(&self, q: &str, cat: Option<Cat>, limit: usize) -> Vec<(Cat, u32, &'static str)> {
        let q = q.to_lowercase();
        self.rows
            .iter()
            .filter(|r| cat.map_or(true, |c| r.0 == c))
            .filter(|r| q.is_empty() || r.2.to_lowercase().contains(&q) || r.1.to_string() == q)
            .take(limit)
            .copied()
            .collect()
    }
}

pub fn db(game: Game) -> &'static ItemDb {
    static DS1: OnceLock<ItemDb> = OnceLock::new();
    static DS2: OnceLock<ItemDb> = OnceLock::new();
    static DS3: OnceLock<ItemDb> = OnceLock::new();
    static SDT: OnceLock<ItemDb> = OnceLock::new();
    match game {
        Game::Ds1r => DS1.get_or_init(|| ItemDb::parse(game, include_str!("../data/ds1.tsv"))),
        Game::Ds2 => DS2.get_or_init(|| ItemDb::parse(game, include_str!("../data/ds2.tsv"))),
        Game::Ds3 => DS3.get_or_init(|| ItemDb::parse(game, include_str!("../data/ds3.tsv"))),
        Game::Sekiro => SDT.get_or_init(|| ItemDb::parse(game, include_str!("../data/sekiro.tsv"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_load_and_decode() {
        let d3 = db(Game::Ds3);
        assert!(d3.len() > 3000);
        assert_eq!(d3.lookup(0x4000_0000 | 500).unwrap().name, "Ember");
        assert_eq!(d3.lookup(6320000).unwrap().name, "Moonlight Greatsword");
        assert_eq!(d3.lookup(6320005).unwrap().name, "Moonlight Greatsword +5");
        let d1 = db(Game::Ds1r);
        assert_eq!(d1.lookup(0x4000_0000 | 200).unwrap().name, "Estus Flask");
        assert_eq!(d1.lookup(0x2000_0000 | 100).unwrap().name, "Havel's Ring");
        assert_eq!(db(Game::Ds2).lookup(60010000).unwrap().name, "Lifegem");
        assert_eq!(db(Game::Sekiro).lookup(5100).unwrap().name, "Whirlwind Slash");
        assert!(d3.lookup(0).is_none());
        assert!(d3.lookup(0x7000_0001).is_none());
    }
}
