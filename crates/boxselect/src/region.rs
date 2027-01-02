//! Generative directional region builder (`Page`, `Match`, and `Region`).
//!
//! - `Page::find` / `Page::find_all` (and `Region::find` / `Region::find_all`) return
//!   [`Match`] handles pinned to an exact element index and enclosing scope. Calling
//!   `Match::below`, `above`, `left`, or `right` generates a [`Region`] whose `bbox` is
//!   usable even when zero elements match inside, supporting `.expand(...)`, `.find(...)`,
//!   `.find_all(...)`, and `.select_indices(selector, overlap)`.
//! - Defaults: `include_source = false`, `include_endpoint = true`, `cross_size = Full` for
//!   `Below`/`Above`, `cross_size = Element` for `Left`/`Right`; missing `until` extends to
//!   the current scope/page edge.
//! - Primary-edge inclusivity and capping guards:
//!   - `start_inclusive = include_source`, distinguishing zero-height horizontal rules and
//!     zero-width vertical rules even at `offset = 0.0` across `Center`, `Full`, and `Partial`.
//!   - `end_inclusive = include_endpoint` ONLY when an `until` endpoint actually stops the region
//!     within any `size` cap; distant endpoints beyond `size` are ignored (`endpoint_idx = None`).
//!   - Child regions preserve inherited parent edge exclusivity on clamped edges so expanding a
//!     different edge (e.g. `expand(right=1)`) never reopens an excluded top edge.

use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;

use crate::ast::Selector;
use crate::error::Error;
use crate::eval::select_indices_in_scope_unchecked;
use crate::geometry::{BBox, Element, Kind, Overlap};

/// Cardinal direction for building a [`Region`] from an anchor element.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Direction {
    Below,
    Above,
    Left,
    Right,
}

impl FromStr for Direction {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "below" => Ok(Direction::Below),
            "above" => Ok(Direction::Above),
            "left" => Ok(Direction::Left),
            "right" => Ok(Direction::Right),
            other => Err(Error::InvalidArgument(format!(
                "invalid direction {other:?}; expected 'below', 'above', 'left', or 'right'"
            ))),
        }
    }
}

impl Direction {
    /// Default cross-axis extent matching `natural-pdf`:
    /// `"full"` for vertical (`below`/`above`), `"element"` for horizontal (`left`/`right`).
    pub fn default_cross_size(self) -> CrossSize {
        match self {
            Direction::Below | Direction::Above => CrossSize::Full,
            Direction::Left | Direction::Right => CrossSize::Element,
        }
    }
}

/// Cross-direction sizing mode for a directional [`Region`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum CrossSize {
    /// Span the full width (for `below`/`above`) or full height (for `left`/`right`) of the scope/page.
    Full,
    /// Match the source element's cross-axis span (`source.x0..source.x1` or `source.top..source.bottom`).
    Element,
}

impl FromStr for CrossSize {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" => Ok(CrossSize::Full),
            "element" => Ok(CrossSize::Element),
            other => Err(Error::InvalidArgument(format!(
                "invalid cross_size {other:?}; expected 'full' or 'element'"
            ))),
        }
    }
}

/// Options for constructing a directional [`Region`].
#[derive(Clone, Debug, PartialEq)]
pub struct RegionOptions {
    pub until: Option<Selector>,
    pub size: Option<f64>,
    pub cross_size: Option<CrossSize>,
    pub include_source: bool,
    pub include_endpoint: bool,
    pub offset: f64,
}

impl Default for RegionOptions {
    fn default() -> Self {
        Self {
            until: None,
            size: None,
            cross_size: None,
            include_source: false,
            include_endpoint: true,
            offset: 0.0,
        }
    }
}

/// Per-edge inclusivity flags for membership on a [`Region`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EdgeInclusivity {
    pub x0_inc: bool,
    pub x1_inc: bool,
    pub y0_inc: bool,
    pub y1_inc: bool,
}

