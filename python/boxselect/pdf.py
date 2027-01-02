"""Open a PDF directly with boxselect's built-in pageful reader."""

from __future__ import annotations

import dataclasses
import errno
import os
from typing import Any, BinaryIO, Iterator, Optional, Tuple, Union

from boxselect import _core

dataclass = dataclasses.dataclass
BBox = Tuple[float, float, float, float]


@dataclass(frozen=True, slots=True)
class Char:
    """A single letter on a PDF page, measured from top-left in points."""

    x0: float
    top: float
    x1: float
    bottom: float
    text: str

    @property
    def kind(self) -> str:
        return "char"

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.bottom - self.top

    @property
    def bbox(self) -> BBox:
        return (self.x0, self.top, self.x1, self.bottom)


@dataclass(frozen=True, slots=True)
class Word:
    """A single unjoined word on a PDF page (kept intact for downstream consumers like madder)."""

    x0: float
    top: float
    x1: float
    bottom: float
    text: str
    chars: Tuple[Char, ...] = ()
    font: Optional[str] = None
    size: Optional[float] = None
    bold: Optional[bool] = None
    italic: Optional[bool] = None
    color: Any = None
    is_ocr: bool = False
    split_left: bool = False
    direction: Optional[str] = None
    underline: bool = False
    strike: bool = False
    highlight: bool = False

    @property
    def kind(self) -> str:
        return "text"

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.bottom - self.top

    @property
    def bbox(self) -> BBox:
        return (self.x0, self.top, self.x1, self.bottom)

    @property
    def source(self) -> str:
        return "ocr" if self.is_ocr else "native"


@dataclass(frozen=True, slots=True)
class Line:
    """A drawn line segment on a PDF page."""

    x0: float
    top: float
    x1: float
    bottom: float
    linewidth: float = 1.0
    stroked: bool = True
    stroke_color: Any = None
    source: str = "line"

    @property
    def kind(self) -> str:
        return "line"

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.bottom - self.top

    @property
    def bbox(self) -> BBox:
        return (self.x0, self.top, self.x1, self.bottom)


@dataclass(frozen=True, slots=True)
class Rect:
    """A drawn rectangle on a PDF page."""

    x0: float
    top: float
    x1: float
    bottom: float
    linewidth: float = 0.0
    stroked: bool = False
    filled: bool = False
    stroke_color: Any = None
    fill_color: Any = None

    @property
    def kind(self) -> str:
        return "rect"

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.bottom - self.top

    @property
    def bbox(self) -> BBox:
        return (self.x0, self.top, self.x1, self.bottom)


@dataclass(frozen=True, slots=True)
class Picture:
    """Where a visible picture shows on a PDF page."""

    x0: float
    top: float
    x1: float
    bottom: float

    @property
    def kind(self) -> str:
        return "image"

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.bottom - self.top

    @property
    def bbox(self) -> BBox:
        return (self.x0, self.top, self.x1, self.bottom)


@dataclass(frozen=True, slots=True)
class Link:
    """A clickable web link area on a PDF page."""

    x0: float
    top: float
    x1: float
    bottom: float
    url: str

    @property
    def kind(self) -> str:
        return "link"

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.bottom - self.top

    @property
    def bbox(self) -> BBox:
        return (self.x0, self.top, self.x1, self.bottom)


def _unpack_source_parts(
    parts: tuple,
) -> Tuple[
    Tuple[Char, ...],
    Tuple[Word, ...],
    Tuple[Line, ...],
    Tuple[Rect, ...],
    Tuple[Picture, ...],
    Tuple[Link, ...],
    BBox,
]:
    raw_chars, page_char_ids, raw_words, raw_lines, raw_rects, raw_pictures, raw_links, bbox = parts
    letters = [Char(*c) for c in raw_chars]
    chars = tuple(letters[i] for i in page_char_ids)
    words = tuple(
        Word(
            *box,
            chars=tuple(letters[i] for i in char_ids),
            font=font,
            size=size,
            bold=bold,
            italic=italic,
            color=color,
            is_ocr=is_ocr,
            split_left=split_left,
            direction=direction,
            underline=underline,
            strike=strike,
            highlight=highlight,
        )
        for box, char_ids, (
            font,
            size,
            bold,
            italic,
            color,
            is_ocr,
            split_left,
            direction,
            underline,
            strike,
            highlight,
        ) in raw_words
    )
    lines = tuple(Line(*line) for line in raw_lines)
    rects = tuple(
        Rect(
            *box,
            linewidth=linewidth,
            stroked=stroked,
            filled=filled,
            stroke_color=stroke,
            fill_color=fill,
        )
        for box, linewidth, stroked, filled, (stroke, fill) in raw_rects
    )
    pictures = tuple(Picture(*box) for box in raw_pictures)
    links = tuple(Link(*box, url) for box, url in raw_links)
    return chars, words, lines, rects, pictures, links, bbox


