"""Provider-agnostic 2D document selector and directional region engine."""

from __future__ import annotations

from functools import cached_property
import json
import math
from typing import Any, Dict, Iterable, Iterator, List, Optional, Sequence, Tuple, Union

from boxselect import _core
from boxselect._core import (
    InvalidArgumentError,
    InvalidBBoxError,
    InvalidBooleanError,
    InvalidColorError,
    InvalidRegexError,
    SelectorError,
    SelectorParseError,
    UnsupportedRegexFeatureError,
    infer_style_from_font,
    ocr_score,
)

__all__ = [
    "Char",
    "Document",
    "Line",
    "Link",
    "Picture",
    "Rect",
    "Region",
    "Word",
    "InvalidArgumentError",
    "InvalidBBoxError",
    "InvalidBooleanError",
    "InvalidColorError",
    "InvalidRegexError",
    "Match",
    "Page",
    "Selector",
    "SelectorError",
    "SelectorParseError",
    "UnsupportedRegexFeatureError",
    "from_madder",
    "from_pdfplumber",
    "from_pymupdf",
    "infer_style_from_font",
    "ocr_score",
    "open",
    "parse",
    "referenced_fields",
    "select_indices",
]

QueryLike = Union[str, "Selector"]


def _unwrap_query(query: QueryLike) -> Any:
    return query._compiled if isinstance(query, Selector) else query


def parse(query: str) -> Dict[str, Any]:
    """Parse a selector string into its canonical AST dictionary."""
    return json.loads(_core.parse_json(query))


def referenced_fields(query: QueryLike) -> List[str]:
    """Return every canonical field/style attribute referenced anywhere in *query*."""
    if isinstance(query, Selector):
        return list(query._fields)
    return list(_core.referenced_fields(query))


def select_indices(elements: Iterable[Dict[str, Any]], query: QueryLike) -> List[int]:
    """Evaluate a self-contained *query* over *elements* and return matching indices."""
    return list(_core.select_indices(elements, _unwrap_query(query)))


class Selector:
    """Compiled selector keeping the parsed AST and pre-compiled regexes in Rust memory."""

    def __init__(self, query: str) -> None:
        self._compiled = _core.CompiledSelector(query)
        self.raw: str = self._compiled.raw
        self._fields: Tuple[str, ...] = tuple(self._compiled.referenced_fields())

    @cached_property
    def ast(self) -> Dict[str, Any]:
        return json.loads(self._compiled.ast_json())

    def referenced_fields(self) -> Tuple[str, ...]:
        return self._fields

    def select_indices(self, elements: Iterable[Dict[str, Any]]) -> List[int]:
        return list(self._compiled.select_indices(elements))