impl EdgeInclusivity {
    /// Half-open default `[x0, x1) x [top, bottom)`.
    pub const HALF_OPEN: Self = Self {
        x0_inc: true,
        x1_inc: false,
        y0_inc: true,
        y1_inc: false,
    };

    /// Closed page bounds `[0, width] x [0, height]` for outermost page edges.
    pub const CLOSED: Self = Self {
        x0_inc: true,
        x1_inc: true,
        y0_inc: true,
        y1_inc: true,
    };
}

/// Generated directional region view on a [`Page`].
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub bbox: BBox,
    pub source_idx: Option<usize>,
    pub endpoint_idx: Option<usize>,
    pub edges: EdgeInclusivity,
    /// When constructed inside a parent scope without expanding past it, membership is intersected
    /// with these allowed indices. Shared via `Arc` so cloning bands/matches is O(1).
    parent_scope: Option<Arc<HashSet<usize>>>,
}

impl Region {
    /// Construct a custom rectangular band directly from a bounding box (e.g. a cell or crop).
    pub fn from_bbox(bbox: BBox) -> Self {
        Self {
            bbox,
            source_idx: None,
            endpoint_idx: None,
            edges: EdgeInclusivity::HALF_OPEN,
            parent_scope: None,
        }
    }

    pub(crate) fn from_bbox_with_edges(bbox: BBox, edges: EdgeInclusivity) -> Self {
        Self {
            bbox,
            source_idx: None,
            endpoint_idx: None,
            edges,
            parent_scope: None,
        }
    }

    pub(crate) fn empty_at(x: f64, y: f64) -> Self {
        Self {
            bbox: BBox {
                x0: x,
                top: y,
                x1: x,
                bottom: y,
            },
            source_idx: None,
            endpoint_idx: None,
            edges: EdgeInclusivity {
                x0_inc: false,
                x1_inc: false,
                y0_inc: false,
                y1_inc: false,
            },
            parent_scope: None,
        }
    }

    /// Return a new [`Region`] with its bounding box expanded (or shrunk with negative values)
    /// along each edge. Preserves edge inclusivity on unchanged edges so expanding `right`
    /// never reopens an excluded `top` edge (#27101).
    pub fn expand(&self, top: f64, bottom: f64, left: f64, right: f64) -> Result<Self, Error> {
        if !(top.is_finite() && bottom.is_finite() && left.is_finite() && right.is_finite()) {
            return Err(Error::InvalidArgument(
                "expand offsets must be finite numbers".into(),
            ));
        }
        let mut x0 = self.bbox.x0 - left;
        let mut x1 = self.bbox.x1 + right;
        let mut y0 = self.bbox.top - top;
        let mut y1 = self.bbox.bottom + bottom;
        let mut edges = self.edges;
        if x1 < x0 {
            let mid = 0.5 * (x0 + x1);
            x0 = mid;
            x1 = mid;
            edges.x0_inc = false;
            edges.x1_inc = false;
        } else {
            if left != 0.0 {
                edges.x0_inc = true;
            }
            if right != 0.0 {
                edges.x1_inc = false;
            }
        }
        if y1 < y0 {
            let mid = 0.5 * (y0 + y1);
            y0 = mid;
            y1 = mid;
            edges.y0_inc = false;
            edges.y1_inc = false;
        } else {
            if top != 0.0 {
                edges.y0_inc = true;
            }
            if bottom != 0.0 {
                edges.y1_inc = false;
            }
        }
        let grew = top > 0.0 || bottom > 0.0 || left > 0.0 || right > 0.0;
        Ok(Self {
            bbox: BBox::new(x0, y0, x1, y1)?,
            source_idx: self.source_idx,
            endpoint_idx: self.endpoint_idx,
            edges,
            parent_scope: if grew {
                None
            } else {
                self.parent_scope.clone()
            },
        })
    }

