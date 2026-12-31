#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod league_data;
mod optimizer;
mod passive_tree;
mod stash_regex;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Instant;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke,
    TextStyle, Vec2,
};

use crate::core::{
    affinity_catalog, analyze_xml, build_trade_search, catalog_by_tag, extract_build_snapshot,
    fetch_build_source, tag_display, trade_league_name, BuildSnapshot, CompatibilityReport, Tier,
    TradeSearchPlan, APP_VERSION, DEFAULT_LEAGUE, DEFAULT_STATUS, LEAGUES, STATUSES,
    SUPPORTED_SITE_LABELS, WIKI_TAG_ORDER,
};
use crate::league_data::{
    default_league_url_slug, fetch_league_context, poe_ninja_ladder_url, LeagueContext,
};
use crate::optimizer::{
    run_optimizer, CostTier, OptimizationReport, TipCategory, TipSeverity,
};
use crate::stash_regex::{
    generate_stash_regex, stash_catalog, stash_catalog_source, AffixKind, CorruptFilter, MatchMode,
    RarityFilter, RegexStyle, StashModEntry, StashRegexRequest, StashRegexResult,
    WaystoneStatFilters, STASH_REGEX_MAX_CHARS,
};

// PoE2 obsidian + antique gold palette
const BG: Color32 = Color32::from_rgb(20, 22, 26);
const SURFACE: Color32 = Color32::from_rgb(28, 31, 38);
const SURFACE_ALT: Color32 = Color32::from_rgb(35, 39, 48);
const BORDER: Color32 = Color32::from_rgb(47, 53, 66);
const FG: Color32 = Color32::from_rgb(232, 234, 237);
const FG_MUTED: Color32 = Color32::from_rgb(154, 163, 178);
const ACCENT: Color32 = Color32::from_rgb(212, 168, 83);
const GREEN: Color32 = Color32::from_rgb(95, 211, 141);
const AMBER: Color32 = Color32::from_rgb(240, 184, 90);
const BLUE: Color32 = Color32::from_rgb(107, 181, 255);
const RED: Color32 = Color32::from_rgb(240, 113, 120);
const ZERO_COL: Color32 = Color32::from_rgb(104, 112, 128);

const LOGO_RGBA: &[u8] = include_bytes!("../../assets/pale_sovereign.rgba");
const LOGO_DIM: u32 = 108;

fn load_app_icon() -> egui::IconData {
    egui::IconData {
        rgba: LOGO_RGBA.to_vec(),
        width: LOGO_DIM,
        height: LOGO_DIM,
    }
}

#[cfg(windows)]
mod win_helpers {
    use std::ffi::OsStr;
    use std::os::raw::{c_int, c_void};
    use std::os::windows::ffi::OsStrExt;

    const CF_UNICODETEXT: u32 = 13;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: *mut c_void) -> c_int;
        fn CloseClipboard() -> c_int;
        fn GetClipboardData(format: u32) -> *mut c_void;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(hmem: *mut c_void) -> *const u16;
        fn GlobalUnlock(hmem: *mut c_void) -> c_int;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: c_int,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn read_clipboard_text() -> Option<String> {
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let mut result = None;
            let handle = GetClipboardData(CF_UNICODETEXT);
            if !handle.is_null() {
                let ptr = GlobalLock(handle);
                if !ptr.is_null() {
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    result = Some(String::from_utf16_lossy(slice));
                    GlobalUnlock(handle);
                }
            }
            CloseClipboard();
            result
        }
    }

    pub fn open_url_in_browser(url: &str) {
        let op = to_wide("open");
        let target = to_wide(url);
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            );
        }
    }
}

#[cfg(not(windows))]
mod win_helpers {
    pub fn read_clipboard_text() -> Option<String> {
        None
    }
    pub fn open_url_in_browser(_url: &str) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppTab {
    PaleSovereign,
    Optimizer,
    StashRegex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptFilter {
    All,
    Damage,
    Survivability,
}

enum FetchMsg {
    Done {
        xml: String,
        label: String,
        fetch_ms: f64,
    },
    Err(String),
}

enum LeagueFetchMsg {
    Done {
        league: String,
        ctx: LeagueContext,
    },
    Err {
        league: String,
        err: String,
    },
}

struct WaystoneStatInputs {
    item_rarity: String,
    monster_rarity: String,
    monster_effectiveness: String,
    pack_size: String,
    waystone_drop: String,
    min_tier: String,
    max_tier: String,
    min_revives: String,
    max_revives: String,
    delirious: bool,
    round10: bool,
}

impl Default for WaystoneStatInputs {
    fn default() -> Self {
        Self {
            item_rarity: String::new(),
            monster_rarity: String::new(),
            monster_effectiveness: String::new(),
            pack_size: String::new(),
            waystone_drop: String::new(),
            min_tier: String::new(),
            max_tier: String::new(),
            min_revives: String::new(),
            max_revives: String::new(),
            delirious: false,
            round10: true,
        }
    }
}

impl WaystoneStatInputs {
    fn clear(&mut self) {
        let r10 = self.round10;
        *self = Self::default();
        self.round10 = r10;
    }

    fn to_filters(&self) -> WaystoneStatFilters {
        let parse_pos = |s: &str, max_v: u32| -> Option<u32> {
            let v = s.trim().parse::<u32>().ok()?;
            if v == 0 { None } else { Some(v.min(max_v)) }
        };
        let parse_rev = |s: &str| -> Option<u32> {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                t.parse::<u32>().ok().map(|v| v.min(6))
            }
        };
        WaystoneStatFilters {
            min_item_rarity: parse_pos(&self.item_rarity, 999),
            min_monster_rarity: parse_pos(&self.monster_rarity, 999),
            min_monster_effectiveness: parse_pos(&self.monster_effectiveness, 999),
            min_pack_size: parse_pos(&self.pack_size, 999),
            min_waystone_drop: parse_pos(&self.waystone_drop, 999),
            min_tier: parse_pos(&self.min_tier, 16),
            max_tier: parse_pos(&self.max_tier, 16),
            min_revives: parse_rev(&self.min_revives),
            max_revives: parse_rev(&self.max_revives),
            delirious: self.delirious,
            round10: self.round10,
        }
    }

    fn active_count(&self) -> usize {
        let f = self.to_filters();
        let mut n = 0usize;
        if f.min_item_rarity.is_some() { n += 1; }
        if f.min_monster_rarity.is_some() { n += 1; }
        if f.min_monster_effectiveness.is_some() { n += 1; }
        if f.min_pack_size.is_some() { n += 1; }
        if f.min_waystone_drop.is_some() { n += 1; }
        if f.min_tier.is_some() || f.max_tier.is_some() { n += 1; }
        if f.min_revives.is_some() || f.max_revives.is_some() { n += 1; }
        if f.delirious { n += 1; }
        n
    }
}

struct PalePobGui {
    input_source: String,
    league: String,
    status: String,
    weapon_set: u8, // 0 = Auto, 1 = Set 1, 2 = Set 2
    min_lesser: usize,
    min_moderate: usize,
    min_greater: usize,
    offline_only: bool,
    active_tab: AppTab,
    opt_filter: OptFilter,

    fetching: bool,
    rx: Option<Receiver<FetchMsg>>,
    error_msg: Option<String>,
    copied_notice: Option<Instant>,

    league_cache: HashMap<String, LeagueContext>,
    in_flight_leagues: HashSet<String>,
    league_tx: Sender<LeagueFetchMsg>,
    league_rx: Receiver<LeagueFetchMsg>,
    league_errs: HashMap<String, String>,

    last_xml: Option<String>,
    last_label: Option<String>,
    last_fetch_ms: f64,
    last_parse_ms: f64,
    report: Option<CompatibilityReport>,
    snapshot: Option<BuildSnapshot>,
    trade: Option<TradeSearchPlan>,
    opt_report: Option<OptimizationReport>,
    selected_tag: Option<String>,
    logo_tex: egui::TextureHandle,

    // Stash Tab Regex Generator state
    regex_cat_idx: usize,
    regex_ilvl: u32,
    regex_ilvl_text: String,
    regex_include_ilvl: bool,
    regex_include_kw: bool,
    regex_include_league: bool,
    regex_rarity: RarityFilter,
    regex_corrupted: CorruptFilter,
    regex_match_mode: MatchMode,
    regex_style: RegexStyle,
    regex_show_corrupted: bool,
    regex_search: String,
    regex_want: Vec<usize>,
    regex_avoid: Vec<usize>,
    regex_ws_stats: WaystoneStatInputs,
    regex_copied_notice: Option<Instant>,
}

impl PalePobGui {
    fn new(cc: &eframe::CreationContext<'_>, initial_source: Option<String>) -> Self {
        apply_poe2_theme(&cc.egui_ctx);
        let logo_image = egui::ColorImage::from_rgba_unmultiplied(
            [LOGO_DIM as usize, LOGO_DIM as usize],
            LOGO_RGBA,
        );
        let logo_tex = cc.egui_ctx.load_texture(
            "pale_sovereign_logo",
            logo_image,
            egui::TextureOptions::LINEAR,
        );
        let (league_tx, league_rx) = mpsc::channel();
        let mut app = Self {
            input_source: initial_source.clone().unwrap_or_default(),
            league: DEFAULT_LEAGUE.to_string(),
            status: DEFAULT_STATUS.to_string(),
            weapon_set: 0,
            min_lesser: 3,
            min_moderate: 5,
            min_greater: 6,
            offline_only: false,
            active_tab: AppTab::PaleSovereign,
            opt_filter: OptFilter::All,
            fetching: false,
            rx: None,
            error_msg: None,
            copied_notice: None,
            league_cache: HashMap::new(),
            in_flight_leagues: HashSet::new(),
            league_tx,
            league_rx,
            league_errs: HashMap::new(),
            last_xml: None,
            last_label: None,
            last_fetch_ms: 0.0,
            last_parse_ms: 0.0,
            report: None,
            snapshot: None,
            trade: None,
            opt_report: None,
            selected_tag: None,
            logo_tex,
            regex_cat_idx: 0,
            regex_ilvl: 82,
            regex_ilvl_text: "82".to_string(),
            regex_include_ilvl: false,
            regex_include_kw: false,
            regex_include_league: true,
            regex_rarity: RarityFilter::Any,
            regex_corrupted: CorruptFilter::Any,
            regex_match_mode: MatchMode::All,
            regex_style: RegexStyle::Compact,
            regex_show_corrupted: false,
            regex_search: String::new(),
            regex_want: Vec::new(),
            regex_avoid: Vec::new(),
            regex_ws_stats: WaystoneStatInputs::default(),
            regex_copied_notice: None,
        };
        if initial_source.is_some() {
            app.start_fetch(&cc.egui_ctx);
        }
        app
    }

    fn start_fetch(&mut self, ctx: &egui::Context) {
        let src = self.input_source.trim().to_string();
        if src.is_empty() || self.fetching {
            return;
        }
        self.fetching = true;
        self.error_msg = None;
        self.copied_notice = None;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            let t0 = Instant::now();
            let msg = match fetch_build_source(&src) {
                Ok((xml, label)) => FetchMsg::Done {
                    xml,
                    label,
                    fetch_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => FetchMsg::Err(e),
            };
            let _ = tx.send(msg);
            ctx_clone.request_repaint();
        });
    }

