"""Generate compact zlib-compressed PoE2 stash regex mod catalog (assets/stash_mods.zlib)
sourced directly from poe2.re (`https://data.poe.re/generated/poe2/<patch>/...`),
enriched with PoB2 1.0 item-level tier requirements and Conquerors of Wraeclast
league-exclusive (Desecrated / Bloodmarked / Abyssal) modifiers.
"""

import json
import os
import re
import urllib.request
import zlib
from collections import defaultdict

POB_DATA = r"D:\GameMods\Path of Exile 2\PathOfBuildingCommunity-PoE2-Portable\Data"
OUT_PATH = r"I:\Projects\PalePOB\assets\stash_mods.zlib"
UA = {"User-Agent": "PalePOB/1.3"}

# Ordered PoE2 item categories mapped to poe2.re `Generated.Item.ENGLISH.min.json` basetype names
# (id, display_name, poe2re_basetype, item_search_keyword, pob_weight_keys)
POE2RE_ITEM_CATEGORIES = [
    ("gloves", "Gloves", "Gloves", "", ["gloves", "armour", "str_armour", "dex_armour", "int_armour", "str_dex_armour", "str_int_armour", "dex_int_armour", "str_dex_int_armour"]),
    ("boots", "Boots", "Boots", "", ["boots", "armour", "str_armour", "dex_armour", "int_armour", "str_dex_armour", "str_int_armour", "dex_int_armour", "str_dex_int_armour"]),
    ("helmet", "Helmets", "Helmets", "", ["helmet", "armour", "str_armour", "dex_armour", "int_armour", "str_dex_armour", "str_int_armour", "dex_int_armour", "str_dex_int_armour"]),
    ("body_armour", "Body Armours", "Body Armours", "", ["body_armour", "armour", "str_armour", "dex_armour", "int_armour", "str_dex_armour", "str_int_armour", "dex_int_armour", "str_dex_int_armour"]),
    ("amulet", "Amulets", "Amulets", "amulet", ["amulet"]),
    ("ring", "Rings", "Rings", "ring", ["ring"]),
    ("belt", "Belts", "Belts", "belt", ["belt"]),
    ("tower_shield", "Tower Shields", "Tower Shields", "shield", ["shield", "str_shield"]),
    ("crest_shield", "Crest Shields", "Crest Shields", "shield", ["shield", "str_int_shield"]),
    ("targe", "Targes", "Targes", "targe", ["shield", "str_dex_shield"]),
    ("buckler", "Bucklers", "Bucklers", "buckler", ["shield", "dex_shield"]),
    ("focus", "Foci", "Foci", "focus", ["focus"]),
    ("quiver", "Quivers", "Quivers", "quiver", ["quiver"]),
    ("1h_sword", "One Hand Swords", "One Hand Swords", "", ["sword", "one_hand_weapon", "weapon"]),
    ("2h_sword", "Two Hand Swords", "Two Hand Swords", "", ["sword", "two_hand_weapon", "weapon"]),
    ("1h_mace", "One Hand Maces", "One Hand Maces", "", ["mace", "one_hand_weapon", "weapon"]),
    ("2h_mace", "Two Hand Maces", "Two Hand Maces", "", ["mace", "two_hand_weapon", "weapon"]),
    ("1h_axe", "One Hand Axes", "One Hand Axes", "", ["axe", "one_hand_weapon", "weapon"]),
    ("2h_axe", "Two Hand Axes", "Two Hand Axes", "", ["axe", "two_hand_weapon", "weapon"]),
    ("quarterstaff", "Quarterstaves", "Quarterstaves", "quarterstaff", ["warstaff", "two_hand_weapon", "weapon"]),
    ("bow", "Bows", "Bows", "bow", ["bow", "ranged", "two_hand_weapon", "weapon"]),
    ("crossbow", "Crossbows", "Crossbows", "crossbow", ["crossbow", "ranged", "two_hand_weapon", "weapon"]),
    ("spear", "Spears", "Spears", "spear", ["spear", "one_hand_weapon", "weapon"]),
    ("dagger", "Daggers", "Daggers", "", ["dagger", "one_hand_weapon", "weapon"]),
    ("claw", "Claws", "Claws", "", ["claw", "one_hand_weapon", "weapon"]),
    ("wand", "Wands", "Wands", "wand", ["wand"]),
    ("staff", "Staves", "Staves", "staff", ["staff"]),
    ("sceptre", "Sceptres", "Sceptres", "sceptre", ["sceptre"]),
    ("talisman", "Talismans", "Talismans", "talisman", ["talisman"]),
    ("jewel", "Jewels", "Jewels", "", ["jewel", "strjewel", "dexjewel", "intjewel", "radius_jewel", "str_radius_jewel", "dex_radius_jewel", "int_radius_jewel"]),
    ("life_flask", "Life Flasks", "Life Flasks", "life flask", ["default", "flask", "life_flask"]),
    ("mana_flask", "Mana Flasks", "Mana Flasks", "mana flask", ["default", "flask", "mana_flask"]),
    ("charm", "Charms", "Charms", "charm", ["default", "charm"]),
]

