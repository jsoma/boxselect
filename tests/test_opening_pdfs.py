import json
from pathlib import Path

import pytest

import boxselect

pymupdf = pytest.importorskip("pymupdf")

SAMPLE = Path(__file__).parent.parent / "demo" / "samples" / "tenement-inspection"


def _pdf_page(rotation=0):
    page = pymupdf.open().new_page(width=300, height=200)
    page.draw_rect((20, 20, 280, 120), color=(0, 0, 0), fill=(0.9, 0.9, 0.9))
    page.draw_line((20, 150), (280, 150), color=(1, 0, 0), width=2)
    page.insert_text((30, 42), "Plant Price", fontname="hebo", fontsize=11, color=(1, 0, 0))
    page.insert_text((30, 64), "Thyme", fontsize=11)
    page.set_rotation(rotation)
    return page


def test_reads_words_lines_and_rectangles():
    pdf_page = _pdf_page()
    page = boxselect.from_pymupdf(pdf_page)
    assert [m.text for m in page.find_all("text")] == ["Plant Price", "Thyme"]
    assert [m.text for m in page.find_all("text:bold")] == ["Plant Price"]
    assert [m.text for m in page.find_all("text[color~=red]")] == ["Plant Price"]
    assert page.find('rect:has(> text:contains("Plant"))').bbox == pytest.approx((20, 20, 280, 120))
    assert page.find("line[linewidth=2]").bbox == pytest.approx((20, 150, 280, 150))
    assert (page.width, page.height) == (300, 200)
    assert page.original is pdf_page


@pytest.mark.parametrize("rotation", [0, 90, 180, 270])
def test_boxes_follow_the_page_as_displayed(rotation):
    pdf_page = _pdf_page(rotation)
    page = boxselect.from_pymupdf(pdf_page)
    shown = pymupdf.Rect(20, 20, 280, 120) * pdf_page.rotation_matrix
    assert page.find("rect").bbox == pytest.approx(tuple(shown))
    assert (page.width, page.height) == (pdf_page.rect.width, pdf_page.rect.height)


def test_regions_and_matches_know_their_page():
    page = boxselect.from_pymupdf(_pdf_page())
    plant = page.find('text:contains("Plant")')
    assert plant.page is page
    assert plant.below().page is page


def _open(reader):
    if reader == "boxselect":
        return boxselect.open(SAMPLE.with_suffix(".pdf"))[0]
    if reader == "pymupdf":
        return boxselect.from_pymupdf(pymupdf.open(SAMPLE.with_suffix(".pdf"))[0])
    pdfplumber = pytest.importorskip("pdfplumber")
    return boxselect.from_pdfplumber(pdfplumber.open(SAMPLE.with_suffix(".pdf")).pages[0])


@pytest.mark.parametrize("reader", ["boxselect", "pymupdf", "pdfplumber"])
def test_matches_the_sample_page(reader):
    sample = json.loads(SAMPLE.with_suffix(".json").read_text())
    expected = sample["elements"] if isinstance(sample, dict) else sample
    page = _open(reader)
    for kind in ("text", "rect", "line"):
        want = sorted((e["bbox"], e.get("text")) for e in expected if e["kind"] == kind)
        got = sorted((list(m.bbox), m.text) for m in page.find_all(kind))
        assert [text for _, text in got] == [text for _, text in want]
        for (box, _), (expected_box, _) in zip(got, want):
            assert box == pytest.approx(expected_box, abs=3)


@pytest.mark.parametrize("reader", ["boxselect", "pymupdf", "pdfplumber"])
def test_readme_queries(reader):
    page = _open(reader)
    assert page.find('text[color~=red]:starts-with("INS-")').text == "INS-J4C0BR115"
    assert page.find('text:ocr("New Y0rk, N.Y.")').text == "New York, N.Y."
    label = page.find('text:contains("Violation Count:")')
    assert label.right(until="text").find("text").text == "6"