    fn ensure_league_context(&mut self, ctx: &egui::Context) {
        if self.offline_only {
            return;
        }
        let lg = self.league.trim().to_string();
        if lg.is_empty()
            || self.league_cache.contains_key(&lg)
            || self.in_flight_leagues.contains(&lg)
        {
            return;
        }
        self.in_flight_leagues.insert(lg.clone());
        self.league_errs.remove(&lg);
        let tx = self.league_tx.clone();
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            let msg = match fetch_league_context(&lg) {
                Ok(lctx) => LeagueFetchMsg::Done {
                    league: lg,
                    ctx: lctx,
                },
                Err(err) => LeagueFetchMsg::Err { league: lg, err },
            };
            let _ = tx.send(msg);
            ctx_clone.request_repaint();
        });
    }

    fn recompute_optimizer(&mut self) {
        let (Some(rep), Some(snap)) = (&self.report, &self.snapshot) else {
            self.opt_report = None;
            return;
        };
        let lctx = if self.offline_only {
            None
        } else {
            self.league_cache.get(self.league.trim())
        };
        self.opt_report = Some(run_optimizer(
            rep,
            snap,
            self.league.trim(),
            &self.status,
            lctx,
        ));
    }

    fn recompute(&mut self, auto_detect_league: bool) {
        let (Some(xml), Some(label)) = (&self.last_xml, &self.last_label) else {
            return;
        };
        let t0 = Instant::now();
        let ws_override = match self.weapon_set {
            1 => Some(1),
            2 => Some(2),
            _ => None,
        };
        match (
            analyze_xml(xml, label, ws_override),
            extract_build_snapshot(xml, ws_override),
        ) {
            (Ok(rep), Ok(snap)) => {
                if auto_detect_league {
                    if let Some(lg) = &snap.last_league {
                        if !lg.is_empty() {
                            self.league = lg.clone();
                        }
                    }
                }
                let trade_lg = trade_league_name(self.league.trim());
                let tr = build_trade_search(
                    &rep,
                    &trade_lg,
                    &self.status,
                    self.min_lesser,
                    self.min_moderate,
                    self.min_greater,
                );
                self.last_parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
                self.report = Some(rep);
                self.snapshot = Some(snap);
                self.trade = Some(tr);
                self.error_msg = None;
                self.recompute_optimizer();
            }
            (Err(e), _) | (_, Err(e)) => {
                self.error_msg = Some(e);
            }
        }
    }

    fn poll_fetch(&mut self, ctx: &egui::Context) {
        let mut clear_rx = false;
        let mut received = None;
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(m) => {
                    received = Some(m);
                    clear_rx = true;
                }
                Err(TryRecvError::Disconnected) => {
                    clear_rx = true;
                    self.error_msg = Some("Background build fetch terminated unexpectedly.".to_string());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if clear_rx {
            self.fetching = false;
            self.rx = None;
        }
        if let Some(m) = received {
            match m {
                FetchMsg::Done {
                    xml,
                    label,
                    fetch_ms,
                } => {
                    self.last_xml = Some(xml);
                    self.last_label = Some(label);
                    self.last_fetch_ms = fetch_ms;
                    self.selected_tag = None;
                    self.recompute(true);
                    self.ensure_league_context(ctx);
                }
                FetchMsg::Err(e) => {
                    self.error_msg = Some(e);
                }
            }
        }

        let mut updated_current = false;
        while let Ok(m) = self.league_rx.try_recv() {
            match m {
                LeagueFetchMsg::Done { league, ctx: lctx } => {
                    self.in_flight_leagues.remove(&league);
                    self.league_errs.remove(&league);
                    if league == self.league.trim() {
                        updated_current = true;
                    }
                    self.league_cache.insert(league, lctx);
                }
                LeagueFetchMsg::Err { league, err } => {
                    self.in_flight_leagues.remove(&league);
                    self.league_errs.insert(league, err);
                }
            }
        }
        if updated_current {
            self.recompute_optimizer();
        }
    }
}

fn apply_poe2_theme(ctx: &egui::Context) {
    // Standardize on a single clean font family across the entire app
    // (Proportional + Monospace both resolve to the same crisp UI font).
    let mut fonts = FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("app_ui".to_owned(), FontData::from_owned(bytes).into());
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "app_ui".to_owned());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "app_ui".to_owned());
    } else if let Some(prop) = fonts.families.get(&FontFamily::Proportional).cloned() {
        fonts.families.insert(FontFamily::Monospace, prop);
    }
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Heading, FontId::new(18.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
    ]
    .into();
    ctx.set_style(style);

    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG;
    visuals.panel_fill = BG;
    visuals.extreme_bg_color = SURFACE_ALT;
    visuals.faint_bg_color = SURFACE;
    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, FG);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.bg_fill = SURFACE_ALT;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, FG);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(46, 52, 64);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 65, 82);
    visuals.selection.bg_fill = Color32::from_rgb(46, 59, 78);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    ctx.set_visuals(visuals);
}

fn measure_text_width(ui: &egui::Ui, text: &RichText) -> f32 {
    egui::WidgetText::from(text.clone())
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body)
        .size()
        .x
}

/// Renders `left` on the left and `right` flush-right when both fit with breathing room,
/// or stacks them vertically with wrapping on narrow windows so text never overlaps.
fn responsive_left_right(ui: &mut egui::Ui, left: RichText, right: Option<RichText>) {
    let Some(right) = right else {
        ui.add(egui::Label::new(left).wrap());
        return;
    };
    let left_w = measure_text_width(ui, &left);
    let right_w = measure_text_width(ui, &right);
    let gap = 16.0;
    if left_w + right_w + gap <= ui.available_width() {
        ui.horizontal(|ui| {
            ui.label(left);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(right);
            });
        });
    } else {
        ui.add(egui::Label::new(left).wrap());
        ui.add_space(2.0);
        ui.add(egui::Label::new(right).wrap());
    }
}

