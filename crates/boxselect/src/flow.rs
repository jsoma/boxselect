//! Multi-page and multi-segment [`Flow`], navigable [`FlowMatch`], and virtual [`StackedPage`].
//!
//! A [`Flow`] is an ordered sequence of rectangular page segments (backed by in-memory [`Page`]
//! values or lazy [`PdfDocument`](crate::PdfDocument) page references). Selectors evaluate
//! spatial clauses within each segment's own page coordinates while positional clauses
//! (`:first`, `:last`, `:nth`, `:slice`, `:limit`), `:ocr`, `,` unions, and aggregates
//! (`size=max()`, `avg()`, `median()`, `mode()`, `closest(...)`) operate across the whole flow
//! in reading order.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ast::{AttrOp, AttrValue, Branch, Clause, Compound, Pseudo, Selector};
use crate::error::Error;
use crate::eval::{
    apply_python_slice, compute_aggregate_refs, eval_branch, eval_steps, has_ocr_pseudo,
    has_reordering_slice, is_origin_coord_field, match_attribute, resolve_bool_field,
    select_indices_in_scope_unchecked, shared_ref_text_height,
};
use crate::fuzzy::ocr_score;
use crate::geometry::{BBox, Element, Kind, Overlap};
use crate::parser::compile_regex;
#[cfg(feature = "pdf")]
use crate::pdf::PdfDocument;
use crate::region::{CrossSize, Direction, EdgeInclusivity, Match, Page, Region, RegionOptions};

/// One materialized rectangular segment of a [`Flow`].
#[derive(Clone, Debug)]
pub struct FlowPart {
    pub page: Arc<Page>,
    pub region: Region,
    pub page_index: Option<usize>,
}

#[derive(Clone)]
enum SegmentSource {
    Loaded(Arc<Page>),
    #[cfg(feature = "pdf")]
    Lazy {
        doc: PdfDocument,
        page_index: usize,
    },
}

impl std::fmt::Debug for SegmentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SegmentSource::Loaded(p) => f
                .debug_struct("Loaded")
                .field("width", &p.width)
                .field("height", &p.height)
                .finish(),
            #[cfg(feature = "pdf")]
            SegmentSource::Lazy { page_index, .. } => f
                .debug_struct("Lazy")
                .field("page_index", page_index)
                .finish(),
        }
    }
}

/// Column specification for [`Flow::columns`], [`Page::columns`], and [`PdfDocument::columns`].
#[derive(Clone, Debug, PartialEq)]
pub enum Columns {
    /// Split each segment into `n` equal-width columns (separated by `gutter` points).
    Count(usize),
    /// Split each segment at explicit strictly-increasing x-coordinates (e.g. `[0.0, 290.0, 612.0]`
    /// produces two columns `[0..290]` and `[290..612]`).
    Cuts(Vec<f64>),
}

impl From<usize> for Columns {
    fn from(n: usize) -> Self {
        Columns::Count(n)
    }
}

impl From<Vec<f64>> for Columns {
    fn from(xs: Vec<f64>) -> Self {
        Columns::Cuts(xs)
    }
}

impl From<&[f64]> for Columns {
    fn from(xs: &[f64]) -> Self {
        Columns::Cuts(xs.to_vec())
    }
}

/// Options for [`Flow::sections`] and [`PdfDocument::sections`].
#[derive(Clone, Debug, PartialEq)]
pub struct SectionOptions {
    /// Optional explicit end selector for each section (if `None`, each section runs until the
    /// next `start` match or the end of the flow).
    pub end: Option<Selector>,
    /// Whether to include the `start` element inside each section (default: `true`).
    pub include_start: bool,
    /// Whether to include the `end` element inside each section when `end` is set (default: `false`).
    pub include_end: bool,
    /// Overlap policy used when finding `start`/`end` matches (default: [`Overlap::Center`]).
    pub overlap: Overlap,
}

impl Default for SectionOptions {
    fn default() -> Self {
        Self {
            end: None,
            include_start: true,
            include_end: false,
            overlap: Overlap::Center,
        }
    }
}

#[derive(Clone, Debug)]
enum CropOp {
    Region(Region),
    Margins {
        top: f64,
        bottom: f64,
        left: f64,
        right: f64,
    },
    Crop(BBox),
    CropX {
        rel_x0: f64,
        rel_x1: f64,
    },
    EqualColumn {
        index: usize,
        count: usize,
        gutter: f64,
    },
    ExplicitColumn {
        x0: f64,
        x1: f64,
        x0_inc: bool,
        x1_inc: bool,
    },
}

#[derive(Clone, Debug)]
struct FlowSegment {
    source: SegmentSource,
    page_index: Option<usize>,
    crops: Vec<CropOp>,
}

impl FlowSegment {
    fn resolve_region(&self, page: &Page) -> Result<Region, Error> {
        let mut region = Region::from_bbox_with_edges(
            BBox::new(0.0, 0.0, page.width, page.height)?,
            EdgeInclusivity::CLOSED,
        );
        for op in &self.crops {
            region = apply_crop_op(&region, op)?;
        }
        Ok(region)
    }

    fn resolve(&self) -> Result<FlowPart, Error> {
        let page = match &self.source {
            SegmentSource::Loaded(p) => Arc::clone(p),
            #[cfg(feature = "pdf")]
            SegmentSource::Lazy { doc, page_index } => Arc::new(doc.page(*page_index)?),
        };
        let region = self.resolve_region(&page)?;
        Ok(FlowPart {
            page,
            region,
            page_index: self.page_index,
        })
    }
}

fn apply_crop_op(region: &Region, op: &CropOp) -> Result<Region, Error> {
    match op {
        CropOp::Region(r) => Ok(r.clone()),
        CropOp::Margins {
            top,
            bottom,
            left,
            right,
        } => {
            let x0 = region.bbox.x0 + left;
            let x1 = region.bbox.x1 - right;
            let y0 = region.bbox.top + top;
            let y1 = region.bbox.bottom - bottom;
            if x1 < x0 || y1 < y0 {
                return Ok(Region::empty_at(
                    region.bbox.x0.max(x0).min(region.bbox.x1),
                    region.bbox.top.max(y0).min(region.bbox.bottom),
                ));
            }
            let edges = EdgeInclusivity {
                x0_inc: if *left > 0.0 {
                    true
                } else {
                    region.edges.x0_inc
                },
                x1_inc: if *right > 0.0 {
                    true
                } else {
                    region.edges.x1_inc
                },
                y0_inc: if *top > 0.0 {
                    true
                } else {
                    region.edges.y0_inc
                },
                y1_inc: if *bottom > 0.0 {
                    true
                } else {
                    region.edges.y1_inc
                },
            };
            Ok(Region::from_bbox_with_edges(
                BBox::new(x0, y0, x1, y1)?,
                edges,
            ))
        }
        CropOp::Crop(b) => {
            let x0 = region.bbox.x0.max(b.x0);
            let x1 = region.bbox.x1.min(b.x1);
            let y0 = region.bbox.top.max(b.top);
            let y1 = region.bbox.bottom.min(b.bottom);
            if x1 < x0 || y1 < y0 {
                return Ok(Region::empty_at(
                    x0.min(region.bbox.x1),
                    y0.min(region.bbox.bottom),
                ));
            }
            let edges = EdgeInclusivity {
                x0_inc: if b.x0 > region.bbox.x0 {
                    true
                } else {
                    region.edges.x0_inc
                },
                x1_inc: if b.x1 < region.bbox.x1 {
                    true
                } else {
                    region.edges.x1_inc
                },
                y0_inc: if b.top > region.bbox.top {
                    true
                } else {
                    region.edges.y0_inc
                },
                y1_inc: if b.bottom < region.bbox.bottom {
                    true
                } else {
                    region.edges.y1_inc
                },
            };
            Ok(Region::from_bbox_with_edges(
                BBox::new(x0, y0, x1, y1)?,
                edges,
            ))
        }
        CropOp::CropX { rel_x0, rel_x1 } => {
            let nx0 = (region.bbox.x0 + rel_x0).min(region.bbox.x1);
            let nx1 = (region.bbox.x0 + rel_x1).min(region.bbox.x1).max(nx0);
            let zero_cross = nx0 == nx1;
            let mut x0_inc = true;
            let mut x1_inc = zero_cross;
            if nx0 <= region.bbox.x0 {
                x0_inc &= region.edges.x0_inc;
            }
            if nx1 >= region.bbox.x1 {
                x1_inc &= region.edges.x1_inc;
            }
            let edges = EdgeInclusivity {
                x0_inc,
                x1_inc,
                y0_inc: region.edges.y0_inc,
                y1_inc: region.edges.y1_inc,
            };
            Ok(Region::from_bbox_with_edges(
                BBox::new(nx0, region.bbox.top, nx1, region.bbox.bottom)?,
                edges,
            ))
        }
        CropOp::EqualColumn {
            index,
            count,
            gutter,
        } => {
            let x0 = region.bbox.x0;
            let x1 = region.bbox.x1;
            let w = x1 - x0;
            if *count == 1 {
                return Ok(region.clone());
            }
            if w == 0.0 {
                return Ok(Region::empty_at(x0, region.bbox.top));
            }
            let total_gutter = *gutter * (*count - 1) as f64;
            let col_w = (w - total_gutter) / *count as f64;
            if col_w <= 0.0 {
                return Err(Error::InvalidArgument(format!(
                    "gutter {gutter} is too large for {count} columns across width {w}"
                )));
            }
            let cx0 = x0 + (*index as f64) * (col_w + *gutter);
            let cx1 = if *index + 1 == *count {
                x1
            } else {
                cx0 + col_w
            };
            let eff_x0_inc = if *index == 0 {
                region.edges.x0_inc
            } else {
                true
            };
            let eff_x1_inc = if *index + 1 == *count {
                region.edges.x1_inc
            } else {
                *gutter > 0.0
            };
            Ok(Region::from_bbox_with_edges(
                BBox::new(cx0, region.bbox.top, cx1, region.bbox.bottom)?,
                EdgeInclusivity {
                    x0_inc: eff_x0_inc,
                    x1_inc: eff_x1_inc,
                    y0_inc: region.edges.y0_inc,
                    y1_inc: region.edges.y1_inc,
                },
            ))
        }
        CropOp::ExplicitColumn {
            x0,
            x1,
            x0_inc,
            x1_inc,
        } => {
            let nx0 = region.bbox.x0.max(*x0);
            let nx1 = region.bbox.x1.min(*x1);
            if nx1 < nx0 {
                return Ok(Region::empty_at(nx0.min(region.bbox.x1), region.bbox.top));
            }
            let eff_x0_inc = if *x0 > region.bbox.x0 {
                *x0_inc
            } else if *x0 < region.bbox.x0 {
                region.edges.x0_inc
            } else {
                region.edges.x0_inc && *x0_inc
            };
            let eff_x1_inc = if *x1 < region.bbox.x1 {
                *x1_inc
            } else if *x1 > region.bbox.x1 {
                region.edges.x1_inc
            } else {
                region.edges.x1_inc && *x1_inc
            };
            Ok(Region::from_bbox_with_edges(
                BBox::new(nx0, region.bbox.top, nx1, region.bbox.bottom)?,
                EdgeInclusivity {
                    x0_inc: eff_x0_inc,
                    x1_inc: eff_x1_inc,
                    y0_inc: region.edges.y0_inc,
                    y1_inc: region.edges.y1_inc,
                },
            ))
        }
    }
}

