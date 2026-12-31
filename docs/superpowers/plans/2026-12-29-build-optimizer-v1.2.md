# PalePOB v1.2 — Build Optimizer & League Context Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a fast, league-aware **Build Optimizer** tab to `PalePOB` supporting both Online (local audit + public `poe.ninja` league economy & meta) and Offline-only (instant local audit) modes, shipped as `v1.2` while preserving the original `v1.0` executable.

**Architecture:** Extend `core.rs` to extract a structured `BuildSnapshot` (PoB `PlayerStat`s, gems, gear metadata, flasks, charms, jewel sockets, and league) during the existing single-pass `roxmltree` parse. Add `league_data.rs` for cached public `poe.ninja` league exchange & build-index JSON lookups, and `optimizer.rs` as a pure, deterministic rule engine producing ranked Damage & Survivability `OptimizationTip`s. Wire both into a tabbed `eframe`/`egui` UI in `main.rs` with an `Offline-only` toggle.

**Tech Stack:** Rust 2021, `eframe`/`egui 0.31`, `roxmltree`, `ureq`, `serde`/`serde_json`, `flate2`, `base64`, `regex`, `winresource` (no new crates required).

**Spec:** `I:\Projects\PalePOB\docs\superpowers\specs\2026-12-29-build-optimizer-v1.2-design.md`

## Global Constraints
- Preserve the existing v1.0 executable untouched as `I:\Projects\PalePOB\dist\PalePOB-v1.0.exe`; ship the new build as `v1.2` (`1.2.0` in `Cargo.toml` / `build.rs` / window title) at `I:\Projects\PalePOB\dist\PalePOB-v1.2.exe`.
- Do not add heavy crates or touch any protected/403 `poe.ninja` endpoints.
- Keep `Segoe UI` unified typography and zero text overlap down to `620×480` window size.
- Zero warnings under `cargo test` and `cargo build --release`.

## Review Focus
1. **Missing `<PlayerStat>` block in minimal/third-party XMLs:** Optimizer must detect `has_player_stats == false` and skip stat-derived checks (never emit false "0% resist / 0 life" alerts).
2. **Offline-only mode & `poe.ninja` network failures:** Network errors or Offline-only mode must never fail build analysis; optimizer cleanly renders local-only tips with an explicit status indicator.
3. **HC vs SC and SSF vs Trade league context:** HC leagues escalate survivability checks (Chaos res, elem overcaps, max-hit, bleed/freeze charms); SSF leagues suppress Trade2 buy links and use crafting/farming wording.
4. **Build archetype accuracy (casters vs attackers, Weapon Set 2, Ritualist Ring 3):** Hit-chance / physical-weapon quality tips must not fire falsely on pure spellcasters or inactive weapon swaps.
5. **Small-window responsiveness (`620×480`):** Tab bar, Offline-only toggle, summary strip, and tip cards with badges/buttons must wrap cleanly with zero text overlap.

---

### Task 1: Preserve v1.0 Binary & Bump Project Version to v1.2

**Files:**
- Preserve: `I:\Projects\PalePOB\dist\PalePOB.exe` -> `I:\Projects\PalePOB\dist\PalePOB-v1.0.exe`
- Modify: `I:\Projects\PalePOB\pale-pob-rs\Cargo.toml`
- Modify: `I:\Projects\PalePOB\pale-pob-rs\build.rs`
- Modify: `I:\Projects\PalePOB\pale-pob-rs\src\core.rs` (`USER_AGENT`, `LEAGUES` list including SSF variants, `APP_VERSION`)

**Interfaces:**
- Produces: `pub const APP_VERSION: &str = "1.2";` in `core.rs`, `LEAGUES` containing SC, HC, SSF, HC SSF for Conquerors of Wraeclast + Standard/Hardcore.