impl eframe::App for PalePobGui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_fetch(ctx);

        // Bottom Pale Sovereign Trade2 panel (only on Pale Sovereign tab so Optimizer has full height at 620x480)
        if self.active_tab == AppTab::PaleSovereign {
        egui::TopBottomPanel::bottom("trade_panel")
            .frame(
                egui::Frame::NONE
                    .fill(SURFACE)
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .stroke(Stroke::new(1.0_f32, BORDER)),
            )
            .show(ctx, |ui| {
                let trade_title =
                    RichText::new("PoE2 Trade2 Search (3 Count Groups — Ordered by Tag Count Desc)")
                        .strong()
                        .color(ACCENT);
                let trade_right = if let Some(ts) = self.copied_notice {
                    if ts.elapsed().as_secs_f32() < 3.0 {
                        ctx.request_repaint_after(std::time::Duration::from_millis(250));
                        Some(RichText::new("Copied Trade2 URL to clipboard!").color(GREEN))
                    } else {
                        self.copied_notice = None;
                        None
                    }
                } else {
                    self.trade.as_ref().map(|tr| {
                        let total: usize = tr.groups.iter().map(|g| g.entries.len()).sum();
                        let summary: String = tr
                            .groups
                            .iter()
                            .map(|g| format!("{}: {}", g.tier.label(), g.entries.len()))
                            .collect::<Vec<_>>()
                            .join(" | ");
                        RichText::new(format!("{total} filters ({summary})"))
                            .small()
                            .color(FG_MUTED)
                    })
                };
                responsive_left_right(ui, trade_title, trade_right);

                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    let mut url_display = self
                        .trade
                        .as_ref()
                        .map(|t| t.url.clone())
                        .unwrap_or_default();
                    let btn_w = 128.0 + 168.0 + ui.spacing().item_spacing.x * 2.0 + 4.0;
                    let field_w = (ui.available_width() - btn_w).max(60.0);

                    ui.add_sized(
                        [field_w, 30.0],
                        egui::TextEdit::singleline(&mut url_display).interactive(true),
                    );

                    let has_trade = self.trade.is_some();
                    if ui
                        .add_enabled(
                            has_trade,
                            egui::Button::new("Copy Trade Link").min_size(Vec2::new(128.0, 30.0)),
                        )
                        .clicked()
                    {
                        if let Some(tr) = &self.trade {
                            ctx.copy_text(tr.url.clone());
                            self.copied_notice = Some(Instant::now());
                        }
                    }

                    let open_btn = egui::Button::new(
                        RichText::new("Open Trade2 in Browser")
                            .strong()
                            .color(if has_trade { BG } else { FG_MUTED }),
                    )
                    .fill(if has_trade { ACCENT } else { SURFACE_ALT })
                    .min_size(Vec2::new(168.0, 30.0));
                    if ui.add_enabled(has_trade, open_btn).clicked() {
                        if let Some(tr) = &self.trade {
                            win_helpers::open_url_in_browser(&tr.url);
                        }
                    }
                });
            });
        }

        if self.active_tab == AppTab::StashRegex {
            let res = self.current_stash_regex();
            egui::TopBottomPanel::bottom("stash_regex_panel")
                .frame(
                    egui::Frame::NONE
                        .fill(SURFACE)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .stroke(Stroke::new(1.0_f32, BORDER)),
                )
                .show(ctx, |ui| {
                    let count_col = if res.over_limit {
                        RED
                    } else if res.char_count > 200 {
                        AMBER
                    } else {
                        GREEN
                    };
                    let limit_msg = if res.over_limit {
                        format!(
                            "{} / {STASH_REGEX_MAX_CHARS} chars — OVER PoE2 250-char stash limit!",
                            res.char_count
                        )
                    } else {
                        format!("{} / {STASH_REGEX_MAX_CHARS} chars", res.char_count)
                    };
                    let right_text = if let Some(ts) = self.regex_copied_notice {
                        if ts.elapsed().as_secs_f32() < 3.0 {
                            ctx.request_repaint_after(std::time::Duration::from_millis(250));
                            RichText::new("Copied Stash Regex to clipboard!").color(GREEN)
                        } else {
                            self.regex_copied_notice = None;
                            RichText::new(limit_msg).small().strong().color(count_col)
                        }
                    } else {
                        RichText::new(limit_msg).small().strong().color(count_col)
                    };
                    responsive_left_right(
                        ui,
                        RichText::new(format!(
                            "PoE2 Stash Tab Regex  •  Data: {}",
                            stash_catalog_source()
                        ))
                        .strong()
                        .color(ACCENT),
                        Some(right_text),
                    );

                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        let mut display = res.regex.clone();
                        let btn_w = 132.0 + ui.spacing().item_spacing.x + 4.0;
                        let field_w = (ui.available_width() - btn_w).max(60.0);
                        ui.add_sized(
                            [field_w, 30.0],
                            egui::TextEdit::singleline(&mut display)
                                .hint_text("Select rolls above to generate PoE2 stash regex...")
                                .interactive(true),
                        );
                        let has_re = !res.regex.is_empty();
                        let copy_btn = egui::Button::new(
                            RichText::new("Copy Regex")
                                .strong()
                                .color(if has_re { BG } else { FG_MUTED }),
                        )
                        .fill(if has_re { ACCENT } else { SURFACE_ALT })
                        .min_size(Vec2::new(128.0, 30.0));
                        if ui.add_enabled(has_re, copy_btn).clicked() {
                            ctx.copy_text(res.regex);
                            self.regex_copied_notice = Some(Instant::now());
                        }
                    });
                });
        }

        // Main central panel
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(14, 12)),
            )
            .show(ctx, |ui| {
                // Header (Pale Sovereign's Demand diamond logo + title, responsive right label)
                let title_rt = RichText::new(format!(
                    "PalePOB v{APP_VERSION} — Pale Sovereign, Optimizer & Stash Regex"
                ))
                .size(18.0)
                .strong()
                .color(ACCENT);
                let sites_rt = RichText::new(SUPPORTED_SITE_LABELS)
                    .small()
                    .color(FG_MUTED);
                let logo_size = 28.0;
                let left_w = logo_size + ui.spacing().item_spacing.x + measure_text_width(ui, &title_rt);
                let right_w = measure_text_width(ui, &sites_rt);
                if left_w + right_w + 16.0 <= ui.available_width() {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Image::new(&self.logo_tex)
                                .fit_to_exact_size(Vec2::splat(logo_size)),
                        );
                        ui.label(title_rt);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(sites_rt);
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Image::new(&self.logo_tex)
                                .fit_to_exact_size(Vec2::splat(logo_size)),
                        );
                        ui.add(egui::Label::new(title_rt).wrap());
                    });
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(sites_rt).wrap());
                }

                ui.add_space(8.0);

                // Input row
                let mut trigger_fetch = false;
                ui.horizontal(|ui| {
                    let btn_w = 68.0 + 112.0 + ui.spacing().item_spacing.x * 2.0 + 4.0;
                    let field_w = (ui.available_width() - btn_w).max(60.0);
                    let resp = ui.add_sized(
                        [field_w, 30.0],
                        egui::TextEdit::singleline(&mut self.input_source)
                            .hint_text("Paste pobb.in, poe.ninja profile/pob, Maxroll, poe2db, Pastebin, Rentry, or PoB code..."),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        trigger_fetch = true;
                    }

                    if ui
                        .add_enabled(!self.fetching, egui::Button::new("Paste").min_size(Vec2::new(68.0, 30.0)))
                        .clicked()
                    {
                        if let Some(clip) = win_helpers::read_clipboard_text() {
                            let trimmed = clip.trim().to_string();
                            if !trimmed.is_empty() {
                                self.input_source = trimmed;
                                trigger_fetch = true;
                            }
                        }
                    }

                    let analyze_label = if self.fetching { "Loading..." } else { "Analyze" };
                    let analyze_btn = egui::Button::new(
                        RichText::new(analyze_label)
                            .strong()
                            .color(if self.fetching { FG_MUTED } else { BG }),
                    )
                    .fill(if self.fetching { SURFACE_ALT } else { ACCENT })
                    .min_size(Vec2::new(112.0, 30.0));
                    if ui.add_enabled(!self.fetching, analyze_btn).clicked() {
                        trigger_fetch = true;
                    }
                });
                if trigger_fetch {
                    self.start_fetch(ctx);
                }

                ui.add_space(6.0);

                // Options row
                let mut changed = false;
                let mut league_changed = false;
                let mut offline_toggled = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("League:").small().color(FG_MUTED));
                    let detected_league = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.last_league.clone())
                        .filter(|lg| !LEAGUES.iter().any(|&known| known.eq_ignore_ascii_case(lg)));
                    egui::ComboBox::from_id_salt("league_cb")
                        .selected_text(&self.league)
                        .width(196.0)
                        .show_ui(ui, |ui| {
                            if let Some(ref extra) = detected_league {
                                if ui
                                    .selectable_value(&mut self.league, extra.clone(), extra)
                                    .changed()
                                {
                                    changed = true;
                                    league_changed = true;
                                }
                            }
                            for &lg in LEAGUES {
                                if ui.selectable_value(&mut self.league, lg.to_string(), lg).changed() {
                                    changed = true;
                                    league_changed = true;
                                }
                            }
                        });

                    ui.add_space(6.0);
                    ui.label(RichText::new("Status:").small().color(FG_MUTED));
                    egui::ComboBox::from_id_salt("status_cb")
                        .selected_text(&self.status)
                        .width(86.0)
                        .show_ui(ui, |ui| {
                            for &st in STATUSES {
                                if ui.selectable_value(&mut self.status, st.to_string(), st).changed() {
                                    changed = true;
                                }
                            }
                        });

                    ui.add_space(6.0);
                    ui.label(RichText::new("Weapon Set:").small().color(FG_MUTED));
                    let ws_text = match self.weapon_set {
                        1 => "Set 1",
                        2 => "Set 2",
                        _ => "Auto",
                    };
                    egui::ComboBox::from_id_salt("ws_cb")
                        .selected_text(ws_text)
                        .width(64.0)
                        .show_ui(ui, |ui| {
                            if ui.selectable_value(&mut self.weapon_set, 0, "Auto").changed() {
                                changed = true;
                            }
                            if ui.selectable_value(&mut self.weapon_set, 1, "Set 1").changed() {
                                changed = true;
                            }
                            if ui.selectable_value(&mut self.weapon_set, 2, "Set 2").changed() {
                                changed = true;
                            }
                        });

                    ui.add_space(10.0);
                    ui.label(RichText::new("Min Tag Counts:").small().color(FG_MUTED));
                    if ui
                        .add(egui::DragValue::new(&mut self.min_lesser).range(1..=11).prefix("L:"))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(egui::DragValue::new(&mut self.min_moderate).range(1..=11).prefix("M:"))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(egui::DragValue::new(&mut self.min_greater).range(1..=11).prefix("G:"))
                        .changed()
                    {
                        changed = true;
                    }

                    ui.add_space(10.0);
                    let cb = ui
                        .checkbox(&mut self.offline_only, "Offline-only")
                        .on_hover_text(
                            "Offline-only runs instant local build auditing with zero poe.ninja economy/meta requests.",
                        );
                    if cb.changed() {
                        offline_toggled = true;
                    }
                });
                if changed {
                    self.recompute(false);
                }
                if league_changed || offline_toggled {
                    self.recompute_optimizer();
                    if !self.offline_only && self.report.is_some() {
                        self.ensure_league_context(ctx);
                    }
                }

                ui.add_space(8.0);

                // Character banner card
                egui::Frame::NONE
                    .fill(SURFACE)
                    .corner_radius(CornerRadius::same(4))
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(err) = &self.error_msg {
                            ui.add(egui::Label::new(RichText::new("Error loading build").strong().color(RED)).wrap());
                            ui.add(egui::Label::new(RichText::new(err).small().color(FG)).wrap());
                        } else if self.fetching {
                            ui.label(RichText::new("Fetching character build...").strong().color(ACCENT));
                        } else if let Some(rep) = &self.report {
                            let lv = rep
                                .level
                                .map(|l| format!("Lv {l}"))
                                .unwrap_or_else(|| "Lv ?".to_string());
                            let asc = if rep.ascendancy.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", rep.ascendancy)
                            };
                            let slot_total = rep.active_slots.len();
                            let mut title_parts = Vec::with_capacity(4);
                            if let Some(char_name) = &rep.character_name {
                                title_parts.push(char_name.clone());
                            }
                            title_parts.push(format!("{lv} {}{asc}", rep.class_name));
                            title_parts.push(format!("Weapon Set {}", rep.weapon_set));
                            title_parts.push(format!("{slot_total} Gear Slots"));

                            responsive_left_right(
                                ui,
                                RichText::new(title_parts.join("  |  "))
                                    .strong()
                                    .size(15.0),
                                Some(
                                    RichText::new(format!(
                                        "Fetch: {:.0}ms · Parse: {:.2}ms",
                                        self.last_fetch_ms, self.last_parse_ms
                                    ))
                                    .small()
                                    .color(FG_MUTED),
                                ),
                            );
                            let mut sub_parts = Vec::new();
                            if let Some(slot) = &rep.equipped_pale_sovereign_slot {
                                sub_parts.push(format!("Equipped Pale Sovereign's Demand in {slot}"));
                            } else {
                                sub_parts.push("No Pale Sovereign's Demand equipped".to_string());
                            }
                            if rep.inferred_count > 0 {
                                sub_parts.push(format!(
                                    "Resolved tags from PoB2 DB for {}/{slot_total} untagged item(s)",
                                    rep.inferred_count
                                ));
                            }
                            ui.add(
                                egui::Label::new(RichText::new(sub_parts.join("  •  ")).small().color(FG_MUTED))
                                    .wrap(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Paste a character share link (e.g. pobb.in or poe.ninja) and click Analyze.")
                                        .color(FG_MUTED),
                                )
                                .wrap(),
                            );
                        }
                    });

                ui.add_space(6.0);

                // View tabs + Optimizer category filters (wraps cleanly on small windows)
                let tip_count = self.opt_report.as_ref().map(|o| o.tips.len()).unwrap_or(0);
                let opt_tab_label = if self.opt_report.is_some() {
                    format!("Build Optimizer ({tip_count})")
                } else {
                    "Build Optimizer".to_string()
                };
                ui.horizontal_wrapped(|ui| {
                    let ps_sel = self.active_tab == AppTab::PaleSovereign;
                    let ps_btn = egui::Button::new(
                        RichText::new("Pale Sovereign")
                            .strong()
                            .color(if ps_sel { BG } else { FG }),
                    )
                    .fill(if ps_sel { ACCENT } else { SURFACE_ALT })
                    .min_size(Vec2::new(132.0, 28.0));
                    if ui.add(ps_btn).clicked() {
                        self.active_tab = AppTab::PaleSovereign;
                    }

                    let opt_sel = self.active_tab == AppTab::Optimizer;
                    let opt_btn = egui::Button::new(
                        RichText::new(opt_tab_label)
                            .strong()
                            .color(if opt_sel { BG } else { FG }),
                    )
                    .fill(if opt_sel { ACCENT } else { SURFACE_ALT })
                    .min_size(Vec2::new(152.0, 28.0));
                    if ui.add(opt_btn).clicked() {
                        self.active_tab = AppTab::Optimizer;
                        if !self.offline_only && self.report.is_some() {
                            self.ensure_league_context(ctx);
                        }
                    }

                    let re_sel = self.active_tab == AppTab::StashRegex;
                    let catalog = stash_catalog();
                    let is_ws = catalog
                        .get(self.regex_cat_idx)
                        .map(|c| c.id == "waystone")
                        .unwrap_or(false);
                    let sel_cnt = self.regex_want.len()
                        + self.regex_avoid.len()
                        + if is_ws { self.regex_ws_stats.active_count() } else { 0 };
                    let re_tab_label = if sel_cnt > 0 {
                        format!("Stash Regex ({sel_cnt})")
                    } else {
                        "Stash Regex".to_string()
                    };
                    let re_btn = egui::Button::new(
                        RichText::new(re_tab_label)
                            .strong()
                            .color(if re_sel { BG } else { FG }),
                    )
                    .fill(if re_sel { ACCENT } else { SURFACE_ALT })
                    .min_size(Vec2::new(136.0, 28.0));
                    if ui.add(re_btn).clicked() {
                        self.active_tab = AppTab::StashRegex;
                    }

                    if self.active_tab == AppTab::Optimizer {
                        ui.add_space(12.0);
                        let dmg_n = self
                            .opt_report
                            .as_ref()
                            .map(|o| {
                                o.tips
                                    .iter()
                                    .filter(|t| t.category == TipCategory::Damage)
                                    .count()
                            })
                            .unwrap_or(0);
                        let surv_n = self
                            .opt_report
                            .as_ref()
                            .map(|o| {
                                o.tips
                                    .iter()
                                    .filter(|t| t.category == TipCategory::Survivability)
                                    .count()
                            })
                            .unwrap_or(0);

                        for (flt, lbl) in [
                            (OptFilter::All, format!("All ({tip_count})")),
                            (OptFilter::Damage, format!("Damage ({dmg_n})")),
                            (OptFilter::Survivability, format!("Survivability ({surv_n})")),
                        ] {
                            let sel = self.opt_filter == flt;
                            if ui
                                .selectable_label(sel, RichText::new(lbl).small().strong())
                                .clicked()
                            {
                                self.opt_filter = flt;
                            }
                        }

                        ui.add_space(8.0);
                        let cur_lg = self.league.trim();
                        let mode_lbl = if self.offline_only {
                            RichText::new("Mode: Offline-only").small().color(AMBER)
                        } else if self.league_cache.contains_key(cur_lg) {
                            RichText::new("Mode: Online (poe.ninja live)").small().color(GREEN)
                        } else if self.in_flight_leagues.contains(cur_lg) {
                            RichText::new("Mode: Online (fetching league data...)")
                                .small()
                                .color(BLUE)
                        } else {
                            RichText::new("Mode: Online").small().color(FG_MUTED)
                        };
                        ui.label(mode_lbl);
                    }
                });

                ui.add_space(6.0);

                if self.active_tab == AppTab::Optimizer {
                    self.render_optimizer_tab(ui);
                } else if self.active_tab == AppTab::StashRegex {
                    self.render_stash_regex_tab(ui);
                } else {
                // Split remaining height cleanly (accounting for frame margins/strokes & gap)
                let avail_h = ui.available_height();
                let spacing = 8.0;
                let table_chrome = 14.0;
                let detail_chrome = 22.0;
                let usable_h = (avail_h - spacing - table_chrome - detail_chrome).max(40.0);
                let table_h = usable_h * 0.58;
                let detail_h = usable_h - table_h;

                // Affinity Table
                egui::Frame::NONE
                    .fill(SURFACE)
                    .corner_radius(CornerRadius::same(4))
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_height(table_h);
                        ui.set_max_height(table_h);
                        egui::ScrollArea::both()
                            .id_salt("affinity_table_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if let Some(rep) = &self.report {
                                    let slot_total = rep.active_slots.len();
                                    let by_tag = catalog_by_tag();
                                    let mut rows: Vec<(&str, &str, usize)> = WIKI_TAG_ORDER
                                        .iter()
                                        .map(|&(k, lbl)| {
                                            let c = rep.tag_to_slots.get(k).map(Vec::len).unwrap_or(0);
                                            (k, lbl, c)
                                        })
                                        .collect();
                                    rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(b.1)));

                                    egui::Grid::new("affinity_grid")
                                        .striped(true)
                                        .spacing([12.0, 5.0])
                                        .min_col_width(42.0)
                                        .show(ui, |ui| {
                                            for h in [
                                                "Tag",
                                                "Count",
                                                "L (3)",
                                                "M (5)",
                                                "G (7)",
                                                "Matching Affinities",
                                                "Contributing Equipped Items",
                                            ] {
                                                ui.label(RichText::new(h).strong().color(ACCENT));
                                            }
                                            ui.end_row();

                                            for (tag_key, tag_lbl, cnt) in rows {
                                                let col = if cnt >= 7 {
                                                    GREEN
                                                } else if cnt >= 5 {
                                                    AMBER
                                                } else if cnt >= 3 {
                                                    BLUE
                                                } else if cnt > 0 {
                                                    FG
                                                } else {
                                                    ZERO_COL
                                                };

                                                let is_sel = self.selected_tag.as_deref() == Some(tag_key);
                                                if ui
                                                    .selectable_label(is_sel, RichText::new(tag_lbl).color(col).strong())
                                                    .clicked()
                                                {
                                                    self.selected_tag = if is_sel {
                                                        None
                                                    } else {
                                                        Some(tag_key.to_string())
                                                    };
                                                }

                                                ui.label(RichText::new(format!("{cnt}/{slot_total}")).color(col));
                                                ui.label(RichText::new(format!("{}/3", cnt.min(3))).color(col));
                                                ui.label(RichText::new(format!("{}/5", cnt.min(5))).color(col));
                                                ui.label(RichText::new(format!("{}/7", cnt.min(7))).color(col));

                                                let aff_str = by_tag
                                                    .get(tag_key)
                                                    .map(|list| {
                                                        list.iter()
                                                            .map(|(name, tiers)| {
                                                                let short = name.strip_suffix(" Affinity").unwrap_or(name);
                                                                let ts: Vec<&str> =
                                                                    tiers.iter().map(|t| t.short()).collect();
                                                                format!("{short} [{}]", ts.join("/"))
                                                            })
                                                            .collect::<Vec<_>>()
                                                            .join(", ")
                                                    })
                                                    .unwrap_or_default();
                                                ui.label(RichText::new(aff_str).color(col));

                                                let items_str = rep
                                                    .tag_to_slots
                                                    .get(tag_key)
                                                    .map(|sl| {
                                                        sl.iter()
                                                            .map(|s| format!("{} ({})", s.slot, s.name))
                                                            .collect::<Vec<_>>()
                                                            .join(", ")
                                                    })
                                                    .unwrap_or_else(|| "—".to_string());
                                                ui.label(RichText::new(items_str).color(if cnt > 0 { FG_MUTED } else { ZERO_COL }));
                                                ui.end_row();
                                            }
                                        });
                                } else {
                                    ui.centered_and_justified(|ui| {
                                        ui.label(
                                            RichText::new("Affinity tag counts will appear here after analyzing a build.")
                                                .color(FG_MUTED),
                                        );
                                    });
                                }
                            });
                    });

                ui.add_space(8.0);

                // Details / Equipped Jewel / Trade Groups Preview pane
                egui::Frame::NONE
                    .fill(SURFACE)
                    .corner_radius(CornerRadius::same(4))
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_height(detail_h);
                        ui.set_max_height(detail_h);
                        egui::ScrollArea::vertical()
                            .id_salt("detail_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if let (Some(rep), Some(tr)) = (&self.report, &self.trade) {
                                    if let Some(tag_key) = &self.selected_tag {
                                        render_selected_tag_details(ui, rep, tag_key);
                                    } else {
                                        render_overview_details(ui, rep, tr);
                                    }
                                } else {
                                    ui.label(
                                        RichText::new(
                                            "Tip: Click any tag row in the table above to inspect its Lesser / Moderate / Greater bonus lines.",
                                        )
                                        .color(FG_MUTED),
                                    );
                                }
                            });
                    });
                }
            });
    }
}

