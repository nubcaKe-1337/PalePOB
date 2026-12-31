//! Core engine for Pale Sovereign's Demand compatibility & PoE2 Trade2 URL generation.
//!
//! Zero-overhead embedded data (`affinities_data.json` + lazy `mod_tags_data.json`),
//! sub-millisecond `roxmltree` XML parsing, and exact parity with PoB2's `CalcSetup.lua`
//! and PoE2's stateless `base64url(gzip(query_json))` Trade2 URL format.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::OnceLock;
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE as B64_URL};
use base64::Engine;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use flate2::write::GzEncoder;
use flate2::Compression;
use regex::Regex;
use serde::{Deserialize, Serialize};

pub const APP_VERSION: &str = "1.3";
pub const USER_AGENT: &str =
    "PalePOB/1.3 (+https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2)";
pub const DEFAULT_LEAGUE: &str = "Conquerors of Wraeclast";
pub const DEFAULT_STATUS: &str = "securable";

pub const LEAGUES: &[&str] = &[
    "Conquerors of Wraeclast",
    "HC Conquerors of Wraeclast",
    "SSF Conquerors of Wraeclast",
    "HC SSF Conquerors of Wraeclast",
    "Standard",
    "Hardcore",
];
pub const STATUSES: &[&str] = &["securable", "available", "online", "any"];

pub const SUPPORTED_SITE_LABELS: &str =
    "pobb.in, Maxroll, poe.ninja (pob/profile/builds), poe2db.tw, Pastebin, Rentry, PoB Code";

const AFFINITIES_JSON: &str = include_str!("../../affinities_data.json");
const MOD_TAGS_JSON: &str = include_str!("../../mod_tags_data.json");

const BASE_GEAR_SLOTS: &[&str] = &[
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Ring 3",
    "Belt",
];

pub const WIKI_TAG_ORDER: &[(&str, &str)] = &[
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
];

pub fn tag_display(tag: &str) -> &str {
    for &(k, v) in WIKI_TAG_ORDER {
        if k == tag {
            return v;
        }
    }
    tag
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tier {
    Lesser,
    Moderate,
    Greater,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Lesser, Tier::Moderate, Tier::Greater];

    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "lesser" => Some(Self::Lesser),
            "moderate" => Some(Self::Moderate),
            "greater" => Some(Self::Greater),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lesser => "Lesser",
            Self::Moderate => "Moderate",
            Self::Greater => "Greater",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Lesser => "L(3)",
            Self::Moderate => "M(5)",
            Self::Greater => "G(7)",
        }
    }

    pub fn cap(self) -> usize {
        match self {
            Self::Lesser => 3,
            Self::Moderate => 5,
            Self::Greater => 7,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct RawAffinityEntry {
    tier: String,
    name: String,
    tag: String,
    bonuses: Vec<String>,
    trade_id: Option<String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct AffinityEntry {
    pub key: String,
    pub tier: Tier,
    pub name: String,
    pub tag: String,
    pub bonuses: Vec<String>,
    pub trade_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModTagLookup {
    pub uniques: HashMap<String, HashMap<String, Vec<String>>>,
    pub mods: HashMap<String, Vec<String>>,
}

impl ModTagLookup {
    pub fn resolve(&self, item_name: &str, rarity: &str, mod_line: &str) -> &[String] {
        let nl = normalize_mod_line(mod_line);
        if nl.is_empty() {
            return &[];
        }
        if rarity == "UNIQUE" || rarity == "RELIC" {
            if let Some(u) = self.uniques.get(&item_name.to_ascii_lowercase()) {
                if let Some(tags) = u.get(&nl) {
                    return tags.as_slice();
                }
            }
        }
        self.mods.get(&nl).map(Vec::as_slice).unwrap_or(&[])
    }
}

pub fn affinity_catalog() -> &'static HashMap<String, AffinityEntry> {
    static CATALOG: OnceLock<HashMap<String, AffinityEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let raw: HashMap<String, RawAffinityEntry> =
            serde_json::from_str(AFFINITIES_JSON).expect("embedded affinities_data.json is valid");
        raw.into_iter()
            .filter_map(|(k, v)| {
                let tier = Tier::from_str(&v.tier)?;
                Some((
                    k.clone(),
                    AffinityEntry {
                        key: k,
                        tier,
                        name: v.name,
                        tag: v.tag,
                        bonuses: v.bonuses,
                        trade_id: v.trade_id,
                    },
                ))
            })
            .collect()
    })
}

pub fn mod_tag_lookup() -> &'static ModTagLookup {
    static LOOKUP: OnceLock<ModTagLookup> = OnceLock::new();
    LOOKUP.get_or_init(|| {
        serde_json::from_str(MOD_TAGS_JSON).expect("embedded mod_tags_data.json is valid")
    })
}

/// Tag -> [(Affinity Name, Vec<Tier>)] sorted cleanly for display.
pub fn catalog_by_tag() -> &'static HashMap<String, Vec<(String, Vec<Tier>)>> {
    static BY_TAG: OnceLock<HashMap<String, Vec<(String, Vec<Tier>)>>> = OnceLock::new();
    BY_TAG.get_or_init(|| {
        let mut grouped: HashMap<String, BTreeMap<String, BTreeSet<Tier>>> = HashMap::new();
        for entry in affinity_catalog().values() {
            grouped
                .entry(entry.tag.clone())
                .or_default()
                .entry(entry.name.clone())
                .or_default()
                .insert(entry.tier);
        }
        grouped
            .into_iter()
            .map(|(tag, affs)| {
                let mut list: Vec<(String, Vec<Tier>)> = affs
                    .into_iter()
                    .map(|(name, tiers)| (name, tiers.into_iter().collect()))
                    .collect();
                list.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
                (tag, list)
            })
            .collect()
    })
}

// ---------------------------------------------------------------------------
// 1. Share-Link Resolvers & PoB Code Decoding
// ---------------------------------------------------------------------------

struct CompiledSite {
    id: &'static str,
    label: &'static str,
    re_match: Regex,
    re_extract: Regex,
    template: &'static str,
}

