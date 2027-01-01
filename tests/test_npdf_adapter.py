"""Python adapter tests covering Hazel's #26841/#26990/#27096, Moss's #27101,
Claude's #27104, and Spruce's #27109 findings.
"""

from __future__ import annotations

import re
from types import SimpleNamespace

import pytest

import boxselect
from boxselect.adapters import (
    LegacyFallbackRequired,
    from_natural_pdf_elements,
    translate_legacy_natural_pdf_selector,
)


def _run_with_fallback(npdf_elements, legacy_query: str, *, legacy_missing_style_as_false: bool):
    adapted = from_natural_pdf_elements(
        npdf_elements,
        legacy_missing_style_as_false=legacy_missing_style_as_false,
    )
    translated = translate_legacy_natural_pdf_selector(legacy_query)
    try:
        return boxselect.select_indices(adapted, translated)
    except boxselect.UnsupportedRegexFeatureError:
        m = re.match(r'^text\[bold=false\]:regex\("(.+)"\)$', translated)
        assert m is not None
        pat = re.compile(m.group(1))
        out = []
        for idx, el in enumerate(adapted):
            if el["bold"] is False and pat.search(el["text"] or ""):
                out.append(idx)
        return out


def test_fallback_consistency_not_bold_regex_pair():
    ocr_word = SimpleNamespace(
        type="text",
        source="ocr",
        x0=10.0,
        top=10.0,
        x1=30.0,
        bottom=22.0,
        text="A",
        fontname=None,
        size=None,
        bold=False,
        italic=False,
    )

    assert _run_with_fallback([ocr_word], 'text:not-bold:regex("^A")', legacy_missing_style_as_false=False) == []
    assert _run_with_fallback([ocr_word], 'text:not-bold:regex("^(?=A)A")', legacy_missing_style_as_false=False) == []
    assert _run_with_fallback([ocr_word], 'text:not-bold:regex("^A")', legacy_missing_style_as_false=True) == [0]
    assert _run_with_fallback([ocr_word], 'text:not-bold:regex("^(?=A)A")', legacy_missing_style_as_false=True) == [0]


def test_adapter_preserves_empty_text_elements_26990():
    dob_label = SimpleNamespace(type="text", x0=10, top=10, x1=40, bottom=22, text="DOB:")
    empty_val = SimpleNamespace(type="text", x0=50, top=10, x1=80, bottom=22, text="")
    next_col = SimpleNamespace(type="text", x0=120, top=10, x1=160, bottom=22, text="Race:")

    adapted = from_natural_pdf_elements([dob_label, empty_val, next_col])
    assert len(adapted) == 3
    page = boxselect.Page(adapted, width=200, height=50)
    dob = page.find('text:contains("DOB:")')
    assert dob is not None
    band = dob.right(until="text", include_endpoint=True)
    assert band.endpoint_idx == 1
    assert band.select_indices("text") == [1]

    ocr_page = boxselect.Page([adapted[0], adapted[2]], width=200, height=50)
    ocr_dob = ocr_page.find('text:contains("DOB:")')
    assert ocr_dob is not None
    capped = ocr_dob.right(size=60)
    assert capped.select_indices("text") == []