ARMOUR_SLOTS = {"gloves", "boots", "helmet", "body_armour"}
WEAPON_SLOTS = {"sword", "mace", "axe", "warstaff", "bow", "crossbow", "spear", "dagger", "claw"}

RE_LINE = re.compile(r'^\t\["([^"]+)"\]\s*=\s*\{(.*)\},?\s*$')
RE_TYPE = re.compile(r'type\s*=\s*"([^"]+)"')
RE_LEVEL = re.compile(r'level\s*=\s*(\d+)')
RE_WKEY = re.compile(r'weightKey\s*=\s*\{([^}]*)\}')
RE_WVAL = re.compile(r'weightVal\s*=\s*\{([^}]*)\}')
RE_QUOTED = re.compile(r'"((?:[^"\\]|\\.)*)"')


def fetch_json(url: str):
    req = urllib.request.Request(url, headers=UA)
    return json.loads(urllib.request.urlopen(req, timeout=25).read().decode("utf-8"))


def normalize_template(text: str) -> str:
    s = text.lower()
    s = re.sub(r"\(\s*[+-]?\d+(?:\.\d+)?\s*(?:-|to)\s*[+-]?\d+(?:\.\d+)?\s*\)", "#", s)
    s = re.sub(r"[+-]?\d+(?:\.\d+)?", "#", s)
    s = s.replace("+#", "#").replace("-#", "#")
    s = re.sub(r"\s+", " ", s).strip()
    return s


def extract_readable_phrase(text: str) -> str:
    first = text.split(" / ")[0].split("\n")[0]
    broken = re.sub(r"[+-]?\([^)]*\)%?", "|", first)
    broken = re.sub(r"[+-]?#%?", "|", broken)
    broken = re.sub(r"[+-]?\d+(?:\.\d+)?%?", "|", broken)
    broken = re.sub(r"[,.;:/\\\[\]{}()]+", "|", broken)
    segs = [re.sub(r"\s+", " ", p).strip().lower() for p in broken.split("|")]
    segs = [s for s in segs if len(s) >= 3 and any(c.isalpha() for c in s)]
    if not segs:
        return re.sub(r"[^a-z' ]+", "", first.lower()).strip()[:24] or "mod"
    best = max(segs, key=len)
    for pref in ("of ", "to ", "with ", "from ", "in "):
        if best.startswith(pref) and len(best) - len(pref) >= 10:
            best = best[len(pref):]
    if len(best) > 32:
        words = best.split()
        best = " ".join(words[:5])
    return best


def extract_stat_lines_from_lua(body: str) -> list[str]:
    idx = body.find("statOrder")
    head = body[:idx] if idx != -1 else body
    stripped = re.sub(r'\b[a-zA-Z_]+\s*=\s*"(?:[^"\\]|\\.)*"', "", head)
    return [m.group(1).replace('\\"', '"').strip() for m in RE_QUOTED.finditer(stripped) if m.group(1).strip()]


