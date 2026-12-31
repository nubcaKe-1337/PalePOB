#!/usr/bin/env python3
"""Pale Sovereign's Demand Compatibility & Trade Link Generator for PoE2.

Zero-dependency Python 3 CLI (no Path of Building installation required):
  1. Accepts character share links from pobb.in, Maxroll, poe.ninja, poe2db.tw,
     Pastebin.com, PastebinP.com, or Rentry.co (plus raw PoB build codes).
  2. Runs a PoB2-accurate Pale Sovereign's Demand tag-count compatibility check
     (automatically resolving tags via PoB2's item/mod database when inline
     {tags:...} metadata is missing).
  3. Generates a ready-to-open PoE2 Trade2 URL with three separate `count`
     stat filter groups (Lesser, Moderate, Greater), each ordered by tag count
     descending.
"""

from __future__ import annotations

import argparse
import base64
import dataclasses
import gzip
import json
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

APP_DIR = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent))
AFFINITIES_DATA_PATH = APP_DIR / "affinities_data.json"
MOD_TAGS_DATA_PATH = APP_DIR / "mod_tags_data.json"
USER_AGENT = "PalePOB/1.0 (+https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2)"
DEFAULT_LEAGUE = "Conquerors of Wraeclast"
DEFAULT_TRADE_STATUS = "securable"

# Canonical active equipment slots in PoE2 (excluding Jewels, Flasks, Charms,
# Weapon Set 3, and item jewel sockets). Includes Ring 3 for Ritualist.
BASE_GEAR_SLOTS = (
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Ring 3",
    "Belt",
)

TIER_ORDER = ("lesser", "moderate", "greater")
TIER_CAPS = {"lesser": 3, "moderate": 5, "greater": 7}
TIER_SHORT = {"lesser": "L(3)", "moderate": "M(5)", "greater": "G(7)"}
DEFAULT_TIER_MINS = {"lesser": 3, "moderate": 5, "greater": 6}

# Canonical wiki display order (PoE2 1.0).
WIKI_TAG_ORDER = (
    ("fire", "Fire"),
    ("cold", "Cold"),
    ("lightning", "Lightning"),
    ("chaos", "Chaos"),
    ("physical", "Physical"),
    ("minion", "Minion"),
    ("life", "Life"),
    ("mana", "Mana"),
    ("armour", "Armour"),
    ("evasion", "Evasion"),
    ("energy_shield", "Energy Shield"),
    ("critical", "Critical"),
    ("speed", "Speed"),
    ("aura", "Aura"),
    ("attack", "Attack"),
    ("caster", "Caster"),
    ("resistance", "Resistance"),
    ("ailment", "Ailment"),
    ("curse", "Curse"),
)
TAG_DISPLAY = dict(WIKI_TAG_ORDER)


@dataclasses.dataclass(frozen=True)
class BuildSite:
    id: str
    label: str
    match: re.Pattern[str]
    extract: re.Pattern[str]
    download_template: str

    def download_url(self, url: str) -> str:
        # Strip query string / fragment and trailing slash before matching
        cleaned = re.split(r"[?#]", url.strip(), maxsplit=1)[0].rstrip("/")
        m = self.extract.search(cleaned)
        if not m:
            raise ValueError(f"Could not extract a build id from {url!r} for {self.label}")
        if m.lastindex and m.lastindex > 1:
            return self.download_template.format(*[g.strip("/") for g in m.groups()])
        build_id = m.group(1).strip("/")
        if self.id == "POBBin":
            if build_id.startswith("pob/"):
                build_id = build_id[4:]
            if build_id.endswith("/raw"):
                build_id = build_id[:-4]
        return self.download_template.format(id=build_id)