    /// Test whether `inner` belongs to this region under the given [`Overlap`] mode.
    ///
    /// Honors primary-edge inclusivity for zero-thickness horizontal/vertical rules
    /// sitting directly on a region boundary across `Center`, `Full`, and `Partial`.
    pub fn contains_bbox(&self, inner: BBox, overlap: Overlap) -> bool {
        if !self.bbox.is_valid() || !inner.is_valid() {
            return false;
        }
        // Reject genuinely empty intervals (zero width/height without both endpoints included)
        // before geometry checks so empty crops never act as crossing lines under Partial.
        if (self.bbox.x0 == self.bbox.x1 && !(self.edges.x0_inc && self.edges.x1_inc))
            || (self.bbox.top == self.bbox.bottom && !(self.edges.y0_inc && self.edges.y1_inc))
        {
            return false;
        }
        let is_hline = inner.top == inner.bottom && inner.x1 > inner.x0;
        let is_vline = inner.x0 == inner.x1 && inner.bottom > inner.top;

        match overlap {
            Overlap::Center => {
                let (cx, cy) = inner.center();
                let x_ok = (if self.edges.x0_inc {
                    cx >= self.bbox.x0
                } else {
                    cx > self.bbox.x0
                }) && (if self.edges.x1_inc {
                    cx <= self.bbox.x1
                } else {
                    cx < self.bbox.x1
                });
                let y_ok = (if self.edges.y0_inc {
                    cy >= self.bbox.top
                } else {
                    cy > self.bbox.top
                }) && (if self.edges.y1_inc {
                    cy <= self.bbox.bottom
                } else {
                    cy < self.bbox.bottom
                });
                x_ok && y_ok
            }
            Overlap::Full => {
                if !self.bbox.contains_full(inner) {
                    return false;
                }
                if is_hline {
                    if inner.top == self.bbox.top && !self.edges.y0_inc {
                        return false;
                    }
                    if inner.bottom == self.bbox.bottom && !self.edges.y1_inc {
                        return false;
                    }
                }
                if is_vline {
                    if inner.x0 == self.bbox.x0 && !self.edges.x0_inc {
                        return false;
                    }
                    if inner.x1 == self.bbox.x1 && !self.edges.x1_inc {
                        return false;
                    }
                }
                true
            }
            Overlap::Partial => {
                if self.bbox.overlaps_partial(inner) {
                    return true;
                }
                // Zero-thickness rule sitting flush on an explicitly INCLUDED boundary
                if is_hline {
                    let x_overlap = self.bbox.x0 < inner.x1 && inner.x0 < self.bbox.x1;
                    if x_overlap
                        && ((inner.top == self.bbox.top && self.edges.y0_inc)
                            || (inner.bottom == self.bbox.bottom && self.edges.y1_inc))
                    {
                        return true;
                    }
                }
                if is_vline {
                    let y_overlap = self.bbox.top < inner.bottom && inner.top < self.bbox.bottom;
                    if y_overlap
                        && ((inner.x0 == self.bbox.x0 && self.edges.x0_inc)
                            || (inner.x1 == self.bbox.x1 && self.edges.x1_inc))
                    {
                        return true;
                    }
                }
                false
            }
        }
    }