- [ ] **Step 1: Archive untouched v1.0 binary**
  Copy `I:\Projects\PalePOB\dist\PalePOB.exe` to `I:\Projects\PalePOB\dist\PalePOB-v1.0.exe` (only if `PalePOB-v1.0.exe` doesn't already exist) and verify identical byte size (`7,789,568` bytes).
- [ ] **Step 2: Update version metadata to `1.2.0`**
  Set `version = "1.2.0"` in `Cargo.toml`, set `FileVersion`/`ProductVersion` (`1.2.0.0`) and clean `FileDescription` (no escaped apostrophe) in `build.rs`, add `pub const APP_VERSION: &str = "1.2";` and SSF leagues in `core.rs`.
- [ ] **Step 3: Verify existing tests pass**
  Run: `cargo test` in `I:\Projects\PalePOB\pale-pob-rs`
  Expected: `5 passed; 0 failed` with zero warnings.

---

### Task 2: Extend `core.rs` with `BuildSnapshot` Extraction & Generic Trade2 Helper

**Files:**
- Modify: `I:\Projects\PalePOB\pale-pob-rs\src\core.rs`

**Interfaces:**
- Produces:
  - `pub struct ItemAuditInfo { pub slot: String, pub name: String, pub base_type: String, pub rarity: String, pub item_level: Option<u32>, pub quality: u32, pub socket_count: usize, pub runes: Vec<String>, pub has_anoint: bool, pub has_catalyst: bool, pub corrupted: bool, pub open_prefixes: usize, pub open_suffixes: usize, pub raw_mod_count: usize }`
  - `pub struct GemInfo { pub name: String, pub level: u32, pub quality: u32, pub enabled: bool, pub is_support: bool }`
  - `pub struct SkillGroupInfo { pub slot: Option<String>, pub enabled: bool, pub is_main: bool, pub gems: Vec<GemInfo> }`
  - `pub struct BuildSnapshot { pub last_league: Option<String>, pub player_stats: HashMap<String, f64>, pub gear: Vec<ItemAuditInfo>, pub flasks: Vec<ItemAuditInfo>, pub charms: Vec<ItemAuditInfo>, pub skill_groups: Vec<SkillGroupInfo>, pub main_skill_name: Option<String>, pub empty_jewel_sockets: usize, pub total_jewel_sockets: usize }`
  - `pub fn extract_build_snapshot(xml_text: &str, weapon_set_override: Option<u8>) -> Result<BuildSnapshot, String>`
  - `pub fn build_custom_trade2_url(league: &str, status: &str, item_type: Option<&str>, name: Option<&str>, stat_ids: &[&str]) -> String`

- [ ] **Step 1: Write failing unit tests in `core.rs`**
  Add `test_extract_build_snapshot_stats_gems_gear_and_sockets` asserting:
  - Parses `PlayerStat` map (`TotalDPS`, `TotalEHP`, `Life`, `ChaosResist`, `SpiritUnreserved`, etc.)
  - Extracts `last_league` from `<Import lastLeague="...">`
  - Parses `ItemAuditInfo` quality, `Sockets: S S` count, `Rune:` lines, `{enchant}Allocates ...`, `CatalystQuality`, `Prefix: None`/`Suffix: None`, Flasks & Charms
  - Identifies main skill group via `<Build mainSocketGroup="..."/>` and gem level/quality/support status
  - Counts empty vs filled passive-tree `<Socket nodeId="..." itemId="0"/>`
  - Handles XML with zero `<PlayerStat>` elements (`player_stats.is_empty()` without error).
- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test test_extract_build_snapshot`
  Expected: FAIL (not yet implemented).
- [ ] **Step 3: Implement `BuildSnapshot` extraction & `build_custom_trade2_url` in `core.rs`**
  Single-pass `roxmltree` parsing reusing the active weapon-set logic already in `analyze_xml`.
- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test`
  Expected: all tests PASS with zero warnings.

---

### Task 3: Create `league_data.rs` for Public `poe.ninja` League Economy & Meta Context

**Files:**
- Create: `I:\Projects\PalePOB\pale-pob-rs\src\league_data.rs`
- Modify: `I:\Projects\PalePOB\pale-pob-rs\src\main.rs` (`mod league_data;`)

**Interfaces:**
- Produces:
  - `pub struct LeagueMetaInfo { pub league_name: String, pub league_url: String, pub total_characters: usize, pub hardcore: bool, pub ssf: bool, pub ascendancy_shares: HashMap<String, (f64, i32)> }`
  - `pub struct LeagueContext { pub league_name: String, pub league_url: String, pub exalted_per_divine: f64, pub prices_div: HashMap<String, f64>, pub meta: Option<LeagueMetaInfo>, pub fetch_ms: f64 }`
  - `pub fn parse_exchange_overview(json_str: &str) -> Result<(HashMap<String, f64>, Option<f64>), String>`
  - `pub fn parse_build_index_state(json_str: &str, league_name: &str) -> Option<LeagueMetaInfo>`
  - `pub fn fetch_league_context(league_name: &str) -> Result<LeagueContext, String>`
  - `pub fn format_league_price(div_value: f64, exalted_per_divine: f64) -> String`
  - `pub fn poe_ninja_ladder_url(league_url: &str, ascendancy: &str, main_skill: Option<&str>) -> String`

- [ ] **Step 1: Write failing unit tests in `league_data.rs`**
  Add:
  - `test_parse_exchange_overview_and_price_formatting`: verifies `exalted_per_divine` derivation (`1.0 / primaryValue`), case-insensitive item name lookup, and `format_league_price` (`~1.5 div`, `~14 ex`, `<1 ex`).
  - `test_parse_build_index_state_and_ladder_url`: verifies matching `Conquerors of Wraeclast` + `HC Conquerors of Wraeclast` + `SSF Conquerors of Wraeclast`, ascendancy percentage/trend extraction, and `poe.ninja` ladder URL encoding.
- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test league_data`
  Expected: FAIL.
- [ ] **Step 3: Implement `league_data.rs`**
  Fetch public endpoints (`build-index-state` + `economy/exchange/current/overview` for `Currency`, `Runes`, `SoulCores`, `Breach`, `UncutGems`) with a short timeout (10s) and graceful partial degradation if one category fails. Never call any `/api/protected/` endpoint.
- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test`
  Expected: all tests PASS.

---

### Task 4: Create `optimizer.rs` — Deterministic Damage & Survivability Min-Max Engine

**Files:**
- Create: `I:\Projects\PalePOB\pale-pob-rs\src\optimizer.rs`
- Modify: `I:\Projects\PalePOB\pale-pob-rs\src\main.rs` (`mod optimizer;`)

**Interfaces:**
- Consumes: `CompatibilityReport`, `BuildSnapshot`, `WIKI_TAG_ORDER`, `tag_display`, `build_custom_trade2_url`, `LeagueContext`, `format_league_price`.
- Produces:
  - `pub enum TipCategory { Damage, Survivability }`
  - `pub enum TipSeverity { High, Medium, Low }`
  - `pub enum CostTier { BudgetWin, MidUpgrade, EndgameMinMax }`
  - `pub struct LeagueFlags { pub league_name: String, pub is_hc: bool, pub is_ssf: bool }`
  - `pub struct OptimizationTip { pub severity: TipSeverity, pub category: TipCategory, pub title: String, pub detail: String, pub action: String, pub estimated_cost: Option<String>, pub cost_tier: Option<CostTier>, pub trade_url: Option<String>, pub source_tag: &'static str }`
  - `pub struct OptimizationReport { pub league: LeagueFlags, pub online_enriched: bool, pub has_player_stats: bool, pub tips: Vec<OptimizationTip> }`
  - `pub fn run_optimizer(report: &CompatibilityReport, snapshot: &BuildSnapshot, league: &str, status: &str, league_ctx: Option<&LeagueContext>) -> OptimizationReport`

- [ ] **Step 1: Write failing unit tests in `optimizer.rs` covering all Review Focus cases**
  Add:
  - `test_survivability_and_damage_audit_findings`: synthetic build with 34% Chaos res, +3% Fire overcap, 2210 Phys max hit, -26 Spirit, 0% main gem quality, Tier-I supports, Normal 0% charm, 15% quality flask, unanointed amulet, empty rune socket, empty jewel socket, and 6/11 Attack Pale Sovereign breakpoint -> asserts all expected tips fire with accurate categories and priorities.
  - `test_missing_player_stats_skips_stat_checks_gracefully`: XML with empty `player_stats` -> `has_player_stats == false`, zero false resistance/life/DPS alerts, gear/gem/Pale Sovereign checks still run cleanly.
  - `test_hc_and_ssf_league_context`: verifies HC elevates Chaos res / elem overcap / max-hit severity, and SSF removes `trade_url` (`None`) and avoids trade-buy phrasing.
  - `test_online_mode_enriches_tips_with_live_prices`: passing `Some(&LeagueContext)` populates `estimated_cost`, `cost_tier`, and `online_enriched == true`; passing `None` (Offline-only) keeps `online_enriched == false`.
  - `test_spellcaster_does_not_get_false_weapon_accuracy_tip`: caster main skill with low weapon quality / no attack hit-chance issue produces no false attack-accuracy warning.
- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test optimizer`
  Expected: FAIL.
- [ ] **Step 3: Implement `optimizer.rs`**
  Implement all Damage & Survivability checks, HC/SSF weighting, Pale Sovereign "+1 slot to cap" recommendations, live league price lookup/formatting when `league_ctx.is_some()`, Trade2 search links (when `!is_ssf`), and deterministic priority sorting (High -> Medium -> Low, then BudgetWin -> MidUpgrade -> EndgameMinMax).
- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test`
  Expected: all tests PASS.

---

### Task 5: Integrate Tabs, Offline-only Toggle & Optimizer UI in `main.rs` + Build v1.2

**Files:**
- Modify: `I:\Projects\PalePOB\pale-pob-rs\src\main.rs`

**Interfaces:**
- Consumes: `extract_build_snapshot`, `fetch_league_context`, `poe_ninja_ladder_url`, `run_optimizer`, `APP_VERSION`.

- [ ] **Step 1: Add app state & background league-context worker with per-league cache**
  - Add `active_tab: AppTab` (`PaleSovereign | Optimizer`), `offline_only: bool` (default `false`), `opt_filter: OptFilter` (`All | Damage | Survivability`), `snapshot: Option<BuildSnapshot>`, `opt_report: Option<OptimizationReport>`, `league_cache: HashMap<String, LeagueContext>`, `league_fetching: bool`, `league_rx: Option<Receiver<...>>`, `league_err: Option<String>`.
  - On build fetch completion: auto-select `<Import lastLeague>` if present, run `extract_build_snapshot`, immediately run `run_optimizer` (instant local results!), and if `!offline_only` and league not yet cached, spawn a background fetch for `fetch_league_context(&league)` which re-runs `run_optimizer` seamlessly on arrival.
  - Toggling `Offline-only` immediately switches between `None` and cached `Some(&LeagueContext)` (or kicks off the background fetch if uncached).
- [ ] **Step 2: Render responsive `Pale Sovereign` | `Build Optimizer (N)` tabs & Optimizer view**
  - Update window title to `PalePOB v1.2 — Pale Sovereign's Demand & Build Optimizer` and header badge to `v1.2`.
  - Add `Offline-only` checkbox in options row.
  - Build `render_optimizer_view`:
    - Responsive **Summary Strip** (DPS, EHP, Life/ES, Fire/Cold/Light/Chaos Res, Phys Max Hit, League SC/HC/SSF badge; in Online mode also shows Ascendancy ladder % + trend, `1 Div = X Ex`, and `Open poe.ninja Ladder` button; in Offline-only or on network error shows clear muted badge).
    - Category filter pills (`All`, `Damage`, `Survivability`) with counts.
    - Scrollable **Tip Cards** with color-coded `[HIGH]`/`[MED]`/`[LOW]` + `[Damage]`/`[Survivability]` badges, title, detail, concrete fix line, optional live cost + cost-tier badge, and optional 1-click `Trade2` button — using `responsive_left_right` and `.wrap()` so nothing overlaps at `620×480`.
- [ ] **Step 3: Full verification & release packaging**
  - Run `cargo test --release` -> all unit tests pass, zero warnings.
  - Run `cargo build --release`, copy `target\release\PalePOB.exe` to `I:\Projects\PalePOB\dist\PalePOB-v1.2.exe`.
  - Verify `dist\PalePOB-v1.0.exe` is still intact (original v1.0) and `dist\PalePOB-v1.2.exe` reports `FileVersion 1.2.0.0` with embedded Pale Sovereign icon.
  - Smoke-test `dist\PalePOB-v1.2.exe` from `$env:TEMP` with `https://poe.ninja/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm` and verify live Online + Offline optimizer behavior.
