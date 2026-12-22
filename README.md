# SoulSave

A cross-platform (macOS / Windows / Linux) save editor for Dark Souls Remastered,
Dark Souls II: SotFS, Dark Souls III and Sekiro. Written in Rust, with a GUI (egui) and a CLI.
Opens **decrypted PS4 saves** and **PC `.sl2` files**. PC files are decrypted on load and
re-encrypted on save automatically.

## PS4: the decryption step

The PS4 encrypts saves with a key tied to the console. No PC or Mac tool can read them directly.

1. Export and decrypt the save with **Apollo Save Tool** (jailbroken PS4) or **Save Wizard**.
2. Open the decrypted file (e.g. `userdata0000`) in SoulSave, edit, Save.
3. Re-encrypt / resign it with the same tool and import it back to the console.

SoulSave warns you if a file still looks encrypted.

## Features

| | DS1R | DS2 | DS3 | Sekiro |
|---|---|---|---|---|
| Stats + Soul Level (auto-found) | ✔ | ✔ (verified on real saves) | ✔ | n/a |
| Character-name check on found stat blocks | ✔ | ✔ | ✔ | |
| Souls / Soul Memory / Humanity | ✔ | ✔ | ✔ | |
| HP, Posture, Attack Power, Sen, Emblems, Skill Points | | | | ✔ |
| Inventory: view with names, change quantities | ✔ | ✔ | ✔ | ✔ |
| Inventory: **add new items** | all | all | all (weapons/armor via handle table) | goods |
| **Reinforce weapons** (level + infusion), when adding or on owned items | all paths (+15/+10/+5) | +10, boss/special +5 | +10 with 16 infusions; special weapons +5 | |
| **Reinforce armor** | +10, unique +5, some none | +10, special +5 | (DS3 armor has no upgrades) | |
| Inventory: swap an item for another | all | goods | goods | goods |
| **World flags**: bonfires, bosses, doors, NPCs… | warp switch + warp bonfires + any flag | light any bonfire (77) | 600+ flags | bosses, mini-bosses, idols, endings |
| NG+ cycle | ✔ | ✔ (journey) | ✔ | ✔ |
| Name, play time, covenant, class | ✔ | deaths, hollowing, class, covenant, gender | covenant, embered | play time |
| **Equipment**: weapons, ammo, armor, rings, quick items | ✔ | | | |
| Estus Flask level (+0–+7) and charges | ✔ | | | |
| **Warp anywhere** (197 places in 17 maps, or any coordinates) | ✔ | via lit bonfires | via bonfires | via Sculptor's Idols |
| **Revive bosses** | ✔ | | ✔ | ✔ |
| **Revive NPCs** | ✔ (+ restart questlines) | | ✔ (16 NPCs) | |
| Respawn point (any of 67) | ✔ | | | |
| **Tools tab**: presets (max stats, unlock all warps, kill / revive all bosses) | ✔ | ✔ | ✔ | warps, bosses |
| **Give all items of a type** (e.g. all rings, all Titanite) | ✔ | ✔ | ✔ | goods |
| **Compare two saves**, **export / import a character** | ✔ | ✔ | ✔ | compare |
| **Backup history** (every save kept, restore any) | ✔ | ✔ | ✔ | ✔ |
| Load-screen names and play time | | ✔ | ✔ | |
| Item search across all four games | ✔ | ✔ | ✔ | ✔ |
| Item table (IDs, search) | 1865 | 1236 | 3597 | 569 |
| Value finder, hex editor | ✔ | ✔ | ✔ | ✔ |
| PC `.sl2` decrypt/re-encrypt | ✔ | ✔ (PKCS#7) | ✔ | (not encrypted) |
| PS4 second encryption layer | ✔ (auto) | | | |
| MD5 checksum auto-fix | ✔ | ✔ | ✔ | ✔ |

### How it finds things without hard-coded offsets

* **Stats:** each game's Soul Level is a fixed function of its stats (DS1: sum−82,
  DS2: sum−53, DS3: sum−89). SoulSave scans for blocks that satisfy this. It then
  checks that the character name sits where expected, and a found name is shown as a green ✔.
* **Inventory:** it looks for evenly spaced runs of 4-byte values that are real item IDs
  from the game's item table. Random data doesn't form such runs, so the item table itself
  confirms each match. On a real DS2 save this found all 570 items, at the exact position
  the dedicated DS2 editor uses.