def load_pob_lua_mods(filename: str, source_tag: str, league_tag: str, force_tags: set[str] | None = None):
    path = os.path.join(POB_DATA, filename)
    out = []
    with open(path, "r", encoding="utf-8", errors="replace") as f:
        for line in f:
            m = RE_LINE.match(line)
            if not m:
                continue
            mod_id, body = m.group(1), m.group(2)
            if mod_id.startswith("Unique") or mod_id.startswith("Imbued"):
                continue
            mt = RE_TYPE.search(body)
            affix_type = mt.group(1) if mt else "Mod"
            if affix_type not in ("Prefix", "Suffix", "Mod"):
                continue
            ml = RE_LEVEL.search(body)
            ilvl = int(ml.group(1)) if ml else 1
            stat_lines = extract_stat_lines_from_lua(body)
            if not stat_lines:
                continue
            text = " / ".join(stat_lines)
            if force_tags is not None:
                active_tags = set(force_tags)
            else:
                mk = RE_WKEY.search(body)
                mv = RE_WVAL.search(body)
                if not mk or not mv:
                    continue
                keys = RE_QUOTED.findall(mk.group(1))
                vals = [int(x) for x in re.findall(r"-?\d+", mv.group(1))]
                active_tags = {k for k, v in zip(keys, vals) if v > 0}
                if not active_tags:
                    continue
            out.append({
                "kind": affix_type,
                "ilvl": ilvl,
                "text": text,
                "tmpl": normalize_template(text),
                "tags": active_tags,
                "source": source_tag,
                "league": league_tag,
            })
    return out


def pob_mod_matches(mod: dict, cat_id: str, cat_tags: set[str]) -> bool:
    tags = mod["tags"]
    if not (tags & cat_tags):
        return False
    if cat_id in ARMOUR_SLOTS:
        if tags & (ARMOUR_SLOTS - {cat_id}):
            return False
    if cat_id in ("1h_sword", "2h_sword", "1h_mace", "2h_mace", "1h_axe", "2h_axe", "quarterstaff", "bow", "crossbow", "spear", "dagger", "claw"):
        w_key = (
            "warstaff" if cat_id == "quarterstaff"
            else cat_id.replace("1h_", "").replace("2h_", "")
        )
        other_w = WEAPON_SLOTS - {w_key}
        if (tags & other_w) and w_key not in tags:
            return False
        if cat_id.startswith("2h_") or cat_id in ("bow", "crossbow", "quarterstaff"):
            if "one_hand_weapon" in tags and "two_hand_weapon" not in tags and w_key not in tags:
                return False
        if cat_id.startswith("1h_") or cat_id in ("dagger", "claw", "spear"):
            if "two_hand_weapon" in tags and "one_hand_weapon" not in tags and w_key not in tags:
                return False
    return True


