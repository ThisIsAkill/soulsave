#!/usr/bin/env python3
"""Generate the DS1R world tables (locations, NPCs, bosses, respawn points, named flags).

usage: gen_ds1_world.py <dark-souls-refactored checkout> <DSR-Gadget Bonfires.txt> <out data dir>

Inputs (read as data only):
  * LukeLavan/dark-souls-refactored (MPL-2.0): maps/*.json (DSR map layouts), events/*.evs.py
    (NPC state-flag ranges and starting flags), events/constants/FLAGS.py (flag names).
  * JKAnderson/DSR-Gadget (GPL-3.0): Resources/Bonfires.txt (respawn/warp point ids and names).
"""
import glob
import json
import math
import os
import re
import sys

ref, gadget_bonfires, out = sys.argv[1:4]

MAP_NAMES = {
    "m10_00_00_00": "Depths",
    "m10_01_00_00": "Undead Burg / Parish",
    "m10_02_00_00": "Firelink Shrine",
    "m11_00_00_00": "Painted World of Ariamis",
    "m12_00_00_01": "Darkroot Garden / Basin",
    "m12_01_00_00": "Oolacile (DLC)",
    "m13_00_00_00": "The Catacombs",
    "m13_01_00_00": "Tomb of the Giants",
    "m13_02_00_00": "Great Hollow / Ash Lake",
    "m14_00_00_00": "Blighttown / Quelaag's Domain",
    "m14_01_00_00": "Demon Ruins / Lost Izalith",
    "m15_00_00_00": "Sen's Fortress",
    "m15_01_00_00": "Anor Londo",
    "m16_00_00_00": "New Londo Ruins / Valley of Drakes",
    "m17_00_00_00": "Duke's Archives / Crystal Cave",
    "m18_00_00_00": "Kiln of the First Flame",
    "m18_01_00_00": "Northern Undead Asylum",
}

# NPC state-flag blocks: (first, last, name). Ranges and starting flags come from the game's
# common event 50 (see events/common.evs.py Preconstructor); names were matched through the
# character parts each map's events pass with the range (entity ids 6000-6750 follow the
# same order as the blocks).
NPCS = [
    (1000, 1029, "Solaire of Astora"),
    (1030, 1059, "Darkmoon Knightess"),
    (1060, 1089, "Oscar, Knight of Astora"),
    (1090, 1109, "Big Hat Logan"),
    (1110, 1119, "Griggs of Vinheim"),
    (1120, 1139, "Dusk of Oolacile"),
    (1140, 1169, "Anastacia of Astora (Firekeeper)"),
    (1170, 1189, "Rhea of Thorolund"),
    (1190, 1209, "Petrus of Thorolund"),
    (1210, 1219, "Vince of Thorolund"),
    (1220, 1229, "Nico of Thorolund"),
    (1230, 1239, "Gwynevere, Princess of Sunlight"),
    (1240, 1249, "Dark Sun Gwyndolin (NPC)"),
    (1250, 1259, "Laurentius of the Great Swamp"),
    (1270, 1279, "Fair Lady"),
    (1280, 1289, "Eingyi"),
    (1290, 1309, "Quelana of Izalith"),
    (1310, 1319, "Ingward"),
    (1320, 1339, "Andre of Astora"),
    (1340, 1359, "Vamos"),
    (1360, 1379, "Giant Blacksmith"),
    (1380, 1399, "Rickert of Vinheim"),
    (1400, 1409, "Undead Merchant (male)"),
    (1410, 1419, "Undead Merchant (female)"),
    (1420, 1429, "Crestfallen Merchant"),
    (1430, 1459, "Domhnall of Zena"),
    (1460, 1489, "Crestfallen Warrior"),
    (1490, 1539, "Siegmeyer of Catarina"),
    (1540, 1569, "Sieglinde of Catarina"),
    (1570, 1599, "Knight Lautrec of Carim"),
    (1600, 1619, "Shiva of the East"),
    (1620, 1639, "Trusty Patches"),
    (1640, 1669, "Kingseeker Frampt"),
    (1670, 1679, "Darkstalker Kaathe"),
    (1690, 1699, "Crossbreed Priscilla (NPC)"),
    (1700, 1709, "Oswald of Carim"),
    (1710, 1729, "Alvina of the Darkroot Wood"),
    (1760, 1769, "Shiva's Bodyguard"),
    (1820, 1839, "Hawkeye Gough"),
    (1840, 1859, "Marvelous Chester"),
    (1860, 1869, "Lord's Blade Ciaran"),
    (1870, 1889, "Elizabeth"),
]

