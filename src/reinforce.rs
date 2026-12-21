//! Weapon / armor reinforcement (upgrade level and infusion).
//!
//! DS1R and DS3 encode both in the item id: base + infusion*100 + level.
//! The infusions a weapon has are the rows that exist in the game's own item table,
//! so an infusion is only offered when the game defines it. Maximum levels follow the
//! game's upgrade paths (Fextralife "Upgrades", "Twinkling Titanite", "Titanite Scale",
//! "Dragon Scale" and "Boss Soul Weapons" pages, and The Grand Archives DS3 table's rule
//! that special weapons stop at half the normal maximum). Where an item's path cannot be
//! confirmed, the maximum is capped at +5, a level every upgradable item has.
//! DS2 keeps the level in the inventory record (byte 12) instead of the id.

use crate::games::Game;
use crate::items::{db, Cat, ItemDb};
use anyhow::{bail, ensure, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub name: String,
    /// Infusion index (id offset = index * 100 in DS1/DS3).
    pub infusion: u32,
    pub max: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub paths: Vec<Path>,
    /// Shown to the user when the limit is a safety cap rather than a confirmed value.
    pub note: Option<&'static str>,
}

impl Options {
    pub fn upgradable(&self) -> bool {
        self.paths.iter().any(|p| p.max > 0)
    }
}

const DS1_PATHS: [(&str, u32); 10] = [
    ("Normal", 15),
    ("Crystal", 5),
    ("Lightning", 5),
    ("Raw", 5),
    ("Magic", 10),
    ("Enchanted", 5),
    ("Divine", 10),
    ("Occult", 5),
    ("Fire", 10),
    ("Chaos", 5),
];

const DS3_INFUSIONS: [&str; 16] = [
    "Normal", "Heavy", "Sharp", "Refined", "Simple", "Crystal", "Fire", "Chaos", "Lightning", "Deep", "Dark", "Poison", "Blood", "Raw",
    "Blessed", "Hollow",
];

/// DS3 weapons that stop at +5 (Twinkling Titanite, Titanite Scale and boss soul weapons).
const DS3_SPECIAL: &[&str] = &[
    // Twinkling Titanite
    "Irithyll Straight Sword", "Anri's Straight Sword", "Sunlight Straight Sword", "Morion Blade", "Black Knight Sword",
    "Fume Ultra Greatsword", "Black Knight Greatsword", "Pontiff Knight Curved Sword", "Old Wolf Curved Sword", "Darkdrift",
    "Chaos Blade", "Bloodlust", "Black Knight Greataxe", "Heysel Pick", "Morne's Great Hammer", "Smough's Great Hammer",
    "Yorshka's Spear", "Golden Ritual Spear", "Dragonslayer Spear", "Black Knight Glaive", "Immolation Tinder",
    "Pontiff Knight Great Scythe", "Witch's Locks", "Irithyll Rapier", "Dragonslayer Greatbow", "Onislayer Greatbow", "Valorheart",
    "Onyx Blade", "Quakestone Hammer", "Millwood Greatbow", "Izalith Staff", "Man-grub's Staff", "Archdeacon's Great Staff",
    "White Hair Talisman", "Sunless Talisman", "Crystal Chime", "Caitha's Chime",
    // Titanite Scale
    "Crescent Moon Sword", "Curse Ward Greatshield", "Dragonrider Bow", "Dragon Tooth", "Eleonora", "Sage's Crystal Staff",
    "Shield of Want", "Tailbone Short Sword", "Tailbone Spear", "Storm Ruler", "Dragonhead Shield", "Dragonhead Greatshield",
    "Earth Seeker",
    // Boss soul weapons
    "Hollowslayer Greatsword", "Arstor's Spear", "Vordt's Great Hammer", "Crystal Sage's Rapier", "Farron Greatsword",
    "Wolf Knight's Greatsword", "Dancer's Enchanted Swords", "Wolnir's Holy Sword", "Demon's Greataxe", "Demon's Fist",
    "Old King's Great Hammer", "Greatsword of Judgment", "Profaned Greatsword", "Yhorm's Great Machete", "Cleric's Candlestick",
    "Dragonslayer Greataxe", "Moonlight Greatsword", "Gundyr's Halberd", "Lothric's Holy Sword", "Lorian's Greatsword",
    "Twin Princes' Greatsword", "Storm Curved Sword", "Dragonslayer Swordspear", "Firelink Greatsword", "Friede's Great Scythe",
    "Rose of Ariandel", "Demon's Scar", "Frayed Blade", "Gael's Greatsword", "Darkmoon Longbow", "Repeating Crossbow",
    "Yhorm's Greatshield", "Dragonslayer Greatshield",
    // Per-item wiki pages (Twinkling Titanite, +5)
    "Aquamarine Dagger", "Ringed Knight Straight Sword", "Ledo's Great Hammer", "Ringed Knight Spear", "Crucifix of the Mad King",
    "Sacred Chime of Filianore", "Preacher's Right Arm", "Ringed Knight Paired Greatswords", "Havel's Greatshield", "Sacred Bloom Shield",
    "Ancient Dragon Greatshield", "Pontiff Knight Shield", "Black Knight Shield", "Silver Knight Shield", "Crest Shield",
    "Dragon Crest Shield", "Grass Crest Shield", "Golden Wing Crest Shield", "Spirit Tree Crest Shield", "Ethereal Oak Shield",
    "Moaning Shield", "Wolf Knight's Greatshield", "Greatshield of Glory",
];

