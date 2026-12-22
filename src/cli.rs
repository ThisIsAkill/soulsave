use crate::container::SaveFile;
use crate::games::Game;
use crate::additem;
use crate::world;
use crate::ds1char;
use crate::ds1world;
use crate::reinforce;
use crate::inventory;
use crate::items::Cat;
use crate::items::db;
use crate::scan::{find_utf16, find_values, fixed_blocks, read_uint, scan_stats, write_uint};
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::path::Path;

const HELP: &str = "soulsave - save editor for DS1R, DS2 SotFS, DS3 and Sekiro
(decrypted PS4 saves, and PC .sl2 files, which are decrypted automatically)

Run with no arguments to open the GUI (or with just a save file to open it in the GUI).

USAGE:
  soulsave info  <file>
  soulsave scan  <file> --game <ds1|ds2|ds3|sekiro>
  soulsave stats <file> --game <g> [--block N] [--set NAME=VALUE ...] [--no-fix-level]
  soulsave inv   <file> --game <g> [--table N]          list inventory
  soulsave qty   <file> --game <g> --table N <slot> <qty>
  soulsave swap  <file> --game <g> --table N <slot> <item id or name>
  soulsave add   <file> --game <g> [--table N] [--qty Q] [--level L] [--infusion I] <item id or name>
                                                       add a new item (weapons/armor reinforced)
  soulsave reinforce <file> --game <g> --table N <slot> --level L [--infusion I]
                                                       upgrade/infuse a weapon or armor you own
  soulsave upgrades --game <g> <item id or name>       show the infusions and max levels allowed
  soulsave flags <file> --game <g> [filter]            list world flags (bonfires, idols, bosses, NPCs...)
  soulsave flag  <file> --game <g> <on|off> <name or group>   set flags (all matches)
  soulsave ng    <file> --game <g> <0-7>               set NG+ cycle
  soulsave bosses|npcs <file> --game <ds3|sekiro>      list bosses / NPC states
  soulsave revive <file> --game <ds3|sekiro> <bosses | npcs | name>

Tools (all games):
  soulsave preset   <file> --game <g> <maxstats|unlock|killbosses|revivebosses> [--block N]
  soulsave giveall  <file> --game <g> [--table N] [--qty Q] <weapon|armor|ring|goods> [name filter]
  soulsave compare  <file> <other file> --game <g>      what changed between two saves
  soulsave export   <file> --game <g> [--block N] <out.txt>
  soulsave import   <file> --game <g> [--block N] [--table N] <in.txt>
  soulsave history  <file>                              saved versions (newest first)
  soulsave restore  <file> <number from history>
  soulsave search   <text>                              search the item tables of all four games
  soulsave roster   <file> --game <ds2|ds3> [<slot 1-10> <name> [H:MM:SS]]   load-screen names, play time

DS1 character (name, play time, covenant, equipment, Estus):
  soulsave char     <file> --game ds1                    show them
  soulsave rename   <file> --game ds1 <new name>         up to 13 characters
  soulsave playtime <file> --game ds1 <H:MM:SS | hours>
  soulsave covenant <file> --game ds1 <name or 0-9>
  soulsave equip    <file> --game ds1 [--table N] <equip slot 0-19 or name> <inventory slot | none>
  soulsave estus    <file> --game ds1 [--table N] --level <0-7> [--qty <charges 1-20>]

DS1 world (warp anywhere, respawn point, bosses, NPCs, event flags):
  soulsave locations [filter]                          every warp location (bonfires, bosses, NPCs...)
  soulsave where    <file> --game ds1                  current map, position, respawn point, deaths
  soulsave warp     <file> --game ds1 <location name>  or: warp <file> --game ds1 m15_01_00_00 X Y Z [angle deg]
  soulsave respawn  <file> --game ds1 <respawn point name or id>   where you go after dying / Homeward Bone
  soulsave bosses   <file> --game ds1                  list bosses, dead or alive
  soulsave npcs     <file> --game ds1                  list NPCs and their quest state
  soulsave revive   <file> --game ds1 <boss or NPC | bosses | npcs>
  soulsave kill     <file> --game ds1 <boss>           mark a boss defeated
  soulsave restart  <file> --game ds1 <NPC | npcs>     restart an NPC's questline
  soulsave eflag    <file> --game ds1 <flag id> [on|off]  read or set any event flag
  soulsave eflags   [filter]                           search the named event flags
  soulsave items --game <g> [search text]                 search the item table
  soulsave find  <file> <v1[,v2,...]> [--width 1|2|4] [--window BYTES]
  soulsave name  <file> <character name>
  soulsave get   <file> <offset> [--width 1|2|4]
  soulsave set   <file> <offset> <value> [--width 1|2|4]

Offsets accept hex (0x1A2B) or decimal. Every write keeps a one-time backup
(<file>.soulsave-backup) and recomputes MD5 checksums that were valid on load.";

struct Args {
    pos: Vec<String>,
    game: Option<Game>,
    block: usize,
    table: usize,
    qty: u32,
    qty_set: bool,
    sets: Vec<(String, u32)>,
    width: usize,
    window: usize,
    fix_level: bool,
    level: Option<u32>,
    infusion: Option<String>,
}

