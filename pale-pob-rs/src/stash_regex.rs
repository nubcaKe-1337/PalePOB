//! PoE2 Stash Tab Regex Generator backed by `poe2.re` generated data (`assets/stash_mods.zlib`,
//! 36 item types, 2,038 mods, ~50 KB compressed) enriched with PoB2 1.0 item-level tiers and
//! Conquerors of Wraeclast league-exclusive mods.
//! Uses `poe2.re`'s exact PoE2 stash regex conventions (`"!a|b"`, `"y: r"`, `corr`/`!corr`,
//! unescaped `$`/`^` anchors, and 250-character stash search limit).

use std::collections::HashSet;
use std::io::Read;
use std::sync::OnceLock;

use flate2::read::ZlibDecoder;
use serde::Deserialize;

const STASH_MODS_ZLIB: &[u8] = include_bytes!("../../assets/stash_mods.zlib");
pub const STASH_REGEX_MAX_CHARS: usize = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AffixKind {
    Prefix,
    Suffix,
    Mod,
}

impl AffixKind {
    fn from_code(s: &str) -> Self {
        match s {
            "P" => Self::Prefix,
            "S" => Self::Suffix,
            _ => Self::Mod,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct StashModEntry {
    pub index: usize,
    pub kind: AffixKind,
    pub source: String,
    pub league: String,
    pub min_ilvl: u32,
    pub best_text: String,
    pub tiers: Vec<(u32, String)>,
    /// Exact `poe2.re` precomputed regex token (may include `$` / `^` anchors)
    pub compact_token: String,
    /// Human-readable literal mod phrase
    pub readable_token: String,
}

impl StashModEntry {
    /// Returns the highest tier roll text unlocked at or below `ilvl`.
    pub fn text_at_ilvl(&self, ilvl: u32) -> &str {
        self.tiers
            .iter()
            .rev()
            .find(|(lv, _)| *lv <= ilvl)
            .map(|(_, t)| t.as_str())
            .unwrap_or(&self.best_text)
    }

    /// True if this mod can appear in `league` (Core/Corrupted mods appear everywhere;
    /// league-specific mods match SC/HC/SSF variants of that league).
    pub fn is_available_in_league(&self, league: &str) -> bool {
        if self.league.is_empty() {
            return true;
        }
        let target = league.trim().to_ascii_lowercase();
        let req = self.league.trim().to_ascii_lowercase();
        if target.contains("conquerors") && req.contains("conquerors") {
            return true;
        }
        target.contains(&req)
    }

    pub fn is_league_specific(&self) -> bool {
        !self.league.is_empty()
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ItemCategory {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub mods: Vec<StashModEntry>,
}

struct LoadedCatalog {
    source: String,
    categories: Vec<ItemCategory>,
}

#[derive(Deserialize)]
struct RawMod {
    k: String,
    s: String,
    lg: String,
    min: u32,
    t: String,
    ts: Vec<(u32, String)>,
    c: String,
    r: String,
}

#[derive(Deserialize)]
struct RawCategory {
    id: String,
    name: String,
    kw: String,
    mods: Vec<RawMod>,
}

#[derive(Deserialize)]
struct RawCatalog {
    #[serde(default)]
    source: String,
    categories: Vec<RawCategory>,
}

fn loaded_catalog() -> &'static LoadedCatalog {
    static CATALOG: OnceLock<LoadedCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut json_str = String::new();
        ZlibDecoder::new(STASH_MODS_ZLIB)
            .read_to_string(&mut json_str)
            .expect("embedded stash_mods.zlib decompresses cleanly");
        let parsed: RawCatalog =
            serde_json::from_str(&json_str).expect("embedded stash_mods.zlib JSON is valid");
        let categories = parsed
            .categories
            .into_iter()
            .map(|rc| ItemCategory {
                id: rc.id,
                name: rc.name,
                keyword: rc.kw,
                mods: rc
                    .mods
                    .into_iter()
                    .enumerate()
                    .map(|(index, rm)| StashModEntry {
                        index,
                        kind: AffixKind::from_code(&rm.k),
                        source: rm.s,
                        league: rm.lg,
                        min_ilvl: rm.min,
                        best_text: rm.t,
                        tiers: rm.ts,
                        compact_token: rm.c,
                        readable_token: rm.r,
                    })
                    .collect(),
            })
            .collect();
        LoadedCatalog {
            source: if parsed.source.is_empty() {
                "poe2.re".to_string()
            } else {
                parsed.source
            },
            categories,
        }
    })
}

pub fn stash_catalog() -> &'static [ItemCategory] {
    &loaded_catalog().categories
}

pub fn stash_catalog_source() -> &'static str {
    &loaded_catalog().source
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    All,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegexStyle {
    Compact,
    Readable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RarityFilter {
    Any,
    Normal,
    Magic,
    Rare,
}

impl RarityFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::Normal => "Normal",
            Self::Magic => "Magic",
            Self::Rare => "Rare",
        }
    }

    fn poe2_clause(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Normal => Some("\"y: n\""),
            Self::Magic => Some("\"y: m\""),
            Self::Rare => Some("\"y: r\""),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorruptFilter {
    Any,
    Corrupted,
    Uncorrupted,
}

impl CorruptFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::Corrupted => "Corrupted",
            Self::Uncorrupted => "Uncorrupted",
        }
    }

    fn poe2_clause(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Corrupted => Some("corr"),
            Self::Uncorrupted => Some("!corr"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaystoneStatFilters {
    pub min_item_rarity: Option<u32>,
    pub min_monster_rarity: Option<u32>,
    pub min_monster_effectiveness: Option<u32>,
    pub min_pack_size: Option<u32>,
    pub min_waystone_drop: Option<u32>,
    pub min_tier: Option<u32>,
    pub max_tier: Option<u32>,
    pub min_revives: Option<u32>,
    pub max_revives: Option<u32>,
    pub delirious: bool,
    pub round10: bool,
}

pub struct StashRegexRequest<'a> {
    pub category: &'a ItemCategory,
    pub include_item_keyword: bool,
    pub min_ilvl: Option<u32>,
    pub rarity: RarityFilter,
    pub corrupted: CorruptFilter,
    pub waystone_stats: Option<&'a WaystoneStatFilters>,
    pub wanted: &'a [&'a StashModEntry],
    pub avoided: &'a [&'a StashModEntry],
    pub match_mode: MatchMode,
    pub style: RegexStyle,
}