/// DS3 weapons that cannot be infused but follow the normal titanite path to +10.
const DS3_REGULAR_10: &[&str] = &[
    "Short Bow", "Composite Bow", "Longbow", "White Birch Bow", "Black Bow of Pharis", "Light Crossbow", "Arbalest", "Heavy Crossbow",
    "Sniper Crossbow", "Knight's Crossbow", "Sorcerer's Staff", "Court Sorcerer's Staff", "Heretic's Staff", "Mendicant's Staff",
    "Storyteller's Staff", "Talisman", "Canvas Talisman", "Saint's Talisman", "Sunlight Talisman", "Cleric's Sacred Chime",
    "Priest's Chime", "Pyromancy Flame",
    // Per-item wiki pages (Titanite, +10)
    "Scholar's Candlestick", "Handmaid's Dagger", "Executioner's Greatsword", "Butcher Knife", "Gargoyle Flame Hammer",
    "Gargoyle Flame Spear", "Soldering Iron", "Spotted Whip", "Yorshka's Chime", "Witchtree Branch", "Saint-tree Bellvine",
    "Pyromancer's Parting Flame", "Murky Longstaff", "Avelyn",
];

/// name -> max level, from a `name<TAB>max` or `cat<TAB>name<TAB>max` table.
fn table(src: &'static str) -> std::collections::HashMap<String, u32> {
    src.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| {
            let v: Vec<&str> = l.split('\t').collect();
            let (n, m) = (v[v.len() - 2], v[v.len() - 1]);
            Some((n.to_lowercase(), m.parse().ok()?))
        })
        .collect()
}

fn ds1_armor() -> &'static std::collections::HashMap<String, u32> {
    static T: std::sync::OnceLock<std::collections::HashMap<String, u32>> = std::sync::OnceLock::new();
    T.get_or_init(|| table(include_str!("../data/ds1_armor_reinforce.tsv")))
}

fn ds2_table() -> &'static std::collections::HashMap<String, u32> {
    static T: std::sync::OnceLock<std::collections::HashMap<String, u32>> = std::sync::OnceLock::new();
    T.get_or_init(|| table(include_str!("../data/ds2_reinforce.tsv")))
}

fn one(max: u32, label: &str) -> Options {
    if max == 0 {
        return Options::default();
    }
    Options { paths: vec![Path { name: label.into(), infusion: 0, max }], note: None }
}

const CAP_NOTE: &str = "Limited to +5: this item's upgrade path can't be confirmed, and +5 is valid for every upgradable item.";

