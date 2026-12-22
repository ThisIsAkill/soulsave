//! Per-game knowledge. Stat blocks are *found* by the level formula
//! (level = sum(stats) - constant), so wrong offsets here make a layout
//! find nothing rather than corrupt anything. Each game also has a generic
//! packed fallback layout whose stats are labelled "Stat N".

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Game {
    Ds1r,
    Ds2,
    Ds3,
    Sekiro,
}

#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    Base,
    Level,
}

#[derive(Clone, Debug)]
pub struct Extra {
    pub name: &'static str,
    pub anchor: Anchor,
    pub offset: isize,
    pub width: usize,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub name: String,
    /// (stat name, byte offset from block base)
    pub stats: Vec<(String, usize)>,
    pub width: usize,
    pub level_const: i64,
    /// Games whose constant depends on the starting class (DS1): accepted range.
    /// A block using a constant other than `level_const` must also pass the name check.
    pub level_const_range: Option<(i64, i64)>,
    /// Expected level offset from base, if known; otherwise searched nearby.
    pub level_offset: Option<usize>,
    pub level_widths: Vec<usize>,
    pub extras: Vec<Extra>,
    /// Labels come from community research rather than the generic fallback.
    pub labelled: bool,
    /// UTF-16 character name position relative to the level field, if known.
    pub name_after_level: Option<usize>,
}

/// A field at a fixed offset from the start of a character slot's data.
#[derive(Clone, Debug)]
pub struct Fixed {
    pub name: &'static str,
    pub offset: usize,
    pub width: usize,
    pub min: u32,
    pub max: u32,
}

const fn fx(name: &'static str, offset: usize, width: usize, min: u32, max: u32) -> Fixed {
    Fixed { name, offset, width, min, max }
}

fn named(names: &[&str], offs: &[usize]) -> Vec<(String, usize)> {
    names.iter().zip(offs).map(|(n, o)| (n.to_string(), *o)).collect()
}

fn packed(count: usize, width: usize) -> Vec<(String, usize)> {
    (0..count).map(|i| (format!("Stat {}", i + 1), i * width)).collect()
}

impl Game {
    pub const ALL: [Game; 4] = [Game::Ds1r, Game::Ds2, Game::Ds3, Game::Sekiro];

