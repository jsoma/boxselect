"""Thin provider adapters and quote-aware legacy natural-pdf compatibility translator."""

from __future__ import annotations

import math
import re
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

from boxselect import Page, infer_style_from_font

DEFAULT_LEGACY_NEAR_THRESHOLD: float = 50.0


class LegacyFallbackRequired(Exception):
    """Raised when a legacy natural-pdf selector uses semantics intentionally left in Python
    (such as ``:closest()`` ranking).
    """


def _infer_element_kind(el: Any) -> str:
    """Resolve canonical element kind (`text`, `rect`, `line`, etc.) from natural-pdf or madder objects."""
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


def _sort_reading_order_indices(raw_list: Sequence[Any]) -> List[int]:
    """Scale-free, height-guarded reading-order sort.

    Clusters boxes into visual lines when vertical overlap is at least 50% of the
    smaller box's height AND the height ratio does not exceed 2.0 (preventing a tall
    drop cap spanning multiple rows from merging separate lines).
    """
    items: List[Tuple[int, float, float, float]] = []
    for idx, el in enumerate(raw_list):
        top = float(getattr(el, "top", 0.0))
        bottom = float(getattr(el, "bottom", top))
        x0 = float(getattr(el, "x0", 0.0))
        items.append((idx, top, bottom, x0))

    items.sort(key=lambda t: (t[1], t[3], t[0]))

    # Each line tracks (ref_top, ref_bottom, members)
    lines: List[List[Any]] = []
    for item in items:
        idx, top, bottom, x0 = item
        h = bottom - top
        placed = False
        for line in lines:
            l_top: float = line[0]
            l_bot: float = line[1]
            l_h = l_bot - l_top
            if h > 0.0 and l_h > 0.0:
                overlap = min(bottom, l_bot) - max(top, l_top)
                min_h = min(h, l_h)
                max_h = max(h, l_h)
                same_line = overlap >= 0.5 * min_h and (max_h / min_h) <= 2.0
            else:
                same_line = abs(top - l_top) <= 1e-6
            if same_line:
                line[2].append(item)
                placed = True
                break
        if not placed:
            lines.append([top, bottom, [item]])

    lines.sort(key=lambda ln: (ln[0], min(m[3] for m in ln[2])))
    order: List[int] = []
    for line in lines:
        members = line[2]
        members.sort(key=lambda m: (m[3], m[0]))
        order.extend(m[0] for m in members)
    return order