class Match:
    """A matched element on a ``Page`` (or inside a ``Region``) that you can move from.

    Backed directly by the immutable Rust ``Page`` snapshot so mutating caller dicts
    after ``Page(...)`` construction never causes drift.
    """

    def __init__(
        self,
        page: Page,
        index: int,
        *,
        scope: Optional[Region] = None,
        scope_overlap: str = "center",
    ) -> None:
        self._page = page
        self._scope = scope
        self._scope_overlap = scope_overlap
        self._index: int = index
        self._snapshot: Dict[str, Any] = page._inner.element_dict(index)

    @property
    def page(self) -> Page:
        return self._page

    @property
    def index(self) -> int:
        return self._index

    @property
    def element(self) -> Dict[str, Any]:
        """Return a fresh copy of this element's canonical dict snapshot."""
        snap = dict(self._snapshot)
        snap["attrs"] = dict(self._snapshot["attrs"])
        return snap

    @property
    def kind(self) -> Optional[str]:
        return self._snapshot["kind"]

    @property
    def bbox(self) -> Tuple[float, float, float, float]:
        return self._snapshot["bbox"]

    @property
    def text(self) -> Optional[str]:
        return self._snapshot["text"]

    @property
    def font(self) -> Optional[str]:
        return self._snapshot["font"]

    @property
    def size(self) -> Optional[float]:
        return self._snapshot["size"]

    @property
    def bold(self) -> Optional[bool]:
        return self._snapshot["bold"]

    @property
    def italic(self) -> Optional[bool]:
        return self._snapshot["italic"]

    @property
    def color(self) -> Optional[str]:
        return self._snapshot["color"]

    @property
    def stroke_color(self) -> Optional[str]:
        return self._snapshot["stroke_color"]

    @property
    def filled(self) -> Optional[bool]:
        return self._snapshot["filled"]

    @property
    def stroked(self) -> Optional[bool]:
        return self._snapshot["stroked"]

    @property
    def linewidth(self) -> Optional[float]:
        return self._snapshot["linewidth"]

    @property
    def source(self) -> Optional[str]:
        return self._snapshot["source"]

    @property
    def direction(self) -> Optional[str]:
        return self._snapshot["direction"]

    @property
    def confidence(self) -> Optional[float]:
        return self._snapshot["confidence"]

    @property
    def attrs(self) -> Dict[str, Any]:
        return dict(self._snapshot["attrs"])

    def __getitem__(self, key: str) -> Any:
        if key == "attrs":
            return dict(self._snapshot["attrs"])
        return self._snapshot[key]

    def get(self, key: str, default: Any = None) -> Any:
        if key == "attrs":
            return dict(self._snapshot["attrs"])
        return self._snapshot.get(key, default)

    def __contains__(self, key: object) -> bool:
        return key in self._snapshot

    def keys(self) -> Any:
        return self._snapshot.keys()

    def values(self) -> Any:
        return self.element.values()

    def items(self) -> Any:
        return self.element.items()

    def __iter__(self) -> Iterator[str]:
        return iter(self._snapshot)

    def __repr__(self) -> str:
        return f"Match(index={self._index}, kind={self.kind!r}, text={self.text!r})"

    def direction_region(
        self,
        direction: str,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
    ) -> Region:
        until_arg = _unwrap_query(until) if until is not None else None
        if self._scope is not None:
            res = self._scope._inner.direction_from_index(
                direction,
                self._index,
                until=until_arg,
                size=size,
                cross_size=cross_size,
                include_source=include_source,
                include_endpoint=include_endpoint,
                offset=offset,
                overlap=self._scope_overlap,
            )
        else:
            res = self._page._inner.direction_from_index(
                direction,
                self._index,
                until=until_arg,
                size=size,
                cross_size=cross_size,
                include_source=include_source,
                include_endpoint=include_endpoint,
                offset=offset,
            )
        if res is None:
            raise InvalidArgumentError(f"matched element {self._index} has an invalid bbox")
        return Region(res, self._page)

    def below(self, **kwargs: Any) -> Region:
        return self.direction_region("below", **kwargs)

    def above(self, **kwargs: Any) -> Region:
        return self.direction_region("above", **kwargs)

    def left(self, **kwargs: Any) -> Region:
        return self.direction_region("left", **kwargs)

    def right(self, **kwargs: Any) -> Region:
        return self.direction_region("right", **kwargs)

    def _render_bbox(self, dpi: float) -> Tuple[float, float, float, float]:
        x0, top, x1, bottom = self.bbox
        if self.kind != "line" or not math.isfinite(dpi) or dpi <= 0:
            return (x0, top, x1, bottom)
        lw = self.linewidth if (self.linewidth is not None and math.isfinite(self.linewidth) and self.linewidth > 0) else 0.0
        pad = max(0.5 * lw, 0.5 * (72.0 / dpi))
        w = x1 - x0
        h = bottom - top
        if w == 0.0 and h == 0.0:
            return (x0 - pad, top - pad, x1 + pad, bottom + pad)
        if h <= 1.0 and w > h:
            return (x0, top - pad, x1, bottom + pad)
        if w <= 1.0 and h > w:
            return (x0 - pad, top, x1 + pad, bottom)
        return (x0 - pad, top - pad, x1 + pad, bottom + pad)

    def render(self, dpi: float = 144.0) -> Any:
        """Render this match's bounding box at *dpi* pixels per inch (requires a PDF-backed page)."""
        return self._page.render(dpi, area=self._render_bbox(float(dpi)))

    def render_png(self, dpi: float = 144.0) -> bytes:
        """Render this match's bounding box as PNG bytes at *dpi* pixels per inch."""
        return self._page.render_png(dpi, area=self._render_bbox(float(dpi)))