    /// Return the ordered element indices inside this band for `overlap`.
    pub fn member_indices(&self, elements: &[Element], overlap: Overlap) -> Vec<usize> {
        elements
            .iter()
            .enumerate()
            .filter(|(idx, el)| {
                if !el.bbox.is_valid() {
                    return false;
                }
                if let Some(ref allowed) = self.parent_scope {
                    if !allowed.contains(idx) {
                        return false;
                    }
                }
                self.contains_bbox(el.bbox, overlap)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Run `selector` scoped inside this region under `overlap`.
    pub fn select_indices(
        &self,
        elements: &[Element],
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Vec<usize>, Error> {
        let scope = self.member_indices(elements, overlap);
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        select_indices_in_scope_unchecked(selector, elements, &scope)
    }

    /// Chain a directional region starting from an explicit element index within this region's
    /// scope, using `Overlap::Center` to compute the enclosing membership.
    pub fn direction_from_index(
        &self,
        elements: &[Element],
        direction: Direction,
        source_idx: usize,
        opts: &RegionOptions,
    ) -> Result<Option<Region>, Error> {
        self.direction_from_index_with_overlap(
            elements,
            direction,
            source_idx,
            opts,
            Overlap::Center,
        )
    }

    /// Chain a directional region starting from an explicit element index within this region's
    /// scope, preserving the caller's [`Overlap`] membership policy.
    pub fn direction_from_index_with_overlap(
        &self,
        elements: &[Element],
        direction: Direction,
        source_idx: usize,
        opts: &RegionOptions,
        overlap: Overlap,
    ) -> Result<Option<Region>, Error> {
        if source_idx >= elements.len() {
            return Err(Error::InvalidArgument(format!(
                "source_idx {source_idx} out of range (page has {} elements)",
                elements.len()
            )));
        }
        if !elements[source_idx].bbox.is_valid() {
            return Ok(None);
        }
        let scope = self.member_indices(elements, overlap);
        let frame = ScopeFrame {
            bbox: self.bbox,
            edges: self.edges,
            parent_scope: Some(&scope),
        };
        build_region(elements, source_idx, direction, frame, opts)
    }

    /// Return the first matching element inside this region as a navigable [`Match`].
    pub fn find<'a>(
        &self,
        page: &'a Page,
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Option<Match<'a>>, Error> {
        let hits = self.select_indices(&page.elements, selector, overlap)?;
        Ok(hits.into_iter().next().map(|index| Match {
            page,
            scope: Some(self.clone()),
            scope_overlap: overlap,
            index,
        }))
    }

    /// Return all matching elements inside this region as navigable [`Match`] handles.
    pub fn find_all<'a>(
        &self,
        page: &'a Page,
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Vec<Match<'a>>, Error> {
        let hits = self.select_indices(&page.elements, selector, overlap)?;
        Ok(hits
            .into_iter()
            .map(|index| Match {
                page,
                scope: Some(self.clone()),
                scope_overlap: overlap,
                index,
            })
            .collect())
    }

    /// Split this region into columns in left-to-right reading order, returning a [`Flow`](crate::Flow).
    pub fn columns(
        &self,
        page: Arc<Page>,
        spec: impl Into<crate::flow::Columns>,
        gutter: f64,
    ) -> Result<crate::flow::Flow, Error> {
        let page_index = page.page_index();
        crate::flow::Flow::from_parts(vec![crate::flow::FlowPart {
            page,
            region: self.clone(),
            page_index,
        }])
        .columns(spec, gutter)
    }
}

/// A matched element bound to its [`Page`] (and optional enclosing [`Region`] scope)
/// so callers can inspect the match and move directionally from it.
#[derive(Clone, Debug)]
pub struct Match<'a> {
    pub(crate) page: &'a Page,
    scope: Option<Region>,
    scope_overlap: Overlap,
    index: usize,
}

impl<'a> Match<'a> {
    pub fn page(&self) -> &'a Page {
        self.page
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn element(&self) -> &'a Element {
        &self.page.elements[self.index]
    }

    pub fn bbox(&self) -> BBox {
        self.page.elements[self.index].bbox
    }

    pub fn direction(&self, dir: Direction, opts: &RegionOptions) -> Result<Region, Error> {
        let res = match &self.scope {
            Some(region) => region.direction_from_index_with_overlap(
                &self.page.elements,
                dir,
                self.index,
                opts,
                self.scope_overlap,
            )?,
            None => self.page.direction_from_index(dir, self.index, opts)?,
        };
        res.ok_or_else(|| {
            Error::InvalidArgument(format!(
                "matched element {} has an invalid bbox",
                self.index
            ))
        })
    }

    pub fn below(&self, opts: &RegionOptions) -> Result<Region, Error> {
        self.direction(Direction::Below, opts)
    }