# Boss defeated flags and entity ids (Souls Modding wiki boss table + FLAGS.py).
BOSSES = [
    (16, "Asylum Demon", [1810800]),
    (11810900, "Stray Demon", [1810810]),
    (11010901, "Taurus Demon", [1010700]),
    (3, "Bell Gargoyles", [1010800, 1010801]),
    (11010902, "Capra Demon", [1010750]),
    (2, "Gaping Dragon", [1000800]),
    (11200900, "Moonlight Butterfly", [1200801]),
    (5, "Great Grey Wolf Sif", [1200800]),
    (9, "Chaos Witch Quelaag", [1400800]),
    (11410900, "Ceaseless Discharge", [1410600]),
    (11410410, "Demon Firesage", [1410400]),
    (11410901, "Centipede Demon", [1410700]),
    (10, "Bed of Chaos", []),
    (11, "Iron Golem", [1500800]),
    (12, "Ornstein and Smough", []),
    (4, "Crossbreed Priscilla", [1100160]),
    (11510900, "Dark Sun Gwyndolin", [1510650]),
    (6, "Pinwheel", [1300800]),
    (7, "Gravelord Nito", [1310800]),
    (13, "Four Kings", []),
    (14, "Seath the Scaleless", [1700800]),
    (11210000, "Sanctuary Guardian", [1210800]),
    (11210001, "Knight Artorias", [1210820]),
    (11210002, "Manus, Father of the Abyss", [1210840]),
    (11210005, "Black Dragon Kalameet", [1210401, 1210402]),
    (15, "Gwyn, Lord of Cinder", [1800800]),
]

# --- respawn points (bonfire ids used by "last rested bonfire")
warps = {}
for line in open(gadget_bonfires, encoding="utf-8"):
    m = re.match(r"(-?\d+) (.*)", line.strip())
    if m and int(m.group(1)) > 0:
        warps[int(m.group(1))] = m.group(2)

# --- flag names
flag_names = {}
src = open(os.path.join(ref, "events/constants/FLAGS.py"), encoding="utf-8").read()
for m in re.finditer(r'^    (\w+) = (\d+)\n((?:\s*""".*?"""\n)?)', src, re.M | re.S):
    doc = " ".join(m.group(3).replace('"""', "").replace("\\n", " ").split())
    flag_names[int(m.group(2))] = (m.group(1), doc)

# --- starting flags of each NPC block, straight from event 50
common = open(os.path.join(ref, "events/common.evs.py"), encoding="utf-8").read()
starts = {}
for m in re.finditer(r"SkipLinesIfFlagRangeAnyOn\(1, \((\d+), (\d+)\)\)\s*\n\s*EnableFlag\((\d+)\)", common):
    starts[int(m.group(1))] = int(m.group(3))