fn fmt_compact(v: f64) -> String {
    if v >= 1_000_000.0 {
        format!("{:.2}M", v / 1_000_000.0)
    } else if v >= 10_000.0 {
        format!("{:.1}k", v / 1_000.0)
    } else {
        format!("{:.0}", v)
    }
}

impl PalePobGui {
    fn render_optimizer_tab(&self, ui: &mut egui::Ui) {
        let (Some(rep), Some(snap), Some(opt)) = (&self.report, &self.snapshot, &self.opt_report)
        else {
            egui::Frame::NONE
                .fill(SURFACE)
                .corner_radius(CornerRadius::same(4))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Analyze a character link above to run the Damage & Survivability Build Optimizer.",
                            )
                            .color(FG_MUTED),
                        )
                        .wrap(),
                    );
                });
            return;
        };

        let cur_lg = self.league.trim();
        let lctx = if self.offline_only {
            None
        } else {
            self.league_cache.get(cur_lg)
        };

        // Single vertical ScrollArea wraps Summary Strip + Tip Cards so 620x480 never clips tips
        egui::ScrollArea::vertical()
            .id_salt("optimizer_tips_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
        // Summary Strip (Stats + League Meta + poe.ninja Ladder button)
        egui::Frame::NONE
            .fill(SURFACE)
            .corner_radius(CornerRadius::same(4))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if opt.has_player_stats {
                    let dps = snap.stat("TotalDPS").unwrap_or(0.0);
                    let ehp = snap.stat("TotalEHP").unwrap_or(0.0);
                    let life = snap.stat("Life").unwrap_or(0.0);
                    let es = snap.stat("EnergyShield").unwrap_or(0.0);
                    let phys_hit = snap.stat("PhysicalMaximumHitTaken").unwrap_or(0.0);
                    let fr = snap.stat("FireResist").unwrap_or(0.0);
                    let cr = snap.stat("ColdResist").unwrap_or(0.0);
                    let lr = snap.stat("LightningResist").unwrap_or(0.0);
                    let ch = snap.stat("ChaosResist").unwrap_or(0.0);

                    let mut stats_line = format!(
                        "DPS: {}  •  EHP: {}  •  Life: {:.0}",
                        fmt_compact(dps),
                        fmt_compact(ehp),
                        life
                    );
                    if es >= 50.0 {
                        stats_line.push_str(&format!("  •  ES: {:.0}", es));
                    }
                    stats_line.push_str(&format!(
                        "  •  Res: {:.0}/{:.0}/{:.0}/{:.0}  •  Phys Max Hit: {}  •  {} ({})",
                        fr,
                        cr,
                        lr,
                        ch,
                        fmt_compact(phys_hit),
                        opt.league.league_name,
                        opt.league.mode_badge()
                    ));
                    ui.add(egui::Label::new(RichText::new(stats_line).strong().color(FG)).wrap());
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "No precomputed PoB PlayerStats in XML — auditing gear, passive tree, gems & synergies for {} ({}).",
                                opt.league.league_name,
                                opt.league.mode_badge()
                            ))
                            .color(AMBER),
                        )
                        .wrap(),
                    );
                }

                if let Some(tm) = &opt.tree_meta {
                    let ks = if tm.keystones.is_empty() {
                        String::new()
                    } else {
                        format!("  •  Keystones: {}", tm.keystones.join(", "))
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Passive Tree: {} nodes ({} notables, {} ascendancy){ks}",
                                tm.total_allocated, tm.notable_count, tm.ascendancy_points
                            ))
                            .small()
                            .color(FG_MUTED),
                        )
                        .wrap(),
                    );
                }

                ui.add_space(4.0);

                ui.horizontal_wrapped(|ui| {
                    if self.offline_only {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Offline-only mode: instant local audit active (uncheck Offline-only for live poe.ninja league prices & meta).",
                                )
                                .small()
                                .color(FG_MUTED),
                            )
                            .wrap(),
                        );
                    } else if let Some(lc) = lctx {
                        let mut meta_parts = Vec::new();
                        if !rep.ascendancy.is_empty() {
                            if let Some((pct, trend)) = lc.ascendancy_share(&rep.ascendancy) {
                                let arrow = if trend > 0 {
                                    "↑"
                                } else if trend < 0 {
                                    "↓"
                                } else {
                                    "•"
                                };
                                meta_parts.push(format!(
                                    "{}: {:.1}% of ladder ({arrow})",
                                    rep.ascendancy, pct
                                ));
                            }
                        }
                        if !opt.league.is_ssf {
                            if let Some(rate) = lc.exalted_per_divine {
                                meta_parts.push(format!("1 Div ≈ {:.0} Ex", rate));
                            }
                        }
                        if let Some(m) = &lc.meta {
                            meta_parts.push(format!("{} ladder chars", fmt_compact(m.total_characters as f64)));
                        }
                        meta_parts.push(format!("League sync: {:.0}ms", lc.fetch_ms));
                        ui.label(
                            RichText::new(meta_parts.join("  •  "))
                                .small()
                                .color(GREEN),
                        );

                        let ladder_url = poe_ninja_ladder_url(
                            &lc.league_url,
                            &rep.ascendancy,
                            snap.main_skill_name.as_deref(),
                        );
                        if ui
                            .add(egui::Button::new(RichText::new("Open poe.ninja Ladder").small()))
                            .clicked()
                        {
                            win_helpers::open_url_in_browser(&ladder_url);
                        }
                    } else if self.in_flight_leagues.contains(cur_lg) {
                        ui.label(
                            RichText::new("Fetching live poe.ninja league economy & meta in background...")
                                .small()
                                .color(BLUE),
                        );
                    } else {
                        let fallback_msg = match self.league_errs.get(cur_lg) {
                            Some(e) => format!("Live league sync unavailable (local audit active): {e}"),
                            None => "Local audit active.".to_string(),
                        };
                        ui.add(
                            egui::Label::new(RichText::new(fallback_msg).small().color(AMBER))
                                .wrap(),
                        );
                        let slug = default_league_url_slug(&opt.league.league_name);
                        let ladder_url = poe_ninja_ladder_url(
                            &slug,
                            &rep.ascendancy,
                            snap.main_skill_name.as_deref(),
                        );
                        if ui
                            .add(egui::Button::new(RichText::new("Open poe.ninja Ladder").small()))
                            .clicked()
                        {
                            win_helpers::open_url_in_browser(&ladder_url);
                        }
                    }
                });
            });

        ui.add_space(8.0);

        // Tip Cards inside the same ScrollArea
        egui::Frame::NONE
            .fill(SURFACE)
            .corner_radius(CornerRadius::same(4))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                        let filtered: Vec<_> = opt
                            .tips
                            .iter()
                            .filter(|t| match self.opt_filter {
                                OptFilter::All => true,
                                OptFilter::Damage => t.category == TipCategory::Damage,
                                OptFilter::Survivability => t.category == TipCategory::Survivability,
                            })
                            .collect();

                        if filtered.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "No min-max issues flagged in this category — character looks solid!",
                                    )
                                    .color(GREEN)
                                    .strong(),
                                )
                                .wrap(),
                            );
                            return;
                        }

                        for tip in filtered {
                            let sev_col = match tip.severity {
                                TipSeverity::High => RED,
                                TipSeverity::Medium => AMBER,
                                TipSeverity::Low => BLUE,
                            };
                            let cat_col = match tip.category {
                                TipCategory::Damage => ACCENT,
                                TipCategory::Survivability => GREEN,
                            };

                            egui::Frame::NONE
                                .fill(SURFACE_ALT)
                                .corner_radius(CornerRadius::same(4))
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!("[{}]", tip.severity.label()))
                                                .strong()
                                                .color(sev_col),
                                        );
                                        ui.label(
                                            RichText::new(format!("[{}]", tip.category.label()))
                                                .strong()
                                                .color(cat_col),
                                        );
                                        ui.label(RichText::new(&tip.title).strong().color(FG));

                                        if let Some(cost) = &tip.estimated_cost {
                                            let badge = match tip.cost_tier {
                                                Some(ct) => format!("[{} · {cost}]", ct.label()),
                                                None => format!("[{cost}]"),
                                            };
                                            let badge_col = match tip.cost_tier {
                                                Some(CostTier::BudgetWin) => GREEN,
                                                Some(CostTier::MidUpgrade) => AMBER,
                                                _ => BLUE,
                                            };
                                            ui.label(RichText::new(badge).small().strong().color(badge_col));
                                        } else if let Some(ct) = tip.cost_tier {
                                            ui.label(
                                                RichText::new(format!("[{}]", ct.label()))
                                                    .small()
                                                    .color(FG_MUTED),
                                            );
                                        }

                                        if let Some(url) = &tip.trade_url {
                                            if ui
                                                .add(egui::Button::new(
                                                    RichText::new("Trade2").small().strong().color(ACCENT),
                                                ))
                                                .clicked()
                                            {
                                                win_helpers::open_url_in_browser(url);
                                            }
                                        }
                                    });
                                    if !tip.detail.is_empty() {
                                        ui.add_space(3.0);
                                        ui.add(
                                            egui::Label::new(RichText::new(&tip.detail).color(FG_MUTED))
                                                .wrap(),
                                        );
                                    }
                                    if !tip.items.is_empty() {
                                        ui.add_space(3.0);
                                        for item in &tip.items {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("  •  {item}")).color(FG),
                                                )
                                                .wrap(),
                                            );
                                            ui.add_space(1.0);
                                        }
                                    }
                                    ui.add_space(3.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Fix: {}", tip.action))
                                                .color(FG_MUTED),
                                        )
                                        .wrap(),
                                    );
                                });
                            ui.add_space(6.0);
                        }
            });
            });
    }

    fn current_stash_regex(&self) -> StashRegexResult {
        let catalog = stash_catalog();
        let cat = &catalog[self.regex_cat_idx.min(catalog.len().saturating_sub(1))];
        let lg = self.league.trim();
        let is_valid = |m: &StashModEntry| -> bool {
            m.min_ilvl <= self.regex_ilvl
                && m.is_available_in_league(lg)
                && (self.regex_include_league || !m.is_league_specific())
        };
        let wanted: Vec<&StashModEntry> = self
            .regex_want
            .iter()
            .filter_map(|&idx| cat.mods.get(idx))
            .filter(|m| is_valid(m))
            .collect();
        let avoided: Vec<&StashModEntry> = self
            .regex_avoid
            .iter()
            .filter_map(|&idx| cat.mods.get(idx))
            .filter(|m| is_valid(m))
            .collect();

        let ws_filters = if cat.id == "waystone" {
            Some(self.regex_ws_stats.to_filters())
        } else {
            None
        };

        generate_stash_regex(&StashRegexRequest {
            category: cat,
            include_item_keyword: self.regex_include_kw,
            min_ilvl: if self.regex_include_ilvl {
                Some(self.regex_ilvl)
            } else {
                None
            },
            rarity: self.regex_rarity,
            corrupted: self.regex_corrupted,
            waystone_stats: ws_filters.as_ref(),
            wanted: &wanted,
            avoided: &avoided,
            match_mode: self.regex_match_mode,
            style: self.regex_style,
        })
    }

    fn render_stash_regex_tab(&mut self, ui: &mut egui::Ui) {
        let catalog = stash_catalog();
        if self.regex_cat_idx >= catalog.len() {
            self.regex_cat_idx = 0;
        }
        let prev_cat = self.regex_cat_idx;
        let lg = self.league.trim().to_string();
        let query = self.regex_search.trim().to_ascii_lowercase();

        // Precompute visible mods & search-match count for top-right search badge
        let cur_cat = &catalog[self.regex_cat_idx];
        let matches_search = |m: &StashModEntry, q: &str, ilvl: u32| -> bool {
            if q.is_empty() {
                return false;
            }
            let disp_lc = m.text_at_ilvl(ilvl).to_ascii_lowercase();
            if disp_lc.contains(q)
                || m.source.to_ascii_lowercase().contains(q)
                || m.readable_token.contains(q)
                || m.compact_token.to_ascii_lowercase().contains(q)
            {
                return true;
            }
            // Common PoE1/PoE2 search aliases (e.g., "burning ground" -> "Ignited Ground", "temp chains", "aoe", "no regen")
            let alias_pairs: &[(&str, &str)] = &[
                ("burning", "ignited ground"),
                ("fire ground", "ignited ground"),
                ("temp", "temporal chains"),
                ("tc", "temporal chains"),
                ("ele weak", "elemental weakness"),
                ("no regen", "less recovery rate"),
                ("regen", "recovery rate"),
                ("aoe", "area of effect"),
                ("proj", "projectiles"),
                ("pen", "penetrates"),
                ("deli", "delirious"),
            ];
            alias_pairs.iter().any(|&(alias, target)| {
                let matched = q.contains(alias) || (q.len() >= 3 && alias.starts_with(q));
                matched && disp_lc.contains(target)
            })
        };

        let mut total_matches = 0usize;
        if !query.is_empty() {
            for m in &cur_cat.mods {
                if m.min_ilvl <= self.regex_ilvl
                    && m.is_available_in_league(&lg)
                    && (self.regex_include_league || !m.is_league_specific())
                    && matches_search(m, &query, self.regex_ilvl)
                {
                    total_matches += 1;
                }
            }
        }

        // Top Controls Box (Item Type / iLvl on left, small Search & Highlight bar on top-right)
        egui::Frame::NONE
            .fill(SURFACE)
            .corner_radius(CornerRadius::same(4))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // Row 1: Item Type + iLvl on left, small Search & Highlight bar on top-right
                let wide_row = ui.available_width() >= 760.0;
                if wide_row {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Item Type:").small().color(FG_MUTED));
                        egui::ComboBox::from_id_salt("regex_item_type_cb")
                            .selected_text(&catalog[self.regex_cat_idx].name)
                            .width(170.0)
                            .show_ui(ui, |ui| {
                                for (i, c) in catalog.iter().enumerate() {
                                    ui.selectable_value(&mut self.regex_cat_idx, i, &c.name);
                                }
                            });

                        ui.add_space(6.0);
                        render_ilvl_input(ui, &mut self.regex_ilvl, &mut self.regex_ilvl_text);
                        ui.checkbox(&mut self.regex_include_ilvl, "iLvl regex")
                            .on_hover_text("Adds an exact \"Item Level: >= N\" regex clause.");

                        if !catalog[self.regex_cat_idx].keyword.is_empty() {
                            let kw_lbl = format!("\"{}\"", catalog[self.regex_cat_idx].keyword);
                            ui.checkbox(&mut self.regex_include_kw, kw_lbl)
                                .on_hover_text("Include item type keyword in regex.");
                        }

                        // Top-right compact search bar: anchored first with fixed ID so typing NEVER loses focus
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_sized(
                                [196.0, 24.0],
                                egui::TextEdit::singleline(&mut self.regex_search)
                                    .id(egui::Id::new("stash_regex_search_input"))
                                    .hint_text("Search & highlight mods..."),
                            );
                            if !self.regex_search.is_empty() {
                                if ui.small_button("×").on_hover_text("Clear search").clicked() {
                                    self.regex_search.clear();
                                }
                                let badge_col = if total_matches > 0 { ACCENT } else { RED };
                                ui.label(
                                    RichText::new(format!("{total_matches} match"))
                                        .small()
                                        .strong()
                                        .color(badge_col),
                                );
                            }
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Item Type:").small().color(FG_MUTED));
                        egui::ComboBox::from_id_salt("regex_item_type_cb")
                            .selected_text(&catalog[self.regex_cat_idx].name)
                            .width(160.0)
                            .show_ui(ui, |ui| {
                                for (i, c) in catalog.iter().enumerate() {
                                    ui.selectable_value(&mut self.regex_cat_idx, i, &c.name);
                                }
                            });
                        render_ilvl_input(ui, &mut self.regex_ilvl, &mut self.regex_ilvl_text);
                        ui.checkbox(&mut self.regex_include_ilvl, "iLvl regex");
                        if !catalog[self.regex_cat_idx].keyword.is_empty() {
                            let kw_lbl = format!("\"{}\"", catalog[self.regex_cat_idx].keyword);
                            ui.checkbox(&mut self.regex_include_kw, kw_lbl);
                        }
                        ui.add_sized(
                            [170.0, 24.0],
                            egui::TextEdit::singleline(&mut self.regex_search)
                                .id(egui::Id::new("stash_regex_search_input"))
                                .hint_text("Search & highlight..."),
                        );
                        if !self.regex_search.is_empty() {
                            let badge_col = if total_matches > 0 { ACCENT } else { RED };
                            ui.label(
                                RichText::new(format!("{total_matches}"))
                                    .small()
                                    .strong()
                                    .color(badge_col),
                            );
                            if ui.small_button("×").on_hover_text("Clear search").clicked() {
                                self.regex_search.clear();
                            }
                        }
                    });
                }

                if self.regex_cat_idx != prev_cat {
                    self.regex_want.clear();
                    self.regex_avoid.clear();
                    self.regex_search.clear();
                    self.regex_include_kw = false;
                    self.regex_show_corrupted = false;
                }

                ui.add_space(4.0);

                // Row 2: Compact options strip
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Want:").small().color(FG_MUTED));
                    ui.selectable_value(&mut self.regex_match_mode, MatchMode::All, "All (AND)");
                    ui.selectable_value(&mut self.regex_match_mode, MatchMode::Any, "Any (OR)");

                    ui.add_space(8.0);
                    ui.label(RichText::new("Rarity:").small().color(FG_MUTED));
                    egui::ComboBox::from_id_salt("regex_rarity_cb")
                        .selected_text(self.regex_rarity.label())
                        .width(70.0)
                        .show_ui(ui, |ui| {
                            for rf in [
                                RarityFilter::Any,
                                RarityFilter::Normal,
                                RarityFilter::Magic,
                                RarityFilter::Rare,
                            ] {
                                ui.selectable_value(&mut self.regex_rarity, rf, rf.label());
                            }
                        });

                    ui.add_space(6.0);
                    ui.label(RichText::new("Corrupted:").small().color(FG_MUTED));
                    egui::ComboBox::from_id_salt("regex_corrupt_cb")
                        .selected_text(self.regex_corrupted.label())
                        .width(92.0)
                        .show_ui(ui, |ui| {
                            for cf in [
                                CorruptFilter::Any,
                                CorruptFilter::Uncorrupted,
                                CorruptFilter::Corrupted,
                            ] {
                                ui.selectable_value(&mut self.regex_corrupted, cf, cf.label());
                            }
                        });

                    ui.add_space(8.0);
                    ui.label(RichText::new("Syntax:").small().color(FG_MUTED));
                    ui.selectable_value(&mut self.regex_style, RegexStyle::Compact, "poe2.re")
                        .on_hover_text("Shortest exact poe2.re regex tokens.");
                    ui.selectable_value(&mut self.regex_style, RegexStyle::Readable, "Readable")
                        .on_hover_text("Longer readable phrases.");

                    ui.add_space(8.0);
                    let cat = &catalog[self.regex_cat_idx];
                    let league_mod_cnt = cat
                        .mods
                        .iter()
                        .filter(|m| m.is_league_specific() && m.is_available_in_league(&lg))
                        .count();
                    if league_mod_cnt > 0 {
                        ui.checkbox(
                            &mut self.regex_include_league,
                            format!("League ({league_mod_cnt})"),
                        )
                        .on_hover_text(format!("Include {lg} league-exclusive mods."));
                    }

                    ui.add_space(6.0);
                    if ui.small_button("Clear All").clicked() {
                        self.regex_want.clear();
                        self.regex_avoid.clear();
                        self.regex_search.clear();
                        self.regex_rarity = RarityFilter::Any;
                        self.regex_corrupted = CorruptFilter::Any;
                        self.regex_include_ilvl = false;
                        self.regex_include_kw = false;
                        self.regex_ws_stats.clear();
                    }
                });
            });

        ui.add_space(6.0);

        let cat = &catalog[self.regex_cat_idx];
        let query = self.regex_search.trim().to_ascii_lowercase();

        // Partition eligible mods into clean section boxes: Prefixes, Suffixes, League Mods, Corrupted
        let mut prefixes: Vec<&StashModEntry> = Vec::new();
        let mut suffixes: Vec<&StashModEntry> = Vec::new();
        let mut league_mods: Vec<&StashModEntry> = Vec::new();
        let mut corrupted_mods: Vec<&StashModEntry> = Vec::new();

        for m in &cat.mods {
            if m.min_ilvl > self.regex_ilvl || !m.is_available_in_league(&lg) {
                continue;
            }
            if m.is_league_specific() {
                if self.regex_include_league {
                    league_mods.push(m);
                }
            } else if m.source == "Corrupted" {
                corrupted_mods.push(m);
            } else if m.kind == AffixKind::Suffix {
                suffixes.push(m);
            } else {
                prefixes.push(m);
            }
        }

        // When searching, float highlighted matches to the top of each box so they are immediately visible
        if !query.is_empty() {
            let ilvl = self.regex_ilvl;
            for list in [&mut prefixes, &mut suffixes, &mut league_mods, &mut corrupted_mods] {
                list.sort_by_key(|m| if matches_search(m, &query, ilvl) { 0 } else { 1 });
            }
        }

        // Single ScrollArea holding Waystone Final Stats + Selected Chips + Grouped Mod Boxes
        egui::ScrollArea::vertical()
            .id_salt("stash_regex_mods_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Waystone Final Stats subsection (search by final rolled Item Rarity, Monster Rarity,
                // Monster Effectiveness, Pack Size, Waystone Drop Chance, Tier, Revives, Delirious —
                // regardless of which specific modifiers rolled on the waystone!)
                if cat.id == "waystone" {
                    render_waystone_stats_box(ui, &mut self.regex_ws_stats);
                    ui.add_space(6.0);
                }

                // Selected pills strip (click any pill to remove)
                if !self.regex_want.is_empty() || !self.regex_avoid.is_empty() {
                    let mut rm_want: Option<usize> = None;
                    let mut rm_avoid: Option<usize> = None;
                    egui::Frame::NONE
                        .fill(SURFACE)
                        .corner_radius(CornerRadius::same(4))
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Selected:").small().strong().color(ACCENT));
                                for &idx in &self.regex_want {
                                    if let Some(m) = cat.mods.get(idx) {
                                        let lbl = format!("+ {}  ×", m.readable_token);
                                        if ui
                                            .add(
                                                egui::Button::new(RichText::new(lbl).small().color(GREEN))
                                                    .fill(Color32::from_rgb(24, 52, 36)),
                                            )
                                            .clicked()
                                        {
                                            rm_want = Some(idx);
                                        }
                                    }
                                }
                                for &idx in &self.regex_avoid {
                                    if let Some(m) = cat.mods.get(idx) {
                                        let lbl = format!("! {}  ×", m.readable_token);
                                        if ui
                                            .add(
                                                egui::Button::new(RichText::new(lbl).small().color(RED))
                                                    .fill(Color32::from_rgb(58, 26, 30)),
                                            )
                                            .clicked()
                                        {
                                            rm_avoid = Some(idx);
                                        }
                                    }
                                }
                            });
                        });
                    if let Some(idx) = rm_want {
                        self.regex_want.retain(|&x| x != idx);
                    }
                    if let Some(idx) = rm_avoid {
                        self.regex_avoid.retain(|&x| x != idx);
                    }
                    ui.add_space(6.0);
                }

                // Helper to render one boxed category of clickable mod tiles
                let render_box = |ui: &mut egui::Ui,
                                  title: &str,
                                  accent: Color32,
                                  mods: &[&StashModEntry],
                                  ilvl: u32,
                                  q: &str,
                                  want: &mut Vec<usize>,
                                  avoid: &mut Vec<usize>| {
                    let hit_cnt = if q.is_empty() {
                        0
                    } else {
                        mods.iter().filter(|m| matches_search(m, q, ilvl)).count()
                    };
                    egui::Frame::NONE
                        .fill(SURFACE)
                        .corner_radius(CornerRadius::same(4))
                        .stroke(Stroke::new(
                            if hit_cnt > 0 { 1.5_f32 } else { 1.0_f32 },
                            if hit_cnt > 0 { ACCENT } else { BORDER },
                        ))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("{title} ({})", mods.len()))
                                        .size(14.5)
                                        .strong()
                                        .color(accent),
                                );
                                if hit_cnt > 0 {
                                    ui.label(
                                        RichText::new(format!("• {hit_cnt} match"))
                                            .small()
                                            .strong()
                                            .color(ACCENT),
                                    );
                                }
                                ui.label(
                                    RichText::new("(+ Want / ! Avoid)")
                                        .small()
                                        .color(ZERO_COL),
                                );
                            });
                            ui.add_space(4.0);

                            // Responsive tile grid inside this box (2 cols when box is wide, 1 col when narrow)
                            let avail = ui.available_width();
                            let cols = if avail >= 560.0 { 2 } else { 1 };
                            let gap = 6.0;
                            let tile_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(180.0);

                            for row in mods.chunks(cols) {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for &m in row {
                                        let is_want = want.contains(&m.index);
                                        let is_avoid = avoid.contains(&m.index);
                                        let is_hit = matches_search(m, q, ilvl);
                                        let dimmed = !q.is_empty() && !is_hit && !is_want && !is_avoid;

                                        let fill = if is_want {
                                            Color32::from_rgb(24, 52, 36)
                                        } else if is_avoid {
                                            Color32::from_rgb(58, 26, 30)
                                        } else if is_hit {
                                            Color32::from_rgb(58, 48, 22)
                                        } else {
                                            SURFACE_ALT
                                        };
                                        let stroke = if is_hit {
                                            Stroke::new(1.8_f32, ACCENT)
                                        } else if is_want {
                                            Stroke::new(1.2_f32, GREEN)
                                        } else if is_avoid {
                                            Stroke::new(1.2_f32, RED)
                                        } else {
                                            Stroke::new(1.0_f32, BORDER)
                                        };

                                        let frame_resp = egui::Frame::NONE
                                            .fill(fill)
                                            .corner_radius(CornerRadius::same(4))
                                            .stroke(stroke)
                                            .inner_margin(egui::Margin::symmetric(8, 5))
                                            .show(ui, |ui| {
                                                ui.set_min_width((tile_w - 20.0).max(160.0));
                                                ui.set_max_width((tile_w - 20.0).max(160.0));
                                                ui.horizontal(|ui| {
                                                    if square_icon_button(ui, true, is_want, GREEN, "Want (Include)").clicked() {
                                                        if is_want {
                                                            want.retain(|&x| x != m.index);
                                                        } else {
                                                            avoid.retain(|&x| x != m.index);
                                                            want.push(m.index);
                                                        }
                                                    }

                                                    if square_icon_button(ui, false, is_avoid, RED, "Avoid (Exclude)").clicked() {
                                                        if is_avoid {
                                                            avoid.retain(|&x| x != m.index);
                                                        } else {
                                                            want.retain(|&x| x != m.index);
                                                            avoid.push(m.index);
                                                        }
                                                    }

                                                    let disp = m.text_at_ilvl(ilvl);
                                                    let mut label_text = disp.to_string();
                                                    if m.source != "Core" && m.source != "Corrupted" {
                                                        label_text = format!("[{}] {label_text}", m.source);
                                                    }
                                                    let t_col = if is_want {
                                                        GREEN
                                                    } else if is_avoid {
                                                        RED
                                                    } else if is_hit {
                                                        ACCENT
                                                    } else if dimmed {
                                                        ZERO_COL
                                                    } else {
                                                        FG
                                                    };
                                                    let lbl_resp = ui
                                                        .add(
                                                            egui::Label::new(
                                                                RichText::new(label_text)
                                                                    .size(13.5)
                                                                    .color(t_col),
                                                            )
                                                            .wrap()
                                                            .sense(egui::Sense::click()),
                                                        )
                                                        .on_hover_text(format!(
                                                            "Click: Want  •  Right-click: Avoid\nMin iLvl: {}  |  poe2.re: \"{}\"  |  Readable: \"{}\"",
                                                            m.min_ilvl, m.compact_token, m.readable_token
                                                        ));
                                                    if lbl_resp.clicked() {
                                                        if is_want {
                                                            want.retain(|&x| x != m.index);
                                                        } else {
                                                            avoid.retain(|&x| x != m.index);
                                                            want.push(m.index);
                                                        }
                                                    } else if lbl_resp.secondary_clicked() {
                                                        if is_avoid {
                                                            avoid.retain(|&x| x != m.index);
                                                        } else {
                                                            want.retain(|&x| x != m.index);
                                                            avoid.push(m.index);
                                                        }
                                                    }
                                                });
                                            });
                                        let _ = frame_resp;
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        });
                };

                // Main Prefixes & Suffixes boxes: side-by-side on wide screens, stacked cleanly when narrow
                if !prefixes.is_empty() && !suffixes.is_empty() && ui.available_width() >= 760.0 {
                    ui.columns(2, |cols| {
                        render_box(
                            &mut cols[0],
                            "PREFIXES",
                            BLUE,
                            &prefixes,
                            self.regex_ilvl,
                            &query,
                            &mut self.regex_want,
                            &mut self.regex_avoid,
                        );
                        render_box(
                            &mut cols[1],
                            "SUFFIXES",
                            AMBER,
                            &suffixes,
                            self.regex_ilvl,
                            &query,
                            &mut self.regex_want,
                            &mut self.regex_avoid,
                        );
                    });
                } else {
                    if !prefixes.is_empty() {
                        render_box(
                            ui,
                            "PREFIXES",
                            BLUE,
                            &prefixes,
                            self.regex_ilvl,
                            &query,
                            &mut self.regex_want,
                            &mut self.regex_avoid,
                        );
                        ui.add_space(6.0);
                    }
                    if !suffixes.is_empty() {
                        render_box(
                            ui,
                            "SUFFIXES",
                            AMBER,
                            &suffixes,
                            self.regex_ilvl,
                            &query,
                            &mut self.regex_want,
                            &mut self.regex_avoid,
                        );
                    }
                }

                // League-exclusive mods box (Conquerors of Wraeclast: Desecrated / Bloodmarked / Abyssal)
                if !league_mods.is_empty() {
                    ui.add_space(8.0);
                    render_box(
                        ui,
                        &format!("LEAGUE MODS — {}", lg.to_uppercase()),
                        ACCENT,
                        &league_mods,
                        self.regex_ilvl,
                        &query,
                        &mut self.regex_want,
                        &mut self.regex_avoid,
                    );
                }

                // Corrupted implicits box (collapsed by default to keep UI super clean, auto-opens on search hit!)
                if !corrupted_mods.is_empty() {
                    ui.add_space(8.0);
                    let corr_hits = if query.is_empty() {
                        0
                    } else {
                        corrupted_mods
                            .iter()
                            .filter(|m| matches_search(m, &query, self.regex_ilvl))
                            .count()
                    };
                    let toggle_lbl = if self.regex_show_corrupted || corr_hits > 0 {
                        format!("▼ Hide Corrupted Implicits ({})", corrupted_mods.len())
                    } else {
                        format!("▶ Show Corrupted Implicits ({})", corrupted_mods.len())
                    };
                    if ui.small_button(toggle_lbl).clicked() {
                        self.regex_show_corrupted = !self.regex_show_corrupted;
                    }
                    if self.regex_show_corrupted || corr_hits > 0 {
                        ui.add_space(4.0);
                        render_box(
                            ui,
                            "CORRUPTED IMPLICITS",
                            RED,
                            &corrupted_mods,
                            self.regex_ilvl,
                            &query,
                            &mut self.regex_want,
                            &mut self.regex_avoid,
                        );
                    }
                }
            });
    }
}

