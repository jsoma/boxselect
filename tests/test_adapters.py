"""Python adapter and Page/Match snapshot tests for standalone boxselect."""

from __future__ import annotations

from types import SimpleNamespace

import boxselect
from boxselect.adapters import from_madder_page, rescale_normalized_bbox


def test_color_formats_cmyk_grey_fill_and_unknown_color_string():
    elems = [
        {"kind": "text", "bbox": [10, 10, 60, 22], "text": "Red", "color": (1.0, 0.0, 0.0)},
        {"kind": "text", "bbox": [10, 20, 60, 32], "text": "CmykBlack", "color": (0.0, 0.0, 0.0, 1.0)},
        {"kind": "text", "bbox": [10, 30, 60, 42], "text": "ScalarGrey", "color": 0.5},
        {"kind": "text", "bbox": [10, 40, 60, 52], "text": "WhiteTuple", "color": (1,)},
        {"kind": "text", "bbox": [10, 50, 60, 62], "text": "UnknownColorSpace", "color": "P0"},
        {
            "kind": "text",
            "bbox": [10, 60, 60, 72],
            "text": "UnitIntRed",
            "color": (1, 0, 0),
            "font": None,
            "fontname": "Arial",
        },
        {"kind": "rect", "bbox": [10, 70, 60, 82], "color": None, "fill": "blue"},
    ]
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


def test_from_madder_page_shared_schema_no_char_double_count():
    class Char:
        def __init__(self, x0, top, x1, bottom, text):
            self.x0, self.top, self.x1, self.bottom, self.text = x0, top, x1, bottom, text

    class Word:
        def __init__(
            self,
            x0,
            top,
            x1,
            bottom,
            text,
            chars=(),
            fontname=None,
            size=None,
            bold=None,
            is_ocr=False,
        ):
            self.x0, self.top, self.x1, self.bottom, self.text = x0, top, x1, bottom, text
            self.chars, self.fontname, self.size, self.bold, self.is_ocr = (
                chars,
                fontname,
                size,
                bold,
                is_ocr,
            )
            self.source = "ocr" if is_ocr else "native"

    class Rect:
        def __init__(
            self,
            x0,
            top,
            x1,
            bottom,
            fill=False,
            stroke=False,
            non_stroking_color=None,
            stroking_color=None,
        ):
            self.x0, self.top, self.x1, self.bottom = x0, top, x1, bottom
            self.fill, self.stroke = fill, stroke
            self.non_stroking_color, self.stroking_color = non_stroking_color, stroking_color

    class Line:
        def __init__(self, x0, top, x1, bottom, stroke=True, stroking_color=None, source="line"):
            self.x0, self.top, self.x1, self.bottom = x0, top, x1, bottom
            self.stroke, self.stroking_color, self.source = stroke, stroking_color, source

    chars = (Char(0, 0, 5, 10, "A"), Char(5, 0, 10, 10, "B"), Char(10, 0, 15, 10, "C"))
    madder_page = SimpleNamespace(
        words=(
            Word(
                0,
                0,
                15,
                10,
                "ABC",
                chars=chars,
                fontname="Arial-Bold",
                size=12.0,
                bold=True,
                is_ocr=True,
            ),
        ),
        chars=chars,
        rects=(
            Rect(0, 20, 40, 40, fill=True, stroke=False, non_stroking_color=(1.0, 0.0, 0.0)),
            Rect(50, 20, 90, 40, fill=False, stroke=True, stroking_color=None),
            Rect(100, 20, 140, 40, fill=False, stroke=False),
        ),
        lines=(Line(0, 50, 140, 50, stroke=True, stroking_color=(0.0, 0.0, 1.0), source="curve"),),
    )

    elems = from_madder_page(madder_page)
    assert len(elems) == 5
    page = boxselect.Page(elems, width=200, height=100)
    assert page.select_indices("text") == [0]
    assert page.select_indices('text[source="ocr"][bold=true][font="Arial-Bold"]') == [0]
    assert page.select_indices('rect[filled=true][fill_color~=red][stroked=false]') == [1]
    assert page.select_indices('rect[color~=red]') == [1]
    assert page.select_indices('rect[stroked=true][!stroke_color]') == [2]
    assert page.select_indices('rect[stroked=false][filled=false]') == [3]
    assert page.select_indices('line[source="curve"][stroked=true][stroke_color~=blue]') == [4]


def test_madder_independent_italic_direction_and_page_snapshot():
    # Independent bold/italic font inference when bold=False is explicit and italic is None
    italic_word = SimpleNamespace(
        x0=10.0,
        top=10.0,
        x1=60.0,
        bottom=22.0,
        text="Note",
        fontname="Times-Italic",
        size=10.0,
        bold=False,
        is_ocr=False,
    )
    madder_page = SimpleNamespace(words=(italic_word,), rects=(), lines=())
    mp = boxselect.Page(from_madder_page(madder_page), width=200, height=100)
    assert mp.select_indices("text[bold=false]:italic") == [0]

    # Python Page/Match immunity to caller dict & page.elements mutation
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
    assert m.color is None
    m.element["text"] = "hacked"
    assert m.text == "key"
    v = page.find('text[direction="vertical"]')
    assert v is not None and v.text == "value"

    # from_madder_page preserves direction and top-level from_madder preserves page dimensions & original
    vword = SimpleNamespace(
        x0=10.0, top=10.0, x1=20.0, bottom=50.0, text="Vert", direction="vertical"
    )
    mpage = SimpleNamespace(width=612.0, height=792.0, words=(vword,), rects=(), lines=())
    assert from_madder_page(mpage)[0]["direction"] == "vertical"
    bp = boxselect.from_madder(mpage)
    assert bp.width == 612.0 and bp.height == 792.0
    assert bp.original is mpage
    assert bp.select_indices('text[direction="vertical"]') == [0]

    # from_madder joins adjacent upright words into phrases like from_pymupdf/from_pdfplumber
    w1 = SimpleNamespace(x0=20.0, top=10.0, x1=60.0, bottom=21.0, text="Plants", size=11.0, bold=True)
    w2 = SimpleNamespace(x0=63.0, top=10.0, x1=82.0, bottom=21.0, text="for", size=11.0, bold=True)
    w3 = SimpleNamespace(x0=85.0, top=10.0, x1=110.0, bottom=21.0, text="sale", size=11.0, bold=True)
    w4 = SimpleNamespace(x0=200.0, top=10.0, x1=230.0, bottom=21.0, text="Price", size=11.0, bold=True)
    phrase_page = boxselect.from_madder(
        SimpleNamespace(bbox=(0.0, 0.0, 300.0, 170.0), words=(w1, w2, w3, w4), rects=(), lines=())
    )
    assert [m.text for m in phrase_page.find_all("text")] == ["Plants for sale", "Price"]

    assert rescale_normalized_bbox([0.1, 0.2, 0.5, 0.8], 100.0, 200.0) == [10.0, 40.0, 50.0, 160.0]


