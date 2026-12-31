//! Build-aware PoE2 Optimizer for concrete, item-specific Damage & Survivability min-max tips.
//! Works instantaneously offline (~1ms) and enriches upgrade tips with live
//! league costs & budget tiers when Online `LeagueContext` is supplied.

use crate::core::{
    affinity_catalog, build_custom_trade2_url, tag_display, BuildSnapshot, CompatibilityReport,
    ItemAuditInfo, WIKI_TAG_ORDER,
};
use crate::league_data::{format_league_price, LeagueContext};
use crate::passive_tree::{analyze_tree, NodeKind, PassiveNode, TreeSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TipCategory {
    Survivability,
    Damage,
}

impl TipCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Damage => "Damage",
            Self::Survivability => "Survivability",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TipSeverity {
    High,
    Medium,
    Low,
}

impl TipSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "HIGH",
            Self::Medium => "MED",
            Self::Low => "LOW",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CostTier {
    BudgetWin,
    MidUpgrade,
    EndgameMinMax,
}

impl CostTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::BudgetWin => "Budget Win",
            Self::MidUpgrade => "Mid Upgrade",
            Self::EndgameMinMax => "Endgame",
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LeagueFlags {
    pub league_name: String,
    pub is_hc: bool,
    pub is_ssf: bool,
}

impl LeagueFlags {
    pub fn from_league(league: &str, ctx: Option<&LeagueContext>) -> Self {
        let low = league.trim().to_ascii_lowercase();
        let meta_hc = ctx.and_then(|c| c.meta.as_ref()).map(|m| m.hardcore).unwrap_or(false);
        let meta_ssf = ctx.and_then(|c| c.meta.as_ref()).map(|m| m.ssf).unwrap_or(false);
        let is_hc = meta_hc
            || low.contains("hardcore")
            || low.starts_with("hc ")
            || low.contains(" hc")
            || low.ends_with("hc")
            || low.ends_with("hcssf");
        let is_ssf = meta_ssf || low.contains("ssf") || low.contains("solo self-found");
        Self {
            league_name: league.to_string(),
            is_hc,
            is_ssf,
        }
    }

    pub fn mode_badge(&self) -> &'static str {
        match (self.is_hc, self.is_ssf) {
            (true, true) => "HC SSF",
            (true, false) => "HC Trade",
            (false, true) => "SC SSF",
            (false, false) => "SC Trade",
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct OptimizationTip {
    pub severity: TipSeverity,
    pub category: TipCategory,
    pub title: String,
    pub detail: String,
    /// Structured bullet list of individual flagged items/mods/gems/slots (never pipe-delimited).
    pub items: Vec<String>,
    pub action: String,
    pub estimated_cost: Option<String>,
    pub cost_tier: Option<CostTier>,
    pub trade_url: Option<String>,
    pub source_tag: &'static str,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct TreeAuditMeta {
    pub total_allocated: usize,
    pub notable_count: usize,
    pub keystone_count: usize,
    pub ascendancy_points: usize,
    pub keystones: Vec<String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct OptimizationReport {
    pub league: LeagueFlags,
    pub online_enriched: bool,
    pub has_player_stats: bool,
    pub tree_meta: Option<TreeAuditMeta>,
    pub tips: Vec<OptimizationTip>,
}

fn classify_cost(div_value: f64) -> CostTier {
    if div_value < 0.15 {
        CostTier::BudgetWin
    } else if div_value < 1.5 {
        CostTier::MidUpgrade
    } else {
        CostTier::EndgameMinMax
    }
}

fn lookup_price(
    ctx: Option<&LeagueContext>,
    is_ssf: bool,
    exact_names: &[&str],
    fallback_substr: Option<&str>,
    multiplier: f64,
) -> (Option<String>, Option<CostTier>) {
    if is_ssf {
        return (None, None);
    }
    let Some(c) = ctx else {
        return (None, None);
    };
    for &name in exact_names {
        if let Some(v) = c.price_div(name) {
            let total = v * multiplier;
            return (
                Some(format_league_price(total, c.exalted_per_divine)),
                Some(classify_cost(total)),
            );
        }
    }
    if let Some(needle) = fallback_substr {
        if let Some((_, v)) = c.price_div_matching(needle) {
            let total = v * multiplier;
            return (
                Some(format_league_price(total, c.exalted_per_divine)),
                Some(classify_cost(total)),
            );
        }
    }
    (None, None)
}

fn has_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == word)
}

fn item_base_lower(item: &ItemAuditInfo) -> String {
    if !item.base_type.is_empty() {
        item.base_type.to_ascii_lowercase()
    } else {
        item.name.to_ascii_lowercase()
    }
}

fn is_caster_weapon(item: &ItemAuditInfo) -> bool {
    let base = item_base_lower(item);
    has_word(&base, "wand")
        || has_word(&base, "sceptre")
        || has_word(&base, "focus")
        || (has_word(&base, "staff") && !base.contains("quarterstaff"))
}

fn is_shield_or_offhand(item: &ItemAuditInfo) -> bool {
    let base = item_base_lower(item);
    base.contains("shield")
        || base.contains("buckler")
        || base.contains("targe")
        || has_word(&base, "focus")
        || base.contains("quiver")
}

fn can_have_artificer_socket(item: &ItemAuditInfo) -> bool {
    if item.corrupted || item.mirrored {
        return false;
    }
    let base = item_base_lower(item);
    if base.contains("quiver") {
        return false;
    }
    matches!(
        item.slot.as_str(),
        "Helmet"
            | "Body Armour"
            | "Gloves"
            | "Boots"
            | "Weapon 1"
            | "Weapon 2"
            | "Weapon 1 Swap"
            | "Weapon 2 Swap"
    )
}

fn is_basic_low_rune(rune_name: &str) -> bool {
    let low = rune_name.to_ascii_lowercase();
    low.ends_with(" rune")
        && !low.contains("greater")
        && !low.contains("perfect")
        && !low.contains("masterwork")
        && !low.contains("ancient")
        && !low.contains("soul core")
        && !low.contains("rune of ")
}

fn parse_first_percent(line: &str) -> Option<f64> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'%' {
                return line[start..i].parse::<f64>().ok();
            }
        } else {
            i += 1;
        }
    }
    None
}

struct BuildProfile {
    is_spellcaster: bool,
    no_physical_damage: bool,
    no_phys_source: String,
    is_non_crit: bool,
    crit_chance: f64,
    is_ci: bool,
    has_es: bool,
    has_life_leech: bool,
    is_armour_stacker: bool,
    is_surrounded_build: bool,
    uses_armour_break: bool,
    uses_rage: bool,
    weapon_types: Vec<&'static str>,
    dominant_element: Option<&'static str>,
    block_damage_item: Option<String>,
}

fn detect_weapon_types(snapshot: &BuildSnapshot, tree_summary: Option<&TreeSummary>) -> Vec<&'static str> {
    let mut types = Vec::new();
    let has_giants_blood = tree_summary
        .map(|ts| ts.allocated_keystones.iter().any(|k| k.name == "Giant's Blood"))
        .unwrap_or(false);
    for g in &snapshot.gear {
        if !g.slot.starts_with("Weapon") {
            continue;
        }
        let b = item_base_lower(g);
        for (kw, tag) in [
            ("quarterstaff", "quarterstaff"),
            ("crossbow", "crossbow"),
            ("longsword", "sword"),
            ("greatsword", "sword"),
            ("sword", "sword"),
            ("mace", "mace"),
            ("maul", "mace"),
            ("hammer", "mace"),
            ("axe", "axe"),
            ("spear", "spear"),
            ("dagger", "dagger"),
            ("claw", "claw"),
            ("wand", "wand"),
            ("sceptre", "sceptre"),
            ("shield", "shield"),
            ("buckler", "shield"),
            ("targe", "shield"),
            ("focus", "focus"),
            ("quiver", "bow"),
        ] {
            if b.contains(kw) && !types.contains(&tag) {
                types.push(tag);
            }
        }
        if has_word(&b, "bow") && !b.contains("crossbow") && !types.contains(&"bow") {
            types.push("bow");
        }
        if has_word(&b, "staff") && !b.contains("quarterstaff") && !types.contains(&"staff") {
            types.push("staff");
        }
        if has_giants_blood
            || b.contains("two hand")
            || b.contains("greatsword")
            || b.contains("longsword")
            || b.contains("maul")
            || b.contains("quarterstaff")
        {
            if !types.contains(&"two handed") {
                types.push("two handed");
            }
        }
    }
    types
}