    pub fn above(&self, opts: &RegionOptions) -> Result<Region, Error> {
        self.direction(Direction::Above, opts)
    }

    pub fn left(&self, opts: &RegionOptions) -> Result<Region, Error> {
        self.direction(Direction::Left, opts)
    }

    pub fn right(&self, opts: &RegionOptions) -> Result<Region, Error> {
        self.direction(Direction::Right, opts)
    }
}

/// Page container holding positioned elements plus validated page dimensions.
#[derive(Clone, Debug)]
pub struct Page {
    pub elements: Vec<Element>,
    pub width: f64,
    pub height: f64,
    pub(crate) page_index: Option<usize>,
    #[cfg(feature = "pdf")]
    pub(crate) source: Option<Arc<pageful::Page>>,
}

impl Page {
    /// Create a validated `Page` from elements.
    ///
    /// Pass explicit `width` and `height` whenever the physical page dimensions are known.
    /// When omitted, `(width, height)` are inferred from the outermost element edges, so
    /// open-ended `.below()` / `.right()` crops stop at the last element rather than the
    /// physical page edge. Rejects non-finite or negative page dimensions.
    pub fn new(
        elements: Vec<Element>,
        width: Option<f64>,
        height: Option<f64>,
    ) -> Result<Self, Error> {
        let inferred_w = elements
            .iter()
            .filter(|e| e.bbox.is_valid())
            .map(|e| e.bbox.x1)
            .fold(0.0f64, f64::max);
        let inferred_h = elements
            .iter()
            .filter(|e| e.bbox.is_valid())
            .map(|e| e.bbox.bottom)
            .fold(0.0f64, f64::max);
        let w = width.unwrap_or(inferred_w);
        let h = height.unwrap_or(inferred_h);
        if !w.is_finite() || w < 0.0 || !h.is_finite() || h < 0.0 {
            return Err(Error::InvalidArgument(format!(
                "page dimensions must be finite and non-negative, got ({w}, {h})"
            )));
        }
        Ok(Self {
            elements,
            width: w,
            height: h,
            page_index: None,
            #[cfg(feature = "pdf")]
            source: None,
        })
    }

    /// 0-based page index when this page was opened from a [`PdfDocument`](crate::PdfDocument),
    /// or `None` for standalone element-only pages.
    pub fn page_index(&self) -> Option<usize> {
        self.page_index
    }

    pub fn bounds(&self) -> BBox {
        BBox {
            x0: 0.0,
            top: 0.0,
            x1: self.width,
            bottom: self.height,
        }
    }

    /// Select matching element indices across the full page.
    pub fn select_indices(&self, selector: &Selector) -> Result<Vec<usize>, Error> {
        crate::eval::select_indices(selector, &self.elements)
    }

    /// Select matching element indices inside an explicit bounding box under `overlap`.
    pub fn select_in(
        &self,
        bbox: BBox,
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Vec<usize>, Error> {
        let region = Region::from_bbox(bbox);
        region.select_indices(&self.elements, selector, overlap)
    }

    /// Return the first matching element on this page as a navigable [`Match`].
    pub fn find(&self, selector: &Selector) -> Result<Option<Match<'_>>, Error> {
        let hits = self.select_indices(selector)?;
        Ok(hits.into_iter().next().map(|index| Match {
            page: self,
            scope: None,
            scope_overlap: Overlap::Center,
            index,
        }))
    }

