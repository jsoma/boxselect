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
    "Flow",
    "FlowMatch",
    "Line",
    "Link",
    "Picture",
    "Rect",
    "Region",
    "StackedPage",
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

    def render(self, dpi: float = 144.0) -> Any:
        """Render this match's bounding box at *dpi* pixels per inch (requires a PDF-backed page)."""
        return self._page._render_element(self._index, float(dpi))

    def render_png(self, dpi: float = 144.0) -> bytes:
        """Render this match's bounding box as PNG bytes at *dpi* pixels per inch."""
        return self._page._render_element_png(self._index, float(dpi))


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

    def columns(
        self,
        spec: Union[int, Sequence[float]],
        *,
        gutter: float = 0.0,
    ) -> Flow:
        """Split this region into columns in left-to-right reading order."""
        return Flow([self]).columns(spec, gutter=gutter)

    def sections(
        self,
        start: QueryLike,
        end: Optional[QueryLike] = None,
        *,
        include_start: bool = True,
        include_end: bool = False,
        overlap: str = "center",
    ) -> List[Flow]:
        """Partition this region into logical sections starting at every match of *start*."""
        return Flow([self]).sections(
            start,
            end=end,
            include_start=include_start,
            include_end=include_end,
            overlap=overlap,
        )

    def __add__(self, other: Any) -> Flow:
        if not isinstance(other, (Flow, Page, Region, Document)):
            return NotImplemented
        return Flow([self, other])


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
    def page_index(self) -> Optional[int]:
        return self._inner.page_index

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

    @staticmethod
    def _wrap_rendered(data: bytes, width: int, height: int, mode: str) -> Any:
        try:
            from PIL import Image
        except ImportError:
            return memoryview(data).cast("B", (height, width, len(mode)))
        return Image.frombytes(mode, (width, height), data)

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
        return self._wrap_rendered(data, width, height, mode)

    def render_png(
        self,
        dpi: float = 144.0,
        *,
        area: Optional[Union[Sequence[float], Dict[str, float]]] = None,
    ) -> bytes:
        """Render the page (or *area*) as PNG bytes at *dpi* pixels per inch."""
        area_arg = None if area is None else (area if isinstance(area, dict) else list(area))
        return bytes(self._inner.render_png(float(dpi), area=area_arg))

    def _render_element(self, index: int, dpi: float) -> Any:
        data, width, height, mode = self._inner.render_element(index, dpi)
        return self._wrap_rendered(data, width, height, mode)

    def _render_element_png(self, index: int, dpi: float) -> bytes:
        return bytes(self._inner.render_element_png(index, dpi))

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

    def columns(
        self,
        spec: Union[int, Sequence[float]],
        *,
        gutter: float = 0.0,
    ) -> Flow:
        """Split this page into columns in left-to-right reading order."""
        return Flow([self]).columns(spec, gutter=gutter)

    def sections(
        self,
        start: QueryLike,
        end: Optional[QueryLike] = None,
        *,
        include_start: bool = True,
        include_end: bool = False,
        overlap: str = "center",
    ) -> List[Flow]:
        """Partition this page into logical sections starting at every match of *start*."""
        return Flow([self]).sections(
            start,
            end=end,
            include_start=include_start,
            include_end=include_end,
            overlap=overlap,
        )

    def __add__(self, other: Any) -> Flow:
        if not isinstance(other, (Flow, Page, Region, Document)):
            return NotImplemented
        return Flow([self, other])


def _unwrap_flow_item(item: Any) -> Any:
    if isinstance(item, Flow):
        return item._inner
    if isinstance(item, Page):
        return item._inner
    if isinstance(item, Region):
        return item._inner
    if isinstance(item, Document):
        return item._require_open()
    raise TypeError(
        f"Flow items must be Page, Region, Flow, or Document objects, got {type(item).__name__!r}"
    )