def _plumber_page(pdf_page, tmp_path):
    pdfplumber = pytest.importorskip("pdfplumber")
    pdf_page.parent.save(tmp_path / "page.pdf")
    return pdfplumber.open(tmp_path / "page.pdf").pages[0]


def test_lines_that_start_together_stay_apart(tmp_path):
    pdf_page = pymupdf.open().new_page(width=300, height=200)
    pdf_page.insert_text((30, 50), "Please pay:", fontsize=10)
    pdf_page.insert_text((30, 60), "Lemon Lane Plants", fontsize=10)
    for page in (boxselect.from_pymupdf(pdf_page), boxselect.from_pdfplumber(_plumber_page(pdf_page, tmp_path))):
        assert [m.text for m in page.find_all("text")] == ["Please pay:", "Lemon Lane Plants"]


def test_cropped_pdfplumber_pages_keep_their_place(tmp_path):
    pdf_page = pymupdf.open().new_page(width=300, height=200)
    pdf_page.insert_text((180, 110), "Total", fontsize=10)
    pdf_page.insert_text((180, 130), "$61.50", fontsize=10)
    page = boxselect.from_pdfplumber(_plumber_page(pdf_page, tmp_path).crop((150, 90, 280, 180)))
    assert page.find('text:contains("Total")').below().find("text").text == "$61.50"


def test_small_print_keeps_its_spaces(tmp_path):
    pdf_page = pymupdf.open().new_page(width=300, height=200)
    pdf_page.insert_text((30, 50), "must appear on all invoices", fontsize=5)
    page = boxselect.from_pdfplumber(_plumber_page(pdf_page, tmp_path))
    assert [m.text for m in page.find_all("text")] == ["must appear on all invoices"]


@pytest.mark.parametrize("rotation", [0, 90, 180, 270])
def test_boxselect_open_follows_rotation_and_renders(tmp_path, rotation):
    pdf_page = _pdf_page(rotation)
    out = tmp_path / f"rot_{rotation}.pdf"
    pdf_page.parent.save(out)

    page = boxselect.open(out)[0]
    shown = pymupdf.Rect(20, 20, 280, 120) * pdf_page.rotation_matrix
    assert page.find("rect").bbox == pytest.approx(tuple(shown), abs=1.0)
    assert (page.width, page.height) == pytest.approx((pdf_page.rect.width, pdf_page.rect.height))

    png = page.render_png(72)
    assert png.startswith(b"\x89PNG\r\n\x1a\n")
    label = page.find('text:contains("Plant")')
    assert label is not None
    assert label.render_png(72).startswith(b"\x89PNG\r\n\x1a\n")
    assert label.below().render_png(72).startswith(b"\x89PNG\r\n\x1a\n")


def test_boxselect_open_decorations_and_vertical_text(tmp_path):
    doc = pymupdf.open()
    p = doc.new_page(width=300, height=200)
    p.insert_text((20, 40), "Underlined item", fontsize=12)
    p.draw_line((20, 42), (110, 42), color=(0, 0, 0), width=0.5)
    p.insert_text((20, 70), "Struck item", fontsize=12)
    p.draw_line((20, 65), (95, 65), color=(0, 0, 0), width=0.5)
    p.draw_rect((18, 86, 120, 104), color=None, fill=(1, 1, 0))
    p.insert_text((20, 100), "Marked item", fontsize=12)
    p.insert_text((220, 160), "Sideways label", fontsize=12, rotate=90)
    pdf_path = tmp_path / "styles.pdf"
    doc.save(pdf_path)

    page = boxselect.open(pdf_path)[0]
    assert [m.text for m in page.find_all("text:underlined")] == ["Underlined item"]
    assert [m.text for m in page.find_all("text:strikethrough")] == ["Struck item"]
    assert [m.text for m in page.find_all("text:highlighted")] == ["Marked item"]
    assert [m.text for m in page.find_all("text[direction=vertical]")] == ["Sideways label"]