# Mirrors PathOfBuilding-PoE2's BuildSiteTools.lua websiteList, plus poe.ninja
# profile/builds character URLs and pob2:// protocol links.
BUILD_SITES: tuple[BuildSite, ...] = (
    BuildSite(
        id="Maxroll",
        label="Maxroll",
        match=re.compile(r"^https?://(?:www\.)?maxroll\.gg/poe2/pob/.+", re.IGNORECASE),
        extract=re.compile(r"maxroll\.gg/poe2/pob/(.+?)\s*$", re.IGNORECASE),
        download_template="https://maxroll.gg/poe2/api/pob/{id}",
    ),
    BuildSite(
        id="POBBin",
        label="pobb.in",
        match=re.compile(r"^(?:https?://(?:www\.)?pobb\.in/.+|pob2?://pobbin/.+)", re.IGNORECASE),
        extract=re.compile(r"(?:pobb\.in|pob2?://pobbin)/(.+?)\s*$", re.IGNORECASE),
        download_template="https://pobb.in/pob/{id}",
    ),
    BuildSite(
        id="PoeNinjaProfile",
        label="poe.ninja (profile)",
        match=re.compile(
            r"^https?://(?:www\.)?poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/profile/[^/]+/[^/]+/character/[^/?#]+",
            re.IGNORECASE,
        ),
        extract=re.compile(
            r"poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/profile/([^/]+)/([^/]+)/character/([^/?#]+)",
            re.IGNORECASE,
        ),
        download_template="https://poe.ninja/poe2/pob/raw/profile/code/{0}/{1}/{2}",
    ),
    BuildSite(
        id="PoeNinjaBuilds",
        label="poe.ninja (builds)",
        match=re.compile(
            r"^https?://(?:www\.)?poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/builds/[^/]+/character/[^/]+/[^/?#]+",
            re.IGNORECASE,
        ),
        extract=re.compile(
            r"poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/builds/([^/]+)/character/([^/]+)/([^/?#]+)",
            re.IGNORECASE,
        ),
        download_template="https://poe.ninja/poe2/pob/raw/profile/code/{1}/{0}/{2}",
    ),
    BuildSite(
        id="PoeNinja",
        label="poe.ninja",
        match=re.compile(
            r"^(?:https?://(?:www\.)?poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?(?:poe2/)?pob/.+|pob2?://poeninja/.+)",
            re.IGNORECASE,
        ),
        extract=re.compile(
            r"(?:poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?(?:poe2/)?pob/(?:raw/)?|pob2?://poeninja/)(.+?)\s*$",
            re.IGNORECASE,
        ),
        download_template="https://poe.ninja/poe2/pob/raw/{id}",
    ),
    BuildSite(
        id="PoE2DB",
        label="poe2db.tw",
        match=re.compile(r"^https?://(?:www\.)?poe2db\.tw/pob/.+", re.IGNORECASE),
        extract=re.compile(r"poe2db\.tw/pob/(.+?)(?:/raw)?\s*$", re.IGNORECASE),
        download_template="https://poe2db.tw/pob/{id}/raw",
    ),
    BuildSite(
        id="pastebin",
        label="Pastebin.com",
        match=re.compile(r"^https?://(?:www\.)?pastebin\.com/(?:raw/)?\w+", re.IGNORECASE),
        extract=re.compile(r"pastebin\.com/(?:raw/)?(\w+)\s*$", re.IGNORECASE),
        download_template="https://pastebin.com/raw/{id}",
    ),
    BuildSite(
        id="pastebinProxy",
        label="PastebinP.com",
        match=re.compile(r"^https?://(?:www\.)?pastebinp\.com/(?:raw/)?\w+", re.IGNORECASE),
        extract=re.compile(r"pastebinp\.com/(?:raw/)?(\w+)\s*$", re.IGNORECASE),
        download_template="https://pastebinp.com/raw/{id}",
    ),
    BuildSite(
        id="rentry",
        label="Rentry.co",
        match=re.compile(r"^https?://(?:www\.)?rentry\.co/(?:paste/)?\w+", re.IGNORECASE),
        extract=re.compile(r"rentry\.co/(?:paste/)?(\w+)(?:/raw)?\s*$", re.IGNORECASE),
        download_template="https://rentry.co/paste/{id}/raw",
    ),
)

SUPPORTED_SITE_LABELS = "Maxroll, pobb.in, poe.ninja, poe2db.tw, Pastebin.com, PastebinP.com, Rentry.co"


@dataclasses.dataclass(frozen=True)
class AffinityEntry:
    key: str            # e.g. "greater defiance affinity"
    tier: str           # "lesser" | "moderate" | "greater"
    name: str           # e.g. "Defiance Affinity"
    tag: str            # e.g. "resistance"
    bonuses: tuple[str, ...]
    trade_id: str | None = None


@dataclasses.dataclass(frozen=True)
class CharacterSummary:
    rel_name: str
    level: int | None
    class_name: str
    ascendancy: str
    has_pale_sovereign: bool


@dataclasses.dataclass(frozen=True)
class EquippedSlot:
    slot: str
    name: str
    base_type: str
    rarity: str
    tags: frozenset[str]
    has_any_tag_metadata: bool


@dataclasses.dataclass(frozen=True)
class ModTagLookup:
    uniques: dict[str, dict[str, tuple[str, ...]]]
    mods: dict[str, tuple[str, ...]]

    def resolve(self, item_name: str, rarity: str, mod_line: str) -> tuple[str, ...]:
        nl = normalize_mod_line(mod_line)
        if not nl:
            return ()
        if rarity in ("UNIQUE", "RELIC"):
            u = self.uniques.get(item_name.lower())
            if u is not None and nl in u:
                return u[nl]
        return self.mods.get(nl, ())


@dataclasses.dataclass(frozen=True)
class CompatibilityReport:
    character: CharacterSummary
    weapon_set: int
    active_slots: list[EquippedSlot]
    tag_to_slots: dict[str, list[EquippedSlot]]
    equipped_pale_sovereign_slot: str | None
    equipped_pale_sovereign_affinities: list[str]
    untagged_items: list[EquippedSlot]
    inferred_items: list[EquippedSlot]
    catalog: dict[str, AffinityEntry]