#[derive(Debug, Clone)]
pub struct StashRegexResult {
    pub regex: String,
    pub char_count: usize,
    pub over_limit: bool,
}

fn escape_literal_regex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn digit_range_class(lo: u32, hi: u32) -> String {
    if lo == hi {
        lo.to_string()
    } else if lo + 1 == hi {
        format!("[{lo}{hi}]")
    } else {
        format!("[{lo}-{hi}]")
    }
}

/// Generates an exact regex matching integers in `min_val..=100` (for PoE2 `Item Level: N`).
pub fn ilvl_number_regex(min_val: u32) -> String {
    let n = min_val.clamp(1, 100);
    if n >= 100 {
        return "100".to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    let tens = n / 10;
    let ones = n % 10;

    if n < 10 {
        parts.push(digit_range_class(ones, 9));
        parts.push("[1-9]\\d".to_string());
        parts.push("100".to_string());
    } else {
        if ones > 0 {
            parts.push(format!("{tens}{}", digit_range_class(ones, 9)));
            let next_tens = tens + 1;
            if next_tens <= 9 {
                parts.push(format!("{}\\d", digit_range_class(next_tens, 9)));
            }
        } else {
            parts.push(format!("{}\\d", digit_range_class(tens, 9)));
        }
        parts.push("100".to_string());
    }

    if parts.len() == 1 {
        parts.remove(0)
    } else {
        format!("({})", parts.join("|"))
    }
}

/// Generates `poe2.re`'s compact regex matching any integer `>= min_val` (1..=999) before `%`
/// on Waystone header stat lines (e.g. `Item Rarity: +120%`, `Monster Pack Size: +45%`).
pub fn waystone_min_percent_regex(min_val: u32, round10: bool) -> String {
    let clamped = min_val.clamp(1, 999);
    let r = if round10 && clamped >= 10 {
        (clamped / 10) * 10
    } else {
        clamped
    };
    if r >= 100 {
        let h = r / 100;
        let t = (r / 10) % 10;
        let o = r % 10;
        if t == 0 && o == 0 {
            return if h == 9 {
                "9..".to_string()
            } else {
                format!("[{h}-9]..")
            };
        }
        let sub = if o == 0 {
            if t == 9 {
                format!("{h}9.")
            } else {
                format!("{h}[{t}-9].")
            }
        } else if t == 0 {
            format!("{h}(0[{o}-9]|[1-9].)")
        } else if t == 9 && o == 9 {
            format!("{h}99")
        } else if t == 9 {
            format!("{h}9[{o}-9]")
        } else {
            format!("{h}({t}[{o}-9]|[{}-9].)", t + 1)
        };
        if h == 9 {
            sub
        } else {
            format!("({sub}|[{}-9]..)", h + 1)
        }
    } else if r >= 10 {
        let t = r / 10;
        let o = r % 10;
        if o == 0 {
            if t == 9 {
                "(9.|\\d..)".to_string()
            } else if t == 8 {
                "([89].|\\d..)".to_string()
            } else {
                format!("([{t}-9].|\\d..)")
            }
        } else if t == 9 {
            format!("(9[{o}-9]|\\d..)")
        } else if t == 8 {
            format!("(8[{o}-9]|9.|\\d..)")
        } else {
            format!("({t}[{o}-9]|[{}-9].|\\d..)", t + 1)
        }
    } else if r == 9 {
        "(9|\\d..?)".to_string()
    } else {
        format!("([{r}-9]|\\d..?)")
    }
}

/// Generates `poe2.re`'s exact Waystone Tier regex (`Waystone (Tier N)`, tiers 1..=16).
pub fn waystone_tier_regex(min_tier: Option<u32>, max_tier: Option<u32>) -> Option<String> {
    if min_tier.is_none() && max_tier.is_none() {
        return None;
    }
    let lo = min_tier.unwrap_or(1).clamp(1, 16);
    let hi = max_tier.unwrap_or(16).clamp(1, 16);
    if lo > hi || (lo == 1 && hi == 16) {
        return None;
    }
    let single: Vec<u32> = (lo..=hi.min(9)).collect();
    let double: Vec<u32> = (lo.max(10)..=hi).collect();

    let single_s = match single.len() {
        0 => String::new(),
        1 => format!("{}", single[0]),
        2 => format!("[{}{}]", single[0], single[1]),
        _ => format!("[{}-{}]", single[0], single[single.len() - 1]),
    };
    let double_s = match double.len() {
        0 => String::new(),
        1 => format!("{}", double[0]),
        _ => {
            let digits: String = double.iter().map(|d| (d % 10).to_string()).collect();
            if double.len() > 2 {
                format!("1[{}-{}]", double[0] % 10, double[double.len() - 1] % 10)
            } else {
                format!("1[{digits}]")
            }
        }
    };

    let mut parts = Vec::new();
    if !single_s.is_empty() {
        parts.push(format!("{single_s}\\)"));
    }
    if !double_s.is_empty() {
        parts.push(format!("{double_s}\\)"));
    }
    if parts.is_empty() {
        None
    } else if parts.len() == 1 {
        Some(format!("\"er {}\"", parts[0]))
    } else {
        Some(format!("\"er ({})\"", parts.join("|")))
    }
}

/// Generates `poe2.re`'s exact Waystone Revives Available regex (`Revives Available: N`, 0..=6).
pub fn waystone_revives_regex(min_rev: Option<u32>, max_rev: Option<u32>) -> Option<String> {
    if min_rev.is_none() && max_rev.is_none() {
        return None;
    }
    let lo = min_rev.unwrap_or(0).min(6);
    let hi = max_rev.unwrap_or(6).min(6);
    if lo > hi || (lo == 0 && hi == 6) {
        return None;
    }
    let range_s = if lo == hi {
        format!("{lo}")
    } else if lo + 1 == hi {
        format!("[{lo}{hi}]")
    } else {
        format!("[{lo}-{hi}]")
    };
    Some(format!("\"le: {range_s}\""))
}

pub fn generate_stash_regex(req: &StashRegexRequest<'_>) -> StashRegexResult {
    let compact = req.style == RegexStyle::Compact;
    let mut clauses: Vec<String> = Vec::new();

    if let Some(r) = req.rarity.poe2_clause() {
        clauses.push(r.to_string());
    }

    if req.include_item_keyword && !req.category.keyword.is_empty() {
        let kw = escape_literal_regex(&req.category.keyword);
        if kw.contains(' ') || !compact {
            clauses.push(format!("\"{kw}\""));
        } else {
            clauses.push(kw);
        }
    }

    if let Some(ilvl) = req.min_ilvl {
        if ilvl > 1 {
            let num_re = ilvl_number_regex(ilvl);
            let label = if compact { "l: " } else { "item level: " };
            clauses.push(format!("\"{label}{num_re}\""));
        }
    }

    // Waystone final header stats (match regardless of specific mods)
    if let Some(ws) = req.waystone_stats {
        if let Some(t_re) = waystone_tier_regex(ws.min_tier, ws.max_tier) {
            clauses.push(t_re);
        }
        if let Some(r_re) = waystone_revives_regex(ws.min_revives, ws.max_revives) {
            clauses.push(r_re);
        }
        let stat_fields: &[(Option<u32>, &str, &str)] = &[
            (ws.min_item_rarity, "m rar.*", "item rarity: .*"),
            (ws.min_waystone_drop, "p c.*", "waystone drop chance: .*"),
            (
                ws.min_monster_effectiveness,
                "r ef.*",
                "monster effectiveness: .*",
            ),
            (ws.min_monster_rarity, "r rar.*", "monster rarity: .*"),
            (ws.min_pack_size, "k s.*", "pack size: .*"),
        ];
        for &(val_opt, compact_pref, readable_pref) in stat_fields {
            if let Some(v) = val_opt {
                if v > 0 {
                    let num_re = waystone_min_percent_regex(v, ws.round10);
                    let pref = if compact { compact_pref } else { readable_pref };
                    clauses.push(format!("\"{pref}{num_re}%\""));
                }
            }
        }
        if ws.delirious {
            clauses.push(if compact {
                "delir".to_string()
            } else {
                "delirious".to_string()
            });
        }
    }

    // Wanted mods (`poe2.re` compact tokens are already valid regexes — keep anchors intact!)
    let mut seen_want = HashSet::new();
    let mut want_tokens: Vec<String> = Vec::new();
    for m in req.wanted {
        let tok = if compact {
            m.compact_token.trim().to_string()
        } else {
            escape_literal_regex(m.readable_token.trim())
        };
        if !tok.is_empty() && seen_want.insert(tok.clone()) {
            want_tokens.push(tok);
        }
    }
    if !want_tokens.is_empty() {
        match req.match_mode {
            MatchMode::All => {
                for tok in want_tokens {
                    clauses.push(format!("\"{tok}\""));
                }
            }
            MatchMode::Any => {
                clauses.push(format!("\"{}\"", want_tokens.join("|")));
            }
        }
    }

    // Avoided mods: PoE2 / `poe2.re` format puts `!` INSIDE the quotes: `"!mod1|mod2"`
    let mut seen_avoid = HashSet::new();
    let mut avoid_tokens: Vec<String> = Vec::new();
    for m in req.avoided {
        let tok = if compact {
            m.compact_token.trim().to_string()
        } else {
            escape_literal_regex(m.readable_token.trim())
        };
        if !tok.is_empty() && seen_avoid.insert(tok.clone()) {
            avoid_tokens.push(tok);
        }
    }
    if !avoid_tokens.is_empty() {
        clauses.push(format!("\"!{}\"", avoid_tokens.join("|")));
    }

    if let Some(c) = req.corrupted.poe2_clause() {
        clauses.push(c.to_string());
    }

    let regex = clauses.join(" ");
    let char_count = regex.chars().count();
    StashRegexResult {
        regex,
        char_count,
        over_limit: char_count > STASH_REGEX_MAX_CHARS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;

    #[test]
    fn test_poe2re_catalog_loads_all_36_categories_and_league_filters() {
        assert!(
            stash_catalog_source().starts_with("poe2.re"),
            "catalog must be sourced from poe2.re, got {}",
            stash_catalog_source()
        );
        let cat = stash_catalog();
        assert_eq!(cat.len(), 36);
        for id in [
            "waystone",
            "tablet",
            "relic",
            "gloves",
            "boots",
            "helmet",
            "body_armour",
            "ring",
            "amulet",
            "belt",
            "jewel",
            "1h_sword",
            "2h_sword",
            "quarterstaff",
        ] {
            let c = cat
                .iter()
                .find(|x| x.id == id)
                .unwrap_or_else(|| panic!("missing category {id}"));
            assert!(!c.mods.is_empty(), "category {id} has no mods");
        }

        // Verify Waystones include Shocked/Ignited/Chilled Ground, Temporal Chains, Projectiles, AoE, and Desecrated mods
        let ws = cat.iter().find(|x| x.id == "waystone").unwrap();
        assert!(ws.mods.len() >= 50, "expected >= 50 waystone mods, got {}", ws.mods.len());
        for needle in [
            "shocked ground",
            "ignited ground",
            "chilled ground",
            "temporal chains",
            "additional projectiles",
            "area of effect",
            "mana siphoning ground",
            "overrun by the abyssal",
            "delirious",
        ] {
            assert!(
                ws.mods
                    .iter()
                    .any(|m| m.best_text.to_ascii_lowercase().contains(needle)),
                "waystones missing expected mod '{needle}'"
            );
        }

        // Verify league filtering separates Conquerors of Wraeclast vs Standard
        let boots = cat.iter().find(|x| x.id == "boots").unwrap();
        let conq_cnt = boots
            .mods
            .iter()
            .filter(|m| m.is_available_in_league("Conquerors of Wraeclast"))
            .count();
        let std_cnt = boots
            .mods
            .iter()
            .filter(|m| m.is_available_in_league("Standard"))
            .count();
        assert!(conq_cnt > std_cnt, "Conquerors league should include league-exclusive mods");

        // Verify item-level tier lookup works dynamically on Boots Movement Speed
        let ms = boots
            .mods
            .iter()
            .find(|m| m.best_text.to_ascii_lowercase().contains("movement speed") && m.source == "Core")
            .expect("Boots Movement Speed mod exists");
        assert!(ms.text_at_ilvl(82).contains("35%"), "ilvl 82 boots should show 35% MS, got {}", ms.text_at_ilvl(82));
        assert!(!ms.text_at_ilvl(20).contains("35%"), "ilvl 20 boots should NOT show 35% MS, got {}", ms.text_at_ilvl(20));
    }

    #[test]
    fn test_ilvl_number_regex_exact_for_all_thresholds() {
        for thresh in [1, 5, 9, 10, 15, 50, 68, 75, 80, 82, 84, 89, 90, 95, 99, 100] {
            let pat = format!(r"^Item Level: {}$", ilvl_number_regex(thresh));
            let re = Regex::new(&pat).unwrap_or_else(|e| panic!("invalid regex {pat}: {e}"));
            for lvl in 1..=100 {
                let sample = format!("Item Level: {lvl}");
                assert_eq!(
                    re.is_match(&sample),
                    lvl >= thresh,
                    "thresh={thresh}, lvl={lvl}, pat={pat}"
                );
            }
        }
    }

    #[test]
    fn test_poe2re_syntax_anchors_bang_inside_quotes_rarity_and_corrupted() {
        let cat = stash_catalog();
        let ws = cat.iter().find(|x| x.id == "waystone").unwrap();
        let want1 = ws
            .mods
            .iter()
            .find(|m| m.compact_token.contains('$'))
            .expect("poe2.re waystone mod with $ anchor");
        let avoid1 = &ws.mods[2];
        let avoid2 = &ws.mods[3];

        let compact_res = generate_stash_regex(&StashRegexRequest {
            category: ws,
            include_item_keyword: true,
            min_ilvl: Some(80),
            rarity: RarityFilter::Rare,
            corrupted: CorruptFilter::Uncorrupted,
            waystone_stats: None,
            wanted: &[want1],
            avoided: &[avoid1, avoid2],
            match_mode: MatchMode::All,
            style: RegexStyle::Compact,
        });
        let readable_res = generate_stash_regex(&StashRegexRequest {
            category: ws,
            include_item_keyword: true,
            min_ilvl: Some(80),
            rarity: RarityFilter::Rare,
            corrupted: CorruptFilter::Uncorrupted,
            waystone_stats: None,
            wanted: &[want1],
            avoided: &[avoid1, avoid2],
            match_mode: MatchMode::All,
            style: RegexStyle::Readable,
        });

        assert!(
            compact_res.char_count < readable_res.char_count,
            "compact ({}) should be shorter than readable ({})",
            compact_res.regex,
            readable_res.regex
        );
        // Preserves poe2.re `$` anchor unescaped
        assert!(
            compact_res.regex.contains(&format!("\"{}\"", want1.compact_token)),
            "expected unescaped poe2.re anchor token in {}",
            compact_res.regex
        );
        // PoE2 negation syntax puts `!` INSIDE quotes: `"!a|b"`
        assert!(
            compact_res.regex.contains("\"!"),
            "expected poe2.re `\"!...\"` negation syntax in {}",
            compact_res.regex
        );
        assert!(compact_res.regex.contains("\"y: r\""));
        assert!(compact_res.regex.ends_with("!corr"));
        assert!(readable_res.regex.contains("\"item level: ([89]\\d|100)\""));
        assert!(!compact_res.over_limit);
    }

    #[test]
    fn test_waystone_final_stat_regexes_exact_across_ranges() {
        // Exhaustively verify waystone_min_percent_regex against real PoE2 tooltip header lines
        for thresh in [1, 5, 9, 10, 15, 40, 55, 80, 89, 90, 99, 100, 105, 120, 199, 250, 900, 999] {
            let pat = format!("(?i)m rar.*{}%", waystone_min_percent_regex(thresh, false));
            let re = Regex::new(&pat).unwrap_or_else(|e| panic!("invalid regex {pat}: {e}"));
            for v in [0u32, 1, 4, 5, 8, 9, 10, 14, 15, 39, 40, 54, 55, 79, 80, 88, 89, 90, 98, 99, 100, 104, 105, 119, 120, 198, 199, 249, 250, 899, 900, 998, 999] {
                let line = format!("Item Rarity: +{v}%");
                assert_eq!(
                    re.is_match(&line),
                    v >= thresh,
                    "thresh={thresh}, v={v}, pat={pat}"
                );
            }
        }

        // Verify Tier regex across all 1..=16 tiers
        let t_clause = waystone_tier_regex(Some(14), Some(16)).unwrap();
        assert_eq!(t_clause, "\"er 1[4-6]\\)\"");
        let t_re = Regex::new(&format!("(?i){}", t_clause.trim_matches('"'))).unwrap();
        for tier in 1..=16 {
            let line = format!("Waystone (Tier {tier})");
            assert_eq!(t_re.is_match(&line), (14..=16).contains(&tier), "tier={tier}");
        }

        // Verify cross-10 Tier regex (e.g. 8..=12)
        let t_cross = waystone_tier_regex(Some(8), Some(12)).unwrap();
        let tc_re = Regex::new(&format!("(?i){}", t_cross.trim_matches('"'))).unwrap();
        for tier in 1..=16 {
            let line = format!("Waystone (Tier {tier})");
            assert_eq!(tc_re.is_match(&line), (8..=12).contains(&tier), "tier={tier}, pat={t_cross}");
        }

        // Verify Revives regex (0..=0 finds 6+ mod waystones)
        let rev0 = waystone_revives_regex(Some(0), Some(0)).unwrap();
        assert_eq!(rev0, "\"le: 0\"");

        // Verify full generate_stash_regex works with ONLY final Waystone stats (zero mods selected!)
        let cat = stash_catalog();
        let ws = cat.iter().find(|x| x.id == "waystone").unwrap();
        let stats = WaystoneStatFilters {
            min_item_rarity: Some(85),
            min_monster_rarity: Some(50),
            min_monster_effectiveness: Some(40),
            min_pack_size: Some(30),
            min_waystone_drop: Some(120),
            min_tier: Some(15),
            max_tier: Some(16),
            min_revives: Some(0),
            max_revives: Some(0),
            delirious: true,
            round10: true,
        };
        let res = generate_stash_regex(&StashRegexRequest {
            category: ws,
            include_item_keyword: false,
            min_ilvl: None,
            rarity: RarityFilter::Rare,
            corrupted: CorruptFilter::Any,
            waystone_stats: Some(&stats),
            wanted: &[],
            avoided: &[],
            match_mode: MatchMode::All,
            style: RegexStyle::Compact,
        });
        assert!(res.regex.contains("\"y: r\""));
        assert!(res.regex.contains("\"er 1[56]\\)\""));
        assert!(res.regex.contains("\"le: 0\""));
        assert!(res.regex.contains("\"m rar.*([89].|\\d..)%\""));
        assert!(res.regex.contains("\"r rar.*([5-9].|\\d..)%\""));
        assert!(res.regex.contains("\"r ef.*([4-9].|\\d..)%\""));
        assert!(res.regex.contains("\"k s.*([3-9].|\\d..)%\""));
        assert!(res.regex.contains("\"p c.*(1[2-9].|[2-9]..)%\""));
        assert!(res.regex.contains("delir"));
        assert!(!res.over_limit, "waystone stat regex exceeded 250 chars: {}", res.regex);
    }
}