class Region:
    """Directional region view backed by Rust, supporting ``.expand()``, ``.find()``, and ``.find_all()``."""

    def __init__(self, inner: _core.Region, page: Page) -> None:
        self._inner = inner
        self._page = page

    @property
    def page(self) -> Page:
        return self._page

    @property
    def bbox(self) -> Tuple[float, float, float, float]:
        return self._inner.bbox

    @property
    def source_idx(self) -> Optional[int]:
        return self._inner.source_idx

    @property
    def endpoint_idx(self) -> Optional[int]:
        return self._inner.endpoint_idx

    def expand(
        self,
        *,
        top: float = 0.0,
        bottom: float = 0.0,
        left: float = 0.0,
        right: float = 0.0,
    ) -> Region:
        return Region(
            self._inner.expand(top=top, bottom=bottom, left=left, right=right),
            self._page,
        )

    def select_indices(self, query: QueryLike, *, overlap: str = "center") -> List[int]:
        return list(self._inner.select_indices(_unwrap_query(query), overlap=overlap))

    def find(self, query: QueryLike, *, overlap: str = "center") -> Optional[Match]:
        hits = self.select_indices(query, overlap=overlap)
        return Match(self._page, hits[0], scope=self, scope_overlap=overlap) if hits else None

    def find_all(self, query: QueryLike, *, overlap: str = "center") -> List[Match]:
        return [
            Match(self._page, i, scope=self, scope_overlap=overlap)
            for i in self.select_indices(query, overlap=overlap)
        ]

    def direction_from_index(
        self,
        direction: str,
        source_idx: int,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
        overlap: str = "center",
    ) -> Optional[Region]:
        until_arg = _unwrap_query(until) if until is not None else None
        res = self._inner.direction_from_index(
            direction,
            source_idx,
            until=until_arg,
            size=size,
            cross_size=cross_size,
            include_source=include_source,
            include_endpoint=include_endpoint,
            offset=offset,
            overlap=overlap,
        )
        return Region(res, self._page) if res is not None else None

    def render(self, dpi: float = 144.0) -> Any:
        """Render this region's bounding box at *dpi* pixels per inch (requires a PDF-backed page)."""
        return self._page.render(dpi, area=self.bbox)

    def render_png(self, dpi: float = 144.0) -> bytes:
        """Render this region's bounding box as PNG bytes at *dpi* pixels per inch."""
        return self._page.render_png(dpi, area=self.bbox)