@dataclasses.dataclass(frozen=True)
class TradeFilterGroup:
    tier: str
    min_count: int
    threshold_used: int
    entries: tuple[tuple[AffinityEntry, int], ...]  # (entry, tag_count) sorted desc


@dataclasses.dataclass(frozen=True)
class TradeSearchPlan:
    league: str
    status: str
    groups: tuple[TradeFilterGroup, ...]
    query: dict
    url: str


# ---------------------------------------------------------------------------
# 1. Remote Build Share Links & PoB Build Code Decoding
# ---------------------------------------------------------------------------


def find_build_site(url: str) -> BuildSite | None:
    cleaned = url.strip()
    for site in BUILD_SITES:
        if site.match.search(cleaned):
            return site
    return None


def looks_like_url(text: str) -> bool:
    t = text.strip().lower()
    return t.startswith(("http://", "https://", "pob://", "pob2://"))


def looks_like_pob_code(text: str) -> bool:
    s = "".join(text.split())
    if len(s) < 60:
        return False
    return re.fullmatch(r"[A-Za-z0-9_+/\-=]+", s) is not None


def decode_pob_code(code: str) -> str:
    """Decode a PoB export code (URL-safe base64 + zlib/raw deflate) into XML."""
    cleaned = "".join(code.split())
    if cleaned.startswith("<"):
        return code
    normalized = cleaned.replace("-", "+").replace("_", "/")
    pad = "=" * (-len(normalized) % 4)
    raw = base64.b64decode(normalized + pad)
    for wbits in (zlib.MAX_WBITS, -zlib.MAX_WBITS, zlib.MAX_WBITS | 32):
        try:
            return zlib.decompress(raw, wbits).decode("utf-8")
        except zlib.error:
            continue
    raise ValueError("Could not decompress PoB build code (invalid zlib/deflate stream).")