fn render_overview_details(
    ui: &mut egui::Ui,
    rep: &CompatibilityReport,
    tr: &TradeSearchPlan,
) {
    let cat = affinity_catalog();
    if let Some(slot) = &rep.equipped_pale_sovereign_slot {
        ui.label(
            RichText::new(format!("EQUIPPED PALE SOVEREIGN'S DEMAND ({slot})"))
                .size(15.0)
                .strong()
                .color(ACCENT),
        );
        ui.add_space(4.0);
        for aff_key in &rep.equipped_pale_sovereign_affinities {
            if let Some(entry) = cat.get(aff_key) {
                let cnt = rep.tag_to_slots.get(&entry.tag).map(Vec::len).unwrap_or(0);
                let cap = entry.tier.cap();
                ui.label(
                    RichText::new(format!(
                        "• {} {} [{} = {}]  ->  {}/{}",
                        entry.tier.label(),
                        entry.name,
                        tag_display(&entry.tag),
                        cnt,
                        cnt.min(cap),
                        cap
                    ))
                    .size(14.5)
                    .strong()
                    .color(if cnt >= cap { GREEN } else { AMBER }),
                );
                for (i, bonus) in entry.bonuses.iter().enumerate() {
                    let active = i + 1 <= cnt;
                    let mark = if active { "✓" } else { "○" };
                    ui.label(
                        RichText::new(format!("    {mark}  {}: {bonus}", i + 1))
                            .size(14.0)
                            .color(if active { FG } else { ZERO_COL }),
                    );
                }
                ui.add_space(4.0);
            }
        }
        ui.add_space(6.0);
    }

    ui.label(
        RichText::new("TRADE2 COUNT GROUPS (click any Tag row above to view its full bonuses)")
            .size(15.0)
            .strong()
            .color(ACCENT),
    );
    ui.add_space(4.0);
    for grp in &tr.groups {
        let items: String = grp
            .entries
            .iter()
            .map(|(e, cnt)| {
                let short = e.name.strip_suffix(" Affinity").unwrap_or(&e.name);
                format!("{short} ({}={cnt})", tag_display(&e.tag))
            })
            .collect::<Vec<_>>()
            .join(", ");
        ui.label(
            RichText::new(format!(
                "• Count >= {}  |  {} ({} filters, tag >= {}):  {}",
                grp.min_count,
                grp.tier.label(),
                grp.entries.len(),
                grp.threshold_used,
                items
            ))
            .size(14.0)
            .color(FG),
        );
        ui.add_space(2.0);
    }
}