impl BuildProfile {
    fn detect(
        report: &CompatibilityReport,
        snapshot: &BuildSnapshot,
        tree_summary: Option<&TreeSummary>,
    ) -> Self {
        let w1 = snapshot
            .gear
            .iter()
            .find(|g| g.slot == "Weapon 1" || g.slot == "Weapon 1 Swap");
        let is_spellcaster = if let Some(w) = w1 {
            is_caster_weapon(w)
        } else {
            let caster_cnt = report.tag_to_slots.get("caster").map(Vec::len).unwrap_or(0);
            let attack_cnt = report.tag_to_slots.get("attack").map(Vec::len).unwrap_or(0);
            caster_cnt > 0 && attack_cnt == 0
        };

        let mut no_physical_damage = false;
        let mut no_phys_source = String::new();
        for g in &snapshot.gear {
            if g.slot.starts_with("Weapon") {
                if g.mod_lines
                    .iter()
                    .any(|m| m.to_ascii_lowercase().contains("no physical damage"))
                {
                    no_physical_damage = true;
                    no_phys_source = g.name.clone();
                    break;
                }
            }
        }

        let crit_chance = snapshot.stat("CritChance").unwrap_or(0.0);
        let is_non_crit = !snapshot.player_stats.is_empty() && crit_chance > 0.0 && crit_chance <= 10.0;

        let life = snapshot.stat("Life").unwrap_or(0.0);
        let es = snapshot.stat("EnergyShield").unwrap_or(0.0);
        let armour = snapshot.stat("Armour").unwrap_or(0.0);
        let evasion = snapshot.stat("Evasion").unwrap_or(0.0);
        let is_ci = life > 0.0 && life <= 1.5;
        let has_es = es >= 100.0;
        let has_life_leech = snapshot.stat("LifeLeechAmountTotal").unwrap_or(0.0) > 0.0
            || snapshot.stat("LifeLeechGainPerHit").unwrap_or(0.0) > 0.0;
        let is_armour_stacker = armour >= 5000.0 && armour > evasion * 2.5;

        let gear_surrounded = snapshot.gear.iter().any(|g| {
            g.mod_lines
                .iter()
                .any(|m| m.to_ascii_lowercase().contains("to be surrounded"))
        });
        let tree_surrounded = tree_summary
            .map(|ts| {
                ts.allocated_notables
                    .iter()
                    .filter(|n| {
                        n.stats
                            .iter()
                            .any(|s| s.to_ascii_lowercase().contains("while surrounded"))
                    })
                    .count()
                    >= 2
            })
            .unwrap_or(false);
        let is_surrounded_build = gear_surrounded || tree_surrounded;

        let uses_armour_break = tree_summary
            .map(|ts| {
                ts.allocated_notables.iter().any(|n| {
                    n.stats.iter().any(|s| {
                        let sl = s.to_ascii_lowercase();
                        sl.contains("broken armour") || sl.contains("break armour")
                    })
                })
            })
            .unwrap_or(false)
            || snapshot.skill_groups.iter().any(|sg| {
                sg.enabled
                    && sg.gems.iter().any(|g| {
                        let nl = g.name.to_ascii_lowercase();
                        nl.contains("scavenged plating")
                            || nl.contains("armour explosion")
                            || nl.contains("eroding")
                            || nl.contains("armour breaker")
                    })
            });

        let uses_rage = snapshot.stat("Rage").unwrap_or(0.0) > 0.0
            || tree_summary
                .map(|ts| {
                    ts.allocated_notables.iter().any(|n| {
                        n.stats
                            .iter()
                            .any(|s| s.to_ascii_lowercase().contains("rage"))
                    })
                })
                .unwrap_or(false);

        let weapon_types = detect_weapon_types(snapshot, tree_summary);

        // Detect dominant damage element from weapon lines + ignite DPS + gear tag counts
        let mut elem_score: [(&'static str, usize); 4] = [
            ("Fire", 0),
            ("Cold", 0),
            ("Lightning", 0),
            ("Chaos", 0),
        ];
        if let Some(w) = w1 {
            for m in &w.mod_lines {
                let ml = m.to_ascii_lowercase();
                if ml.contains("fire damage") || ml.contains("ignite") {
                    elem_score[0].1 += 4;
                }
                if ml.contains("cold damage") || ml.contains("freeze") {
                    elem_score[1].1 += 4;
                }
                if ml.contains("lightning damage") || ml.contains("shock") {
                    elem_score[2].1 += 4;
                }
                if ml.contains("chaos damage") || ml.contains("poison") {
                    elem_score[3].1 += 4;
                }
            }
        }
        if snapshot.stat("IgniteDPS").unwrap_or(0.0) > 1000.0 {
            elem_score[0].1 += 3;
        }
        for (idx, tag) in [(0, "fire"), (1, "cold"), (2, "lightning"), (3, "chaos")] {
            elem_score[idx].1 += report.tag_to_slots.get(tag).map(Vec::len).unwrap_or(0);
        }
        let dominant_element = elem_score
            .iter()
            .max_by_key(|(_, s)| *s)
            .filter(|(_, s)| *s >= 5)
            .map(|(e, _)| *e);

        let block_damage_item = snapshot.gear.iter().find_map(|g| {
            if g.mod_lines
                .iter()
                .any(|m| m.to_ascii_lowercase().contains("per 1% chance to block"))
            {
                Some(g.name.clone())
            } else {
                None
            }
        });

        Self {
            is_spellcaster,
            no_physical_damage,
            no_phys_source,
            is_non_crit,
            crit_chance,
            is_ci,
            has_es,
            has_life_leech,
            is_armour_stacker,
            is_surrounded_build,
            uses_armour_break,
            uses_rage,
            weapon_types,
            dominant_element,
            block_damage_item,
        }
    }
}

fn node_targets_wrong_weapon(stats_lower: &str, weapon_types: &[&str]) -> bool {
    if weapon_types.is_empty() {
        return false;
    }
    let checks: &[(&str, &str)] = &[
        ("crossbow", "crossbow"),
        ("bolt", "crossbow"),
        ("grenade", "crossbow"),
        ("quarterstaves", "quarterstaff"),
        ("quarterstaff", "quarterstaff"),
        ("with bows", "bow"),
        ("quiver", "bow"),
        ("with spears", "spear"),
        ("with maces", "mace"),
        ("with axes", "axe"),
        ("with swords", "sword"),
        ("sword skills", "sword"),
        ("with daggers", "dagger"),
        ("with claws", "claw"),
        ("with wands", "wand"),
        ("with staves", "staff"),
        ("with sceptres", "sceptre"),
        ("two handed", "two handed"),
    ];
    for &(phrase, req_type) in checks {
        if stats_lower.contains(phrase) && !weapon_types.contains(&req_type) {
            return true;
        }
    }
    false
}

/// Evaluates whether an unallocated 1–2pt nearby passive node is a genuinely high-value
/// upgrade for THIS build. Returns `Some((score, TipCategory))` if worth recommending.
fn score_nearby_passive(
    dist: usize,
    node: &PassiveNode,
    profile: &BuildProfile,
    snapshot: &BuildSnapshot,
    flags: &LeagueFlags,
) -> Option<(i32, TipCategory)> {
    if node.kind == NodeKind::JewelSocket {
        let score = if dist == 1 { 12 } else { 9 };
        return Some((score, TipCategory::Damage));
    }

    let joined = node.stats.join(" ; ").to_ascii_lowercase();
    if joined.is_empty() {
        return None;
    }

    // Hard exclusions: never recommend mismatched mechanics or risky downside keystones
    if node.kind == NodeKind::Keystone {
        if node.name == "Iron Reflexes"
            && profile.is_armour_stacker
            && snapshot.stat("Evasion").unwrap_or(0.0) >= 500.0
        {
            return Some((if dist == 1 { 10 } else { 7 }, TipCategory::Survivability));
        }
        return None;
    }

    for bad in [
        "minion",
        "totem",
        "trap",
        "mine",
        "companion",
        "shapeshift",
        "unarmed",
        "parry",
        "parried",
        "while ignited",
        "reflected back to you",
        "reduced maximum life",
    ] {
        if joined.contains(bad) {
            return None;
        }
    }
    if node_targets_wrong_weapon(&joined, &profile.weapon_types) {
        return None;
    }
    if profile.is_non_crit && joined.contains("critical") {
        return None;
    }
    if profile.no_physical_damage
        && joined.contains("physical damage")
        && !joined.contains("taken as")
        && !joined.contains("prevented")
        && !joined.contains("reduction")
    {
        return None;
    }
    if !profile.is_spellcaster && (joined.contains("spell damage") || joined.contains("cast speed")) {
        return None;
    }
    if profile.is_spellcaster
        && (joined.contains("attack damage")
            || joined.contains("melee")
            || joined.contains("attack speed")
            || joined.contains("rage"))
    {
        return None;
    }
    if !snapshot.player_stats.is_empty() && !profile.has_es && joined.contains("energy shield") && !joined.contains("armour") && !joined.contains("life") {
        return None;
    }
    if profile.is_ci && joined.contains("maximum life") {
        return None;
    }
    if !snapshot.player_stats.is_empty() && !profile.has_life_leech && joined.contains("leech") {
        return None;
    }

    let mut dmg_score = 0i32;
    let mut surv_score = 0i32;

    if profile.is_surrounded_build && joined.contains("while surrounded") {
        if joined.contains("regenerate") || joined.contains("armour") || joined.contains("block") || joined.contains("movement speed") {
            surv_score += 8;
        } else {
            dmg_score += 7;
        }
    }

    if let Some(dom) = profile.dominant_element {
        let dl = dom.to_ascii_lowercase();
        if joined.contains(&format!("{dl} damage"))
            || joined.contains(&format!("{dl} penetration"))
            || (dl == "fire" && joined.contains("ignite"))
        {
            dmg_score += 6;
        }
    }

    if profile.uses_armour_break && (joined.contains("break") && joined.contains("armour")) {
        dmg_score += 6;
    }
    if profile.uses_rage && joined.contains("rage") {
        dmg_score += 5;
    }
    if !profile.is_spellcaster
        && (joined.contains("attack speed")
            || joined.contains("sword skills")
            || joined.contains("with swords")
            || joined.contains("with maces")
            || joined.contains("with axes")
            || joined.contains("with quarterstaves")
            || joined.contains("with bows")
            || joined.contains("with crossbows"))
    {
        dmg_score += 5;
    }
    if profile.is_spellcaster && (joined.contains("spell damage") || joined.contains("cast speed") || joined.contains("elemental damage")) {
        dmg_score += 5;
    }

    // Survivability scoring aligned to actual gaps
    let block = snapshot.stat("EffectiveBlockChance").unwrap_or(0.0);
    if joined.contains("block chance") && (block > 0.0 && block < 50.0) {
        if profile.block_damage_item.is_some() {
            dmg_score += 8;
        } else {
            surv_score += 7;
        }
    }
    let phys_hit = snapshot.stat("PhysicalMaximumHitTaken").unwrap_or(99999.0);
    if phys_hit < if flags.is_hc { 8000.0 } else { 5500.0 } {
        if joined.contains("maximum life")
            || joined.contains("physical damage taken as")
            || (profile.is_armour_stacker && joined.contains("armour"))
        {
            surv_score += 6;
        }
    }
    if !profile.is_ci && snapshot.stat("ChaosResist").unwrap_or(75.0) < 60.0 && joined.contains("chaos resistance") {
        surv_score += 7;
    }
    if joined.contains("maximum") && joined.contains("resistance") {
        surv_score += 5;
    }
    if !profile.is_ci && joined.contains("regenerate") && joined.contains("maximum life") {
        surv_score += 4;
    }

    let dist_bonus = if dist == 1 { 3 } else { 0 };
    let best_dmg = if dmg_score > 0 { dmg_score + dist_bonus } else { 0 };
    let best_surv = if surv_score > 0 { surv_score + dist_bonus } else { 0 };

    if best_dmg >= 7 && best_dmg >= best_surv {
        Some((best_dmg, TipCategory::Damage))
    } else if best_surv >= 7 {
        Some((best_surv, TipCategory::Survivability))
    } else {
        None
    }
}

pub fn run_optimizer(
    report: &CompatibilityReport,
    snapshot: &BuildSnapshot,
    league: &str,
    status: &str,
    league_ctx: Option<&LeagueContext>,
) -> OptimizationReport {
    let flags = LeagueFlags::from_league(league, league_ctx);
    let has_stats = !snapshot.player_stats.is_empty();
    let online = league_ctx.is_some();
    let char_level = report.level.unwrap_or(80);
    let tree_summary = analyze_tree(
        &snapshot.allocated_nodes,
        &snapshot.weapon_set1_nodes,
        &snapshot.weapon_set2_nodes,
    );
    let profile = BuildProfile::detect(report, snapshot, tree_summary.as_ref());
    let mut tips: Vec<OptimizationTip> = Vec::new();

    let make_trade =
        |category: Option<&str>, item_type: Option<&str>, name: Option<&str>| -> Option<String> {
            if flags.is_ssf {
                None
            } else {
                Some(build_custom_trade2_url(
                    league, status, category, item_type, name, &[],
                ))
            }
        };

    // -----------------------------------------------------------------------
    // A. Dead / Mismatched Mods on Equipped Gear & Jewels (Build-Specific!)
    // -----------------------------------------------------------------------
    let mut dead_mods: Vec<String> = Vec::new();
    let mut dead_mod_is_high = false;

    for item in snapshot.gear.iter().chain(snapshot.jewels.iter()) {
        for m in &item.mod_lines {
            let ml = m.to_ascii_lowercase();
            // 1. Physical Attack leech / Global Physical Damage on a "No Physical Damage" weapon build
            if profile.no_physical_damage {
                if ml.contains("leech") && ml.contains("physical attack damage") {
                    dead_mods.push(format!(
                        "{} \"{}\": \"{}\" (0 leech — {} deals No Physical Damage)",
                        item.slot, item.name, m, profile.no_phys_source
                    ));
                    dead_mod_is_high = true;
                } else if (ml.contains("increased global physical damage")
                    || (ml.contains("increased physical damage") && !item.slot.starts_with("Weapon")))
                    && !ml.contains("reduction")
                    && !ml.contains("taken")
                {
                    dead_mods.push(format!(
                        "{} \"{}\": \"{}\" (dead — {} deals No Physical Damage)",
                        item.slot, item.name, m, profile.no_phys_source
                    ));
                }
            }

            // 2. Spell Damage on an Attack build, or Attack mods on a Spellcaster (on Rare gear/jewels)
            if item.rarity == "RARE" {
                if !profile.is_spellcaster && ml.contains("increased spell damage") {
                    dead_mods.push(format!(
                        "{} \"{}\": \"{}\" (dead prefix on attack build)",
                        item.slot, item.name, m
                    ));
                } else if profile.is_spellcaster
                    && (ml.contains("damage to attacks")
                        || (ml.contains("leech") && ml.contains("physical attack damage")))
                {
                    dead_mods.push(format!(
                        "{} \"{}\": \"{}\" (dead mod on spellcaster)",
                        item.slot, item.name, m
                    ));
                }
            }

            // 3. Critical Damage Bonus on a non-crit build (<=10% crit) on Rare gear/jewels
            if profile.is_non_crit
                && item.rarity == "RARE"
                && ml.contains("critical damage bonus")
            {
                dead_mods.push(format!(
                    "{} \"{}\": \"{}\" (low value at {:.1}% Crit Chance)",
                    item.slot, item.name, m, profile.crit_chance
                ));
            }

            // 4. Tier-1 Thorns filler on endgame Rare gear
            if char_level >= 85 && item.rarity == "RARE" && ml.contains("physical thorns damage") {
                dead_mods.push(format!(
                    "{} \"{}\": \"{}\" (wasted prefix slot)",
                    item.slot, item.name, m
                ));
            }
        }
    }

    if !dead_mods.is_empty() {
        tips.push(OptimizationTip {
            severity: if dead_mod_is_high || dead_mods.len() >= 3 {
                TipSeverity::High
            } else {
                TipSeverity::Medium
            },
            category: TipCategory::Damage,
            title: format!(
                "{} Dead / Mismatched Mod(s) Detected Across Equipped Gear & Jewels",
                dead_mods.len()
            ),
            detail: String::new(),
            items: dead_mods,
            action: if profile.no_physical_damage {
                format!(
                    "Replace these wasted affixes with {} Damage, Attack Speed, Maximum Life, or Fire/Elemental Penetration (note: Physical Attack Leech does nothing with {}).",
                    profile.dominant_element.unwrap_or("Elemental"),
                    profile.no_phys_source
                )
            } else if profile.is_spellcaster {
                "Replace dead attack affixes on rare pieces/jewels with Spell/Elemental Damage, Cast Speed, +Skill Levels, or Energy Shield/Life."
                    .to_string()
            } else {
                "Replace dead spell/thorns/non-crit affixes with flat/increased Attack Damage, Attack Speed, Maximum Life, or +Melee/Attack Skill Levels."
                    .to_string()
            },
            estimated_cost: None,
            cost_tier: Some(CostTier::MidUpgrade),
            trade_url: None,
            source_tag: "dead_mods",
        });
    }

    // -----------------------------------------------------------------------
    // B. PlayerStat-based Survivability & Damage Checks (only when stats exist)
    // -----------------------------------------------------------------------
    if has_stats {
        let elem_res = [
            ("Fire", "FireResist", "FireResistOverCap", "fire resistance"),
            ("Cold", "ColdResist", "ColdResistOverCap", "cold resistance"),
            ("Lightning", "LightningResist", "LightningResistOverCap", "lightning resistance"),
        ];
        let mut uncapped = Vec::new();
        let mut low_overcap = Vec::new();
        let mut wasted_res_runes = Vec::new();
        let mut excess_overcaps = Vec::new();
        let overcap_target = if flags.is_hc { 25.0 } else { 15.0 };
        let excess_thresh = if flags.is_hc { 55.0 } else { 40.0 };

        for (label, res_key, oc_key, res_phrase) in elem_res {
            if let Some(val) = snapshot.stat(res_key) {
                if val < 75.0 {
                    uncapped.push(format!("{label} {val:.0}% (need +{:.0}%)", 75.0 - val));
                } else if let Some(oc) = snapshot.stat(oc_key) {
                    if oc < overcap_target {
                        low_overcap.push((label, oc));
                    } else {
                        // Check if any socketed rune is granting this already heavily-overcapped resist!
                        for g in &snapshot.gear {
                            if g.mirrored {
                                continue;
                            }
                            for rl in &g.rune_lines {
                                let rll = rl.to_ascii_lowercase();
                                if rll.contains(res_phrase) && !rll.contains("maximum") {
                                    let amt = parse_first_percent(rl).unwrap_or(15.0);
                                    if oc - amt >= overcap_target + 10.0 {
                                        wasted_res_runes.push(format!(
                                            "{} \"{}\": \"{}\" ({label} is +{oc:.0}% overcapped — still +{:.0}% without it)",
                                            g.slot,
                                            g.name,
                                            rl,
                                            oc - amt
                                        ));
                                    }
                                }
                            }
                        }

                        if oc >= excess_thresh {
                            // Find which gear slots carry redundant resistance mods for this element
                            let sources: Vec<String> = snapshot
                                .gear
                                .iter()
                                .filter(|g| {
                                    g.rarity == "RARE"
                                        && g.mod_lines.iter().any(|m| {
                                            let ml = m.to_ascii_lowercase();
                                            (ml.contains(res_phrase)
                                                || ml.contains("to all elemental resistances"))
                                                && !ml.contains("maximum")
                                        })
                                })
                                .map(|g| g.slot.clone())
                                .collect();
                            let src_note = if sources.is_empty() {
                                String::new()
                            } else {
                                format!(" (on {})", sources.join(", "))
                            };
                            excess_overcaps.push(format!("{label} +{oc:.0}%{src_note}"));
                        }
                    }
                }
            }
        }

        if !uncapped.is_empty() {
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["greater desert rune", "greater glacial rune", "greater storm rune"],
                Some("rune"),
                1.0,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::High,
                category: TipCategory::Survivability,
                title: "Uncapped Elemental Resistance".to_string(),
                detail: "Taking uncapped elemental damage multiplies incoming hits dramatically in endgame maps and pinnacle encounters.".to_string(),
                items: uncapped,
                action: if flags.is_ssf {
                    "Socket Greater Desert/Glacial/Storm Runes in armour sockets or reforge a Ring/Boot/Belt suffix to hit 75%."
                } else {
                    "Socket Greater Desert/Glacial/Storm Runes or upgrade a Ring/Belt with high dual elemental resistance."
                }
                .to_string(),
                estimated_cost: cost,
                cost_tier: tier,
                trade_url: make_trade(Some("accessory.ring"), None, None),
                source_tag: "resistances",
            });
        } else if !low_overcap.is_empty() {
            let oc_items: Vec<String> = low_overcap
                .iter()
                .map(|(l, oc)| format!("{l} (+{oc:.0}% overcap)"))
                .collect();
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["greater desert rune", "greater glacial rune", "greater storm rune"],
                Some("rune"),
                1.0,
            );
            tips.push(OptimizationTip {
                severity: if flags.is_hc {
                    TipSeverity::High
                } else {
                    TipSeverity::Medium
                },
                category: TipCategory::Survivability,
                title: "Low Elemental Resistance Overcap".to_string(),
                detail: format!(
                    "Exposure and Elemental Weakness curses can drop you below 75% (target >= +{:.0}% overcap in {}).",
                    overcap_target,
                    flags.mode_badge()
                ),
                items: oc_items,
                action: "Add 15-25% buffer resistance via a Ring/Belt suffix upgrade or a Greater Resistance Rune.".to_string(),
                estimated_cost: cost,
                cost_tier: tier,
                trade_url: None,
                source_tag: "overcap",
            });
        }

        // Wasted Resistance Rune (instant free swap!)
        if !wasted_res_runes.is_empty() {
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["greater body rune", "perfect body rune", "greater iron rune"],
                Some("body rune"),
                wasted_res_runes.len() as f64,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::Medium,
                category: TipCategory::Survivability,
                title: format!(
                    "Wasted Resistance Rune(s) on Overcapped Element ({})",
                    wasted_res_runes.len()
                ),
                detail: String::new(),
                items: wasted_res_runes,
                action: "Overwrite the redundant resistance rune (PoE2 allows replacing socketed runes even on corrupted items) with a Greater/Perfect Body Rune (+Life), Iron Rune (+Armour), or offensive/utility Soul Core.".to_string(),
                estimated_cost: cost,
                cost_tier: tier.or(Some(CostTier::BudgetWin)),
                trade_url: None,
                source_tag: "wasted_rune",
            });
        }

        // Excess Elemental Overcap suffix waste
        if !excess_overcaps.is_empty() {
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: "Heavy Resistance Overcap — Free Suffix Budget".to_string(),
                detail: "You have far more elemental resistance than needed even for curses/exposure, tying up valuable gear suffixes:".to_string(),
                items: excess_overcaps,
                action: "Swap redundant resistance suffixes on those rare slots for Attack/Cast Speed, +Melee/Spell Skill Levels, Attributes, Chaos Resistance, or Damage suffixes.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::MidUpgrade),
                trade_url: None,
                source_tag: "excess_overcap",
            });
        }

        // Chaos Resistance (skip if CI)
        let life = snapshot.stat("Life").unwrap_or(0.0);
        let es = snapshot.stat("EnergyShield").unwrap_or(0.0);
        if !profile.is_ci {
            if let Some(chaos) = snapshot.stat("ChaosResist") {
                let target = if flags.is_hc { 70.0 } else { 60.0 };
                if chaos < target {
                    let sev = if chaos < 45.0 || (flags.is_hc && chaos < 65.0) {
                        TipSeverity::High
                    } else {
                        TipSeverity::Medium
                    };
                    let chaos_hit = snapshot
                        .stat("ChaosMaximumHitTaken")
                        .map(|v| format!(" (Chaos Max Hit: {:.0})", v))
                        .unwrap_or_default();
                    let (cost, tier) = lookup_price(
                        league_ctx,
                        flags.is_ssf,
                        &["soul core of tacati"],
                        Some("chaos"),
                        1.0,
                    );
                    tips.push(OptimizationTip {
                        severity: sev,
                        category: TipCategory::Survivability,
                        title: format!("Chaos Resistance is {chaos:.0}%{chaos_hit}"),
                        detail: format!(
                            "Chaos damage bypasses Energy Shield (without CI) and spikes hard in high-tier maps/Ritual/Breach (target >= {target:.0}% for {}).",
                            flags.mode_badge()
                        ),
                        items: Vec::new(),
                        action: if flags.is_ssf {
                            "Craft Chaos Resistance onto an Amethyst Ring, Belt, or Gloves, or farm Trial of Chaos for Chaos Res Soul Cores."
                        } else {
                            "Add Chaos Resistance on an Amethyst Ring/Belt or socket a Chaos Resistance Soul Core (e.g. Soul Core of Tacati)."
                        }
                        .to_string(),
                        estimated_cost: cost,
                        cost_tier: tier,
                        trade_url: make_trade(None, Some("Amethyst Ring"), None),
                        source_tag: "chaos_res",
                    });
                }
            }
        }

        // Physical Maximum Hit Taken (compared directly against Elemental/Chaos max hits)
        if char_level >= 70 {
            if let Some(phys_hit) = snapshot.stat("PhysicalMaximumHitTaken") {
                let warn_thresh = if flags.is_hc { 8000.0 } else { 5500.0 };
                let high_thresh = if flags.is_hc { 6000.0 } else { 3500.0 };
                if phys_hit > 0.0 && phys_hit < warn_thresh {
                    let armour = snapshot.stat("Armour").unwrap_or(0.0);
                    let block = snapshot.stat("EffectiveBlockChance").unwrap_or(0.0);
                    let ele_max = [
                        snapshot.stat("FireMaximumHitTaken").unwrap_or(0.0),
                        snapshot.stat("ColdMaximumHitTaken").unwrap_or(0.0),
                        snapshot.stat("LightningMaximumHitTaken").unwrap_or(0.0),
                    ]
                    .into_iter()
                    .fold(0.0_f64, f64::max);
                    let gap_note = if ele_max > phys_hit * 1.8 {
                        format!(
                            "Physical Max Hit ({:.0}) is your weakest defence — under half your Elemental Max Hit ({:.0}).",
                            phys_hit, ele_max
                        )
                    } else {
                        format!(
                            "Physical hits bypass elemental resistances, leaving you exposed to heavy slams in {}.",
                            flags.mode_badge()
                        )
                    };
                    let mut levers = Vec::new();
                    if life < 3000.0 && !profile.is_ci {
                        levers.push(format!("push Life above 3,000+ (currently {:.0})", life));
                    }
                    if let Some(helm) = snapshot.gear.iter().find(|g| g.slot == "Helmet" && g.rune_sockets == 0 && can_have_artificer_socket(g)) {
                        levers.push(format!("Artificer-socket Helmet \"{}\" for +Life/Armour", helm.name));
                    }
                    if block > 0.0 && block < 50.0 {
                        levers.push(format!("push Block from {:.0}% toward 50%+", block));
                    }
                    if levers.is_empty() {
                        levers.push("scale flat Life/ES, Physical Damage Taken as Elemental, or higher Body Armour/Shield base Armour".to_string());
                    }
                    tips.push(OptimizationTip {
                        severity: if phys_hit < high_thresh {
                            TipSeverity::High
                        } else {
                            TipSeverity::Medium
                        },
                        category: TipCategory::Survivability,
                        title: format!(
                            "Physical Max Hit Bottleneck: {:.0} (Life {:.0}, Armour {:.0})",
                            phys_hit, life, armour
                        ),
                        detail: gap_note,
                        items: levers,
                        action: "Address one or more of the physical mitigation levers above to close the gap against elemental max hit.".to_string(),
                        estimated_cost: None,
                        cost_tier: None,
                        trade_url: None,
                        source_tag: "phys_max_hit",
                    });
                }
            }
        }

        // Combined Life + ES Pool (gated on Life stat present)
        if snapshot.stat("Life").is_some() {
            let pool = if profile.is_ci { es } else { life + es };
            let pool_target = if flags.is_hc { 3200.0 } else { 2200.0 };
            if char_level >= 80 && pool > 0.0 && pool < pool_target {
                let (cost, tier) = if profile.is_ci {
                    lookup_price(league_ctx, flags.is_ssf, &[], Some("energy shield"), 1.0)
                } else {
                    lookup_price(league_ctx, flags.is_ssf, &["greater body rune"], Some("body rune"), 1.0)
                };
                tips.push(OptimizationTip {
                    severity: if flags.is_hc {
                        TipSeverity::High
                    } else {
                        TipSeverity::Medium
                    },
                    category: TipCategory::Survivability,
                    title: format!(
                        "Low Hit Pool for Lv {char_level}: {:.0} (Life {:.0} + ES {:.0})",
                        pool, life, es
                    ),
                    detail: format!(
                        "Aim for at least {:.0}+ effective pool in {} endgame to survive burst damage.",
                        pool_target,
                        flags.mode_badge()
                    ),
                    items: Vec::new(),
                    action: if profile.is_ci {
                        "Scale high flat/percentage Energy Shield on Body Armour, Helmet, Focus/Shield, and Amulet."
                    } else {
                        "Prioritise T1-T2 flat maximum Life prefixes on Helmet, Body Armour, Belt, Boots, and Rings, plus % Life nodes or Greater Body Runes."
                    }
                    .to_string(),
                    estimated_cost: cost,
                    cost_tier: tier,
                    trade_url: None,
                    source_tag: "hit_pool",
                });
            }
        }

        // Unique Block-to-Damage Synergy (e.g. Chernobog's Pillar)
        if let Some(ref item_name) = profile.block_damage_item {
            if let Some(block) = snapshot.stat("EffectiveBlockChance") {
                if block < 50.0 {
                    tips.push(OptimizationTip {
                        severity: TipSeverity::Medium,
                        category: TipCategory::Damage,
                        title: format!(
                            "{item_name} Block Scaling at {block:.0}% (Double-Dips DPS + Survivability)"
                        ),
                        detail: format!(
                            "{item_name} grants +1% of Damage as Extra Fire Damage per 1% Chance to Block — every additional % of Block boosts both damage and mitigation."
                        ),
                        items: Vec::new(),
                        action: "Scale Block Chance toward cap via passive tree Block clusters, jewels with % increased Block Chance, or high-Block shield/idol setups.".to_string(),
                        estimated_cost: None,
                        cost_tier: Some(CostTier::MidUpgrade),
                        trade_url: None,
                        source_tag: "block_synergy",
                    });
                }
            }
        }

        // Spirit Over-Reservation
        if let Some(unres_spirit) = snapshot.stat("SpiritUnreserved") {
            if unres_spirit < -0.5 {
                let total_spirit = snapshot.stat("Spirit").unwrap_or(0.0);
                tips.push(OptimizationTip {
                    severity: TipSeverity::High,
                    category: TipCategory::Damage,
                    title: format!("Spirit Over-Reserved ({unres_spirit:.0} of {total_spirit:.0} Spirit)"),
                    detail: "Negative unreserved Spirit means one or more persistent buffs/auras/triggers in your skill setup cannot activate in-game.".to_string(),
                    items: Vec::new(),
                    action: "Add +Spirit on Amulet, Body Armour, or Sceptre, or trim support gems on persistent Spirit skills to get >= 0 unreserved Spirit.".to_string(),
                    estimated_cost: None,
                    cost_tier: None,
                    trade_url: None,
                    source_tag: "spirit",
                });
            }
        }

        // Hit Chance (Attack builds only)
        if !profile.is_spellcaster {
            if let Some(hit) = snapshot.stat("HitChance") {
                if hit > 0.0 && hit < 99.5 {
                    tips.push(OptimizationTip {
                        severity: if hit < 95.0 {
                            TipSeverity::High
                        } else {
                            TipSeverity::Medium
                        },
                        category: TipCategory::Damage,
                        title: format!("Attack Hit Chance is {hit:.1}% (Below 100%)"),
                        detail: "Every missed attack directly cuts DPS and breaks crit/ailment uptime (crits roll accuracy twice).".to_string(),
                        items: Vec::new(),
                        action: "Add flat Accuracy Rating on Gloves/Rings/Helmet, take nearby Accuracy passives, or check Dexterity scaling to reach 100%.".to_string(),
                        estimated_cost: None,
                        cost_tier: None,
                        trade_url: None,
                        source_tag: "accuracy",
                    });
                }
            }
        }

        // Tight Attribute Margins (gear-swap safety warning)
        let mut tight_attrs = Vec::new();
        for (lbl, cur_k, req_k) in [
            ("Str", "Str", "ReqStr"),
            ("Dex", "Dex", "ReqDex"),
            ("Int", "Int", "ReqInt"),
        ] {
            if let (Some(cur), Some(req)) = (snapshot.stat(cur_k), snapshot.stat(req_k)) {
                if req > 0.0 && cur >= req && (cur - req) <= 5.0 {
                    tight_attrs.push(format!("{lbl} {:.0}/{:.0} (+{:.0})", cur, req, cur - req));
                }
            }
        }
        if !tight_attrs.is_empty() {
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Survivability,
                title: "Tight Attribute Margin(s)".to_string(),
                detail: "You have <= 5 spare attribute points above gear/gem requirements — replacing an item with Attributes could disable skills or gear:".to_string(),
                items: tight_attrs,
                action: "Keep attribute requirements in mind before replacing attribute-bearing rings, body armour, or helmet (or keep a passive travel node ready to swap).".to_string(),
                estimated_cost: None,
                cost_tier: None,
                trade_url: None,
                source_tag: "attr_margin",
            });
        }
    }

    // -----------------------------------------------------------------------
    // C. Skills & Support Gems Audit (Main + Secondary Active/Buff Gems)
    // -----------------------------------------------------------------------
    let main_grp = snapshot
        .skill_groups
        .iter()
        .find(|sg| sg.is_main && sg.enabled)
        .or_else(|| {
            snapshot
                .skill_groups
                .iter()
                .filter(|sg| sg.enabled && sg.gems.len() >= 2)
                .max_by_key(|sg| sg.gems.len())
        });

    if let Some(mg) = main_grp {
        // Skip Uncut Skill Gem / Gemcutter checks for weapon-innate or item-granted skills (`slot.is_some()`).
        if mg.slot.is_none() {
            if let Some(main_gem) = mg
                .gems
                .iter()
                .find(|g| !g.is_support && !g.is_granted && g.enabled)
            {
                let needs_qual = main_gem.quality < 20;
                let needs_lvl = char_level >= 85 && main_gem.level < 20;
                if needs_qual || needs_lvl {
                    let mut gaps = Vec::new();
                    if needs_lvl {
                        gaps.push(format!("Lv {} (target 20)", main_gem.level));
                    }
                    if needs_qual {
                        gaps.push(format!("{}% Quality (target 20%)", main_gem.quality));
                    }
                    let (cost, tier) = if needs_lvl {
                        lookup_price(
                            league_ctx,
                            flags.is_ssf,
                            &["uncut skill gem (level 20)"],
                            Some("uncut skill gem (level 20)"),
                            1.0,
                        )
                    } else {
                        lookup_price(
                            league_ctx,
                            flags.is_ssf,
                            &["gemcutter's prism"],
                            Some("gemcutter"),
                            (20 - main_gem.quality) as f64 / 5.0,
                        )
                    };
                    tips.push(OptimizationTip {
                        severity: TipSeverity::Medium,
                        category: TipCategory::Damage,
                        title: format!(
                            "Main Skill \"{}\" Under-Upgraded: {}",
                            main_gem.name,
                            gaps.join(", ")
                        ),
                        detail: "Gem level and 20% quality are among the highest-efficiency multipliers for your primary damage skill.".to_string(),
                        items: Vec::new(),
                        action: if needs_lvl && needs_qual {
                            "Upgrade to a Level 20 Uncut Skill Gem and apply Gemcutter's Prisms to reach 20% quality (then consider a Vaal corruption for 21/20)."
                        } else if needs_lvl {
                            "Upgrade to a Level 20 Uncut Skill Gem for a large base damage jump."
                        } else {
                            "Apply Gemcutter's Prisms to bring your main skill gem to 20% quality."
                        }
                        .to_string(),
                        estimated_cost: cost,
                        cost_tier: tier,
                        trade_url: None,
                        source_tag: "main_gem",
                    });
                }
            }
        }
    }

    // Secondary active & persistent buff skill gems below Lv 20 / 20% Q on Lv 88+ characters
    if char_level >= 88 {
        let mut sub_gems = Vec::new();
        for sg in &snapshot.skill_groups {
            if !sg.enabled || sg.is_main || sg.slot.is_some() {
                continue;
            }
            if let Some(g) = sg
                .gems
                .iter()
                .find(|g| !g.is_support && !g.is_granted && g.enabled)
            {
                if g.level < 20 || g.quality < 20 {
                    let mut tag = Vec::new();
                    if g.level < 20 {
                        tag.push(format!("Lv {}", g.level));
                    }
                    if g.quality < 20 {
                        tag.push(format!("{}% Q", g.quality));
                    }
                    sub_gems.push(format!("{} ({})", g.name, tag.join(", ")));
                }
            }
        }
        if !sub_gems.is_empty() {
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["uncut skill gem (level 20)", "uncut spirit gem (level 20)"],
                Some("uncut skill gem (level 20)"),
                1.0,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: format!(
                    "{} Active / Buff Gem(s) Below Lv 20 / 20% Q",
                    sub_gems.len()
                ),
                detail: String::new(),
                items: sub_gems,
                action: "Upgrade high-impact warcries, banners, heralds, and defensive persistent buffs to Lv 20 / 20% Quality (prioritising any Lv 18 gems first).".to_string(),
                estimated_cost: cost,
                cost_tier: tier,
                trade_url: None,
                source_tag: "secondary_gems",
            });
        }
    }

    // Tier-I support gems in main group + enabled active groups (skip inactive Weapon Set 3)
    let mut tier_one_entries = Vec::new();
    for sg in &snapshot.skill_groups {
        if !sg.enabled {
            continue;
        }
        if let Some(sl) = &sg.slot {
            if sl.contains("Set 3") || sl.contains("Swap") {
                continue;
            }
        }
        let parent = sg
            .gems
            .iter()
            .find(|g| !g.is_support && g.enabled)
            .map(|g| g.name.as_str())
            .unwrap_or("Skill");
        // Only flag main group or active 3+ gem setups
        if !sg.is_main && sg.gems.len() < 3 {
            continue;
        }
        let t1s: Vec<&str> = sg
            .gems
            .iter()
            .filter(|g| g.is_support && g.enabled && g.name.ends_with(" I"))
            .map(|g| g.name.as_str())
            .collect();
        if !t1s.is_empty() {
            tier_one_entries.push(format!("{parent}: {}", t1s.join(", ")));
        }
    }
    if !tier_one_entries.is_empty() {
        let on_main = main_grp
            .map(|mg| mg.gems.iter().any(|g| g.is_support && g.enabled && g.name.ends_with(" I")))
            .unwrap_or(false);
        tips.push(OptimizationTip {
            severity: if on_main {
                TipSeverity::Medium
            } else {
                TipSeverity::Low
            },
            category: TipCategory::Damage,
            title: format!("Tier-I Support Gem(s) Can Be Upgraded ({})", tier_one_entries.len()),
            detail: String::new(),
            items: tier_one_entries,
            action: "Upgrade Tier-I supports to their Tier II / III versions (e.g. Magnified Area II, Rapid Attacks II, Close Combat II) or stronger More-multiplier supports.".to_string(),
            estimated_cost: None,
            cost_tier: Some(CostTier::BudgetWin),
            trade_url: None,
            source_tag: "supports",
        });
    }

    // -----------------------------------------------------------------------
    // D. Gear, Sockets (S vs J!), Artificer's Orbs, Runes, Anoints, Catalysts, Flasks, Charms, Jewels
    // -----------------------------------------------------------------------
    // 1. Unanointed Amulet
    if let Some(amulet) = snapshot.gear.iter().find(|g| g.slot == "Amulet") {
        if !amulet.has_anoint && !amulet.corrupted && !amulet.mirrored {
            let (cost, tier) = lookup_price(league_ctx, flags.is_ssf, &[], Some("liquid"), 3.0);
            tips.push(OptimizationTip {
                severity: TipSeverity::High,
                category: TipCategory::Damage,
                title: format!("Amulet \"{}\" Has No Passive Anoint", amulet.name),
                detail: "Anointing an Amulet grants a full Notable passive anywhere on the tree (often +6-12% DPS or major survivability) with zero passive-point cost.".to_string(),
                items: Vec::new(),
                action: "Instill a high-value offensive or defensive Notable onto your Amulet using Delirium Emotions.".to_string(),
                estimated_cost: cost,
                cost_tier: tier,
                trade_url: None,
                source_tag: "anoint",
            });
        }
    }

    // 2. Empty Rune / Soul Core Sockets (`S` tokens ONLY — never `J` jewel sockets!)
    let empty_rune_slots: Vec<String> = snapshot
        .gear
        .iter()
        .filter(|g| !g.mirrored && g.rune_sockets > g.runes.len())
        .map(|g| format!("{} \"{}\" ({}/{})", g.slot, g.name, g.runes.len(), g.rune_sockets))
        .collect();
    if !empty_rune_slots.is_empty() {
        let has_major = snapshot.gear.iter().any(|g| {
            !g.mirrored
                && g.rune_sockets > g.runes.len()
                && (g.slot.starts_with("Weapon") || g.slot == "Body Armour")
        });
        let (cost, tier) = lookup_price(
            league_ctx,
            flags.is_ssf,
            &["greater iron rune", "greater body rune"],
            Some("greater"),
            empty_rune_slots.len() as f64,
        );
        tips.push(OptimizationTip {
            severity: if has_major {
                TipSeverity::High
            } else {
                TipSeverity::Medium
            },
            category: if has_major && !profile.is_spellcaster {
                TipCategory::Damage
            } else {
                TipCategory::Survivability
            },
            title: format!("Empty Rune / Soul Core Socket(s) ({})", empty_rune_slots.len()),
            detail: "Unused rune sockets leave free local weapon damage, maximum Life, or resistance stats on the table:".to_string(),
            items: empty_rune_slots,
            action: "Fill open weapon sockets with Greater/Perfect Runes or Soul Cores, and armour sockets with Life/Resistance/Armour Runes.".to_string(),
            estimated_cost: cost,
            cost_tier: tier,
            trade_url: None,
            source_tag: "empty_runes",
        });
    }

    // 3. Empty Item-Embedded Jewel Sockets (`J` tokens, e.g. Bejewelled weapon/armour)
    let empty_item_jewel_slots: Vec<String> = snapshot
        .gear
        .iter()
        .filter(|g| g.jewel_sockets > g.filled_jewel_sockets)
        .map(|g| {
            format!(
                "{} \"{}\" ({}/{})",
                g.slot, g.name, g.filled_jewel_sockets, g.jewel_sockets
            )
        })
        .collect();
    if !empty_item_jewel_slots.is_empty() {
        tips.push(OptimizationTip {
            severity: TipSeverity::High,
            category: TipCategory::Damage,
            title: format!("Empty Item Jewel Socket(s) ({})", empty_item_jewel_slots.len()),
            detail: "Your Bejewelled gear has an empty Jewel socket (J) — slotting a jewel gives direct damage and survivability:".to_string(),
            items: empty_item_jewel_slots,
            action: "Socket a 3-4 mod Rare Ruby/Emerald/Sapphire Jewel matching your build's damage and defensive needs.".to_string(),
            estimated_cost: None,
            cost_tier: None,
            trade_url: make_trade(Some("jewel"), None, None),
            source_tag: "empty_item_jewel",
        });
    }

    // 4. Missing Artificer's Orb Rune Socket on uncorrupted socketable gear (e.g. 0-socket Helmet!)
    let unsocketed_gear: Vec<String> = snapshot
        .gear
        .iter()
        .filter(|g| can_have_artificer_socket(g) && g.rune_sockets == 0 && g.jewel_sockets == 0)
        .map(|g| format!("{} \"{}\"", g.slot, g.name))
        .collect();
    if !unsocketed_gear.is_empty() {
        let (cost, tier) = lookup_price(
            league_ctx,
            flags.is_ssf,
            &["artificer's orb"],
            Some("artificer"),
            unsocketed_gear.len() as f64,
        );
        tips.push(OptimizationTip {
            severity: TipSeverity::Medium,
            category: TipCategory::Survivability,
            title: format!("Missing Rune Socket(s) — Use Artificer's Orb ({})", unsocketed_gear.len()),
            detail: "These uncorrupted pieces have 0 sockets; adding a Rune socket with an Artificer's Orb unlocks a free Greater/Perfect Rune or Soul Core slot:".to_string(),
            items: unsocketed_gear,
            action: "Use an Artificer's Orb on each unsocketed piece and socket a Greater/Perfect Body Rune (+Life), Iron Rune, or Soul Core.".to_string(),
            estimated_cost: cost,
            cost_tier: tier.or(Some(CostTier::BudgetWin)),
            trade_url: None,
            source_tag: "missing_artificer_socket",
        });
    }

    // 5. Low-tier basic runes on Lv 80+ gear (excludes Greater / Perfect / Masterwork / Ancient / Soul Core)
    if char_level >= 80 {
        let basic_rune_slots: Vec<String> = snapshot
            .gear
            .iter()
            .filter_map(|g| {
                if g.mirrored {
                    return None;
                }
                let lows: Vec<&str> = g
                    .runes
                    .iter()
                    .filter(|r| is_basic_low_rune(r))
                    .map(String::as_str)
                    .collect();
                if lows.is_empty() {
                    None
                } else {
                    Some(format!("{} ({})", g.slot, lows.join(", ")))
                }
            })
            .collect();
        if !basic_rune_slots.is_empty() {
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["greater iron rune", "greater body rune"],
                Some("greater"),
                basic_rune_slots.len() as f64,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: format!("Basic-Tier Rune(s) Equipped ({})", basic_rune_slots.len()),
                detail: "Standard runes can be directly overwritten in PoE2 with Greater/Perfect Runes or high-impact Soul Cores:".to_string(),
                items: basic_rune_slots,
                action: "Replace basic runes with Greater/Perfect Runes or Soul Cores matching your build.".to_string(),
                estimated_cost: cost,
                cost_tier: tier,
                trade_url: None,
                source_tag: "basic_runes",
            });
        }
    }

    // 6. Attack Weapon Quality < 20%
    if !profile.is_spellcaster {
        let low_q_weapons: Vec<String> = snapshot
            .gear
            .iter()
            .filter(|g| {
                g.slot.starts_with("Weapon")
                    && !is_caster_weapon(g)
                    && !is_shield_or_offhand(g)
                    && !g.corrupted
                    && !g.mirrored
                    && g.quality < 20
            })
            .map(|g| format!("{} \"{}\" ({}%)", g.slot, g.name, g.quality))
            .collect();
        if !low_q_weapons.is_empty() {
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["blacksmith's whetstone"],
                Some("whetstone"),
                4.0,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::Medium,
                category: TipCategory::Damage,
                title: format!("Weapon Quality Below 20% ({})", low_q_weapons.len()),
                detail: "Weapon quality in PoE2 is a local multiplicative boost to base physical weapon damage:".to_string(),
                items: low_q_weapons,
                action: "Apply Blacksmith's Whetstones to reach 20% quality on your active attack weapon(s).".to_string(),
                estimated_cost: cost,
                cost_tier: tier.or(Some(CostTier::BudgetWin)),
                trade_url: None,
                source_tag: "weapon_quality",
            });
        }
    }

    // 7. Empty Passive-Tree Jewel Sockets
    if snapshot.empty_jewel_sockets > 0 {
        tips.push(OptimizationTip {
            severity: TipSeverity::High,
            category: TipCategory::Damage,
            title: format!(
                "{} Empty Jewel Socket(s) on Passive Tree",
                snapshot.empty_jewel_sockets
            ),
            detail: "You have allocated jewel socket node(s) with no jewel socketed — a large wasted DPS/survivability slot.".to_string(),
            items: Vec::new(),
            action: if flags.is_ssf {
                "Socket a Rare Ruby/Emerald/Sapphire Jewel with damage + defence mods, or unallocate the socket node."
            } else {
                "Socket a 3-4 mod Rare Jewel (or Pale Sovereign's Demand / Time-Lost Jewel) into every allocated socket."
            }
            .to_string(),
            estimated_cost: None,
            cost_tier: None,
            trade_url: make_trade(Some("jewel"), None, None),
            source_tag: "empty_jewel",
        });
    }

    // 8. Charms Audit (distinguish Normal unrolled vs low-quality Magic/Unique vs ES-charm on 0-ES build!)
    if flags.is_hc && snapshot.charms.is_empty() && char_level >= 50 {
        tips.push(OptimizationTip {
            severity: TipSeverity::High,
            category: TipCategory::Survivability,
            title: "No Charms Equipped in Hardcore".to_string(),
            detail: "Freeze/Bleed/Stun charms prevent sudden Hardcore deaths from lockouts.".to_string(),
            items: Vec::new(),
            action: "Equip Magic Thawing (Freeze) and Staunching (Bleed) Charms with 20% quality.".to_string(),
            estimated_cost: None,
            cost_tier: Some(CostTier::BudgetWin),
            trade_url: None,
            source_tag: "charms_missing_hc",
        });
    } else {
        let normal_charms: Vec<String> = snapshot
            .charms
            .iter()
            .filter(|c| c.rarity == "NORMAL")
            .map(|c| format!("{} \"{}\" ({}% Q)", c.slot, c.name, c.quality))
            .collect();
        if !normal_charms.is_empty() {
            tips.push(OptimizationTip {
                severity: if flags.is_hc {
                    TipSeverity::High
                } else {
                    TipSeverity::Medium
                },
                category: TipCategory::Survivability,
                title: format!("Normal-Rarity Charm(s) Missing Affixes ({})", normal_charms.len()),
                detail: "Normal charms miss 2 Magic affixes (increased duration, reduced charges used, charge gain):".to_string(),
                items: normal_charms,
                action: "Use Transmutation + Augmentation (or roll for Charges Gained / Duration) and quality them to 20%.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::BudgetWin),
                trade_url: None,
                source_tag: "charms_normal",
            });
        }

        let low_q_charms: Vec<String> = snapshot
            .charms
            .iter()
            .filter(|c| c.rarity != "NORMAL" && !c.corrupted && !c.mirrored && c.quality < 20)
            .map(|c| format!("{} \"{}\" ({}% Q)", c.slot, c.name, c.quality))
            .collect();
        if !low_q_charms.is_empty() {
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                &["glassblower's bauble"],
                Some("bauble"),
                4.0,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Survivability,
                title: format!("Charm Quality Below 20% ({})", low_q_charms.len()),
                detail: "20% charm quality extends trigger duration (freeze/fire/lightning protection and uptime) for pennies:".to_string(),
                items: low_q_charms,
                action: "Apply Glassblower's Baubles to bring your equipped Magic/Unique charms to 20% quality.".to_string(),
                estimated_cost: cost,
                cost_tier: tier.or(Some(CostTier::BudgetWin)),
                trade_url: None,
                source_tag: "charms_quality",
            });
        }

        if has_stats && !profile.has_es {
            let es_charms: Vec<String> = snapshot
                .charms
                .iter()
                .filter(|c| {
                    c.mod_lines
                        .iter()
                        .any(|m| m.to_ascii_lowercase().contains("energy shield recharge"))
                })
                .map(|c| format!("{} \"{}\"", c.slot, c.name))
                .collect();
            if !es_charms.is_empty() {
                tips.push(OptimizationTip {
                    severity: TipSeverity::Low,
                    category: TipCategory::Survivability,
                    title: format!("Energy Shield Charm on 0-ES Build ({})", es_charms.len()),
                    detail: "Its Energy Shield Recharge effect does nothing with 0 Energy Shield (only the base Thawing freeze protection applies):".to_string(),
                    items: es_charms,
                    action: "Consider swapping to a well-rolled Magic Thawing Charm (Increased Duration + Charges Gained) for higher uptime.".to_string(),
                    estimated_cost: None,
                    cost_tier: Some(CostTier::BudgetWin),
                    trade_url: None,
                    source_tag: "charm_es_mismatch",
                });
            }
        }
    }

    // 9. Flask quality < 20%
    let low_flasks: Vec<String> = snapshot
        .flasks
        .iter()
        .filter(|f| !f.corrupted && !f.mirrored && f.quality < 20)
        .map(|f| format!("{} ({}% Q)", f.slot, f.quality))
        .collect();
    if !low_flasks.is_empty() {
        let (cost, tier) = lookup_price(
            league_ctx,
            flags.is_ssf,
            &["glassblower's bauble"],
            Some("bauble"),
            2.0,
        );
        tips.push(OptimizationTip {
            severity: TipSeverity::Low,
            category: TipCategory::Survivability,
            title: format!("Flask Quality Below 20% ({})", low_flasks.len()),
            detail: "20% flask quality directly boosts Life/Mana recovery per use at negligible cost:".to_string(),
            items: low_flasks,
            action: "Apply Glassblower's Baubles to bring your active flasks to 20% quality.".to_string(),
            estimated_cost: cost,
            cost_tier: tier.or(Some(CostTier::BudgetWin)),
            trade_url: None,
            source_tag: "flasks",
        });
    }

    // 10. Open Rare Affix Slots
    let open_affix_slots: Vec<String> = snapshot
        .gear
        .iter()
        .filter(|g| {
            g.rarity == "RARE"
                && !g.corrupted
                && !g.mirrored
                && (g.open_prefixes + g.open_suffixes) > 0
        })
        .map(|g| format!("{} \"{}\" (+{}P/+{}S)", g.slot, g.name, g.open_prefixes, g.open_suffixes))
        .collect();
    if !open_affix_slots.is_empty() {
        let (cost, tier) = lookup_price(
            league_ctx,
            flags.is_ssf,
            &["exalted orb"],
            None,
            open_affix_slots.len() as f64,
        );
        tips.push(OptimizationTip {
            severity: TipSeverity::Medium,
            category: TipCategory::Damage,
            title: format!("Open Rare Affix Slot(s) ({})", open_affix_slots.len()),
            detail: "Rare items with empty prefix/suffix slots can gain extra stats (and potentially another Pale Sovereign Affinity tag!):".to_string(),
            items: open_affix_slots,
            action: "Fill open affixes with Exalted Orbs (or targeted Omens for endgame items).".to_string(),
            estimated_cost: cost,
            cost_tier: tier.or(Some(CostTier::BudgetWin)),
            trade_url: None,
            source_tag: "open_affixes",
        });
    }

    // 11. Targeted Breach Catalysts on Uncatalyzed Jewelry (Lv 85+)
    if char_level >= 85 {
        let uncatalyzed: Vec<String> = snapshot
            .gear
            .iter()
            .filter(|g| {
                !g.corrupted
                    && !g.mirrored
                    && !g.has_catalyst
                    && (g.slot == "Amulet" || g.slot.starts_with("Ring"))
            })
            .map(|g| format!("{} \"{}\"", g.slot, g.name))
            .collect();
        if !uncatalyzed.is_empty() {
            let (cat_advice, cat_price_keys): (&str, &[&str]) = match profile.dominant_element {
                Some("Fire") => (
                    "Apply Xoph's / Pyre (Fire), Flesh (Life), or Reaver (Attack) Catalysts to scale flat Fire damage and Life by +20%.",
                    &["xoph's catalyst", "flesh catalyst", "reaver catalyst", "adaptive catalyst"],
                ),
                Some("Cold") => (
                    "Apply Tul's (Cold), Flesh (Life), or Neural (ES/Mana) Catalysts to scale Cold damage and defences by +20%.",
                    &["tul's catalyst", "flesh catalyst", "adaptive catalyst"],
                ),
                Some("Lightning") => (
                    "Apply Esh's (Lightning), Flesh (Life), or Neural Catalysts to scale Lightning damage and defences by +20%.",
                    &["esh's catalyst", "flesh catalyst", "adaptive catalyst"],
                ),
                Some("Chaos") => (
                    "Apply Chayula's (Chaos) or Flesh (Life) Catalysts to scale Chaos mods and Life by +20%.",
                    &["chayula's catalyst", "flesh catalyst", "adaptive catalyst"],
                ),
                _ => (
                    "Apply Flesh (Life), Reaver (Attack), Neural (ES/Mana), or Adaptive Catalysts to scale key jewelry mods by +20%.",
                    &["flesh catalyst", "reaver catalyst", "adaptive catalyst"],
                ),
            };
            let (cost, tier) = lookup_price(
                league_ctx,
                flags.is_ssf,
                cat_price_keys,
                Some("catalyst"),
                10.0,
            );
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: format!("Uncatalyzed Jewelry — 0% Quality ({})", uncatalyzed.len()),
                detail: "Uncorrupted Rings and Amulets can gain up to 20% targeted mod scaling from Breach Catalysts:".to_string(),
                items: uncatalyzed,
                action: cat_advice.to_string(),
                estimated_cost: cost,
                cost_tier: tier,
                trade_url: None,
                source_tag: "catalysts",
            });
        }
    }

    // -----------------------------------------------------------------------
    // E. Pale Sovereign's Demand Synergy & Build-Relevant +1 Slot Breakpoints
    // -----------------------------------------------------------------------
    if let Some(slot) = &report.equipped_pale_sovereign_slot {
        let cat = affinity_catalog();
        for aff_key in &report.equipped_pale_sovereign_affinities {
            if let Some(entry) = cat.get(aff_key) {
                let cnt = report.tag_to_slots.get(&entry.tag).map(Vec::len).unwrap_or(0);
                let cap = entry.tier.cap();
                if cnt < cap {
                    let missing = cap - cnt;
                    let candidate_slots: Vec<&str> = report
                        .active_slots
                        .iter()
                        .filter(|s| !s.tags.contains(&entry.tag))
                        .map(|s| s.slot.as_str())
                        .collect();
                    tips.push(OptimizationTip {
                        severity: TipSeverity::High,
                        category: TipCategory::Damage,
                        title: format!(
                            "Pale Sovereign ({slot}): {} {} is {cnt}/{cap}",
                            entry.tier.label(),
                            entry.name
                        ),
                        detail: format!(
                            "Your equipped diamond's {} needs {missing} more equipped item(s) with a {} mod to unlock its full tier bonuses.",
                            entry.name,
                            tag_display(&entry.tag)
                        ),
                        items: Vec::new(),
                        action: format!(
                            "Add a {} mod to one of these open slots: {}.",
                            tag_display(&entry.tag),
                            candidate_slots.join(", ")
                        ),
                        estimated_cost: None,
                        cost_tier: None,
                        trade_url: None,
                        source_tag: "pale_sovereign_equipped",
                    });
                }
            }
        }
    }

    let mut near_greater = Vec::new();
    let mut near_moderate = Vec::new();
    let mut dominant_hit = false;
    for &(tag_key, tag_lbl) in WIKI_TAG_ORDER {
        let cnt = report.tag_to_slots.get(tag_key).map(Vec::len).unwrap_or(0);
        let is_dom = profile
            .dominant_element
            .map(|e| e.eq_ignore_ascii_case(tag_lbl))
            .unwrap_or(false);
        if cnt == 6 {
            if is_dom {
                dominant_hit = true;
            }
            let missing_slots: Vec<&str> = report
                .active_slots
                .iter()
                .filter(|s| !s.tags.contains(tag_key))
                .map(|s| s.slot.as_str())
                .take(4)
                .collect();
            let entry_str = format!("{tag_lbl} (6/7 — add on {})", missing_slots.join("/"));
            if is_dom {
                near_greater.insert(0, entry_str);
            } else {
                near_greater.push(entry_str);
            }
        } else if cnt == 4 {
            near_moderate.push(format!("{tag_lbl} (4/5)"));
        }
    }
    if !near_greater.is_empty() {
        tips.push(OptimizationTip {
            severity: if dominant_hit {
                TipSeverity::Medium
            } else {
                TipSeverity::Low
            },
            category: TipCategory::Damage,
            title: "Pale Sovereign Breakpoint: 1 Gear Slot from Greater Cap (7/7)".to_string(),
            detail: "Near-capped Greater Affinity tags:".to_string(),
            items: near_greater,
            action: "Adding just 1 matching mod on an eligible slot unlocks full 7/7 Greater Affinity scaling on a Pale Sovereign's Demand.".to_string(),
            estimated_cost: None,
            cost_tier: None,
            trade_url: make_trade(None, Some("Diamond"), Some("Pale Sovereign's Demand")),
            source_tag: "pale_sovereign_breakpoint",
        });
    } else if !near_moderate.is_empty() {
        tips.push(OptimizationTip {
            severity: TipSeverity::Low,
            category: TipCategory::Damage,
            title: "Pale Sovereign Breakpoint: 1 Gear Slot from Moderate Cap (5/5)".to_string(),
            detail: "Near-capped Moderate Affinity tags:".to_string(),
            items: near_moderate,
            action: "Adding 1 matching mod on a gear slot lacking that tag unlocks full 5/5 Moderate Affinity bonuses.".to_string(),
            estimated_cost: None,
            cost_tier: None,
            trade_url: make_trade(None, Some("Diamond"), Some("Pale Sovereign's Demand")),
            source_tag: "pale_sovereign_breakpoint",
        });
    }

    // -----------------------------------------------------------------------
    // F. Full Passive Tree Audit (Ascendancy, Allocated Notables, 1–2pt Upgrades, Pathing)
    // -----------------------------------------------------------------------
    let tree_meta = tree_summary.as_ref().map(|ts| TreeAuditMeta {
        total_allocated: ts.total_allocated,
        notable_count: ts.notable_count,
        keystone_count: ts.keystone_count,
        ascendancy_points: ts.ascendancy_points,
        keystones: ts
            .allocated_keystones
            .iter()
            .map(|k| k.name.clone())
            .collect(),
    });

    if let Some(ref ts) = tree_summary {
        // F1. Missing Ascendancy Trial points (< 8 on Lv 75+ with an ascendancy chosen)
        if !report.ascendancy.is_empty() && char_level >= 75 && ts.ascendancy_points < 8 {
            tips.push(OptimizationTip {
                severity: if char_level >= 85 {
                    TipSeverity::High
                } else {
                    TipSeverity::Medium
                },
                category: if flags.is_hc {
                    TipCategory::Survivability
                } else {
                    TipCategory::Damage
                },
                title: format!(
                    "Missing Ascendancy Points ({}/8 Allocated for {})",
                    ts.ascendancy_points, report.ascendancy
                ),
                detail: "You have unallocated Ascendancy points — Ascendancy notables are among the highest-impact power spikes in PoE2.".to_string(),
                items: Vec::new(),
                action: "Complete your remaining Trial of the Sekhemas / Trial of Chaos runs to unlock all 8 Ascendancy points.".to_string(),
                estimated_cost: None,
                cost_tier: None,
                trade_url: None,
                source_tag: "tree_ascendancy",
            });
        }

        // F2. Mismatched / Low-Value Allocated Passive Tree Notables
        let mut bad_notables: Vec<String> = Vec::new();
        for nd in &ts.allocated_notables {
            let joined = nd.stats.join("; ");
            let low = joined.to_ascii_lowercase();
            if low.is_empty() {
                continue;
            }
            let has_broad_value = low.contains("maximum life")
                || low.contains("attack speed")
                || low.contains("movement speed")
                || low.contains("block chance")
                || low.contains("maximum resistance")
                || low.contains("fire damage")
                || low.contains("cold damage")
                || low.contains("lightning damage")
                || low.contains("chaos damage")
                || low.contains("elemental damage")
                || low.contains("armour");

            if profile.is_non_crit && low.contains("critical") && !has_broad_value {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — low value at {:.1}% Crit Chance",
                    nd.name, profile.crit_chance
                ));
            } else if profile.no_physical_damage
                && low.contains("increased physical damage")
                && !low.contains("taken as")
                && !low.contains("prevented")
                && !has_broad_value
            {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — dead with {}'s No Physical Damage",
                    nd.name, profile.no_phys_source
                ));
            } else if !profile.is_spellcaster
                && (low.contains("spell damage") || low.contains("cast speed"))
                && !low.contains("attack")
                && !has_broad_value
            {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — spell notable on an attack build",
                    nd.name
                ));
            } else if profile.is_spellcaster
                && (low.contains("attack damage") || low.contains("melee damage"))
                && !low.contains("spell")
                && !has_broad_value
            {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — attack notable on a spellcaster",
                    nd.name
                ));
            } else if has_stats
                && !profile.has_life_leech
                && low.contains("leech")
                && !has_broad_value
            {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — active Life Leech is 0",
                    nd.name
                ));
            } else if has_stats
                && !profile.has_es
                && low.contains("energy shield")
                && !has_broad_value
                && !low.contains("evasion")
            {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — 0 Energy Shield equipped",
                    nd.name
                ));
            } else if node_targets_wrong_weapon(&low, &profile.weapon_types) && !has_broad_value {
                bad_notables.push(format!(
                    "\"{}\" ({joined}) — targets a weapon type not equipped",
                    nd.name
                ));
            }
        }
        if !bad_notables.is_empty() {
            tips.push(OptimizationTip {
                severity: TipSeverity::Medium,
                category: TipCategory::Damage,
                title: format!(
                    "Passive Tree: {} Mismatched / Low-Value Allocated Notable(s)",
                    bad_notables.len()
                ),
                detail: "These allocated passive notables don't align well with your active weapon/crit/defence profile (ignore if only taken as a forced path node or From Nothing radius bonus):".to_string(),
                items: bad_notables,
                action: "Consider refunding these points (or repathing around them) to invest in higher-multiplier notables or a nearby Jewel Socket.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::BudgetWin),
                trade_url: None,
                source_tag: "tree_bad_notables",
            });
        }

        // F3. High-Value 1–2 Point Nearby Passive Tree Upgrades (Damage & Survivability)
        let mut dmg_near: Vec<(i32, usize, String)> = Vec::new();
        let mut surv_near: Vec<(i32, usize, String)> = Vec::new();
        let mut jewel_1pt = 0usize;
        let mut jewel_2pt = 0usize;
        for &(dist, nd) in &ts.nearby_nodes {
            if nd.kind == NodeKind::JewelSocket {
                if dist == 1 {
                    jewel_1pt += 1;
                } else if dist == 2 {
                    jewel_2pt += 1;
                }
                continue;
            }
            if let Some((score, cat)) = score_nearby_passive(dist, nd, &profile, snapshot, &flags) {
                let pt_lbl = if dist == 1 { "1 pt" } else { "2 pts" };
                let line = if nd.kind == NodeKind::Keystone {
                    format!("({pt_lbl}) {} [Keystone] — {}", nd.name, nd.stats.join("; "))
                } else {
                    format!("({pt_lbl}) {} — {}", nd.name, nd.stats.join("; "))
                };
                match cat {
                    TipCategory::Damage => dmg_near.push((score, dist, line)),
                    TipCategory::Survivability => surv_near.push((score, dist, line)),
                }
            }
        }
        if jewel_1pt > 0 {
            let lbl = if jewel_1pt == 1 {
                "(1 pt) Jewel Socket — open Jewel / Time-Lost / Rare Jewel slot".to_string()
            } else {
                format!("(1 pt) {jewel_1pt}x Jewel Sockets — open Jewel / Time-Lost / Rare Jewel slots")
            };
            dmg_near.push((12, 1, lbl));
        }
        if jewel_2pt > 0 {
            let lbl = if jewel_2pt == 1 {
                "(2 pts) Jewel Socket — open Jewel / Time-Lost / Rare Jewel slot".to_string()
            } else {
                format!("(2 pts) {jewel_2pt}x Jewel Sockets — open Jewel / Time-Lost / Rare Jewel slots")
            };
            dmg_near.push((9, 2, lbl));
        }
        dmg_near.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
        surv_near.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
        dmg_near.truncate(4);
        surv_near.truncate(4);

        if !dmg_near.is_empty() {
            let items: Vec<String> = dmg_near.into_iter().map(|(_, _, s)| s).collect();
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: format!("Passive Tree: {} High-Value Nearby Damage / Jewel Upgrade(s)", items.len()),
                detail: "Unallocated nodes sitting 1–2 passive points off your current pathing that match your build:".to_string(),
                items,
                action: "Target these on your next level-up(s) or after trimming low-value notables/travel points.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::BudgetWin),
                trade_url: None,
                source_tag: "tree_nearby_damage",
            });
        }
        if !surv_near.is_empty() {
            let items: Vec<String> = surv_near.into_iter().map(|(_, _, s)| s).collect();
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Survivability,
                title: format!("Passive Tree: {} High-Value Nearby Survivability Upgrade(s)", items.len()),
                detail: "Unallocated defensive nodes sitting 1–2 passive points off your current pathing:".to_string(),
                items,
                action: "Grab these on your next level-up(s) or respec low-impact passives to shore up your defensive gaps.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::BudgetWin),
                trade_url: None,
                source_tag: "tree_nearby_surv",
            });
        }

        // F4. Dead-end pure attribute stubs (only if attributes are comfortably above requirements)
        let safe_attr_margin = !has_stats
            || [
                ("Str", "ReqStr"),
                ("Dex", "ReqDex"),
                ("Int", "ReqInt"),
            ]
            .iter()
            .all(|(c, r)| {
                let cur = snapshot.stat(c).unwrap_or(999.0);
                let req = snapshot.stat(r).unwrap_or(0.0);
                req == 0.0 || (cur - req) > 10.0
            });
        if safe_attr_margin && !ts.dead_end_attr_stubs.is_empty() {
            let items: Vec<String> = ts
                .dead_end_attr_stubs
                .iter()
                .map(|n| format!("{} (node #{})", n.name, n.id))
                .collect();
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: format!("Passive Tree: {} Dead-End Attribute Travel Stub(s)", items.len()),
                detail: "Small attribute travel nodes at dead ends of your tree (with >10 attribute headroom above gear/gem requirements):".to_string(),
                items,
                action: "Refund dead-end travel stubs to free passive points for stronger notables or jewel sockets.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::BudgetWin),
                trade_url: None,
                source_tag: "tree_dead_ends",
            });
        }

        // F5. Unused Weapon-Set Dual-Spec Passive Points
        if !snapshot.weapon_set1_nodes.is_empty() && snapshot.weapon_set2_nodes.is_empty() {
            tips.push(OptimizationTip {
                severity: TipSeverity::Low,
                category: TipCategory::Damage,
                title: format!(
                    "Unused Weapon Set 2 Passive Spec ({} pts on Set 1, 0 on Set 2)",
                    snapshot.weapon_set1_nodes.len()
                ),
                detail: "PoE2 lets you allocate an equal number of Weapon Set 2 passives for free on your secondary weapon/warcry/curse swap.".to_string(),
                items: Vec::new(),
                action: "Assign Weapon Set 2 passives (e.g. Warcry Duration/Cooldown, Curse Effect, or Block/Movement Speed) to your utility skills.".to_string(),
                estimated_cost: None,
                cost_tier: Some(CostTier::BudgetWin),
                trade_url: None,
                source_tag: "tree_weapon_set",
            });
        }
    }

    // Sort deterministically: High -> Medium -> Low, then BudgetWin -> MidUpgrade -> Endgame, then category
    tips.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| {
                a.cost_tier
                    .unwrap_or(CostTier::EndgameMinMax)
                    .cmp(&b.cost_tier.unwrap_or(CostTier::EndgameMinMax))
            })
            .then_with(|| a.category.cmp(&b.category))
            .then_with(|| a.title.cmp(&b.title))
    });

    OptimizationReport {
        league: flags,
        online_enriched: online,
        has_player_stats: has_stats,
        tree_meta,
        tips,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::core::{analyze_xml, extract_build_snapshot, DEFAULT_LEAGUE, DEFAULT_STATUS};
    use crate::league_data::LeagueContext;

    fn sample_problem_xml() -> &'static str {
        r#"<PathOfBuilding>
          <Build level="93" className="Huntress" ascendClassName="Ritualist" mainSocketGroup="1">
            <PlayerStat stat="TotalDPS" value="55113"/>
            <PlayerStat stat="TotalEHP" value="9544"/>
            <PlayerStat stat="Life" value="1556"/>
            <PlayerStat stat="EnergyShield" value="334"/>
            <PlayerStat stat="Armour" value="1488"/>
            <PlayerStat stat="PhysicalMaximumHitTaken" value="2210"/>
            <PlayerStat stat="FireMaximumHitTaken" value="7388"/>
            <PlayerStat stat="ColdMaximumHitTaken" value="8275"/>
            <PlayerStat stat="LightningMaximumHitTaken" value="7388"/>
            <PlayerStat stat="ChaosMaximumHitTaken" value="2881"/>
            <PlayerStat stat="FireResist" value="75"/>
            <PlayerStat stat="FireResistOverCap" value="3"/>
            <PlayerStat stat="ColdResist" value="78"/>
            <PlayerStat stat="ColdResistOverCap" value="24"/>
            <PlayerStat stat="LightningResist" value="75"/>
            <PlayerStat stat="LightningResistOverCap" value="13"/>
            <PlayerStat stat="ChaosResist" value="34"/>
            <PlayerStat stat="HitChance" value="92"/>
            <PlayerStat stat="Spirit" value="100"/>
            <PlayerStat stat="SpiritUnreserved" value="-26"/>
          </Build>
          <Import lastLeague="Conquerors of Wraeclast"/>
          <Skills activeSkillSet="1">
            <SkillSet id="1">
              <Skill enabled="true">
                <Gem nameSpec="Mace Strike" level="19" quality="0" enabled="true"/>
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
Item Level: 73
Quality: 10
Sockets: S S
Rune: Iron Rune
Implicits: 0
{tags:attack,physical}100% increased Physical Damage
            </Item>
            <Item id="2">
Rarity: RARE
Plain Pendant
Stellar Amulet
Item Level: 79
Implicits: 0
{tags:attack}+20 to maximum Life
            </Item>
            <Item id="3">
Rarity: RARE
Ring A
Iron Ring
Implicits: 0
{tags:attack}+20 to maximum Life
            </Item>
            <Item id="4">
Rarity: RARE
Ring B
Iron Ring
Implicits: 0
{tags:attack}+20 to maximum Life
            </Item>
            <Item id="5">
Rarity: RARE
Ring C
Iron Ring
Implicits: 0
{tags:attack}+20 to maximum Life
            </Item>
            <Item id="6">
Rarity: RARE
Glove A
Bracers
Implicits: 0
{tags:attack}+20 to maximum Life
            </Item>
            <Item id="7">
Rarity: NORMAL
Staunching Charm
Item Level: 29
Quality: 0
Implicits: 1
Used when you start Bleeding
            </Item>
            <Item id="8">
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
              <Slot name="Ring 1" itemId="3"/>
              <Slot name="Ring 2" itemId="4"/>
              <Slot name="Ring 3" itemId="5"/>
              <Slot name="Gloves" itemId="6"/>
              <Slot name="Charm 1" itemId="7"/>
              <Slot name="Flask 1" itemId="8"/>
            </ItemSet>
          </Items>
        </PathOfBuilding>"#
    }

    #[test]
    fn test_survivability_and_damage_audit_findings() {
        let xml = sample_problem_xml();
        let rep = analyze_xml(xml, "test", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();
        let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, None);

        assert!(opt.has_player_stats);
        assert!(!opt.online_enriched);
        let titles: Vec<&str> = opt.tips.iter().map(|t| t.title.as_str()).collect();
        assert!(titles.iter().any(|t| t.contains("Chaos Resistance")), "missing chaos res tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Spirit")), "missing spirit tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Hit Chance")), "missing hit chance tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Physical Max Hit")), "missing phys max hit tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Mace Strike")), "missing main skill quality/level tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Tier-I")), "missing tier-I support tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Charm")), "missing charm tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Flask")), "missing flask tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Anoint")), "missing amulet anoint tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Empty Rune")), "missing empty rune socket tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Empty Jewel Socket")), "missing jewel socket tip: {titles:?}");
        assert!(titles.iter().any(|t| t.contains("Pale Sovereign")), "missing pale sovereign +1 slot tip: {titles:?}");
    }

    #[test]
    fn test_missing_player_stats_skips_stat_checks_gracefully() {
        let xml = r#"<PathOfBuilding>
          <Build level="90" className="Witch" ascendClassName="Infernalist"/>
          <Items activeItemSet="1">
            <Item id="1">
Rarity: RARE
Plain Amulet
Jade Amulet
Implicits: 0
+30 to maximum Life
            </Item>
            <ItemSet id="1"><Slot name="Amulet" itemId="1"/></ItemSet>
          </Items>
        </PathOfBuilding>"#;
        let rep = analyze_xml(xml, "minimal", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();
        let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, None);

        assert!(!opt.has_player_stats);
        let titles: Vec<&str> = opt.tips.iter().map(|t| t.title.as_str()).collect();
        assert!(!titles.iter().any(|t| t.contains("Chaos Resistance")));
        assert!(!titles.iter().any(|t| t.contains("Fire Resistance")));
        assert!(!titles.iter().any(|t| t.contains("Physical Max Hit")));
        assert!(titles.iter().any(|t| t.contains("Anoint")));
    }

    #[test]
    fn test_hc_and_ssf_league_context() {
        let xml = sample_problem_xml();
        let rep = analyze_xml(xml, "test", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();

        let hc_ssf = run_optimizer(&rep, &snap, "HC SSF Conquerors of Wraeclast", DEFAULT_STATUS, None);
        assert!(hc_ssf.league.is_hc);
        assert!(hc_ssf.league.is_ssf);
        assert!(hc_ssf.tips.iter().all(|t| t.trade_url.is_none()));
        let chaos_tip = hc_ssf.tips.iter().find(|t| t.title.contains("Chaos Resistance")).unwrap();
        assert_eq!(chaos_tip.severity, TipSeverity::High);
        let overcap_tip = hc_ssf.tips.iter().find(|t| t.title.contains("Overcap")).unwrap();
        assert_eq!(overcap_tip.severity, TipSeverity::High);
    }

    #[test]
    fn test_online_mode_enriches_tips_with_live_prices() {
        let xml = sample_problem_xml();
        let rep = analyze_xml(xml, "test", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();

        let mut prices = HashMap::new();
        prices.insert("gemcutter's prism".to_string(), 0.01);
        prices.insert("glassblower's bauble".to_string(), 0.005);
        prices.insert("uncut skill gem (level 20)".to_string(), 0.8);
        prices.insert("soul core of tacati".to_string(), 0.04);
        prices.insert("greater iron rune".to_string(), 0.02);

        let ctx = LeagueContext {
            league_name: DEFAULT_LEAGUE.to_string(),
            league_url: "conquerorsofwraeclast".to_string(),
            exalted_per_divine: Some(380.0),
            prices_div: prices,
            meta: None,
            fetch_ms: 120.0,
        };

        let online = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, Some(&ctx));
        assert!(online.online_enriched);
        assert!(online.tips.iter().any(|t| t.estimated_cost.is_some()));
        assert!(online.tips.iter().any(|t| t.cost_tier.is_some()));
    }

    #[test]
    fn test_spellcaster_does_not_get_false_weapon_accuracy_tip() {
        let xml = r#"<PathOfBuilding>
          <Build level="92" className="Sorceress" ascendClassName="Stormweaver" mainSocketGroup="1">
            <PlayerStat stat="TotalDPS" value="80000"/>
            <PlayerStat stat="TotalEHP" value="25000"/>
            <PlayerStat stat="Life" value="1600"/>
            <PlayerStat stat="EnergyShield" value="4200"/>
            <PlayerStat stat="PhysicalMaximumHitTaken" value="7500"/>
            <PlayerStat stat="FireResist" value="75"/>
            <PlayerStat stat="FireResistOverCap" value="25"/>
            <PlayerStat stat="ColdResist" value="75"/>
            <PlayerStat stat="ColdResistOverCap" value="25"/>
            <PlayerStat stat="LightningResist" value="75"/>
            <PlayerStat stat="LightningResistOverCap" value="25"/>
            <PlayerStat stat="ChaosResist" value="75"/>
            <PlayerStat stat="HitChance" value="80"/>
            <PlayerStat stat="Spirit" value="100"/>
            <PlayerStat stat="SpiritUnreserved" value="10"/>
          </Build>
          <Skills activeSkillSet="1">
            <SkillSet id="1">
              <Skill enabled="true">
                <Gem nameSpec="Spark" level="20" quality="20" enabled="true"/>
                <Gem nameSpec="Arcane Tempo" level="1" quality="0" enabled="true"/>
              </Skill>
            </SkillSet>
          </Skills>
          <Items activeItemSet="1">
            <Item id="1">
Rarity: RARE
Storm Spire
Attuned Wand
Item Level: 82
Quality: 0
Implicits: 0
{tags:caster,lightning}+4 to Level of all Lightning Spell Skills
            </Item>
            <ItemSet id="1"><Slot name="Weapon 1" itemId="1"/></ItemSet>
          </Items>
        </PathOfBuilding>"#;
        let rep = analyze_xml(xml, "caster", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();
        let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, None);

        let titles: Vec<&str> = opt.tips.iter().map(|t| t.title.as_str()).collect();
        assert!(!titles.iter().any(|t| t.contains("Hit Chance")), "false hit chance tip on spellcaster: {titles:?}");
        assert!(!titles.iter().any(|t| t.contains("Weapon Quality")), "false weapon quality tip on wand caster: {titles:?}");
    }

    #[test]
    fn test_sambocade_bejewelled_weapon_dead_mods_wasted_rune_and_synergies() {
        let xml = r#"<PathOfBuilding>
          <Build level="95" className="Duelist" ascendClassName="Master at Arms" mainSocketGroup="1">
            <PlayerStat stat="TotalDPS" value="147147"/>
            <PlayerStat stat="IgniteDPS" value="11822"/>
            <PlayerStat stat="CritChance" value="5"/>
            <PlayerStat stat="HitChance" value="100"/>
            <PlayerStat stat="TotalEHP" value="33857"/>
            <PlayerStat stat="Life" value="2742"/>
            <PlayerStat stat="EnergyShield" value="0"/>
            <PlayerStat stat="Armour" value="17484"/>
            <PlayerStat stat="EffectiveBlockChance" value="43"/>
            <PlayerStat stat="PhysicalMaximumHitTaken" value="4376"/>
            <PlayerStat stat="FireMaximumHitTaken" value="12965"/>
            <PlayerStat stat="ColdMaximumHitTaken" value="11676"/>
            <PlayerStat stat="LightningMaximumHitTaken" value="11676"/>
            <PlayerStat stat="ChaosMaximumHitTaken" value="11425"/>
            <PlayerStat stat="FireResist" value="79"/>
            <PlayerStat stat="FireResistOverCap" value="113"/>
            <PlayerStat stat="ColdResist" value="76"/>
            <PlayerStat stat="ColdResistOverCap" value="42"/>
            <PlayerStat stat="LightningResist" value="76"/>
            <PlayerStat stat="LightningResistOverCap" value="55"/>
            <PlayerStat stat="ChaosResist" value="76"/>
            <PlayerStat stat="Str" value="148"/>
            <PlayerStat stat="ReqStr" value="147"/>
            <PlayerStat stat="Spirit" value="100"/>
            <PlayerStat stat="SpiritUnreserved" value="13"/>
          </Build>
          <Skills activeSkillSet="1">
            <SkillSet id="1">
              <Skill slot="Weapon 1" enabled="true">
                <Gem nameSpec="Infernal Step" level="20" quality="0" enabled="true"/>
                <Gem nameSpec="Elemental Armament II" level="1" quality="0" enabled="true"/>
              </Skill>
              <Skill enabled="true">
                <Gem nameSpec="Scavenged Plating" level="18" quality="20" enabled="true"/>
              </Skill>
              <Skill enabled="true">
                <Gem nameSpec="Ancestral Cry" level="19" quality="20" enabled="true"/>
                <Gem nameSpec="Magnified Area I" level="1" quality="0" enabled="true"/>
                <Gem nameSpec="Rage III" level="1" quality="0" enabled="true"/>
              </Skill>
            </SkillSet>
          </Skills>
          <Items activeItemSet="1">
            <Item id="19">
Rarity: UNIQUE
Oro's Sacrifice
Twilight Longsword
Item Level: 81
Quality: 20
Sockets: J
Implicits: 2
Bejewelled
Grants Skill: Level 20 Infernal Step
{tags:physical,attack}No Physical Damage
{tags:fire,attack}Adds 237 to 384 Fire Damage
            </Item>
            <Item id="18">
Rarity: RARE
Dusk Spark
Ruby
Implicits: 0
{tags:damage,critical}(12-18)% increased Critical Damage Bonus
{tags:physical,damage}(8-12)% increased Global Physical Damage
{tags:fire,damage}Damage Penetrates 9% Fire Resistance
Corrupted
            </Item>
            <Item id="11">
Rarity: UNIQUE
Chernobog's Pillar
Blacksteel Tower Shield
Quality: 20
Sockets: S S
Rune: Ox Idol
Rune: Ox Idol
Implicits: 2
{enchant}{rune}30% increased Block chance
Grants Skill: Raise Shield
Gain 1% of damage as Fire damage per 1% Chance to Block
Corrupted
            </Item>
            <Item id="17">
Rarity: UNIQUE
Constricting Command
Viper Cap
Quality: 20
Implicits: 0
+100 to maximum Life
            </Item>
            <Item id="21">
Rarity: RARE
Grim Hold
Commander Gauntlets
Quality: 20
Sockets: S
Rune: Rune of Renown
Implicits: 1
{enchant}{rune}50% increased Glory generation
{tags:physical,life,attack}Leech 8.5% of Physical Attack Damage as Life
            </Item>
            <Item id="16">
Rarity: RARE
Behemoth League
Vaal Greaves
Quality: 20
Sockets: S
Rune: Greater Desert Rune
Implicits: 1
{enchant}{rune}+18% to Fire Resistance
{tags:speed}35% increased Movement Speed
Corrupted
            </Item>
            <Item id="20">
Rarity: RARE
Apocalypse Charm
Bloodstone Amulet
Implicits: 1
{enchant}Allocates Tenfold Attacks
{tags:caster}30% increased Spell Damage
{tags:fire,resistance}+38% to Fire Resistance
            </Item>
            <Item id="7">
Rarity: UNIQUE
Nascent Hope
Thawing Charm
Quality: 0
Implicits: 1
Used when you become Frozen
{tags:charm}Energy Shield Recharge starts on use
            </Item>
            <ItemSet id="1">
              <Slot name="Weapon 1" itemId="19"/>
              <Slot name="Weapon 1 Jewel Socket 1" itemId="18"/>
              <Slot name="Weapon 2" itemId="11"/>
              <Slot name="Helmet" itemId="17"/>
              <Slot name="Gloves" itemId="21"/>
              <Slot name="Boots" itemId="16"/>
              <Slot name="Amulet" itemId="20"/>
              <Slot name="Charm 1" itemId="7"/>
            </ItemSet>
          </Items>
        </PathOfBuilding>"#;

        let rep = analyze_xml(xml, "samboCade", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();
        assert_eq!(snap.gear[0].rune_sockets, 0);
        assert_eq!(snap.gear[0].jewel_sockets, 1);
        assert_eq!(snap.gear[0].filled_jewel_sockets, 1);
        assert_eq!(snap.jewels.len(), 1);

        let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, None);
        let titles: Vec<&str> = opt.tips.iter().map(|t| t.title.as_str()).collect();

        // MUST NOT falsely ask to slot a rune into Bejewelled Oro's Sacrifice!
        assert!(!titles.iter().any(|t| t.contains("Empty Rune")), "false empty rune socket on Bejewelled weapon: {titles:?}");
        assert!(!titles.iter().any(|t| t.contains("Empty Item Jewel")), "false empty item jewel socket on filled Bejewelled weapon: {titles:?}");
        // MUST use structured bullet lists (no pipe-delimited output!)
        for t in &opt.tips {
            assert!(!t.detail.contains("  |  "), "pipe-delimited detail found in {}: {}", t.title, t.detail);
        }
        // MUST catch real build-specific issues as list items:
        let dead = opt.tips.iter().find(|t| t.source_tag == "dead_mods").expect("missing dead_mods tip");
        assert!(dead.items.iter().any(|i| i.contains("Grim Hold")), "must catch Physical Leech on Gloves");
        assert!(dead.items.iter().any(|i| i.contains("Dusk Spark")), "must catch Global Physical + Crit Bonus on Weapon Jewel");
        assert!(dead.items.iter().any(|i| i.contains("Apocalypse Charm")), "must catch Spell Damage on Amulet");
        assert!(opt.tips.iter().any(|t| t.source_tag == "wasted_rune" && t.items.iter().any(|i| i.contains("Behemoth League"))), "must catch wasted Fire Res rune on +113% overcap");
        assert!(opt.tips.iter().any(|t| t.source_tag == "missing_artificer_socket" && t.items.iter().any(|i| i.contains("Constricting Command"))), "must catch 0-socket uncorrupted Helmet");
        assert!(opt.tips.iter().any(|t| t.source_tag == "block_synergy"), "must catch Chernobog's Pillar Block scaling");
        assert!(opt.tips.iter().any(|t| t.source_tag == "attr_margin" && t.items.iter().any(|i| i.contains("Str 148/147"))), "must catch +1 Str margin");
        assert!(opt.tips.iter().any(|t| t.source_tag == "secondary_gems" && t.items.iter().any(|i| i.contains("Scavenged Plating"))), "must catch Lv 18 Scavenged Plating");
        assert!(opt.tips.iter().any(|t| t.source_tag == "charm_es_mismatch"), "must catch 0-ES Nascent Hope charm mismatch");
        // Unique 0%Q charm must be called "Charm Quality Below 20%", NOT "Normal-Rarity"
        assert!(opt.tips.iter().any(|t| t.source_tag == "charms_quality"));
        assert!(!opt.tips.iter().any(|t| t.source_tag == "charms_normal"));
    }

    #[test]
    fn test_review_fixes_quarterstaff_targe_perfect_rune_innate_skill_and_ssf_names() {
        let xml = r#"<PathOfBuilding>
          <Build level="92" className="Monk" ascendClassName="Invoker" mainSocketGroup="1">
            <PlayerStat stat="TotalDPS" value="90000"/>
            <PlayerStat stat="TotalEHP" value="25000"/>
            <PlayerStat stat="Life" value="2600"/>
            <PlayerStat stat="EnergyShield" value="1200"/>
            <PlayerStat stat="PhysicalMaximumHitTaken" value="9000"/>
            <PlayerStat stat="FireResist" value="75"/>
            <PlayerStat stat="FireResistOverCap" value="25"/>
            <PlayerStat stat="ColdResist" value="75"/>
            <PlayerStat stat="ColdResistOverCap" value="25"/>
            <PlayerStat stat="LightningResist" value="75"/>
            <PlayerStat stat="LightningResistOverCap" value="25"/>
            <PlayerStat stat="ChaosResist" value="75"/>
            <PlayerStat stat="HitChance" value="88"/>
            <PlayerStat stat="Spirit" value="100"/>
            <PlayerStat stat="SpiritUnreserved" value="10"/>
          </Build>
          <Skills activeSkillSet="1">
            <SkillSet id="1">
              <Skill slot="Weapon 1" enabled="true">
                <Gem nameSpec="Quarterstaff Strike" level="19" quality="0" enabled="true"/>
              </Skill>
            </SkillSet>
          </Skills>
          <Items activeItemSet="1">
            <Item id="1">
Rarity: RARE
Wanderer's Edge
Gothic Quarterstaff
Item Level: 82
Quality: 10
Sockets: S S
Rune: Perfect Iron Rune
Rune: Masterwork Rune
Implicits: 0
{tags:attack,physical}120% increased Physical Damage
            </Item>
            <Item id="2">
Rarity: RARE
Oak Guard
Hardwood Targe
Item Level: 80
Quality: 0
Implicits: 0
+50 to Armour
            </Item>
            <ItemSet id="1">
              <Slot name="Weapon 1" itemId="1"/>
              <Slot name="Weapon 2" itemId="2"/>
            </ItemSet>
          </Items>
        </PathOfBuilding>"#;
        let rep = analyze_xml(xml, "monk", None).unwrap();
        let snap = extract_build_snapshot(xml, None).unwrap();
        let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, None);
        let titles: Vec<&str> = opt.tips.iter().map(|t| t.title.as_str()).collect();

        assert!(titles.iter().any(|t| t.contains("Hit Chance")), "Quarterstaff attacker must get Hit Chance tip: {titles:?}");
        let wq = opt.tips.iter().find(|t| t.source_tag == "weapon_quality").expect("expected Weapon Quality tip for Quarterstaff");
        assert!(!wq.items.iter().any(|i| i.contains("Oak Guard")), "Targe shield should not be flagged for Whetstone weapon quality: {:?}", wq.items);
        assert!(!titles.iter().any(|t| t.contains("Basic-Tier Rune")), "Perfect/Masterwork runes falsely flagged: {titles:?}");
        assert!(!titles.iter().any(|t| t.contains("Quarterstaff Strike")), "Innate weapon skill falsely flagged for gem quality/level: {titles:?}");

        let flags = LeagueFlags::from_league("Hardcore Solo Self-Found", None);
        assert!(flags.is_hc);
        assert!(flags.is_ssf);
        let flags_slug = LeagueFlags::from_league("conquerorsofwraeclasthc", None);
        assert!(flags_slug.is_hc);
    }

    #[test]
    fn test_passive_tree_audit_ascendancy_mismatched_notable_and_weapon_set() {
        let tree = crate::passive_tree::passive_tree();
        // Find the real "Greatsword" notable (Crit Damage Bonus with 2H Melee Weapons) & "Giant's Blood"
        let gs = tree
            .values()
            .find(|n| n.name == "Greatsword" && n.kind == NodeKind::Notable)
            .expect("Greatsword notable exists");
        let gb = tree
            .values()
            .find(|n| n.name == "Giant's Blood" && n.kind == NodeKind::Keystone)
            .expect("Giant's Blood keystone exists");

        let xml = format!(
            r#"<PathOfBuilding>
          <Build level="92" className="Duelist" ascendClassName="Master at Arms" mainSocketGroup="1">
            <PlayerStat stat="TotalDPS" value="120000"/>
            <PlayerStat stat="CritChance" value="5"/>
            <PlayerStat stat="HitChance" value="100"/>
            <PlayerStat stat="Life" value="2800"/>
            <PlayerStat stat="EnergyShield" value="0"/>
            <PlayerStat stat="Armour" value="15000"/>
            <PlayerStat stat="PhysicalMaximumHitTaken" value="6000"/>
            <PlayerStat stat="FireResist" value="75"/>
            <PlayerStat stat="FireResistOverCap" value="20"/>
            <PlayerStat stat="ColdResist" value="75"/>
            <PlayerStat stat="ColdResistOverCap" value="20"/>
            <PlayerStat stat="LightningResist" value="75"/>
            <PlayerStat stat="LightningResistOverCap" value="20"/>
            <PlayerStat stat="ChaosResist" value="75"/>
            <PlayerStat stat="Spirit" value="100"/>
            <PlayerStat stat="SpiritUnreserved" value="10"/>
          </Build>
          <Tree activeSpec="1">
            <Spec treeVersion="1_0" nodes="{},{}">
              <WeaponSet1 nodes="{}"/>
            </Spec>
          </Tree>
          <Items activeItemSet="1">
            <Item id="1">
Rarity: UNIQUE
Oro's Sacrifice
Twilight Longsword
Quality: 20
Implicits: 0
No Physical Damage
Adds 200 to 350 Fire Damage
            </Item>
            <ItemSet id="1"><Slot name="Weapon 1" itemId="1"/></ItemSet>
          </Items>
        </PathOfBuilding>"#,
            gs.id, gb.id, gs.id
        );

        let rep = analyze_xml(&xml, "tree_test", None).unwrap();
        let snap = extract_build_snapshot(&xml, None).unwrap();
        let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, None);

        let tm = opt.tree_meta.as_ref().expect("tree_meta must be populated");
        assert_eq!(tm.total_allocated, 2);
        assert!(tm.keystones.contains(&"Giant's Blood".to_string()));
        // 0/8 ascendancy points allocated at Lv 92
        assert!(opt.tips.iter().any(|t| t.source_tag == "tree_ascendancy"));
        // Greatsword crit notable flagged on 5% crit build
        assert!(opt.tips.iter().any(|t| t.source_tag == "tree_bad_notables" && t.items.iter().any(|i| i.contains("Greatsword"))));
        // Unused Weapon Set 2 passives flagged
        assert!(opt.tips.iter().any(|t| t.source_tag == "tree_weapon_set"));
    }

    #[test]
    #[ignore]
    fn test_live_sambocade_and_doom_swarm() {
        use crate::core::fetch_build_source;
        use crate::league_data::fetch_league_context;
        let lctx = fetch_league_context(DEFAULT_LEAGUE).ok();
        println!("LeagueCtx: loaded={} rate={:?} prices={}", lctx.is_some(), lctx.as_ref().and_then(|c| c.exalted_per_divine), lctx.as_ref().map(|c| c.prices_div.len()).unwrap_or(0));
        for url in [
            "https://poe.ninja/poe2/profile/nubcake-6910/conquerorsofwraeclast/character/samboCade",
            "https://poe.ninja/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm",
        ] {
            let (xml, label) = fetch_build_source(url).unwrap();
            let rep = analyze_xml(&xml, &label, None).unwrap();
            let snap = extract_build_snapshot(&xml, None).unwrap();
            let opt = run_optimizer(&rep, &snap, DEFAULT_LEAGUE, DEFAULT_STATUS, lctx.as_ref());
            println!("\n================ {} ({} tips) ================", rep.character_name.as_deref().unwrap_or(&rep.label), opt.tips.len());
            for (i, t) in opt.tips.iter().enumerate() {
                println!(
                    "{:2}. [{}][{}] {} {}{}",
                    i + 1,
                    t.severity.label(),
                    t.category.label(),
                    t.title,
                    t.estimated_cost.as_deref().map(|c| format!("[{c}] ")).unwrap_or_default(),
                    if t.trade_url.is_some() { "[Trade2]" } else { "" },
                );
                if !t.detail.is_empty() {
                    println!("    {}", t.detail);
                }
                for item in &t.items {
                    println!("      • {item}");
                }
                println!("    Fix: {}", t.action);
            }
        }
    }
}
