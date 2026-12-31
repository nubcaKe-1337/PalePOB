#!/usr/bin/env python3
"""Desktop GUI frontend for PalePOB (Pale Sovereign's Demand Compatibility & Trade2 Link).

Built with Python stdlib tkinter and packaged as a standalone PalePOB.exe.
Supports CLI mode too if arguments are passed (e.g. `PalePOB.exe https://pobb.in/...`).
"""

from __future__ import annotations

import sys
import threading
import tkinter as tk
import webbrowser
from tkinter import messagebox, ttk

import pale_sovereign as ps

# Palette (clean PoE2 dark obsidian + antique gold accent)
BG = "#14161a"
SURFACE = "#1c1f26"
SURFACE_ALT = "#232730"
BORDER = "#2f3542"
FG = "#e8eaed"
FG_MUTED = "#9aa3b2"
ACCENT = "#d4a853"
ACCENT_HOVER = "#e5bc69"
GREEN = "#5fd38d"
BLUE = "#6bb5ff"
AMBER = "#f0b85a"
RED = "#f07178"

LEAGUES = (
    "Conquerors of Wraeclast",
    "HC Conquerors of Wraeclast",
    "Standard",
    "Hardcore",
)
STATUSES = ("securable", "available", "online", "any")


class PalePobApp(tk.Tk):
    def __init__(self, initial_source: str | None = None) -> None:
        super().__init__()
        self.title("PalePOB — Pale Sovereign's Demand Checker")
        self.geometry("1100x760")
        self.minsize(900, 620)
        self.configure(bg=BG)

        self.catalog = ps.load_affinity_catalog()
        self.mod_tag_lookup = ps.load_mod_tag_lookup()
        self.catalog_by_tag = ps._group_catalog_by_tag(self.catalog)

        # Cached latest fetch so tweaking league/status/min-counts updates instantly
        self._last_xml: str | None = None
        self._last_label: str | None = None
        self._last_report: ps.CompatibilityReport | None = None
        self._last_trade: ps.TradeSearchPlan | None = None
        self._busy = False

        self._setup_styles()
        self._build_ui()
        if initial_source:
            self.url_var.set(initial_source)
            self.after(100, self._on_analyze)

    def _setup_styles(self) -> None:
        style = ttk.Style(self)
        style.theme_use("clam")

        style.configure(".", background=BG, foreground=FG, font=("Segoe UI", 10))
        style.configure("TFrame", background=BG)
        style.configure("Card.TFrame", background=SURFACE, relief="flat")
        style.configure("TLabel", background=BG, foreground=FG)
        style.configure("Card.TLabel", background=SURFACE, foreground=FG)
        style.configure("Muted.TLabel", background=BG, foreground=FG_MUTED, font=("Segoe UI", 9))
        style.configure("CardMuted.TLabel", background=SURFACE, foreground=FG_MUTED, font=("Segoe UI", 9))
        style.configure("Title.TLabel", background=BG, foreground=ACCENT, font=("Segoe UI Semibold", 14))
        style.configure("Section.TLabel", background=BG, foreground=ACCENT, font=("Segoe UI Semibold", 10))
        style.configure("Banner.TLabel", background=SURFACE, foreground=FG, font=("Segoe UI Semibold", 11))

        style.configure(
            "Accent.TButton",
            background=ACCENT,
            foreground="#14161a",
            font=("Segoe UI Semibold", 10),
            borderwidth=0,
            padding=(14, 6),
        )
        style.map(
            "Accent.TButton",
            background=[("active", ACCENT_HOVER), ("disabled", "#5c5340")],
            foreground=[("disabled", "#999999")],
        )

        style.configure(
            "Secondary.TButton",
            background=SURFACE_ALT,
            foreground=FG,
            font=("Segoe UI", 9),
            borderwidth=1,
            bordercolor=BORDER,
            padding=(10, 5),
        )
        style.map("Secondary.TButton", background=[("active", "#2e3440")])

        style.configure(
            "TEntry",
            fieldbackground=SURFACE_ALT,
            foreground=FG,
            insertcolor=FG,
            bordercolor=BORDER,
            lightcolor=BORDER,
            darkcolor=BORDER,
            padding=5,
        )
        style.configure(
            "TCombobox",
            fieldbackground=SURFACE_ALT,
            background=SURFACE_ALT,
            foreground=FG,
            arrowcolor=ACCENT,
            bordercolor=BORDER,
            padding=4,
        )
        style.map(
            "TCombobox",
            fieldbackground=[("readonly", SURFACE_ALT)],
            foreground=[("readonly", FG)],
        )
        style.configure(
            "TSpinbox",
            fieldbackground=SURFACE_ALT,
            background=SURFACE_ALT,
            foreground=FG,
            arrowcolor=ACCENT,
            bordercolor=BORDER,
            padding=3,
        )

        style.configure(
            "Treeview",
            background=SURFACE,
            fieldbackground=SURFACE,
            foreground=FG,
            rowheight=26,
            borderwidth=0,
            font=("Segoe UI", 9),
        )
        style.configure(
            "Treeview.Heading",
            background=SURFACE_ALT,
            foreground=ACCENT,
            font=("Segoe UI Semibold", 9),
            borderwidth=0,
            padding=(6, 6),
        )
        style.map("Treeview", background=[("selected", "#2e3b4e")], foreground=[("selected", "#ffffff")])
        style.map("Treeview.Heading", background=[("active", "#2c313c")])

    def _build_ui(self) -> None:
        outer = ttk.Frame(self, padding=14)
        outer.pack(fill="both", expand=True)

        # Header
        hdr = ttk.Frame(outer)
        hdr.pack(fill="x", pady=(0, 8))
        ttk.Label(hdr, text="Pale Sovereign's Demand — Compatibility & Trade2 Generator", style="Title.TLabel").pack(
            side="left"
        )
        ttk.Label(
            hdr,
            text="pobb.in · Maxroll · poe.ninja · poe2db · Pastebin · Rentry · PoB Code",
            style="Muted.TLabel",
        ).pack(side="right", pady=(4, 0))

        # Input row
        inp_row = ttk.Frame(outer)
        inp_row.pack(fill="x", pady=(0, 8))

        self.url_var = tk.StringVar()
        self.url_entry = ttk.Entry(inp_row, textvariable=self.url_var, font=("Consolas", 10))
        self.url_entry.pack(side="left", fill="x", expand=True, padx=(0, 8))
        self.url_entry.bind("<Return>", lambda _e: self._on_analyze())
        self.url_entry.focus_set()

        ttk.Button(inp_row, text="Paste", style="Secondary.TButton", command=self._on_paste).pack(
            side="left", padx=(0, 6)
        )
        self.analyze_btn = ttk.Button(inp_row, text="Analyze Build", style="Accent.TButton", command=self._on_analyze)
        self.analyze_btn.pack(side="left")

        # Options row
        opt_row = ttk.Frame(outer)
        opt_row.pack(fill="x", pady=(0, 10))

        ttk.Label(opt_row, text="League:", style="Muted.TLabel").pack(side="left", padx=(0, 4))
        self.league_var = tk.StringVar(value=ps.DEFAULT_LEAGUE)
        league_cb = ttk.Combobox(opt_row, textvariable=self.league_var, values=LEAGUES, width=24)
        league_cb.pack(side="left", padx=(0, 12))
        league_cb.bind("<<ComboboxSelected>>", lambda _e: self._recompute_from_cache())
        league_cb.bind("<FocusOut>", lambda _e: self._recompute_from_cache())

        ttk.Label(opt_row, text="Status:", style="Muted.TLabel").pack(side="left", padx=(0, 4))
        self.status_var = tk.StringVar(value=ps.DEFAULT_TRADE_STATUS)
        status_cb = ttk.Combobox(opt_row, textvariable=self.status_var, values=STATUSES, state="readonly", width=10)
        status_cb.pack(side="left", padx=(0, 12))
        status_cb.bind("<<ComboboxSelected>>", lambda _e: self._recompute_from_cache())

        ttk.Label(opt_row, text="Weapon Set:", style="Muted.TLabel").pack(side="left", padx=(0, 4))
        self.ws_var = tk.StringVar(value="Auto")
        ws_cb = ttk.Combobox(opt_row, textvariable=self.ws_var, values=("Auto", "Set 1", "Set 2"), state="readonly", width=7)
        ws_cb.pack(side="left", padx=(0, 14))
        ws_cb.bind("<<ComboboxSelected>>", lambda _e: self._recompute_from_cache())

        ttk.Label(opt_row, text="Trade Min Tag Counts — Lesser:", style="Muted.TLabel").pack(side="left", padx=(0, 4))
        self.min_l_var = tk.IntVar(value=ps.DEFAULT_TIER_MINS["lesser"])
        ttk.Spinbox(opt_row, from_=1, to=11, width=3, textvariable=self.min_l_var, command=self._recompute_from_cache).pack(
            side="left", padx=(0, 8)
        )

        ttk.Label(opt_row, text="Moderate:", style="Muted.TLabel").pack(side="left", padx=(0, 4))
        self.min_m_var = tk.IntVar(value=ps.DEFAULT_TIER_MINS["moderate"])
        ttk.Spinbox(opt_row, from_=1, to=11, width=3, textvariable=self.min_m_var, command=self._recompute_from_cache).pack(
            side="left", padx=(0, 8)
        )

        ttk.Label(opt_row, text="Greater:", style="Muted.TLabel").pack(side="left", padx=(0, 4))
        self.min_g_var = tk.IntVar(value=ps.DEFAULT_TIER_MINS["greater"])
        ttk.Spinbox(opt_row, from_=1, to=11, width=3, textvariable=self.min_g_var, command=self._recompute_from_cache).pack(
            side="left"
        )

        # Character summary & equipped jewel card
        summary_card = ttk.Frame(outer, style="Card.TFrame", padding=(12, 8))
        summary_card.pack(fill="x", pady=(0, 10))
        self.banner_var = tk.StringVar(value="Paste a character share link (e.g. https://pobb.in/...) and click Analyze Build.")
        ttk.Label(summary_card, textvariable=self.banner_var, style="Banner.TLabel").pack(anchor="w")
        self.subbanner_var = tk.StringVar(value="")
        ttk.Label(summary_card, textvariable=self.subbanner_var, style="CardMuted.TLabel").pack(anchor="w", pady=(2, 0))

        # Main split: Affinity tag table (top) + Details / Equipped Jewel pane (middle)
        paned = ttk.PanedWindow(outer, orient="vertical")
        paned.pack(fill="both", expand=True, pady=(0, 10))

        # Table frame
        table_frame = ttk.Frame(paned)
        cols = ("tag", "count", "lesser", "moderate", "greater", "affinities", "items")
        self.tree = ttk.Treeview(table_frame, columns=cols, show="headings", selectmode="browse")
        self.tree.heading("tag", text="Tag")
        self.tree.heading("count", text="Count")
        self.tree.heading("lesser", text="L (3)")
        self.tree.heading("moderate", text="M (5)")
        self.tree.heading("greater", text="G (7)")
        self.tree.heading("affinities", text="Matching Affinities")
        self.tree.heading("items", text="Contributing Equipped Items")

        self.tree.column("tag", width=110, stretch=False)
        self.tree.column("count", width=62, anchor="center", stretch=False)
        self.tree.column("lesser", width=54, anchor="center", stretch=False)
        self.tree.column("moderate", width=58, anchor="center", stretch=False)
        self.tree.column("greater", width=54, anchor="center", stretch=False)
        self.tree.column("affinities", width=310, stretch=True)
        self.tree.column("items", width=410, stretch=True)

        self.tree.tag_configure("max_all", foreground=GREEN)
        self.tree.tag_configure("max_mod", foreground=AMBER)
        self.tree.tag_configure("max_less", foreground=BLUE)
        self.tree.tag_configure("low", foreground=FG)
        self.tree.tag_configure("zero", foreground="#687080")

        vsb = ttk.Scrollbar(table_frame, orient="vertical", command=self.tree.yview)
        self.tree.configure(yscrollcommand=vsb.set)
        self.tree.pack(side="left", fill="both", expand=True)
        vsb.pack(side="right", fill="y")
        self.tree.bind("<<TreeviewSelect>>", self._on_tag_selected)
        paned.add(table_frame, weight=3)

        # Details box (equipped jewel + selected tag bonuses + trade group preview)
        detail_frame = ttk.Frame(paned)
        self.detail_text = tk.Text(
            detail_frame,
            bg=SURFACE,
            fg=FG,
            insertbackground=FG,
            relief="flat",
            borderwidth=0,
            font=("Consolas", 9),
            padx=10,
            pady=8,
            wrap="word",
            state="disabled",
            height=10,
        )
        dsb = ttk.Scrollbar(detail_frame, orient="vertical", command=self.detail_text.yview)
        self.detail_text.configure(yscrollcommand=dsb.set)
        self.detail_text.pack(side="left", fill="both", expand=True)
        dsb.pack(side="right", fill="y")
        paned.add(detail_frame, weight=2)

        # Bottom Trade2 action bar
        trade_card = ttk.Frame(outer, style="Card.TFrame", padding=(12, 10))
        trade_card.pack(fill="x")

        top_trade = ttk.Frame(trade_card, style="Card.TFrame")
        top_trade.pack(fill="x", pady=(0, 6))
        ttk.Label(top_trade, text="PoE2 Trade2 Search Link (3 Count Groups — Ordered by Tag Count Desc)", style="Section.TLabel").pack(
            side="left"
        )
        self.trade_status_var = tk.StringVar(value="")
        ttk.Label(top_trade, textvariable=self.trade_status_var, style="CardMuted.TLabel").pack(side="right")

        url_row = ttk.Frame(trade_card, style="Card.TFrame")
        url_row.pack(fill="x")
        self.trade_url_var = tk.StringVar()
        self.trade_url_entry = ttk.Entry(url_row, textvariable=self.trade_url_var, state="readonly", font=("Consolas", 9))
        self.trade_url_entry.pack(side="left", fill="x", expand=True, padx=(0, 8))

        self.copy_btn = ttk.Button(
            url_row, text="Copy Trade Link", style="Secondary.TButton", command=self._on_copy_trade, state="disabled"
        )
        self.copy_btn.pack(side="left", padx=(0, 6))

        self.open_btn = ttk.Button(
            url_row, text="Open Trade2 in Browser", style="Accent.TButton", command=self._on_open_trade, state="disabled"
        )
        self.open_btn.pack(side="left")

    def _on_paste(self) -> None:
        try:
            clip = self.clipboard_get().strip()
        except tk.TclError:
            return
        self.url_var.set(clip)
        if clip:
            self._on_analyze()

    def _selected_weapon_set(self) -> int | None:
        v = self.ws_var.get()
        if v == "Set 1":
            return 1
        if v == "Set 2":
            return 2
        return None

    def _on_analyze(self) -> None:
        if self._busy:
            return
        source = self.url_var.get().strip()
        if not source:
            messagebox.showinfo("PalePOB", "Paste a character share link (e.g. https://pobb.in/...) or PoB code first.")
            return

        self._busy = True
        self.analyze_btn.configure(state="disabled")
        self.banner_var.set("Fetching and analyzing build...")
        self.subbanner_var.set("")

        def worker() -> None:
            try:
                xml_text, label = ps.load_build_source(source)
                self.after(0, lambda: self._on_fetch_success(xml_text, label))
            except Exception as exc:
                err_msg = str(exc)
                self.after(0, lambda: self._on_fetch_error(err_msg))

        threading.Thread(target=worker, daemon=True).start()

    def _on_fetch_success(self, xml_text: str, label: str) -> None:
        self._busy = False
        self.analyze_btn.configure(state="normal")
        self._last_xml = xml_text
        self._last_label = label
        self._recompute_from_cache()

    def _on_fetch_error(self, err_msg: str) -> None:
        self._busy = False
        self.analyze_btn.configure(state="normal")
        self.banner_var.set("Could not load build.")
        self.subbanner_var.set(err_msg)
        messagebox.showerror("Load Error", err_msg)

    def _recompute_from_cache(self) -> None:
        if not self._last_xml or not self._last_label:
            return
        try:
            min_l = max(1, int(self.min_l_var.get()))
            min_m = max(1, int(self.min_m_var.get()))
            min_g = max(1, int(self.min_g_var.get()))
        except (ValueError, tk.TclError):
            min_l, min_m, min_g = 3, 5, 6

        report = ps.analyze_xml_text(
            self._last_xml,
            self._last_label,
            self.catalog,
            weapon_set_override=self._selected_weapon_set(),
            mod_tag_lookup=self.mod_tag_lookup,
        )
        trade = ps.build_trade_search(
            report,
            league=self.league_var.get().strip() or ps.DEFAULT_LEAGUE,
            status=self.status_var.get().strip() or ps.DEFAULT_TRADE_STATUS,
            min_lesser=min_l,
            min_moderate=min_m,
            min_greater=min_g,
        )
        self._last_report = report
        self._last_trade = trade
        self._populate_results(report, trade)

    def _populate_results(self, report: ps.CompatibilityReport, trade: ps.TradeSearchPlan) -> None:
        c = report.character
        lv = f"Lv {c.level}" if c.level is not None else "Lv ?"
        asc = f" ({c.ascendancy})" if c.ascendancy else ""
        slot_total = len(report.active_slots)
        self.banner_var.set(f"{c.rel_name}  |  {lv} {c.class_name}{asc}  |  Weapon Set {report.weapon_set}  |  {slot_total} Gear Slots")

        notes: list[str] = []
        if report.equipped_pale_sovereign_slot:
            notes.append(f"Equipped Pale Sovereign's Demand in {report.equipped_pale_sovereign_slot}")
        else:
            notes.append("No Pale Sovereign's Demand equipped")
        if report.inferred_items:
            notes.append(f"Resolved tags from PoB2 DB for {len(report.inferred_items)}/{slot_total} untagged item(s)")
        self.subbanner_var.set("  •  ".join(notes))

        # Populate table
        for row_id in self.tree.get_children():
            self.tree.delete(row_id)

        rows: list[tuple[str, str, list[ps.EquippedSlot]]] = []
        for tag_key, tag_label in ps.WIKI_TAG_ORDER:
            rows.append((tag_key, tag_label, report.tag_to_slots.get(tag_key, [])))
        rows.sort(key=lambda r: (-len(r[2]), r[1]))

        for tag_key, tag_label, slots in rows:
            cnt = len(slots)
            aff_list = self.catalog_by_tag.get(tag_key, [])
            aff_str = ", ".join(f"{name.removesuffix(' Affinity')} [{'/'.join(tiers)}]" for name, tiers in aff_list)
            item_str = ", ".join(f"{s.slot} ({s.name})" for s in slots) if slots else "—"

            if cnt >= 7:
                row_tag = "max_all"
            elif cnt >= 5:
                row_tag = "max_mod"
            elif cnt >= 3:
                row_tag = "max_less"
            elif cnt > 0:
                row_tag = "low"
            else:
                row_tag = "zero"

            self.tree.insert(
                "",
                "end",
                iid=tag_key,
                values=(
                    tag_label,
                    f"{cnt}/{slot_total}",
                    f"{min(cnt, 3)}/3",
                    f"{min(cnt, 5)}/5",
                    f"{min(cnt, 7)}/7",
                    aff_str,
                    item_str,
                ),
                tags=(row_tag,),
            )

        # Populate trade bar
        self.trade_url_var.set(trade.url)
        self.copy_btn.configure(state="normal")
        self.open_btn.configure(state="normal")
        total_filters = sum(len(g.entries) for g in trade.groups)
        grp_summary = "  |  ".join(f"{g.tier.title()}: {len(g.entries)}" for g in trade.groups)
        self.trade_status_var.set(f"{total_filters} filters ({grp_summary})")

        # Render overview details
        self._render_details_overview(report, trade)

    def _set_detail_text(self, text: str) -> None:
        self.detail_text.configure(state="normal")
        self.detail_text.delete("1.0", "end")
        self.detail_text.insert("1.0", text)
        self.detail_text.configure(state="disabled")

    def _render_details_overview(self, report: ps.CompatibilityReport, trade: ps.TradeSearchPlan) -> None:
        lines: list[str] = []
        if report.equipped_pale_sovereign_slot:
            lines.append(f"EQUIPPED PALE SOVEREIGN'S DEMAND ({report.equipped_pale_sovereign_slot}):")
            for aff_key in report.equipped_pale_sovereign_affinities:
                entry = report.catalog.get(aff_key)
                if not entry:
                    continue
                cnt = len(report.tag_to_slots.get(entry.tag, []))
                cap = ps.TIER_CAPS[entry.tier]
                tag_lbl = ps.TAG_DISPLAY.get(entry.tag, entry.tag)
                lines.append(f"  • {entry.tier.title()} {entry.name} [{tag_lbl} = {cnt}] -> {min(cnt, cap)}/{cap}")
                for idx, bonus in enumerate(entry.bonuses, start=1):
                    mark = "[x]" if idx <= cnt else "[ ]"
                    lines.append(f"      {mark} {idx}: {bonus}")
            lines.append("")

        lines.append("TRADE2 STAT FILTER GROUPS (click any Tag row above to inspect its full bonuses):")
        for grp in trade.groups:
            items_str = ", ".join(
                f"{e.name.removesuffix(' Affinity')} ({ps.TAG_DISPLAY.get(e.tag, e.tag)}={cnt})"
                for e, cnt in grp.entries
            )
            lines.append(
                f"  • Count >= {grp.min_count} | {grp.tier.title():<8} [{len(grp.entries)} filters, tag >= {grp.threshold_used}]: {items_str}"
            )
        self._set_detail_text("\n".join(lines))

    def _on_tag_selected(self, _event: object) -> None:
        if not self._last_report:
            return
        sel = self.tree.selection()
        if not sel:
            return
        tag_key = sel[0]
        report = self._last_report
        cnt = len(report.tag_to_slots.get(tag_key, []))
        tag_lbl = ps.TAG_DISPLAY.get(tag_key, tag_key.replace("_", " ").title())
        slots = report.tag_to_slots.get(tag_key, [])

        lines = [f"TAG DETAIL — {tag_lbl} ({cnt}/{len(report.active_slots)} equipped slots)"]
        if slots:
            lines.append("Items: " + ", ".join(f"{s.slot} ({s.name})" for s in slots))
        else:
            lines.append("Items: None equipped")
        lines.append("")

        for aff_name, _ in self.catalog_by_tag.get(tag_key, []):
            for tier in ps.TIER_ORDER:
                entry = report.catalog.get(f"{tier} {aff_name.lower()}")
                if not entry:
                    continue
                cap = ps.TIER_CAPS[tier]
                lines.append(f"  {tier.title()} {aff_name} ({min(cnt, cap)}/{cap}):")
                for idx, bonus in enumerate(entry.bonuses, start=1):
                    mark = "[x]" if idx <= cnt else "[ ]"
                    lines.append(f"    {mark} {idx}: {bonus}")
        self._set_detail_text("\n".join(lines))

    def _on_copy_trade(self) -> None:
        if not self._last_trade:
            return
        self.clipboard_clear()
        self.clipboard_append(self._last_trade.url)
        self.update()
        self.trade_status_var.set("Copied Trade2 URL to clipboard!")

    def _on_open_trade(self) -> None:
        if not self._last_trade:
            return
        webbrowser.open(self._last_trade.url)


def main() -> int:
    initial_source = sys.argv[1] if len(sys.argv) > 1 else None
    app = PalePobApp(initial_source=initial_source)
    app.mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