def main():
    print("Fetching poe2.re manifest (https://data.poe.re/current.json)...")
    cur = fetch_json("https://data.poe.re/current.json")
    poe2 = cur["current"]["poe2"]
    patch, commit = poe2["patch"], poe2["commit"]
    base = f"https://data.poe.re/generated/poe2/{patch}"
    print(f"poe2.re PoE2 patch={patch} commit={commit}")

    ws_data = fetch_json(f"{base}/waystone/Generated.Waystone.ENGLISH.min.json?v={commit}")
    tb_data = fetch_json(f"{base}/tablet/Generated.Tablet.ENGLISH.min.json?v={commit}")
    rl_data = fetch_json(f"{base}/relic/Generated.Relic.ENGLISH.min.json?v={commit}")
    it_data = fetch_json(f"{base}/item/Generated.Item.ENGLISH.min.json?v={commit}")
    it_by_name = {x["basetype"]: x for x in it_data}

    print("Loading PoB2 1.0 ilvl & Conquerors of Wraeclast league mod tables...")
    pob_core = []
    pob_core.extend(load_pob_lua_mods("ModItem.lua", "Core", ""))
    pob_core.extend(load_pob_lua_mods("ModJewel.lua", "Core", "", force_tags={"jewel"}))
    pob_core.extend(load_pob_lua_mods("ModFlask.lua", "Core", "", force_tags={"flask", "life_flask", "mana_flask"}))
    pob_core.extend(load_pob_lua_mods("ModCharm.lua", "Core", "", force_tags={"charm"}))

    pob_league = []
    pob_league.extend(load_pob_lua_mods("ModVeiled.lua", "Desecrated", "Conquerors of Wraeclast"))
    pob_league.extend(load_pob_lua_mods("ModBloodmarked.lua", "Bloodmarked", "Conquerors of Wraeclast"))

    # Index core PoB2 ilvl tiers by normalized template for fast enrichment of poe2.re items
    ilvl_by_tmpl: dict[str, list[tuple[int, str]]] = defaultdict(list)
    for m in pob_core:
        ilvl_by_tmpl[m["tmpl"]].append((m["ilvl"], m["text"]))

    categories_out = []

    # 1. Waystones (poe2.re exact regexes + missing PoE2 core/Delirium/Desecrated Waystone mods)
    ws_mods = []
    ws_seen_norms = set()
    for tok in ws_data["tokens"]:
        opt = tok.get("options") or {}
        kind = "P" if opt.get("prefix") else "S"
        raw = tok["rawText"].replace("\n", " / ").replace("|", " / ")
        tags = opt.get("tags") or []
        is_abyss = any("abyss" in t.lower() for t in tags) or "abyss" in raw.lower()
        ws_seen_norms.add(normalize_template(raw))
        ws_mods.append({
            "k": kind,
            "s": "Abyssal" if is_abyss else "Core",
            "lg": "Conquerors of Wraeclast" if is_abyss else "",
            "min": 1,
            "t": raw,
            "ts": [[1, raw]],
            "c": tok["regex"],
            "r": extract_readable_phrase(raw),
        })

    # Additional PoE2 1.0 Waystone mods verified from poe2db.tw/us/Waystones & poe2.re/waystone
    # that are absent from poe2.re's Generated.Waystone.ENGLISH.min.json
    extra_waystone_mods = [
        # Core Waystone mods (poe2db Waystones Mods /107 & poe2.re Delirious state)
        ("P", "Core", "", "Monsters fire (2-3) additional Projectiles", "projectiles", "additional projectiles"),
        ("S", "Core", "", "Monsters have 50% increased Area of Effect", "area of ef", "increased area of effect"),
        ("S", "Core", "", "Rare Monsters have 1 additional Modifier", "1 additional m", "rare monsters have"),
        ("S", "Core", "", "Players in Area are #% Delirious", "delirious", "delirious"),
        # Conquerors of Wraeclast — Desecrated / Abyssal Waystone Prefixes (poe2db Desecrated Waystone Mods /19)
        ("P", "Desecrated", "Conquerors of Wraeclast", "Area is overrun by the Abyssal", "overrun", "overrun by the abyssal"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Area contains (2-3) additional Abysses", "additional aby", "additional abysses"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abysses lead to an Abyssal Boss", "abyssal boss", "abyssal boss"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abysses lead to an Abyssal Depths", "abyssal dep", "abyssal depths"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abysses spawn (50-100)% increased Monsters", "abysses spawn", "abysses spawn"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abyssal Monsters grant (50-100)% increased Experience", "increased exp", "increased experience"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abyss Pits in Area always have Rewards", "always have rew", "always have rewards"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abyssal Monsters have increased Difficulty and Reward for each closed Pit", "closed pit", "closed pit"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Area contains 1 additional Incubator Queen", "incubator", "incubator queen"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Natural Rare Monsters in Area have 1 extra Abyssal Modifier", "extra abyssal", "extra abyssal modifier"),
        ("P", "Desecrated", "Conquerors of Wraeclast", "Abyss Pits have (50-80)% chance to spawn all Monsters as at least Magic", "least magic", "at least magic"),
        # Conquerors of Wraeclast — Desecrated / Abyssal Waystone Suffixes
        ("S", "Desecrated", "Conquerors of Wraeclast", "Area has patches of Mana Siphoning Ground", "siphoning", "mana siphoning ground"),
        ("S", "Desecrated", "Conquerors of Wraeclast", "Monsters inflict 1 Grasping Vines on Hit", "grasping", "grasping vines"),
        ("S", "Desecrated", "Conquerors of Wraeclast", "Natural Rare Monsters in Area Eat the Souls of slain Monsters in their Presence", "eat the souls", "eat the souls"),
        ("S", "Desecrated", "Conquerors of Wraeclast", "Players and their Minions deal no damage for 3 out of every 10 seconds", "no damage for", "deal no damage for"),
        ("S", "Desecrated", "Conquerors of Wraeclast", "Players are Marked for Death for 10 seconds after killing a Rare or Unique monster", "marked for", "marked for death"),
        ("S", "Desecrated", "Conquerors of Wraeclast", "Players have 3% less Movement and Skill Speed for each time they've used a Skill Recently", "skill recently", "used a skill recently"),
    ]
    for kind, src, lg, text, compact_tok, readable_tok in extra_waystone_mods:
        norm = normalize_template(text)
        if norm not in ws_seen_norms:
            ws_seen_norms.add(norm)
            ws_mods.append({
                "k": kind,
                "s": src,
                "lg": lg,
                "min": 1,
                "t": text,
                "ts": [[1, text]],
                "c": compact_tok,
                "r": readable_tok,
            })

    ws_mods.sort(key=lambda e: (0 if e["k"] == "P" else 1, 0 if not e["lg"] else 1, e["t"].lower()))
    categories_out.append({
        "id": "waystone",
        "name": "Waystones",
        "kw": "waystone",
        "mods": ws_mods,
    })

    # 2. Precursor Tablets (100% poe2.re exact regexes!)
    tb_mods = []
    for tok in tb_data["tokens"]:
        opt = tok.get("options") or {}
        kind = "P" if opt.get("prefix") else "S"
        raw = tok["rawText"].replace("\n", " / ").replace("|", " / ")
        tags = [t.lower() for t in (opt.get("tags") or [])]
        is_abyss = any("abyss" in t for t in tags) or "abyss" in raw.lower()
        # Surface tablet mechanic tag in source if specific (Breach, Ritual, Delirium, Expedition, Abyss, Boss)
        src = "Core"
        for mech, lbl in [
            ("abyss", "Abyss"),
            ("breach", "Breach"),
            ("ritual", "Ritual"),
            ("delirium", "Delirium"),
            ("expedition", "Expedition"),
            ("boss", "Boss"),
            ("irradiated", "Irradiated"),
        ]:
            if any(mech in t for t in tags):
                src = lbl
                break
        tb_mods.append({
            "k": kind,
            "s": src,
            "lg": "Conquerors of Wraeclast" if is_abyss else "",
            "min": 1,
            "t": raw,
            "ts": [[1, raw]],
            "c": tok["regex"],
            "r": extract_readable_phrase(raw),
        })
    tb_mods.sort(key=lambda e: (0 if e["k"] == "P" else 1, e["s"], e["t"].lower()))
    categories_out.append({
        "id": "tablet",
        "name": "Precursor Tablets",
        "kw": "tablet",
        "mods": tb_mods,
    })

    # 3. Relics (Trial of the Sekhemas — 100% poe2.re exact regexes!)
    rl_mods = []
    for entry in rl_data:
        aff = (entry.get("affix") or "").upper()
        kind = "P" if aff == "PREFIX" else ("S" if aff == "SUFFIX" else "M")
        name = entry["name"]
        ranges = entry.get("ranges") or []
        disp = name
        if ranges and "#" in disp:
            lo, hi = ranges[0][0], ranges[0][1]
            lo_s = f"{int(lo)}" if float(lo).is_integer() else f"{lo:g}"
            hi_s = f"{int(hi)}" if float(hi).is_integer() else f"{hi:g}"
            disp = disp.replace("#", f"({lo_s}-{hi_s})", 1)
        rl_mods.append({
            "k": kind,
            "s": "Core",
            "lg": "",
            "min": 1,
            "t": disp,
            "ts": [[1, disp]],
            "c": entry["regex"],
            "r": extract_readable_phrase(disp),
        })
    rl_mods.sort(key=lambda e: (0 if e["k"] == "P" else 1, e["t"].lower()))
    categories_out.append({
        "id": "relic",
        "name": "Relics (Sekhemas)",
        "kw": "relic",
        "mods": rl_mods,
    })

    # 4. All PoE2 Item Categories from poe2.re `Generated.Item.ENGLISH.min.json`
    # enriched with PoB2 ilvl tiers + Conquerors of Wraeclast league-exclusive mods
    for cat_id, display_name, poe2re_bt, kw, pob_tags in POE2RE_ITEM_CATEGORIES:
        bt_obj = it_by_name.get(poe2re_bt)
        if not bt_obj:
            print(f"  WARN: poe2.re missing basetype '{poe2re_bt}'")
            continue
        entries = []
        seen_keys = set()
        cat_tag_set = set(pob_tags)

        # Build category-specific ilvl lookup from PoB2 core mods
        cat_ilvl_map: dict[str, list[tuple[int, str]]] = defaultdict(list)
        for pm in pob_core:
            if pob_mod_matches(pm, cat_id, cat_tag_set):
                cat_ilvl_map[pm["tmpl"]].append((pm["ilvl"], pm["text"]))

        for grp in bt_obj.get("categoryRegex", []):
            cat_name = grp.get("category", "")
            # Include prefix, suffix, corrupted (skip unique-only flavor pools)
            if cat_name not in ("prefix", "suffix", "corrupted"):
                continue
            source = "Corrupted" if cat_name == "corrupted" else "Core"
            for mod in grp.get("modifiers", []):
                aff_t = (mod.get("affixtype") or "").upper()
                kind = "P" if aff_t == "PREFIX" else ("S" if aff_t == "SUFFIX" else "M")
                regex_str = (mod.get("regex") or "").strip()
                desc = (mod.get("desc") or "").strip()
                affixes = mod.get("affixes") or []
                if not regex_str or not desc:
                    continue
                # Best display text from poe2.re's highest tier affix name (or desc)
                best_text = affixes[-1]["name"] if affixes and affixes[-1].get("name") else desc
                best_text = best_text.replace("\n", " / ").replace("|", " / ")
                tmpl = normalize_template(best_text)
                dedup_k = (kind, source, tmpl)
                if dedup_k in seen_keys:
                    continue
                seen_keys.add(dedup_k)

                # Enrich with exact ilvl tiers from PoB2 1.0 when matched
                tier_src = cat_ilvl_map.get(tmpl) or ilvl_by_tmpl.get(tmpl)
                if tier_src and source == "Core":
                    uniq = sorted(set(tier_src), key=lambda x: (x[0], len(x[1]), x[1]))
                    min_ilvl = uniq[0][0]
                    tiers = []
                    for lv, tx in uniq:
                        if tiers and tiers[-1][0] == lv:
                            tiers[-1] = [lv, tx]
                        else:
                            tiers.append([lv, tx])
                else:
                    min_ilvl = 1
                    tiers = [[1, best_text]]

                entries.append({
                    "k": kind,
                    "s": source,
                    "lg": "",
                    "min": min_ilvl,
                    "t": best_text,
                    "ts": tiers,
                    "c": regex_str,
                    "r": extract_readable_phrase(best_text),
                })

        # Add Conquerors of Wraeclast league-specific mods (Desecrated & Bloodmarked) for this category
        lg_fams = defaultdict(list)
        for lm in pob_league:
            if pob_mod_matches(lm, cat_id, cat_tag_set):
                k_code = "P" if lm["kind"] == "Prefix" else ("S" if lm["kind"] == "Suffix" else "M")
                lg_fams[(k_code, lm["source"], lm["league"], lm["tmpl"])].append((lm["ilvl"], lm["text"]))
        for (k_code, src, lg, tmpl), tlist in lg_fams.items():
            if (k_code, src, tmpl) in seen_keys:
                continue
            uniq = sorted(set(tlist), key=lambda x: (x[0], len(x[1]), x[1]))
            min_ilvl = uniq[0][0]
            best_text = uniq[-1][1]
            tiers = []
            for lv, tx in uniq:
                if tiers and tiers[-1][0] == lv:
                    tiers[-1] = [lv, tx]
                else:
                    tiers.append([lv, tx])
            readable = extract_readable_phrase(best_text)
            # Compact literal token for league mod (shortest clean 1-2 word tail)
            words = readable.split()
            compact = " ".join(words[-2:]) if len(words) >= 2 else readable
            entries.append({
                "k": k_code,
                "s": src,
                "lg": lg,
                "min": min_ilvl,
                "t": best_text,
                "ts": tiers,
                "c": compact,
                "r": readable,
            })

        entries.sort(key=lambda e: (
            0 if e["k"] == "P" else (1 if e["k"] == "S" else 2),
            0 if e["s"] == "Core" else (1 if e["lg"] else 2),
            e["t"].lower(),
        ))
        categories_out.append({
            "id": cat_id,
            "name": display_name,
            "kw": kw,
            "mods": entries,
        })

    total_mods = sum(len(c["mods"]) for c in categories_out)
    payload = {
        "source": f"poe2.re ({patch})",
        "patch": patch,
        "categories": categories_out,
    }
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    comp = zlib.compress(raw, level=9)
    os.makedirs(os.path.dirname(OUT_PATH), exist_ok=True)
    with open(OUT_PATH, "wb") as f:
        f.write(comp)
    print(f"\nWrote {OUT_PATH}: {len(comp):,} bytes compressed ({len(raw):,} bytes raw) | {len(categories_out)} item types | {total_mods} mods | source=poe2.re ({patch})")
    for c in categories_out[:12]:
        lg_c = sum(1 for m in c["mods"] if m["lg"])
        print(f"  {c['name']:20s}: {len(c['mods']):3d} mods ({lg_c:2d} league)")


if __name__ == "__main__":
    main()
