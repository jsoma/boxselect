"""Runs the language-neutral JSON compliance suite in compliance/*.json through Python,
plus directional Band, exception hierarchy, compiled Selector, and validation tests.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest

import boxselect
from boxselect.adapters import rescale_normalized_bbox

COMPLIANCE_DIR = Path(__file__).resolve().parent.parent / "compliance"

ERROR_MAP = {
    "parse_error": boxselect.SelectorParseError,
    "unsupported_regex_feature": boxselect.UnsupportedRegexFeatureError,
    "invalid_regex": boxselect.InvalidRegexError,
    "invalid_boolean": boxselect.InvalidBooleanError,
    "invalid_argument": boxselect.InvalidArgumentError,
    "invalid_color": boxselect.InvalidColorError,
}


def _collect_cases():
    cases = []
    for path in sorted(COMPLIANCE_DIR.glob("*.json")):
        suite = json.loads(path.read_text(encoding="utf-8"))
        for case in suite["cases"]:
            cases.append(pytest.param(suite["suite"], case, id=f"{suite['suite']}::{case['name']}"))
    return cases


@pytest.mark.parametrize("suite_name,case", _collect_cases())
def test_compliance_case(suite_name: str, case: dict):
    elements = [dict(el) for el in case["elements"]]
    norm = case.get("normalized_page")
    if norm is not None:
        pw, ph = float(norm[0]), float(norm[1])
        for el in elements:
            el["bbox"] = rescale_normalized_bbox(el["bbox"], pw, ph)

    expected_error = case.get("expected_error")
    if expected_error is not None:
        exc_cls = ERROR_MAP[expected_error]
        with pytest.raises(exc_cls):
            boxselect.select_indices(elements, case["query"])
        # Every selector error must also be catchable via SelectorError (#27109)
        with pytest.raises(boxselect.SelectorError):
            boxselect.select_indices(elements, case["query"])
        return

    if "expected_referenced_fields" in case:
        assert boxselect.referenced_fields(case["query"]) == case["expected_referenced_fields"]

    if "expected_indices" in case:
        got = boxselect.select_indices(elements, case["query"])
        assert got == case["expected_indices"]


def test_python_page_compiled_selector_and_band_api():
    elements = [
        {"kind": "text", "bbox": [10, 10, 100, 20], "text": "Violations", "bold": True},
        {"kind": "text", "bbox": [10, 40, 100, 50], "text": "Item A", "bold": False, "underline": True},
        {"kind": "text", "bbox": [10, 90, 100, 100], "text": "Page 1 of 3"},
    ]
    page = boxselect.Page(elements, width=200, height=120)
    compiled = boxselect.Selector("text:underlined")
    assert page.select_indices(compiled) == [1]

    header = page.find('text:contains("Violations")')
    assert header is not None
    assert header.index == 0
    assert header.text == "Violations"
    assert header["bold"] is True

    band = header.below(
        until=r'text:regex("Page \d+ of \d+")',
        include_source=False,
        include_endpoint=False,
    )
    assert band.bbox == (0.0, 20.0, 200.0, 90.0)
    assert band.source_idx == 0
    assert band.endpoint_idx == 2
    assert band.select_indices("text:bold") == []
    assert band.select_indices(compiled) == [1]
    found_in_band = band.find(compiled)
    assert found_in_band is not None
    assert found_in_band.text == "Item A"

    assert page.find('text:contains("Nonexistent")') is None

    # find_all keeps each match's exact index (two-row Count 6 / Count 9, #27696)
    rows_page = boxselect.Page(
        [
            {"kind": "text", "bbox": [10, 10, 50, 20], "text": "Count"},
            {"kind": "text", "bbox": [60, 10, 75, 20], "text": "6"},
            {"kind": "text", "bbox": [10, 30, 50, 40], "text": "Count"},
            {"kind": "text", "bbox": [60, 30, 75, 40], "text": "9"},
        ],
        width=200,
        height=100,
    )
    counts = rows_page.find_all('text:contains("Count")')
    assert len(counts) == 2
    assert counts[0].right(until="text").find("text").text == "6"
    assert counts[1].right(until="text").find("text").text == "9"

    # Match field alias resolution & read-only index (#27703 finding 2)
    alias_page = boxselect.Page(
        [
            {
                "kind": "text",
                "bbox": [0, 0, 40, 12],
                "text": "Red",
                "color": None,
                "fill_color": "red",
                "fontname": "Helvetica",
                "stroke_color": None,
                "stroke": "black",
            },
            {
                "kind": "rect",
                "bbox": [0, 20, 40, 32],
                "color": 0.0,
                "fill_color": "red",
            },
        ],
        width=100,
        height=100,
    )
    red_m = alias_page.find("text[color=red][font=Helvetica]")
    assert red_m is not None
    assert red_m.color == "#ff0000"
    assert red_m.font == "Helvetica"
    assert red_m.stroke_color == "#000000"
    zero_m = alias_page.find("rect")
    assert zero_m is not None
    assert zero_m.color == "#000000"
    with pytest.raises(AttributeError):
        red_m.index = 1  # type: ignore[misc]

    # Region class and custom tagged kinds (`table`, `region`) after removing built-in Kind::Region (#27760)
    assert isinstance(band, boxselect.Region)
    tagged_page = boxselect.Page(
        [
            {"kind": "table", "bbox": [0, 0, 100, 50], "attrs": {"tag": "violations", "type": "table"}},
            {"kind": "region", "bbox": [0, 60, 100, 90], "attrs": {"type": "callout"}},
        ],
        width=100,
        height=100,
    )
    assert tagged_page.find('table[tag="violations"]') is not None
    assert tagged_page.find('region[type="callout"]') is not None
    assert tagged_page.find('*[tag="violations"]') is not None

    # Page dim validation (#27109)
    with pytest.raises(boxselect.InvalidArgumentError):
        boxselect.Page(elements, width=float("nan"))
    with pytest.raises(boxselect.InvalidArgumentError):
        boxselect.Page(elements, width=-10.0)

    # Platform isize::MAX slice step does not overflow (#27101)
    assert page.select_indices(f"text:slice(1, 2, {sys.maxsize})") == [1]

    # Deep nesting returns SelectorParseError rather than crashing (#27109)
    deep = "text" + ":not(" * 5000 + "text" + ")" * 5000
    with pytest.raises(boxselect.SelectorParseError):
        boxselect.Selector(deep)