fn render_selected_tag_details(
    ui: &mut egui::Ui,
    rep: &CompatibilityReport,
    tag_key: &str,
) {
    let cat = affinity_catalog();
    let by_tag = catalog_by_tag();
    let cnt = rep.tag_to_slots.get(tag_key).map(Vec::len).unwrap_or(0);
    let lbl = tag_display(tag_key);

    ui.label(
        RichText::new(format!(
            "TAG DETAIL — {lbl} ({cnt}/{} equipped slots)   •   click row again for Trade2 overview",
            rep.active_slots.len()
        ))
        .size(15.0)
        .strong()
        .color(ACCENT),
    );
    ui.add_space(3.0);
    if let Some(slots) = rep.tag_to_slots.get(tag_key) {
        let s: String = slots
            .iter()
            .map(|sl| format!("{} ({})", sl.slot, sl.name))
            .collect::<Vec<_>>()
            .join(", ");
        ui.label(RichText::new(format!("Items: {s}")).size(14.0).color(FG_MUTED));
    } else {
        ui.label(RichText::new("Items: None equipped").size(14.0).color(ZERO_COL));
    }
    ui.add_space(6.0);

    if let Some(affs) = by_tag.get(tag_key) {
        for (aff_name, _) in affs {
            for tier in Tier::ALL {
                let key = format!("{} {}", tier.label().to_ascii_lowercase(), aff_name.to_ascii_lowercase());
                if let Some(entry) = cat.get(&key) {
                    let cap = tier.cap();
                    ui.label(
                        RichText::new(format!(
                            "{} {} ({}/{})",
                            tier.label(),
                            aff_name,
                            cnt.min(cap),
                            cap
                        ))
                        .size(14.5)
                        .strong()
                        .color(if cnt >= cap { GREEN } else { FG }),
                    );
                    for (i, bonus) in entry.bonuses.iter().enumerate() {
                        let active = i + 1 <= cnt;
                        let mark = if active { "✓" } else { "○" };
                        ui.label(
                            RichText::new(format!("    {mark}  {}: {bonus}", i + 1))
                                .size(14.0)
                                .color(if active { FG } else { ZERO_COL }),
                        );
                    }
                    ui.add_space(5.0);
                }
            }
        }
    }
}