def fetch_build_from_url(url: str, timeout: float = 20.0) -> tuple[str, str]:
    """Fetch a PoB2 build from any supported share-link site."""
    site = find_build_site(url)
    if site is None:
        raise ValueError(
            f"Unsupported build URL: {url!r}\nSupported sites: {SUPPORTED_SITE_LABELS}"
        )

    download_url = site.download_url(url)
    req = urllib.request.Request(download_url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            payload = resp.read().decode("utf-8", errors="replace").strip()
    except urllib.error.HTTPError as exc:
        raise RuntimeError(f"{site.label} returned HTTP {exc.code} for {download_url}") from exc
    except urllib.error.URLError as exc:
        raise RuntimeError(f"Network error fetching {download_url}: {exc.reason}") from exc

    if not payload:
        raise RuntimeError(f"{site.label} returned an empty response for {download_url}")

    xml_text = payload if payload.lstrip().startswith("<") else decode_pob_code(payload)
    label = re.sub(r"^https?://(?:www\.)?", "", url.strip().rstrip("/"))
    return xml_text, label


def load_build_source(source: str) -> tuple[str, str]:
    """Resolve a share URL, raw PoB code, or raw XML into (xml_text, label)."""
    stripped = source.strip().strip('"').strip("'")
    if not stripped:
        raise ValueError("Empty build source.")

    if stripped.lstrip().startswith("<"):
        return stripped, "raw-xml"

    if looks_like_url(stripped):
        return fetch_build_from_url(stripped)

    if looks_like_pob_code(stripped):
        return decode_pob_code(stripped), "pasted-pob-code"

    raise ValueError(
        f"Could not recognise '{stripped[:80]}' as a supported share link or PoB build code.\n"
        f"Supported sites: {SUPPORTED_SITE_LABELS}"
    )


# ---------------------------------------------------------------------------
# 2. Bundled Affinity Catalog & Mod-Tag Lookup (Zero PoB Dependency)
# ---------------------------------------------------------------------------


_BRACE_TOKEN_RE = re.compile(r"\{([a-zA-Z]*):?([^}]*)\}")
_NUM_RANGE_RE = re.compile(r"\(\s*[+-]?\d+(?:\.\d+)?\s*-\s*[+-]?\d+(?:\.\d+)?\s*\)")
_NUM_RE = re.compile(r"\d+(?:\.\d+)?")
_GRANT_AFFINITY_RE = re.compile(
    r"grants\s+((?:lesser|moderate|greater)\s+.+?\s+affinity)\s*$", re.IGNORECASE
)


def normalize_mod_line(line: str) -> str:
    """Normalize a PoB mod line by stripping brace directives and replacing numbers with '#'."""
    s = _BRACE_TOKEN_RE.sub("", line).strip().lower()
    s = _NUM_RANGE_RE.sub("#", s)
    s = _NUM_RE.sub("#", s)
    return re.sub(r"\s+", " ", s)


def load_affinity_catalog(path: Path = AFFINITIES_DATA_PATH) -> dict[str, AffinityEntry]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    catalog: dict[str, AffinityEntry] = {}
    for key, info in raw.items():
        catalog[key] = AffinityEntry(
            key=key,
            tier=info["tier"],
            name=info["name"],
            tag=info["tag"],
            bonuses=tuple(info.get("bonuses", ())),
            trade_id=info.get("trade_id"),
        )
    return catalog


def load_mod_tag_lookup(path: Path = MOD_TAGS_DATA_PATH) -> ModTagLookup:
    if not path.is_file():
        return ModTagLookup(uniques={}, mods={})
    raw = json.loads(path.read_text(encoding="utf-8"))
    uniques_out = {
        u: {nl: tuple(tlist) for nl, tlist in umap.items()}
        for u, umap in raw.get("uniques", {}).items()
    }
    mods_out = {nl: tuple(tlist) for nl, tlist in raw.get("mods", {}).items()}
    return ModTagLookup(uniques=uniques_out, mods=mods_out)


# ---------------------------------------------------------------------------
# 3. PoB XML Parsing & Affinity Analysis
# ---------------------------------------------------------------------------


def _parse_variant_spec(spec: str) -> set[int]:
    out: set[int] = set()
    for part in spec.split(","):
        part = part.strip()
        if "-" in part:
            lo_s, hi_s = part.split("-", 1)
            if lo_s.isdigit() and hi_s.isdigit():
                out.update(range(int(lo_s), int(hi_s) + 1))
        elif part.isdigit():
            out.add(int(part))
    return out


def parse_item_text(
    raw_text: str,
    mod_tag_lookup: ModTagLookup | None = None,
) -> tuple[str, str, str, frozenset[str], bool, list[str]]:
    """Parse a PoB2 <Item> block using PoB2 Item.lua + CalcSetup.lua rules."""
    lines = [ln.strip() for ln in raw_text.splitlines() if ln.strip()]
    rarity = "NORMAL"
    name = "Unknown"
    base_type = ""
    selected_variant: int | None = None
    implicits_idx: int | None = None
    implicits_count = 0

    header_end = 0
    for idx, line in enumerate(lines):
        if line.startswith("Rarity:"):
            rarity = line.split(":", 1)[1].strip().upper()
            if idx + 1 < len(lines):
                name = lines[idx + 1]
            if idx + 2 < len(lines) and rarity in ("RARE", "UNIQUE", "RELIC"):
                if ":" not in lines[idx + 2]:
                    base_type = lines[idx + 2]
        elif line.startswith("Selected Variant:"):
            val = line.split(":", 1)[1].strip()
            if val.isdigit():
                selected_variant = int(val)
        elif line.startswith("Implicits:"):
            val = line.split(":", 1)[1].strip()
            implicits_count = int(val) if val.isdigit() else 0
            implicits_idx = idx
            header_end = idx + 1
            break

    mod_lines = lines[3:] if implicits_idx is None else lines[header_end:]

    tags: set[str] = set()
    has_any_tag_metadata = False
    granted_affinities: list[str] = []

    for offset, raw_line in enumerate(mod_lines):
        if raw_line in ("Corrupted", "Mirrored", "Unidentified", "Split", "Feral"):
            continue
        is_implicit_section = implicits_idx is not None and offset < implicits_count

        line_tags: list[str] = []
        is_enchant_or_rune = False
        variant_list: set[int] | None = None

        for m in _BRACE_TOKEN_RE.finditer(raw_line):
            k = m.group(1).lower()
            val = m.group(2)
            if k == "tags":
                has_any_tag_metadata = True
                for t in re.findall(r"[a-zA-Z_]+", val):
                    line_tags.append(t.lower())
            elif k in ("enchant", "rune", "scourge", "crucible"):
                is_enchant_or_rune = True
            elif k == "variant":
                variant_list = _parse_variant_spec(val)

        if variant_list is not None and selected_variant is not None:
            if selected_variant not in variant_list:
                continue

        clean_line = _BRACE_TOKEN_RE.sub("", raw_line).strip()
        aff_m = _GRANT_AFFINITY_RE.search(clean_line)
        if aff_m:
            granted_affinities.append(aff_m.group(1).lower())

        # CalcSetup.lua skips enchantModLines and runeModLines.
        if is_implicit_section and is_enchant_or_rune:
            continue
        if is_enchant_or_rune:
            continue

        if not line_tags and mod_tag_lookup is not None:
            line_tags.extend(mod_tag_lookup.resolve(name, rarity, raw_line))

        tags.update(line_tags)

    return name, base_type, rarity, frozenset(tags), has_any_tag_metadata, granted_affinities


def analyze_xml_text(
    xml_text: str,
    label: str,
    catalog: dict[str, AffinityEntry],
    *,
    weapon_set_override: int | None = None,
    mod_tag_lookup: ModTagLookup | None = None,
) -> CompatibilityReport:
    """Parse PoB XML text and run the Pale Sovereign's Demand compatibility check."""
    root = ET.fromstring(xml_text)
    build_el = root.find("Build")
    if build_el is None:
        raise ValueError(f"No <Build> element found in {label}")
    level_raw = build_el.attrib.get("level")
    level = int(level_raw) if level_raw and level_raw.isdigit() else None
    class_name = build_el.attrib.get("className", "Unknown")
    asc = build_el.attrib.get("ascendClassName", "None")
    if asc == "None":
        asc = ""
    character = CharacterSummary(
        rel_name=label,
        level=level,
        class_name=class_name,
        ascendancy=asc,
        has_pale_sovereign="Pale Sovereign's Demand" in xml_text,
    )

    items_el = root.find("Items")
    if items_el is None:
        raise ValueError(f"No <Items> section found in {label}")

    active_set_id = items_el.attrib.get("activeItemSet", "1")
    use_ws2 = items_el.attrib.get("useSecondWeaponSet", "false").lower() == "true"

    item_sets = items_el.findall("ItemSet")
    active_set = next((s for s in item_sets if s.attrib.get("id") == active_set_id), None)
    if active_set is None and item_sets:
        active_set = item_sets[0]
    if active_set is not None and "useSecondWeaponSet" in active_set.attrib:
        use_ws2 = active_set.attrib["useSecondWeaponSet"].lower() == "true"

    weapon_set = weapon_set_override if weapon_set_override in (1, 2) else (2 if use_ws2 else 1)
    weapon_slots = ("Weapon 1 Swap", "Weapon 2 Swap") if weapon_set == 2 else ("Weapon 1", "Weapon 2")
    active_slot_names = weapon_slots + BASE_GEAR_SLOTS

    items_by_id: dict[str, str] = {
        it.attrib["id"]: (it.text or "")
        for it in items_el.findall("Item")
        if "id" in it.attrib
    }

    slot_to_item_id: dict[str, str] = {}
    for sl in items_el.findall("Slot"):
        if "name" in sl.attrib and sl.attrib.get("itemId", "0") != "0":
            slot_to_item_id[sl.attrib["name"]] = sl.attrib["itemId"]
    if active_set is not None:
        for sl in active_set.findall("Slot"):
            if "name" in sl.attrib and sl.attrib.get("itemId", "0") != "0":
                slot_to_item_id[sl.attrib["name"]] = sl.attrib["itemId"]

    equipped_jewel_ids: list[tuple[str, str]] = [
        (sl_name, iid) for sl_name, iid in slot_to_item_id.items() if "jewel" in sl_name.lower()
    ]
    tree_el = root.find("Tree")
    if tree_el is not None:
        active_spec_idx = int(tree_el.attrib.get("activeSpec", "1"))
        specs = tree_el.findall("Spec")
        if 1 <= active_spec_idx <= len(specs):
            sockets_el = specs[active_spec_idx - 1].find("Sockets")
            if sockets_el is not None:
                for sock in sockets_el.findall("Socket"):
                    iid = sock.attrib.get("itemId", "0")
                    node_id = sock.attrib.get("nodeId", "")
                    if iid != "0":
                        equipped_jewel_ids.append((f"Jewel {node_id}", iid))

    pale_slot: str | None = None
    pale_affinities: list[str] = []
    for sl_name, iid in equipped_jewel_ids:
        raw = items_by_id.get(iid)
        if not raw:
            continue
        name, _, _, _, _, granted = parse_item_text(raw)
        if "pale sovereign's demand" in name.lower():
            pale_slot = sl_name
            pale_affinities = granted
            break

    active_slots: list[EquippedSlot] = []
    tag_to_slots: dict[str, list[EquippedSlot]] = {}
    untagged_items: list[EquippedSlot] = []
    inferred_items: list[EquippedSlot] = []

    for sl_name in active_slot_names:
        iid = slot_to_item_id.get(sl_name)
        if not iid or iid not in items_by_id:
            continue
        name, base_type, rarity, tags, has_meta, _ = parse_item_text(
            items_by_id[iid], mod_tag_lookup=mod_tag_lookup
        )
        eq = EquippedSlot(
            slot=sl_name,
            name=name,
            base_type=base_type,
            rarity=rarity,
            tags=tags,
            has_any_tag_metadata=has_meta,
        )
        active_slots.append(eq)
        if not has_meta:
            if mod_tag_lookup is not None and (mod_tag_lookup.uniques or mod_tag_lookup.mods):
                inferred_items.append(eq)
            else:
                untagged_items.append(eq)
        for t in tags:
            tag_to_slots.setdefault(t, []).append(eq)

    return CompatibilityReport(
        character=character,
        weapon_set=weapon_set,
        active_slots=active_slots,
        tag_to_slots=tag_to_slots,
        equipped_pale_sovereign_slot=pale_slot,
        equipped_pale_sovereign_affinities=pale_affinities,
        untagged_items=untagged_items,
        inferred_items=inferred_items,
        catalog=catalog,
    )


# ---------------------------------------------------------------------------
# 4. PoE2 Trade2 Search Link Builder (3 Count Groups, Tag Count Descending)
# ---------------------------------------------------------------------------


def encode_trade2_query(query: dict) -> str:
    """Encode a PoE2 Trade2 inner query object using PoE2's stateless base64url(gzip(json)) format."""
    raw_json = json.dumps(query, separators=(",", ":")).encode("utf-8")
    compressed = gzip.compress(raw_json, mtime=0)
    return base64.urlsafe_b64encode(compressed).decode("ascii")


def decode_trade2_query(encoded: str) -> dict:
    """Decode a PoE2 Trade2 stateless URL segment back into the query dict."""
    pad = "=" * (-len(encoded) % 4)
    raw = gzip.decompress(base64.urlsafe_b64decode(encoded + pad))
    return json.loads(raw.decode("utf-8"))


def build_trade_search(
    report: CompatibilityReport,
    *,
    league: str = DEFAULT_LEAGUE,
    status: str = DEFAULT_TRADE_STATUS,
    min_lesser: int = DEFAULT_TIER_MINS["lesser"],
    min_moderate: int = DEFAULT_TIER_MINS["moderate"],
    min_greater: int = DEFAULT_TIER_MINS["greater"],
) -> TradeSearchPlan:
    """Build a PoE2 Trade2 search link for Pale Sovereign's Demand.

    Meets both requirements:
      1. Lesser, Moderate, and Greater affinities are placed in three separate
         `count` stat filter groups (each `min: 1`).
      2. Within each `count` group, affinities are ordered by tag count
         descending (tie-broken alphabetically by affinity name).
    """
    tag_counts = {tag: len(slots) for tag, slots in report.tag_to_slots.items()}
    tier_mins = {
        "lesser": min_lesser,
        "moderate": min_moderate,
        "greater": min_greater,
    }

    groups: list[TradeFilterGroup] = []
    stat_groups: list[dict] = []

    for tier in TIER_ORDER:
        tier_entries: list[tuple[AffinityEntry, int]] = []
        for entry in report.catalog.values():
            if entry.tier != tier or not entry.trade_id:
                continue
            cnt = tag_counts.get(entry.tag, 0)
            if cnt > 0:
                tier_entries.append((entry, cnt))

        # Order strictly by tag count descending, then affinity name ascending.
        tier_entries.sort(key=lambda pair: (-pair[1], pair[0].name))

        threshold = tier_mins[tier]
        selected = [pair for pair in tier_entries if pair[1] >= threshold]

        # Graceful fallback if a low-gear character doesn't reach the default threshold:
        # step down until at least one non-zero affinity qualifies.
        used_threshold = threshold
        while not selected and used_threshold > 1:
            used_threshold -= 1
            selected = [pair for pair in tier_entries if pair[1] >= used_threshold]

        if selected:
            groups.append(
                TradeFilterGroup(
                    tier=tier,
                    min_count=1,
                    threshold_used=used_threshold,
                    entries=tuple(selected),
                )
            )
            stat_groups.append(
                {
                    "type": "count",
                    "value": {"min": 1},
                    "filters": [{"id": entry.trade_id} for entry, _ in selected],
                }
            )

    query: dict = {
        "status": {"option": status},
        "name": "Pale Sovereign's Demand",
        "type": "Diamond",
        "stats": stat_groups,
    }
    encoded = encode_trade2_query(query)
    url = f"https://www.pathofexile.com/trade2/search/poe2/{urllib.parse.quote(league)}/{encoded}"

    return TradeSearchPlan(
        league=league,
        status=status,
        groups=tuple(groups),
        query=query,
        url=url,
    )


# ---------------------------------------------------------------------------
# 5. Report Rendering & Interactive CLI
# ---------------------------------------------------------------------------


def _group_catalog_by_tag(catalog: dict[str, AffinityEntry]) -> dict[str, list[tuple[str, list[str]]]]:
    grouped: dict[str, dict[str, list[str]]] = {}
    for entry in catalog.values():
        grouped.setdefault(entry.tag, {}).setdefault(entry.name, [])
        if entry.tier not in grouped[entry.tag][entry.name]:
            grouped[entry.tag][entry.name].append(entry.tier)

    out: dict[str, list[tuple[str, list[str]]]] = {}
    for tag, aff_map in grouped.items():
        items = []
        for aff_name, tiers in sorted(aff_map.items(), key=lambda kv: (-len(kv[1]), kv[0])):
            ordered = [TIER_SHORT[t] for t in TIER_ORDER if t in tiers]
            items.append((aff_name, ordered))
        out[tag] = items
    return out


def _cap_badge(count: int) -> str:
    if count >= 7:
        return "L:3/3  M:5/5  G:7/7 [ALL MAX]"
    if count >= 5:
        return f"L:3/3  M:5/5  G:{count}/7"
    if count >= 3:
        return f"L:3/3  M:{count}/5  G:{count}/7"
    return f"L:{count}/3  M:{count}/5  G:{count}/7"


def render_report(
    report: CompatibilityReport,
    trade: TradeSearchPlan,
    *,
    show_bonuses: bool = False,
) -> str:
    lines: list[str] = []
    c = report.character
    lv = f"Lv {c.level}" if c.level is not None else "Lv ?"
    asc = f" ({c.ascendancy})" if c.ascendancy else ""
    slot_total = len(report.active_slots)

    lines.append("=" * 84)
    lines.append(f"Pale Sovereign's Demand Compatibility — {c.rel_name} | {lv} {c.class_name}{asc}")
    lines.append(f"Active Weapon Set: {report.weapon_set} | Equipped Gear Slots Counted: {slot_total}")
    lines.append("=" * 84)

    if report.inferred_items:
        lines.append("")
        lines.append(
            f"[i] Resolved mod tags via PoB2 item/mod database for {len(report.inferred_items)}/{slot_total} "
            "equipped item(s) lacking inline {tags:...} metadata."
        )

    if report.untagged_items:
        lines.append("")
        lines.append(
            f"[!] WARNING: {len(report.untagged_items)}/{slot_total} equipped item(s) have NO "
            "{tags:...} metadata and no mod-tag database was available:"
        )
        lines.append("    " + ", ".join(f"{it.slot} ({it.name})" for it in report.untagged_items))

    lines.append("")
    if report.equipped_pale_sovereign_slot:
        lines.append(f"EQUIPPED PALE SOVEREIGN'S DEMAND ({report.equipped_pale_sovereign_slot}):")
        if not report.equipped_pale_sovereign_affinities:
            lines.append("  (No 'Grants ... Affinity' lines parsed on the jewel.)")
        for aff_key in report.equipped_pale_sovereign_affinities:
            entry = report.catalog.get(aff_key)
            if entry is None:
                lines.append(f"  - {aff_key.title()} (unknown affinity)")
                continue
            cnt = len(report.tag_to_slots.get(entry.tag, []))
            cap = TIER_CAPS[entry.tier]
            active = min(cnt, cap)
            status_lbl = "MAXED" if active == cap else f"{cap - active} more item(s) to cap"
            tag_label = TAG_DISPLAY.get(entry.tag, entry.tag.replace("_", " ").title())
            lines.append(
                f"  - {entry.tier.title()} {entry.name} [{tag_label} = {cnt}] -> {active}/{cap} ({status_lbl})"
            )
            for idx, bonus in enumerate(entry.bonuses, start=1):
                mark = "[x]" if idx <= cnt else "[ ]"
                lines.append(f"      {mark} {idx}: {bonus}")
    else:
        lines.append("EQUIPPED PALE SOVEREIGN'S DEMAND: None socketed")

    by_tag = _group_catalog_by_tag(report.catalog)
    ordered_tags: list[tuple[str, str]] = list(WIKI_TAG_ORDER)
    known = {k for k, _ in ordered_tags}
    for extra_tag in sorted(by_tag):
        if extra_tag not in known:
            ordered_tags.append((extra_tag, extra_tag.replace("_", " ").title()))

    present: list[tuple[str, str, list[EquippedSlot]]] = []
    missing: list[tuple[str, str]] = []
    for tag_key, tag_label in ordered_tags:
        slots = report.tag_to_slots.get(tag_key, [])
        if slots:
            present.append((tag_key, tag_label, slots))
        else:
            missing.append((tag_key, tag_label))

    present.sort(key=lambda item: (-len(item[2]), item[1]))

    lines.append("")
    lines.append(f"AFFINITY TAGS PRESENT ON YOUR GEAR ({len(present)} of {len(ordered_tags)} Affinity tags):")
    lines.append("-" * 84)
    for tag_key, tag_label, slots in present:
        cnt = len(slots)
        aff_list = by_tag.get(tag_key, [])
        aff_str = ", ".join(f"{name} [{'/'.join(tiers)}]" for name, tiers in aff_list)
        slot_str = ", ".join(f"{s.slot} ({s.name})" for s in slots)
        lines.append(f"  {tag_label:<14} : {cnt:>2}/{slot_total}  |  {_cap_badge(cnt)}")
        lines.append(f"    Items      : {slot_str}")
        lines.append(f"    Affinities : {aff_str}")
        if show_bonuses:
            for aff_name, _ in aff_list:
                for tier in TIER_ORDER:
                    entry = report.catalog.get(f"{tier} {aff_name.lower()}")
                    if entry and entry.bonuses:
                        cap = TIER_CAPS[tier]
                        lines.append(f"      * {tier.title()} {aff_name} ({min(cnt, cap)}/{cap}):")
                        for i, b in enumerate(entry.bonuses, start=1):
                            mark = "[x]" if i <= cnt else "[ ]"
                            lines.append(f"          {mark} {i}: {b}")

    if missing:
        lines.append("")
        lines.append(f"AFFINITY TAGS WITH 0 MATCHING ITEMS ({len(missing)}):")
        lines.append("  " + ", ".join(label for _, label in missing))

    near_greater = [(lbl, len(sl)) for _, lbl, sl in present if len(sl) == 6]
    near_moderate = [(lbl, len(sl)) for _, lbl, sl in present if len(sl) == 4]
    if near_greater or near_moderate:
        lines.append("")
        lines.append("UPGRADE OPPORTUNITIES (1 slot away from capping a tier):")
        if near_greater:
            lines.append(
                "  - 1 item away from Greater (7/7): "
                + ", ".join(f"{lbl} (6/7)" for lbl, _ in near_greater)
            )
        if near_moderate:
            lines.append(
                "  - 1 item away from Moderate (5/5): "
                + ", ".join(f"{lbl} (4/5)" for lbl, _ in near_moderate)
            )

    # Trade2 section
    lines.append("")
    lines.append("=" * 84)
    lines.append(f"POE2 TRADE SEARCH ({trade.league} | status={trade.status})")
    lines.append("=" * 84)
    for grp in trade.groups:
        cap = TIER_CAPS[grp.tier]
        summary_items = ", ".join(
            f"{e.name.removesuffix(' Affinity')} ({TAG_DISPLAY.get(e.tag, e.tag)}={cnt})"
            for e, cnt in grp.entries
        )
        lines.append(
            f"  Count >= {grp.min_count} | {grp.tier.title():<8} "
            f"[{len(grp.entries)} filters, tag >= {grp.threshold_used}, cap {cap}] (ordered desc):"
        )
        lines.append(f"    {summary_items}")
    lines.append("")
    lines.append("Trade URL:")
    lines.append(f"  {trade.url}")

    return "\n".join(lines)


def build_arg_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description=(
            "Check Pale Sovereign's Demand Affinity compatibility and generate a PoE2 Trade2 "
            f"link from a character share link ({SUPPORTED_SITE_LABELS}) or raw PoB code."
        )
    )
    p.add_argument(
        "sources",
        nargs="*",
        help=f"One or more share links ({SUPPORTED_SITE_LABELS}) or raw PoB codes.",
    )
    p.add_argument(
        "--league",
        default=DEFAULT_LEAGUE,
        help=f"PoE2 trade league name (default: '{DEFAULT_LEAGUE}').",
    )
    p.add_argument(
        "--status",
        default=DEFAULT_TRADE_STATUS,
        choices=("securable", "available", "online", "any"),
        help=f"PoE2 trade listing status filter (default: '{DEFAULT_TRADE_STATUS}').",
    )
    p.add_argument(
        "--weapon-set",
        type=int,
        choices=(1, 2),
        help="Override active weapon set (1 or 2).",
    )
    p.add_argument(
        "--min-lesser",
        type=int,
        default=DEFAULT_TIER_MINS["lesser"],
        help=f"Minimum tag count to include in Lesser count group (default: {DEFAULT_TIER_MINS['lesser']}).",
    )
    p.add_argument(
        "--min-moderate",
        type=int,
        default=DEFAULT_TIER_MINS["moderate"],
        help=f"Minimum tag count to include in Moderate count group (default: {DEFAULT_TIER_MINS['moderate']}).",
    )
    p.add_argument(
        "--min-greater",
        type=int,
        default=DEFAULT_TIER_MINS["greater"],
        help=f"Minimum tag count to include in Greater count group (default: {DEFAULT_TIER_MINS['greater']}).",
    )
    p.add_argument(
        "--all-bonuses",
        action="store_true",
        help="Print every unlocked/locked bonus line for all present Affinity tags.",
    )
    return p