    /// Return all matching elements on this page as navigable [`Match`] handles.
    pub fn find_all(&self, selector: &Selector) -> Result<Vec<Match<'_>>, Error> {
        let hits = self.select_indices(selector)?;
        Ok(hits
            .into_iter()
            .map(|index| Match {
                page: self,
                scope: None,
                scope_overlap: Overlap::Center,
                index,
            })
            .collect())
    }

    /// Build a directional [`Region`] from an explicit element index on this page.
    pub fn direction_from_index(
        &self,
        direction: Direction,
        source_idx: usize,
        opts: &RegionOptions,
    ) -> Result<Option<Region>, Error> {
        if source_idx >= self.elements.len() {
            return Err(Error::InvalidArgument(format!(
                "source_idx {source_idx} out of range (page has {} elements)",
                self.elements.len()
            )));
        }
        if !self.elements[source_idx].bbox.is_valid() {
            return Ok(None);
        }
        let frame = ScopeFrame {
            bbox: self.bounds(),
            edges: EdgeInclusivity::CLOSED,
            parent_scope: None,
        };
        build_region(&self.elements, source_idx, direction, frame, opts)
    }

    /// Split this page into columns in left-to-right reading order, returning a [`Flow`](crate::Flow).
    pub fn columns(
        &self,
        spec: impl Into<crate::flow::Columns>,
        gutter: f64,
    ) -> Result<crate::flow::Flow, Error> {
        crate::flow::Flow::from_pages(vec![Arc::new(self.clone())]).columns(spec, gutter)
    }

    /// Partition this page into logical sections starting at every match of `start`.
    pub fn sections(
        &self,
        start: &Selector,
        opts: &crate::flow::SectionOptions,
    ) -> Result<Vec<crate::flow::Flow>, Error> {
        crate::flow::Flow::from_pages(vec![Arc::new(self.clone())]).sections(start, opts)
    }
}

struct ScopeFrame<'a> {
    bbox: BBox,
    edges: EdgeInclusivity,
    parent_scope: Option<&'a [usize]>,
}

#[derive(Copy, Clone)]
struct ProjectedBox {
    p0: f64,
    p1: f64,
    c0: f64,
    c1: f64,
}

#[derive(Copy, Clone)]
struct ProjectedEdges {
    p0_inc: bool,
    p1_inc: bool,
    c0_inc: bool,
    c1_inc: bool,
}

fn project_bbox(b: BBox, dir: Direction) -> ProjectedBox {
    match dir {
        Direction::Below => ProjectedBox {
            p0: b.top,
            p1: b.bottom,
            c0: b.x0,
            c1: b.x1,
        },
        Direction::Above => ProjectedBox {
            p0: -b.bottom,
            p1: -b.top,
            c0: b.x0,
            c1: b.x1,
        },
        Direction::Right => ProjectedBox {
            p0: b.x0,
            p1: b.x1,
            c0: b.top,
            c1: b.bottom,
        },
        Direction::Left => ProjectedBox {
            p0: -b.x1,
            p1: -b.x0,
            c0: b.top,
            c1: b.bottom,
        },
    }
}

fn project_edges(e: EdgeInclusivity, dir: Direction) -> ProjectedEdges {
    match dir {
        Direction::Below => ProjectedEdges {
            p0_inc: e.y0_inc,
            p1_inc: e.y1_inc,
            c0_inc: e.x0_inc,
            c1_inc: e.x1_inc,
        },
        Direction::Above => ProjectedEdges {
            p0_inc: e.y1_inc,
            p1_inc: e.y0_inc,
            c0_inc: e.x0_inc,
            c1_inc: e.x1_inc,
        },
        Direction::Right => ProjectedEdges {
            p0_inc: e.x0_inc,
            p1_inc: e.x1_inc,
            c0_inc: e.y0_inc,
            c1_inc: e.y1_inc,
        },
        Direction::Left => ProjectedEdges {
            p0_inc: e.x1_inc,
            p1_inc: e.x0_inc,
            c0_inc: e.y0_inc,
            c1_inc: e.y1_inc,
        },
    }
}

fn unproject_bbox(p: ProjectedBox, dir: Direction) -> Result<BBox, Error> {
    match dir {
        Direction::Below => BBox::new(p.c0, p.p0, p.c1, p.p1),
        Direction::Above => BBox::new(p.c0, -p.p1, p.c1, -p.p0),
        Direction::Right => BBox::new(p.p0, p.c0, p.p1, p.c1),
        Direction::Left => BBox::new(-p.p1, p.c0, -p.p0, p.c1),
    }
}