class FlowMatch:
    """Navigable match returned by ``Flow.find()`` / ``Document.find()``, pinned to its physical page."""

    def __init__(self, inner: Any) -> None:
        self._inner = inner
        self._page = Page._from_core(inner.page)
        self._index: int = int(inner.index)
        self._page_index: Optional[int] = inner.page_index
        self._segment_index: int = int(inner.segment_index)

    @property
    def page(self) -> Page:
        return self._page

    @property
    def page_index(self) -> Optional[int]:
        return self._page_index

    @property
    def segment_index(self) -> int:
        return self._segment_index

    @property
    def index(self) -> int:
        return self._index

    @cached_property
    def _snapshot(self) -> Dict[str, Any]:
        return self._inner.element_dict()

    @property
    def element(self) -> Dict[str, Any]:
        snap = dict(self._snapshot)
        snap["attrs"] = dict(snap["attrs"])
        return snap

    @property
    def kind(self) -> str:
        return self._snapshot["kind"]

    @property
    def bbox(self) -> Tuple[float, float, float, float]:
        return tuple(self._snapshot["bbox"])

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
    ) -> Union[Flow, Region]:
        d = direction.strip().lower()
        kwargs: Dict[str, Any] = dict(
            until=until,
            size=size,
            cross_size=cross_size,
            include_source=include_source,
            include_endpoint=include_endpoint,
            offset=offset,
        )
        if d == "below":
            return self.below(**kwargs)
        if d == "above":
            return self.above(**kwargs)
        if d == "left":
            return self.left(**kwargs)
        if d == "right":
            return self.right(**kwargs)
        raise InvalidArgumentError(
            f"invalid direction {direction!r}; expected 'below', 'above', 'left', or 'right'"
        )

    def below(
        self,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
    ) -> Flow:
        until_arg = _unwrap_query(until) if until is not None else None
        return Flow._from_core(
            self._inner.below(
                until=until_arg,
                size=size,
                cross_size=cross_size,
                include_source=include_source,
                include_endpoint=include_endpoint,
                offset=offset,
            )
        )

    def above(
        self,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
    ) -> Flow:
        until_arg = _unwrap_query(until) if until is not None else None
        return Flow._from_core(
            self._inner.above(
                until=until_arg,
                size=size,
                cross_size=cross_size,
                include_source=include_source,
                include_endpoint=include_endpoint,
                offset=offset,
            )
        )

    def left(
        self,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
    ) -> Region:
        until_arg = _unwrap_query(until) if until is not None else None
        return Region(
            self._inner.left(
                until=until_arg,
                size=size,
                cross_size=cross_size,
                include_source=include_source,
                include_endpoint=include_endpoint,
                offset=offset,
            ),
            self._page,
        )

    def right(
        self,
        *,
        until: Optional[QueryLike] = None,
        size: Optional[float] = None,
        cross_size: Optional[str] = None,
        include_source: bool = False,
        include_endpoint: bool = True,
        offset: float = 0.0,
    ) -> Region:
        until_arg = _unwrap_query(until) if until is not None else None
        return Region(
            self._inner.right(
                until=until_arg,
                size=size,
                cross_size=cross_size,
                include_source=include_source,
                include_endpoint=include_endpoint,
                offset=offset,
            ),
            self._page,
        )

    def render(self, dpi: float = 144.0) -> Any:
        """Render this match's bounding box at *dpi* pixels per inch."""
        data, width, height, mode = self._inner.render(float(dpi))
        return Page._wrap_rendered(data, width, height, mode)

    def render_png(self, dpi: float = 144.0) -> bytes:
        """Render this match's bounding box as PNG bytes at *dpi* pixels per inch."""
        return bytes(self._inner.render_png(float(dpi)))

    def __repr__(self) -> str:
        return (
            f"FlowMatch(page_index={self._page_index!r}, index={self._index}, "
            f"kind={self.kind!r}, text={self.text!r})"
        )


class StackedPage:
    """Virtual page formed by stacking every segment of a :class:`Flow` vertically.

    Duck-types a single :class:`Page` for ``madder.find_table(...)`` and ``inkcue.styles(...)``
    while :meth:`locate` maps any stacked box back to its physical page :class:`Region` part(s).
    """

    def __init__(self, inner: Any) -> None:
        self._inner = inner
        self.original: Any = None
        self._source_parts_cache: Optional[tuple] = None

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
        return tuple(self._inner.bbox)

    @property
    def chars(self) -> Optional[Tuple[Char, ...]]:
        parts = self._source_parts()
        return None if parts is None else parts[0]

    @property
    def words(self) -> Optional[Tuple[Word, ...]]:
        parts = self._source_parts()
        return None if parts is None else parts[1]

    @property
    def lines(self) -> Optional[Tuple[Line, ...]]:
        parts = self._source_parts()
        return None if parts is None else parts[2]

    @property
    def rects(self) -> Optional[Tuple[Rect, ...]]:
        parts = self._source_parts()
        return None if parts is None else parts[3]

    @property
    def pictures(self) -> Optional[Tuple[Picture, ...]]:
        parts = self._source_parts()
        return None if parts is None else parts[4]

    @property
    def links(self) -> Optional[Tuple[Link, ...]]:
        parts = self._source_parts()
        return None if parts is None else parts[5]

    @property
    def elements(self) -> List[Dict[str, Any]]:
        return self._inner.all_elements()

    def __len__(self) -> int:
        return len(self._inner)

    def select_indices(self, query: QueryLike) -> List[int]:
        return list(self._inner.select_indices(_unwrap_query(query)))

    def find(self, query: QueryLike) -> Optional[Match]:
        hits = self.select_indices(query)
        return Match(self, hits[0]) if hits else None  # type: ignore[arg-type]

    def find_all(self, query: QueryLike) -> List[Match]:
        return [Match(self, i) for i in self.select_indices(query)]  # type: ignore[arg-type]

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
        return Region(res, self) if res is not None else None  # type: ignore[arg-type]

    def render(
        self,
        dpi: float = 144.0,
        *,
        area: Optional[Union[Sequence[float], Dict[str, float]]] = None,
    ) -> Any:
        area_arg = None if area is None else (area if isinstance(area, dict) else list(area))
        data, width, height, mode = self._inner.render(float(dpi), area=area_arg)
        return Page._wrap_rendered(data, width, height, mode)

    def render_png(
        self,
        dpi: float = 144.0,
        *,
        area: Optional[Union[Sequence[float], Dict[str, float]]] = None,
    ) -> bytes:
        area_arg = None if area is None else (area if isinstance(area, dict) else list(area))
        return bytes(self._inner.render_png(float(dpi), area=area_arg))

    def _render_element(self, index: int, dpi: float) -> Any:
        data, width, height, mode = self._inner.render_element(index, dpi)
        return Page._wrap_rendered(data, width, height, mode)

    def _render_element_png(self, index: int, dpi: float) -> bytes:
        return bytes(self._inner.render_element_png(index, dpi))

    def locate(self, bbox: Union[Sequence[float], Dict[str, float]]) -> List[Region]:
        """Map *bbox* in stacked coordinates back to physical :class:`Region` part(s)."""
        bbox_arg = bbox if isinstance(bbox, dict) else list(bbox)
        return [Region(r, Page._from_core(p)) for p, r, _ in self._inner.locate(bbox_arg)]

    def __repr__(self) -> str:
        return f"StackedPage(width={self.width:.1f}, height={self.height:.1f}, elements={len(self)})"