/// Digits-only compact numeric TextEdit (never uses DragValue's resize cursor).
fn render_digits_field(
    ui: &mut egui::Ui,
    id_salt: &str,
    buf: &mut String,
    width: f32,
    max_chars: usize,
    max_val: u32,
    hint: &str,
    tooltip: &str,
) {
    let resp = ui
        .add_sized(
            [width, 24.0],
            egui::TextEdit::singleline(buf)
                .id(egui::Id::new(id_salt))
                .horizontal_align(egui::Align::Center)
                .char_limit(max_chars)
                .hint_text(hint),
        )
        .on_hover_text(tooltip);
    if buf.bytes().any(|b| !b.is_ascii_digit()) {
        buf.retain(|c| c.is_ascii_digit());
    }
    if let Ok(v) = buf.parse::<u32>() {
        if v > max_val {
            *buf = max_val.to_string();
        }
    }
    let _ = resp;
}

/// Boxed subsection for filtering Waystones by final rolled header stats (Item Rarity, Monster Rarity,
/// Monster Effectiveness, Pack Size, Waystone Drop Chance, Tier, Revives, Delirious) regardless of mods.
fn render_waystone_stats_box(ui: &mut egui::Ui, ws: &mut WaystoneStatInputs) {
    let active_n = ws.active_count();
    egui::Frame::NONE
        .fill(SURFACE)
        .corner_radius(CornerRadius::same(4))
        .stroke(Stroke::new(
            if active_n > 0 { 1.5_f32 } else { 1.0_f32 },
            if active_n > 0 { ACCENT } else { BORDER },
        ))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("WAYSTONE STATS — REGARDLESS OF MODS")
                        .size(14.5)
                        .strong()
                        .color(ACCENT),
                );
                if active_n > 0 {
                    ui.label(
                        RichText::new(format!("• {active_n} active"))
                            .small()
                            .strong()
                            .color(GREEN),
                    );
                }
                ui.add_space(6.0);
                ui.checkbox(&mut ws.delirious, "Delirious")
                    .on_hover_text("Matches Waystones instilled with Delirium (\"delir\").");
                ui.checkbox(&mut ws.round10, "Round down to 10s")
                    .on_hover_text("Rounds % thresholds down to the nearest 10 (e.g. 85% → 80%) to keep regex short.");
                if active_n > 0 {
                    if ui.small_button("Reset Stats").clicked() {
                        ws.clear();
                    }
                }
            });

            ui.add_space(6.0);

            // Clean boxed stat chips: Yield & Monster Final Stats + Tier/Revives
            let stat_box = |ui: &mut egui::Ui,
                            label: &str,
                            id_salt: &str,
                            buf: &mut String,
                            suffix: &str,
                            hint: &str,
                            tooltip: &str| {
                let filled = !buf.trim().is_empty();
                egui::Frame::NONE
                    .fill(if filled { Color32::from_rgb(44, 38, 22) } else { SURFACE_ALT })
                    .corner_radius(CornerRadius::same(4))
                    .stroke(Stroke::new(1.0_f32, if filled { ACCENT } else { BORDER }))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).small().color(if filled { ACCENT } else { FG }));
                            render_digits_field(ui, id_salt, buf, 44.0, 3, 999, hint, tooltip);
                            if !suffix.is_empty() {
                                ui.label(RichText::new(suffix).small().color(FG_MUTED));
                            }
                        });
                    });
            };

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                stat_box(
                    ui,
                    "Item Rarity (IIR) >=",
                    "ws_item_rarity",
                    &mut ws.item_rarity,
                    "%",
                    "e.g. 80",
                    "Minimum final Item Rarity % on the Waystone header (regardless of mods).",
                );
                stat_box(
                    ui,
                    "Monster Rarity >=",
                    "ws_monster_rarity",
                    &mut ws.monster_rarity,
                    "%",
                    "e.g. 50",
                    "Minimum final Monster Rarity % on the Waystone header.",
                );
                stat_box(
                    ui,
                    "Monster Effectiveness >=",
                    "ws_monster_eff",
                    &mut ws.monster_effectiveness,
                    "%",
                    "e.g. 40",
                    "Minimum final Monster Effectiveness % on the Waystone header.",
                );
                stat_box(
                    ui,
                    "Pack Size >=",
                    "ws_pack_size",
                    &mut ws.pack_size,
                    "%",
                    "e.g. 30",
                    "Minimum final Monster Pack Size % on the Waystone header.",
                );
                stat_box(
                    ui,
                    "Waystone Drop >=",
                    "ws_drop_chance",
                    &mut ws.waystone_drop,
                    "%",
                    "e.g. 120",
                    "Minimum final Waystone Drop Chance % on the Waystone header.",
                );

                // Tier Min–Max box
                let tier_filled = !ws.min_tier.trim().is_empty() || !ws.max_tier.trim().is_empty();
                egui::Frame::NONE
                    .fill(if tier_filled { Color32::from_rgb(44, 38, 22) } else { SURFACE_ALT })
                    .corner_radius(CornerRadius::same(4))
                    .stroke(Stroke::new(1.0_f32, if tier_filled { ACCENT } else { BORDER }))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Tier:").small().color(if tier_filled { ACCENT } else { FG }));
                            render_digits_field(
                                ui,
                                "ws_min_tier",
                                &mut ws.min_tier,
                                34.0,
                                2,
                                16,
                                "1",
                                "Minimum Waystone Tier (1–16).",
                            );
                            ui.label(RichText::new("–").small().color(FG_MUTED));
                            render_digits_field(
                                ui,
                                "ws_max_tier",
                                &mut ws.max_tier,
                                34.0,
                                2,
                                16,
                                "16",
                                "Maximum Waystone Tier (1–16).",
                            );
                        });
                    });

                // Revives Min–Max box (0–0 finds 6+ mod Waystones)
                let rev_filled = !ws.min_revives.trim().is_empty() || !ws.max_revives.trim().is_empty();
                egui::Frame::NONE
                    .fill(if rev_filled { Color32::from_rgb(44, 38, 22) } else { SURFACE_ALT })
                    .corner_radius(CornerRadius::same(4))
                    .stroke(Stroke::new(1.0_f32, if rev_filled { ACCENT } else { BORDER }))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Revives:").small().color(if rev_filled { ACCENT } else { FG }));
                            render_digits_field(
                                ui,
                                "ws_min_revives",
                                &mut ws.min_revives,
                                30.0,
                                1,
                                6,
                                "0",
                                "Minimum Revives Available (0–6). Set 0 – 0 to find 6+ mod Waystones.",
                            );
                            ui.label(RichText::new("–").small().color(FG_MUTED));
                            render_digits_field(
                                ui,
                                "ws_max_revives",
                                &mut ws.max_revives,
                                30.0,
                                1,
                                6,
                                "6",
                                "Maximum Revives Available (0–6). Set 0 – 0 to find 6+ mod Waystones.",
                            );
                        });
                    });
            });
        });
}