class Document:
    """A PDF opened with :func:`boxselect.open`.

    Supports ``len(pdf)``, ``pdf[0]``, ``pdf[-1]``, ``pdf.page(0)``, ``for page in pdf``,
    and context-manager use (``with boxselect.open(...) as pdf:``).

    Calling :meth:`close` or leaving the ``with`` block releases this document's handle
    (and its memory mapping when opened by path). Any :class:`Page`, :class:`Match`, or
    :class:`Region` kept after exit still holds a reference to the underlying mapping
    until those objects are dropped.
    """

    def __init__(self, doc: Any) -> None:
        self._doc: Any = doc

    def _require_open(self) -> Any:
        if self._doc is None:
            raise ValueError("PDF document is closed")
        return self._doc

    def close(self) -> None:
        """Release the underlying PDF document handle (idempotent).

        Any retained :class:`Page`, :class:`Match`, or :class:`Region` objects from this
        document still hold the underlying file mapping until they are dropped.
        """
        self._doc = None

    def __len__(self) -> int:
        return len(self._require_open())

    def __getitem__(self, index: Union[int, slice]) -> Any:
        if isinstance(index, slice):
            from boxselect import Flow

            doc = self._require_open()
            count = len(doc)
            start, stop, step = index.indices(count)
            if step == 1:
                return Flow._from_core(doc.pages_range(start, stop))
            indices = range(start, stop, step)
            parts = [doc.pages_range(i, i + 1) for i in indices]
            return Flow._from_core(_core.Flow.from_items(parts))
        return self.page(index)

    def pages(self, start: int = 0, end: Optional[int] = None) -> Any:
        """Return a lazy :class:`boxselect.Flow` covering pages ``start..end``."""
        from boxselect import Flow

        doc = self._require_open()
        count = len(doc)
        s = max(0, count + start) if start < 0 else min(start, count)
        if end is None:
            e = count
        else:
            e = max(0, count + end) if end < 0 else min(end, count)
        return Flow._from_core(doc.pages_range(s, e))

    def margins(
        self,
        *,
        top: float = 0.0,
        bottom: float = 0.0,
        left: float = 0.0,
        right: float = 0.0,
    ) -> Any:
        """Return a lazy :class:`boxselect.Flow` with uniform margins trimmed off every page."""
        from boxselect import Flow

        return Flow._from_core(
            self._require_open().margins(top=top, bottom=bottom, left=left, right=right)
        )

    def crop(self, bbox: Any) -> Any:
        """Return a lazy :class:`boxselect.Flow` cropping every page to *bbox*."""
        from boxselect import Flow

        bbox_arg = bbox if isinstance(bbox, dict) else list(bbox)
        return Flow._from_core(self._require_open().crop(bbox_arg))

    def columns(self, spec: Any, *, gutter: float = 0.0) -> Any:
        """Return a lazy :class:`boxselect.Flow` splitting every page into columns."""
        from boxselect import Flow

        spec_arg = spec if isinstance(spec, (int, bool)) else list(spec)
        return Flow._from_core(self._require_open().columns(spec_arg, gutter=float(gutter)))

    def sections(
        self,
        start: Any,
        end: Any = None,
        *,
        include_start: bool = True,
        include_end: bool = False,
        overlap: str = "center",
    ) -> Any:
        """Partition this document into logical sections starting at every match of *start*."""
        from boxselect import Flow, _unwrap_query

        end_arg = _unwrap_query(end) if end is not None else None
        return [
            Flow._from_core(s)
            for s in self._require_open().sections(
                _unwrap_query(start),
                end=end_arg,
                include_start=include_start,
                include_end=include_end,
                overlap=overlap,
            )
        ]

    def find(self, query: Any, *, overlap: str = "center") -> Any:
        """Find the first matching element across all pages, loading pages lazily until found."""
        from boxselect import FlowMatch, _unwrap_query

        hit = self._require_open().find(_unwrap_query(query), overlap=overlap)
        return FlowMatch(hit) if hit is not None else None

    def find_all(self, query: Any, *, overlap: str = "center") -> Any:
        """Find all matching elements across all pages in reading order."""
        from boxselect import FlowMatch, _unwrap_query

        return [FlowMatch(h) for h in self._require_open().find_all(_unwrap_query(query), overlap=overlap)]

    @property
    def parts(self) -> Any:
        """Materialize every page as a :class:`boxselect.Region`."""
        from boxselect import Page, Region

        return [Region(r, Page._from_core(p)) for p, r, _ in self._require_open().parts()]

    def stack(self) -> Any:
        """Stack all pages vertically into a virtual :class:`boxselect.StackedPage`."""
        from boxselect import StackedPage

        return StackedPage(self._require_open().stack())

    def locate(self, bbox: Any) -> Any:
        """Map a stacked-page bounding box back to physical :class:`boxselect.Region` part(s)."""
        return self.pages().locate(bbox)

    def __add__(self, other: Any) -> Any:
        from boxselect import Flow, Page, Region

        if not isinstance(other, (Flow, Page, Region, Document)):
            return NotImplemented
        return Flow([self, other])

    def __iter__(self) -> Iterator[Any]:
        return (self.page(i) for i in range(len(self)))

    def __enter__(self) -> Document:
        self._require_open()
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def page(self, index: int) -> Any:
        """Return page *index* (0-based; negative indices count from the end) as a :class:`boxselect.Page`."""
        from boxselect import Page

        doc = self._require_open()
        count = len(doc)
        if not -count <= index < count:
            raise IndexError(f"no page {index}: the PDF has {count} pages")
        inner = doc.page(index % count)
        return Page._from_core(inner)

    def __repr__(self) -> str:
        if self._doc is None:
            return "<boxselect.Document (closed)>"
        n = len(self._doc)
        return f"<boxselect.Document with {n} page{'' if n == 1 else 's'}>"


