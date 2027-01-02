//! Native PDF opening via [`pageful`] (enabled with the `pdf` Cargo feature).
//!
//! Opens PDF paths or bytes into [`PdfDocument`] / [`Page`], joining adjacent words into phrases
//! with [`pageful::join_words`] for selector queries while keeping the underlying [`pageful::Page`]
//! (with single unjoined words, letters, lines, rects, and rendering support) attached so
//! downstream callers such as `madder` and `inkcue` can read single words or render crops directly.

use std::borrow::Cow;
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::color::parse_color;
use crate::error::Error;
use crate::geometry::{color_from_numeric_seq, BBox, Dir, Element, Kind, Value};
use crate::region::{Match, Page};

fn map_pageful_err(err: pageful::Error) -> Error {
    match err {
        pageful::Error::IndexOutOfRange(msg) => Error::IndexOutOfRange(msg),
        pageful::Error::InvalidArgument(msg) => Error::InvalidArgument(msg),
        pageful::Error::Pdf(err) => Error::Pdf(err.to_string()),
        pageful::Error::Io(err) => Error::Pdf(err.to_string()),
        pageful::Error::NoPdfSource => Error::Pdf("page has no PDF source to render".into()),
        other => Error::Pdf(other.to_string()),
    }
}

/// Convert a [`pageful::Color`] into an 8-bit sRGB triple when recognizable.
pub(crate) fn color_from_pageful(color: &pageful::Color) -> Option<[u8; 3]> {
    match color {
        pageful::Color::Gray(g) => color_from_numeric_seq(&[*g]),
        pageful::Color::Tuple(parts) => color_from_numeric_seq(parts),
        pageful::Color::Text(s) => parse_color(s).ok(),
    }
}

/// Map a [`pageful::Direction`] and word text to a canonical [`Dir`].
///
/// `Up` and `Down` are vertical; `Right` and `Left` are horizontal, with `Rtl` inferred
/// from right-to-left script characters in `text`.
pub fn word_direction(direction: pageful::Direction, text: &str) -> Dir {
    match direction {
        pageful::Direction::Up | pageful::Direction::Down => Dir::Vertical,
        pageful::Direction::Right | pageful::Direction::Left => {
            if pageful::rtl::contains_rtl(text) {
                Dir::Rtl
            } else {
                Dir::Ltr
            }
        }
    }
}

/// Options for opening a PDF with [`open`], [`open_bytes`], or [`PdfDocument`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenOptions {
    /// Password for an encrypted PDF (empty for unencrypted PDFs).
    pub password: String,
    /// Keep single unjoined words as `text` elements instead of joining adjacent words into phrases.
    pub words: bool,
}

impl OpenOptions {
    /// Build options with the given password and default phrase joining.
    pub fn with_password(password: impl Into<String>) -> Self {
        Self {
            password: password.into(),
            words: false,
        }
    }

    /// Build options selecting single words (`words = true`) or joined phrases (`words = false`).
    pub fn with_words(words: bool) -> Self {
        Self {
            password: String::new(),
            words,
        }
    }
}