/// Clean numeric `iLvl:` text input (1..=100) using standard text cursor instead of DragValue's
/// horizontal resize cursor.
fn render_ilvl_input(ui: &mut egui::Ui, ilvl: &mut u32, ilvl_text: &mut String) -> egui::Response {
    ui.label(RichText::new("iLvl:").small().color(FG_MUTED));
    let resp = ui
        .add_sized(
            [42.0, 24.0],
            egui::TextEdit::singleline(ilvl_text)
                .id(egui::Id::new("stash_regex_ilvl_input"))
                .horizontal_align(egui::Align::Center)
                .char_limit(3),
        )
        .on_hover_text("Item Level (1–100) to filter rollable mods and tier ranges.");
    // Keep digits only
    if ilvl_text.bytes().any(|b| !b.is_ascii_digit()) {
        ilvl_text.retain(|c| c.is_ascii_digit());
    }
    if let Ok(parsed) = ilvl_text.parse::<u32>() {
        if parsed > 100 {
            *ilvl = 100;
            *ilvl_text = "100".to_string();
        } else if parsed >= 1 {
            *ilvl = parsed;
        }
    }
    if resp.lost_focus() {
        let clamped = ilvl_text.parse::<u32>().unwrap_or(*ilvl).clamp(1, 100);
        *ilvl = clamped;
        *ilvl_text = clamped.to_string();
    }
    resp
}

/// Exact `22x22` square toggle button with mathematically dead-center vector `+` or `!` icon.
fn square_icon_button(
    ui: &mut egui::Ui,
    is_plus: bool,
    active: bool,
    accent: Color32,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if active {
            accent
        } else if resp.hovered() {
            Color32::from_rgb(46, 52, 64)
        } else {
            SURFACE
        };
        let border_col = if active || resp.hovered() {
            accent
        } else {
            BORDER
        };
        let fg = if active { BG } else { accent };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(3),
            fill,
            Stroke::new(1.0_f32, border_col),
            egui::StrokeKind::Inside,
        );

        let c = rect.center();
        let stroke = Stroke::new(2.0_f32, fg);
        if is_plus {
            painter.line_segment(
                [egui::pos2(c.x - 4.5, c.y), egui::pos2(c.x + 4.5, c.y)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y - 4.5), egui::pos2(c.x, c.y + 4.5)],
                stroke,
            );
        } else {
            painter.line_segment(
                [egui::pos2(c.x, c.y - 5.0), egui::pos2(c.x, c.y + 0.8)],
                stroke,
            );
            painter.circle_filled(egui::pos2(c.x, c.y + 4.2), 1.3_f32, fg);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn main() -> eframe::Result<()> {
    let initial_source = std::env::args().nth(1);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!(
                "PalePOB v{APP_VERSION} — Pale Sovereign, Optimizer & Stash Regex"
            ))
            .with_icon(std::sync::Arc::new(load_app_icon()))
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([620.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "PalePOB",
        options,
        Box::new(move |cc| Ok(Box::new(PalePobGui::new(cc, initial_source)))),
    )
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn test_search_bar_retains_focus_and_ilvl_uses_text_cursor() {
        let ctx = egui::Context::default();
        let search_id = egui::Id::new("stash_regex_search_input");
        let mut search = String::new();
        let mut ilvl = 82u32;
        let mut ilvl_text = "82".to_string();
        let mut ilvl_rect = egui::Rect::NOTHING;

        // Frame 1: request focus on search input (empty)
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ilvl_rect = render_ilvl_input(ui, &mut ilvl, &mut ilvl_text).rect;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = ui.add_sized(
                            [196.0, 24.0],
                            egui::TextEdit::singleline(&mut search)
                                .id(search_id)
                                .hint_text("Search & highlight mods..."),
                        );
                        r.request_focus();
                        if !search.is_empty() {
                            let _ = ui.small_button("×");
                            ui.label("3 match");
                        }
                    });
                });
            });
        });

        // Frame 2: type 's' -> triggers conditional clear/badge siblings to appear
        let mut inp2 = egui::RawInput::default();
        inp2.events.push(egui::Event::Text("s".to_string()));
        let _ = ctx.run(inp2, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ilvl_rect = render_ilvl_input(ui, &mut ilvl, &mut ilvl_text).rect;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_sized(
                            [196.0, 24.0],
                            egui::TextEdit::singleline(&mut search)
                                .id(search_id)
                                .hint_text("Search & highlight mods..."),
                        );
                        if !search.is_empty() {
                            let _ = ui.small_button("×");
                            ui.label("3 match");
                        }
                    });
                });
            });
        });
        assert_eq!(search, "s");
        assert!(
            ctx.memory(|m| m.has_focus(search_id)),
            "search bar must retain focus after first character"
        );

        // Frame 3: type 'h' without re-clicking -> must still append cleanly
        let mut inp3 = egui::RawInput::default();
        inp3.events.push(egui::Event::Text("h".to_string()));
        let _ = ctx.run(inp3, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ilvl_rect = render_ilvl_input(ui, &mut ilvl, &mut ilvl_text).rect;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_sized(
                            [196.0, 24.0],
                            egui::TextEdit::singleline(&mut search)
                                .id(search_id)
                                .hint_text("Search & highlight mods..."),
                        );
                        if !search.is_empty() {
                            let _ = ui.small_button("×");
                            ui.label("3 match");
                        }
                    });
                });
            });
        });
        assert_eq!(search, "sh");
        assert!(ctx.memory(|m| m.has_focus(search_id)));

        // Frame 4: hover over iLvl text box -> cursor must NOT be ResizeHorizontal
        let mut inp4 = egui::RawInput::default();
        inp4.events
            .push(egui::Event::PointerMoved(ilvl_rect.center()));
        let out4 = ctx.run(inp4, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_ilvl_input(ui, &mut ilvl, &mut ilvl_text);
            });
        });
        assert_ne!(
            out4.platform_output.cursor_icon,
            egui::CursorIcon::ResizeHorizontal,
            "iLvl box must not show horizontal resize cursor"
        );
        assert_eq!(out4.platform_output.cursor_icon, egui::CursorIcon::Text);
    }
}
