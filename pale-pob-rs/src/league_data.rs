//! Public poe.ninja PoE2 league economy & ladder-index context (Online mode).
//! Uses only public JSON endpoints (`/poe2/api/data/build-index-state` and
//! `/poe2/api/economy/exchange/current/overview`). Never touches protected routes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::core::USER_AGENT;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LeagueMetaInfo {
    pub league_name: String,
    pub league_url: String,
    pub total_characters: usize,
    pub hardcore: bool,
    pub ssf: bool,
    /// Lowercased ascendancy name -> (ladder percentage, trend: -1/0/+1)
    pub ascendancy_shares: HashMap<String, (f64, i32)>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LeagueContext {
    pub league_name: String,
    pub league_url: String,
    pub exalted_per_divine: Option<f64>,
    /// Lowercased item name -> value in Divines
    pub prices_div: HashMap<String, f64>,
    pub meta: Option<LeagueMetaInfo>,
    pub fetch_ms: f64,
}

impl LeagueContext {
    pub fn price_div(&self, item_name: &str) -> Option<f64> {
        let key = item_name.trim().to_ascii_lowercase();
        if let Some(&v) = self.prices_div.get(&key) {
            if v > 0.0 {
                return Some(v);
            }
        }
        None
    }

    pub fn price_div_matching(&self, needle: &str) -> Option<(String, f64)> {
        let n = needle.trim().to_ascii_lowercase();
        self.prices_div
            .iter()
            .filter(|(k, &v)| k.contains(&n) && v > 0.0)
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map(|(k, &v)| (k.clone(), v))
    }

    pub fn ascendancy_share(&self, ascendancy: &str) -> Option<(f64, i32)> {
        let meta = self.meta.as_ref()?;
        meta.ascendancy_shares
            .get(&ascendancy.trim().to_ascii_lowercase())
            .copied()
    }
}

#[derive(Deserialize)]
struct ExchangeItem {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct ExchangeLine {
    id: String,
    #[serde(rename = "primaryValue", default)]
    primary_value: f64,
}

#[derive(Deserialize)]
struct ExchangeOverview {
    #[serde(default)]
    items: Vec<ExchangeItem>,
    #[serde(default)]
    lines: Vec<ExchangeLine>,
}

pub fn parse_exchange_overview(json_str: &str) -> Result<(HashMap<String, f64>, Option<f64>), String> {
    let parsed: ExchangeOverview =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid exchange JSON: {e}"))?;
    let id_to_name: HashMap<&str, &str> = parsed
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.name.as_str()))
        .collect();

    let mut prices = HashMap::with_capacity(parsed.lines.len());
    let mut exalted_per_divine: Option<f64> = None;

    for line in &parsed.lines {
        if line.primary_value <= 0.0 {
            continue;
        }
        if line.id.eq_ignore_ascii_case("exalted") {
            exalted_per_divine = Some(1.0 / line.primary_value);
        }
        if let Some(&name) = id_to_name.get(line.id.as_str()) {
            prices.insert(name.to_ascii_lowercase(), line.primary_value);
        }
    }

    Ok((prices, exalted_per_divine))
}

#[derive(Deserialize)]
struct BuildIndexStat {
    #[serde(rename = "class")]
    class_name: String,
    #[serde(default)]
    percentage: f64,
    #[serde(default)]
    trend: i32,
}

#[derive(Deserialize)]
struct LeagueBuildEntry {
    #[serde(rename = "leagueName")]
    league_name: String,
    #[serde(rename = "leagueUrl")]
    league_url: String,
    #[serde(default)]
    total: usize,
    #[serde(default)]
    hardcore: bool,
    #[serde(default)]
    statistics: Vec<BuildIndexStat>,
}

#[derive(Deserialize)]
struct BuildIndexState {
    #[serde(rename = "leagueBuilds", default)]
    league_builds: Vec<LeagueBuildEntry>,
}

fn norm_league_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn parse_build_index_state(json_str: &str, league_name: &str) -> Option<LeagueMetaInfo> {
    let parsed: BuildIndexState = serde_json::from_str(json_str).ok()?;
    let target = norm_league_key(league_name);
    let slug = default_league_url_slug(league_name);
    let entry = parsed.league_builds.into_iter().find(|lb| {
        let u = norm_league_key(&lb.league_url);
        norm_league_key(&lb.league_name) == target || u == target || u == slug
    })?;
    let low_name = entry.league_name.to_ascii_lowercase();
    let low_url = entry.league_url.to_ascii_lowercase();
    let ssf = low_name.contains("ssf") || low_url.contains("ssf");
    let ascendancy_shares = entry
        .statistics
        .into_iter()
        .map(|s| (s.class_name.to_ascii_lowercase(), (s.percentage, s.trend)))
        .collect();
    Some(LeagueMetaInfo {
        league_name: entry.league_name,
        league_url: entry.league_url,
        total_characters: entry.total,
        hardcore: entry.hardcore,
        ssf,
        ascendancy_shares,
    })
}

