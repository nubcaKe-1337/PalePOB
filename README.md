# PalePOB

**PalePOB** is a fast, portable, single-binary native **Rust** desktop application for **Path of Exile 2** — built with zero external runtime dependencies, no Python installation, and no local Path of Building installation required.

Paste any character share link (`pobb.in`, `poe.ninja`, `maxroll.gg`, `poe2db.tw`, `pastebin.com`, `pastebinp.com`, `rentry.co`, `pob2://`) or a raw PoB export code to access three integrated tools in one lightweight (~8 MB) executable:

1. **Pale Sovereign's Demand Compatibility & Trade2 Generator**
2. **League-Aware Build Optimizer** (Gear, Jewels, Sockets, Skills & Full Passive Tree)
3. **PoE2 Stash Tab Regex Generator** (Powered by `poe2.re` + PoE2 1.0 League & Waystone Final-Stat Filters)

---

## Key Features

### 1. Pale Sovereign's Demand Checker & Trade2 Search Link
- **Exact PoE2 Affinity Tag Counting:** Evaluates all active equipped gear slots (including **Ritualist's `Ring 3`** for 11 total slots), counting each item once per tag while excluding jewels, flasks, charms, runes/enchants, and inactive weapon sets.
- **Automatic Tag Resolution for Untagged Exports:** If a share link (e.g., `poe.ninja` / GGG API exports) lacks inline `{tags:...}` metadata, PalePOB resolves exact GGG mod tags automatically using its embedded PoB2 database (497 uniques + 1,655 mod templates).
- **Interactive Affinity Inspector:** Click any tag row in the color-coded table to inspect all unlocked (`✓`) and locked (`○`) **Lesser (3)**, **Moderate (5)**, and **Greater (7)** Affinity bonus lines, plus live status of any currently socketed *Pale Sovereign's Demand* jewel.
- **One-Click PoE2 Trade2 Search Link:**
  - Uses PoE2 Trade2's official stateless URL format (`base64url(gzip(query))`) — works instantly offline with zero rate limits.
  - Builds **3 separate `count` (`min: 1`) stat filter groups** (Lesser, Moderate, Greater), with every filter inside each group **ordered by your character's tag count descending**.
  - Live-editable **League**, **Trade Status** (`securable` / `available` / `online` / `any`), **Weapon Set** (`Auto` / `Set 1` / `Set 2`), and **Min Tag Counts (`L:` / `M:` / `G:`)** recompute the Trade2 link in under a millisecond with zero extra network calls.

### 2. Build Optimizer (Damage & Survivability)
- **Full-Build Auditing:** Analyzes equipped gear, weapon/armour sockets (including *Bejewelled* `Sockets: J` jewel-slotted weapons), runes & soul cores, passive skill tree allocations, ascendancy synergies, flasks/charms, gem links, and character stats.
- **Embedded PoE2 1.0 Passive Tree Graph (`assets/tree_1_0.zlib`):** Resolves all 5,459 passive nodes, detects unallocated ascendancy/keystone/notable opportunities, flags dead or mismatched notables (e.g., spell/minion/wrong-weapon nodes on an attack build), and audits weapon-set tree splits.
- **Structured, Actionable Tips:** Grouped into filterable **All / Damage / Survivability** cards with severity badges, estimated upgrade cost tiers, vertical bullet lists of exact offending items/mods/nodes, and concrete fixes.
- **Online & Offline-Only Modes:**
  - **Online Mode (default):** Fetches live `poe.ninja` economy currency rates & build ladder context for your character's league (including SC / HC / SSF awareness) and links directly to the relevant `poe.ninja` class/skill ladder.
  - **Offline-Only Toggle:** Runs instant 100% local auditing with zero external requests to `poe.ninja`.

### 3. PoE2 Stash Tab Regex Generator
- **36 Item Categories (`2,059` Mods):** Waystones (53 mods: 36 Core/Delirium + 17 Desecrated/Abyssal), Precursor Tablets (86 mods), Trial of the Sekhemas Relics (31 mods), plus all 33 PoE2 armour, jewellery, weapon, jewel, flask, and charm categories.
- **Powered by `poe2.re` (`1.0.1.2.3`) + PoE2 1.0 Data:**
  - Uses `poe2.re`'s official battle-tested precomputed regex tokens and exact PoE2 stash syntax (`"!mod1|mod2"` negation inside quotes, `"y: n"` / `"y: m"` / `"y: r"` rarity, `corr` / `!corr`, unescaped `$` / `^` anchors, and live **250-character** stash search counter).
  - Enriched with PoB2 1.0 item-level (`iLvl`) tier ladders and **Conquerors of Wraeclast** league-exclusive modifiers (*Desecrated*, *Bloodmarked*, *Abyssal*).
- **Waystone Final Stats Subsection (Regardless of Mods):**
  - Filter Waystones directly by their rolled header totals even with zero mods selected: **Item Rarity (IIR) `%`**, **Monster Rarity `%`**, **Monster Effectiveness `%`**, **Pack Size `%`**, **Waystone Drop Chance `%`**, **Tier (`1–16`)**, **Revives (`0–6`, e.g. `0–0` for 6+ mod Waystones)**, and **Delirious**, with a **Round down to 10s** space-saver toggle.
- **Clean Boxed UI + Top-Right Search & Highlight:**
  - Mods are grouped into visual section boxes (`PREFIXES`, `SUFFIXES`, `LEAGUE MODS`, and collapsible `CORRUPTED IMPLICITS`) with centered `+` (Want) and `!` (Avoid) toggle squares, left/right-click mod tiles, and removable selected chips.
  - Compact top-right **Search & Highlight** bar highlights matching tiles in gold, floats hits to the top of each box, auto-expands `CORRUPTED IMPLICITS` on match, and supports common PoE aliases (e.g., searching `"burning ground"` highlights PoE2's `Area has patches of Ignited Ground`, `"temp"` → `Temporal Chains`, `"aoe"` → `Area of Effect`, `"no regen"` → `less Recovery Rate`).

---

## Supported Build Share Links

| Source | Supported Formats |
|---|---|
| **pobb.in** | `https://pobb.in/<id>`, `https://pobb.in/pob/<id>`, `https://pobb.in/<id>/raw`, `pob2://pobbin/...` |
| **poe.ninja** | `https://poe.ninja/poe2/profile/<account>/<league>/character/<name>`, `/poe2/builds/<league>/character/...`, `/poe2/pob/<id>`, `pob2://poeninja/...` |
| **Maxroll** | `https://maxroll.gg/poe2/pob/<id>` |
| **poe2db.tw** | `https://poe2db.tw/pob/<id>` |
| **Pastebin / Rentry** | `pastebin.com`, `pastebinp.com`, `rentry.co` |
| **Raw PoB Code** | Direct paste of any base64url + zlib/deflate PoB2 export string |

---

## Download & Run (Windows)

Download **`PalePOB-v1.3.exe`** from the [GitHub Releases](https://github.com/nubcaKe-1337/PalePOB/releases) page and double-click it — no installation or runtime dependencies required.

You can also pass a character link directly on startup to auto-analyze immediately:
```powershell
.\PalePOB-v1.3.exe https://poe.ninja/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm
```

All static data tables (`affinities_data.json`, `mod_tags_data.json`, `assets/tree_1_0.zlib`, `assets/stash_mods.zlib`, and the Pale Sovereign icon) are compiled directly into the single `.exe`. The app **never** pings `poe2wiki.net` or `pathofexile.com`; the only network calls are downloading your pasted build link (and optionally `poe.ninja` league data when *Offline-only* is unchecked).

---

## Architecture & Repository Layout

```text
PalePOB/
├── pale-pob-rs/               # Native Rust desktop app (eframe / egui 0.31)
│   ├── Cargo.toml             # LTO-optimized single-binary release profile
│   ├── build.rs               # Windows exe icon & FileVersion resource embedding
│   └── src/
│       ├── main.rs            # GPU-accelerated dark PoE2 GUI + Win32 clipboard/browser helpers
│       ├── core.rs            # Build link resolver, XML/tag engine, Affinity & Trade2 planner
│       ├── optimizer.rs       # Damage & Survivability build auditor (gear, sockets, gems, tree)
│       ├── passive_tree.rs    # Embedded PoE2 1.0 passive tree graph loader (5,459 nodes)
│       ├── league_data.rs     # Optional poe.ninja live economy & meta ladder fetcher
│       └── stash_regex.rs     # PoE2 Stash Tab Regex engine (poe2.re syntax + Waystone stats)
├── assets/
│   ├── stash_mods.zlib        # Compressed poe2.re (1.0.1.2.3) + PoE2 1.0 stash mod catalog
│   ├── tree_1_0.zlib          # Compressed PoE2 1.0 passive skill tree graph
│   └── pale_sovereign.*       # App logo & Windows executable icon
├── affinities_data.json       # All 97 Pale Sovereign's Demand Affinity entries + Trade2 stat IDs
├── mod_tags_data.json         # PoB2 unique & mod tag lookup table for untagged exports
├── tools/
│   └── build_stash_mods.py    # Reproducible script to refresh assets/stash_mods.zlib from poe2.re
├── docs/superpowers/          # Design specifications and implementation plans
└── pale_sovereign*.py         # Original Python prototype & pytest suite
```

---

## Building from Source (Rust)

### Prerequisites
- [Rust toolchain](https://rustup.rs/) (`x86_64-pc-windows-msvc`) with Windows SDK (`rc.exe` for exe icon/version resources).

### Test & Build
```powershell
cd pale-pob-rs
cargo test --release
cargo build --release
```
The self-contained portable binary is produced at `pale-pob-rs\target\release\PalePOB.exe`.

### Refreshing the Stash Regex Catalog
To update `assets/stash_mods.zlib` from the latest `poe2.re` patch data:
```powershell
python tools\build_stash_mods.py
```

---

## Version History
- **v1.3:** Added **Stash Tab Regex Generator** powered by `poe2.re` (`1.0.1.2.3`) + PoE2 1.0 league mods, **Waystone Final Stats** filter box (Item Rarity, Monster Rarity, Monster Effectiveness, Pack Size, Waystone Drop, Tier, Revives, Delirious), boxed mod grid UI, and top-right Search & Highlight with PoE aliases.
- **v1.2:** Added **Build Optimizer** (Damage & Survivability auditing with full PoE2 1.0 passive tree graph, Bejewelled socket awareness, and online/offline-only `poe.ninja` league context) and responsive window layout.
- **v1.0:** Initial native Rust portable rewrite of the Pale Sovereign's Demand checker & 3-group PoE2 Trade2 link generator with Pale Sovereign diamond branding.