class Page:
    """Stateful page holding positioned elements in Rust memory for repeated queries and directional regions.

    Pass explicit ``width`` and ``height`` whenever known; when omitted, bounds are inferred
    from the outermost element edges so open-ended ``.below()`` / ``.right()`` stops at the
    last element rather than the physical page edge.

    ``original`` is the page these elements were read from, when there is one.
    """

    def __init__(
        self,
        elements: Iterable[Dict[str, Any]],
        *,
        width: Optional[float] = None,
        height: Optional[float] = None,
        original: Any = None,
    ) -> None:
        self._inner = _core.Page(elements, width=width, height=height)
        self.original = original
        self._source_parts_cache: Optional[tuple] = None

    @classmethod
    def _from_core(cls, inner: Any, *, original: Any = None) -> Page:
        obj = cls.__new__(cls)
        obj._inner = inner
        obj.original = original
        obj._source_parts_cache = None
        return obj

    def _source_parts(self) -> Optional[tuple]:
        if not self._inner.has_pdf:
            return None
        if self._source_parts_cache is None:
            raw = self._inner.source_parts()
            if raw is None:
                return None
            self._source_parts_cache = _unpack_source_parts(raw)
        return self._source_parts_cache

    @property
    def width(self) -> float:
        return self._inner.width

    @property
    def height(self) -> float:
        return self._inner.height

    @property
    def bbox(self) -> Tuple[float, float, float, float]:
        parts = self._source_parts()
        if parts is not None:
            return parts[6]
        return (0.0, 0.0, self.width, self.height)

    @property
    def chars(self) -> Optional[Tuple[Char, ...]]:
        """Individual letters on a PDF-backed page, or ``None`` for element-only pages."""
        parts = self._source_parts()
        return None if parts is None else parts[0]

    @property
    def words(self) -> Optional[Tuple[Word, ...]]:
        """Single unjoined words on a PDF-backed page (for table finders such as ``madder``), or ``None``."""
        parts = self._source_parts()
        return None if parts is None else parts[1]

    @property
    def lines(self) -> Optional[Tuple[Line, ...]]:
        """Drawn lines on a PDF-backed page, or ``None`` for element-only pages."""
        parts = self._source_parts()
        return None if parts is None else parts[2]

    @property
    def rects(self) -> Optional[Tuple[Rect, ...]]:
        """Drawn rectangles on a PDF-backed page, or ``None`` for element-only pages."""
        parts = self._source_parts()
        return None if parts is None else parts[3]

    @property
    def pictures(self) -> Optional[Tuple[Picture, ...]]:
        """Visible picture positions on a PDF-backed page, or ``None`` for element-only pages."""
        parts = self._source_parts()
        return None if parts is None else parts[4]

    @property
    def links(self) -> Optional[Tuple[Link, ...]]:
        """Clickable web links on a PDF-backed page, or ``None`` for element-only pages."""
        parts = self._source_parts()
        return None if parts is None else parts[5]

    def render(
        self,
        dpi: float = 144.0,
        *,
        area: Optional[Union[Sequence[float], Dict[str, float]]] = None,
    ) -> Any:
        """Render the page (or *area*) at *dpi* pixels per inch.

        Returns a Pillow ``Image`` when Pillow is installed, or a typed ``memoryview`` of shape
        ``(height, width, channels)`` otherwise.
        """
        area_arg = None if area is None else (area if isinstance(area, dict) else list(area))
        data, width, height, mode = self._inner.render(float(dpi), area=area_arg)
        try:
            from PIL import Image
        except ImportError:
            return memoryview(data).cast("B", (height, width, len(mode)))
        return Image.frombytes(mode, (width, height), data)

    def render_png(
        self,
        dpi: float = 144.0,
        *,
        area: Optional[Union[Sequence[float], Dict[str, float]]] = None,
    ) -> bytes:
        """Render the page (or *area*) as PNG bytes at *dpi* pixels per inch."""
        area_arg = None if area is None else (area if isinstance(area, dict) else list(area))
        return bytes(self._inner.render_png(float(dpi), area=area_arg))

    @property
    def elements(self) -> List[Dict[str, Any]]:
        """Return a fresh list of canonical element snapshots from Rust memory."""
        return self._inner.all_elements()

    def __len__(self) -> int:
        return len(self._inner)

    def select_indices(self, query: QueryLike) -> List[int]:
        return list(self._inner.select_indices(_unwrap_query(query)))

    def select_in(
        self,
        bbox: Union[Sequence[float], Dict[str, float]],
        query: QueryLike,
        *,
        overlap: str = "center",
    ) -> List[int]:
        bbox_arg = bbox if isinstance(bbox, dict) else list(bbox)
        return list(self._inner.select_in(bbox_arg, _unwrap_query(query), overlap=overlap))

    def find(self, query: QueryLike) -> Optional[Match]:
        hits = self.select_indices(query)
        return Match(self, hits[0]) if hits else None

    def find_all(self, query: QueryLike) -> List[Match]:
        return [Match(self, i) for i in self.select_indices(query)]

    def direction_from_index(
        self,
        direction: str,
        source_idx: int,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
    ) -> Optional[Region]:
        until_arg = _unwrap_query(until) if until is not None else None
        res = self._inner.direction_from_index(
            direction,
            source_idx,
            until=until_arg,
            size=size,
            cross_size=cross_size,
            include_source=include_source,
            include_endpoint=include_endpoint,
            offset=offset,
        )
        return Region(res, self) if res is not None else None


from boxselect.adapters import from_madder, from_pdfplumber, from_pymupdf  # noqa: E402  (adapters needs Page)
from boxselect.pdf import (  # noqa: E402, A004
    Char,
    Document,
    Line,
    Link,
    Picture,
    Rect,
    Word,
    _unpack_source_parts,
    open,
)