* **Adding items:** done per game. Each writer first confirms the layout from your own save:
  * **DS1R:** counters are found relative to the name-checked stat block.
  * **DS3:** every existing weapon and armor in the inventory must match the item-handle
    table. The handle table must re-parse, exactly 52 bytes larger, afterwards. The 52 bytes
    removed to keep the slot size unchanged must be confirmed empty padding.
  * **All games:** the new item must show up in a rescan before the change is kept.
* **World flags (DS3):** the save stores the game's event-flag buffer. Bit positions come
  from The Grand Archives cheat table. That mapping was cross-checked against an existing
  DS3 save editor: 42 of 43 bosses and bonfires line up, and the 43rd is a 2-byte write
  that covers the table's byte. The flag block is found by walking the slot's block layout,
  checking every block size along the way.

### Safety

* The first save writes `<file>.soulsave-backup` (the untouched original).
* Before writing, the rebuilt file is decoded again in memory and must match what you
  edited. After writing, it is read back and compared.
* Only checksums that were valid on load are recomputed.
* Soul Level is kept consistent with stats by default.
* Duplicate consumables are refused (change the quantity instead).

## Build

```bash
cargo build --release      # binary at target/release/soulsave
cargo test
```

### Mac app

```bash
tools/make_mac_app.sh            # builds target/SoulSave.app
tools/make_mac_app.sh --install  # and copies it to /Applications
```

The app is signed ad hoc (not notarized), so on another Mac, open it the first time with
right-click → Open.

On Windows and Linux, `cargo build --release` gives a single executable you can run directly.

## CLI

```bash
soulsave info  DS30000.sl2
soulsave scan  DS30000.sl2 --game ds3
soulsave stats DS30000.sl2 --game ds3 --set Vigor=40 --set Souls=999999
soulsave inv   DS30000.sl2 --game ds3
soulsave qty   DS30000.sl2 --game ds3 --table 0 3 99            # slot 3 -> 99
soulsave swap  DS30000.sl2 --game ds3 --table 0 2 "Titanite Chunk"
soulsave items --game sekiro gourd
soulsave find  userdata0000 123456,7 --window 0x200
soulsave set   userdata0000 0x344D0 999999
soulsave add   userdata0000 --game ds3 "Dark Sword"
soulsave add   USERDATA_01  --game ds2 --qty 10 "Lifegem"
soulsave add   userdata0000 --game ds1 --infusion Lightning --level 5 Claymore
soulsave reinforce userdata0000 --game ds1 23 --infusion Fire --level 10
soulsave upgrades --game ds3 "Moonlight Greatsword"
soulsave flags userdata0000 --game ds3 bosses
soulsave flag  userdata0000 --game ds3 on Bonfires
soulsave ng    userdata0000 --game ds3 1
soulsave char     userdata0000 --game ds1
soulsave rename   userdata0000 --game ds1 "Solaire"
soulsave playtime userdata0000 --game ds1 12:30:00
soulsave covenant userdata0000 --game ds1 "Darkwraith"
soulsave equip    userdata0000 --game ds1 "Ring 2" 79       # inventory slot 79
soulsave estus    userdata0000 --game ds1 --level 7 --qty 20
```

Run `soulsave` with no arguments for the GUI, or `soulsave <save file>` to open that file in it
(the game is detected from the character name).

## Checked on real PS4 saves

* **DS1R:** everything in the table above.
* **DS2 SotFS** (decrypted with Garlic Saves): stats, deaths, hollowing, class, covenant,
  journey, inventory, adding rings, bonfires (in the world file `userdata0011`-`0020`), and the
  load-screen name and play time (`userdata0000`, 296 bytes earlier than on PC).
* **DS3** (decrypted with Garlic Saves): stats, covenant, embered, NG+, all world flags (bosses,
  NPCs, Lords of Cinder), revive bosses and NPCs, adding rings, and the load-screen name and play
  time (`userdata0010`). On PS4 the item-handle table starts at slot + 0x6C, not + 0x70.
* **Sekiro:** not yet; only synthetic test files.

## Not supported yet

* **11 DS2 armor pieces are capped at +5:** the Jester's and Knight sets, Old Bell Helm, Leydia
  Gauntlets and Sanctum Soldier Gauntlet. Their wiki pages contradict themselves or are missing.
  Every other weapon and armor limit is confirmed:
  * **DS1R:** wiki set pages.
  * **DS2:** the game's own upgrade-cost table (Paramdex), checked against six real saves, plus
    wiki set pages.
  * **DS3:** the item table's infusions, plus wiki lists and item pages.

  DS2 infusions are kept as they are, but can't be changed yet.