fn parse(args: &[String]) -> Result<Args> {
    let mut a = Args { pos: vec![], game: None, block: 0, table: 0, qty: 1, qty_set: false, sets: vec![], width: 4, window: 0x200, fix_level: true, level: None, infusion: None };
    let mut it = args.iter();
    while let Some(s) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| anyhow!("{s} needs a value"));
        match s.as_str() {
            "--game" | "-g" => {
                let v = val()?;
                a.game = Some(Game::from_id(&v).ok_or_else(|| anyhow!("unknown game '{v}' (ds1, ds2, ds3, sekiro)"))?)
            }
            "--block" | "-b" => a.block = val()?.parse()?,
            "--table" | "-t" => a.table = val()?.parse()?,
            "--qty" | "-q" => {
                a.qty = parse_num(&val()?)?;
                a.qty_set = true;
            }
            "--width" | "-w" => a.width = val()?.parse()?,
            "--window" => a.window = parse_num(&val()?)? as usize,
            "--no-fix-level" => a.fix_level = false,
            "--level" | "-l" => a.level = Some(parse_num(val()?.trim_start_matches('+'))?),
            "--infusion" | "-i" => a.infusion = Some(val()?),
            "--set" | "-s" => {
                let v = val()?;
                let (k, n) = v.split_once('=').ok_or_else(|| anyhow!("--set expects NAME=VALUE"))?;
                a.sets.push((k.trim().to_string(), parse_num(n.trim())?));
            }
            _ => a.pos.push(s.clone()),
        }
    }
    if ![1, 2, 4].contains(&a.width) {
        bail!("--width must be 1, 2 or 4");
    }
    Ok(a)
}

pub fn parse_num(s: &str) -> Result<u32> {
    let s = s.trim().replace('_', "");
    let r = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(h, 16)
    } else {
        s.parse()
    };
    r.with_context(|| format!("not a number: '{s}'"))
}

fn need_game(a: &Args) -> Result<Game> {
    a.game.ok_or_else(|| anyhow!("--game is required (ds1, ds2, ds3, sekiro)"))
}

fn load(a: &Args) -> Result<SaveFile> {
    let p = a.pos.get(1).ok_or_else(|| anyhow!("missing <file>"))?;
    let sf = SaveFile::load(Path::new(p))?;
    for w in sf.warnings() {
        eprintln!("warning: {w}");
    }
    Ok(sf)
}