def from_natural_pdf_elements_with_order(
    elements: Iterable[Any],
    *,
    presort_reading_order: bool = False,
    legacy_missing_style_as_false: bool = False,
) -> Tuple[List[Dict[str, Any]], List[int]]:
    """Adapt natural-pdf or madder elements into canonical boxselect dicts plus their
    source index mapping ``order[adapted_idx] == original_idx`` (without polluting ``attrs``).
    """
    raw_list = list(elements)
    order = _sort_reading_order_indices(raw_list) if presort_reading_order else list(range(len(raw_list)))

    out: List[Dict[str, Any]] = []
    for orig_idx in order:
        el = raw_list[orig_idx]
        kind = _infer_element_kind(el)
        bbox = [float(el.x0), float(el.top), float(el.x1), float(el.bottom)]

        font = getattr(el, "font", None)
        if font is None:
            font = getattr(el, "fontname", None)
        source = getattr(el, "source", None)
        is_ocr = bool(getattr(el, "is_ocr", False)) or (
            kind == "text" and source not in ("native", "pdf", None)
        )

        raw_bold: Optional[bool] = getattr(el, "bold", None)
        raw_italic: Optional[bool] = getattr(el, "italic", None)
        if is_ocr and not hasattr(el, "is_ocr"):
            ocr_bold = getattr(el, "_ocr_bold", None)
            bold = ocr_bold if ocr_bold is not None else (True if raw_bold is True else None)
            ocr_italic = getattr(el, "_ocr_italic", None)
            italic = ocr_italic if ocr_italic is not None else (True if raw_italic is True else None)
        else:
            bold = raw_bold
            italic = raw_italic
        if (bold is None or italic is None) and font:
            inferred_b, inferred_i = infer_style_from_font(str(font))
            if bold is None:
                bold = inferred_b
            if italic is None:
                italic = inferred_i
        if legacy_missing_style_as_false:
            if bold is None:
                bold = False
            if italic is None:
                italic = False

        attrs: Dict[str, Any] = {}
        region_type = getattr(el, "region_type", None)
        if region_type is not None:
            attrs["type"] = str(region_type)
        tag = getattr(el, "tag", None)
        if tag is not None:
            attrs["tag"] = str(tag)

        for attr_key, src_attr in (
            ("underline", "underline"),
            ("strike", "strike"),
            ("highlight", "is_highlighted"),
            ("checked", "is_checked"),
        ):
            val = getattr(el, src_attr, None)
            if isinstance(val, bool):
                attrs[attr_key] = val

        raw_obj = getattr(el, "_obj", None)
        obj_dict = raw_obj if isinstance(raw_obj, dict) else None

        raw_fill = getattr(el, "fill", None)
        raw_stroke = getattr(el, "stroke", None)

        filled = getattr(el, "filled", None)
        if not isinstance(filled, bool):
            if isinstance(raw_fill, bool):
                filled = raw_fill
            elif obj_dict is not None and isinstance(obj_dict.get("fill"), bool):
                filled = obj_dict["fill"]
            else:
                filled = None

        stroked = getattr(el, "stroked", None)
        if not isinstance(stroked, bool):
            if isinstance(raw_stroke, bool):
                stroked = raw_stroke
            elif obj_dict is not None and isinstance(obj_dict.get("stroke"), bool):
                stroked = obj_dict["stroke"]
            else:
                stroked = None

        explicit_color = getattr(el, "color", None)
        color = explicit_color
        if color is None:
            color = getattr(el, "fill_color", None)
        if color is None and not isinstance(raw_fill, bool):
            color = raw_fill
        if color is None:
            color = getattr(el, "non_stroking_color", None)
        if color is None and obj_dict is not None:
            color = obj_dict.get("non_stroking_color")

        stroke_color = getattr(el, "stroke_color", None)
        if stroke_color is None:
            stroke_color = getattr(el, "stroking_color", None)
        if stroke_color is None and not isinstance(raw_stroke, bool):
            stroke_color = raw_stroke
        if stroke_color is None and obj_dict is not None:
            stroke_color = obj_dict.get("stroking_color")
        # Only fall back to explicit `el.color` for lines, never inherited PDF `non_stroking_color`
        if stroke_color is None and kind == "line" and explicit_color is not None:
            stroke_color = explicit_color

        raw_lw = getattr(el, "linewidth", None)
        if raw_lw is None and obj_dict is not None:
            raw_lw = obj_dict.get("linewidth")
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
                "attrs": attrs,
            }
        )
    return out, order


def from_natural_pdf_elements(
    elements: Iterable[Any],
    *,
    presort_reading_order: bool = False,
    legacy_missing_style_as_false: bool = False,
) -> List[Dict[str, Any]]:
    """Adapt natural-pdf or madder elements into canonical boxselect Element dicts."""
    adapted, _ = from_natural_pdf_elements_with_order(
        elements,
        presort_reading_order=presort_reading_order,
        legacy_missing_style_as_false=legacy_missing_style_as_false,
    )
    return adapted


def from_madder_page(madder_page: Any) -> List[Dict[str, Any]]:
    """Convert a ``madder.Page`` into canonical boxselect Element dicts."""
    combined: List[Any] = []
    combined.extend(getattr(madder_page, "words", ()) or ())
    combined.extend(getattr(madder_page, "rects", ()) or ())
    combined.extend(getattr(madder_page, "lines", ()) or ())
    return from_natural_pdf_elements(combined)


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


