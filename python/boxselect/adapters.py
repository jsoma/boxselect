"""Provider-neutral coordinate and madder page adapters for boxselect."""

from __future__ import annotations

from typing import Any, Dict, Iterable, List, Optional, Sequence

from boxselect import Page, infer_style_from_font

__all__ = [
    "from_madder_page",
    "page_from_madder",
    "rescale_normalized_bbox",
]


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

        out.append(
            {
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
                "attrs": {},
            }
        )
    return out


def from_madder_page(madder_page: Any) -> List[Dict[str, Any]]:
    """Convert a ``madder.Page`` into canonical boxselect Element dicts."""
    combined: List[Any] = []
    combined.extend(getattr(madder_page, "words", ()) or ())
    combined.extend(getattr(madder_page, "rects", ()) or ())
    combined.extend(getattr(madder_page, "lines", ()) or ())
    return _adapt_madder_elements(combined)


def page_from_madder(madder_page: Any) -> Page:
    """Convert a ``madder.Page`` into a sized ``boxselect.Page`` preserving page dimensions."""
    elements = from_madder_page(madder_page)
    w = getattr(madder_page, "width", None)
    h = getattr(madder_page, "height", None)
    return Page(
        elements,
        width=float(w) if w is not None else None,
        height=float(h) if h is not None else None,
    )