pub fn format_league_price(div_value: f64, exalted_per_divine: Option<f64>) -> String {
    if div_value >= 0.9 {
        if div_value >= 10.0 {
            format!("~{:.0} div", div_value.round())
        } else {
            let tenths = (div_value * 10.0 + 1e-9).round() / 10.0;
            format!("~{:.1} div", tenths)
        }
    } else if let Some(rate) = exalted_per_divine.filter(|&r| r > 0.0) {
        let ex = div_value * rate;
        if ex < 1.0 {
            "<1 ex".to_string()
        } else {
            format!("~{:.0} ex", ex.round())
        }
    } else if div_value < 0.01 {
        "<0.01 div".to_string()
    } else {
        let hundredths = (div_value * 100.0 + 1e-9).round() / 100.0;
        format!("~{:.2} div", hundredths)
    }
}

fn percent_encode_query(s: &str) -> String {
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

pub fn poe_ninja_ladder_url(
    league_url: &str,
    ascendancy: &str,
    main_skill: Option<&str>,
) -> String {
    let mut params = Vec::new();
    let asc = ascendancy.trim();
    if !asc.is_empty() {
        params.push(format!("class={}", percent_encode_query(asc)));
    }
    if let Some(sk) = main_skill {
        let trimmed = sk.trim();
        if !trimmed.is_empty() {
            params.push(format!("skills={}", percent_encode_query(trimmed)));
        }
    }
    let base = format!("https://poe.ninja/poe2/builds/{league_url}");
    if params.is_empty() {
        base
    } else {
        format!("{base}?{}", params.join("&"))
    }
}

pub fn default_league_url_slug(league_name: &str) -> String {
    let low = league_name.to_ascii_lowercase();
    if low.contains("conquerors") {
        let hc = low.contains("hc") || low.contains("hardcore");
        let ssf = low.contains("ssf");
        match (hc, ssf) {
            (true, true) => "conquerorsofwraeclasthcssf".to_string(),
            (true, false) => "conquerorsofwraeclasthc".to_string(),
            (false, true) => "conquerorsofwraeclastssf".to_string(),
            (false, false) => "conquerorsofwraeclast".to_string(),
        }
    } else if low.contains("hardcore") {
        "hardcore".to_string()
    } else if low.contains("standard") {
        "standard".to_string()
    } else {
        norm_league_key(league_name)
    }
}

fn fetch_json_string(url: &str) -> Result<String, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(USER_AGENT)
        .build()
        .new_agent();
    agent
        .get(url)
        .call()
        .map_err(|e| format!("{url}: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("read {url}: {e}"))
}

pub fn fetch_league_context(league_name: &str) -> Result<LeagueContext, String> {
    let t0 = Instant::now();
    let low_lg = league_name.to_ascii_lowercase();
    let is_ssf = low_lg.contains("ssf") || low_lg.contains("solo self-found");
    let league_q = percent_encode_query(league_name);

    let categories: &[&str] = if is_ssf {
        &[]
    } else {
        &["Currency", "Runes", "SoulCores", "Breach", "Delirium", "UncutGems"]
    };

    let mut meta_result: Result<Option<LeagueMetaInfo>, String> = Ok(None);
    let mut exchange_results: Vec<Result<(HashMap<String, f64>, Option<f64>), String>> = Vec::new();

    std::thread::scope(|s| {
        let meta_handle = s.spawn(|| {
            fetch_json_string("https://poe.ninja/poe2/api/data/build-index-state")
                .map(|body| parse_build_index_state(&body, league_name))
        });

        let ex_handles: Vec<_> = categories
            .iter()
            .map(|&cat| {
                let url = format!(
                    "https://poe.ninja/poe2/api/economy/exchange/current/overview?league={league_q}&type={cat}"
                );
                s.spawn(move || {
                    fetch_json_string(&url).and_then(|body| parse_exchange_overview(&body))
                })
            })
            .collect();

        meta_result = meta_handle
            .join()
            .unwrap_or_else(|_| Err("meta fetch thread panicked".to_string()));
        for h in ex_handles {
            exchange_results.push(
                h.join()
                    .unwrap_or_else(|_| Err("exchange fetch thread panicked".to_string())),
            );
        }
    });

    let mut prices_div = HashMap::new();
    let mut exalted_per_divine: Option<f64> = None;
    let mut any_ok = false;
    let mut first_err: Option<String> = None;

    let meta = match meta_result {
        Ok(m) => {
            if m.is_some() {
                any_ok = true;
            }
            m
        }
        Err(e) => {
            first_err = Some(e);
            None
        }
    };

    for res in exchange_results {
        match res {
            Ok((map, rate)) => {
                if !map.is_empty() {
                    any_ok = true;
                }
                prices_div.extend(map);
                if let Some(r) = rate {
                    if r > 0.0 {
                        exalted_per_divine = Some(r);
                    }
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }

    if !any_ok {
        return Err(first_err.unwrap_or_else(|| {
            format!("No public poe.ninja league data returned for '{league_name}'")
        }));
    }

    let league_url = meta
        .as_ref()
        .map(|m| m.league_url.clone())
        .unwrap_or_else(|| default_league_url_slug(league_name));

    Ok(LeagueContext {
        league_name: league_name.to_string(),
        league_url,
        exalted_per_divine,
        prices_div,
        meta,
        fetch_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_exchange_overview_and_price_formatting() {
        let sample = r#"{
            "core": { "primary": "divine" },
            "items": [
                { "id": "exalted", "name": "Exalted Orb" },
                { "id": "soul-core-chaos", "name": "Soul Core of Tacati" },
                { "id": "greater-iron-rune", "name": "Greater Iron Rune" }
            ],
            "lines": [
                { "id": "exalted", "primaryValue": 0.0025 },
                { "id": "soul-core-chaos", "primaryValue": 0.035 },
                { "id": "greater-iron-rune", "primaryValue": 1.45 }
            ]
        }"#;
        let (prices, ex_per_div) = parse_exchange_overview(sample).unwrap();
        let rate = ex_per_div.expect("exalted rate derived");
        assert!((rate - 400.0).abs() < 0.01);
        assert!((prices["soul core of tacati"] - 0.035).abs() < 1e-6);
        assert_eq!(format_league_price(1.45, Some(rate)), "~1.5 div");
        assert_eq!(format_league_price(0.035, Some(rate)), "~14 ex");
        assert_eq!(format_league_price(0.0005, Some(rate)), "<1 ex");
        // Without exalted rate (Currency overview failed), format cleanly in divines without fabricating 100 ex/div
        assert_eq!(format_league_price(0.035, None), "~0.04 div");
        assert_eq!(format_league_price(1.45, None), "~1.5 div");
    }

    #[test]
    fn test_parse_build_index_state_and_ladder_url() {
        let sample = r#"{
            "leagueBuilds": [
                {
                    "leagueName": "Conquerors of Wraeclast",
                    "leagueUrl": "conquerorsofwraeclast",
                    "total": 248356,
                    "hardcore": false,
                    "statistics": [
                        { "class": "Master at Arms", "percentage": 22.92, "trend": 1 },
                        { "class": "Ritualist", "percentage": 4.25, "trend": -1 }
                    ]
                },
                {
                    "leagueName": "HC Conquerors of Wraeclast",
                    "leagueUrl": "conquerorsofwraeclasthc",
                    "total": 7912,
                    "hardcore": true,
                    "statistics": []
                }
            ]
        }"#;
        let meta = parse_build_index_state(sample, "Conquerors of Wraeclast").unwrap();
        assert_eq!(meta.league_url, "conquerorsofwraeclast");
        assert_eq!(meta.total_characters, 248356);
        assert!(!meta.hardcore);
        assert!(!meta.ssf);
        assert_eq!(meta.ascendancy_shares.get("ritualist"), Some(&(4.25, -1)));

        let hc = parse_build_index_state(sample, "HC Conquerors of Wraeclast").unwrap();
        assert!(hc.hardcore);
        assert_eq!(hc.league_url, "conquerorsofwraeclasthc");

        // Variant league naming ("Hardcore Conquerors of Wraeclast") matches via slug fallback
        let hc_variant = parse_build_index_state(sample, "Hardcore Conquerors of Wraeclast").unwrap();
        assert!(hc_variant.hardcore);
        assert_eq!(hc_variant.league_url, "conquerorsofwraeclasthc");

        let url = poe_ninja_ladder_url("conquerorsofwraeclast", "Master at Arms", Some("Infernal Step"));
        assert_eq!(
            url,
            "https://poe.ninja/poe2/builds/conquerorsofwraeclast?class=Master%20at%20Arms&skills=Infernal%20Step"
        );
    }
}