def test_legacy_selector_translation_quote_and_paren_safe_27096_27101():
    # Bare boolean tests now work natively in boxselect (#27363)
    assert translate_legacy_natural_pdf_selector("text[bold]") == "text[bold]"
    assert translate_legacy_natural_pdf_selector("text[italic][underline]") == "text[italic][underline]"
    assert (
        translate_legacy_natural_pdf_selector('text[color~="red"]:startswith("INS-")|text:highlight')
        == 'text[color~="red"]:starts-with("INS-"),text:highlighted'
    )
    # Quoted literals must NEVER be rewritten (#27096, #27101)
    assert translate_legacy_natural_pdf_selector('text:contains("x~=y")') == 'text:contains("x~=y")'
    assert translate_legacy_natural_pdf_selector('text:contains(":not-bold")') == 'text:contains(":not-bold")'
    assert translate_legacy_natural_pdf_selector('text:contains(":closest(")') == 'text:contains(":closest(")'
    # Nested parens & parens inside quotes with case_sensitive=False (#27096, #27101)
    assert (
        translate_legacy_natural_pdf_selector('text:regex("^(ABC)$")', case_sensitive=False)
        == 'text:regex("^(ABC)$", i)'
    )
    assert (
        translate_legacy_natural_pdf_selector('text:contains("A)B")', case_sensitive=False)
        == 'text:contains("A)B", i)'
    )
    assert (
        translate_legacy_natural_pdf_selector('text:contains("foo")', case_sensitive=False, contains_regex=True)
        == 'text:regex("foo", i)'
    )
    # Existing explicit :near distance must NOT get a duplicate distance appended (#27101)
    assert (
        translate_legacy_natural_pdf_selector("text:near(rect, 10)", near_threshold=20.0)
        == "text:near(rect, 10)"
    )
    assert (
        translate_legacy_natural_pdf_selector("text:near(rect)", near_threshold=20.0)
        == "text:near(rect, 20.0)"
    )
    assert (
        translate_legacy_natural_pdf_selector('rect:has(>text[bold]:contains("abc"))', case_sensitive=False)
        == 'rect:has(>text[bold]:contains("abc", i))'
    )
    with pytest.raises(LegacyFallbackRequired):
        translate_legacy_natural_pdf_selector('text:closest("Total")')


def test_color_formats_cmyk_grey_fill_and_unknown_color_string_27104_27109():
    # Pure unit-float RGB, scalar grey, 1-tuple grey (1,), CMYK black/red, rect.fill, and unknown color string
    npdf_rect = SimpleNamespace(type="rect", x0=0, top=0, x1=50, bottom=20, fill=(1.0, 0.0, 0.0))
    adapted_rect = from_natural_pdf_elements([npdf_rect])
    assert boxselect.select_indices(adapted_rect, 'rect[color~="red"]') == [0]

    elems = [
        {"kind": "text", "bbox": [10, 10, 60, 22], "text": "Red", "color": (1.0, 0.0, 0.0)},
        {"kind": "text", "bbox": [10, 20, 60, 32], "text": "CmykBlack", "color": (0.0, 0.0, 0.0, 1.0)},
        {"kind": "text", "bbox": [10, 30, 60, 42], "text": "ScalarGrey", "color": 0.5},
        {"kind": "text", "bbox": [10, 40, 60, 52], "text": "WhiteTuple", "color": (1,)},
        {"kind": "text", "bbox": [10, 50, 60, 62], "text": "UnknownColorSpace", "color": "P0"},
        {"kind": "text", "bbox": [10, 60, 60, 72], "text": "UnitIntRed", "color": (1, 0, 0), "font": None, "fontname": "Arial"},
        {"kind": "rect", "bbox": [10, 70, 60, 82], "color": None, "fill": "blue"},
    ]
    # Unrecognized color string "P0" yields None rather than rejecting the whole page (#27109)
    page = boxselect.Page(elems)
    assert page.select_indices('text[color~="red"]') == [0, 5]
    assert page.select_indices('text[color~="black"]') == [1]
    assert page.select_indices('text[color~="gray"]') == [2]
    assert page.select_indices('text[color~="white"]') == [3]
    assert page.select_indices("text[!color]") == [4]
    assert page.select_indices('text[font="Arial"]') == [5]
    assert page.select_indices('rect[color~="blue"]') == [6]


def test_infer_style_from_font_adapter_helper():
    assert boxselect.infer_style_from_font("ABCDEF+Arial-BoldMT") == (True, False)
    assert boxselect.infer_style_from_font("g_d0_f1") == (None, None)
    assert boxselect.infer_style_from_font("sans-serif") == (None, None)