/// Convert a [`pageful::Page`] into canonical `boxselect` [`Element`] values, choosing
/// between joined phrases (`single_words = false`) and single words (`single_words = true`).
pub fn pageful_to_elements(page: &pageful::Page, single_words: bool) -> Vec<Element> {
    let text_items: Cow<'_, [pageful::Word]> = if single_words {
        Cow::Borrowed(&page.words)
    } else {
        Cow::Owned(pageful::join_words(&page.words))
    };
    let mut elements = Vec::with_capacity(
        text_items.len()
            + page.rects.len()
            + page.lines.len()
            + page.pictures.len()
            + page.links.len(),
    );

    for w in text_items.iter() {
        let Ok(bbox) = BBox::new(w.x0, w.top, w.x1, w.bottom) else {
            continue;
        };
        let mut attrs = BTreeMap::new();
        attrs.insert("underline".to_string(), Value::Bool(w.underline));
        attrs.insert("strike".to_string(), Value::Bool(w.strike));
        attrs.insert("highlight".to_string(), Value::Bool(w.highlight));

        let dir = word_direction(w.direction, &w.text);
        elements.push(Element {
            kind: Kind::Text,
            bbox,
            text: Some(w.text.clone()),
            font: w.font.clone(),
            size: w.size,
            bold: w.bold,
            italic: w.italic,
            color: w.color.as_ref().and_then(color_from_pageful),
            stroke_color: None,
            filled: None,
            stroked: None,
            linewidth: None,
            source: Some(if w.is_ocr { "ocr" } else { "native" }.to_string()),
            direction: Some(dir),
            confidence: None,
            attrs,
        });
    }

    for r in &page.rects {
        let Ok(bbox) = BBox::new(r.x0, r.top, r.x1, r.bottom) else {
            continue;
        };
        elements.push(Element {
            kind: Kind::Rect,
            bbox,
            text: None,
            font: None,
            size: None,
            bold: None,
            italic: None,
            color: if r.filled {
                r.fill_color.as_ref().and_then(color_from_pageful)
            } else {
                None
            },
            stroke_color: if r.stroked {
                r.stroke_color.as_ref().and_then(color_from_pageful)
            } else {
                None
            },
            filled: Some(r.filled),
            stroked: Some(r.stroked),
            linewidth: Some(r.linewidth),
            source: None,
            direction: None,
            confidence: None,
            attrs: BTreeMap::new(),
        });
    }

    for l in &page.lines {
        let Ok(bbox) = BBox::new(l.x0, l.top, l.x1, l.bottom) else {
            continue;
        };
        elements.push(Element {
            kind: Kind::Line,
            bbox,
            text: None,
            font: None,
            size: None,
            bold: None,
            italic: None,
            color: None,
            stroke_color: if l.stroked {
                l.stroke_color.as_ref().and_then(color_from_pageful)
            } else {
                None
            },
            filled: None,
            stroked: Some(l.stroked),
            linewidth: Some(l.linewidth),
            source: (!l.source.is_empty()).then(|| l.source.clone()),
            direction: None,
            confidence: None,
            attrs: BTreeMap::new(),
        });
    }

    for pic in &page.pictures {
        let Ok(bbox) = BBox::new(pic.x0, pic.top, pic.x1, pic.bottom) else {
            continue;
        };
        elements.push(Element::new(Kind::Image, bbox));
    }

    for link in &page.links {
        let Ok(bbox) = BBox::new(link.x0, link.top, link.x1, link.bottom) else {
            continue;
        };
        let mut el = Element::new(Kind::Custom("link".to_string()), bbox);
        el.attrs
            .insert("url".to_string(), Value::String(link.url.clone()));
        elements.push(el);
    }

    elements
}

/// Build a [`Page`] from a [`pageful::Page`], choosing between joined phrases
/// (`single_words = false`) and single words (`single_words = true`) as `text` elements
/// while retaining the underlying [`pageful::Page`] (single words, letters, lines, rects,
/// and rendering handle).
pub fn page_from_pageful(page: pageful::Page, single_words: bool) -> Result<Page, Error> {
    let elements = pageful_to_elements(&page, single_words);
    let width = page.bbox.x1.max(0.0);
    let height = page.bbox.bottom.max(0.0);
    let mut out = Page::new(elements, Some(width), Some(height))?;
    out.source = Some(Arc::new(page));
    Ok(out)
}

/// An open PDF document backed by [`pageful::Document`].
#[derive(Clone)]
pub struct PdfDocument {
    doc: Arc<pageful::Document>,
    single_words: bool,
    pages_loaded: Arc<AtomicUsize>,
}

