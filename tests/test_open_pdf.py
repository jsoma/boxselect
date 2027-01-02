"""Tests for built-in PDF opening (`boxselect.open`) with zero external PDF dependencies."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import boxselect

ROOT = Path(__file__).parent.parent
SAMPLE = ROOT / "demo" / "samples" / "tenement-inspection"
LOCKED = ROOT / "tests" / "fixtures" / "locked.pdf"
LINES = ROOT / "tests" / "fixtures" / "lines.pdf"


def test_open_matches_sample_page_and_readme_queries():
    sample = json.loads(SAMPLE.with_suffix(".json").read_text())
    expected = sample["elements"] if isinstance(sample, dict) else sample
    page = boxselect.open(SAMPLE.with_suffix(".pdf"))[0]

    for kind in ("text", "rect", "line"):
        want = sorted((e["bbox"], e.get("text")) for e in expected if e["kind"] == kind)
        got = sorted((list(m.bbox), m.text) for m in page.find_all(kind))
        assert [text for _, text in got] == [text for _, text in want]
        for (box, _), (expected_box, _) in zip(got, want):
            assert box == pytest.approx(expected_box, abs=3)

    assert page.find('text[color~=red]:starts-with("INS-")').text == "INS-J4C0BR115"
    assert page.find('text:ocr("New Y0rk, N.Y.")').text == "New York, N.Y."
    label = page.find('text:contains("Violation Count:")')
    assert label is not None
    assert label.right(until="text").find("text").text == "6"


def test_open_path_bytes_indexing_single_words_and_words_flag():
    pdf_path = SAMPLE.with_suffix(".pdf")
    with boxselect.open(pdf_path) as doc:
        assert len(doc) == 1
        page = doc[0]
        assert doc[-1].width == page.width
        assert len(list(doc)) == 1
        with pytest.raises(IndexError):
            _ = doc[1]
        with pytest.raises(IndexError):
            _ = doc[-2]

        # Phrases by default in selectors, while single words stay on `page.words` for madder
        assert page.find('text:contains("Violation Count:")') is not None
        assert page.words is not None
        word_texts = [w.text for w in page.words]
        assert "Violation" in word_texts
        assert "Count:" in word_texts
        assert len(page.words) > len(page.find_all("text"))
        assert page.chars is not None and len(page.chars) > len(page.words)
        assert page.lines is not None and page.rects is not None
        assert page.bbox == pytest.approx((0.0, 0.0, page.width, page.height))

    # Open from bytes
    doc_bytes = boxselect.open(pdf_path.read_bytes())
    assert len(doc_bytes) == 1
    assert doc_bytes.page(0).find('text[color~=red]:starts-with("INS-")').text == "INS-J4C0BR115"

    # words=True exposes single words directly as `text` elements (e.g. for inkcue)
    words_page = boxselect.open(pdf_path, words=True)[0]
    word_matches = [m.text for m in words_page.find_all("text")]
    assert len(word_matches) == len(page.words)
    assert "Violation" in word_matches
    assert "Count:" in word_matches
    assert "Violation Count:" not in word_matches

    # Element-only page still has words == None
    plain = boxselect.Page([{"kind": "text", "bbox": [0, 0, 10, 10], "text": "hi"}])
    assert plain.words is None


def test_open_password_protected_and_invalid():
    with pytest.raises(ValueError, match="password"):
        boxselect.open(LOCKED)
    with pytest.raises(ValueError, match="password"):
        boxselect.open(LOCKED, password="wrong")
    with pytest.raises(ValueError, match="PDF"):
        boxselect.open(b"not a pdf")

    opened = boxselect.open(LOCKED, password="thyme")
    assert len(opened) == 1
    assert opened[0].find("text").text == "Secret Plant"
    assert [m.text for m in boxselect.open(LOCKED, password="thyme", words=True)[0].find_all("text")] == [
        "Secret",
        "Plant",
    ]


def test_open_render_page_area_match_and_region():
    page = boxselect.open(SAMPLE.with_suffix(".pdf"))[0]
    png = page.render_png(72)
    assert png.startswith(b"\x89PNG\r\n\x1a\n")

    img = page.render(72)
    if hasattr(img, "size"):
        assert img.size == (round(page.width), round(page.height))
    else:
        assert img.shape[:2] == (round(page.height), round(page.width))

    area_png = page.render_png(72, area=(10, 20, 110, 70))
    assert area_png.startswith(b"\x89PNG\r\n\x1a\n")
    area_img = page.render(72, area=(10, 20, 110, 70))
    if hasattr(area_img, "size"):
        assert area_img.size == (100, 50)
    else:
        assert area_img.shape[:2] == (50, 100)

    label = page.find('text:contains("Violation Count:")')
    assert label is not None
    assert label.render_png(72).startswith(b"\x89PNG\r\n\x1a\n")
    assert label.right(until="text").render_png(72).startswith(b"\x89PNG\r\n\x1a\n")


def test_open_render_horizontal_and_vertical_line_matches():
    page = boxselect.open(LINES)[0]
    h_lines = page.find_all("line[horizontal]")
    v_lines = page.find_all("line[vertical]")
    assert len(h_lines) == 2
    assert len(v_lines) == 2

    for m in h_lines:
        # Selector bbox remains unchanged (zero height)
        assert m.bbox[1] == m.bbox[3]
        assert m.render_png(144).startswith(b"\x89PNG\r\n\x1a\n")
        img = m.render(144)
        expected_h = 4 if (m.linewidth or 0) > 1.0 else 1
        if hasattr(img, "size"):
            assert img.size == (320, expected_h)
            raw = img.tobytes()
        else:
            assert img.shape[:2] == (expected_h, 320)
            raw = img.tobytes()
        assert any(raw[i] < 250 or raw[i + 1] < 250 or raw[i + 2] < 250 for i in range(0, len(raw), 4))

    for m in v_lines:
        # Selector bbox remains unchanged (zero width)
        assert m.bbox[0] == m.bbox[2]
        assert m.render_png(144).startswith(b"\x89PNG\r\n\x1a\n")
        img = m.render(144)
        expected_w = 4 if (m.linewidth or 0) > 1.0 else 1
        if hasattr(img, "size"):
            assert img.size == (expected_w, 240)
            raw = img.tobytes()
        else:
            assert img.shape[:2] == (240, expected_w)
            raw = img.tobytes()
        assert any(raw[i] < 250 or raw[i + 1] < 250 or raw[i + 2] < 250 for i in range(0, len(raw), 4))