/// An ordered sequence of rectangular page segments that supports cross-page/cross-segment
/// selectors, directional navigation, margin trimming, concatenation, and stacked-page views.
#[derive(Clone, Debug, Default)]
pub struct Flow {
    segments: Arc<Vec<FlowSegment>>,
}

impl Flow {
    /// Construct an empty flow.
    pub fn empty() -> Self {
        Self {
            segments: Arc::new(Vec::new()),
        }
    }

    /// Construct a flow from an ordered sequence of in-memory [`Page`] values.
    ///
    /// Preserves each page's PDF [`Page::page_index`] when available (`None` for standalone
    /// element-only pages).
    pub fn from_pages(pages: Vec<Arc<Page>>) -> Self {
        let segments = pages
            .into_iter()
            .map(|page| {
                let page_index = page.page_index();
                FlowSegment {
                    source: SegmentSource::Loaded(page),
                    page_index,
                    crops: Vec::new(),
                }
            })
            .collect();
        Self {
            segments: Arc::new(segments),
        }
    }

    /// Construct a flow from explicit [`FlowPart`] segments.
    pub fn from_parts(parts: Vec<FlowPart>) -> Self {
        let segments = parts
            .into_iter()
            .map(|part| {
                let page_index = part.page_index.or_else(|| part.page.page_index());
                FlowSegment {
                    source: SegmentSource::Loaded(part.page),
                    page_index,
                    crops: vec![CropOp::Region(part.region)],
                }
            })
            .collect();
        Self {
            segments: Arc::new(segments),
        }
    }

    /// Construct a lazy flow covering every page of a [`PdfDocument`].
    #[cfg(feature = "pdf")]
    pub fn from_pdf(doc: PdfDocument) -> Self {
        let n = doc.page_count();
        Self::from_pdf_range(doc, 0, n)
    }