def _run_check(
    source: str,
    catalog: dict[str, AffinityEntry],
    mod_tag_lookup: ModTagLookup,
    args: argparse.Namespace,
) -> bool:
    try:
        xml_text, label = load_build_source(source)
        report = analyze_xml_text(
            xml_text,
            label,
            catalog,
            weapon_set_override=args.weapon_set,
            mod_tag_lookup=mod_tag_lookup,
        )
        trade = build_trade_search(
            report,
            league=args.league,
            status=args.status,
            min_lesser=args.min_lesser,
            min_moderate=args.min_moderate,
            min_greater=args.min_greater,
        )
    except Exception as exc:
        print(f"Error: {exc}")
        return False

    print()
    print(render_report(report, trade, show_bonuses=args.all_bonuses))
    return True


def main(argv: list[str] | None = None) -> int:
    args = build_arg_parser().parse_args(argv)
    catalog = load_affinity_catalog()
    mod_tag_lookup = load_mod_tag_lookup()

    if args.sources:
        all_ok = True
        for src in args.sources:
            if not _run_check(src, catalog, mod_tag_lookup, args):
                all_ok = False
        return 0 if all_ok else 1

    print("Pale Sovereign's Demand Compatibility & Trade Link Generator (PoE2)")
    print(f"Supported share links: {SUPPORTED_SITE_LABELS} (or paste a raw PoB code)")

    while True:
        raw = input("\nPaste a character share link or PoB code (or 'q' to quit): ").strip()
        if not raw or raw.lower() in ("q", "quit", "exit"):
            return 0
        _run_check(raw, catalog, mod_tag_lookup, args)
        again = input("\nCheck another character? [Y/n]: ").strip().lower()
        if again in ("n", "no", "q", "quit"):
            return 0


if __name__ == "__main__":
    raise SystemExit(main())
