"""Provider-neutral coordinate and madder page adapters for boxselect."""

from __future__ import annotations

from itertools import groupby
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

from boxselect import Page, infer_style_from_font

__all__ = [
    "from_madder",
    "from_madder_page",
    "from_pdfplumber",
    "from_pymupdf",
    "page_from_madder",
    "rescale_normalized_bbox",
]

# PyMuPDF's raw text defaults, without copying image bytes.
_TEXT_FLAGS = 1 | 2 | 64 | 128


def _infer_element_kind(el: Any) -> str:
    """Resolve canonical element kind (`text`, `rect`, `line`, etc.) from a madder element."""
    raw = getattr(el, "kind", None)
    if raw is None:
        raw = getattr(el, "type", None)
    if raw is None:
        raw = getattr(el, "object_type", None)
    if raw is None:
        cls_name = type(el).__name__.lower()
        if cls_name in ("word", "char", "text", "textelement"):
            raw = "text"
        elif cls_name in ("rect", "rectelement"):
            raw = "rect"
        elif cls_name in ("line", "lineelement"):
            raw = "line"
        else:
            raw = "text"
    raw_s = str(raw).lower()
    return "text" if raw_s in ("word", "char", "text") else raw_s


def rescale_normalized_bbox(
    bbox: Sequence[float], page_width: float, page_height: float
) -> List[float]:
    """Rescale a normalized [0, 1] box into physical page coordinates."""
    return [
        float(bbox[0]) * page_width,
        float(bbox[1]) * page_height,
        float(bbox[2]) * page_width,
        float(bbox[3]) * page_height,
    ]


def _adapt_madder_elements(elements: Iterable[Any]) -> List[Dict[str, Any]]:
    out: List[Dict[str, Any]] = []
    for el in elements:
        kind = _infer_element_kind(el)
        bbox = [float(el.x0), float(el.top), float(el.x1), float(el.bottom)]

        font = getattr(el, "font", None)
        if font is None:
            font = getattr(el, "fontname", None)
        source = getattr(el, "source", None)

        bold: Optional[bool] = getattr(el, "bold", None)
        italic: Optional[bool] = getattr(el, "italic", None)
        if (bold is None or italic is None) and font:
            inferred_b, inferred_i = infer_style_from_font(str(font))
            if bold is None:
                bold = inferred_b
            if italic is None:
                italic = inferred_i

        raw_fill = getattr(el, "fill", None)
        raw_stroke = getattr(el, "stroke", None)

        filled = getattr(el, "filled", None)
        if not isinstance(filled, bool):
            filled = raw_fill if isinstance(raw_fill, bool) else None

        stroked = getattr(el, "stroked", None)
        if not isinstance(stroked, bool):
            stroked = raw_stroke if isinstance(raw_stroke, bool) else None

        explicit_color = getattr(el, "color", None)
        color = explicit_color
        if color is None:
            color = getattr(el, "fill_color", None)
        if color is None and not isinstance(raw_fill, bool):
            color = raw_fill
        if color is None:
            color = getattr(el, "non_stroking_color", None)

        stroke_color = getattr(el, "stroke_color", None)
        if stroke_color is None:
            stroke_color = getattr(el, "stroking_color", None)
        if stroke_color is None and not isinstance(raw_stroke, bool):
            stroke_color = raw_stroke
        if stroke_color is None and kind == "line" and explicit_color is not None:
            stroke_color = explicit_color

        raw_lw = getattr(el, "linewidth", None)
        linewidth = float(raw_lw) if raw_lw is not None else None

        raw_dir = getattr(el, "direction", None)
        direction = str(raw_dir) if raw_dir is not None else None

        attrs: Dict[str, Any] = {}
        for flag in ("underline", "strike", "highlight"):
            val = getattr(el, flag, None)
            if isinstance(val, bool):
                attrs[flag] = val

        item: Dict[str, Any] = {
            "kind": kind,
            "bbox": bbox,
            "text": getattr(el, "text", None),
            "font": font,
            "size": float(el.size) if getattr(el, "size", None) is not None else None,
            "bold": bold,
            "italic": italic,
            "color": color,
            "stroke_color": stroke_color,
            "filled": filled,
            "stroked": stroked,
            "linewidth": linewidth,
            "source": str(source) if source is not None else None,
            "direction": direction,
            "confidence": (
                float(el.confidence) if getattr(el, "confidence", None) is not None else None
            ),
            "attrs": attrs,
        }
        if getattr(el, "split_left", False):
            item["_split_left"] = True
        out.append(item)
    return out