def open(  # noqa: A001
    source: Union[str, "os.PathLike[str]", bytes, bytearray, memoryview, BinaryIO],
    *,
    password: str = "",
    words: bool = False,
) -> Document:
    """Open a PDF from a file path, bytes, or an open binary file / ``BytesIO`` using
    boxselect's built-in PDF reader.

    Pass ``password`` to open an encrypted PDF. By default, adjacent words on a line are
    joined into phrases for selector queries (while single words stay available on
    ``page.words``); pass ``words=True`` to keep single words as the ``text`` elements too.

    A file opened by path is memory-mapped rather than copied into RAM, so the file on disk
    must remain unchanged while the document or any retained :class:`Page`, :class:`Match`,
    or :class:`Region` from it is still in use. Calling ``doc.close()`` or exiting a
    ``with`` block releases the document handle; retained pages, matches, and regions still
    hold the mapping until dropped. Open bytes or a binary file-like object instead if you
    plan to overwrite the file while keeping pages open.
    """
    single_words = bool(words)
    if hasattr(source, "read") and not isinstance(source, os.PathLike):
        data = source.read()
        if isinstance(data, (bytes, bytearray)):
            return Document(_core.open_pdf(data, password, single_words))
        if isinstance(data, memoryview):
            return Document(_core.open_pdf(bytes(data), password, single_words))
        raise TypeError(
            f"expected a binary file-like object returning bytes, got {type(data).__name__!r} "
            "(open the file in binary mode, e.g. 'rb')"
        )
    if isinstance(source, (bytes, bytearray)):
        return Document(_core.open_pdf(source, password, single_words))
    if isinstance(source, memoryview):
        return Document(_core.open_pdf(bytes(source), password, single_words))
    path = os.fspath(source)
    if os.path.isdir(path):
        raise IsADirectoryError(errno.EISDIR, os.strerror(errno.EISDIR), path)
    return Document(_core.open_pdf_file(path, password, single_words))