fn name_of(g: &ItemDb, cat: Cat, id: u32) -> Option<String> {
    g.get(cat, id).map(|h| h.name)
}

fn exists(g: &ItemDb, cat: Cat, id: u32) -> bool {
    g.search(&id.to_string(), Some(cat), 1).first().map_or(false, |r| r.1 == id)
}

/// Split an id into (base id, infusion index, level). DS2 ids carry neither.
pub fn split(game: Game, cat: Cat, id: u32) -> (u32, u32, u32) {
    match (game, cat) {
        (Game::Ds1r, Cat::Weapon) if (1_330_000..1_333_000).contains(&id) => {
            // Pyromancy flames: each level is its own row, 100 apart.
            let base = if id >= 1_332_000 { 1_332_000 } else { 1_330_000 };
            (base, 0, (id - base) / 100)
        }
        (Game::Ds1r, Cat::Weapon) => (id - id % 1000, (id % 1000) / 100, id % 100),
        (Game::Ds1r, Cat::Armor) => (id - id % 100, 0, id % 100),
        (Game::Ds3, Cat::Weapon) if id >= 1_000_000 => (id - id % 10_000, (id % 10_000) / 100, id % 100),
        _ => (id, 0, 0),
    }
}

/// The reinforcement choices the game allows for this item (`id` may be upgraded already).
pub fn options(game: Game, cat: Cat, id: u32) -> Options {
    let g = db(game);
    let (base, _, _) = split(game, cat, id);
    let Some(name) = name_of(g, cat, base) else { return Options::default() };
    let none = Options::default();
    match (game, cat) {
        (Game::Ds1r, Cat::Weapon) => {
            if base == 1_330_000 || base == 1_332_000 {
                let max = (1..=15).take_while(|k| exists(g, cat, base + k * 100)).count() as u32;
                return Options { paths: vec![Path { name: "Normal".into(), infusion: 0, max }], note: None };
            }
            let lname = name.to_lowercase();
            let no_upgrade = name.starts_with("[Ghost]")
                || (2_000_000..2_200_000).contains(&base)
                || base < 100_000
                || (900_000..1_000_000).contains(&base)
                || (1_300_000..1_400_000).contains(&base)
                || lname.contains("skull lantern")
                || lname.contains("catalyst")
                || lname.starts_with("unused");
            if no_upgrade {
                return none;
            }
            if exists(g, cat, base + 100) {
                let paths = DS1_PATHS
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| exists(g, cat, base + *k as u32 * 100))
                    .map(|(k, (n, max))| Path { name: (*n).into(), infusion: k as u32, max: *max })
                    .collect();
                Options { paths, note: None }
            } else {
                // Unique, boss soul and dragon weapons all stop at +5 in DS1.
                Options { paths: vec![Path { name: "Unique".into(), infusion: 0, max: 5 }], note: None }
            }
        }
        (Game::Ds1r, Cat::Armor) => {
            // Per-set wiki data; armor not listed (hair, naked slots, cut items) can't be upgraded.
            let max = ds1_armor().get(&name.to_lowercase()).copied().unwrap_or(0);
            one(max, if max == 5 { "Unique" } else { "Normal" })
        }
        (Game::Ds3, Cat::Weapon) => {
            let lname = name.to_lowercase();
            let no_upgrade = base < 1_000_000
                || ["fists", "dark hand", "torch", "follower torch"].contains(&lname.as_str())
                || lname.contains("test")
                || lname.contains("debug")
                || lname.starts_with("ghost");
            if no_upgrade {
                return none;
            }
            if DS3_SPECIAL.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                return Options { paths: vec![Path { name: "Special".into(), infusion: 0, max: 5 }], note: None };
            }
            if exists(g, cat, base + 100) {
                let paths = DS3_INFUSIONS
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| exists(g, cat, base + *k as u32 * 100))
                    .map(|(k, n)| Path { name: (*n).into(), infusion: k as u32, max: 10 })
                    .collect();
                return Options { paths, note: None };
            }
            if DS3_REGULAR_10.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                return Options { paths: vec![Path { name: "Normal".into(), infusion: 0, max: 10 }], note: None };
            }
            Options { paths: vec![Path { name: "Normal".into(), infusion: 0, max: 5 }], note: Some(CAP_NOTE) }
        }
        (Game::Ds2, Cat::Weapon) => {
            if name == "Binoculars" {
                return none;
            }
            // The special/boss weapon groups are complete in the game's cost table: anything else is +10.
            let max = ds2_table().get(&name.to_lowercase()).copied().unwrap_or(10);
            let mut o = one(max, if max == 5 { "Special" } else { "Normal" });
            o.note = Some("Infusions are kept as they are.");
            o
        }
        (Game::Ds2, Cat::Armor) => match ds2_table().get(&name.to_lowercase()) {
            Some(&m) => one(m, if m == 5 { "Special" } else { "Normal" }),
            None => Options {
                paths: vec![Path { name: "Normal".into(), infusion: 0, max: 5 }],
                note: Some("Limited to +5: this armor isn't named in the game's upgrade-cost table, so it can't be confirmed whether it goes to +10."),
            },
        },
        _ => none,
    }
}