def _find_matching(s: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    quote: Optional[str] = None
    escape = False
    for i in range(open_idx, len(s)):
        ch = s[i]
        if escape:
            escape = False
            continue
        if quote is not None:
            if ch == "\\":
                escape = True
            elif ch == quote:
                quote = None
            continue
        if ch in ("'", '"'):
            quote = ch
        elif ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i
    return -1


def _split_top_level_commas(s: str) -> List[str]:
    parts: List[str] = []
    start = 0
    paren = 0
    bracket = 0
    quote: Optional[str] = None
    escape = False
    for i, ch in enumerate(s):
        if escape:
            escape = False
            continue
        if quote is not None:
            if ch == "\\":
                escape = True
            elif ch == quote:
                quote = None
            continue
        if ch in ("'", '"'):
            quote = ch
        elif ch == "(":
            paren += 1
        elif ch == ")":
            paren -= 1
        elif ch == "[":
            bracket += 1
        elif ch == "]":
            bracket -= 1
        elif ch == "," and paren == 0 and bracket == 0:
            parts.append(s[start:i])
            start = i + 1
    parts.append(s[start:])
    return parts


_LEGACY_ATTR_NAME_RE = re.compile(r"^(\s*!?\s*)(y0|y1)(?=\s*(?:$|[=!<>~*^$]))", re.IGNORECASE)


def _translate_bracket_inner(inner: str) -> str:
    """Translate a legacy `[...]` body without touching quoted literals.

    Rewrites legacy natural-pdf `y0`/`y1` attribute names to `top`/`bottom`, and
    legacy `mean()` / `most_common()` aggregate calls on the RHS to `avg()` / `mode()`.
    """
    m = _LEGACY_ATTR_NAME_RE.match(inner)
    if m:
        canon = "top" if m.group(2).lower() == "y0" else "bottom"
        inner = m.group(1) + canon + inner[m.end() :]

    out: List[str] = []
    i = 0
    n = len(inner)
    quote: Optional[str] = None
    escape = False
    seen_op = False
    while i < n:
        ch = inner[i]
        if escape:
            out.append(ch)
            escape = False
            i += 1
            continue
        if quote is not None:
            out.append(ch)
            if ch == "\\":
                escape = True
            elif ch == quote:
                quote = None
            i += 1
            continue
        if ch in ("'", '"'):
            quote = ch
            out.append(ch)
            i += 1
            continue
        if not seen_op and ch in ("=", "!", "<", ">", "~", "*", "^", "$"):
            seen_op = True
            out.append(ch)
            i += 1
            continue
        if seen_op:
            if inner[i : i + 5].lower() == "mean(" and (
                i == 0 or not (inner[i - 1].isalnum() or inner[i - 1] == "_")
            ):
                out.append("avg(")
                i += 5
                continue
            if inner[i : i + 12].lower() == "most_common(" and (
                i == 0 or not (inner[i - 1].isalnum() or inner[i - 1] == "_")
            ):
                out.append("mode(")
                i += 12
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _is_bare_number(s: str) -> bool:
    try:
        return math.isfinite(float(s.strip()))
    except ValueError:
        return False


_OCR_AT_SUFFIX_RE = re.compile(r"^(.+)@([0-9]+(?:\.[0-9]+)?)$")


def _translate_legacy_ocr_arg(arg_inner: str) -> str:
    """Translate legacy `:ocr("text@0.4")` or `:ocr(text@0.4)` into `:ocr("text", 0.4)`
    ONLY when the trailing `@num` parses in `0.0..=1.0`.
    """
    parts = _split_top_level_commas(arg_inner)
    if len(parts) != 1:
        return arg_inner
    raw = parts[0].strip()
    if not raw:
        return arg_inner
    if len(raw) >= 2 and raw[0] in ("'", '"') and raw[-1] == raw[0]:
        q = raw[0]
        body = raw[1:-1]
        m = _OCR_AT_SUFFIX_RE.match(body)
        if m:
            try:
                thr = float(m.group(2))
            except ValueError:
                return arg_inner
            if 0.0 <= thr <= 1.0:
                return f"{q}{m.group(1)}{q}, {m.group(2)}"
    else:
        m = _OCR_AT_SUFFIX_RE.match(raw)
        if m:
            try:
                thr = float(m.group(2))
            except ValueError:
                return arg_inner
            if 0.0 <= thr <= 1.0:
                return f"{m.group(1)}, {m.group(2)}"
    return arg_inner


def translate_legacy_natural_pdf_selector(
    query: str,
    *,
    case_sensitive: bool = True,
    contains_regex: bool = False,
    near_threshold: Optional[float] = None,
) -> str:
    """Quote- and delimiter-aware translator from legacy natural-pdf selector syntax
    into canonical standalone boxselect syntax.

    Never mutates quoted literals (e.g. ``text:contains("x~=y")`` or ``text:contains(":not-bold")``),
    translates legacy aliases (``rectangle`` -> ``rect``, ``[y0/y1]`` -> ``[top/bottom]``,
    ``mean()``/``most_common()``, ``:ocr("text@0.4")``, ``:near(sel)`` -> explicit distance),
    and raises ``LegacyFallbackRequired`` for ``:closest(...)``.
    """
    out: List[str] = []
    i = 0
    n = len(query)
    quote: Optional[str] = None
    escape = False
    at_step_start = True

    while i < n:
        ch = query[i]
        if escape:
            out.append(ch)
            escape = False
            i += 1
            continue
        if quote is not None:
            out.append(ch)
            if ch == "\\":
                escape = True
            elif ch == quote:
                quote = None
            i += 1
            continue
        if ch in ("'", '"'):
            quote = ch
            out.append(ch)
            at_step_start = False
            i += 1
            continue

        # Top-level OR pipe -> comma
        if ch == "|":
            out.append(",")
            at_step_start = True
            i += 1
            continue

        if ch in (",", ">"):
            out.append(ch)
            at_step_start = True
            i += 1
            continue

        if ch.isspace():
            out.append(ch)
            i += 1
            continue

        # Legacy element-type alias `rectangle` -> `rect` at step start
        if at_step_start and (ch.isalpha() or ch == "_"):
            j = i + 1
            while j < n and (query[j].isalnum() or query[j] in ("_", "-")):
                j += 1
            tok = query[i:j]
            out.append("rect" if tok.lower() == "rectangle" else tok)
            at_step_start = False
            i = j
            continue

        # Bracket attribute block `[...]`
        if ch == "[":
            at_step_start = False
            end = _find_matching(query, i, "[", "]")
            if end == -1:
                out.append(query[i:])
                break
            inner = query[i + 1 : end]
            out.append("[")
            out.append(_translate_bracket_inner(inner))
            out.append("]")
            i = end + 1
            continue

        # Pseudo-class `:name` or `:name(...)`
        if ch == ":":
            at_step_start = False
            j = i + 1
            while j < n and (query[j].isalnum() or query[j] in ("-", "_")):
                j += 1
            raw_name = query[i + 1 : j]
            name = raw_name.lower()

            has_parens = j < n and query[j] == "("
            end_paren = _find_matching(query, j, "(", ")") if has_parens else -1
            arg_inner = query[j + 1 : end_paren] if end_paren != -1 else None
            next_i = (end_paren + 1) if end_paren != -1 else j

            if name == "closest" and has_parens:
                raise LegacyFallbackRequired(":closest() is handled by natural-pdf's Python evaluator")

            if name == "not-bold" and not has_parens:
                out.append("[bold=false]")
                i = next_i
                continue
            if name == "not-italic" and not has_parens:
                out.append("[italic=false]")
                i = next_i
                continue
            if name == "not-empty" and not has_parens:
                out.append(":not(:empty)")
                i = next_i
                continue
            if name == "unchecked" and not has_parens:
                out.append("[checked=false]")
                i = next_i
                continue

            alias_map = {
                "startswith": "starts-with",
                "endswith": "ends-with",
                "strike": "strikethrough",
                "strikeout": "strikethrough",
                "underline": "underlined",
                "highlight": "highlighted",
            }
            canon = alias_map.get(name, name)
            if canon == "contains" and contains_regex and has_parens:
                canon = "regex"

            if arg_inner is None:
                out.append(f":{canon}")
                i = next_i
                continue

            # Recursively translate selector-taking pseudos
            if canon in ("not", "has", "above", "below", "left-of", "right-of", "overlaps", "within", "encloses"):
                sub = translate_legacy_natural_pdf_selector(
                    arg_inner,
                    case_sensitive=case_sensitive,
                    contains_regex=contains_regex,
                    near_threshold=near_threshold,
                )
                out.append(f":{canon}({sub})")
                i = next_i
                continue

            if canon == "ocr":
                translated_arg = _translate_legacy_ocr_arg(arg_inner)
                out.append(f":ocr({translated_arg})")
                i = next_i
                continue

            if canon == "near":
                parts = _split_top_level_commas(arg_inner)
                has_explicit_dist = len(parts) >= 2 and _is_bare_number(parts[-1])
                if has_explicit_dist:
                    sub_sel = translate_legacy_natural_pdf_selector(
                        ",".join(parts[:-1]),
                        case_sensitive=case_sensitive,
                        contains_regex=contains_regex,
                        near_threshold=near_threshold,
                    )
                    out.append(f":near({sub_sel},{parts[-1]})")
                else:
                    sub_sel = translate_legacy_natural_pdf_selector(
                        arg_inner,
                        case_sensitive=case_sensitive,
                        contains_regex=contains_regex,
                        near_threshold=near_threshold,
                    )
                    dist = (
                        near_threshold
                        if near_threshold is not None
                        else DEFAULT_LEGACY_NEAR_THRESHOLD
                    )
                    out.append(f":near({sub_sel}, {dist})")
                i = next_i
                continue

            if canon in ("contains", "starts-with", "ends-with", "regex") and not case_sensitive:
                parts = _split_top_level_commas(arg_inner)
                if len(parts) == 1 and arg_inner.strip():
                    out.append(f":{canon}({arg_inner}, i)")
                else:
                    out.append(f":{canon}({arg_inner})")
                i = next_i
                continue

            out.append(f":{canon}({arg_inner})")
            i = next_i
            continue

        at_step_start = False
        out.append(ch)
        i += 1

    return "".join(out)