* **Sekiro:** adding prosthetic tools and combat arts. These live in the handle table, and
  the only public implementation is inconsistent (it writes 42 bytes over a 60-byte record).
* **Warping to exact coordinates in DS2, DS3 and Sekiro.** Where these games store your
  position in the save has not been published, so they get bonfire/idol unlocks instead.
* **DS2 boss revive, DS2 NPCs, Sekiro NPCs.** No confirmed flag locations yet.
  DS2 bonfires are in the world data, which on PS4 is a different `userdata` file from the
  character: open that file to light bonfires.
* **DS2, DS3 and Sekiro equipment editing, and DS3 name/play time.**
* **DS1R attuned spells and covenant rank.** Neither could be located in a real save.
  The load-screen copy of the name and play time (in `userdata0010`) is not changed;
  the game rewrites it the next time it saves.
* **Adding new weapons or armor to DS3 PS4 saves.** Each one makes the item-handle table 52
  bytes longer, which on PC is taken from empty padding at the end of the slot. A real PS4 slot
  has data right up to its last byte, so this is refused (nothing is changed). Goods and rings
  can be added, and owned weapons can be reinforced or swapped.
* **DS3 storage box adds.** Items go into the main inventory only. The storage box is
  shown as its own inventory table.

## Data sources and credits

* Item names: [soulsmods/Paramdex](https://github.com/soulsmods/Paramdex) row names
  (`tools/gen_items.py` regenerates `data/*.tsv`). Sekiro English names from
  [alfizari/Sekiro-Save-Editor](https://github.com/alfizari/Sekiro-Save-Editor) (Apache-2.0).
* PC SL2 keys, entry format and DS1R/DS2/DS3 souls offsets:
  [jtesta/souls_givifier](https://github.com/jtesta/souls_givifier) (GPL-3.0).
  This project is therefore GPL-3.0-or-later.
* Sekiro slot offsets and inventory record format: alfizari/Sekiro-Save-Editor.
* DS1R, DS2 and DS3 inventory/handle-table formats, DS2 stat offsets, DS1R counters and warp
  bytes, DS1R PS4 second-layer key, and DS3 slot block layout: alfizari's
  [DS1R](https://github.com/alfizari/Dark-Souls-Remastered-Save-Editor) (Apache-2.0),
  [DS2](https://github.com/alfizari/Dark-Souls-2-Save-Editor-PS4-PC) (MIT),
  [DS3](https://github.com/alfizari/Dark-Souls-3-Save-Editor-PS4-PC) (MIT) and
  [DS1R PS4 decrypt](https://github.com/alfizari/Dark-Souls-Remastered-Save-decrypt-PS4) projects.
  Only format facts were used; none of their code is included or run.
* DS1R class/covenant offsets: [DSR Gadget](https://github.com/JKAnderson/DSR-Gadget) (GPL-3.0)
  `ChrData2` field list. NG+ offset: alfizari's DS1R editor. Equipment table, play time and name
  copy: mapped from a real PS4 save.
* DS3 extra flags (boss victory, NPC deaths and hostility, rewards, covenants, endings),
  Sekiro flags (bosses, mini-bosses, Sculptor's Idols, endings), DS2 bonfires and character
  fields: [sl2-analyzer](https://github.com/darthdemono/sl2-analyzer) (Apache-2.0), via
  `tools/gen_progress.py`.
* DS1R world: map layouts, NPC flag blocks, death/hostility flags and flag names from
  [dark-souls-refactored](https://github.com/LukeLavan/dark-souls-refactored) (MPL-2.0;
  `tools/gen_ds1_world.py` regenerates `data/ds1_*.tsv`), respawn point names from DSR Gadget,
  event-flag region position from [sl2-analyzer](https://github.com/darthdemono/sl2-analyzer) (Apache-2.0).
* DS3 world flags: [The Grand Archives DS3 cheat table](https://github.com/The-Grand-Archives/Dark-Souls-III-CT-TGA)
  (`tools/gen_flags.py` regenerates `data/ds3_flags.tsv`).
* Upgrade limits: `data/ds1_armor_reinforce.tsv` and `data/ds2_armor_wiki.tsv` (Fextralife wiki set pages), `data/ds2_reinforce.tsv` (`tools/gen_reinforce.py`, from Paramdex DS2S ReinforceCostParam names).
* `tests/fixtures/ds2_USERDATA_01`: a real DS2 save slot from alfizari's DS2 editor (MIT; see `tests/fixtures/NOTICE.md`).