fn build_sites() -> &'static [CompiledSite] {
    static SITES: OnceLock<Vec<CompiledSite>> = OnceLock::new();
    SITES.get_or_init(|| {
        let defs: &[(&str, &str, &str, &str, &str)] = &[
            (
                "Maxroll",
                "Maxroll",
                r"(?i)^https?://(?:www\.)?maxroll\.gg/poe2/pob/.+",
                r"(?i)maxroll\.gg/poe2/pob/(.+?)\s*$",
                "https://maxroll.gg/poe2/api/pob/{0}",
            ),
            (
                "POBBin",
                "pobb.in",
                r"(?i)^(?:https?://(?:www\.)?pobb\.in/.+|pob2?://pobbin/.+)",
                r"(?i)(?:pobb\.in|pob2?://pobbin)/(.+?)\s*$",
                "https://pobb.in/pob/{0}",
            ),
            (
                "PoeNinjaProfile",
                "poe.ninja (profile)",
                r"(?i)^https?://(?:www\.)?poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/profile/[^/]+/[^/]+/character/[^/?#]+",
                r"(?i)poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/profile/([^/]+)/([^/]+)/character/([^/?#]+)",
                "https://poe.ninja/poe2/pob/raw/profile/code/{0}/{1}/{2}",
            ),
            (
                "PoeNinjaBuilds",
                "poe.ninja (builds)",
                r"(?i)^https?://(?:www\.)?poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/builds/[^/]+/character/[^/]+/[^/?#]+",
                r"(?i)poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/builds/([^/]+)/character/([^/]+)/([^/?#]+)",
                "https://poe.ninja/poe2/pob/raw/profile/code/{1}/{0}/{2}",
            ),
            (
                "PoeNinja",
                "poe.ninja",
                r"(?i)^(?:https?://(?:www\.)?poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?(?:poe2/)?pob/.+|pob2?://poeninja/.+)",
                r"(?i)(?:poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?(?:poe2/)?pob/(?:raw/)?|pob2?://poeninja/)(.+?)\s*$",
                "https://poe.ninja/poe2/pob/raw/{0}",
            ),
            (
                "PoE2DB",
                "poe2db.tw",
                r"(?i)^https?://(?:www\.)?poe2db\.tw/pob/.+",
                r"(?i)poe2db\.tw/pob/(.+?)(?:/raw)?\s*$",
                "https://poe2db.tw/pob/{0}/raw",
            ),
            (
                "pastebin",
                "Pastebin.com",
                r"(?i)^https?://(?:www\.)?pastebin\.com/(?:raw/)?\w+",
                r"(?i)pastebin\.com/(?:raw/)?(\w+)\s*$",
                "https://pastebin.com/raw/{0}",
            ),
            (
                "pastebinProxy",
                "PastebinP.com",
                r"(?i)^https?://(?:www\.)?pastebinp\.com/(?:raw/)?\w+",
                r"(?i)pastebinp\.com/(?:raw/)?(\w+)\s*$",
                "https://pastebinp.com/raw/{0}",
            ),
            (
                "rentry",
                "Rentry.co",
                r"(?i)^https?://(?:www\.)?rentry\.co/(?:paste/)?\w+",
                r"(?i)rentry\.co/(?:paste/)?(\w+)(?:/raw)?\s*$",
                "https://rentry.co/paste/{0}/raw",
            ),
        ];
        defs.iter()
            .map(|&(id, label, m, e, t)| CompiledSite {
                id,
                label,
                re_match: Regex::new(m).unwrap(),
                re_extract: Regex::new(e).unwrap(),
                template: t,
            })
            .collect()
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn extract_character_name_from_url(url: &str) -> Option<String> {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    let pats = PATTERNS.get_or_init(|| {
        [
            r"(?i)poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/profile/[^/]+/[^/]+/character/([^/?#]+)",
            r"(?i)poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?poe2/builds/[^/]+/character/[^/]+/([^/?#]+)",
            r"(?i)(?:poe2?\.ninja/(?:[a-z]{2}(?:-[a-z]{2})?/)?(?:poe2/)?pob/raw/|pob2?://poeninja/)profile/code/[^/]+/[^/]+/([^/?#]+)",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });

    let cleaned = url.trim().split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    for re in pats {
        if let Some(caps) = re.captures(cleaned) {
            if let Some(m) = caps.get(1) {
                let decoded = percent_decode(m.as_str()).trim().to_string();
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
        }
    }
    None
}

pub fn resolve_download_url(url: &str) -> Result<(&'static str, String), String> {
    let trimmed = url.trim();
    let cleaned = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches('/');

    for site in build_sites() {
        if site.re_match.is_match(cleaned) {
            let caps = site
                .re_extract
                .captures(cleaned)
                .ok_or_else(|| format!("Could not extract build ID from '{}' for {}", url, site.label))?;
            let mut out = site.template.to_string();
            for i in 1..caps.len() {
                let mut val = caps.get(i).map(|m| m.as_str()).unwrap_or("").trim_matches('/');
                if site.id == "POBBin" && i == 1 {
                    if let Some(rest) = val.strip_prefix("pob/") {
                        val = rest;
                    }
                    if let Some(rest) = val.strip_suffix("/raw") {
                        val = rest;
                    }
                }
                out = out.replace(&format!("{{{}}}", i - 1), val);
            }
            return Ok((site.label, out));
        }
    }
    Err(format!(
        "Unsupported build URL: '{}'\nSupported sites: {}",
        url, SUPPORTED_SITE_LABELS
    ))
}

pub fn looks_like_url(text: &str) -> bool {
    let low = text.trim().to_ascii_lowercase();
    low.starts_with("http://")
        || low.starts_with("https://")
        || low.starts_with("pob://")
        || low.starts_with("pob2://")
}

pub fn looks_like_pob_code(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 60
        && compact
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'/' | b'-' | b'='))
}

pub fn decode_pob_code(code: &str) -> Result<String, String> {
    let trimmed = code.trim();
    if trimmed.starts_with('<') {
        return Ok(trimmed.to_string());
    }
    let mut normalized: String = trimmed
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    while normalized.len() % 4 != 0 {
        normalized.push('=');
    }
    let raw = B64_STD
        .decode(normalized.as_bytes())
        .map_err(|e| format!("Invalid base64 in PoB build code: {e}"))?;

    // Try standard zlib first, then raw deflate, then gzip
    let mut out = String::new();
    if ZlibDecoder::new(raw.as_slice()).read_to_string(&mut out).is_ok() && !out.is_empty() {
        return Ok(out);
    }
    out.clear();
    if DeflateDecoder::new(raw.as_slice()).read_to_string(&mut out).is_ok() && !out.is_empty() {
        return Ok(out);
    }
    out.clear();
    if GzDecoder::new(raw.as_slice()).read_to_string(&mut out).is_ok() && !out.is_empty() {
        return Ok(out);
    }
    Err("Could not decompress PoB build code (invalid zlib/deflate stream).".to_string())
}

pub fn fetch_build_source(source: &str) -> Result<(String, String), String> {
    let stripped = source.trim().trim_matches('"').trim_matches('\'');
    if stripped.is_empty() {
        return Err("Empty build source.".to_string());
    }
    if stripped.starts_with('<') {
        return Ok((stripped.to_string(), "raw-xml".to_string()));
    }
    if looks_like_url(stripped) {
        let (site_label, download_url) = resolve_download_url(stripped)?;
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(USER_AGENT)
            .build()
            .new_agent();

        let body = agent
            .get(&download_url)
            .call()
            .map_err(|e| format!("{site_label} request failed ({download_url}): {e}"))?
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("Failed reading response from {site_label}: {e}"))?;

        let payload = body.trim();
        if payload.is_empty() {
            return Err(format!("{site_label} returned an empty response for {download_url}"));
        }
        let xml = if payload.starts_with('<') {
            payload.to_string()
        } else {
            decode_pob_code(payload)?
        };
        let label = stripped
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("www.")
            .trim_end_matches('/')
            .to_string();
        return Ok((xml, label));
    }
    if looks_like_pob_code(stripped) {
        let xml = decode_pob_code(stripped)?;
        return Ok((xml, "pasted-pob-code".to_string()));
    }
    Err(format!(
        "Could not recognise input as a supported share link or PoB build code.\nSupported sites: {}",
        SUPPORTED_SITE_LABELS
    ))
}

// ---------------------------------------------------------------------------
// 2. PoB2 Item Parsing & Affinity Tag Analysis
// ---------------------------------------------------------------------------

fn brace_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{([a-zA-Z]*):?([^}]*)\}").unwrap())
}

fn num_range_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\(\s*[+-]?\d+(?:\.\d+)?\s*-\s*[+-]?\d+(?:\.\d+)?\s*\)").unwrap())
}

fn num_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\d+(?:\.\d+)?").unwrap())
}

fn grant_affinity_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)grants\s+((?:lesser|moderate|greater)\s+.+?\s+affinity)\s*$").unwrap()
    })
}

