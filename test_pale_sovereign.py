"""Tests for pale_sovereign.py — share links, tag parsing, and Trade2 URL generation."""

from __future__ import annotations

import base64
import re
import zlib
from pathlib import Path

import pytest

import pale_sovereign as ps

SAMBO_XML = Path(
    r"D:\GameMods\Path of Exile 2\PathOfBuildingCommunity-PoE2-Portable\Builds\Duelist\samboCade.xml"
)


@pytest.mark.parametrize(
    ("url", "expected_download"),
    [
        ("https://pobb.in/VDXA7K6woDtV", "https://pobb.in/pob/VDXA7K6woDtV"),
        ("https://pobb.in/pob/VDXA7K6woDtV", "https://pobb.in/pob/VDXA7K6woDtV"),
        ("https://pobb.in/VDXA7K6woDtV/raw", "https://pobb.in/pob/VDXA7K6woDtV"),
        ("https://maxroll.gg/poe2/pob/some-build", "https://maxroll.gg/poe2/api/pob/some-build"),
        ("https://poe.ninja/poe2/pob/abc123", "https://poe.ninja/poe2/pob/raw/abc123"),
        ("https://poe2.ninja/pob/abc123", "https://poe.ninja/poe2/pob/raw/abc123"),
        (
            "https://poe.ninja/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm",
            "https://poe.ninja/poe2/pob/raw/profile/code/Excess-1563/conquerorsofwraeclast/DOOM_Swarm",
        ),
        (
            "https://poe.ninja/en/poe2/profile/Excess-1563/conquerorsofwraeclast/character/DOOM_Swarm/passive-tree?foo=1",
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
        ("pob2://pobbin/VDXA7K6woDtV", "https://pobb.in/pob/VDXA7K6woDtV"),
        ("https://poe2db.tw/pob/abc123", "https://poe2db.tw/pob/abc123/raw"),
        ("https://pastebin.com/AbCd1234", "https://pastebin.com/raw/AbCd1234"),
        ("https://pastebinp.com/AbCd1234", "https://pastebinp.com/raw/AbCd1234"),
        ("https://rentry.co/abc123", "https://rentry.co/paste/abc123/raw"),
    ],
)
def test_supported_site_download_urls(url: str, expected_download: str) -> None:
    site = ps.find_build_site(url)
    assert site is not None
    assert site.download_url(url) == expected_download


def test_unsupported_url_raises_clear_error() -> None:
    with pytest.raises(ValueError, match="Unsupported build URL"):
        ps.fetch_build_from_url("https://example.com/not-a-build")


def test_decode_pob_code_supports_zlib_and_raw_deflate() -> None:
    xml = '<PathOfBuilding><Build level="90" className="Duelist"/></PathOfBuilding>'
    zlib_code = base64.urlsafe_b64encode(zlib.compress(xml.encode("utf-8"))).decode("ascii")
    assert ps.decode_pob_code(zlib_code) == xml

    comp = zlib.compressobj(wbits=-zlib.MAX_WBITS)
    raw_bytes = comp.compress(xml.encode("utf-8")) + comp.flush()
    raw_code = base64.urlsafe_b64encode(raw_bytes).decode("ascii")
    assert ps.decode_pob_code(raw_code) == xml


def test_bundled_catalog_has_all_97_affinities_and_trade_ids() -> None:
    catalog = ps.load_affinity_catalog()
    assert len(catalog) == 97
    for entry in catalog.values():
        assert entry.trade_id and entry.trade_id.startswith("explicit.stat_")
        assert len(entry.bonuses) == ps.TIER_CAPS[entry.tier]


def test_parse_item_skips_enchant_and_rune_tags() -> None:
    raw = """
Rarity: RARE
Behemoth League
Vaal Greaves
Implicits: 4
{enchant}{rune}Bonded: +20 to maximum Life
{enchant}{rune}+18% to Fire Resistance
{tags:defences,armour}{enchant}(15-25)% increased Armour
{tags:fire}{range:0.5}+10% to Fire Resistance
{tags:speed}{prefix}35% increased Movement Speed
{tags:resource,life}{prefix}+150 to maximum Life
Corrupted
"""
    name, base, rarity, tags, has_meta, granted = ps.parse_item_text(raw)
    assert name == "Behemoth League"
    assert base == "Vaal Greaves"
    assert rarity == "RARE"
    assert has_meta is True
    assert granted == []
    assert "armour" not in tags
    assert {"fire", "speed", "life", "resource"}.issubset(tags)


def test_parse_item_respects_selected_variant() -> None:
    raw = """
Rarity: UNIQUE
Test Unique
Gold Ring
Selected Variant: 2
Implicits: 0
{variant:1}{tags:fire}+20% to Fire Resistance
{variant:2}{tags:cold}+20% to Cold Resistance
"""
    _, _, _, tags, _, _ = ps.parse_item_text(raw)
    assert "cold" in tags
    assert "fire" not in tags


def test_ritualist_ring_3_slot_is_counted() -> None:
    xml = """<PathOfBuilding>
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
    </PathOfBuilding>"""
    catalog = ps.load_affinity_catalog()
    lookup = ps.load_mod_tag_lookup()
    report = ps.analyze_xml_text(xml, "ritualist", catalog, mod_tag_lookup=lookup)
    assert len(report.active_slots) == 3
    assert len(report.tag_to_slots["life"]) == 3


def test_trade_search_groups_by_tier_and_orders_desc() -> None:
    # Build synthetic character with Life=8, Resistance=7, Fire=6, Cold=4, Physical=3
    slot_tags = {
        "Weapon 1": "life,fire,physical",
        "Weapon 2": "life,resistance,fire",
        "Helmet": "life,resistance,fire",
        "Body Armour": "life,resistance,fire,cold",
        "Gloves": "life,resistance,fire,cold,physical",
        "Boots": "life,resistance,fire,cold",
        "Amulet": "life,resistance,cold",
        "Ring 1": "life,resistance,physical",
    }
    items_xml = []
    slots_xml = []
    for i, (slot_name, tags) in enumerate(slot_tags.items(), start=1):
        items_xml.append(
            f'<Item id="{i}">\nRarity: RARE\nItem {i}\nBase\nImplicits: 0\n{{tags:{tags}}}Dummy Mod\n</Item>'
        )
        slots_xml.append(f'<Slot name="{slot_name}" itemId="{i}"/>')
    xml = (
        '<PathOfBuilding><Build level="95" className="Duelist" ascendClassName="Master at Arms"/>'
        f'<Items activeItemSet="1">{"".join(items_xml)}<ItemSet id="1">{"".join(slots_xml)}</ItemSet></Items>'
        "</PathOfBuilding>"
    )

    catalog = ps.load_affinity_catalog()
    report = ps.analyze_xml_text(xml, "synthetic", catalog)
    trade = ps.build_trade_search(report)

    # Condition 1: 3 separate `count` stat filter groups (Lesser, Moderate, Greater)
    assert [g.tier for g in trade.groups] == ["lesser", "moderate", "greater"]
    assert len(trade.query["stats"]) == 3
    for st in trade.query["stats"]:
        assert st["type"] == "count"
        assert st["value"] == {"min": 1}

    # Verify exact PoE2 stat ID prefixes per tier group
    expected_prefix = {
        "lesser": "explicit.stat_1867001943|",
        "moderate": "explicit.stat_3850797892|",
        "greater": "explicit.stat_2541588780|",
    }
    id_to_entry = {e.trade_id: e for e in catalog.values()}
    tag_counts = {t: len(s) for t, s in report.tag_to_slots.items()}

    # Condition 2: Inside each count group, affinities are ordered by tag count descending
    for grp, st in zip(trade.groups, trade.query["stats"]):
        filter_ids = [f["id"] for f in st["filters"]]
        assert all(fid.startswith(expected_prefix[grp.tier]) for fid in filter_ids)
        counts_in_order = [tag_counts[id_to_entry[fid].tag] for fid in filter_ids]
        assert counts_in_order == sorted(counts_in_order, reverse=True)
        assert counts_in_order == [cnt for _, cnt in grp.entries]

    # Verify stateless URL round-trips to the exact query dict
    assert trade.url.startswith("https://www.pathofexile.com/trade2/search/poe2/Conquerors%20of%20Wraeclast/")
    encoded_segment = trade.url.rsplit("/", 1)[-1]
    assert ps.decode_trade2_query(encoded_segment) == trade.query


def test_interactive_accepts_pasted_pob_code(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    minimal_xml = """<PathOfBuilding>
      <Build level="91" className="Duelist" ascendClassName="Master at Arms"/>
      <Items activeItemSet="1">
        <Item id="1">
Rarity: RARE
Test Helm
Viper Cap
Implicits: 0
{tags:life,fire}+100 to maximum Life
        </Item>
        <ItemSet id="1">
          <Slot name="Helmet" itemId="1"/>
        </ItemSet>
      </Items>
    </PathOfBuilding>"""
    code = base64.urlsafe_b64encode(zlib.compress(minimal_xml.encode("utf-8"))).decode("ascii")

    answers = iter([code, "n"])
    monkeypatch.setattr("builtins.input", lambda _prompt="": next(answers))

    rc = ps.main([])
    assert rc == 0
    out = capsys.readouterr().out
    assert "Lv 91 Duelist (Master at Arms)" in out
    assert "https://www.pathofexile.com/trade2/search/poe2/" in out


@pytest.mark.skipif(not SAMBO_XML.is_file(), reason="samboCade.xml not present")
def test_sambocade_stripped_tags_exact_parity_via_bundled_db() -> None:
    raw_xml = SAMBO_XML.read_text(encoding="utf-8")
    stripped_xml = re.sub(r"\{tags:[^}]*\}", "", raw_xml)
    catalog = ps.load_affinity_catalog()
    lookup = ps.load_mod_tag_lookup()

    gt = ps.analyze_xml_text(raw_xml, "gt", catalog)
    inferred = ps.analyze_xml_text(stripped_xml, "stripped", catalog, mod_tag_lookup=lookup)
    assert len(inferred.inferred_items) == 10
    for tag, _ in ps.WIKI_TAG_ORDER:
        assert len(inferred.tag_to_slots.get(tag, [])) == len(gt.tag_to_slots.get(tag, [])), (
            f"Stripped-tag inference mismatch for '{tag}'"
        )