def from_madder_page(madder_page: Any) -> List[Dict[str, Any]]:
    """Convert a ``madder.Page`` into canonical boxselect Element dicts.

    Joins adjacent upright words into phrases using the same rule as
    ``from_pymupdf`` and ``from_pdfplumber`` so multi-word ``:contains(...)``
    queries match consistently across readers.
    """
    raw_words = _adapt_madder_elements(getattr(madder_page, "words", ()) or ())
    joined_words = _join_words(
        (None if w.get("direction") != "vertical" else i, w) for i, w in enumerate(raw_words)
    )
    shapes: List[Any] = []
    shapes.extend(getattr(madder_page, "rects", ()) or ())
    shapes.extend(getattr(madder_page, "lines", ()) or ())
    extras: List[Dict[str, Any]] = []
    for pic in getattr(madder_page, "pictures", ()) or ():
        extras.append(
            {
                "kind": "image",
                "bbox": [float(pic.x0), float(pic.top), float(pic.x1), float(pic.bottom)],
                "attrs": {},
            }
        )
    for link in getattr(madder_page, "links", ()) or ():
        extras.append(
            {
                "kind": "link",
                "bbox": [float(link.x0), float(link.top), float(link.x1), float(link.bottom)],
                "attrs": {"url": str(link.url)},
            }
        )
    return joined_words + _adapt_madder_elements(shapes) + extras


def from_madder(madder_page: Any) -> Page:
    """Convert a ``madder.Page`` into a sized ``boxselect.Page`` preserving page dimensions."""
    elements = from_madder_page(madder_page)
    bbox = getattr(madder_page, "bbox", None)
    if bbox is not None and len(bbox) == 4:
        w: Any = bbox[2]
        h: Any = bbox[3]
    else:
        w = getattr(madder_page, "width", None)
        h = getattr(madder_page, "height", None)
    return Page(
        elements,
        width=float(w) if w is not None else None,
        height=float(h) if h is not None else None,
        original=madder_page,
    )


page_from_madder = from_madder


def _join_words(words: Iterable[Tuple[Any, Dict[str, Any]]]) -> List[Dict[str, Any]]:
    """Join words into phrases, so ``:contains("Violation Count:")`` can match.

    Each word comes with its line, or ``None`` for upright words, which share a line when they
    sit at the same height. A new phrase starts where the line or style changes, or at a gap wider than a
    third of the text size.
    """
    phrases: List[Dict[str, Any]] = []
    last_line: Any = None
    for line, word in words:
        split_left = bool(word.pop("_split_left", False))
        last = phrases[-1] if phrases else None
        if last is not None and line == last_line:
            (ax0, atop, ax1, abottom), (bx0, btop, bx1, bbottom) = last["bbox"], word["bbox"]
            last_size = last.get("size")
            word_size = word.get("size")
            eff_last_size = float(last_size) if last_size is not None else (abottom - atop)
            eff_word_size = float(word_size) if word_size is not None else (bbottom - btop)
            across = max(bx0 - ax1, ax0 - bx1, 0.0)
            down = max(btop - abottom, atop - bbottom, 0.0)
            slack = 0.2 * eff_word_size  # words read from a scan wobble a little
            if (
                last.get("text") is not None
                and word.get("text") is not None
                and all(
                    last.get(k) == word.get(k)
                    for k in ("font", "color", "bold", "italic", "source", "direction", "attrs")
                )
                and abs(eff_last_size - eff_word_size) <= slack
                and (line is not None or abs(abottom - bbottom) <= slack)
                and across + down <= eff_word_size / 3
            ):
                last["text"] += ("" if split_left else " ") + word["text"]
                last["bbox"] = [min(ax0, bx0), min(atop, btop), max(ax1, bx1), max(abottom, bbottom)]
                lc, wc = last.get("confidence"), word.get("confidence")
                last["confidence"] = min(lc, wc) if (lc is not None and wc is not None) else None
                continue
        phrases.append(word)
        last_line = line
    return phrases