/// The id (DS1/DS3) for `base` reinforced along `infusion` to `level`, checked against `options`.
pub fn make_id(game: Game, cat: Cat, base_or_id: u32, infusion: u32, level: u32) -> Result<u32> {
    let opts = options(game, cat, base_or_id);
    let Some(p) = opts.paths.iter().find(|p| p.infusion == infusion) else {
        bail!("that infusion doesn't exist for this item");
    };
    ensure!(level <= p.max, "+{level} is above this item's maximum (+{})", p.max);
    let (base, _, _) = split(game, cat, base_or_id);
    Ok(match (game, cat) {
        (Game::Ds1r, Cat::Weapon) if base == 1_330_000 || base == 1_332_000 => base + level * 100,
        (Game::Ds1r | Game::Ds3, _) => base + infusion * 100 + level,
        _ => base,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wid(game: Game, name: &str) -> u32 {
        db(game).search(name, Some(Cat::Weapon), 50).into_iter().find(|r| r.2 == name).unwrap().1
    }

    #[test]
    fn ds1_paths_follow_the_item_table() {
        let ls = wid(Game::Ds1r, "Longsword");
        let o = options(Game::Ds1r, Cat::Weapon, ls);
        assert_eq!(o.paths.len(), 10);
        assert_eq!(o.paths[0], Path { name: "Normal".into(), infusion: 0, max: 15 });
        assert_eq!(make_id(Game::Ds1r, Cat::Weapon, ls, 8, 10).unwrap(), ls + 810, "Fire +10");
        assert!(make_id(Game::Ds1r, Cat::Weapon, ls, 1, 6).is_err(), "Crystal stops at +5");
        assert_eq!(db(Game::Ds1r).lookup(ls + 810).unwrap().name, "Longsword [Fire] +10");
        // Upgraded ids map back to the same options.
        assert_eq!(options(Game::Ds1r, Cat::Weapon, ls + 810).paths.len(), 10);
        let drake = wid(Game::Ds1r, "Drake Sword");
        assert_eq!(options(Game::Ds1r, Cat::Weapon, drake).paths, vec![Path { name: "Unique".into(), infusion: 0, max: 5 }]);
        assert!(!options(Game::Ds1r, Cat::Weapon, wid(Game::Ds1r, "Talisman")).upgradable());
        assert!(!options(Game::Ds1r, Cat::Weapon, wid(Game::Ds1r, "Wooden Arrow")).upgradable());
        let pf = wid(Game::Ds1r, "Pyromancy Flame");
        assert_eq!(options(Game::Ds1r, Cat::Weapon, pf).paths[0].max, 15);
        assert_eq!(make_id(Game::Ds1r, Cat::Weapon, pf, 0, 15).unwrap(), 1_331_500);
        assert_eq!(options(Game::Ds1r, Cat::Weapon, wid(Game::Ds1r, "Ascended Pyromancy Flame")).paths[0].max, 5);
    }

    fn aid(game: Game, name: &str) -> u32 {
        db(game).search(name, Some(Cat::Armor), 50).into_iter().find(|r| r.2 == name).unwrap().1
    }

    #[test]
    fn armor_and_ds2_limits() {
        let g = Game::Ds1r;
        assert_eq!(options(g, Cat::Armor, aid(g, "Elite Knight Armor")).paths[0].max, 10);
        assert_eq!(options(g, Cat::Armor, aid(g, "Black Knight Helm")).paths[0].max, 5);
        assert!(!options(g, Cat::Armor, aid(g, "Havel's Armor")).upgradable());
        assert!(!options(g, Cat::Armor, aid(g, "Smough's Helm")).upgradable());
        assert_eq!(make_id(g, Cat::Armor, aid(g, "Elite Knight Armor"), 0, 10).unwrap(), aid(g, "Elite Knight Armor") + 10);
        let g = Game::Ds2;
        assert_eq!(options(g, Cat::Weapon, wid(g, "Claymore")).paths[0].max, 10);
        assert_eq!(options(g, Cat::Weapon, wid(g, "Moonlight Greatsword")).paths[0].max, 5);
        assert_eq!(options(g, Cat::Weapon, wid(g, "Drangleic Sword")).paths[0].max, 5);
        assert_eq!(options(g, Cat::Armor, aid(g, "Alva Armor")).paths[0].max, 10, "seen at +10 in a real save");
        assert_eq!(options(g, Cat::Armor, aid(g, "Havel's Armor")).paths[0].max, 5);
    }

    #[test]
    fn ds3_infusions_and_special_weapons() {
        let ls = wid(Game::Ds3, "Long Sword");
        let o = options(Game::Ds3, Cat::Weapon, ls);
        assert_eq!(o.paths.len(), 16);
        assert!(o.paths.iter().all(|p| p.max == 10));
        let id = make_id(Game::Ds3, Cat::Weapon, ls, 2, 10).unwrap();
        assert_eq!(id, ls + 210);
        assert!(db(Game::Ds3).lookup(id).unwrap().name.contains("+10"));
        let mlgs = wid(Game::Ds3, "Moonlight Greatsword");
        assert_eq!(options(Game::Ds3, Cat::Weapon, mlgs).paths[0].max, 5);
        assert!(make_id(Game::Ds3, Cat::Weapon, mlgs, 0, 6).is_err());
        assert_eq!(options(Game::Ds3, Cat::Weapon, wid(Game::Ds3, "Longbow")).paths[0].max, 10);
        assert!(!options(Game::Ds3, Cat::Weapon, wid(Game::Ds3, "Fists")).upgradable());
        assert!(!options(Game::Ds3, Cat::Armor, 101000).upgradable());
        assert_eq!(options(Game::Ds3, Cat::Weapon, wid(Game::Ds3, "Avelyn")).paths[0].max, 10);
        assert_eq!(options(Game::Ds3, Cat::Weapon, wid(Game::Ds3, "Havel's Greatshield")).paths[0].max, 5);
        // No DS3 weapon is left on the unconfirmed +5 cap.
        let capped: Vec<_> = db(Game::Ds3)
            .search("", Some(Cat::Weapon), 10_000)
            .into_iter()
            .filter(|r| r.1 % 10_000 == 0 && options(Game::Ds3, Cat::Weapon, r.1).note.is_some())
            .map(|r| r.2)
            .collect();
        assert!(capped.is_empty(), "{capped:?}");
        // Every listed special weapon is a real item name.
        for n in DS3_SPECIAL.iter().chain(DS3_REGULAR_10) {
            assert!(db(Game::Ds3).search(n, Some(Cat::Weapon), 50).iter().any(|r| r.2.eq_ignore_ascii_case(n)), "{n} not in DS3 table");
        }
    }
}
