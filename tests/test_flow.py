"""Tests for multi-page Flow, FlowMatch, StackedPage, and madder/inkcue integration."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import boxselect

ROOT_DIR = Path(__file__).resolve().parent.parent
FLOW_CASES_PATH = ROOT_DIR / "compliance" / "flow" / "flow_cases.json"
MULTIPAGE_PDF = ROOT_DIR / "tests" / "fixtures" / "multipage.pdf"
NEWSLETTER_PDF = ROOT_DIR / "tests" / "fixtures" / "newsletter_2col.pdf"


def _load_flow_cases():
    suite = json.loads(FLOW_CASES_PATH.read_text(encoding="utf-8"))
    return [pytest.param(case, id=case["name"]) for case in suite["cases"]]


@pytest.mark.parametrize("case", _load_flow_cases())
def test_flow_json_compliance(case: dict):
    pages = [
        boxselect.Page(p["elements"], width=p["width"], height=p["height"])
        for p in case["pages"]
    ]
    flow = boxselect.Flow(pages)
    if "margins" in case and case["margins"]:
        flow = flow.margins(**case["margins"])
    if "columns" in case and case["columns"]:
        col = case["columns"]
        spec = col["count"] if "count" in col else col["cuts"]
        flow = flow.columns(spec, gutter=col.get("gutter", 0.0))

    if "anchor_query" in case and case["anchor_query"]:
        anchor = flow.find(case["anchor_query"])
        assert anchor is not None
        opts = case.get("direction_options", {})
        direction = case["direction"]
        if direction == "below":
            flow = anchor.below(**opts)
        elif direction == "above":
            flow = anchor.above(**opts)
        else:
            raise AssertionError(f"unexpected direction {direction!r}")

    if "sections" in case and case["sections"]:
        sec_cfg = case["sections"]
        secs = flow.sections(
            sec_cfg["start"],
            end=sec_cfg.get("end"),
            include_start=sec_cfg.get("include_start", True),
            include_end=sec_cfg.get("include_end", False),
        )
        got_secs = [[h.text for h in s.find_all(case["query"])] for s in secs]
        assert got_secs == case["expected_sections"]
    else:
        hits = flow.find_all(case["query"])
        got = [
            {"segment": h.segment_index, "index": h.index, "text": h.text}
            for h in hits
        ]
        assert got == case["expected"]


def test_python_flow_concat_crop_and_operators():
    p0 = boxselect.Page(
        [
            {"kind": "text", "bbox": [10, 10, 100, 24], "text": "Banner"},
            {"kind": "text", "bbox": [10, 60, 100, 74], "text": "Body 0"},
        ],
        width=200,
        height=200,
    )
    p1 = boxselect.Page(
        [
            {"kind": "text", "bbox": [10, 60, 100, 74], "text": "Body 1"},
        ],
        width=200,
        height=200,
    )

    # Page + Page -> Flow
    f = p0 + p1
    assert isinstance(f, boxselect.Flow)
    assert len(f) == 2
    assert [m.text for m in f.find_all("text")] == ["Banner", "Body 0", "Body 1"]

    # Region + Flow -> Flow
    banner = p0.find('text:contains("Banner")')
    assert banner is not None
    top_reg = banner.above(include_source=True)
    combined = top_reg + p1
    assert isinstance(combined, boxselect.Flow)
    assert [m.text for m in combined.find_all("text")] == ["Banner", "Body 1"]

    # crop() intersects every segment
    cropped = f.crop((0, 50, 200, 100))
    assert [m.text for m in cropped.find_all("text")] == ["Body 0", "Body 1"]

    # Negative margins raise InvalidArgumentError
    with pytest.raises(boxselect.InvalidArgumentError):
        f.margins(top=-10)

    # Standalone element-only pages report page_index=None (not misleading 0)
    assert f.find('text:contains("Body 1")').page_index is None

    # __add__ returns NotImplemented for unknown types so __radd__ works
    class RightSentinel:
        def __radd__(self, left):
            return ("radd", type(left).__name__)

    assert (p0 + RightSentinel()) == ("radd", "Page")
    assert (top_reg + RightSentinel()) == ("radd", "Region")
    assert (f + RightSentinel()) == ("radd", "Flow")
    with pytest.raises(TypeError):
        _ = f + 123  # type: ignore[operator]


def test_multipage_pdf_laziness_page_index_doc_add_and_stacked_render():
    with boxselect.open(MULTIPAGE_PDF) as pdf:
        # Laziness: slice + margins load 0 pages; find on p0 loads 1; open-ended below() loads 0 more
        assert pdf._doc._pages_loaded == 0
        body = pdf.margins(top=50, bottom=50)
        assert pdf._doc._pages_loaded == 0
        heading = body.find('text:contains("Violations Table")')
        assert heading is not None
        assert pdf._doc._pages_loaded == 1
        open_below = heading.below()
        assert len(open_below) == 3
        assert pdf._doc._pages_loaded == 1
        el_below = heading.below(cross_size="element")
        assert len(el_below) == 3
        assert pdf._doc._pages_loaded == 1

        # locate() on page 0 stops before loading pages 1 and 2
        before = pdf._doc._pages_loaded
        loc = body.locate((50.0, 10.0, 200.0, 40.0))
        assert len(loc) == 1
        assert pdf._doc._pages_loaded == before + 1

        # page_index preserved across +, Flow([...]), and Region concatenation
        joined = pdf[1] + pdf[2]
        app = joined.find('text:contains("Appendix A")')
        assert app is not None
        assert app.page_index == 2
        assert app.segment_index == 1

        from_list = boxselect.Flow([pdf[2]])
        assert from_list.find('text:contains("Appendix A")').page_index == 2

        # Document + x and x + Document both work; unknown returns NotImplemented
        assert len(pdf + pdf[0]) == 4
        assert len(pdf[0] + pdf) == 4
        assert len(pdf + pdf[1:]) == 5

        class RightSentinel:
            def __radd__(self, left):
                return ("radd", type(left).__name__)

        assert (pdf + RightSentinel()) == ("radd", "Document")

        # Matches and Regions from StackedPage.find() retain PDF source and rendering
        table_flow = heading.below(
            until='text:contains("End of Violations")',
            include_source=False,
            include_endpoint=False,
        )
        st = table_flow.stack()
        m_v22 = st.find('text:contains("V-022")')
        assert m_v22 is not None
        m_img = m_v22.render(dpi=72)
        if isinstance(m_img, memoryview):
            assert m_img.shape[0] > 0 and m_img.shape[1] > 0
        else:
            assert m_img.width > 0 and m_img.height > 0
        assert m_v22.render_png(dpi=72)[:8] == b"\x89PNG\r\n\x1a\n"

        m_v01 = st.find('text:contains("V-001")')
        assert m_v01 is not None
        sub_reg = m_v01.below(until='text:contains("V-022")')
        sub_img = sub_reg.render(dpi=72)
        if isinstance(sub_img, memoryview):
            assert sub_img.shape[0] > 0 and sub_img.shape[1] > 0
        else:
            assert sub_img.width > 0 and sub_img.height > 0
        assert sub_reg.page is st
        assert sub_reg.page.chars is not None and len(sub_reg.page.chars) > 0

        # FlowMatch.element copies attrs and exposes Match-parity dict helpers & direction_region
        el1 = heading.element
        el1["attrs"]["mutated"] = True
        assert "mutated" not in heading.attrs
        assert heading["text"] == "Violations Table"
        assert heading.get("text") == "Violations Table"
        assert "text" in heading
        assert len(heading.direction_region("below")) == 3


def test_multipage_pdf_flow_slicing_navigation_and_stack():
    with boxselect.open(MULTIPAGE_PDF) as pdf:
        assert len(pdf) == 3

        # Lazy slicing on Document returns Flow
        tail = pdf[1:]
        assert isinstance(tail, boxselect.Flow)
        assert len(tail) == 2
        assert tail.find('text:contains("Annual Inspection Summary")') is None
        v20 = tail.find('text:contains("V-020")')
        assert v20 is not None
        assert v20.page_index == 1

        # Negative and step slices
        last_only = pdf[-1:]
        assert len(last_only) == 1
        assert last_only.find('text:contains("Appendix A")').page_index == 2
        odd_even = pdf[0:3:2]
        assert len(odd_even) == 2
        assert [p.page.find('text:contains("Page ")').text for p in odd_even.parts] == [
            "Page 1 of 3",
            "Page 3 of 3",
        ]

        # Strip running headers/footers across all pages
        body = pdf.margins(top=50, bottom=50)
        assert body.find('text:contains("Quarterly Report")') is None
        assert body.find('text:contains("Page 1 of 3")') is None

        # Whole-flow aggregate [size=max()] finds Appendix A (24 pt) on page 2
        biggest = body.find("text[size=max()]")
        assert biggest is not None
        assert biggest.text == "Appendix A"
        assert biggest.page_index == 2

        # Cross-page navigation: Violations Table (p0) -> End of Violations (p1)
        heading = body.find('text:contains("Violations Table")')
        assert heading is not None
        assert heading.page_index == 0
        table_flow = heading.below(
            until='text:contains("End of Violations")',
            include_source=False,
            include_endpoint=False,
        )
        assert isinstance(table_flow, boxselect.Flow)
        parts = table_flow.parts
        assert len(parts) == 2

        # Match inside table_flow: red bold V-022 on page 1 + in-segment right()
        v22 = table_flow.find('text[color~=red]:bold:contains("V-022")')
        assert v22 is not None
        assert v22.page_index == 1
        cat = v22.right(until="text").find("text")
        assert cat is not None
        assert "Electrical Issue 22" in cat.text
        v22_img = v22.render(dpi=72)
        if isinstance(v22_img, memoryview):
            assert v22_img.shape[0] > 0 and v22_img.shape[1] > 0
        else:
            assert v22_img.width > 0 and v22_img.height > 0

        # StackedPage API & locate() across the page 0 -> page 1 seam
        stacked = table_flow.stack()
        assert isinstance(stacked, boxselect.StackedPage)
        assert type(stacked).__module__ == "boxselect"
        assert not hasattr(stacked, "page")
        assert stacked.original is None
        assert len(stacked.words) > 40
        assert len(stacked.lines) > 20

        seam_y = parts[0].bbox[3] - parts[0].bbox[1]
        seam_box = (50.0, seam_y - 30.0, 550.0, seam_y + 30.0)
        located = stacked.locate(seam_box)
        assert len(located) == 2
        assert located[0].bbox[3] <= parts[0].bbox[3] + 1e-6
        assert located[1].bbox[1] >= parts[1].bbox[1] - 1e-6

        # render(area=...) renders only the requested seam strip
        strip_img = stacked.render(dpi=72, area=seam_box)
        if isinstance(strip_img, memoryview):
            assert strip_img.shape[1] == 500 and strip_img.shape[0] == 60
        else:
            assert strip_img.width == 500
            assert strip_img.height == 60


def test_multipage_pdf_madder_integration():
    madder = pytest.importorskip("madder")

    with boxselect.open(MULTIPAGE_PDF) as pdf:
        body = pdf.margins(top=50, bottom=50)
        heading = body.find('text:contains("Violations Table")')
        assert heading is not None
        table_flow = heading.below(
            until='text:contains("End of Violations")',
            include_source=False,
            include_endpoint=False,
        )

        # Path 1: per-segment flow.parts + madder.stitch_tables on ruled multipage table
        per_part = [madder.find_table(part) for part in table_flow.parts]
        assert all(t is not None for t in per_part)
        stitched = madder.stitch_tables(per_part)
        assert stitched.rows[0] == ["ID", "Category", "Fine"]
        assert stitched.rows[1][0] == "V-001"
        assert stitched.rows[-1][0] == "V-025"
        assert len(stitched.rows) == 26

        # Path 2: flow.stack() directly into madder.find_tables + stitch_tables
        stacked = table_flow.stack()
        stacked_tables = madder.find_tables(stacked)
        assert len(stacked_tables) == 2
        assert madder.stitch_tables(stacked_tables).rows == stitched.rows

    # Path 3: borderless 2-row tail where per-page misses page 2, but flow.stack() catches all rows
    pymupdf = pytest.importorskip("pymupdf")
    doc = pymupdf.open()
    cols = [60.0, 180.0, 420.0]
    p0 = doc.new_page(width=612.0, height=792.0)
    p0.insert_text((60, 122), "Violations Table", fontsize=14, fontname="hebo")
    rows0 = [["ID", "Category", "Fine"]] + [
        [f"V-{i:03d}", f"Plumbing Issue {i}", f"${100 * i}"] for i in range(1, 20)
    ]
    for r, row in enumerate(rows0):
        for c, val in enumerate(row):
            p0.insert_text((cols[c] + 8, 140 + r * 30 + 18), val, fontsize=11, fontname="helv")
    p1 = doc.new_page(width=612.0, height=792.0)
    rows1 = [[f"V-{i:03d}", f"Electrical Issue {i}", f"${100 * i}"] for i in range(20, 22)]
    for r, row in enumerate(rows1):
        for c, val in enumerate(row):
            p1.insert_text((cols[c] + 8, 52 + r * 30 + 18), val, fontsize=11, fontname="helv")
    p1.insert_text((60, 160), "End of Violations", fontsize=14, fontname="hebo")
    pdf_bytes = doc.tobytes()
    doc.close()

    with boxselect.open(pdf_bytes) as bpdf:
        bbody = bpdf.margins(top=50, bottom=50)
        bhead = bbody.find('text:contains("Violations Table")')
        assert bhead is not None
        bflow = bhead.below(
            until='text:contains("End of Violations")',
            include_source=False,
            include_endpoint=False,
        )
        btable = madder.find_table(bflow.stack())
        assert btable is not None
        assert len(btable.rows) == 22
        assert btable.rows[0] == ["ID", "Category", "Fine"]
        assert btable.rows[-1][0] == "V-021"
        assert len(bflow.locate(btable.bbox)) == 2


def test_multipage_pdf_inkcue_integration():
    inkcue = pytest.importorskip("inkcue")
    if not hasattr(inkcue.model, "_is_renderable_page"):
        pytest.skip("installed inkcue does not yet support RenderablePage")

    with boxselect.open(MULTIPAGE_PDF) as pdf:
        body = pdf.margins(top=50, bottom=50)
        heading = body.find('text:contains("Violations Table")')
        assert heading is not None
        table_flow = heading.below(
            until='text:contains("End of Violations")',
            include_source=False,
            include_endpoint=False,
        )
        stacked = table_flow.stack()
        styled = inkcue.styles(stacked, dpi=72)
        assert len(styled.boxes) == len(stacked.words)
        assert any(b.text == "V-022" for b in styled.boxes)


def test_newsletter_2col_columns_sections_and_validation():
    with boxselect.open(NEWSLETTER_PDF) as pdf:
        # Lazy columns() on Document loads 0 pages
        assert pdf._doc._pages_loaded == 0
        lazy_cols = pdf.columns(2)
        assert len(lazy_cols) == 4
        assert pdf._doc._pages_loaded == 0

        # Validation rejects 0, bool, float, str, bytes, dict, negative gutter, unsorted cuts
        for bad in (0, -2, True, False, 2.5, "2", b"12", None, {0: 1}, ["a", "b"], [300, 100]):
            with pytest.raises(boxselect.InvalidArgumentError):
                pdf.columns(bad)  # type: ignore[arg-type]
            with pytest.raises(boxselect.InvalidArgumentError):
                pdf.pages().columns(bad)  # type: ignore[arg-type]
        with pytest.raises(boxselect.InvalidArgumentError):
            pdf.columns(2, gutter=-5)
        with pytest.raises(boxselect.InvalidArgumentError):
            pdf.columns([0, 10, 612], gutter=30)
        # Generators of cuts still work
        gen_cols = pdf.columns(x for x in (0, 306, 612))
        assert len(gen_cols) == 4

        # Composed form 1: title.below().columns(2) + pdf[1:].columns(2)
        p0_body = pdf[0].find('text:contains("Spring Newsletter")').below(
            until='text:contains("Page 1 of 2")',
            include_endpoint=False,
        )
        p1_body = pdf[1:].margins(top=45, bottom=45)
        composed = p0_body.columns(2) + p1_body.columns(2)
        assert len(composed) == 4

        # Composed form 2 (1-liner): margins -> find banner -> below -> columns(2)
        body = (
            pdf.margins(top=45, bottom=45)
            .find('text:contains("Spring Newsletter")')
            .below()
            .columns(2)
        )
        assert [m.text for m in composed.find_all("text")] == [
            m.text for m in body.find_all("text")
        ]

        # Include full-width title at the front of the flow
        with_title_hit = pdf.margins(top=45, bottom=45).find('text:contains("Spring Newsletter")')
        with_title = with_title_hit.above(include_source=True) + with_title_hit.below().columns(2)
        all_with_title = [m.text for m in with_title.find_all("text")]
        assert all_with_title[0] == "Spring Newsletter"
        assert all_with_title[1] == "Article 1: Parks"

        # sections() splits articles across column and page boundaries
        articles = body.sections('text:starts-with("Article")')
        assert len(articles) == 3
        assert [m.text for m in articles[0].find_all("text")] == [
            "Article 1: Parks",
            "Art1-L1",
            "Art1-L2",
            "Art1-L3",
            "Art1-L4",
            "Art1-L5",
            "Art1-R1",
            "Art1-R2",
        ]
        assert [m.text for m in articles[1].find_all("text")] == [
            "Article 2: Transit",
            "Art2-R1",
            "Art2-R2",
            "Art2-P2L1",
            "Art2-P2L2",
        ]
        assert [m.text for m in articles[2].find_all("text")] == [
            "Article 3: Budget",
            "Art3-L1",
            "Art3-L2",
            "Art3-R1",
            "Art3-R2",
            "END OF ISSUE",
        ]

        # Explicit end selector + include_start=False
        bounded = body.sections(
            'text:starts-with("Article")',
            end='text:contains("END OF ISSUE")',
            include_start=False,
            include_end=False,
        )
        assert [m.text for m in bounded[2].find_all("text")] == [
            "Art3-L1",
            "Art3-L2",
            "Art3-R1",
            "Art3-R2",
        ]

        # Stacked Article 2 aligns right col of page 0 above left col of page 1, and locate() maps back
        st = articles[1].stack()
        assert st.width < 320.0
        p2_hit = st.find('text:contains("Art2-P2L1")')
        assert p2_hit is not None
        locs = st.locate(p2_hit.bbox)
        assert len(locs) == 1
        assert locs[0].page.page_index == 1
        assert locs[0].bbox[0] < 100.0

        # Explicit column cuts with gutter on Page
        p0_cuts = pdf[0].columns([0, 306, 612], gutter=20)
        assert len(p0_cuts) == 2
        assert p0_cuts.parts[0].bbox[2] == pytest.approx(296.0)
        assert p0_cuts.parts[1].bbox[0] == pytest.approx(316.0)