fn unproject_edges(e: ProjectedEdges, dir: Direction) -> EdgeInclusivity {
    match dir {
        Direction::Below => EdgeInclusivity {
            x0_inc: e.c0_inc,
            x1_inc: e.c1_inc,
            y0_inc: e.p0_inc,
            y1_inc: e.p1_inc,
        },
        Direction::Above => EdgeInclusivity {
            x0_inc: e.c0_inc,
            x1_inc: e.c1_inc,
            y0_inc: e.p1_inc,
            y1_inc: e.p0_inc,
        },
        Direction::Right => EdgeInclusivity {
            x0_inc: e.p0_inc,
            x1_inc: e.p1_inc,
            y0_inc: e.c0_inc,
            y1_inc: e.c1_inc,
        },
        Direction::Left => EdgeInclusivity {
            x0_inc: e.p1_inc,
            x1_inc: e.p0_inc,
            y0_inc: e.c0_inc,
            y1_inc: e.c1_inc,
        },
    }
}

fn build_region(
    elements: &[Element],
    source_idx: usize,
    direction: Direction,
    frame: ScopeFrame<'_>,
    opts: &RegionOptions,
) -> Result<Option<Region>, Error> {
    if !opts.offset.is_finite() || opts.offset < 0.0 {
        return Err(Error::InvalidArgument(format!(
            "offset must be a non-negative finite number, got {}",
            opts.offset
        )));
    }
    if let Some(sz) = opts.size {
        if !sz.is_finite() || sz < 0.0 {
            return Err(Error::InvalidArgument(format!(
                "size must be a non-negative finite number, got {sz}"
            )));
        }
    }

    let host = project_bbox(elements[source_idx].bbox, direction);
    let scope = project_bbox(frame.bbox, direction);
    let scope_e = project_edges(frame.edges, direction);
    let cross_size = opts
        .cross_size
        .unwrap_or_else(|| direction.default_cross_size());
    let off = opts.offset;

    // 1. Cross-axis interval (half-open for Element unless zero-thickness)
    let (mut c0, mut c1, mut c0_inc, mut c1_inc) = if cross_size == CrossSize::Full {
        (scope.c0, scope.c1, scope_e.c0_inc, scope_e.c1_inc)
    } else {
        let zero_cross = host.c0 == host.c1;
        (host.c0, host.c1, true, zero_cross)
    };
    if c0 <= scope.c0 {
        c0 = scope.c0;
        c0_inc &= scope_e.c0_inc;
    }
    if c1 >= scope.c1 {
        c1 = scope.c1;
        c1_inc &= scope_e.c1_inc;
    }

    // 2. Primary-axis starting interval & size cap (symmetric across all 4 directions)
    let mut p0 = if opts.include_source {
        host.p0
    } else {
        host.p1 + off
    };
    let mut p0_inc = opts.include_source;
    let p_cap_unclamped = opts.size.map(|sz| host.p1 + sz).unwrap_or(scope.p1);
    let p_cap = p_cap_unclamped.min(scope.p1);
    let mut p1 = p_cap;
    let mut p1_inc = if opts.size.is_some() && p_cap < scope.p1 {
        false
    } else {
        scope_e.p1_inc
    };

    // 3. Locate nearest eligible `until` endpoint inside the directional strip after `offset`
    // and within any `size` cap. Uses the same cross-axis center membership as `Region::find`
    // plus crossing perpendicular rules so clipped neighboring rows never falsely stop the strip.
    let mut endpoint_idx: Option<usize> = None;
    let start_after = host.p1 + off;
    if let Some(ref until_sel) = opts.until {
        if start_after <= p_cap && c0 <= c1 {
            let search_scope: Vec<usize> = match frame.parent_scope {
                Some(ps) => ps.to_vec(),
                None => elements
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.bbox.is_valid())
                    .map(|(i, _)| i)
                    .collect(),
            };

            let strip_candidates: Vec<usize> = search_scope
                .into_iter()
                .filter(|&idx| {
                    if idx == source_idx {
                        return false;
                    }
                    let el = &elements[idx];
                    let b = project_bbox(el.bbox, direction);
                    let p_center = 0.5 * (b.p0 + b.p1);
                    let primary_ok = (b.p0 >= start_after
                        || (p_center > start_after && b.p0 >= host.p0))
                        && b.p0 <= p_cap;
                    if !primary_ok {
                        return false;
                    }
                    let c_center = 0.5 * (b.c0 + b.c1);
                    let center_in_cross = (if c0_inc {
                        c_center >= c0
                    } else {
                        c_center > c0
                    }) && (if c1_inc {
                        c_center <= c1
                    } else {
                        c_center < c1
                    });
                    if center_in_cross {
                        return true;
                    }
                    // Allow perpendicular crossing lines wider than the strip (e.g. table rules)
                    (b.p0 == b.p1 && b.c0 < c1 && b.c1 > c0)
                        || (el.kind == Kind::Line && b.c0 <= c0 && b.c1 >= c1)
                })
                .collect();

            if !strip_candidates.is_empty() {
                let matched =
                    select_indices_in_scope_unchecked(until_sel, elements, &strip_candidates)?;
                let nearest = matched.into_iter().min_by(|&a, &b| {
                    let ba = project_bbox(elements[a].bbox, direction);
                    let bb = project_bbox(elements[b].bbox, direction);
                    ba.p0
                        .max(start_after)
                        .total_cmp(&bb.p0.max(start_after))
                        .then_with(|| a.cmp(&b))
                });
                if let Some(target_idx) = nearest {
                    let target = project_bbox(elements[target_idx].bbox, direction);
                    endpoint_idx = Some(target_idx);
                    let cand = if opts.include_endpoint {
                        target.p1
                    } else {
                        target.p0 - off
                    };
                    if cand <= p_cap {
                        p1 = cand;
                        p1_inc = opts.include_endpoint;
                    } else {
                        p1 = p_cap;
                        p1_inc = false;
                    }
                }
            }
        }
    }

    // 4. Detect inverted or completely out-of-scope intervals BEFORE clamping so an
    // out-of-bounds host cannot manufacture a spurious strip along the scope edge.
    if p1 < p0 || p0 > scope.p1 || p1 < scope.p0 {
        let mid = p0.clamp(scope.p0, scope.p1);
        p0 = mid;
        p1 = mid;
        p0_inc = false;
        p1_inc = false;
        endpoint_idx = None;
    } else {
        p0 = p0.clamp(scope.p0, scope.p1);
        p1 = p1.clamp(scope.p0, scope.p1);
        if p0 == scope.p0 {
            p0_inc &= scope_e.p0_inc;
        }
        if p1 == scope.p1 {
            p1_inc &= scope_e.p1_inc;
        }
    }

    if c1 < c0 || c0 > scope.c1 || c1 < scope.c0 {
        let mid = c0.clamp(scope.c0, scope.c1);
        c0 = mid;
        c1 = mid;
        c0_inc = false;
        c1_inc = false;
        endpoint_idx = None;
    } else {
        c0 = c0.clamp(scope.c0, scope.c1);
        c1 = c1.clamp(scope.c0, scope.c1);
        if c0 == scope.c0 {
            c0_inc &= scope_e.c0_inc;
        }
        if c1 == scope.c1 {
            c1_inc &= scope_e.c1_inc;
        }
    }

    let bbox = unproject_bbox(ProjectedBox { p0, p1, c0, c1 }, direction)?;
    let edges = unproject_edges(
        ProjectedEdges {
            p0_inc,
            p1_inc,
            c0_inc,
            c1_inc,
        },
        direction,
    );

    Ok(Some(Region {
        bbox,
        source_idx: Some(source_idx),
        endpoint_idx,
        edges,
        parent_scope: frame
            .parent_scope
            .map(|ps| Arc::new(ps.iter().copied().collect())),
    }))
}