class Flow:
    """Ordered sequence of page segments supporting cross-page queries, margins, and stacking."""

    def __init__(self, items: Iterable[Union[Page, Region, Flow, Document]] = ()) -> None:
        raw_items = [_unwrap_flow_item(item) for item in items]
        self._inner = _core.Flow.from_items(raw_items)

    @classmethod
    def _from_core(cls, inner: Any) -> Flow:
        obj = cls.__new__(cls)
        obj._inner = inner
        return obj

    def __len__(self) -> int:
        return len(self._inner)

    def __add__(self, other: Any) -> Flow:
        if not isinstance(other, (Flow, Page, Region, Document)):
            return NotImplemented
        other_flow = other if isinstance(other, Flow) else Flow([other])
        return Flow._from_core(self._inner.concat(other_flow._inner))

    def concat(self, other: Union[Flow, Region, Page, Document]) -> Flow:
        return self + other

    def margins(
        self,
        *,
        top: float = 0.0,
        bottom: float = 0.0,
        left: float = 0.0,
        right: float = 0.0,
    ) -> Flow:
        """Return a new :class:`Flow` with non-negative margins trimmed off every segment."""
        return Flow._from_core(self._inner.margins(top=top, bottom=bottom, left=left, right=right))

    def crop(self, bbox: Union[Sequence[float], Dict[str, float]]) -> Flow:
        """Return a new :class:`Flow` cropping every segment to *bbox*."""
        bbox_arg = bbox if isinstance(bbox, dict) else list(bbox)
        return Flow._from_core(self._inner.crop(bbox_arg))

    def columns(
        self,
        spec: Union[int, Sequence[float]],
        *,
        gutter: float = 0.0,
    ) -> Flow:
        """Split every segment lazily into columns in left-to-right reading order."""
        spec_arg = spec if isinstance(spec, (int, bool)) else list(spec)
        return Flow._from_core(self._inner.columns(spec_arg, gutter=float(gutter)))

    def sections(
        self,
        start: QueryLike,
        end: Optional[QueryLike] = None,
        *,
        include_start: bool = True,
        include_end: bool = False,
        overlap: str = "center",
    ) -> List[Flow]:
        """Partition this flow into logical sections starting at every match of *start*."""
        end_arg = _unwrap_query(end) if end is not None else None
        return [
            Flow._from_core(s)
            for s in self._inner.sections(
                _unwrap_query(start),
                end=end_arg,
                include_start=include_start,
                include_end=include_end,
                overlap=overlap,
            )
        ]

    @property
    def parts(self) -> List[Region]:
        """Materialize every segment as a :class:`Region` bound to its physical :class:`Page`."""
        return [Region(r, Page._from_core(p)) for p, r, _ in self._inner.parts()]

    def find(self, query: QueryLike, *, overlap: str = "center") -> Optional[FlowMatch]:
        """Find the first matching element across the flow in reading order.

        Selectors with whole-flow aggregates (such as ``text[size=max()]``) inspect every
        segment first; streaming-safe selectors stop at the first matching segment.
        """
        hit = self._inner.find(_unwrap_query(query), overlap=overlap)
        return FlowMatch(hit) if hit is not None else None

    def find_all(self, query: QueryLike, *, overlap: str = "center") -> List[FlowMatch]:
        """Find all matching elements across the flow in reading order."""
        return [FlowMatch(h) for h in self._inner.find_all(_unwrap_query(query), overlap=overlap)]

    def stack(self) -> StackedPage:
        """Stack every segment vertically into a virtual :class:`StackedPage`."""
        return StackedPage(self._inner.stack())

    def locate(self, bbox: Union[Sequence[float], Dict[str, float]]) -> List[Region]:
        """Map *bbox* in stacked coordinates back to physical :class:`Region` part(s)."""
        bbox_arg = bbox if isinstance(bbox, dict) else list(bbox)
        return [Region(r, Page._from_core(p)) for p, r, _ in self._inner.locate(bbox_arg)]

    def __repr__(self) -> str:
        return f"Flow(segments={len(self)})"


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
