# PalePOB v1.2 — Build Optimizer & League Context Design

## Intent & Why
Add a fast, actionable **Build Optimizer / Improvements** section inside `PalePOB` that audits any loaded PoE2 build for **Damage** and **Survivability** min-max upgrades within the context of the character's league — while keeping startup and analysis snappy and preserving the original **v1.0** release binary untouched.

## Goals
- Provide concrete, ranked min-max tips categorized into **Damage** and **Survivability** (with High / Medium / Low priority) directly from the loaded PoB2 build XML.
- Support both **Online (default)** and **Offline-only** modes via a live toggle in the UI:
  - **Offline-only:** Zero extra network calls; instant (`~1ms`) local Rust audit + league-aware rules (SC/HC, Trade/SSF) + offline-generated Trade2 search links.
  - **Online:** Everything in Offline-only **plus** live public `poe.ninja` PoE2 league data (cached per league in memory): live currency/rune/soul-core/catalyst/uncut-gem prices (showing real league cost badges & budget tiers on upgrade tips) and league ascendancy ladder share/trend + 1-click `poe.ninja` ladder comparison link.
- Bump the new release to **v1.2** (`1.2.0`) and preserve the original **v1.0** binary at `dist/PalePOB-v1.0.exe` alongside the new `dist/PalePOB-v1.2.exe`.

## Non-Goals & Anti-Goals
- Do not bypass or scrape protected/403 `poe.ninja` endpoints (`/api/protected/...`). Use only public JSON endpoints.
- Do not require a local Path of Building installation or any LLM API keys.
- Do not regress startup speed, portable single-`.exe` packaging, or narrow-window (`620×480`) non-overlapping layout.

## Constraints
- Single self-contained Windows portable executable (`pale-pob-rs`, Rust + `eframe`/`egui` + `roxmltree` + `ureq`, no new heavy crates).
- Embedded static assets only (existing `affinities_data.json`, `mod_tags_data.json`, and Pale Sovereign diamond icon).
- Zero text overlap at `620×480` minimum window size; unified `Segoe UI` typography.

## Approaches Considered
1. **Local Rust Audit + Public `poe.ninja` League Economy/Index (Online) with Offline-only Toggle *(Selected)*** — Instant local analysis of all 115+ PoB `PlayerStat`s, gems, gear, sockets/runes, anoints, charms, flasks, and Pale Sovereign breakpoints, enriched in Online mode by public `poe.ninja` league exchange prices & build-index meta (cached per league). Zero API keys, fast, resilient to network outages.
2. **Pure Offline Rust Analyzer Only** — Instant and zero-network, but cannot show current league upgrade costs or ladder meta context. Folded into Option 1 via the `Offline-only` toggle.
3. **LLM / AI Coach** — Rejected due to API key requirement, token cost, and multi-second latency.

## Architecture & UI Summary
- **`src/core.rs`**: Extend `parse_item_text` and `analyze_xml` to also extract a `BuildSnapshot` (parsed `PlayerStat`s, active skill/support gem groups, equipped gear metadata including quality/sockets/runes/anoints/open affixes/catalysts/ilvl, flasks, charms, passive-tree jewel sockets, and `<Import lastLeague>`), plus a generic Trade2 URL builder helper for upgrade searches.
- **`src/league_data.rs`**: Fetch and parse `poe.ninja` public PoE2 `build-index-state` and `economy/exchange/current/overview` (`Currency`, `Runes`, `SoulCores`, `Breach`, `UncutGems`) for the active league, cached per league in memory. Computes `exalted_per_divine`, item price lookups in Divines/Exalted, ascendancy ladder share/trend, and `poe.ninja` filtered ladder URL.
- **`src/optimizer.rs`**: Pure deterministic optimizer engine taking `(&CompatibilityReport, &BuildSnapshot, &LeagueMode, Option<&LeagueContext>) -> OptimizationReport`. Evaluates Survivability & Damage rules, applies HC/SSF league weighting, attaches live league cost estimates & cost tiers when `LeagueContext` is available, attaches Trade2 links (suppressed in SSF), and sorts tips by severity & impact.
- **`src/main.rs`**:
  - Top-level tabs below the character banner: **`Pale Sovereign`** and **`Build Optimizer (N)`**.
  - Options bar adds **`Offline-only`** checkbox + expanded league selector (including SSF & HC variants, auto-populated from `<Import lastLeague>` on fetch).
  - `Build Optimizer` tab shows: compact Summary Strip (DPS, EHP, Life/ES, Resists, Phys Max Hit, League mode, plus Online ascendancy share / Div→Ex rate / `Open poe.ninja Ladder` button), Category filter pills (`All` / `Damage` / `Survivability`), and scrollable Tip Cards with severity/category badges, concrete fix instructions, optional live league cost badge, and optional 1-click `Trade2` button.
- **Versioning**: Preserve untouched `dist/PalePOB.exe` as `dist/PalePOB-v1.0.exe`; set `Cargo.toml` version to `1.2.0`, update `build.rs` and window title to `v1.2`, and publish `dist/PalePOB-v1.2.exe`.