def test_from_madder_page_shared_schema_no_char_double_count_27268_27269_27279():
    from boxselect.adapters import from_madder_page

    class Char:
        def __init__(self, x0, top, x1, bottom, text):
            self.x0, self.top, self.x1, self.bottom, self.text = x0, top, x1, bottom, text

    class Word:
        def __init__(self, x0, top, x1, bottom, text, chars=(), fontname=None, size=None, bold=None, is_ocr=False):
            self.x0, self.top, self.x1, self.bottom, self.text = x0, top, x1, bottom, text
            self.chars, self.fontname, self.size, self.bold, self.is_ocr = chars, fontname, size, bold, is_ocr
            self.source = "ocr" if is_ocr else "native"

    class Rect:
        def __init__(self, x0, top, x1, bottom, fill=False, stroke=False, non_stroking_color=None, stroking_color=None):
            self.x0, self.top, self.x1, self.bottom = x0, top, x1, bottom
            self.fill, self.stroke = fill, stroke
            self.non_stroking_color, self.stroking_color = non_stroking_color, stroking_color

    class Line:
        def __init__(self, x0, top, x1, bottom, stroke=True, stroking_color=None, source="line"):
            self.x0, self.top, self.x1, self.bottom = x0, top, x1, bottom
            self.stroke, self.stroking_color, self.source = stroke, stroking_color, source

    chars = (Char(0, 0, 5, 10, "A"), Char(5, 0, 10, 10, "B"), Char(10, 0, 15, 10, "C"))
    madder_page = SimpleNamespace(
        words=(Word(0, 0, 15, 10, "ABC", chars=chars, fontname="Arial-Bold", size=12.0, bold=True, is_ocr=True),),
        chars=chars,  # Must NOT be double-counted alongside words (#27276, #27277)
        rects=(
            Rect(0, 20, 40, 40, fill=True, stroke=False, non_stroking_color=(1.0, 0.0, 0.0)),
            Rect(50, 20, 90, 40, fill=False, stroke=True, stroking_color=None),  # stroked with unknown color (#27268)
            Rect(100, 20, 140, 40, fill=False, stroke=False),
        ),
        lines=(Line(0, 50, 140, 50, stroke=True, stroking_color=(0.0, 0.0, 1.0), source="curve"),),
    )

    elems = from_madder_page(madder_page)
    assert len(elems) == 5  # 1 word + 3 rects + 1 line (3 chars NOT duplicated)
    page = boxselect.Page(elems, width=200, height=100)
    assert page.select_indices("text") == [0]
    assert page.select_indices('text[source="ocr"][bold=true][font="Arial-Bold"]') == [0]
    assert page.select_indices('rect[filled=true][fill_color~=red][stroked=false]') == [1]
    assert page.select_indices('rect[color~=red]') == [1]
    assert page.select_indices('rect[stroked=true][!stroke_color]') == [2]
    assert page.select_indices('rect[stroked=false][filled=false]') == [3]
    assert page.select_indices('line[source="curve"][stroked=true][stroke_color~=blue]') == [4]


def test_adapter_reads_npdf_obj_flags_linewidth_and_independent_italic_27344():
    from boxselect.adapters import from_madder_page

    # 1. natural-pdf LineElement/RectElement store stroke/fill flags & linewidth on `_obj`
    npdf_line = SimpleNamespace(
        type="line",
        x0=50.0,
        top=352.0,
        x1=550.0,
        bottom=352.0,
        color=(0.0, 0.0, 0.0),
        _obj={"stroke": True, "fill": False, "linewidth": 2.0, "stroking_color": 0.0},
    )
    npdf_rect = SimpleNamespace(
        type="rect",
        x0=375.0,
        top=27.0,
        x1=555.0,
        bottom=62.0,
        fill=(1.0, 1.0, 1.0),
        stroke=(0, 0, 0),
        _obj={"stroke": True, "fill": False, "linewidth": 0, "stroking_color": 0, "non_stroking_color": 1.0},
    )
    adapted = from_natural_pdf_elements([npdf_line, npdf_rect])
    p = boxselect.Page(adapted, width=612, height=792)
    assert p.select_indices("line[stroke_color=black][stroked=true][filled=false][linewidth=2]") == [0]
    assert p.select_indices("rect[stroked=true][filled=false][linewidth=0][stroke_color=black][color~=white]") == [1]

    # 2. Independent bold/italic font inference when bold=False is explicit and italic is None
    italic_word = SimpleNamespace(
        x0=10.0, top=10.0, x1=60.0, bottom=22.0, text="Note", fontname="Times-Italic", size=10.0, bold=False, is_ocr=False
    )
    madder_page = SimpleNamespace(words=(italic_word,), rects=(), lines=())
    m_elems = from_madder_page(madder_page)
    mp = boxselect.Page(m_elems, width=200, height=100)
    assert mp.select_indices("text[bold=false]:italic") == [0]