def from_pymupdf(pdf_page: Any) -> Page:
    """Read a PyMuPDF page's text, lines and rectangles into a ``boxselect.Page``.

    Boxes use the page as it is displayed, including its rotation.
    """
    turn = pdf_page.rotation_matrix
    words: List[Tuple[Any, Dict[str, Any]]] = []

    for block in pdf_page.get_text("rawdict", flags=_TEXT_FLAGS)["blocks"]:
        for line in block.get("lines", ()):
            upright = line["dir"][0] > 0.999 and not pdf_page.rotation
            for span in line["spans"]:
                flags, rgb = span["flags"], span["color"]
                size, tall = float(span["size"]), span["ascender"] - span["descender"]
                bold, italic = infer_style_from_font(span["font"])
                for is_space, group in groupby(span["chars"], key=lambda c: c["c"].isspace()):
                    if is_space:
                        continue
                    chars = list(group)
                    box = type(pdf_page.rect)(chars[0]["bbox"])
                    for char in chars[1:]:
                        box |= char["bbox"]
                    if line["dir"][0] > 0.999 and tall > 1:
                        # Font boxes can reach into the next row, so keep to the text size.
                        box.y0 = chars[0]["origin"][1] - size * span["ascender"] / tall
                        box.y1 = box.y0 + size
                    word = {
                        "kind": "text",
                        "bbox": list(box * turn),
                        "text": "".join(c["c"] for c in chars),
                        "font": span["font"],
                        "size": size,
                        "bold": bool(flags & 16 or bold),
                        "italic": bool(flags & 2 or italic),
                        "color": tuple((rgb >> shift & 255) / 255 for shift in (16, 8, 0)),
                        "source": "native",
                    }
                    words.append((None if upright else line["bbox"], word))
    elements = _join_words(words)

    for drawing in pdf_page.get_drawings():
        stroke, fill = drawing.get("color"), drawing.get("fill")
        raw_width = drawing.get("width")
        width = 0.0 if raw_width is None else float(raw_width)
        for item in drawing["items"]:
            if item[0] == "l":
                if stroke is None:
                    continue
                (xa, ya), (xb, yb) = item[1] * turn, item[2] * turn
                elements.append(
                    {
                        "kind": "line",
                        "bbox": [min(xa, xb), min(ya, yb), max(xa, xb), max(ya, yb)],
                        "stroke_color": stroke,
                        "stroked": True,
                        "linewidth": width,
                    }
                )
            elif item[0] in ("re", "qu"):
                rect = item[1] if item[0] == "re" else item[1].rect
                elements.append(
                    {
                        "kind": "rect",
                        "bbox": list(rect * turn),
                        "color": fill,
                        "stroke_color": stroke,
                        "filled": fill is not None,
                        "stroked": stroke is not None,
                        "linewidth": width,
                    }
                )
    return Page(
        elements, width=pdf_page.rect.width, height=pdf_page.rect.height, original=pdf_page
    )


def from_pdfplumber(pdf_page: Any) -> Page:
    """Read a pdfplumber page's text, lines and rectangles into a ``boxselect.Page``."""

    def box(obj: Dict[str, Any]) -> List[float]:
        return [float(obj[side]) for side in ("x0", "top", "x1", "bottom")]

    words: List[Tuple[Any, Dict[str, Any]]] = []
    styles = ["fontname", "size", "non_stroking_color"]
    # The usual 3-point gap runs small print together.
    for i, word in enumerate(pdf_page.extract_words(x_tolerance_ratio=0.15, extra_attrs=styles)):
        bold, italic = infer_style_from_font(word["fontname"])
        element = {
            "kind": "text",
            "bbox": box(word),
            "text": word["text"],
            "font": word["fontname"],
            "size": float(word["size"]),
            "bold": bold,
            "italic": italic,
            "color": word["non_stroking_color"],
            "source": "native",
        }
        words.append((None if word["upright"] else i, element))
    elements = _join_words(words)
    for rect in pdf_page.rects:
        raw_lw = rect.get("linewidth")
        elements.append(
            {
                "kind": "rect",
                "bbox": box(rect),
                "color": rect["non_stroking_color"] if rect["fill"] else None,
                "stroke_color": rect["stroking_color"] if rect["stroke"] else None,
                "filled": bool(rect["fill"]),
                "stroked": bool(rect["stroke"]),
                "linewidth": 0.0 if raw_lw is None else float(raw_lw),
            }
        )
    for line in pdf_page.lines:
        raw_lw = line.get("linewidth")
        stroked = bool(line.get("stroke", line.get("stroking_color") is not None))
        elements.append(
            {
                "kind": "line",
                "bbox": box(line),
                "stroke_color": line["stroking_color"] if stroked else None,
                "stroked": stroked,
                "linewidth": 1.0 if raw_lw is None else float(raw_lw),
            }
        )
    return Page(
        elements,
        # A cropped page keeps its place on the whole page.
        width=float(pdf_page.bbox[2]),
        height=float(pdf_page.bbox[3]),
        original=pdf_page,
    )