    pub fn name(self) -> &'static str {
        match self {
            Game::Ds1r => "Dark Souls Remastered",
            Game::Ds2 => "Dark Souls II: Scholar of the First Sin",
            Game::Ds3 => "Dark Souls III",
            Game::Sekiro => "Sekiro: Shadows Die Twice",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Game::Ds1r => "ds1",
            Game::Ds2 => "ds2",
            Game::Ds3 => "ds3",
            Game::Sekiro => "sekiro",
        }
    }

    pub fn from_id(s: &str) -> Option<Game> {
        Game::ALL.into_iter().find(|g| g.id().eq_ignore_ascii_case(s))
    }

    pub fn max_level(self) -> u32 {
        match self {
            Game::Ds1r => 713,
            Game::Ds2 => 838,
            Game::Ds3 => 802,
            Game::Sekiro => 0,
        }
    }

    /// Hints for the value finder: things the player can read off the screen.
    pub fn value_hints(self) -> &'static str {
        match self {
            Game::Ds1r => "Souls held, Humanity, Soul Level, a stack size (e.g. number of Green Blossoms).",
            Game::Ds2 => "Souls held, Soul Memory, Soul Level, a stack size (e.g. Lifegems).",
            Game::Ds3 => "Souls held, Soul Level, a stack size (e.g. Ember count).",
            Game::Sekiro => "Sen, Skill Points, Attack Power, Prayer Beads held, Gourd Seeds, Spirit Emblems. Enter 2-3 of them together to find the player block.",
        }
    }

    /// Fields at fixed offsets inside one character slot. Shown only when every
    /// value is in its plausible range, so a wrong base shows nothing.
    pub fn fixed_fields(self) -> Vec<Fixed> {
        match self {
            // Offsets from alfizari/Sekiro-Save-Editor (same for PC slots and PS4 userdata).
            Game::Sekiro => vec![
                fx("Vitality (Max HP)", 0x3446C, 4, 1, 100_000),
                fx("Max Posture", 0x34488, 4, 1, 100_000),
                fx("Attack Power", 0x3449C, 1, 1, 99),
                fx("Sen", 0x344D0, 4, 0, 999_999_999),
                fx("Spirit Emblem limit", 0x3459A, 1, 0, 99),
                fx("Skill Points", 0x345B4, 4, 0, 9_999),
                fx("Play time (seconds)", 0x33F80, 4, 0, u32::MAX),
            ],
            _ => vec![],
        }
    }

    pub fn layouts(self) -> Vec<Layout> {
        let souls = Extra { name: "Souls", anchor: Anchor::Level, offset: 4, width: 4 };
        match self {
            Game::Ds3 => vec![
                Layout {
                    name: "DS3 PlayerGameData".into(),
                    stats: named(
                        &["Vigor", "Attunement", "Endurance", "Strength", "Dexterity", "Intelligence", "Faith", "Luck", "Vitality"],
                        &[0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x28],
                    ),
                    width: 4,
                    level_const: 89,
                    level_const_range: None,
                    level_offset: Some(0x2C),
                    level_widths: vec![4],
                    extras: vec![
                        souls.clone(),
                        Extra { name: "Soul Memory", anchor: Anchor::Level, offset: 8, width: 4 },
                        Extra { name: "Embered", anchor: Anchor::Base, offset: 188, width: 1 },
                        Extra { name: "Covenant", anchor: Anchor::Base, offset: 3944, width: 4 },
                    ],
                    labelled: true,
                    // souls field sits 20 bytes before the name (confirmed by souls_givifier)
                    name_after_level: Some(0x18),
                },
                generic(9, 4, 89),
            ],
            Game::Ds1r => vec![
                Layout {
                    name: "DS1 ChrData".into(),
                    stats: named(
                        &["Vitality", "Attunement", "Endurance", "Strength", "Dexterity", "Intelligence", "Faith", "Resistance"],
                        &[0x00, 0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x48],
                    ),
                    width: 4,
                    level_const: 82,
                    // DS1 Soul Level = stats − class constant: Sorcerer 79 … Pyromancer/Wanderer 83.
                    level_const_range: Some((79, 83)),
                    level_offset: Some(0x50),
                    level_widths: vec![4],
                    extras: vec![
                        souls.clone(),
                        Extra { name: "Humanity", anchor: Anchor::Base, offset: 0x44, width: 4 },
                        // Shown on the load screen (copied into the menu file); total souls collected.
                        Extra { name: "Total souls collected", anchor: Anchor::Level, offset: 8, width: 4 },
                    ],
                    labelled: true,
                    // souls at slot+0xE0, name at slot+0xF4 (confirmed by souls_givifier)
                    name_after_level: Some(0x18),
                },
                Layout { name: "DS1 stride-8 (generic)".into(), stats: (0..8).map(|i| (format!("Stat {}", i + 1), i * 8)).collect(), ..generic(8, 4, 82) },
                generic(8, 4, 82),
            ],
            Game::Ds2 => vec![
                // Verified on real DS2 saves (alfizari/Dark-Souls-2-Save-Editor-PS4-PC samples):
                // stats u16 at slot+0x20, Soul Level u32 at +0x38, souls +0x3C, name +0x3C0.
                Layout {
                    name: "DS2 PlayerParam".into(),
                    stats: named(
                        &["Vigor", "Endurance", "Vitality", "Attunement", "Strength", "Dexterity", "Intelligence", "Faith", "Adaptability"],
                        &[0, 2, 4, 6, 8, 10, 12, 14, 16],
                    ),
                    width: 2,
                    level_const: 53,
                    level_const_range: None,
                    level_offset: Some(0x18),
                    level_widths: vec![4],
                    extras: vec![
                        Extra { name: "Souls", anchor: Anchor::Level, offset: 4, width: 4 },
                        Extra { name: "Soul Memory", anchor: Anchor::Level, offset: 8, width: 4 },
                        Extra { name: "Souls counter (unknown)", anchor: Anchor::Level, offset: 12, width: 4 },
                        Extra { name: "Deaths", anchor: Anchor::Base, offset: 72, width: 4 },
                        Extra { name: "Hollowing", anchor: Anchor::Base, offset: 347, width: 1 },
                        Extra { name: "Gender", anchor: Anchor::Base, offset: 346, width: 1 },
                        Extra { name: "Starting class", anchor: Anchor::Base, offset: 992, width: 1 },
                        Extra { name: "Covenant", anchor: Anchor::Base, offset: 157, width: 1 },
                        Extra { name: "Journey (1 = first playthrough)", anchor: Anchor::Base, offset: 996, width: 2 },
                    ],
                    labelled: true,
                    name_after_level: Some(0x388),
                },
                generic(9, 4, 53),
            ],
            Game::Sekiro => vec![],
        }
    }
}

/// Named values for fields that hold an id (shown as a drop-down in the app).
pub fn choices(game: Game, field: &str) -> Option<&'static [(u32, &'static str)]> {
    Some(match (game, field) {
        (Game::Ds3, "Embered") | (Game::Ds2, "Gender") => match game {
            Game::Ds3 => &[(0, "No (hollow)"), (1, "Yes")],
            _ => &[(0, "Male"), (1, "Female")],
        },
        (Game::Ds3, "Covenant") => &[
            (0, "None"),
            (0xA000_2710, "Blade of the Darkmoon"),
            (0xA000_2724, "Watchdogs of Farron"),
            (0xA000_272E, "Aldrich Faithful"),
            (0xA000_2738, "Warrior of Sunlight"),
            (0xA000_2742, "Mound-makers"),
            (0xA000_274C, "Way of Blue"),
            (0xA000_2756, "Blue Sentinels"),
            (0xA000_2760, "Rosaria's Fingers"),
            (0xA000_276A, "Spears of the Church"),
        ],
        (Game::Ds2, "Covenant") => &[
            (0, "None"),
            (1, "Heirs of the Sun"),
            (2, "Blue Sentinels"),
            (3, "Brotherhood of Blood"),
            (4, "Way of Blue"),
            (5, "Rat King"),
            (6, "Bell Keepers"),
            (7, "Dragon Remnants"),
            (8, "Company of Champions"),
            (9, "Pilgrims of Dark"),
        ],
        (Game::Ds2, "Starting class") => &[(1, "Warrior"), (2, "Knight"), (4, "Bandit"), (6, "Cleric"), (7, "Sorcerer"), (8, "Explorer"), (9, "Swordsman"), (10, "Deprived")],
        _ => return None,
    })
}

fn generic(count: usize, width: usize, level_const: i64) -> Layout {
    Layout {
        name: format!("generic packed u{} x{}", width * 8, count),
        stats: packed(count, width),
        width,
        level_const,
        level_const_range: None,
        level_offset: None,
        level_widths: vec![4, 2],
        extras: vec![],
        labelled: false,
        name_after_level: None,
    }
}