def test_wave1_python_match_snapshot_direction_and_legacy_translator():
    from boxselect.adapters import from_madder_page, page_from_madder

    # 1. Python Page/Match immunity to caller dict & page.elements mutation (#27794 blocker 2)
    src = [
        {"kind": "text", "bbox": [0, 10, 10, 20], "text": "key", "fill": True},
        {"kind": "text", "bbox": [25, 10, 40, 20], "text": "value", "direction": "btt"},
    ]
    page = boxselect.Page(src, width=100, height=100)
    src[0]["text"] = "edited"
    els = page.elements
    els.reverse()
    m = page.find('text:contains("key")')
    assert m is not None
    assert m.text == "key"
    assert m.color is None  # fill=True is NOT a color
    m.element["text"] = "hacked"
    assert m.text == "key"
    v = page.find('text[direction="vertical"]')
    assert v is not None and v.text == "value"

    # 2. Legacy translator injects near_threshold even at 50.0, translates y0/y1 and rectangle,
    # and rewrites :ocr("A@0.4") quote-safely (#27842, #27852)
    assert translate_legacy_natural_pdf_selector("text:near(line)", near_threshold=50.0) == "text:near(line, 50.0)"
    assert translate_legacy_natural_pdf_selector("text:near(line, 10)", near_threshold=50.0) == "text:near(line, 10)"
    assert translate_legacy_natural_pdf_selector("rectangle[y0>10][y1<50]") == "rect[top>10][bottom<50]"
    assert (
        translate_legacy_natural_pdf_selector("""text:contains(':ocr("A@0.4")')""")
        == """text:contains(':ocr("A@0.4")')"""
    )
    assert translate_legacy_natural_pdf_selector(':ocr("Durham@0.4")') == ':ocr("Durham", 0.4)'
    assert translate_legacy_natural_pdf_selector(':ocr("room@101")') == ':ocr("room@101")'

    # 3. from_madder_page preserves direction and page_from_madder preserves page dimensions
    vword = SimpleNamespace(x0=10.0, top=10.0, x1=20.0, bottom=50.0, text="Vert", direction="vertical")
    mpage = SimpleNamespace(width=612.0, height=792.0, words=(vword,), rects=(), lines=())
    assert from_madder_page(mpage)[0]["direction"] == "vertical"
    bp = page_from_madder(mpage)
    assert bp.width == 612.0 and bp.height == 792.0
    assert bp.select_indices('text[direction="vertical"]') == [0]

    # 4. Scale-free height-guarded reading order: sub-pixel jitter stays on same line,
    # tall drop cap does not merge two rows, and attrs is not polluted with _orig_idx
    w_right = SimpleNamespace(type="text", x0=50.0, top=10.0, x1=90.0, bottom=20.0, text="Right")
    w_left = SimpleNamespace(type="text", x0=10.0, top=11.0, x1=40.0, bottom=21.0, text="Left")
    drop_cap = SimpleNamespace(type="text", x0=0.0, top=10.0, x1=8.0, bottom=40.0, text="D")
    row2 = SimpleNamespace(type="text", x0=10.0, top=26.0, x1=40.0, bottom=36.0, text="Row2")
    ordered = from_natural_pdf_elements([w_right, w_left, drop_cap, row2], presort_reading_order=True)
    texts = [d["text"] for d in ordered]
    assert texts.index("Left") < texts.index("Right") < texts.index("Row2")
    assert all("_orig_idx" not in d["attrs"] for d in ordered)