pub fn normalize_mod_line(line: &str) -> String {
    let stripped = brace_re().replace_all(line, "");
    let low = stripped.trim().to_ascii_lowercase();
    let r1 = num_range_re().replace_all(&low, "#");
    let r2 = num_re().replace_all(&r1, "#");
    r2.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_variant_spec(spec: &str) -> HashSet<u32> {
    let mut out = HashSet::new();
    for part in spec.split(',') {
        let p = part.trim();
        if let Some((lo_s, hi_s)) = p.split_once('-') {
            if let (Ok(lo), Ok(hi)) = (lo_s.trim().parse::<u32>(), hi_s.trim().parse::<u32>()) {
                for n in lo..=hi {
                    out.insert(n);
                }
            }
        } else if let Ok(n) = p.parse::<u32>() {
            out.insert(n);
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct ParsedItem {
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub tags: HashSet<String>,
    pub has_inline_tags: bool,
    pub granted_affinities: Vec<String>,
}

pub fn parse_item_text(raw_text: &str, use_db_fallback: bool) -> ParsedItem {
    let lines: Vec<&str> = raw_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    let mut rarity = "NORMAL".to_string();
    let mut name = "Unknown".to_string();
    let mut base_type = String::new();
    let mut selected_variant: Option<u32> = None;
    let mut implicits_idx: Option<usize> = None;
    let mut implicits_count: usize = 0;

    for (idx, &line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix("Rarity:") {
            rarity = rest.trim().to_ascii_uppercase();
            if let Some(&n) = lines.get(idx + 1) {
                name = n.to_string();
            }
            if matches!(rarity.as_str(), "RARE" | "UNIQUE" | "RELIC") {
                if let Some(&bt) = lines.get(idx + 2) {
                    if !bt.contains(':') {
                        base_type = bt.to_string();
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("Selected Variant:") {
            selected_variant = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("Implicits:") {
            implicits_count = rest.trim().parse::<usize>().unwrap_or(0);
            implicits_idx = Some(idx);
            break;
        }
    }

    let mod_lines = match implicits_idx {
        Some(idx) => &lines[(idx + 1).min(lines.len())..],
        None => &lines[3.min(lines.len())..],
    };

    let mut tags = HashSet::new();
    let mut has_inline_tags = false;
    let mut granted_affinities = Vec::new();
    let bre = brace_re();
    let gare = grant_affinity_re();

    for (offset, &raw_line) in mod_lines.iter().enumerate() {
        if matches!(
            raw_line,
            "Corrupted" | "Mirrored" | "Unidentified" | "Split" | "Feral"
        ) {
            continue;
        }
        let is_implicit_section = implicits_idx.is_some() && offset < implicits_count;

        let mut line_tags: Vec<String> = Vec::new();
        let mut is_enchant_or_rune = false;
        let mut variant_list: Option<HashSet<u32>> = None;

        for cap in bre.captures_iter(raw_line) {
            let k = cap.get(1).map(|m| m.as_str()).unwrap_or("").to_ascii_lowercase();
            let val = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            match k.as_str() {
                "tags" => {
                    has_inline_tags = true;
                    for tok in val.split(|c: char| !(c.is_ascii_alphabetic() || c == '_')) {
                        if !tok.is_empty() {
                            line_tags.push(tok.to_ascii_lowercase());
                        }
                    }
                }
                "enchant" | "rune" | "scourge" | "crucible" => {
                    is_enchant_or_rune = true;
                }
                "variant" => {
                    variant_list = Some(parse_variant_spec(val));
                }
                _ => {}
            }
        }

        if let (Some(vlist), Some(sel)) = (&variant_list, selected_variant) {
            if !vlist.contains(&sel) {
                continue;
            }
        }

        let clean_line = bre.replace_all(raw_line, "");
        if let Some(cap) = gare.captures(clean_line.trim()) {
            if let Some(m) = cap.get(1) {
                granted_affinities.push(m.as_str().to_ascii_lowercase());
            }
        }

        if (is_implicit_section && is_enchant_or_rune) || is_enchant_or_rune {
            continue;
        }

        if line_tags.is_empty() && use_db_fallback {
            for t in mod_tag_lookup().resolve(&name, &rarity, raw_line) {
                line_tags.push(t.clone());
            }
        }

        for t in line_tags {
            tags.insert(t);
        }
    }

    ParsedItem {
        name,
        base_type,
        rarity,
        tags,
        has_inline_tags,
        granted_affinities,
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct EquippedSlot {
    pub slot: String,
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub tags: HashSet<String>,
    pub has_inline_tags: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct CompatibilityReport {
    pub label: String,
    pub character_name: Option<String>,
    pub level: Option<u32>,
    pub class_name: String,
    pub ascendancy: String,
    pub weapon_set: u8,
    pub active_slots: Vec<EquippedSlot>,
    pub tag_to_slots: HashMap<String, Vec<EquippedSlot>>,
    pub equipped_pale_sovereign_slot: Option<String>,
    pub equipped_pale_sovereign_affinities: Vec<String>,
    pub inferred_count: usize,
}

pub fn analyze_xml(
    xml_text: &str,
    label: &str,
    weapon_set_override: Option<u8>,
) -> Result<CompatibilityReport, String> {
    let doc = roxmltree::Document::parse(xml_text)
        .map_err(|e| format!("Invalid PoB XML in {label}: {e}"))?;
    let root = doc.root_element();

    let build_el = root
        .children()
        .find(|n| n.has_tag_name("Build"))
        .ok_or_else(|| format!("No <Build> element found in {label}"))?;

    let level = build_el.attribute("level").and_then(|s| s.parse::<u32>().ok());
    let class_name = build_el
        .attribute("className")
        .unwrap_or("Unknown")
        .to_string();
    let ascendancy = match build_el.attribute("ascendClassName") {
        Some("None") | None => String::new(),
        Some(a) => a.to_string(),
    };

    let import_el = root.children().find(|n| n.has_tag_name("Import"));
    let character_name = extract_character_name_from_url(label)
        .or_else(|| {
            build_el
                .attribute("characterName")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            import_el
                .and_then(|el| el.attribute("lastCharacterName"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            import_el
                .and_then(|el| el.attribute("importLink"))
                .and_then(extract_character_name_from_url)
        });

    let items_el = root
        .children()
        .find(|n| n.has_tag_name("Items"))
        .ok_or_else(|| format!("No <Items> section found in {label}"))?;

    let active_set_id = items_el.attribute("activeItemSet").unwrap_or("1");
    let mut use_ws2 = items_el
        .attribute("useSecondWeaponSet")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let item_sets: Vec<_> = items_el
        .children()
        .filter(|n| n.has_tag_name("ItemSet"))
        .collect();
    let active_set = item_sets
        .iter()
        .copied()
        .find(|s| s.attribute("id") == Some(active_set_id))
        .or_else(|| item_sets.first().copied());

    if let Some(aset) = active_set {
        if let Some(ws_attr) = aset.attribute("useSecondWeaponSet") {
            use_ws2 = ws_attr.eq_ignore_ascii_case("true");
        }
    }

    let weapon_set = match weapon_set_override {
        Some(1) => 1,
        Some(2) => 2,
        _ => if use_ws2 { 2 } else { 1 },
    };

    let mut active_slot_names: Vec<&str> = if weapon_set == 2 {
        vec!["Weapon 1 Swap", "Weapon 2 Swap"]
    } else {
        vec!["Weapon 1", "Weapon 2"]
    };
    active_slot_names.extend_from_slice(BASE_GEAR_SLOTS);

    let mut items_by_id: HashMap<&str, &str> = HashMap::new();
    for it in items_el.children().filter(|n| n.has_tag_name("Item")) {
        if let Some(id) = it.attribute("id") {
            items_by_id.insert(id, it.text().unwrap_or(""));
        }
    }

    let mut slot_to_item_id: HashMap<&str, &str> = HashMap::new();
    for sl in items_el.children().filter(|n| n.has_tag_name("Slot")) {
        if let (Some(name), Some(iid)) = (sl.attribute("name"), sl.attribute("itemId")) {
            if iid != "0" {
                slot_to_item_id.insert(name, iid);
            }
        }
    }
    if let Some(aset) = active_set {
        for sl in aset.children().filter(|n| n.has_tag_name("Slot")) {
            if let (Some(name), Some(iid)) = (sl.attribute("name"), sl.attribute("itemId")) {
                if iid != "0" {
                    slot_to_item_id.insert(name, iid);
                }
            }
        }
    }

    // Collect equipped jewels (both slot list and active passive tree sockets)
    let mut equipped_jewels: Vec<(String, &str)> = slot_to_item_id
        .iter()
        .filter(|(k, _)| k.to_ascii_lowercase().contains("jewel"))
        .map(|(&k, &v)| (k.to_string(), v))
        .collect();

    if let Some(tree_el) = root.children().find(|n| n.has_tag_name("Tree")) {
        let active_spec_idx = tree_el
            .attribute("activeSpec")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1);
        let specs: Vec<_> = tree_el
            .children()
            .filter(|n| n.has_tag_name("Spec"))
            .collect();
        if let Some(spec) = active_spec_idx.checked_sub(1).and_then(|i| specs.get(i)) {
            if let Some(sockets) = spec.children().find(|n| n.has_tag_name("Sockets")) {
                for sock in sockets.children().filter(|n| n.has_tag_name("Socket")) {
                    if let (Some(node_id), Some(iid)) =
                        (sock.attribute("nodeId"), sock.attribute("itemId"))
                    {
                        if iid != "0" {
                            equipped_jewels.push((format!("Jewel {node_id}"), iid));
                        }
                    }
                }
            }
        }
    }

    let mut pale_slot: Option<String> = None;
    let mut pale_affinities: Vec<String> = Vec::new();
    for (sl_name, iid) in equipped_jewels {
        if let Some(&raw) = items_by_id.get(iid) {
            let parsed = parse_item_text(raw, false);
            if parsed.name.to_ascii_lowercase().contains("pale sovereign's demand") {
                pale_slot = Some(sl_name);
                pale_affinities = parsed.granted_affinities;
                break;
            }
        }
    }

    let mut active_slots = Vec::with_capacity(active_slot_names.len());
    let mut tag_to_slots: HashMap<String, Vec<EquippedSlot>> = HashMap::new();
    let mut inferred_count = 0usize;

    for sl_name in active_slot_names {
        let Some(&iid) = slot_to_item_id.get(sl_name) else {
            continue;
        };
        let Some(&raw) = items_by_id.get(iid) else {
            continue;
        };
        let parsed = parse_item_text(raw, true);
        if !parsed.has_inline_tags {
            inferred_count += 1;
        }
        let eq = EquippedSlot {
            slot: sl_name.to_string(),
            name: parsed.name,
            base_type: parsed.base_type,
            rarity: parsed.rarity,
            tags: parsed.tags,
            has_inline_tags: parsed.has_inline_tags,
        };
        for tag in &eq.tags {
            tag_to_slots.entry(tag.clone()).or_default().push(eq.clone());
        }
        active_slots.push(eq);
    }

    Ok(CompatibilityReport {
        label: label.to_string(),
        character_name,
        level,
        class_name,
        ascendancy,
        weapon_set,
        active_slots,
        tag_to_slots,
        equipped_pale_sovereign_slot: pale_slot,
        equipped_pale_sovereign_affinities: pale_affinities,
        inferred_count,
    })
}

// ---------------------------------------------------------------------------
// 3. PoE2 Trade2 Stateless URL Builder (3 Count Groups, Tag Count Desc)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TradeStatus {
    pub option: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TradeStatFilter {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TradeCountValue {
    pub min: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TradeStatGroup {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<TradeCountValue>,
    pub filters: Vec<TradeStatFilter>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TradeQuery {
    pub status: TradeStatus,
    pub name: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub stats: Vec<TradeStatGroup>,
}

#[derive(Debug, Clone)]
pub struct TradeFilterGroupPlan {
    pub tier: Tier,
    pub min_count: usize,
    pub threshold_used: usize,
    pub entries: Vec<(AffinityEntry, usize)>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct TradeSearchPlan {
    pub league: String,
    pub status: String,
    pub groups: Vec<TradeFilterGroupPlan>,
    pub query: TradeQuery,
    pub url: String,
}

fn percent_encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn encode_trade2_query(query: &TradeQuery) -> String {
    let json_bytes = serde_json::to_vec(query).expect("TradeQuery serializes cleanly");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json_bytes).expect("gzip write succeeds");
    let compressed = encoder.finish().expect("gzip finish succeeds");
    B64_URL.encode(compressed)
}

#[allow(dead_code)]
pub fn decode_trade2_query(encoded: &str) -> Result<TradeQuery, String> {
    let mut s = encoded.to_string();
    while s.len() % 4 != 0 {
        s.push('=');
    }
    let raw = B64_URL
        .decode(s.as_bytes())
        .map_err(|e| format!("base64url decode error: {e}"))?;
    let mut json_str = String::new();
    GzDecoder::new(raw.as_slice())
        .read_to_string(&mut json_str)
        .map_err(|e| format!("gzip decode error: {e}"))?;
    serde_json::from_str(&json_str).map_err(|e| format!("json decode error: {e}"))
}

pub fn build_trade_search(
    report: &CompatibilityReport,
    league: &str,
    status: &str,
    min_lesser: usize,
    min_moderate: usize,
    min_greater: usize,
) -> TradeSearchPlan {
    let catalog = affinity_catalog();
    let tag_counts: HashMap<&str, usize> = report
        .tag_to_slots
        .iter()
        .map(|(k, v)| (k.as_str(), v.len()))
        .collect();

    let tier_mins = [
        (Tier::Lesser, min_lesser.max(1)),
        (Tier::Moderate, min_moderate.max(1)),
        (Tier::Greater, min_greater.max(1)),
    ];

    let mut groups = Vec::with_capacity(3);
    let mut stat_groups = Vec::with_capacity(3);

    for (tier, threshold) in tier_mins {
        let mut tier_entries: Vec<(AffinityEntry, usize)> = catalog
            .values()
            .filter(|e| e.tier == tier && e.trade_id.is_some())
            .filter_map(|e| {
                let cnt = *tag_counts.get(e.tag.as_str()).unwrap_or(&0);
                if cnt > 0 {
                    Some((e.clone(), cnt))
                } else {
                    None
                }
            })
            .collect();

        // Strictly ordered by tag count descending, then affinity name ascending
        tier_entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));

        let mut used_threshold = threshold;
        let mut selected: Vec<(AffinityEntry, usize)> = tier_entries
            .iter()
            .filter(|(_, c)| *c >= used_threshold)
            .cloned()
            .collect();

        while selected.is_empty() && used_threshold > 1 {
            used_threshold -= 1;
            selected = tier_entries
                .iter()
                .filter(|(_, c)| *c >= used_threshold)
                .cloned()
                .collect();
        }

        if !selected.is_empty() {
            stat_groups.push(TradeStatGroup {
                kind: "count".to_string(),
                value: Some(TradeCountValue { min: 1 }),
                filters: selected
                    .iter()
                    .map(|(e, _)| TradeStatFilter {
                        id: e.trade_id.clone().unwrap_or_default(),
                    })
                    .collect(),
            });
            groups.push(TradeFilterGroupPlan {
                tier,
                min_count: 1,
                threshold_used: used_threshold,
                entries: selected,
            });
        }
    }

    let query = TradeQuery {
        status: TradeStatus {
            option: status.to_string(),
        },
        name: "Pale Sovereign's Demand".to_string(),
        item_type: "Diamond".to_string(),
        stats: stat_groups,
    };

    let encoded = encode_trade2_query(&query);
    let url = format!(
        "https://www.pathofexile.com/trade2/search/poe2/{}/{}",
        percent_encode_path_segment(league),
        encoded
    );

    TradeSearchPlan {
        league: league.to_string(),
        status: status.to_string(),
        groups,
        query,
        url,
    }
}

// ---------------------------------------------------------------------------
// 4. Build Snapshot Extraction (for Optimizer) & Custom Trade2 URL Helper
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ItemAuditInfo {
    pub slot: String,
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub item_level: Option<u32>,
    pub quality: u32,
    pub rune_sockets: usize,
    pub jewel_sockets: usize,
    pub filled_jewel_sockets: usize,
    pub runes: Vec<String>,
    pub rune_lines: Vec<String>,
    pub mod_lines: Vec<String>,
    pub has_anoint: bool,
    pub has_catalyst: bool,
    pub corrupted: bool,
    pub mirrored: bool,
    pub open_prefixes: usize,
    pub open_suffixes: usize,
    pub raw_mod_count: usize,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct GemInfo {
    pub name: String,
    pub level: u32,
    pub quality: u32,
    pub enabled: bool,
    pub is_support: bool,
    pub is_granted: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SkillGroupInfo {
    pub slot: Option<String>,
    pub enabled: bool,
    pub is_main: bool,
    pub gems: Vec<GemInfo>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BuildSnapshot {
    pub last_league: Option<String>,
    pub tree_version: Option<String>,
    pub allocated_nodes: Vec<u32>,
    pub weapon_set1_nodes: Vec<u32>,
    pub weapon_set2_nodes: Vec<u32>,
    pub player_stats: HashMap<String, f64>,
    pub gear: Vec<ItemAuditInfo>,
    pub jewels: Vec<ItemAuditInfo>,
    pub flasks: Vec<ItemAuditInfo>,
    pub charms: Vec<ItemAuditInfo>,
    pub skill_groups: Vec<SkillGroupInfo>,
    pub main_skill_name: Option<String>,
    pub empty_jewel_sockets: usize,
    pub total_jewel_sockets: usize,
}

impl BuildSnapshot {
    pub fn stat(&self, key: &str) -> Option<f64> {
        self.player_stats.get(key).copied()
    }
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    let trimmed = s.trim().trim_start_matches('+');
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

fn parse_item_audit(slot: &str, raw_text: &str) -> ItemAuditInfo {
    let lines: Vec<&str> = raw_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    let mut rarity = "NORMAL".to_string();
    let mut name = "Unknown".to_string();
    let mut base_type = String::new();
    let mut item_level: Option<u32> = None;
    let mut quality: u32 = 0;
    let mut rune_sockets: usize = 0;
    let mut jewel_sockets: usize = 0;
    let mut runes: Vec<String> = Vec::new();
    let mut has_anoint = false;
    let mut has_catalyst = false;
    let mut corrupted = false;
    let mut mirrored = false;
    let mut open_prefixes: usize = 0;
    let mut open_suffixes: usize = 0;
    let mut implicits_idx: Option<usize> = None;
    let mut implicits_count: usize = 0;

    for (idx, &line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix("Rarity:") {
            rarity = rest.trim().to_ascii_uppercase();
            if let Some(&n) = lines.get(idx + 1) {
                name = n.to_string();
            }
            if matches!(rarity.as_str(), "RARE" | "UNIQUE" | "RELIC") {
                if let Some(&bt) = lines.get(idx + 2) {
                    if !bt.contains(':') {
                        base_type = bt.to_string();
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("Item Level:") {
            item_level = parse_leading_u32(rest);
        } else if let Some(rest) = line.strip_prefix("Quality:") {
            quality = parse_leading_u32(rest).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("CatalystQuality:") {
            if parse_leading_u32(rest).unwrap_or(0) > 0 {
                has_catalyst = true;
            }
        } else if line.starts_with("Catalyst:") {
            has_catalyst = true;
        } else if let Some(rest) = line.strip_prefix("Sockets:") {
            for tok in rest.split(|c: char| c.is_whitespace() || c == '-') {
                if tok.eq_ignore_ascii_case("J") {
                    jewel_sockets += 1;
                } else if !tok.is_empty() {
                    // Standard PoE2 rune/soul-core/idol socket token ('S')
                    rune_sockets += 1;
                }
            }
        } else if let Some(rest) = line.strip_prefix("Rune:") {
            let r = rest.trim();
            if !r.is_empty() {
                runes.push(r.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("Prefix:") {
            if rest.trim().eq_ignore_ascii_case("None") {
                open_prefixes += 1;
            }
        } else if let Some(rest) = line.strip_prefix("Suffix:") {
            if rest.trim().eq_ignore_ascii_case("None") {
                open_suffixes += 1;
            }
        } else if let Some(rest) = line.strip_prefix("Implicits:") {
            implicits_count = rest.trim().parse::<usize>().unwrap_or(0);
            implicits_idx = Some(idx);
        } else if line.eq_ignore_ascii_case("Corrupted") {
            corrupted = true;
        } else if line.eq_ignore_ascii_case("Mirrored") {
            mirrored = true;
        }

        let clean = brace_re().replace_all(line, "");
        if clean.trim().starts_with("Allocates ") {
            has_anoint = true;
        }
    }

    let mut rune_lines = Vec::new();
    let mut mod_lines = Vec::new();
    let mut raw_mod_count = 0usize;

    if let Some(idx) = implicits_idx {
        for (offset, &raw_line) in lines[(idx + 1).min(lines.len())..].iter().enumerate() {
            if matches!(
                raw_line,
                "Corrupted" | "Mirrored" | "Unidentified" | "Split" | "Feral"
            ) {
                continue;
            }
            let is_rune = raw_line.to_ascii_lowercase().contains("{rune}");
            let clean = brace_re().replace_all(raw_line, "").trim().to_string();
            if clean.is_empty() {
                continue;
            }
            if is_rune {
                rune_lines.push(clean);
            } else {
                mod_lines.push(clean);
                if offset >= implicits_count {
                    raw_mod_count += 1;
                }
            }
        }
    }

    ItemAuditInfo {
        slot: slot.to_string(),
        name,
        base_type,
        rarity,
        item_level,
        quality,
        rune_sockets,
        jewel_sockets,
        filled_jewel_sockets: 0,
        runes,
        rune_lines,
        mod_lines,
        has_anoint,
        has_catalyst,
        corrupted,
        mirrored,
        open_prefixes,
        open_suffixes,
        raw_mod_count,
    }
}

pub fn extract_build_snapshot(
    xml_text: &str,
    weapon_set_override: Option<u8>,
) -> Result<BuildSnapshot, String> {
    let doc = roxmltree::Document::parse(xml_text)
        .map_err(|e| format!("Invalid PoB XML during snapshot extraction: {e}"))?;
    let root = doc.root_element();

    let build_el = root
        .children()
        .find(|n| n.has_tag_name("Build"))
        .ok_or_else(|| "No <Build> element found".to_string())?;

    let main_socket_group: usize = build_el
        .attribute("mainSocketGroup")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);

    let mut player_stats = HashMap::new();
    for ps in build_el.children().filter(|n| n.has_tag_name("PlayerStat")) {
        if let (Some(k), Some(v)) = (ps.attribute("stat"), ps.attribute("value")) {
            if let Ok(num) = v.parse::<f64>() {
                if num.is_finite() {
                    player_stats.insert(k.to_string(), num);
                }
            }
        }
    }

    let last_league = root
        .children()
        .find(|n| n.has_tag_name("Import"))
        .and_then(|el| el.attribute("lastLeague"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // Skills & Gems
    let mut skill_groups = Vec::new();
    if let Some(skills_el) = root.children().find(|n| n.has_tag_name("Skills")) {
        let active_ss_id = skills_el.attribute("activeSkillSet").unwrap_or("1");
        let skill_sets: Vec<_> = skills_el
            .children()
            .filter(|n| n.has_tag_name("SkillSet"))
            .collect();
        let container = skill_sets
            .iter()
            .copied()
            .find(|s| s.attribute("id") == Some(active_ss_id))
            .or_else(|| skill_sets.first().copied())
            .unwrap_or(skills_el);

        for (idx, sk) in container
            .children()
            .filter(|n| n.has_tag_name("Skill"))
            .enumerate()
        {
            let enabled = sk
                .attribute("enabled")
                .map(|v| !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true);
            let slot = sk
                .attribute("slot")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"))
                .map(str::to_string);
            let mut gems = Vec::new();
            for (g_idx, gem) in sk.children().filter(|n| n.has_tag_name("Gem")).enumerate() {
                let name = gem
                    .attribute("nameSpec")
                    .or_else(|| gem.attribute("skillId"))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                let level = gem
                    .attribute("level")
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(1);
                let quality = gem
                    .attribute("quality")
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(0);
                let g_enabled = gem
                    .attribute("enabled")
                    .map(|v| !v.eq_ignore_ascii_case("false"))
                    .unwrap_or(true);
                let skill_id = gem.attribute("skillId").unwrap_or("");
                let gem_id = gem.attribute("gemId").unwrap_or("");
                let is_support = g_idx > 0
                    || skill_id.contains("Support")
                    || gem_id.contains("Support");
                let is_granted = gem_id.contains("Ascendancy")
                    || gem_id.contains("PlayerDefault")
                    || gem_id.contains("ShieldBlock")
                    || gem_id.contains("SkillGemParry")
                    || skill_id.contains("Ascendancy");
                gems.push(GemInfo {
                    name,
                    level,
                    quality,
                    enabled: g_enabled,
                    is_support,
                    is_granted,
                });
            }
            if !gems.is_empty() {
                skill_groups.push(SkillGroupInfo {
                    slot,
                    enabled,
                    is_main: idx + 1 == main_socket_group,
                    gems,
                });
            }
        }
    }

    let main_skill_name = skill_groups
        .iter()
        .find(|sg| sg.is_main && sg.enabled)
        .and_then(|sg| sg.gems.iter().find(|g| !g.is_support && g.enabled))
        .or_else(|| {
            skill_groups
                .iter()
                .filter(|sg| sg.enabled && sg.gems.len() >= 2)
                .max_by_key(|sg| sg.gems.len())
                .and_then(|sg| sg.gems.iter().find(|g| !g.is_support && g.enabled))
        })
        .map(|g| g.name.clone());

    // Passive tree nodes, weapon-set splits, and jewel sockets
    let mut tree_version: Option<String> = None;
    let mut allocated_nodes: Vec<u32> = Vec::new();
    let mut weapon_set1_nodes: Vec<u32> = Vec::new();
    let mut weapon_set2_nodes: Vec<u32> = Vec::new();
    let mut total_jewel_sockets = 0usize;
    let mut empty_jewel_sockets = 0usize;
    let mut tree_jewel_ids: Vec<(String, &str)> = Vec::new();
    if let Some(tree_el) = root.children().find(|n| n.has_tag_name("Tree")) {
        let active_spec_idx = tree_el
            .attribute("activeSpec")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1);
        let specs: Vec<_> = tree_el
            .children()
            .filter(|n| n.has_tag_name("Spec"))
            .collect();
        if let Some(spec) = active_spec_idx.checked_sub(1).and_then(|i| specs.get(i)) {
            tree_version = spec
                .attribute("treeVersion")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let alloc_nodes: HashSet<&str> = spec
                .attribute("nodes")
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            allocated_nodes = alloc_nodes
                .iter()
                .filter_map(|s| s.parse::<u32>().ok())
                .collect();
            allocated_nodes.sort_unstable();

            if let Some(ws1) = spec.children().find(|n| n.has_tag_name("WeaponSet1")) {
                weapon_set1_nodes = ws1
                    .attribute("nodes")
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|s| s.trim().parse::<u32>().ok())
                    .collect();
            }
            if let Some(ws2) = spec.children().find(|n| n.has_tag_name("WeaponSet2")) {
                weapon_set2_nodes = ws2
                    .attribute("nodes")
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|s| s.trim().parse::<u32>().ok())
                    .collect();
            }

            if let Some(sockets) = spec.children().find(|n| n.has_tag_name("Sockets")) {
                for sock in sockets.children().filter(|n| n.has_tag_name("Socket")) {
                    let node_id = sock.attribute("nodeId").unwrap_or("");
                    let item_id = sock.attribute("itemId").unwrap_or("0");
                    let is_allocated =
                        alloc_nodes.is_empty() || alloc_nodes.contains(node_id) || item_id != "0";
                    if is_allocated {
                        total_jewel_sockets += 1;
                        if item_id == "0" || item_id.is_empty() {
                            empty_jewel_sockets += 1;
                        } else {
                            tree_jewel_ids.push((format!("Tree Jewel {node_id}"), item_id));
                        }
                    }
                }
            }
        }
    }

    // Active gear, jewels (tree + item-socketed), flasks, and charms
    let mut gear = Vec::new();
    let mut jewels = Vec::new();
    let mut flasks = Vec::new();
    let mut charms = Vec::new();
    if let Some(items_el) = root.children().find(|n| n.has_tag_name("Items")) {
        let active_set_id = items_el.attribute("activeItemSet").unwrap_or("1");
        let mut use_ws2 = items_el
            .attribute("useSecondWeaponSet")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let item_sets: Vec<_> = items_el
            .children()
            .filter(|n| n.has_tag_name("ItemSet"))
            .collect();
        let active_set = item_sets
            .iter()
            .copied()
            .find(|s| s.attribute("id") == Some(active_set_id))
            .or_else(|| item_sets.first().copied());
        if let Some(aset) = active_set {
            if let Some(ws_attr) = aset.attribute("useSecondWeaponSet") {
                use_ws2 = ws_attr.eq_ignore_ascii_case("true");
            }
        }
        let weapon_set = match weapon_set_override {
            Some(1) => 1,
            Some(2) => 2,
            _ => if use_ws2 { 2 } else { 1 },
        };

        let mut items_by_id: HashMap<&str, &str> = HashMap::new();
        for it in items_el.children().filter(|n| n.has_tag_name("Item")) {
            if let Some(id) = it.attribute("id") {
                items_by_id.insert(id, it.text().unwrap_or(""));
            }
        }
        let mut slot_to_item_id: HashMap<&str, &str> = HashMap::new();
        for sl in items_el.children().filter(|n| n.has_tag_name("Slot")) {
            if let (Some(name), Some(iid)) = (sl.attribute("name"), sl.attribute("itemId")) {
                if iid != "0" {
                    slot_to_item_id.insert(name, iid);
                }
            }
        }
        if let Some(aset) = active_set {
            for sl in aset.children().filter(|n| n.has_tag_name("Slot")) {
                if let (Some(name), Some(iid)) = (sl.attribute("name"), sl.attribute("itemId")) {
                    if iid != "0" {
                        slot_to_item_id.insert(name, iid);
                    }
                }
            }
        }

        let mut active_slot_names: Vec<&str> = if weapon_set == 2 {
            vec!["Weapon 1 Swap", "Weapon 2 Swap"]
        } else {
            vec!["Weapon 1", "Weapon 2"]
        };
        active_slot_names.extend_from_slice(BASE_GEAR_SLOTS);

        for sl_name in active_slot_names {
            if let Some(&iid) = slot_to_item_id.get(sl_name) {
                if let Some(&raw) = items_by_id.get(iid) {
                    let mut info = parse_item_audit(sl_name, raw);
                    // Cross-check item-embedded jewel sockets (e.g. "Weapon 1 Jewel Socket 1")
                    if info.jewel_sockets > 0 {
                        let prefix = format!("{sl_name} Jewel Socket ");
                        let mut matched: Vec<(&str, &str)> = slot_to_item_id
                            .iter()
                            .filter(|(k, _)| k.starts_with(&prefix))
                            .map(|(&k, &v)| (k, v))
                            .collect();
                        matched.sort_by_key(|(k, _)| *k);
                        info.filled_jewel_sockets = matched.len();
                        for (j_slot, j_iid) in matched {
                            if let Some(&j_raw) = items_by_id.get(j_iid) {
                                jewels.push(parse_item_audit(j_slot, j_raw));
                            }
                        }
                    }
                    gear.push(info);
                }
            }
        }

        for (j_slot, j_iid) in tree_jewel_ids {
            if let Some(&j_raw) = items_by_id.get(j_iid) {
                jewels.push(parse_item_audit(&j_slot, j_raw));
            }
        }

        for fl_name in ["Flask 1", "Flask 2"] {
            if let Some(&iid) = slot_to_item_id.get(fl_name) {
                if let Some(&raw) = items_by_id.get(iid) {
                    flasks.push(parse_item_audit(fl_name, raw));
                }
            }
        }
        for ch_name in ["Charm 1", "Charm 2", "Charm 3", "Charm 4", "Charm 5", "Charm 6"] {
            if let Some(&iid) = slot_to_item_id.get(ch_name) {
                if let Some(&raw) = items_by_id.get(iid) {
                    charms.push(parse_item_audit(ch_name, raw));
                }
            }
        }
    }

    Ok(BuildSnapshot {
        last_league,
        tree_version,
        allocated_nodes,
        weapon_set1_nodes,
        weapon_set2_nodes,
        player_stats,
        gear,
        jewels,
        flasks,
        charms,
        skill_groups,
        main_skill_name,
        empty_jewel_sockets,
        total_jewel_sockets,
    })
}

#[derive(Serialize)]
struct TradeCategoryOption<'a> {
    option: &'a str,
}

#[derive(Serialize)]
struct TradeTypeFilterInner<'a> {
    category: TradeCategoryOption<'a>,
}

#[derive(Serialize)]
struct TradeTypeFilters<'a> {
    filters: TradeTypeFilterInner<'a>,
}

#[derive(Serialize)]
struct CustomTradeFilters<'a> {
    type_filters: TradeTypeFilters<'a>,
}

#[derive(Serialize)]
struct CustomTradeQuery<'a> {
    status: TradeStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    item_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    filters: Option<CustomTradeFilters<'a>>,
    stats: Vec<TradeStatGroup>,
}

/// Maps SSF / Solo Self-Found league names to their parent Trade league for GGG Trade2 URLs.
pub fn trade_league_name(league: &str) -> String {
    let trimmed = league.trim();
    let low = trimmed.to_ascii_lowercase();
    if low.contains("ssf") || low.contains("solo self-found") {
        let cleaned = trimmed
            .replace("SSF ", "")
            .replace("ssf ", "")
            .replace(" SSF", "")
            .replace(" ssf", "")
            .replace("Solo Self-Found ", "")
            .replace(" Solo Self-Found", "");
        let res = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if res.is_empty() {
            DEFAULT_LEAGUE.to_string()
        } else {
            res
        }
    } else if trimmed.is_empty() {
        DEFAULT_LEAGUE.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn build_custom_trade2_url(
    league: &str,
    status: &str,
    category: Option<&str>,
    item_type: Option<&str>,
    name: Option<&str>,
    stat_ids: &[&str],
) -> String {
    let stats = if stat_ids.is_empty() {
        vec![TradeStatGroup {
            kind: "and".to_string(),
            value: None,
            filters: Vec::new(),
        }]
    } else {
        vec![TradeStatGroup {
            kind: "count".to_string(),
            value: Some(TradeCountValue { min: 1 }),
            filters: stat_ids
                .iter()
                .map(|s| TradeStatFilter {
                    id: (*s).to_string(),
                })
                .collect(),
        }]
    };
    let filters = category.map(|cat| CustomTradeFilters {
        type_filters: TradeTypeFilters {
            filters: TradeTypeFilterInner {
                category: TradeCategoryOption { option: cat },
            },
        },
    });
    let q = CustomTradeQuery {
        status: TradeStatus {
            option: status.to_string(),
        },
        name,
        item_type,
        filters,
        stats,
    };
    let json_bytes = serde_json::to_vec(&q).expect("CustomTradeQuery serializes cleanly");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json_bytes).expect("gzip write succeeds");
    let compressed = encoder.finish().expect("gzip finish succeeds");
    let encoded = B64_URL.encode(compressed);
    format!(
        "https://www.pathofexile.com/trade2/search/poe2/{}/{}",
        percent_encode_path_segment(&trade_league_name(league)),
        encoded
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_97_affinities_and_trade_ids_loaded() {
        let cat = affinity_catalog();
        assert_eq!(cat.len(), 97);
        for entry in cat.values() {
            assert!(entry.trade_id.as_deref().unwrap_or("").starts_with("explicit.stat_"));
            assert_eq!(entry.bonuses.len(), entry.tier.cap());
        }
    }

    #[test]
    fn test_supported_site_url_resolution() {
        let cases = [
            (
                "https://pobb.in/VDXA7K6woDtV",
                "https://pobb.in/pob/VDXA7K6woDtV",
            ),
            (
                "https://pobb.in/pob/VDXA7K6woDtV",
                "https://pobb.in/pob/VDXA7K6woDtV",
            ),
            (
                "https://pobb.in/VDXA7K6woDtV/raw",
                "https://pobb.in/pob/VDXA7K6woDtV",
            ),
            (
                "https://maxroll.gg/poe2/pob/some-build",
                "https://maxroll.gg/poe2/api/pob/some-build",
            ),
            (
                "https://poe.ninja/poe2/pob/abc123",
                "https://poe.ninja/poe2/pob/raw/abc123",
            ),
            (
                "https://poe.ninja/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm",
                "https://poe.ninja/poe2/pob/raw/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm",
            ),
            (
                "https://poe.ninja/en/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm/passive-tree?x=1",
                "https://poe.ninja/poe2/pob/raw/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm",
            ),
            (
                "https://poe.ninja/poe2/builds/conquerorsofwraeclast/character/Excess-1563/DOOM_Swarm",
                "https://poe.ninja/poe2/pob/raw/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm",
            ),
            (
                "pob2://poeninja/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm",
                "https://poe.ninja/poe2/pob/raw/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm",
            ),
            (
                "https://poe2db.tw/pob/abc123",
                "https://poe2db.tw/pob/abc123/raw",
            ),
            (
                "https://pastebin.com/AbCd1234",
                "https://pastebin.com/raw/AbCd1234",
            ),
            (
                "https://pastebinp.com/AbCd1234",
                "https://pastebinp.com/raw/AbCd1234",
            ),
            (
                "https://rentry.co/abc123",
                "https://rentry.co/paste/abc123/raw",
            ),
        ];
        for (inp, exp) in cases {
            let (_, got) = resolve_download_url(inp).unwrap_or_else(|e| panic!("failed {inp}: {e}"));
            assert_eq!(got, exp);
        }
    }

    #[test]
    fn test_trade_groups_and_descending_order() {
        let slot_tags = [
            ("Weapon 1", "life,fire,physical"),
            ("Weapon 2", "life,resistance,fire"),
            ("Helmet", "life,resistance,fire"),
            ("Body Armour", "life,resistance,fire,cold"),
            ("Gloves", "life,resistance,fire,cold,physical"),
            ("Boots", "life,resistance,fire,cold"),
            ("Amulet", "life,resistance,cold"),
            ("Ring 1", "life,resistance,physical"),
        ];
        let mut items = String::new();
        let mut slots = String::new();
        for (i, (slot, tags)) in slot_tags.iter().enumerate() {
            let id = i + 1;
            items.push_str(&format!(
                "<Item id=\"{id}\">\nRarity: RARE\nItem {id}\nBase\nImplicits: 0\n{{tags:{tags}}}Dummy Mod\n</Item>"
            ));
            slots.push_str(&format!("<Slot name=\"{slot}\" itemId=\"{id}\"/>"));
        }
        let xml = format!(
            "<PathOfBuilding><Build level=\"95\" className=\"Duelist\" ascendClassName=\"Master at Arms\"/><Items activeItemSet=\"1\">{items}<ItemSet id=\"1\">{slots}</ItemSet></Items></PathOfBuilding>"
        );

        let report = analyze_xml(&xml, "synthetic", None).unwrap();
        let trade = build_trade_search(&report, DEFAULT_LEAGUE, DEFAULT_STATUS, 3, 5, 6);

        assert_eq!(trade.groups.len(), 3);
        assert_eq!(trade.groups[0].tier, Tier::Lesser);
        assert_eq!(trade.groups[1].tier, Tier::Moderate);
        assert_eq!(trade.groups[2].tier, Tier::Greater);
        assert_eq!(trade.query.stats.len(), 3);

        for (grp, st) in trade.groups.iter().zip(trade.query.stats.iter()) {
            assert_eq!(st.kind, "count");
            assert_eq!(st.value, Some(TradeCountValue { min: 1 }));
            let counts: Vec<usize> = grp.entries.iter().map(|(_, c)| *c).collect();
            let mut sorted = counts.clone();
            sorted.sort_by(|a, b| b.cmp(a));
            assert_eq!(counts, sorted, "Tier {:?} must be ordered desc", grp.tier);
        }

        // Round-trip URL decoding
        let seg = trade.url.rsplit('/').next().unwrap();
        let decoded = decode_trade2_query(seg).unwrap();
        assert_eq!(decoded, trade.query);
    }

    #[test]
    fn test_ritualist_ring_3_and_untagged_db_fallback() {
        let xml = r#"<PathOfBuilding>
          <Build level="93" className="Huntress" ascendClassName="Ritualist"/>
          <Items activeItemSet="1">
            <Item id="1">
Rarity: RARE
Ring A
Iron Ring
Implicits: 0
+100 to maximum Life
            </Item>
            <Item id="2">
Rarity: RARE
Ring B
Iron Ring
Implicits: 0
+100 to maximum Life
            </Item>
            <Item id="3">
Rarity: RARE
Ring C
Iron Ring
Implicits: 0
+100 to maximum Life
            </Item>
            <ItemSet id="1">
              <Slot name="Ring 1" itemId="1"/>
              <Slot name="Ring 2" itemId="2"/>
              <Slot name="Ring 3" itemId="3"/>
            </ItemSet>
          </Items>
        </PathOfBuilding>"#;
        let report = analyze_xml(xml, "ritualist", None).unwrap();
        assert_eq!(report.active_slots.len(), 3);
        assert_eq!(report.inferred_count, 3);
        assert_eq!(report.tag_to_slots.get("life").map(Vec::len), Some(3));
    }

    #[test]
    fn test_character_name_extraction() {
        assert_eq!(
            extract_character_name_from_url(
                "https://poe.ninja/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm"
            )
            .as_deref(),
            Some("DOOM_Swarm")
        );
        assert_eq!(
            extract_character_name_from_url(
                "poe.ninja/poe2/builds/conquerorsofwraeclast/character/Excess-1563/DOOM%20Swarm"
            )
            .as_deref(),
            Some("DOOM Swarm")
        );
        assert_eq!(
            extract_character_name_from_url(
                "pob2://poeninja/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm"
            )
            .as_deref(),
            Some("DOOM_Swarm")
        );
        assert_eq!(
            extract_character_name_from_url("https://pobb.in/NbN9ga2uUzc5"),
            None
        );

        let xml_with_import_link = r#"<PathOfBuilding>
          <Build level="95" className="Duelist" ascendClassName="Master at Arms"/>
          <Import importLink="https://poe.ninja/poe2/pob/raw/profile/code/gamegem-5750/conquerorsofwraeclast/Duelclone"/>
          <Items activeItemSet="1"><ItemSet id="1"/></Items>
        </PathOfBuilding>"#;
        let rep = analyze_xml(xml_with_import_link, "pobb.in/VDXA7K6woDtV", None).unwrap();
        assert_eq!(rep.character_name.as_deref(), Some("Duelclone"));

        let xml_without_name = r#"<PathOfBuilding>
          <Build level="93" className="Huntress" ascendClassName="Ritualist"/>
          <Import lastCharacterHash="abc123"/>
          <Items activeItemSet="1"><ItemSet id="1"/></Items>
        </PathOfBuilding>"#;
        let rep2 = analyze_xml(xml_without_name, "pobb.in/NbN9ga2uUzc5", None).unwrap();
        assert_eq!(rep2.character_name, None);
    }

    #[test]
    fn test_extract_build_snapshot_stats_gems_gear_and_sockets() {
        let xml = r#"<PathOfBuilding>
          <Build level="93" className="Huntress" ascendClassName="Ritualist" mainSocketGroup="2">
            <PlayerStat stat="TotalDPS" value="55113.5"/>
            <PlayerStat stat="TotalEHP" value="9544.6"/>
            <PlayerStat stat="Life" value="1556"/>
            <PlayerStat stat="ChaosResist" value="34"/>
            <PlayerStat stat="SpiritUnreserved" value="-26"/>
          </Build>
          <Import lastLeague="Conquerors of Wraeclast"/>
          <Skills activeSkillSet="1">
            <SkillSet id="1">
              <Skill slot="Weapon 2" enabled="true">
                <Gem nameSpec="Raise Shield" level="20" quality="0" enabled="true"/>
                <Gem nameSpec="Brutality II" level="1" quality="0" enabled="true"/>
              </Skill>
              <Skill slot="Weapon 1" enabled="true">
                <Gem nameSpec="Mace Strike" level="20" quality="0" enabled="true"/>
                <Gem nameSpec="Rage I" level="1" quality="0" enabled="true"/>
                <Gem nameSpec="Deep Cuts I" level="1" quality="0" enabled="true"/>
              </Skill>
            </SkillSet>
          </Skills>
          <Tree activeSpec="1">
            <Spec>
              <Sockets>
                <Socket nodeId="24912" itemId="10"/>
                <Socket nodeId="26725" itemId="0"/>
              </Sockets>
            </Spec>
          </Tree>
          <Items activeItemSet="1">
            <Item id="1">
Rarity: RARE
Wrath Ruin
Giant Maul
Prefix: LocalPhys1
Prefix: None
Suffix: AttackSpeed1
Suffix: None
Item Level: 73
Quality: 14
Sockets: S S
Rune: Iron Rune
Implicits: 0
+100% increased Physical Damage
            </Item>
            <Item id="2">
Rarity: RARE
Star Pendant
Stellar Amulet
Item Level: 79
Implicits: 1
{enchant}Allocates Temporal Mastery
+50 to maximum Life
            </Item>
            <Item id="3">
Rarity: NORMAL
Staunching Charm
Item Level: 29
Quality: 0
Implicits: 1
Used when you start Bleeding
            </Item>
            <Item id="4">
Rarity: MAGIC
Ultimate Life Flask
Item Level: 81
Quality: 15
Implicits: 0
66% increased Recovery rate
            </Item>
            <ItemSet id="1">
              <Slot name="Weapon 1" itemId="1"/>
              <Slot name="Amulet" itemId="2"/>
              <Slot name="Charm 1" itemId="3"/>
              <Slot name="Flask 1" itemId="4"/>
            </ItemSet>
          </Items>
        </PathOfBuilding>"#;

        let snap = extract_build_snapshot(xml, None).unwrap();
        assert_eq!(snap.last_league.as_deref(), Some("Conquerors of Wraeclast"));
        assert_eq!(snap.stat("TotalDPS"), Some(55113.5));
        assert_eq!(snap.stat("ChaosResist"), Some(34.0));
        assert_eq!(snap.stat("SpiritUnreserved"), Some(-26.0));
        assert_eq!(snap.main_skill_name.as_deref(), Some("Mace Strike"));
        assert_eq!(snap.skill_groups.len(), 2);
        assert!(snap.skill_groups[1].is_main);
        assert_eq!(snap.skill_groups[1].gems.len(), 3);
        assert!(!snap.skill_groups[1].gems[0].is_support);
        assert!(snap.skill_groups[1].gems[1].is_support);
        assert_eq!(snap.empty_jewel_sockets, 1);
        assert_eq!(snap.total_jewel_sockets, 2);

        let w1 = snap.gear.iter().find(|g| g.slot == "Weapon 1").unwrap();
        assert_eq!(w1.quality, 14);
        assert_eq!(w1.rune_sockets, 2);
        assert_eq!(w1.jewel_sockets, 0);
        assert_eq!(w1.runes.len(), 1);
        assert_eq!(w1.open_prefixes, 1);
        assert_eq!(w1.open_suffixes, 1);

        let amu = snap.gear.iter().find(|g| g.slot == "Amulet").unwrap();
        assert!(amu.has_anoint);
        assert!(!amu.has_catalyst);

        assert_eq!(snap.charms.len(), 1);
        assert_eq!(snap.charms[0].rarity, "NORMAL");
        assert_eq!(snap.flasks.len(), 1);
        assert_eq!(snap.flasks[0].quality, 15);

        // Minimal XML without <PlayerStat> must not error
        let minimal = r#"<PathOfBuilding><Build level="80" className="Witch"/><Items activeItemSet="1"><ItemSet id="1"/></Items></PathOfBuilding>"#;
        let min_snap = extract_build_snapshot(minimal, None).unwrap();
        assert!(min_snap.player_stats.is_empty());

        // Generic Trade2 URL helper round-trip
        let url = build_custom_trade2_url(
            "Conquerors of Wraeclast",
            "securable",
            Some("jewel"),
            None,
            None,
            &[],
        );
        assert!(url.starts_with("https://www.pathofexile.com/trade2/search/poe2/Conquerors%20of%20Wraeclast/"));
        let seg = url.rsplit('/').next().unwrap();
        let mut padded = seg.to_string();
        while padded.len() % 4 != 0 {
            padded.push('=');
        }
        let raw = B64_URL.decode(padded.as_bytes()).unwrap();
        let mut json_str = String::new();
        GzDecoder::new(raw.as_slice()).read_to_string(&mut json_str).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        // "and" group must NOT contain a "value" field, and category filter must be set
        assert!(val["stats"][0].get("value").is_none(), "and group must omit value: {json_str}");
        assert_eq!(val["filters"]["type_filters"]["filters"]["category"]["option"], "jewel");
    }
}