impl PdfDocument {
    /// Wrap an already-opened [`pageful::Document`] with the given word-splitting mode.
    pub fn from_pageful(doc: pageful::Document, single_words: bool) -> Self {
        Self {
            doc: Arc::new(doc),
            single_words,
            pages_loaded: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Open a PDF from shared bytes in memory without copying them.
    pub fn from_shared<T: AsRef<[u8]> + Send + Sync + 'static>(
        bytes: Arc<T>,
        options: &OpenOptions,
    ) -> Result<Self, Error> {
        let doc = pageful::Document::from_shared_with_password(bytes, &options.password)
            .map_err(map_pageful_err)?;
        Ok(Self {
            doc: Arc::new(doc),
            single_words: options.words,
            pages_loaded: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Open a PDF from bytes in memory (works on native and `wasm32`).
    pub fn from_bytes<'a>(
        bytes: impl Into<Cow<'a, [u8]>>,
        options: &OpenOptions,
    ) -> Result<Self, Error> {
        let doc = pageful::Document::from_bytes_with_password(bytes, &options.password)
            .map_err(map_pageful_err)?;
        Ok(Self {
            doc: Arc::new(doc),
            single_words: options.words,
            pages_loaded: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Open a PDF from a filesystem path (native targets only).
    ///
    /// The file is memory-mapped rather than copied into memory, so it must remain unchanged
    /// and must not be truncated on disk while this `PdfDocument` or any [`Page`] read from it
    /// is still alive. Use [`PdfDocument::from_bytes`] if the file may change on disk.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: impl AsRef<Path>, options: &OpenOptions) -> Result<Self, Error> {
        let doc = pageful::Document::open_with_password(path, &options.password)
            .map_err(map_pageful_err)?;
        Ok(Self {
            doc: Arc::new(doc),
            single_words: options.words,
            pages_loaded: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Number of pages in this document.
    pub fn page_count(&self) -> usize {
        self.doc.page_count()
    }

    /// Number of page loads performed through this document handle (for laziness verification).
    #[doc(hidden)]
    pub fn pages_loaded_count(&self) -> usize {
        self.pages_loaded.load(Ordering::Relaxed)
    }

    /// Read page *index* (0-based) as a [`Page`] with single words and rendering attached.
    pub fn page(&self, index: usize) -> Result<Page, Error> {
        let pf_page = self.doc.page(index).map_err(map_pageful_err)?;
        self.pages_loaded.fetch_add(1, Ordering::Relaxed);
        let mut page = page_from_pageful(pf_page, self.single_words)?;
        page.page_index = Some(index);
        Ok(page)
    }

    /// Iterate over every page in this document in order.
    pub fn pages(&self) -> impl Iterator<Item = Result<Page, Error>> + '_ {
        (0..self.page_count()).map(move |i| self.page(i))
    }

    /// Render page *index* (0-based) at *dpi* pixels per inch into an RGBA [`pageful::ImageBuf`].
    pub fn render_page(&self, index: usize, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        self.doc.render_page(index, dpi).map_err(map_pageful_err)
    }

    /// Return a lazy multi-page [`Flow`](crate::Flow) covering page indices `start..end` (clamped to page count).
    pub fn pages_range(&self, start: usize, end: usize) -> crate::flow::Flow {
        crate::flow::Flow::from_pdf_range(self.clone(), start, end)
    }

    /// Trim uniform margins off every page lazily, returning a [`Flow`](crate::Flow).
    pub fn margins(
        &self,
        top: f64,
        bottom: f64,
        left: f64,
        right: f64,
    ) -> Result<crate::flow::Flow, Error> {
        crate::flow::Flow::from_pdf(self.clone()).margins(top, bottom, left, right)
    }

    /// Crop every page lazily to *bbox*, returning a [`Flow`](crate::Flow).
    pub fn crop(&self, bbox: BBox) -> crate::flow::Flow {
        crate::flow::Flow::from_pdf(self.clone()).crop(bbox)
    }

    /// Split every page lazily into columns in left-to-right reading order, returning a [`Flow`](crate::Flow).
    pub fn columns(
        &self,
        spec: impl Into<crate::flow::Columns>,
        gutter: f64,
    ) -> Result<crate::flow::Flow, Error> {
        crate::flow::Flow::from_pdf(self.clone()).columns(spec, gutter)
    }

    /// Partition this document into logical sections starting at every match of `start`.
    pub fn sections(
        &self,
        start: &crate::ast::Selector,
        opts: &crate::flow::SectionOptions,
    ) -> Result<Vec<crate::flow::Flow>, Error> {
        crate::flow::Flow::from_pdf(self.clone()).sections(start, opts)
    }

    /// Find the first matching element across all pages, loading pages lazily until found.
    ///
    /// Note: selectors containing whole-flow aggregates such as `[size=max()]` must inspect
    /// every page even when the winning match is on page 0.
    pub fn find(
        &self,
        selector: &crate::ast::Selector,
    ) -> Result<Option<crate::flow::FlowMatch>, Error> {
        crate::flow::Flow::from_pdf(self.clone()).find(selector)
    }

    /// Find all matching elements across all pages in reading order.
    pub fn find_all(
        &self,
        selector: &crate::ast::Selector,
    ) -> Result<Vec<crate::flow::FlowMatch>, Error> {
        crate::flow::Flow::from_pdf(self.clone()).find_all(selector)
    }

    /// Materialize every page as a [`FlowPart`](crate::FlowPart).
    pub fn parts(&self) -> Result<Vec<crate::flow::FlowPart>, Error> {
        crate::flow::Flow::from_pdf(self.clone()).parts()
    }

    /// Stack all pages vertically into a single virtual [`StackedPage`](crate::StackedPage).
    pub fn stack(&self) -> Result<crate::flow::StackedPage, Error> {
        crate::flow::Flow::from_pdf(self.clone()).stack()
    }
}

/// Open a PDF from a filesystem path (native targets only).
///
/// The file is memory-mapped rather than copied into memory, so it must remain unchanged
/// and must not be truncated on disk while the returned [`PdfDocument`] or any [`Page`]
/// read from it is still alive. Use [`open_bytes`] if the file may change on disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn open(path: impl AsRef<Path>, options: &OpenOptions) -> Result<PdfDocument, Error> {
    PdfDocument::open(path, options)
}

/// Open a PDF from bytes in memory.
pub fn open_bytes<'a>(
    bytes: impl Into<Cow<'a, [u8]>>,
    options: &OpenOptions,
) -> Result<PdfDocument, Error> {
    PdfDocument::from_bytes(bytes, options)
}

impl Page {
    /// Underlying [`pageful::Page`] (with single unjoined words, letters, lines, rects, and
    /// PDF rendering handle) when this page was opened from a PDF.
    pub fn source_page(&self) -> Option<&pageful::Page> {
        self.source.as_deref()
    }

    /// Single unjoined [`pageful::Word`] values when this page was opened from a PDF.
    pub fn words(&self) -> Option<&[pageful::Word]> {
        self.source.as_deref().map(|p| p.words.as_slice())
    }

    /// Clickable web links on this page when opened from a PDF.
    pub fn links(&self) -> Option<&[pageful::Link]> {
        self.source.as_deref().map(|p| p.links.as_slice())
    }

    /// Visible picture positions on this page when opened from a PDF.
    pub fn pictures(&self) -> Option<&[pageful::Picture]> {
        self.source.as_deref().map(|p| p.pictures.as_slice())
    }

    /// Render the full page to RGBA pixels at *dpi* pixels per inch.
    pub fn render(&self, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        let Some(src) = self.source.as_deref() else {
            return Err(Error::Pdf("page has no PDF source to render".into()));
        };
        src.render(dpi).map_err(map_pageful_err)
    }

    /// Render the part of the page inside *area* to RGBA pixels at *dpi* pixels per inch.
    pub fn render_area(&self, area: BBox, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        let Some(src) = self.source.as_deref() else {
            return Err(Error::Pdf("page has no PDF source to render".into()));
        };
        let pf_box = pageful::BBox::new(area.x0, area.top, area.x1, area.bottom);
        src.render_area(pf_box, dpi).map_err(map_pageful_err)
    }

    /// Render the element at *index* to RGBA pixels at *dpi* pixels per inch.
    ///
    /// For line elements, expands the drawing area by half the stroke width on both sides
    /// (with at least one pixel of thickness at *dpi*) without changing [`Element::bbox`].
    pub fn render_element(&self, index: usize, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        let el = self.elements.get(index).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "element index {index} out of range (page has {} elements)",
                self.elements.len()
            ))
        })?;
        let area = match_render_bbox(el, dpi)?;
        self.render_area(area, dpi)
    }
}

/// Compute the drawing area for a matched element, expanding zero-thickness or thin line matches
/// by half their stroke width on each side (at least one pixel of thickness at *dpi*) while
/// leaving the selector bbox unchanged.
pub(crate) fn match_render_bbox(el: &Element, dpi: f32) -> Result<BBox, Error> {
    if !dpi.is_finite() || dpi <= 0.0 {
        return Err(Error::Pdf(format!("the page cannot be drawn at {dpi} dpi")));
    }
    let b = el.bbox;
    if el.kind != Kind::Line {
        return Ok(b);
    }
    let lw = el
        .linewidth
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let min_half = 0.5 * (72.0 / f64::from(dpi));
    let pad = (0.5 * lw).max(min_half);
    let w = b.width();
    let h = b.height();
    let (x0, top, x1, bottom) = if w == 0.0 && h == 0.0 {
        (b.x0 - pad, b.top - pad, b.x1 + pad, b.bottom + pad)
    } else if h <= 1.0 && w > h {
        (b.x0, b.top - pad, b.x1, b.bottom + pad)
    } else if w <= 1.0 && h > w {
        (b.x0 - pad, b.top, b.x1 + pad, b.bottom)
    } else {
        (b.x0 - pad, b.top - pad, b.x1 + pad, b.bottom + pad)
    };
    BBox::new(x0, top, x1, bottom)
}

impl Match<'_> {
    /// Render this match's bounding box at *dpi* pixels per inch (requires a PDF-backed page).
    ///
    /// For line matches, expands the drawing area by half the stroke width on both sides
    /// (with at least one pixel of thickness at *dpi*) without changing [`Element::bbox`].
    pub fn render(&self, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        self.page.render_element(self.index(), dpi)
    }
}