pub fn run(args: &[String]) -> Result<()> {
    let a = parse(args)?;
    let cmd = a.pos.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "help" | "-h" | "--help" => println!("{HELP}"),
        "info" => {
            let sf = load(&a)?;
            println!("{}  ({} bytes, {})", sf.path.display(), sf.data.len(), if sf.is_bnd4 { "BND4 container" } else { "flat file" });
            for r in &sf.regions {
                println!(
                    "  {:<24} @0x{:08X} len 0x{:08X}  entropy {:.2}  checksum {:<10} {}",
                    r.name, r.start, r.len, r.entropy,
                    r.checksum.map(|c| format!("{c:?}")).unwrap_or_else(|| "none".into()),
                    r.crypto.as_ref().map(|c| format!("AES ({} key)", c.key_name)).unwrap_or_default()
                );
            }
        }
        "scan" => {
            let g = need_game(&a)?;
            let sf = load(&a)?;
            for fb in fixed_blocks(&sf, g) {
                println!("[fixed] {}", fb.label);
                for f in &fb.fields {
                    println!("      {:<20} {:>10}   @0x{:X} (u{})", f.name, f.value, f.offset, f.width * 8);
                }
            }
            if g == Game::Sekiro {
                println!("Use `set` on the offsets above, or `find` with values from your screen: {}", g.value_hints());
                return Ok(());
            }
            let blocks = scan_stats(&sf.data, g);
            if blocks.is_empty() {
                println!("No stat blocks found. Is the file decrypted, and is the game right?");
            }
            for (i, b) in blocks.iter().enumerate() {
                let name = b.name.as_deref().map(|n| format!("  name \"{n}\"")).unwrap_or_default();
                println!("[{i}] {} @0x{:X}  score {}{name}", b.layout.name, b.base, b.score);
                for f in b.stats.iter().chain(std::iter::once(&b.level)).chain(&b.extras) {
                    println!("      {:<14} {:>10}   @0x{:X}", f.name, f.value, f.offset);
                }
            }
        }
        "stats" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let mut blocks = scan_stats(&sf.data, g);
            if blocks.is_empty() {
                bail!("no stat blocks found");
            }
            let n = blocks.len();
            let b = blocks.get_mut(a.block).ok_or_else(|| anyhow!("block {} not found ({n} found)", a.block))?;
            if a.sets.is_empty() {
                bail!("nothing to change: pass --set NAME=VALUE (e.g. --set Vigor=40 --set Souls=999999)");
            }
            let mut level_set = false;
            for (k, v) in &a.sets {
                let is_stat = b.stats.iter().any(|f| f.name.eq_ignore_ascii_case(k));
                if is_stat && !(1..=99).contains(v) {
                    bail!("{k} must be 1-99");
                }
                let f = b
                    .all_fields_mut()
                    .find(|f| f.name.eq_ignore_ascii_case(k))
                    .ok_or_else(|| anyhow!("no field '{k}' in this block"))?;
                level_set |= f.name == "Level";
                f.value = *v;
            }
            if a.fix_level && !level_set {
                b.level.value = b.expected_level().max(1) as u32;
            }
            for f in b.all_fields_mut() {
                let f = f.clone();
                write_uint(&mut sf.data, f.offset, f.width, f.value)?;
            }
            println!("{} byte(s) changed", sf.changed_bytes());
            println!("{}", sf.save()?);
        }
        "items" => {
            let g = need_game(&a)?;
            let q = a.pos[1..].join(" ");
            for (c, id, name) in db(g).search(&q, None, 200) {
                let raw = if g == Game::Ds2 { id } else { c.bits() | id };
                println!("  {:<7} {:>10}  0x{raw:08X}  {name}", c.label(), id);
            }
        }
        "inv" => {
            let g = need_game(&a)?;
            let sf = load(&a)?;
            let tables = inventory::discover(&sf.data, db(g));
            if tables.is_empty() {
                println!("No inventory tables found.");
            }
            for (ti, t) in tables.iter().enumerate() {
                println!("[table {ti}] @0x{:X} stride {} slots {} items {} qty {}", t.first, t.stride, t.slots, t.hits,
                    t.qty_delta.map(|d| format!("{d:+}")).unwrap_or_else(|| "?".into()));
                if ti == a.table {
                    for (k, e) in inventory::entries(&sf.data, db(g), t).iter().enumerate() {
                        let (c, n) = e.hit.as_ref().map(|h| (h.cat.label(), h.name.as_str())).unwrap_or(("-", "(empty / unknown)"));
                        println!("   {k:>4}  {c:<7} {n:<45} x{:<5} id 0x{:08X} @0x{:X}", e.qty.map(|q| q.to_string()).unwrap_or_default(), e.raw, e.id_off);
                    }
                }
            }
        }
        "flags" => {
            let g = need_game(&a)?;
            let sf = load(&a)?;
            let filt = a.pos[2..].join(" ").to_lowercase();
            let ws = world::worlds(&sf, g);
            if ws.is_empty() {
                bail!("no world-flag block found in this file");
            }
            for w in &ws {
                println!("[{}]{}", w.label, w.ng.and_then(|(o, n)| read_uint(&sf.data, o, n)).map(|v| format!("  NG+ cycle {v}")).unwrap_or_default());
                for f in w.flags.iter().filter(|f| filt.is_empty() || f.group.to_lowercase().contains(&filt) || f.name.to_lowercase().contains(&filt)) {
                    println!("  [{}] {:<24} {}", if f.is_on(&sf.data) { "x" } else { " " }, f.group, f.name);
                }
            }
        }
        "flag" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let on = match a.pos.get(2).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => bail!("usage: flag <file> --game <g> <on|off> <name or group>"),
            };
            let q = a.pos[3..].join(" ").to_lowercase();
            if q.is_empty() {
                bail!("give a flag name or group (e.g. \"Bonfires\")");
            }
            let ws = world::worlds(&sf, g);
            let w = ws.get(a.block).ok_or_else(|| anyhow!("no world-flag block {} found", a.block))?;
            let hits: Vec<_> = w.flags.iter().filter(|f| f.group.to_lowercase().contains(&q) || f.name.to_lowercase().contains(&q)).collect();
            if hits.is_empty() {
                bail!("no flag matches '{q}'. Run `flags` to list them");
            }
            for f in &hits {
                f.set(&mut sf.data, on)?;
                println!("  {} {} / {}", if on { "set" } else { "cleared" }, f.group, f.name);
            }
            println!("{}", sf.save()?);
        }
        "search" => {
            let q = a.pos[1..].join(" ");
            for (g, c, id, n) in crate::extras::search_all(&q, 40) {
                println!("{:<7} {:<7} {:>10}  {n}", g.id(), c.label(), id);
            }
        }
        "history" => {
            let p = a.pos.get(1).ok_or_else(|| anyhow!("missing <file>"))?;
            for (i, (_p, label, size)) in crate::extras::history(Path::new(p)).iter().enumerate() {
                println!("{:>3}  {label}  ({size} bytes)", i + 1);
            }
        }
        "restore" => {
            let p = Path::new(a.pos.get(1).ok_or_else(|| anyhow!("missing <file>"))?);
            let n: usize = a.pos.get(2).ok_or_else(|| anyhow!("give the version number from `history`"))?.parse()?;
            let h = crate::extras::history(p);
            let v = h.get(n.wrapping_sub(1)).ok_or_else(|| anyhow!("no version {n}; run `history`"))?;
            println!("{}", crate::extras::restore(p, &v.0)?);
        }
        "compare" => {
            let g = need_game(&a)?;
            let sf = load(&a)?;
            let other = SaveFile::load(Path::new(a.pos.get(2).ok_or_else(|| anyhow!("missing <other file>"))?))?;
            for l in crate::extras::compare(&sf, &other, g) {
                println!("{l}");
            }
        }
        "preset" | "giveall" | "export" | "import" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let blocks = crate::scan::scan_stats(&sf.data, g);
            let tables = crate::inventory::discover(&sf.data, crate::items::db(g));
            let rest: Vec<&str> = a.pos[2..].iter().map(String::as_str).collect();
            match (cmd, rest.first().copied()) {
                ("preset", Some("maxstats")) => {
                    let b = blocks.get(a.block).ok_or_else(|| anyhow!("no character block {}", a.block))?;
                    crate::extras::max_stats(&mut sf.data, b, g, 99)?;
                    println!("all stats set to 99");
                }
                ("preset", Some(p @ ("unlock" | "killbosses" | "revivebosses"))) => {
                    let ws = world::worlds(&sf, g);
                    let mut n: usize = ws
                        .iter()
                        .map(|w| match p {
                            "unlock" => crate::extras::unlock_travel(&mut sf.data, w),
                            "killbosses" => crate::extras::kill_all_bosses(&mut sf.data, w),
                            _ => world::revive_all_bosses(&mut sf.data, w),
                        })
                        .sum();
                    if g == Game::Ds1r && p != "unlock" {
                        let (_c, an) = ds1world::open(&sf, a.block)?;
                        for (f, _) in ds1world::bosses() {
                            if ds1world::boss_dead(&sf.data, &an, *f) != (p == "killbosses") {
                                ds1world::set_boss(&mut sf.data, &an, *f, p == "killbosses")?;
                                n += 1;
                            }
                        }
                    }
                    println!("{n} flag(s) changed");
                }
                ("preset", _) => bail!("presets: maxstats, unlock, killbosses, revivebosses"),
                ("giveall", Some(c)) => {
                    let cat = match c {
                        "weapon" | "weapons" => Cat::Weapon,
                        "armor" => Cat::Armor,
                        "ring" | "rings" => Cat::Ring,
                        "goods" | "items" => Cat::Goods,
                        _ => bail!("category: weapon, armor, ring or goods"),
                    };
                    let items = crate::extras::bundle(g, cat, &rest[1..].join(" "));
                    let t = tables.get(a.table).ok_or_else(|| anyhow!("no inventory table {}", a.table))?;
                    let (added, skipped, err) = crate::extras::give_all(&mut sf, g, t, &items, if a.qty_set { a.qty } else { 99 })?;
                    println!("{} matching, {added} added, {skipped} skipped{}", items.len(), err.map(|e| format!(", stopped: {e}")).unwrap_or_default());
                }
                ("export", Some(out)) => {
                    let b = blocks.get(a.block).ok_or_else(|| anyhow!("no character block {}", a.block))?;
                    std::fs::write(out, crate::extras::export(&sf, g, b))?;
                    println!("exported to {out}");
                    return Ok(());
                }
                ("import", Some(inp)) => {
                    let b = blocks.get(a.block).ok_or_else(|| anyhow!("no character block {}", a.block))?;
                    let t = tables.get(a.table).ok_or_else(|| anyhow!("no inventory table {}", a.table))?;
                    println!("{}", crate::extras::import(&mut sf, g, b, t, &std::fs::read_to_string(inp)?)?);
                }
                _ => bail!("missing argument; see `soulsave help`"),
            }
            println!("{}", sf.save()?);
        }
        "roster" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let r = crate::extras::roster(&sf, g);
            ensure!(!r.is_empty(), "no load-screen list found in this file (DS3 PS4: userdata0010)");
            match a.pos.get(2) {
                None => {
                    for e in &r {
                        let t = read_uint(&sf.data, e.time_off, 4).unwrap_or(0);
                        println!("slot {:>2}  {:<16} {}:{:02}:{:02}", e.slot + 1, e.name, t / 3600, t % 3600 / 60, t % 60);
                    }
                    return Ok(());
                }
                Some(slot) => {
                    let slot: usize = slot.parse()?;
                    let e = r.iter().find(|e| e.slot + 1 == slot).ok_or_else(|| anyhow!("slot {slot} is empty"))?;
                    let name = a.pos.get(3).ok_or_else(|| anyhow!("missing name"))?;
                    crate::extras::set_roster_name(&mut sf.data, e, name)?;
                    if let Some(t) = a.pos.get(4) {
                        write_uint(&mut sf.data, e.time_off, 4, (parse_time(t)? / 1000) as u32)?;
                    }
                }
            }
            println!("{}", sf.save()?);
        }
        "ng" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let v = parse_num(a.pos.get(2).ok_or_else(|| anyhow!("missing NG+ value"))?)?;
            if g == Game::Ds1r {
                let c = ds1_char(&sf, a.block)?;
                ds1char::set_ng(&mut sf.data, &c, v)?;
                println!("{}", sf.save()?);
                return Ok(());
            }
            let ws = world::worlds(&sf, g);
            let w = ws.get(a.block).ok_or_else(|| anyhow!("no slot found"))?;
            world::set_ng(&mut sf.data, w, v)?;
            println!("{}", sf.save()?);
        }
        "char" | "rename" | "playtime" | "covenant" | "equip" | "estus" => {
            let g = need_game(&a)?;
            ensure!(g == Game::Ds1r, "these commands are for Dark Souls Remastered (--game ds1)");
            let mut sf = load(&a)?;
            let c = ds1_char(&sf, a.block)?;
            let rest = a.pos[2..].join(" ");
            let table = || -> Result<inventory::Table> {
                inventory::discover(&sf.data, db(g)).get(a.table).cloned().ok_or_else(|| anyhow!("inventory table {} not found", a.table))
            };
            match cmd {
                "char" => {
                    let d = &sf.data;
                    let ms = ds1char::play_time_ms(d, &c);
                    println!("{}  (stat block @0x{:X})", ds1char::name(d, &c), c.base);
                    println!("  Class      {}", ds1char::CLASSES.get(ds1char::byte(d, &c, ds1char::CLASS) as usize).unwrap_or(&"?"));
                    println!("  Play time  {}:{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
                    println!("  Covenant   {}", ds1char::COVENANTS.get(ds1char::byte(d, &c, ds1char::COVENANT) as usize).unwrap_or(&"?"));
                    println!("  NG+ cycle  {}", ds1char::byte(d, &c, ds1char::NG));
                    let t = table()?;
                    if let Some((_, lvl, _)) = ds1char::estus(d, &t) {
                        let q = ds1char::estus(d, &t).and_then(|x| x.0.qty).unwrap_or(0);
                        println!("  Estus      +{lvl}, {q} charges");
                    }
                    println!("  Equipment:");
                    for e in ds1char::equipment(d, &c) {
                        let name = if e.id == u32::MAX { "-".to_string() } else { db(g).lookup(e.id).map(|h| h.name).unwrap_or(format!("id {}", e.id)) };
                        let name = if ds1char::SLOTS[e.slot].1 == ds1char::SlotKind::Hair { db(g).get(Cat::Armor, e.id).map(|h| h.name).unwrap_or(name) } else { name };
                        println!("    {:>2} {:<13} {name}", e.slot, ds1char::SLOTS[e.slot].0);
                    }
                    return Ok(());
                }
                "rename" => ds1char::set_name(&mut sf.data, &c, &rest)?,
                "playtime" => {
                    let ms = parse_time(&rest)?;
                    ds1char::set_play_time_ms(&mut sf.data, &c, ms)?
                }
                "covenant" => {
                    let v = match parse_num(&rest) {
                        Ok(n) => n,
                        Err(_) => ds1char::COVENANTS.iter().position(|n| n.eq_ignore_ascii_case(&rest)).ok_or_else(|| anyhow!("unknown covenant; one of: {}", ds1char::COVENANTS.join(", ")))? as u32,
                    };
                    ds1char::set_covenant(&mut sf.data, &c, v)?
                }
                "equip" => {
                    let t = table()?;
                    let (slot_arg, inv_arg) = (a.pos.get(2).cloned().unwrap_or_default(), a.pos[3..].join(" "));
                    let slot = match slot_arg.parse::<usize>() {
                        Ok(n) => n,
                        Err(_) => ds1char::SLOTS.iter().position(|s| s.0.replace(' ', "").eq_ignore_ascii_case(&slot_arg.replace(' ', ""))).ok_or_else(|| anyhow!("unknown equip slot '{slot_arg}'"))?,
                    };
                    let es = inventory::entries(&sf.data, db(g), &t);
                    let e = if inv_arg.eq_ignore_ascii_case("none") { None } else { Some(es.get(inv_arg.parse::<usize>()?).ok_or_else(|| anyhow!("inventory slot out of range"))?.clone()) };
                    println!("{}", ds1char::equip(&mut sf.data, &c, &t, slot, e.as_ref())?);
                }
                _ => {
                    let t = table()?;
                    let lvl = a.level.ok_or_else(|| anyhow!("--level is required"))?;
                    let q = if a.qty_set { a.qty } else { ds1char::estus(&sf.data, &t).and_then(|x| x.0.qty).unwrap_or(5) };
                    println!("{}", ds1char::set_estus(&mut sf, &t, lvl, q)?);
                }
            }
            println!("{}", sf.save()?);
        }
        "locations" | "eflags" => {
            let q = a.pos.get(1).map(|s| s.to_lowercase()).unwrap_or_default();
            if cmd == "locations" {
                for l in ds1world::locations() {
                    let line = format!("{:<34} {:<11} {}", l.area, l.kind, l.name);
                    if line.to_lowercase().contains(&q) {
                        println!("{line}");
                    }
                }
            } else {
                for (id, n, note) in ds1world::named_flags() {
                    let line = format!("{id:>9}  {n}  {note}");
                    if line.to_lowercase().contains(&q) {
                        println!("{}", line.chars().take(160).collect::<String>());
                    }
                }
            }
        }
        "bosses" | "npcs" | "revive" if need_game(&a)? != Game::Ds1r => {
            let mut sf = load(&a)?;
            let ws = world::worlds(&sf, need_game(&a)?);
            let w = ws.get(a.block).ok_or_else(|| anyhow!("no world-flag block {} found", a.block))?;
            let rest = a.pos[2..].join(" ").to_lowercase();
            let npcs = world::ds3_npcs(w);
            match cmd {
                "bosses" => {
                    for f in w.flags.iter().filter(|f| world::is_boss_flag(f)) {
                        println!("{:<60} {}", f.name, if f.is_on(&sf.data) { "defeated" } else { "alive" });
                    }
                    return Ok(());
                }
                "npcs" => {
                    ensure!(!npcs.is_empty(), "NPC states are known for Dark Souls III only");
                    for n in &npcs {
                        println!("{:<36} {}", n.name, n.status(&sf.data));
                    }
                    return Ok(());
                }
                _ if rest == "bosses" => println!("cleared {} boss-defeated flag(s)", world::revive_all_bosses(&mut sf.data, w)),
                _ if rest == "npcs" => {
                    for n in &npcs {
                        let st = n.status(&sf.data);
                        if st == "Dead" || st == "Hostile" {
                            n.revive(&mut sf.data)?;
                            println!("{}: {st} → revived", n.name);
                        }
                    }
                }
                _ => {
                    if let Some(n) = npcs.iter().find(|n| n.name.to_lowercase().contains(&rest)) {
                        n.revive(&mut sf.data)?;
                        println!("{}: revived", n.name);
                    } else {
                        let hits: Vec<_> = w.flags.iter().filter(|f| world::is_boss_flag(f) && f.name.to_lowercase().contains(&rest)).collect();
                        ensure!(!hits.is_empty(), "nothing matches '{rest}' (try: revive bosses | revive npcs | revive <name>)");
                        for f in hits {
                            f.set(&mut sf.data, false)?;
                            println!("{}: revived", f.name);
                        }
                    }
                }
            }
            println!("{}", sf.save()?);
        }
        "where" | "warp" | "respawn" | "bosses" | "npcs" | "revive" | "kill" | "restart" | "eflag" => {
            let g = need_game(&a)?;
            ensure!(g == Game::Ds1r, "these commands are for Dark Souls Remastered (--game ds1)");
            let mut sf = load(&a)?;
            let (_c, an) = ds1world::open(&sf, a.block)?;
            let rest = a.pos[2..].join(" ");
            let d = &mut sf.data;
            match cmd {
                "where" => {
                    let p = ds1world::place(d, &an);
                    let key = ds1world::map_key(p.map);
                    let r = ds1world::respawn(d, &an);
                    println!("Map       {key} ({})", ds1world::area_name(&key));
                    println!("Position  {:.2} {:.2} {:.2}  facing {:.0}°", p.pos[0], p.pos[1], p.pos[2], p.angle.to_degrees());
                    println!("Respawn   {} ({r})", ds1world::respawns().iter().find(|x| x.0 == r).map_or("?", |x| x.1.as_str()));
                    println!("Deaths    {}", ds1world::deaths(d, &an));
                    return Ok(());
                }
                "bosses" => {
                    for (f, n) in ds1world::bosses() {
                        println!("{:<30} {}", n, if ds1world::boss_dead(d, &an, *f) { "defeated" } else { "alive" });
                    }
                    return Ok(());
                }
                "npcs" => {
                    for n in ds1world::npcs() {
                        println!("{:<36} {}", n.name, ds1world::npc_status(d, &an, n));
                    }
                    return Ok(());
                }
                "warp" => {
                    if a.pos.len() >= 6 && a.pos[2].starts_with('m') && a.pos[2].contains('_') {
                        let map = ds1world::map_raw(&a.pos[2]).ok_or_else(|| anyhow!("map must look like m15_01_00_00"))?;
                        let n = |i: usize| -> Result<f32> { Ok(a.pos.get(i).ok_or_else(|| anyhow!("missing coordinate"))?.parse::<f32>()?) };
                        let ang = a.pos.get(6).map(|x| x.parse::<f32>()).transpose()?.unwrap_or(0.0);
                        ds1world::set_place(d, &an, ds1world::Place { map, pos: [n(3)?, n(4)?, n(5)?], angle: ang.to_radians() })?;
                        println!("Warped to {} {} {} {} (unsaved)", a.pos[2], a.pos[3], a.pos[4], a.pos[5]);
                    } else {
                        println!("{}", ds1world::warp(d, &an, ds1world::find_location(&rest)?)?);
                    }
                }
                "respawn" => {
                    let id = match rest.parse::<u32>() {
                        Ok(n) => n,
                        Err(_) => {
                            let ql = rest.to_lowercase();
                            let m: Vec<_> = ds1world::respawns().iter().filter(|r| r.1.to_lowercase().contains(&ql)).collect();
                            ensure!(m.len() == 1, "'{rest}' matches {} respawn points: {}", m.len(), m.iter().take(10).map(|r| r.1.as_str()).collect::<Vec<_>>().join(", "));
                            m[0].0
                        }
                    };
                    ds1world::set_respawn(d, &an, id)?;
                }
                "revive" | "kill" => {
                    let dead = cmd == "kill";
                    match rest.to_lowercase().as_str() {
                        "bosses" | "all bosses" => {
                            for (f, _) in ds1world::bosses() {
                                ds1world::set_boss(d, &an, *f, dead)?;
                            }
                            println!("All bosses {}", if dead { "marked defeated" } else { "revived" });
                        }
                        "npcs" | "all npcs" if !dead => {
                            for n in ds1world::npcs() {
                                let s = ds1world::npc_status(d, &an, n);
                                if s == "Dead" || s == "Hostile" {
                                    println!("{}", ds1world::revive_npc(d, &an, n)?);
                                }
                            }
                        }
                        _ => match ds1world::find_boss(&rest) {
                            Ok((f, n)) => {
                                ds1world::set_boss(d, &an, f, dead)?;
                                println!("{n}: {}", if dead { "defeated" } else { "revived" });
                            }
                            Err(_) if !dead => println!("{}", ds1world::revive_npc(d, &an, ds1world::find_npc(&rest)?)?),
                            Err(e) => return Err(e),
                        },
                    }
                }
                "restart" => {
                    if rest.eq_ignore_ascii_case("npcs") {
                        for n in ds1world::npcs() {
                            println!("{}", ds1world::restart_npc(d, &an, n)?);
                        }
                    } else {
                        println!("{}", ds1world::restart_npc(d, &an, ds1world::find_npc(&rest)?)?);
                    }
                }
                _ => {
                    let id: u32 = a.pos.get(2).ok_or_else(|| anyhow!("missing flag id"))?.parse()?;
                    match a.pos.get(3).map(|s| s.to_lowercase()) {
                        None => {
                            let v = ds1world::get_flag(d, &an, id).ok_or_else(|| anyhow!("flag {id} is outside the DS1 flag space"))?;
                            println!("{id} {} {}", if v { "on" } else { "off" }, ds1world::flag_name(id).unwrap_or(""));
                            return Ok(());
                        }
                        Some(v) => ds1world::set_flag(d, &an, id, matches!(v.as_str(), "on" | "1" | "true"))?,
                    }
                }
            }
            println!("{}", sf.save()?);
        }
        "add" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let tables = inventory::discover(&sf.data, db(g));
            let t = tables.get(a.table).ok_or_else(|| anyhow!("inventory table {} not found; run `inv` first", a.table))?.clone();
            let q = a.pos[2..].join(" ");
            let (cat, id) = resolve_item(g, &q)?;
            let opts = reinforce::options(g, cat, id);
            let (cur_inf, cur_lvl) = { let (_, i, l) = reinforce::split(g, cat, id); (i, l) };
            let inf = match &a.infusion { Some(x) => pick_infusion(&opts, x)?, None => cur_inf };
            let lvl = a.level.unwrap_or(cur_lvl);
            if (a.level.is_some() || a.infusion.is_some()) && !opts.upgradable() {
                bail!("this item can't be reinforced");
            }
            println!("{}", additem::add_reinforced(&mut sf, g, &t, cat, id, a.qty, inf, lvl)?);
            if let Some(n) = opts.note.filter(|_| a.level.is_some()) {
                println!("note: {n}");
            }
            println!("{}", sf.save()?);
        }
        "upgrades" => {
            let g = need_game(&a)?;
            let (cat, id) = resolve_item(g, &a.pos[1..].join(" "))?;
            let opts = reinforce::options(g, cat, id);
            let name = db(g).get(cat, id).map(|h| h.name).unwrap_or_default();
            if !opts.upgradable() {
                println!("{name}: can't be reinforced");
            } else {
                println!("{name}:");
                for p in &opts.paths {
                    println!("  {:<10} +0..+{}", p.name, p.max);
                }
                if let Some(n) = opts.note {
                    println!("note: {n}");
                }
            }
        }
        "reinforce" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let tables = inventory::discover(&sf.data, db(g));
            let t = tables.get(a.table).ok_or_else(|| anyhow!("table {} not found; run `inv` first", a.table))?.clone();
            let es = inventory::entries(&sf.data, db(g), &t);
            let slot: usize = a.pos.get(2).ok_or_else(|| anyhow!("missing <slot>"))?.parse()?;
            let e = es.get(slot).ok_or_else(|| anyhow!("slot {slot} out of range"))?.clone();
            let h = e.hit.clone().ok_or_else(|| anyhow!("slot is empty"))?;
            let opts = reinforce::options(g, h.cat, h.id);
            let (cur_inf, cur_lvl) = additem::current_reinforce(&sf.data, g, &e);
            let inf = match &a.infusion { Some(x) => pick_infusion(&opts, x)?, None => cur_inf };
            let lvl = a.level.unwrap_or(cur_lvl);
            println!("{}", additem::set_reinforce(&mut sf, g, &t, &e, inf, lvl)?);
            println!("{}", sf.save()?);
        }
        "qty" | "swap" => {
            let g = need_game(&a)?;
            let mut sf = load(&a)?;
            let tables = inventory::discover(&sf.data, db(g));
            let t = tables.get(a.table).ok_or_else(|| anyhow!("table {} not found; run `inv` first", a.table))?.clone();
            let es = inventory::entries(&sf.data, db(g), &t);
            let slot: usize = a.pos.get(2).ok_or_else(|| anyhow!("missing <slot>"))?.parse()?;
            let e = es.get(slot).ok_or_else(|| anyhow!("slot {slot} out of range"))?.clone();
            let arg = a.pos[3..].join(" ");
            if cmd == "qty" {
                inventory::set_qty(&mut sf.data, &t, &e, parse_num(&arg)?)?;
            } else {
                let cat = e.hit.as_ref().map(|h| h.cat).ok_or_else(|| anyhow!("slot is empty"))?;
                let id = match parse_num(&arg) {
                    Ok(n) => n & 0x0FFF_FFFF,
                    Err(_) => {
                        let m = db(g).search(&arg, Some(cat), 2);
                        match m.as_slice() {
                            [one] => one.1,
                            [] => bail!("no {} named like '{arg}'", cat.label()),
                            _ => bail!("'{arg}' is ambiguous; use `items` to find the exact id"),
                        }
                    }
                };
                inventory::replace(&mut sf.data, db(g), &t, &e, cat, id)?;
            }
            println!("{}", sf.save()?);
        }
        "find" => {
            let sf = load(&a)?;
            let list = a.pos.get(2).ok_or_else(|| anyhow!("missing values, e.g. 12345 or 12345,3"))?;
            let values: Vec<u32> = list.split(',').map(parse_num).collect::<Result<_>>()?;
            let res = find_values(&sf.data, &values, a.width, a.window, 200);
            println!("{} match(es)", res.len());
            for c in res {
                let s: Vec<String> = c.offsets.iter().zip(&values).map(|(o, v)| format!("{v}@0x{o:X}")).collect();
                println!("  {}", s.join("  "));
            }
        }
        "name" => {
            let sf = load(&a)?;
            let name = a.pos[2..].join(" ");
            for o in find_utf16(&sf.data, &name) {
                println!("  '{name}' (UTF-16) @0x{o:X}");
            }
        }
        "get" => {
            let sf = load(&a)?;
            let off = parse_num(a.pos.get(2).ok_or_else(|| anyhow!("missing <offset>"))?)? as usize;
            let v = read_uint(&sf.data, off, a.width).ok_or_else(|| anyhow!("offset outside file"))?;
            println!("0x{off:X} (u{}) = {v} (0x{v:X})", a.width * 8);
        }
        "set" => {
            let mut sf = load(&a)?;
            let off = parse_num(a.pos.get(2).ok_or_else(|| anyhow!("missing <offset>"))?)? as usize;
            let v = parse_num(a.pos.get(3).ok_or_else(|| anyhow!("missing <value>"))?)?;
            let old = read_uint(&sf.data, off, a.width).ok_or_else(|| anyhow!("offset outside file"))?;
            write_uint(&mut sf.data, off, a.width, v)?;
            println!("0x{off:X}: {old} -> {v}");
            println!("{}", sf.save()?);
        }
        other => bail!("unknown command '{other}'. Run `soulsave help`."),
    }
    Ok(())
}