def words(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", " ", name)

# Hostile and death flags as the map scripts use them: each map runs a death template
# (character, block first, block last, death flag) that waits for health <= 0, and a hostility
# template (character, hostile flag) that turns the NPC on attack.
script_dead, script_hostile = set(), set()
for fn in sorted(glob.glob(os.path.join(ref, "events/m*.evs.py"))):
    s = open(fn, encoding="utf-8").read()
    kinds = {}
    for m in re.finditer(r'^def (\w+)\(([^)]*)\):\s*\n\s*"""\s*(\d+):.*?(?=^def |\Z)', s, re.M | re.S):
        body = m.group(0)
        kind = None
        if re.search(r"Health\w*\(.*?0\.0|IfCharacterDead|IfEntityDead", body) and "DisableFlagRange" in body:
            kind = "dead"
        elif re.search(r"IfAttacked|SetTeamType|ChangeTeam|SetTeam", body) and "EnableFlag" in body and "DisableFlagRange" not in body:
            kind = "hostile"
        if kind:
            kinds[m.group(1)] = kind
            kinds["Event" + m.group(3)] = kind
    for m in re.finditer(r"(?:RunEvent\((\d+), slot=\d+, args=\(|(\w+)\(\d+, )Characters\.c\d{4}_\d{4}, ([\d, ]+)\)", s):
        kind = kinds.get("Event" + m.group(1) if m.group(1) else m.group(2))
        args = [int(x) for x in m.group(3).replace(" ", "").split(",") if x]
        if kind == "dead" and len(args) == 3:
            script_dead.add(args[2])
        elif kind == "hostile" and len(args) == 1:
            script_hostile.add(args[0])

def is_dead_flag(i):
    n = flag_names.get(i, ("",))[0]
    # Named flags tell battle outcomes (Siegmeyer's fight, Sieglinde's golem) apart from deaths.
    return n.endswith("Dead") or (i in script_dead and not n)

with open(os.path.join(out, "ds1_npcs.tsv"), "w", encoding="utf-8") as f:
    f.write("# first\tlast\tstart\tname\thostile flags\tdead flags (generated by tools/gen_ds1_world.py from the map scripts)\n")
    for a, b, name in NPCS:
        assert a in starts, (a, name)
        hostile = [i for i in range(a, b + 1) if "Hostile" in flag_names.get(i, ("",))[0] or i in script_hostile]
        dead = [i for i in range(a, b + 1) if is_dead_flag(i) and i not in hostile]
        f.write(f"{a}\t{b}\t{starts[a]}\t{name}\t{','.join(map(str, hostile))}\t{','.join(map(str, sorted(dead)))}\n")

with open(os.path.join(out, "ds1_bosses.tsv"), "w", encoding="utf-8") as f:
    f.write("# defeated flag\tname (generated by tools/gen_ds1_world.py)\n")
    for flag, name, _ in BOSSES:
        f.write(f"{flag}\t{name}\n")

with open(os.path.join(out, "ds1_respawns.tsv"), "w", encoding="utf-8") as f:
    f.write("# respawn point id\tname (from DSR-Gadget Resources/Bonfires.txt)\n")
    for k in sorted(warps):
        f.write(f"{k}\t{warps[k]}\n")

with open(os.path.join(out, "ds1_flags.tsv"), "w", encoding="utf-8") as f:
    f.write("# flag\tname\tnote (from dark-souls-refactored events/constants/FLAGS.py, MPL-2.0)\n")
    for k in sorted(flag_names):
        n, doc = flag_names[k]
        f.write(f"{k}\t{words(n)}\t{doc[:240]}\n")

# --- locations
npc_entity = {}
ents = {}
for fn in glob.glob(os.path.join(ref, "entities/*.py")):
    mp = os.path.basename(fn)[:12]
    for m in re.finditer(r"^\s+(c\d{4}_\d{4}) = (\d+)", open(fn, encoding="utf-8").read(), re.M):
        ents[(mp, m.group(1))] = int(m.group(2))
for fn in glob.glob(os.path.join(ref, "events/m*.evs.py")):
    mp = os.path.basename(fn)[:12]
    for m in re.finditer(r"Characters\.(c\d{4}_\d{4}), (1\d{3}), (1\d{3})", open(fn, encoding="utf-8").read()):
        lo = int(m.group(2))
        name = next((n for a, b, n in NPCS if a == lo), None)
        if name:
            npc_entity[(mp.replace("m12_00_00_00", "m12_00_00_01"), m.group(1))] = name
boss_entity = {e: name for _, name, es in BOSSES for e in es}

rows = []
for fn in sorted(glob.glob(os.path.join(ref, "maps/*.json"))):
    mp = os.path.basename(fn)[:12]
    m = json.load(open(fn, encoding="utf-8"))
    area = MAP_NAMES[mp]
    bonfires = [(x["entity_id"], x["translate"]) for x in m["parts"]["Object"] if x["model_name"] == "o0200"]
    seen = set()

    def add(cat, name, t, ry):
        key = (round(t[0], 1), round(t[1], 1), round(t[2], 1))
        if (cat, key) in seen:
            return
        seen.add((cat, key))
        rows.append((mp, area, cat, name, t[0], t[1], t[2], ry))

    for x in [r for v in m["regions"].values() for r in v if "translate" in r]:
        nm = x["name"]
        if "復活ポイント" not in nm:
            continue
        ry = (x.get("rotate") or [0, 0, 0])[1]
        if "boss" in nm.lower():
            add("Boss arena", f"{area} boss arena", x["translate"], ry)
            continue
        if bonfires:
            ent, bt = min(bonfires, key=lambda b: math.dist(b[1], x["translate"]))
            near = math.dist(bt, x["translate"]) < 8
        else:
            near = False
        if near and ent + 1000 in warps:
            add("Bonfire", warps[ent + 1000], x["translate"], ry)
        else:
            add("Spawn point", f"{area} ({nm.replace('復活ポイント', 'respawn ').replace('篝火', '').replace('帰還アイテム用', 'homeward').replace('（一時用）', ' temp').strip()})", x["translate"], ry)
    for i, x in enumerate(m["parts"]["PlayerStart"]):
        add("Spawn point", f"{area} start point", x["translate"], (x.get("rotate") or [0, 0, 0])[1])
    for x in m["parts"]["Character"]:
        ent = x.get("entity_id")
        if (mp, x["name"]) in npc_entity:
            add("NPC", npc_entity[(mp, x["name"])], x["translate"], (x.get("rotate") or [0, 0, 0])[1])
        elif ent in boss_entity:
            add("Boss", boss_entity[ent], x["translate"], (x.get("rotate") or [0, 0, 0])[1])

with open(os.path.join(out, "ds1_locations.tsv"), "w", encoding="utf-8") as f:
    f.write("# map\tarea\tkind\tname\tx\ty\tz\tangle (deg)  (generated by tools/gen_ds1_world.py from dark-souls-refactored maps, MPL-2.0)\n")
    order = {"Bonfire": 0, "Boss arena": 1, "Boss": 2, "NPC": 3, "Spawn point": 4}
    count = {}
    for r in sorted(rows, key=lambda r: (r[0], order[r[2]], r[3])):
        # Bosses with two bodies keep one entry; other repeats get a number.
        k = (r[0], r[2], r[3])
        count[k] = count.get(k, 0) + 1
        if count[k] > 1:
            if r[2] == "Boss":
                continue
            r = r[:3] + (f"{r[3]} ({count[k]})",) + r[4:]
        f.write("%s\t%s\t%s\t%s\t%.3f\t%.3f\t%.3f\t%.1f\n" % r)
print(len(rows), "locations,", len(NPCS), "NPCs,", len(BOSSES), "bosses,", len(warps), "respawn points,", len(flag_names), "named flags")