def test_non_ascii_font_names_and_decoration_precedence():
    for name in ("宋体", "微软雅黑", "Минчо"):
        assert boxselect.infer_style_from_font(name) == (False, False)

    # Top-level canonical flag wins over alias, matching Rust/JS RawElement; explicit attrs wins last
    page = boxselect.Page(
        [
            {
                "kind": "text",
                "bbox": [0, 0, 40, 12],
                "text": "PrimaryTrue",
                "underline": True,
                "underlined": False,
            },
            {
                "kind": "text",
                "bbox": [0, 20, 40, 32],
                "text": "PrimaryFalse",
                "underline": False,
                "underlined": True,
            },
            {
                "kind": "text",
                "bbox": [0, 40, 40, 52],
                "text": "AttrsWins",
                "underline": False,
                "attrs": {"underline": True},
            },
        ]
    )
    assert page.select_indices("text:underlined") == [0, 2]

    # Top-level custom scalar fields (such as inkcue to_dicts() extras) land in attrs
    styled_page = boxselect.Page(
        [
            {
                "kind": "text",
                "bbox": [0, 0, 50, 12],
                "text": "Shaded",
                "background_diff": 22.5,
                "bold_ratio": 0.95,
                "bold_spans": [[0.0, 1.0]],
            },
            {
                "kind": "text",
                "bbox": [0, 20, 50, 32],
                "text": "Plain",
                "background_diff": 1.2,
                "attrs": {"background_diff": 30.0},
            },
        ]
    )
    assert styled_page.select_indices("text[background_diff>15]") == [0, 1]
    assert styled_page.select_indices("text[background_diff>25]") == [1]
    assert styled_page.select_indices("text[bold_ratio>=0.9]") == [0]


def test_madder_join_words_split_left_and_decorations():
    w1 = SimpleNamespace(x0=10.0, top=10.0, x1=32.0, bottom=22.0, text="Sold", size=12.0, split_left=False)
    w2 = SimpleNamespace(x0=32.0, top=10.0, x1=52.0, bottom=22.0, text="out", size=12.0, split_left=True)
    w3 = SimpleNamespace(
        x0=54.0, top=10.0, x1=80.0, bottom=22.0, text="now", size=12.0, underline=True
    )
    mp = boxselect.from_madder(
        SimpleNamespace(bbox=(0.0, 0.0, 200.0, 50.0), words=(w1, w2, w3), rects=(), lines=())
    )
    assert [m.text for m in mp.find_all("text")] == ["Soldout", "now"]
    assert mp.select_indices("text:underlined") == [1]


def test_pdfplumber_and_pymupdf_line_stroked_and_hairline_width():
    plumber_page = SimpleNamespace(
        bbox=(0.0, 0.0, 200.0, 100.0),
        extract_words=lambda **kwargs: [],
        rects=[
            {
                "x0": 10,
                "top": 10,
                "x1": 50,
                "bottom": 30,
                "fill": False,
                "stroke": True,
                "non_stroking_color": None,
                "stroking_color": (0, 0, 0),
                "linewidth": 0,
            }
        ],
        lines=[
            {
                "x0": 10,
                "top": 50,
                "x1": 150,
                "bottom": 50,
                "stroke": True,
                "stroking_color": (1, 0, 0),
                "linewidth": 0,
            }
        ],
    )
    pp = boxselect.from_pdfplumber(plumber_page)
    assert pp.select_indices("line[stroked=true][linewidth=0]") == [1]
    assert pp.select_indices("rect[stroked=true][linewidth=0]") == [0]

    class Pt:
        def __init__(self, x, y):
            self.x, self.y = x, y

        def __mul__(self, _mat):
            return (self.x, self.y)

    pymupdf_page = SimpleNamespace(
        rotation=0,
        rotation_matrix=None,
        rect=SimpleNamespace(width=200.0, height=100.0),
        get_text=lambda *args, **kwargs: {"blocks": []},
        get_drawings=lambda: [
            {"color": (0, 0, 0), "fill": None, "width": 0.0, "items": [("l", Pt(10, 40), Pt(100, 40))]},
            {"color": None, "fill": (0.9, 0.9, 0.9), "width": 0.0, "items": [("l", Pt(10, 60), Pt(100, 60))]},
        ],
    )
    mp = boxselect.from_pymupdf(pymupdf_page)
    assert len(mp.find_all("line")) == 1
    assert mp.select_indices("line[stroked=true][linewidth=0]") == [0]