/// Resolve "Life Ring", "0x20004E20" or "40010000" to (category, id).
fn ds1_char(sf: &SaveFile, n: usize) -> Result<ds1char::Character> {
    ds1char::characters(sf).into_iter().nth(n).ok_or_else(|| anyhow!("no DS1 character found (the name check must pass); is the game right?"))
}

/// "2:27:30", "147:05" (h:mm) or "2.5" (hours) -> milliseconds.
fn parse_time(s: &str) -> Result<u32> {
    let s = s.trim();
    let parts: Vec<&str> = s.split(':').collect();
    let secs: f64 = match parts.as_slice() {
        [h] => h.parse::<f64>()? * 3600.0,
        [h, m] => h.parse::<f64>()? * 3600.0 + m.parse::<f64>()? * 60.0,
        [h, m, sec] => h.parse::<f64>()? * 3600.0 + m.parse::<f64>()? * 60.0 + sec.parse::<f64>()?,
        _ => bail!("time must look like 2:27:30 or 2.5"),
    };
    ensure!(secs >= 0.0, "time can't be negative");
    Ok((secs * 1000.0) as u32)
}

fn pick_infusion(opts: &reinforce::Options, x: &str) -> Result<u32> {
    if let Ok(n) = x.parse::<u32>() {
        if opts.paths.iter().any(|p| p.infusion == n) {
            return Ok(n);
        }
    }
    opts.paths
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(x))
        .map(|p| p.infusion)
        .ok_or_else(|| anyhow!("infusion '{x}' isn't available for this item (choices: {})", opts.paths.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")))
}

fn resolve_item(g: Game, q: &str) -> Result<(Cat, u32)> {
    let idb = db(g);
    if let Ok(n) = parse_num(q) {
        if let Some(h) = idb.lookup(n) {
            return Ok((h.cat, h.id));
        }
        bail!("{n} (0x{n:X}) is not a known {} item id", g.name());
    }
    let all = idb.search(q, None, 5000);
    let exact: Vec<_> = all.iter().filter(|r| r.2.eq_ignore_ascii_case(q)).collect();
    match (exact.as_slice(), all.as_slice()) {
        ([one], _) => Ok((one.0, one.1)),
        ([], [one]) => Ok((one.0, one.1)),
        ([], []) => bail!("no item named like '{q}'. Try `soulsave items --game {} {q}`", g.id()),
        (many, _) if !many.is_empty() => bail!(
            "'{q}' matches several ids: {}. Pass the id instead",
            many.iter().map(|r| format!("{} {}", r.0.label(), r.1)).collect::<Vec<_>>().join(", ")
        ),
        (_, many) => bail!(
            "'{q}' is ambiguous ({} matches, e.g. {}). Use the exact name or id",
            many.len(),
            many.iter().take(5).map(|r| r.2).collect::<Vec<_>>().join(", ")
        ),
    }
}