    /// Construct a lazy flow covering page indices `start..end` (clamped to `doc.page_count()`).
    #[cfg(feature = "pdf")]
    pub fn from_pdf_range(doc: PdfDocument, start: usize, end: usize) -> Self {
        let n = doc.page_count();
        let s = start.min(n);
        let e = end.min(n);
        let segments = if s < e {
            (s..e)
                .map(|i| FlowSegment {
                    source: SegmentSource::Lazy {
                        doc: doc.clone(),
                        page_index: i,
                    },
                    page_index: Some(i),
                    crops: Vec::new(),
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            segments: Arc::new(segments),
        }
    }

    /// Number of segments in this flow.
    pub fn len(&self) -> usize {
        self.segments.len()
    }

    /// Whether this flow contains zero segments.
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Concatenate two flows in reading order without mutating either input.
    pub fn concat(&self, other: &Flow) -> Flow {
        let mut segments = Vec::with_capacity(self.segments.len() + other.segments.len());
        segments.extend(self.segments.iter().cloned());
        segments.extend(other.segments.iter().cloned());
        Flow {
            segments: Arc::new(segments),
        }
    }

    /// Return a new [`Flow`] with non-negative margins trimmed off every segment lazily.
    pub fn margins(&self, top: f64, bottom: f64, left: f64, right: f64) -> Result<Flow, Error> {
        for (name, val) in [
            ("top", top),
            ("bottom", bottom),
            ("left", left),
            ("right", right),
        ] {
            if !val.is_finite() || val < 0.0 {
                return Err(Error::InvalidArgument(format!(
                    "margin {name} must be a finite non-negative number, got {val}"
                )));
            }
        }
        let op = CropOp::Margins {
            top,
            bottom,
            left,
            right,
        };
        let segments = self
            .segments
            .iter()
            .cloned()
            .map(|mut seg| {
                seg.crops.push(op.clone());
                seg
            })
            .collect();
        Ok(Flow {
            segments: Arc::new(segments),
        })
    }

    /// Return a new [`Flow`] with every segment cropped to the intersection with *bbox* lazily.
    pub fn crop(&self, bbox: BBox) -> Flow {
        let segments = self
            .segments
            .iter()
            .cloned()
            .map(|mut seg| {
                seg.crops.push(CropOp::Crop(bbox));
                seg
            })
            .collect();
        Flow {
            segments: Arc::new(segments),
        }
    }

    /// Split every segment lazily into columns in left-to-right reading order.
    ///
    /// Accepts either an equal column count (`Columns::Count(n)`, `n >= 1`) or explicit
    /// strictly-increasing x-coordinate cuts (`Columns::Cuts(xs)`, `xs.len() >= 2`), with an
    /// optional non-negative `gutter` width in points removed between adjacent columns.
    pub fn columns(&self, spec: impl Into<Columns>, gutter: f64) -> Result<Flow, Error> {
        if !gutter.is_finite() || gutter < 0.0 {
            return Err(Error::InvalidArgument(format!(
                "gutter must be a finite non-negative number, got {gutter}"
            )));
        }
        let col_ops: Vec<CropOp> = match spec.into() {
            Columns::Count(n) => {
                if n == 0 {
                    return Err(Error::InvalidArgument(
                        "column count must be at least 1".to_string(),
                    ));
                }
                (0..n)
                    .map(|index| CropOp::EqualColumn {
                        index,
                        count: n,
                        gutter,
                    })
                    .collect()
            }
            Columns::Cuts(xs) => {
                if xs.len() < 2 {
                    return Err(Error::InvalidArgument(format!(
                        "column boundaries must have at least 2 x-coordinates, got {}",
                        xs.len()
                    )));
                }
                for (i, &x) in xs.iter().enumerate() {
                    if !x.is_finite() {
                        return Err(Error::InvalidArgument(format!(
                            "column boundary at index {i} must be finite, got {x}"
                        )));
                    }
                    if i > 0 && x <= xs[i - 1] {
                        return Err(Error::InvalidArgument(format!(
                            "column boundaries must be strictly increasing, got {} then {}",
                            xs[i - 1],
                            x
                        )));
                    }
                }
                let n = xs.len() - 1;
                let half = 0.5 * gutter;
                let mut ops = Vec::with_capacity(n);
                for k in 0..n {
                    let left = if k == 0 { xs[0] } else { xs[k] + half };
                    let right = if k + 1 == n { xs[n] } else { xs[k + 1] - half };
                    if right <= left {
                        return Err(Error::InvalidArgument(format!(
                            "gutter {gutter} leaves non-positive width for column {k} ({}..{})",
                            xs[k],
                            xs[k + 1]
                        )));
                    }
                    ops.push(CropOp::ExplicitColumn {
                        x0: left,
                        x1: right,
                        x0_inc: true,
                        x1_inc: if k + 1 == n { true } else { gutter > 0.0 },
                    });
                }
                ops
            }
        };

        let mut segments = Vec::with_capacity(self.segments.len() * col_ops.len());
        for seg in self.segments.iter() {
            for op in &col_ops {
                let mut next = seg.clone();
                next.crops.push(op.clone());
                segments.push(next);
            }
        }
        Ok(Flow {
            segments: Arc::new(segments),
        })
    }

    /// Partition this flow into logical sections starting at every match of `start`.
    ///
    /// - When `opts.end` is `None`, each section runs from `start[i]` to right before
    ///   `start[i + 1]` (or the end of the flow for the last section).
    /// - When `opts.end` is `Some(end_sel)`, each section stops at the earliest `end_sel` match
    ///   strictly after `start[i]` (capped before `start[i + 1]` if no `end_sel` intervenes).
    /// - Lazy PDF segments (including each section's start and end boundaries) stay lazy so
    ///   peak memory stays bounded even across thousands of sections.
    pub fn sections(&self, start: &Selector, opts: &SectionOptions) -> Result<Vec<Flow>, Error> {
        let mut starts = self.find_section_anchors(start, opts.overlap)?;
        if starts.is_empty() {
            return Ok(Vec::new());
        }
        starts.sort_by(|a, b| {
            a.segment_index
                .cmp(&b.segment_index)
                .then_with(|| a.bbox.top.total_cmp(&b.bbox.top))
                .then_with(|| a.bbox.x0.total_cmp(&b.bbox.x0))
                .then_with(|| a.elem_index.cmp(&b.elem_index))
        });

        let ends: Vec<SectionAnchor> = match &opts.end {
            Some(end_sel) => {
                let mut v = self.find_section_anchors(end_sel, opts.overlap)?;
                v.sort_by(|a, b| {
                    a.segment_index
                        .cmp(&b.segment_index)
                        .then_with(|| a.bbox.top.total_cmp(&b.bbox.top))
                        .then_with(|| a.bbox.x0.total_cmp(&b.bbox.x0))
                        .then_with(|| a.elem_index.cmp(&b.elem_index))
                });
                v
            }
            None => Vec::new(),
        };

        let mut out = Vec::with_capacity(starts.len());
        for i in 0..starts.len() {
            let s_hit = &starts[i];
            let next_start = starts.get(i + 1);
            let s_box = s_hit.bbox;

            // Find earliest explicit `end` strictly after `s_hit` (and before `next_start` if any).
            let chosen_end: Option<(&SectionAnchor, bool)> = if opts.end.is_some() {
                let matching_end = ends.iter().find(|e| {
                    if e.segment_index < s_hit.segment_index {
                        return false;
                    }
                    if e.segment_index == s_hit.segment_index {
                        if e.elem_index == s_hit.elem_index {
                            return false;
                        }
                        let eb = e.bbox;
                        let e_center_y = 0.5 * (eb.top + eb.bottom);
                        let after_start = eb.top >= s_box.bottom
                            || (e_center_y > s_box.bottom && eb.top >= s_box.top);
                        if !after_start {
                            return false;
                        }
                    }
                    if let Some(ns) = next_start {
                        let cmp_next = e
                            .segment_index
                            .cmp(&ns.segment_index)
                            .then_with(|| e.bbox.top.total_cmp(&ns.bbox.top))
                            .then_with(|| e.bbox.x0.total_cmp(&ns.bbox.x0))
                            .then_with(|| e.elem_index.cmp(&ns.elem_index));
                        if cmp_next != std::cmp::Ordering::Less {
                            return false;
                        }
                    }
                    true
                });
                match matching_end {
                    Some(e) => Some((e, opts.include_end)),
                    None => next_start.map(|ns| (ns, false)),
                }
            } else {
                next_start.map(|ns| (ns, false))
            };

            out.push(self.slice_section(s_hit, opts.include_start, chosen_end)?);
        }
        Ok(out)
    }

    fn cropped_segment(&self, seg_idx: usize, region: Region) -> FlowSegment {
        let mut seg = self.segments[seg_idx].clone();
        seg.crops = vec![CropOp::Region(region)];
        seg
    }

    fn find_section_anchors(
        &self,
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Vec<SectionAnchor>, Error> {
        if self.segments.is_empty() {
            return Ok(Vec::new());
        }
        if selector.branches.len() == 1 {
            let branch = &selector.branches[0];
            if !branch_needs_full_flow(branch) {
                let mut out = Vec::new();
                for (seg_idx, seg) in self.segments.iter().enumerate() {
                    let part = seg.resolve()?;
                    let hits =
                        part.region
                            .select_indices(&part.page.elements, selector, overlap)?;
                    for elem_idx in hits {
                        out.push(SectionAnchor {
                            segment_index: seg_idx,
                            elem_index: elem_idx,
                            bbox: part.page.elements[elem_idx].bbox,
                            seg_region: part.region.clone(),
                        });
                    }
                }
                return Ok(out);
            }
            if let Some(prefix_hits) =
                self.eval_branch_streaming_prefix(&selector.raw, branch, overlap, false)?
            {
                let mut out = Vec::with_capacity(prefix_hits.len());
                for (seg_idx, elem_idx, page, _) in prefix_hits {
                    let seg_region = self.segments[seg_idx].resolve_region(&page)?;
                    out.push(SectionAnchor {
                        segment_index: seg_idx,
                        elem_index: elem_idx,
                        bbox: page.elements[elem_idx].bbox,
                        seg_region,
                    });
                }
                return Ok(out);
            }
        }

        let mut out: Vec<SectionAnchor> = Vec::new();
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        for branch in &selector.branches {
            if !branch_needs_full_flow(branch) {
                let single = Selector {
                    raw: selector.raw.clone(),
                    branches: vec![branch.clone()],
                };
                for (seg_idx, seg) in self.segments.iter().enumerate() {
                    let part = seg.resolve()?;
                    for elem_idx in
                        part.region
                            .select_indices(&part.page.elements, &single, overlap)?
                    {
                        if seen.insert((seg_idx, elem_idx)) {
                            out.push(SectionAnchor {
                                segment_index: seg_idx,
                                elem_index: elem_idx,
                                bbox: part.page.elements[elem_idx].bbox,
                                seg_region: part.region.clone(),
                            });
                        }
                    }
                }
            } else if let Some(prefix_hits) =
                self.eval_branch_streaming_prefix(&selector.raw, branch, overlap, false)?
            {
                for (seg_idx, elem_idx, page, _) in prefix_hits {
                    if seen.insert((seg_idx, elem_idx)) {
                        let seg_region = self.segments[seg_idx].resolve_region(&page)?;
                        out.push(SectionAnchor {
                            segment_index: seg_idx,
                            elem_index: elem_idx,
                            bbox: page.elements[elem_idx].bbox,
                            seg_region,
                        });
                    }
                }
            } else {
                for anchor in self.eval_branch_full_flow_anchors(branch, overlap)? {
                    if seen.insert((anchor.segment_index, anchor.elem_index)) {
                        out.push(anchor);
                    }
                }
            }
        }
        Ok(out)
    }

    fn eval_branch_full_flow_anchors(
        &self,
        branch: &Branch,
        overlap: Overlap,
    ) -> Result<Vec<SectionAnchor>, Error> {
        let mut seg_data: Vec<SegEvalData> = Vec::with_capacity(self.segments.len());
        let mut seg_regions: Vec<Region> = Vec::with_capacity(self.segments.len());
        for seg in self.segments.iter() {
            let part = seg.resolve()?;
            let scope = part.region.member_indices(&part.page.elements, overlap);
            let ref_h = shared_ref_text_height(&part.page.elements);
            seg_data.push(SegEvalData {
                elements: part.page.elements.clone(),
                scope,
                ref_text_height: ref_h,
            });
            seg_regions.push(part.region);
        }
        let scored = eval_flow_steps(&branch.steps, &seg_data, None)?;
        Ok(scored
            .into_iter()
            .map(|(s, i, _)| SectionAnchor {
                segment_index: s,
                elem_index: i,
                bbox: seg_data[s].elements[i].bbox,
                seg_region: seg_regions[s].clone(),
            })
            .collect())
    }

    fn slice_section(
        &self,
        start_hit: &SectionAnchor,
        include_start: bool,
        end_spec: Option<(&SectionAnchor, bool)>,
    ) -> Result<Flow, Error> {
        let s_seg_idx = start_hit.segment_index;
        let s_reg = &start_hit.seg_region;
        let sb = s_reg.bbox;
        let s_box = start_hit.bbox;
        let raw_y0 = if include_start {
            s_box.top
        } else {
            s_box.bottom
        };
        let y0 = raw_y0.clamp(sb.top, sb.bottom);
        let y0_inc = if y0 == sb.top {
            s_reg.edges.y0_inc && include_start
        } else {
            include_start
        };

        // Single-segment case: end lies in the same segment as start
        if let Some((e_hit, include_end)) = end_spec {
            if e_hit.segment_index == s_seg_idx {
                let eb = e_hit.bbox;
                let raw_y1 = if include_end { eb.bottom } else { eb.top };
                let y1 = raw_y1.clamp(sb.top, sb.bottom);
                let y1_inc = if y1 == sb.bottom {
                    s_reg.edges.y1_inc && include_end
                } else {
                    include_end
                };
                let region = if y1 < y0 || (y1 == y0 && !(y0_inc && y1_inc)) {
                    Region::empty_at(sb.x0, y0)
                } else {
                    Region::from_bbox_with_edges(
                        BBox::new(sb.x0, y0, sb.x1, y1)?,
                        EdgeInclusivity {
                            x0_inc: s_reg.edges.x0_inc,
                            x1_inc: s_reg.edges.x1_inc,
                            y0_inc,
                            y1_inc,
                        },
                    )
                };
                return Ok(Flow {
                    segments: Arc::new(vec![self.cropped_segment(s_seg_idx, region)]),
                });
            }
        }

        let mut out_segments: Vec<FlowSegment> = Vec::new();
        let start_empty = y0 > sb.bottom || (y0 == sb.bottom && !(y0_inc && s_reg.edges.y1_inc));
        if !start_empty {
            let first_reg = Region::from_bbox_with_edges(
                BBox::new(sb.x0, y0, sb.x1, sb.bottom)?,
                EdgeInclusivity {
                    x0_inc: s_reg.edges.x0_inc,
                    x1_inc: s_reg.edges.x1_inc,
                    y0_inc,
                    y1_inc: s_reg.edges.y1_inc,
                },
            );
            out_segments.push(self.cropped_segment(s_seg_idx, first_reg));
        }

        let last_full_end = match end_spec {
            Some((e_hit, _)) => e_hit.segment_index,
            None => self.segments.len(),
        };
        for j in (s_seg_idx + 1)..last_full_end {
            out_segments.push(self.segments[j].clone());
        }

        if let Some((e_hit, include_end)) = end_spec {
            let e_seg_idx = e_hit.segment_index;
            let e_reg = &e_hit.seg_region;
            let eb_seg = e_reg.bbox;
            let eb = e_hit.bbox;
            let raw_y1 = if include_end { eb.bottom } else { eb.top };
            let y1 = raw_y1.clamp(eb_seg.top, eb_seg.bottom);
            let y1_inc = if y1 == eb_seg.bottom {
                e_reg.edges.y1_inc && include_end
            } else {
                include_end
            };
            let end_empty =
                y1 < eb_seg.top || (y1 == eb_seg.top && !(e_reg.edges.y0_inc && y1_inc));
            if !end_empty {
                let last_reg = Region::from_bbox_with_edges(
                    BBox::new(eb_seg.x0, eb_seg.top, eb_seg.x1, y1)?,
                    EdgeInclusivity {
                        x0_inc: e_reg.edges.x0_inc,
                        x1_inc: e_reg.edges.x1_inc,
                        y0_inc: e_reg.edges.y0_inc,
                        y1_inc,
                    },
                );
                out_segments.push(self.cropped_segment(e_seg_idx, last_reg));
            }
        }

        Ok(Flow {
            segments: Arc::new(out_segments),
        })
    }

    /// Materialize every segment into a [`FlowPart`].
    pub fn parts(&self) -> Result<Vec<FlowPart>, Error> {
        let mut out = Vec::with_capacity(self.segments.len());
        for seg in self.segments.iter() {
            out.push(seg.resolve()?);
        }
        Ok(out)
    }

    /// Return the first matching element across the flow using [`Overlap::Center`].
    ///
    /// Selectors without cross-segment aggregates, `:ocr`, or end-relative positional clauses
    /// stream lazily one segment at a time and stop at the first match. Selectors containing
    /// whole-flow aggregates such as `[size=max()]` must inspect every segment first.
    pub fn find(&self, selector: &Selector) -> Result<Option<FlowMatch>, Error> {
        self.find_with_overlap(selector, Overlap::Center)
    }

    /// Return the first matching element across the flow using the given [`Overlap`] mode.
    pub fn find_with_overlap(
        &self,
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Option<FlowMatch>, Error> {
        if self.segments.is_empty() {
            return Ok(None);
        }
        for branch in &selector.branches {
            if !branch_needs_full_flow(branch) {
                let single = Selector {
                    raw: selector.raw.clone(),
                    branches: vec![branch.clone()],
                };
                for (seg_idx, seg) in self.segments.iter().enumerate() {
                    let part = seg.resolve()?;
                    let hits = part
                        .region
                        .select_indices(&part.page.elements, &single, overlap)?;
                    if let Some(&elem_idx) = hits.first() {
                        return Ok(Some(FlowMatch {
                            page: part.page,
                            page_index: part.page_index,
                            index: elem_idx,
                            flow: self.clone(),
                            segment_index: seg_idx,
                            scope_overlap: overlap,
                        }));
                    }
                }
            } else if let Some(hit) =
                self.eval_branch_streaming_prefix(&selector.raw, branch, overlap, true)?
            {
                if let Some((seg_idx, elem_idx, page, page_index)) = hit.into_iter().next() {
                    return Ok(Some(FlowMatch {
                        page,
                        page_index,
                        index: elem_idx,
                        flow: self.clone(),
                        segment_index: seg_idx,
                        scope_overlap: overlap,
                    }));
                }
            } else {
                let hits = self.eval_branch_full_flow(branch, overlap)?;
                if let Some(&(seg_idx, elem_idx)) = hits.first() {
                    let part = self.segments[seg_idx].resolve()?;
                    return Ok(Some(FlowMatch {
                        page: part.page,
                        page_index: part.page_index,
                        index: elem_idx,
                        flow: self.clone(),
                        segment_index: seg_idx,
                        scope_overlap: overlap,
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Return all matching elements across the flow in reading order using [`Overlap::Center`].
    pub fn find_all(&self, selector: &Selector) -> Result<Vec<FlowMatch>, Error> {
        self.find_all_with_overlap(selector, Overlap::Center)
    }

    /// Return all matching elements across the flow in reading order using the given [`Overlap`].
    pub fn find_all_with_overlap(
        &self,
        selector: &Selector,
        overlap: Overlap,
    ) -> Result<Vec<FlowMatch>, Error> {
        if self.segments.is_empty() {
            return Ok(Vec::new());
        }
        if selector.branches.len() == 1 {
            let branch = &selector.branches[0];
            if !branch_needs_full_flow(branch) {
                let mut out = Vec::new();
                for (seg_idx, seg) in self.segments.iter().enumerate() {
                    let part = seg.resolve()?;
                    let hits =
                        part.region
                            .select_indices(&part.page.elements, selector, overlap)?;
                    for elem_idx in hits {
                        out.push(FlowMatch {
                            page: Arc::clone(&part.page),
                            page_index: part.page_index,
                            index: elem_idx,
                            flow: self.clone(),
                            segment_index: seg_idx,
                            scope_overlap: overlap,
                        });
                    }
                }
                return Ok(out);
            }
            if let Some(prefix_hits) =
                self.eval_branch_streaming_prefix(&selector.raw, branch, overlap, false)?
            {
                return Ok(prefix_hits
                    .into_iter()
                    .map(|(seg_idx, elem_idx, page, page_index)| FlowMatch {
                        page,
                        page_index,
                        index: elem_idx,
                        flow: self.clone(),
                        segment_index: seg_idx,
                        scope_overlap: overlap,
                    })
                    .collect());
            }
        }

        let mut ordered: Vec<(usize, usize)> = Vec::new();
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        for branch in &selector.branches {
            let branch_hits = if !branch_needs_full_flow(branch) {
                let single = Selector {
                    raw: selector.raw.clone(),
                    branches: vec![branch.clone()],
                };
                let mut bh = Vec::new();
                for (seg_idx, seg) in self.segments.iter().enumerate() {
                    let part = seg.resolve()?;
                    for elem_idx in
                        part.region
                            .select_indices(&part.page.elements, &single, overlap)?
                    {
                        bh.push((seg_idx, elem_idx));
                    }
                }
                bh
            } else if let Some(prefix_hits) =
                self.eval_branch_streaming_prefix(&selector.raw, branch, overlap, false)?
            {
                prefix_hits.into_iter().map(|(s, i, _, _)| (s, i)).collect()
            } else {
                self.eval_branch_full_flow(branch, overlap)?
            };
            for pair in branch_hits {
                if seen.insert(pair) {
                    ordered.push(pair);
                }
            }
        }

        let mut page_cache: HashMap<usize, FlowPart> = HashMap::new();
        let mut out = Vec::with_capacity(ordered.len());
        for (seg_idx, elem_idx) in ordered {
            let part = match page_cache.entry(seg_idx) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(self.segments[seg_idx].resolve()?)
                }
            };
            out.push(FlowMatch {
                page: Arc::clone(&part.page),
                page_index: part.page_index,
                index: elem_idx,
                flow: self.clone(),
                segment_index: seg_idx,
                scope_overlap: overlap,
            });
        }
        Ok(out)
    }

    /// Stack all segments vertically into a single virtual [`StackedPage`].
    pub fn stack(&self) -> Result<StackedPage, Error> {
        StackedPage::from_parts(self.parts()?)
    }

    /// Map a bounding box in stacked-page coordinates back to its physical `(page, region)` parts.
    ///
    /// Streams segments in reading order and stops once cumulative height passes `bbox.bottom`.
    pub fn locate(&self, bbox: BBox) -> Result<Vec<FlowPart>, Error> {
        let mut out = Vec::new();
        let mut cum_y = 0.0;
        for seg in self.segments.iter() {
            if cum_y > bbox.bottom || (bbox.bottom > bbox.top && cum_y >= bbox.bottom) {
                break;
            }
            let part = seg.resolve()?;
            let seg_w = part.region.bbox.width().max(0.0);
            let seg_h = part.region.bbox.height().max(0.0);
            if let Some(hit) = locate_in_slot(&part, cum_y, seg_w, seg_h, bbox) {
                out.push(hit);
            }
            cum_y += seg_h;
        }
        Ok(out)
    }

    fn resolve_segment(&self, index: usize) -> Result<FlowPart, Error> {
        self.segments
            .get(index)
            .ok_or_else(|| Error::IndexOutOfRange(format!("segment index {index} out of range")))?
            .resolve()
    }

    /// Fast streaming path for single-step branches whose only flow-wide clause is a trailing
    /// forward selector (`:first`, `:limit(n)`, or `:nth(k)` with `k >= 0`). Stops reading
    /// segments as soon as enough matches have been collected.
    #[allow(clippy::type_complexity)]
    fn eval_branch_streaming_prefix(
        &self,
        raw: &str,
        branch: &Branch,
        overlap: Overlap,
        first_only: bool,
    ) -> Result<Option<Vec<(usize, usize, Arc<Page>, Option<usize>)>>, Error> {
        if branch.steps.len() != 1 {
            return Ok(None);
        }
        let step = &branch.steps[0];
        let Some((last_clause, prefix_clauses)) = step.clauses.split_last() else {
            return Ok(None);
        };
        enum ForwardTail {
            First,
            Limit(usize),
            Nth(usize),
        }
        let tail = match last_clause {
            Clause::Pseudo(Pseudo::First) => ForwardTail::First,
            Clause::Pseudo(Pseudo::Limit(n)) => ForwardTail::Limit(*n),
            Clause::Pseudo(Pseudo::Nth(k)) if *k >= 0 => ForwardTail::Nth(*k as usize),
            _ => return Ok(None),
        };
        let prefix_compound = Compound {
            element_type: step.element_type.clone(),
            clauses: prefix_clauses.to_vec(),
        };
        if compound_needs_full_flow(&prefix_compound) {
            return Ok(None);
        }
        let needed = match tail {
            ForwardTail::First => 1,
            ForwardTail::Limit(0) => return Ok(Some(Vec::new())),
            ForwardTail::Limit(n) => {
                if first_only {
                    1
                } else {
                    n
                }
            }
            ForwardTail::Nth(k) => k.saturating_add(1),
        };
        let prefix_sel = Selector {
            raw: raw.to_string(),
            branches: vec![Branch {
                steps: vec![prefix_compound],
            }],
        };
        let mut collected: Vec<(usize, usize, Arc<Page>, Option<usize>)> = Vec::new();
        for (seg_idx, seg) in self.segments.iter().enumerate() {
            let part = seg.resolve()?;
            let hits = part
                .region
                .select_indices(&part.page.elements, &prefix_sel, overlap)?;
            for elem_idx in hits {
                collected.push((seg_idx, elem_idx, Arc::clone(&part.page), part.page_index));
                if collected.len() >= needed {
                    break;
                }
            }
            if collected.len() >= needed {
                break;
            }
        }
        let out = match tail {
            ForwardTail::First => collected.into_iter().take(1).collect(),
            ForwardTail::Limit(n) => collected.into_iter().take(n).collect(),
            ForwardTail::Nth(k) => collected.into_iter().nth(k).into_iter().collect(),
        };
        Ok(Some(out))
    }

    fn eval_branch_full_flow(
        &self,
        branch: &Branch,
        overlap: Overlap,
    ) -> Result<Vec<(usize, usize)>, Error> {
        // Materialize lightweight per-segment element snapshots (dropping heavy pageful::Page
        // handles immediately after reading elements so peak memory stays bounded).
        let mut seg_data: Vec<SegEvalData> = Vec::with_capacity(self.segments.len());
        for seg in self.segments.iter() {
            let part = seg.resolve()?;
            let scope = part.region.member_indices(&part.page.elements, overlap);
            let ref_h = shared_ref_text_height(&part.page.elements);
            seg_data.push(SegEvalData {
                elements: part.page.elements.clone(),
                scope,
                ref_text_height: ref_h,
            });
        }
        let scored = eval_flow_steps(&branch.steps, &seg_data, None)?;
        Ok(scored.into_iter().map(|(s, i, _)| (s, i)).collect())
    }
}

struct SectionAnchor {
    segment_index: usize,
    elem_index: usize,
    bbox: BBox,
    seg_region: Region,
}

struct SegEvalData {
    elements: Vec<Element>,
    scope: Vec<usize>,
    ref_text_height: f64,
}

fn compound_needs_full_flow(compound: &Compound) -> bool {
    for clause in &compound.clauses {
        match clause {
            Clause::Attr(attr) => {
                if matches!(attr.value, Some(AttrValue::Aggregate(_))) {
                    return true;
                }
            }
            Clause::Pseudo(p) => match p {
                Pseudo::Ocr { .. }
                | Pseudo::First
                | Pseudo::Last
                | Pseudo::Nth(_)
                | Pseudo::Slice { .. }
                | Pseudo::Limit(_) => return true,
                Pseudo::Not(sub) if sub.branches.iter().any(branch_needs_full_flow) => {
                    return true;
                }
                _ => {}
            },
        }
    }
    false
}

fn branch_needs_full_flow(branch: &Branch) -> bool {
    let Some((first, rest)) = branch.steps.split_first() else {
        return false;
    };
    if compound_needs_full_flow(first) {
        return true;
    }
    // Descendant steps (`A > B`) evaluate per container, so positional/aggregate clauses on `B`
    // stay segment-local; only a terminal `:ocr` requires cross-flow score ranking.
    rest.last().map(has_ocr_pseudo).unwrap_or(false)
}

fn eval_flow_steps(
    steps: &[Compound],
    segs: &[SegEvalData],
    scopes_override: Option<&[Vec<usize>]>,
) -> Result<Vec<(usize, usize, Option<f64>)>, Error> {
    if steps.is_empty() {
        return Ok(Vec::new());
    }
    if steps.len() == 1 {
        return eval_flow_compound(&steps[0], segs, scopes_override, None);
    }

    let containers = eval_flow_compound(&steps[0], segs, scopes_override, None)?;
    if containers.is_empty() {
        return Ok(Vec::new());
    }

    let terminal_is_ocr = steps.last().map(has_ocr_pseudo).unwrap_or(false);
    let terminal_reorders = steps.last().map(has_reordering_slice).unwrap_or(false);

    // Evaluate descendant steps per container inside each container's own segment, matching
    // single-page `eval_steps` semantics (`rect > text:first`, `rect > text[size=max()]`).
    let mut best_scores: HashMap<(usize, usize), Option<f64>> = HashMap::new();
    let mut ordered: Vec<(usize, usize)> = Vec::new();

    for (seg_idx, c_idx, _) in containers {
        let seg = &segs[seg_idx];
        let seg_scope = scopes_override
            .map(|s| s[seg_idx].as_slice())
            .unwrap_or(seg.scope.as_slice());
        let c_box = seg.elements[c_idx].bbox;
        let child_scope: Vec<usize> = seg_scope
            .iter()
            .copied()
            .filter(|&idx| idx != c_idx && c_box.contains_center(seg.elements[idx].bbox))
            .collect();
        if child_scope.is_empty() {
            continue;
        }
        let sub_hits = eval_steps(&steps[1..], &seg.elements, &child_scope, &[c_idx])?;
        for (hit, score) in sub_hits {
            let key = (seg_idx, hit);
            match best_scores.get_mut(&key) {
                Some(existing) => {
                    if let (Some(new_s), Some(old_s)) = (score, *existing) {
                        if new_s > old_s {
                            *existing = Some(new_s);
                        }
                    } else if score.is_some() {
                        *existing = score;
                    }
                }
                None => {
                    best_scores.insert(key, score);
                    ordered.push(key);
                }
            }
        }
    }

    if terminal_is_ocr {
        let mut ranked: Vec<(usize, usize, Option<f64>)> = ordered
            .into_iter()
            .map(|(s, i)| (s, i, best_scores[&(s, i)]))
            .collect();
        ranked.sort_by(|a, b| {
            let sa = a.2.unwrap_or(0.0);
            let sb = b.2.unwrap_or(0.0);
            sb.total_cmp(&sa)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        Ok(ranked)
    } else if terminal_reorders {
        Ok(ordered.into_iter().map(|(s, i)| (s, i, None)).collect())
    } else {
        ordered.sort_unstable();
        Ok(ordered.into_iter().map(|(s, i)| (s, i, None)).collect())
    }
}

fn eval_flow_compound(
    compound: &Compound,
    segs: &[SegEvalData],
    scopes_override: Option<&[Vec<usize>]>,
    pool_override: Option<&[(usize, usize)]>,
) -> Result<Vec<(usize, usize, Option<f64>)>, Error> {
    let mut scored: Vec<(usize, usize, Option<f64>)> = match pool_override {
        Some(p) => p.iter().map(|&(s, i)| (s, i, None)).collect(),
        None => {
            let mut init = Vec::new();
            for (seg_idx, seg) in segs.iter().enumerate() {
                let scope = scopes_override
                    .map(|s| s[seg_idx].as_slice())
                    .unwrap_or(seg.scope.as_slice());
                for &elem_idx in scope {
                    if seg.elements[elem_idx]
                        .kind
                        .matches_selector_type(&compound.element_type)
                    {
                        init.push((seg_idx, elem_idx, None));
                    }
                }
            }
            init
        }
    };

    if scored.is_empty() {
        return Ok(Vec::new());
    }

    for clause in &compound.clauses {
        if scored.is_empty() {
            break;
        }
        match clause {
            Clause::Attr(attr) => {
                let agg_val = if let Some(AttrValue::Aggregate(expr)) = &attr.value {
                    let refs: Vec<&Element> = scored
                        .iter()
                        .map(|&(s, i, _)| &segs[s].elements[i])
                        .collect();
                    compute_aggregate_refs(&attr.name, expr, &refs)?
                } else {
                    None
                };
                let is_coord_approx =
                    matches!(attr.op, AttrOp::Approx) && is_origin_coord_field(&attr.name);
                let mut next = Vec::with_capacity(scored.len());
                for (s, i, sc) in scored {
                    let tol = is_coord_approx.then(|| 0.5 * segs[s].ref_text_height);
                    if match_attribute(&segs[s].elements[i], attr, agg_val.as_ref(), tol)? {
                        next.push((s, i, sc));
                    }
                }
                scored = next;
            }
            Clause::Pseudo(pseudo) => match pseudo {
                Pseudo::Contains {
                    text,
                    case_insensitive,
                } => {
                    let needle_lc = case_insensitive.then(|| text.to_lowercase());
                    scored.retain(|&(s, i, _)| {
                        let txt = segs[s].elements[i].text.as_deref().unwrap_or("");
                        match &needle_lc {
                            Some(n) => txt.to_lowercase().contains(n.as_str()),
                            None => txt.contains(text.as_str()),
                        }
                    });
                }
                Pseudo::StartsWith {
                    text,
                    case_insensitive,
                } => {
                    let needle_lc = case_insensitive.then(|| text.to_lowercase());
                    scored.retain(|&(s, i, _)| {
                        let txt = segs[s].elements[i].text.as_deref().unwrap_or("");
                        match &needle_lc {
                            Some(n) => txt.to_lowercase().starts_with(n.as_str()),
                            None => txt.starts_with(text.as_str()),
                        }
                    });
                }
                Pseudo::EndsWith {
                    text,
                    case_insensitive,
                } => {
                    let needle_lc = case_insensitive.then(|| text.to_lowercase());
                    scored.retain(|&(s, i, _)| {
                        let txt = segs[s].elements[i].text.as_deref().unwrap_or("");
                        match &needle_lc {
                            Some(n) => txt.to_lowercase().ends_with(n.as_str()),
                            None => txt.ends_with(text.as_str()),
                        }
                    });
                }
                Pseudo::Regex {
                    pattern,
                    case_insensitive,
                    compiled,
                } => {
                    let fallback = if compiled.is_none() {
                        Some(compile_regex(pattern, !case_insensitive)?)
                    } else {
                        None
                    };
                    let re = compiled
                        .as_ref()
                        .map(|c| c.0.as_ref())
                        .or(fallback.as_ref())
                        .unwrap();
                    scored.retain(|&(s, i, _)| {
                        let txt = segs[s].elements[i].text.as_deref().unwrap_or("");
                        re.is_match(txt)
                    });
                }
                Pseudo::Empty => {
                    scored.retain(|&(s, i, _)| {
                        let seg = &segs[s];
                        let el = &seg.elements[i];
                        let text_empty = el
                            .text
                            .as_deref()
                            .map(|t| t.trim().is_empty())
                            .unwrap_or(true);
                        if !text_empty {
                            return false;
                        }
                        if el.kind == Kind::Text {
                            return true;
                        }
                        let scope = scopes_override
                            .map(|sc| sc[s].as_slice())
                            .unwrap_or(seg.scope.as_slice());
                        !scope.iter().any(|&other| {
                            other != i && el.bbox.contains_center(seg.elements[other].bbox)
                        })
                    });
                }
                Pseudo::BoolFlag { field } => {
                    scored.retain(|&(s, i, _)| {
                        resolve_bool_field(&segs[s].elements[i], field) == Some(true)
                    });
                }
                Pseudo::Not(sub) => {
                    let current_pool: Vec<(usize, usize)> =
                        scored.iter().map(|&(s, i, _)| (s, i)).collect();
                    let mut excluded: HashSet<(usize, usize)> = HashSet::new();
                    for sub_branch in &sub.branches {
                        if sub_branch.steps.len() == 1 && sub_branch.steps[0].element_type == "*" {
                            for (s, i, _) in eval_flow_compound(
                                &sub_branch.steps[0],
                                segs,
                                scopes_override,
                                Some(&current_pool),
                            )? {
                                excluded.insert((s, i));
                            }
                        } else {
                            for (s, i, _) in
                                eval_flow_steps(&sub_branch.steps, segs, scopes_override)?
                            {
                                excluded.insert((s, i));
                            }
                        }
                    }
                    scored.retain(|&(s, i, _)| !excluded.contains(&(s, i)));
                }
                Pseudo::Has(sub) => {
                    let mut next = Vec::with_capacity(scored.len());
                    for (s, i, sc) in scored {
                        let seg = &segs[s];
                        let scope = scopes_override
                            .map(|ov| ov[s].as_slice())
                            .unwrap_or(seg.scope.as_slice());
                        let c_box = seg.elements[i].bbox;
                        let child_scope: Vec<usize> = scope
                            .iter()
                            .copied()
                            .filter(|&other| {
                                other != i && c_box.contains_center(seg.elements[other].bbox)
                            })
                            .collect();
                        if child_scope.is_empty() {
                            continue;
                        }
                        let mut found_any = false;
                        for sub_branch in &sub.branches {
                            if !eval_branch(sub_branch, &seg.elements, &child_scope, &[i])?
                                .is_empty()
                            {
                                found_any = true;
                                break;
                            }
                        }
                        if found_any {
                            next.push((s, i, sc));
                        }
                    }
                    scored = next;
                }
                Pseudo::Above(sub)
                | Pseudo::Below(sub)
                | Pseudo::LeftOf(sub)
                | Pseudo::RightOf(sub) => {
                    let mut ref_cache: HashMap<usize, Option<usize>> = HashMap::new();
                    let mut next = Vec::with_capacity(scored.len());
                    for (s, i, sc) in scored {
                        let ref_opt = match ref_cache.get(&s) {
                            Some(&cached) => cached,
                            None => {
                                let seg = &segs[s];
                                let scope = scopes_override
                                    .map(|ov| ov[s].as_slice())
                                    .unwrap_or(seg.scope.as_slice());
                                let refs =
                                    select_indices_in_scope_unchecked(sub, &seg.elements, scope)?;
                                let first = refs.first().copied();
                                ref_cache.insert(s, first);
                                first
                            }
                        };
                        let Some(ref_idx) = ref_opt else {
                            continue;
                        };
                        if i == ref_idx {
                            continue;
                        }
                        let b = segs[s].elements[i].bbox;
                        let rbox = segs[s].elements[ref_idx].bbox;
                        let ok = match pseudo {
                            Pseudo::Above(_) => b.bottom <= rbox.top,
                            Pseudo::Below(_) => b.top >= rbox.bottom,
                            Pseudo::LeftOf(_) => b.x1 <= rbox.x0,
                            Pseudo::RightOf(_) => b.x0 >= rbox.x1,
                            _ => unreachable!(),
                        };
                        if ok {
                            next.push((s, i, sc));
                        }
                    }
                    scored = next;
                }
                Pseudo::Near { target, distance } => {
                    let mut ref_cache: HashMap<usize, Option<usize>> = HashMap::new();
                    let max_d = *distance;
                    let mut next = Vec::with_capacity(scored.len());
                    for (s, i, sc) in scored {
                        let ref_opt = match ref_cache.get(&s) {
                            Some(&cached) => cached,
                            None => {
                                let seg = &segs[s];
                                let scope = scopes_override
                                    .map(|ov| ov[s].as_slice())
                                    .unwrap_or(seg.scope.as_slice());
                                let refs = select_indices_in_scope_unchecked(
                                    target,
                                    &seg.elements,
                                    scope,
                                )?;
                                let first = refs.first().copied();
                                ref_cache.insert(s, first);
                                first
                            }
                        };
                        let Some(ref_idx) = ref_opt else {
                            continue;
                        };
                        let (rcx, rcy) = segs[s].elements[ref_idx].bbox.center();
                        let (cx, cy) = segs[s].elements[i].bbox.center();
                        if (cx - rcx).hypot(cy - rcy) <= max_d {
                            next.push((s, i, sc));
                        }
                    }
                    scored = next;
                }
                Pseudo::Overlaps(sub) | Pseudo::Within(sub) | Pseudo::Encloses(sub) => {
                    let mut targets_cache: HashMap<usize, Vec<usize>> = HashMap::new();
                    let mut next = Vec::with_capacity(scored.len());
                    for (s, i, sc) in scored {
                        let targets = match targets_cache.entry(s) {
                            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                            std::collections::hash_map::Entry::Vacant(v) => {
                                let seg = &segs[s];
                                let scope = scopes_override
                                    .map(|ov| ov[s].as_slice())
                                    .unwrap_or(seg.scope.as_slice());
                                v.insert(select_indices_in_scope_unchecked(
                                    sub,
                                    &seg.elements,
                                    scope,
                                )?)
                            }
                        };
                        if targets.is_empty() {
                            continue;
                        }
                        let b = segs[s].elements[i].bbox;
                        let ok = targets.iter().any(|&t| {
                            if t == i {
                                return false;
                            }
                            let tb = segs[s].elements[t].bbox;
                            match pseudo {
                                Pseudo::Overlaps(_) => b.overlaps_partial(tb),
                                Pseudo::Within(_) => tb.contains_full(b),
                                Pseudo::Encloses(_) => b.contains_full(tb),
                                _ => unreachable!(),
                            }
                        });
                        if ok {
                            next.push((s, i, sc));
                        }
                    }
                    scored = next;
                }
                Pseudo::Ocr { query, threshold } => {
                    if query.trim().is_empty() {
                        return Ok(Vec::new());
                    }
                    let mut next: Vec<(usize, usize, Option<f64>)> = Vec::new();
                    for (s, i, _) in scored {
                        let Some(raw_txt) = segs[s].elements[i].text.as_deref() else {
                            continue;
                        };
                        if raw_txt.trim().is_empty() {
                            continue;
                        }
                        let score = ocr_score(query, raw_txt);
                        if score >= *threshold {
                            next.push((s, i, Some(score)));
                        }
                    }
                    next.sort_by(|a, b| {
                        b.2.unwrap_or(0.0)
                            .total_cmp(&a.2.unwrap_or(0.0))
                            .then_with(|| a.0.cmp(&b.0))
                            .then_with(|| a.1.cmp(&b.1))
                    });
                    scored = next;
                }
                Pseudo::Innermost => {
                    let mut by_seg: HashMap<usize, Vec<usize>> = HashMap::new();
                    for &(s, i, _) in &scored {
                        by_seg.entry(s).or_default().push(i);
                    }
                    scored.retain(|&(s, i, _)| {
                        let b = segs[s].elements[i].bbox;
                        !by_seg[&s].iter().any(|&other| {
                            other != i && b.strictly_encloses(segs[s].elements[other].bbox)
                        })
                    });
                }
                Pseudo::Outermost => {
                    let mut by_seg: HashMap<usize, Vec<usize>> = HashMap::new();
                    for &(s, i, _) in &scored {
                        by_seg.entry(s).or_default().push(i);
                    }
                    scored.retain(|&(s, i, _)| {
                        let b = segs[s].elements[i].bbox;
                        !by_seg[&s].iter().any(|&other| {
                            other != i && segs[s].elements[other].bbox.strictly_encloses(b)
                        })
                    });
                }
                Pseudo::First => {
                    scored.truncate(1);
                }
                Pseudo::Last => {
                    if let Some(last) = scored.last().copied() {
                        scored = vec![last];
                    }
                }
                Pseudo::Nth(n_arg) => {
                    let n = scored.len() as isize;
                    let norm = if *n_arg < 0 { n + *n_arg } else { *n_arg };
                    if norm >= 0 && (norm as usize) < scored.len() {
                        scored = vec![scored[norm as usize]];
                    } else {
                        scored.clear();
                    }
                }
                Pseudo::Slice { start, stop, step } => {
                    scored = apply_python_slice(&scored, *start, *stop, *step);
                }
                Pseudo::Limit(lim) => {
                    scored.truncate(*lim);
                }
            },
        }
    }

    Ok(scored)
}

/// A matched element returned by [`Flow::find`] / [`Flow::find_all`], bound to its physical
/// [`Page`] and carrying a private link to its originating [`Flow`] so `.below()` / `.above()`
/// cross segment boundaries seamlessly.
#[derive(Clone, Debug)]
pub struct FlowMatch {
    page: Arc<Page>,
    page_index: Option<usize>,
    index: usize,
    flow: Flow,
    segment_index: usize,
    scope_overlap: Overlap,
}

impl FlowMatch {
    pub fn page(&self) -> &Arc<Page> {
        &self.page
    }

    pub fn page_index(&self) -> Option<usize> {
        self.page_index
    }

    pub fn segment_index(&self) -> usize {
        self.segment_index
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn element(&self) -> &Element {
        &self.page.elements[self.index]
    }

    pub fn bbox(&self) -> BBox {
        self.page.elements[self.index].bbox
    }

    /// Render this match's bounding box at *dpi* pixels per inch (requires a PDF-backed page).
    #[cfg(feature = "pdf")]
    pub fn render(&self, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        self.page.render_element(self.index, dpi)
    }

    /// Build a cross-segment [`Flow`] below this match, walking forward across segments until
    /// `opts.until` matches or `opts.size` is exhausted.
    pub fn below(&self, opts: &RegionOptions) -> Result<Flow, Error> {
        self.vertical_flow(Direction::Below, opts)
    }

    /// Build a cross-segment [`Flow`] above this match, walking backward across segments until
    /// `opts.until` matches or `opts.size` is exhausted (parts returned in reading order).
    pub fn above(&self, opts: &RegionOptions) -> Result<Flow, Error> {
        self.vertical_flow(Direction::Above, opts)
    }

    /// Build a single-segment [`Region`] to the left of this match inside its segment.
    pub fn left(&self, opts: &RegionOptions) -> Result<Region, Error> {
        self.horizontal_region(Direction::Left, opts)
    }

    /// Build a single-segment [`Region`] to the right of this match inside its segment.
    pub fn right(&self, opts: &RegionOptions) -> Result<Region, Error> {
        self.horizontal_region(Direction::Right, opts)
    }

    fn horizontal_region(&self, dir: Direction, opts: &RegionOptions) -> Result<Region, Error> {
        let seg_region = self
            .flow
            .segments
            .get(self.segment_index)
            .ok_or_else(|| {
                Error::IndexOutOfRange(format!("segment index {} out of range", self.segment_index))
            })?
            .resolve_region(&self.page)?;
        seg_region
            .direction_from_index_with_overlap(
                &self.page.elements,
                dir,
                self.index,
                opts,
                self.scope_overlap,
            )?
            .ok_or_else(|| {
                Error::InvalidArgument(format!(
                    "matched element {} has an invalid bbox",
                    self.index
                ))
            })
    }

    fn vertical_flow(&self, dir: Direction, opts: &RegionOptions) -> Result<Flow, Error> {
        if !opts.offset.is_finite() {
            return Err(Error::InvalidArgument(format!(
                "offset must be finite, got {}",
                opts.offset
            )));
        }
        if let Some(sz) = opts.size {
            if !sz.is_finite() || sz < 0.0 {
                return Err(Error::InvalidArgument(format!(
                    "size must be finite and non-negative, got {sz}"
                )));
            }
        }
        let cross = opts.cross_size.unwrap_or(CrossSize::Full);
        let seg_k_region = self
            .flow
            .segments
            .get(self.segment_index)
            .ok_or_else(|| {
                Error::IndexOutOfRange(format!("segment index {} out of range", self.segment_index))
            })?
            .resolve_region(&self.page)?;
        let first_region = seg_k_region
            .direction_from_index_with_overlap(
                &self.page.elements,
                dir,
                self.index,
                opts,
                self.scope_overlap,
            )?
            .ok_or_else(|| {
                Error::InvalidArgument(format!(
                    "matched element {} has an invalid bbox",
                    self.index
                ))
            })?;

        let mut out_segments: Vec<FlowSegment> = vec![FlowSegment {
            source: SegmentSource::Loaded(Arc::clone(&self.page)),
            page_index: self.page_index,
            crops: vec![CropOp::Region(first_region.clone())],
        }];

        // Stopped at `until` endpoint inside the starting segment
        if first_region.endpoint_idx.is_some() {
            return Ok(Flow {
                segments: Arc::new(out_segments),
            });
        }

        let hit_box = self.bbox();
        // Match single-page `build_region` (`region.rs`): `size` is measured from the far edge
        // of the anchor element (`hit_box.bottom` for Below, `hit_box.top` for Above), regardless
        // of `include_source` or `offset`.
        let mut remaining_size: Option<f64> = if let Some(sz) = opts.size {
            let consumed = match dir {
                Direction::Below => {
                    (seg_k_region.bbox.bottom - hit_box.bottom.max(seg_k_region.bbox.top)).max(0.0)
                }
                Direction::Above => {
                    (hit_box.top.min(seg_k_region.bbox.bottom) - seg_k_region.bbox.top).max(0.0)
                }
                _ => unreachable!(),
            };
            if sz <= consumed {
                return Ok(Flow {
                    segments: Arc::new(out_segments),
                });
            }
            Some(sz - consumed)
        } else {
            None
        };

        let rel_x0 = (hit_box.x0 - seg_k_region.bbox.x0).max(0.0);
        let rel_x1 = (hit_box.x1 - seg_k_region.bbox.x0).max(rel_x0);

        let indices: Vec<usize> = match dir {
            Direction::Below => ((self.segment_index + 1)..self.flow.segments.len()).collect(),
            Direction::Above => (0..self.segment_index).rev().collect(),
            _ => unreachable!(),
        };

        // Fast lazy path: with neither `until` nor `size`, keep every continuation segment lazy
        // without parsing any later pages (attaching a lazy horizontal crop when cross_size=Element).
        if opts.until.is_none() && remaining_size.is_none() {
            for j in indices {
                let mut seg = self.flow.segments[j].clone();
                if matches!(cross, CrossSize::Element) {
                    seg.crops.push(CropOp::CropX { rel_x0, rel_x1 });
                }
                out_segments.push(seg);
            }
            if matches!(dir, Direction::Above) {
                out_segments.reverse();
            }
            return Ok(Flow {
                segments: Arc::new(out_segments),
            });
        }

        for j in indices {
            if let Some(rem) = remaining_size {
                if rem <= 0.0 {
                    break;
                }
            }
            let seg_j = self.flow.resolve_segment(j)?;
            let sb = seg_j.region.bbox;
            let (cx0, cx1, x0_inc, x1_inc) = match cross {
                CrossSize::Full => (
                    sb.x0,
                    sb.x1,
                    seg_j.region.edges.x0_inc,
                    seg_j.region.edges.x1_inc,
                ),
                CrossSize::Element => {
                    let nx0 = (sb.x0 + rel_x0).min(sb.x1);
                    let nx1 = (sb.x0 + rel_x1).min(sb.x1).max(nx0);
                    let zero_cross = nx0 == nx1;
                    let mut c0_inc = true;
                    let mut c1_inc = zero_cross;
                    if nx0 <= sb.x0 {
                        c0_inc &= seg_j.region.edges.x0_inc;
                    }
                    if nx1 >= sb.x1 {
                        c1_inc &= seg_j.region.edges.x1_inc;
                    }
                    (nx0, nx1, c0_inc, c1_inc)
                }
            };

            let seg_h = sb.height().max(0.0);
            let (cand_y0, cand_y1, hits_size_cap) = match (dir, remaining_size) {
                (Direction::Below, Some(rem)) if rem < seg_h => (sb.top, sb.top + rem, true),
                (Direction::Above, Some(rem)) if rem < seg_h => (sb.bottom - rem, sb.bottom, true),
                _ => (sb.top, sb.bottom, false),
            };

            let cand_region = Region::from_bbox_with_edges(
                BBox::new(cx0, cand_y0, cx1, cand_y1)?,
                EdgeInclusivity {
                    x0_inc,
                    x1_inc,
                    y0_inc: seg_j.region.edges.y0_inc,
                    y1_inc: if hits_size_cap && matches!(dir, Direction::Below) {
                        false
                    } else {
                        seg_j.region.edges.y1_inc
                    },
                },
            );

            let mut stopped_at_until = false;
            let mut skip_empty_part = false;
            let mut final_region = cand_region.clone();

            if let Some(until_sel) = &opts.until {
                // Match single-page `build_region` (`region.rs`): allow elements whose center is
                // inside the cross-axis strip PLUS wider perpendicular crossing rules (e.g. full-
                // width table rules under `cross_size="element"`).
                let seg_members = seg_j
                    .region
                    .member_indices(&seg_j.page.elements, self.scope_overlap);
                let strip_candidates: Vec<usize> = seg_members
                    .into_iter()
                    .filter(|&idx| {
                        let el = &seg_j.page.elements[idx];
                        let eb = el.bbox;
                        let primary_ok = match dir {
                            Direction::Below => eb.top <= cand_y1,
                            Direction::Above => eb.bottom >= cand_y0,
                            _ => unreachable!(),
                        };
                        if !primary_ok {
                            return false;
                        }
                        let cx = 0.5 * (eb.x0 + eb.x1);
                        let center_in_cross = (if x0_inc { cx >= cx0 } else { cx > cx0 })
                            && (if x1_inc { cx <= cx1 } else { cx < cx1 });
                        if center_in_cross {
                            return true;
                        }
                        (eb.top == eb.bottom && eb.x0 < cx1 && eb.x1 > cx0)
                            || (el.kind == Kind::Line && eb.x0 <= cx0 && eb.x1 >= cx1)
                    })
                    .collect();

                let hits = if strip_candidates.is_empty() {
                    Vec::new()
                } else {
                    select_indices_in_scope_unchecked(
                        until_sel,
                        &seg_j.page.elements,
                        &strip_candidates,
                    )?
                };
                let best_endpoint = match dir {
                    Direction::Below => hits.into_iter().min_by(|&a, &b| {
                        seg_j.page.elements[a]
                            .bbox
                            .top
                            .total_cmp(&seg_j.page.elements[b].bbox.top)
                            .then_with(|| a.cmp(&b))
                    }),
                    Direction::Above => hits.into_iter().max_by(|&a, &b| {
                        seg_j.page.elements[a]
                            .bbox
                            .bottom
                            .total_cmp(&seg_j.page.elements[b].bbox.bottom)
                            .then_with(|| b.cmp(&a))
                    }),
                    _ => unreachable!(),
                };
                if let Some(end_idx) = best_endpoint {
                    stopped_at_until = true;
                    let eb = seg_j.page.elements[end_idx].bbox;
                    let (ry0, ry1, y0_inc, y1_inc) = match dir {
                        Direction::Below => {
                            let raw_y1 = if opts.include_endpoint {
                                eb.bottom
                            } else {
                                eb.top - opts.offset
                            };
                            let (y1, inc) = if raw_y1 <= cand_y1 {
                                (raw_y1, opts.include_endpoint)
                            } else {
                                (cand_y1, false)
                            };
                            if y1 < sb.top || (y1 == sb.top && !(seg_j.region.edges.y0_inc && inc))
                            {
                                skip_empty_part = true;
                            }
                            (sb.top, y1.max(sb.top), seg_j.region.edges.y0_inc, inc)
                        }
                        Direction::Above => {
                            let raw_y0 = if opts.include_endpoint {
                                eb.top
                            } else {
                                eb.bottom + opts.offset
                            };
                            let (y0, inc) = if raw_y0 >= cand_y0 {
                                (raw_y0, opts.include_endpoint)
                            } else {
                                (cand_y0, false)
                            };
                            if y0 > sb.bottom
                                || (y0 == sb.bottom && !(inc && seg_j.region.edges.y1_inc))
                            {
                                skip_empty_part = true;
                            }
                            (y0.min(sb.bottom), sb.bottom, inc, seg_j.region.edges.y1_inc)
                        }
                        _ => unreachable!(),
                    };
                    let mut r = Region::from_bbox_with_edges(
                        BBox::new(cx0, ry0, cx1, ry1)?,
                        EdgeInclusivity {
                            x0_inc,
                            x1_inc,
                            y0_inc,
                            y1_inc,
                        },
                    );
                    r.endpoint_idx = Some(end_idx);
                    final_region = r;
                }
            }

            if !skip_empty_part {
                if !stopped_at_until
                    && !hits_size_cap
                    && !matches!(self.flow.segments[j].source, SegmentSource::Loaded(_))
                {
                    // Keep full intermediate lazy PDF segments lazy so long multi-page scans drop
                    // each page after checking `until`/`size` instead of pinning every page in RAM.
                    let mut lazy_seg = self.flow.segments[j].clone();
                    if matches!(cross, CrossSize::Element) {
                        lazy_seg.crops.push(CropOp::CropX { rel_x0, rel_x1 });
                    }
                    out_segments.push(lazy_seg);
                } else {
                    out_segments.push(FlowSegment {
                        source: SegmentSource::Loaded(seg_j.page),
                        page_index: seg_j.page_index,
                        crops: vec![CropOp::Region(final_region)],
                    });
                }
            }

            if stopped_at_until || hits_size_cap {
                break;
            }
            if let Some(rem) = remaining_size.as_mut() {
                *rem = (*rem - seg_h).max(0.0);
            }
        }

        if matches!(dir, Direction::Above) {
            out_segments.reverse();
        }
        Ok(Flow {
            segments: Arc::new(out_segments),
        })
    }
}

#[derive(Clone, Debug)]
struct StackedSlot {
    part: FlowPart,
    cum_y: f64,
    width: f64,
    height: f64,
}

/// Virtual page created by stacking all segments of a [`Flow`] vertically in reading order.
///
/// Duck-types a single [`Page`] for downstream table extraction (`madder`) and style detection
/// (`inkcue`) while [`StackedPage::locate`] maps any stacked box back to its physical page(s).
#[derive(Clone, Debug)]
pub struct StackedPage {
    pub page: Page,
    slots: Vec<StackedSlot>,
    #[cfg(feature = "pdf")]
    pdf_parts: Option<StackedPdfParts>,
}

#[cfg(feature = "pdf")]
#[derive(Clone, Debug)]
struct StackedPdfParts {
    chars: Vec<pageful::Char>,
    page_chars: Vec<usize>,
    words: Vec<pageful::Word>,
    lines: Vec<pageful::Line>,
    rects: Vec<pageful::Rect>,
    pictures: Vec<pageful::Picture>,
    links: Vec<pageful::Link>,
}

fn clip_bbox(b: BBox, seg: BBox) -> Option<BBox> {
    let x0 = b.x0.max(seg.x0);
    let x1 = b.x1.min(seg.x1);
    let top = b.top.max(seg.top);
    let bottom = b.bottom.min(seg.bottom);
    if x1 < x0 || bottom < top {
        return None;
    }
    BBox::new(x0, top, x1, bottom).ok()
}

fn translate_bbox(b: BBox, dx: f64, dy: f64) -> Result<BBox, Error> {
    BBox::new(b.x0 + dx, b.top + dy, b.x1 + dx, b.bottom + dy)
}

fn locate_in_slot(
    part: &FlowPart,
    slot_top: f64,
    seg_w: f64,
    seg_h: f64,
    bbox: BBox,
) -> Option<FlowPart> {
    let seg = part.region.bbox;
    let slot_bottom = slot_top + seg_h;

    let ix0 = bbox.x0.max(0.0);
    let ix1 = bbox.x1.min(seg_w);
    let iy0 = bbox.top.max(slot_top);
    let iy1 = bbox.bottom.min(slot_bottom);

    let y_overlaps = if bbox.bottom > bbox.top {
        iy1 > iy0
    } else {
        iy0 <= iy1 && bbox.top >= slot_top && bbox.top <= slot_bottom
    };
    let x_overlaps = if bbox.x1 > bbox.x0 {
        ix1 > ix0
    } else {
        ix0 <= ix1 && bbox.x0 >= 0.0 && bbox.x0 <= seg_w
    };

    if !(x_overlaps && y_overlaps) {
        return None;
    }
    let phys = BBox::new(
        seg.x0 + ix0,
        seg.top + (iy0 - slot_top),
        seg.x0 + ix1,
        seg.top + (iy1 - slot_top),
    )
    .ok()?;
    Some(FlowPart {
        page: Arc::clone(&part.page),
        region: Region::from_bbox_with_edges(phys, EdgeInclusivity::CLOSED),
        page_index: part.page_index,
    })
}

impl StackedPage {
    pub fn from_parts(parts: Vec<FlowPart>) -> Result<Self, Error> {
        let mut slots = Vec::with_capacity(parts.len());
        let mut elements = Vec::new();
        let mut max_w = 0.0f64;
        let mut cum_y = 0.0f64;

        #[cfg(feature = "pdf")]
        let all_have_pdf =
            !parts.is_empty() && parts.iter().all(|p| p.page.source_page().is_some());
        #[cfg(feature = "pdf")]
        let mut chars = Vec::new();
        #[cfg(feature = "pdf")]
        let mut page_chars = Vec::new();
        #[cfg(feature = "pdf")]
        let mut words = Vec::new();
        #[cfg(feature = "pdf")]
        let mut lines = Vec::new();
        #[cfg(feature = "pdf")]
        let mut rects = Vec::new();
        #[cfg(feature = "pdf")]
        let mut pictures = Vec::new();
        #[cfg(feature = "pdf")]
        let mut links = Vec::new();

        for part in parts {
            let seg = part.region.bbox;
            let seg_w = seg.width().max(0.0);
            let seg_h = seg.height().max(0.0);
            let dx = -seg.x0;
            let dy = cum_y - seg.top;

            // Translate elements inside this segment (clipping lines and rects to segment bounds)
            let members = part
                .region
                .member_indices(&part.page.elements, Overlap::Center);
            let center_set: HashSet<usize> = members.iter().copied().collect();
            for idx in members {
                let mut el = part.page.elements[idx].clone();
                let b = if matches!(el.kind, Kind::Line | Kind::Rect) {
                    let Some(clipped) = clip_bbox(el.bbox, seg) else {
                        continue;
                    };
                    clipped
                } else {
                    el.bbox
                };
                if let Ok(shifted) = translate_bbox(b, dx, dy) {
                    el.bbox = shifted;
                    elements.push(el);
                }
            }

            // Also include any lines/rects that partially cross the segment even if center is outside
            let partial_members = part
                .region
                .member_indices(&part.page.elements, Overlap::Partial);
            for idx in partial_members {
                if center_set.contains(&idx) {
                    continue;
                }
                let el_ref = &part.page.elements[idx];
                if !matches!(el_ref.kind, Kind::Line | Kind::Rect) {
                    continue;
                }
                if let Some(clipped) = clip_bbox(el_ref.bbox, seg) {
                    if let Ok(shifted) = translate_bbox(clipped, dx, dy) {
                        let mut el = el_ref.clone();
                        el.bbox = shifted;
                        elements.push(el);
                    }
                }
            }

            #[cfg(feature = "pdf")]
            if all_have_pdf {
                if let Some(src) = part.page.source_page() {
                    let char_offset = chars.len();
                    let mut char_remap: HashMap<usize, usize> = HashMap::new();
                    for (orig_ci, c) in src.chars.iter().enumerate() {
                        let Ok(cb) = BBox::new(c.x0, c.top, c.x1, c.bottom) else {
                            continue;
                        };
                        if !part.region.contains_bbox(cb, Overlap::Center) {
                            continue;
                        }
                        let new_ci = chars.len();
                        char_remap.insert(orig_ci, new_ci);
                        chars.push(pageful::Char {
                            x0: c.x0 + dx,
                            top: c.top + dy,
                            x1: c.x1 + dx,
                            bottom: c.bottom + dy,
                            text: c.text.clone(),
                        });
                    }
                    for &orig_ci in &src.page_chars {
                        if let Some(&new_ci) = char_remap.get(&orig_ci) {
                            page_chars.push(new_ci);
                        }
                    }
                    let _ = char_offset;
                    for w in &src.words {
                        let Ok(wb) = BBox::new(w.x0, w.top, w.x1, w.bottom) else {
                            continue;
                        };
                        if !part.region.contains_bbox(wb, Overlap::Center) {
                            continue;
                        }
                        let mut nw = w.clone();
                        nw.x0 += dx;
                        nw.top += dy;
                        nw.x1 += dx;
                        nw.bottom += dy;
                        nw.chars = w
                            .chars
                            .iter()
                            .filter_map(|ci| char_remap.get(ci).copied())
                            .collect();
                        words.push(nw);
                    }
                    for l in &src.lines {
                        let Ok(lb) = BBox::new(l.x0, l.top, l.x1, l.bottom) else {
                            continue;
                        };
                        if !part.region.contains_bbox(lb, Overlap::Partial) {
                            continue;
                        }
                        if let Some(clipped) = clip_bbox(lb, seg) {
                            let mut nl = l.clone();
                            nl.x0 = clipped.x0 + dx;
                            nl.top = clipped.top + dy;
                            nl.x1 = clipped.x1 + dx;
                            nl.bottom = clipped.bottom + dy;
                            lines.push(nl);
                        }
                    }
                    for r in &src.rects {
                        let Ok(rb) = BBox::new(r.x0, r.top, r.x1, r.bottom) else {
                            continue;
                        };
                        if !part.region.contains_bbox(rb, Overlap::Partial) {
                            continue;
                        }
                        if let Some(clipped) = clip_bbox(rb, seg) {
                            let mut nr = r.clone();
                            nr.x0 = clipped.x0 + dx;
                            nr.top = clipped.top + dy;
                            nr.x1 = clipped.x1 + dx;
                            nr.bottom = clipped.bottom + dy;
                            rects.push(nr);
                        }
                    }
                    for p in &src.pictures {
                        let Ok(pb) = BBox::new(p.x0, p.top, p.x1, p.bottom) else {
                            continue;
                        };
                        if !part.region.contains_bbox(pb, Overlap::Partial) {
                            continue;
                        }
                        if let Some(clipped) = clip_bbox(pb, seg) {
                            pictures.push(pageful::Picture {
                                x0: clipped.x0 + dx,
                                top: clipped.top + dy,
                                x1: clipped.x1 + dx,
                                bottom: clipped.bottom + dy,
                            });
                        }
                    }
                    for lk in &src.links {
                        let Ok(lkb) = BBox::new(lk.x0, lk.top, lk.x1, lk.bottom) else {
                            continue;
                        };
                        if !part.region.contains_bbox(lkb, Overlap::Partial) {
                            continue;
                        }
                        if let Some(clipped) = clip_bbox(lkb, seg) {
                            links.push(pageful::Link {
                                x0: clipped.x0 + dx,
                                top: clipped.top + dy,
                                x1: clipped.x1 + dx,
                                bottom: clipped.bottom + dy,
                                url: lk.url.clone(),
                            });
                        }
                    }
                }
            }

            if seg_w > max_w {
                max_w = seg_w;
            }
            slots.push(StackedSlot {
                part,
                cum_y,
                width: seg_w,
                height: seg_h,
            });
            cum_y += seg_h;
        }

        let page = Page::new(elements, Some(max_w), Some(cum_y))?;
        Ok(Self {
            page,
            slots,
            #[cfg(feature = "pdf")]
            pdf_parts: all_have_pdf.then_some(StackedPdfParts {
                chars,
                page_chars,
                words,
                lines,
                rects,
                pictures,
                links,
            }),
        })
    }

    pub fn width(&self) -> f64 {
        self.page.width
    }

    pub fn height(&self) -> f64 {
        self.page.height
    }

    pub fn bbox(&self) -> BBox {
        BBox {
            x0: 0.0,
            top: 0.0,
            x1: self.page.width,
            bottom: self.page.height,
        }
    }

    pub fn find(&self, selector: &Selector) -> Result<Option<Match<'_>>, Error> {
        self.page.find(selector)
    }

    pub fn find_all(&self, selector: &Selector) -> Result<Vec<Match<'_>>, Error> {
        self.page.find_all(selector)
    }

    /// Map a stacked-page bounding box back to its physical `(page, region)` parts.
    pub fn locate(&self, bbox: BBox) -> Vec<FlowPart> {
        self.slots
            .iter()
            .filter_map(|s| locate_in_slot(&s.part, s.cum_y, s.width, s.height, bbox))
            .collect()
    }

    #[cfg(feature = "pdf")]
    pub fn has_pdf(&self) -> bool {
        self.pdf_parts.is_some()
    }

    #[cfg(feature = "pdf")]
    pub fn chars(&self) -> Option<&[pageful::Char]> {
        self.pdf_parts.as_ref().map(|p| p.chars.as_slice())
    }

    #[cfg(feature = "pdf")]
    pub fn page_chars(&self) -> Option<&[usize]> {
        self.pdf_parts.as_ref().map(|p| p.page_chars.as_slice())
    }

    #[cfg(feature = "pdf")]
    pub fn words(&self) -> Option<&[pageful::Word]> {
        self.pdf_parts.as_ref().map(|p| p.words.as_slice())
    }

    #[cfg(feature = "pdf")]
    pub fn lines(&self) -> Option<&[pageful::Line]> {
        self.pdf_parts.as_ref().map(|p| p.lines.as_slice())
    }

    #[cfg(feature = "pdf")]
    pub fn rects(&self) -> Option<&[pageful::Rect]> {
        self.pdf_parts.as_ref().map(|p| p.rects.as_slice())
    }

    #[cfg(feature = "pdf")]
    pub fn pictures(&self) -> Option<&[pageful::Picture]> {
        self.pdf_parts.as_ref().map(|p| p.pictures.as_slice())
    }

    #[cfg(feature = "pdf")]
    pub fn links(&self) -> Option<&[pageful::Link]> {
        self.pdf_parts.as_ref().map(|p| p.links.as_slice())
    }

    /// Render the full stacked page to RGBA pixels at *dpi* pixels per inch.
    #[cfg(feature = "pdf")]
    pub fn render(&self, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        self.render_area(self.bbox(), dpi)
    }

    /// Render the element at *index* on this stacked page at *dpi* pixels per inch.
    #[cfg(feature = "pdf")]
    pub fn render_element(&self, index: usize, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        let el = self.page.elements.get(index).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "element index {index} out of range (page has {} elements)",
                self.page.elements.len()
            ))
        })?;
        let area = crate::pdf::match_render_bbox(el, dpi)?;
        self.render_area(area, dpi)
    }

    /// Render only the segments overlapping *area* (in stacked coordinates) and composite them
    /// onto a white RGBA canvas with sub-pixel y alignment (`y_px = round((cum_y - area.top) * scale)`).
    #[cfg(feature = "pdf")]
    pub fn render_area(&self, area: BBox, dpi: f32) -> Result<pageful::ImageBuf, Error> {
        if !self.has_pdf() {
            return Err(Error::Pdf(
                "stacked page has no PDF source to render".into(),
            ));
        }
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(Error::Pdf(format!("the page cannot be drawn at {dpi} dpi")));
        }
        let scale = f64::from(dpi) / 72.0;
        let out_w = (area.width() * scale).round().max(1.0) as usize;
        let out_h = (area.height() * scale).round().max(1.0) as usize;
        let n_bytes = out_w
            .checked_mul(out_h)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::Pdf(format!("stacked render size overflows at {dpi} dpi")))?;
        let mut canvas = Vec::new();
        canvas
            .try_reserve_exact(n_bytes)
            .map_err(|_| Error::Pdf(format!("stacked render too large at {dpi} dpi")))?;
        canvas.resize(n_bytes, 255u8);

        for slot in &self.slots {
            let slot_top = slot.cum_y;
            let slot_bottom = slot.cum_y + slot.height;
            let ix0 = area.x0.max(0.0);
            let ix1 = area.x1.min(slot.width);
            let iy0 = area.top.max(slot_top);
            let iy1 = area.bottom.min(slot_bottom);
            if ix1 <= ix0 || iy1 <= iy0 {
                continue;
            }
            let seg = slot.part.region.bbox;
            let phys = BBox::new(
                seg.x0 + ix0,
                seg.top + (iy0 - slot_top),
                seg.x0 + ix1,
                seg.top + (iy1 - slot_top),
            )?;
            let strip = slot.part.page.render_area(phys, dpi)?;
            let dst_x0 = ((ix0 - area.x0) * scale).round().max(0.0) as usize;
            let dst_y0 = ((iy0 - area.top) * scale).round().max(0.0) as usize;
            let copy_w = strip.width.min(out_w.saturating_sub(dst_x0));
            let copy_h = strip.height.min(out_h.saturating_sub(dst_y0));
            for row in 0..copy_h {
                let dst_row = (dst_y0 + row) * out_w + dst_x0;
                match strip.format {
                    pageful::PixelFormat::Rgba => {
                        let s_off = row * strip.width * 4;
                        let d_off = dst_row * 4;
                        canvas[d_off..d_off + copy_w * 4]
                            .copy_from_slice(&strip.data[s_off..s_off + copy_w * 4]);
                    }
                    pageful::PixelFormat::Rgb => {
                        for col in 0..copy_w {
                            let s_off = (row * strip.width + col) * 3;
                            let d_off = (dst_row + col) * 4;
                            canvas[d_off] = strip.data[s_off];
                            canvas[d_off + 1] = strip.data[s_off + 1];
                            canvas[d_off + 2] = strip.data[s_off + 2];
                            canvas[d_off + 3] = 255;
                        }
                    }
                    pageful::PixelFormat::Gray => {
                        for col in 0..copy_w {
                            let g = strip.data[row * strip.width + col];
                            let d_off = (dst_row + col) * 4;
                            canvas[d_off] = g;
                            canvas[d_off + 1] = g;
                            canvas[d_off + 2] = g;
                            canvas[d_off + 3] = 255;
                        }
                    }
                }
            }
        }

        Ok(pageful::ImageBuf {
            width: out_w,
            height: out_h,
            format: pageful::PixelFormat::Rgba,
            data: canvas,
        })
    }
}
