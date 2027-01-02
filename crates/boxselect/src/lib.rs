//! `boxselect`: provider-agnostic 2D document selector and directional region engine.
//!
//! Pure Rust, WASM-clean (`wasm32-unknown-unknown`), with built-in PDF opening via `pageful`
//! enabled by default (disable default features with `default-features = false` for zero PDF
//! dependencies). Callers can either open PDFs directly via [`open`] / [`open_bytes`] or supply
//! positioned [`Element`] values (from `pdfplumber`, `PyMuPDF`, `pdf.js`, `hayro`, `PDFium`,
//! `Poppler`, `PDFBox`, `PdfPig`, Textract, Azure Document Intelligence, Tesseract, RapidOCR,
//! or `natural-pdf`), parse self-contained [`Selector`] strings, inspect
//! [`Selector::referenced_fields`] for lazy style enrichment, run zero-copy
//! [`Selector::select_indices`], and build directional [`Region`] crops via [`Page::find`].

pub mod ast;
pub mod color;
pub mod error;
pub mod eval;
pub mod fuzzy;
pub mod geometry;
pub mod parser;
#[cfg(feature = "pdf")]
pub mod pdf;
pub mod region;
pub mod style;

pub use ast::{
    AggregateExpr, AggregateFunc, ArithOp, AttrFilter, AttrOp, AttrValue, Branch, Clause,
    CompiledRegex, Compound, FieldSet, Pseudo, Selector,
};
pub use color::{delta_e, format_hex, parse_color, rgb_from_components, DEFAULT_COLOR_DELTA_E};
pub use error::Error;
pub use eval::{
    select_indices, select_indices_in_scope, DEFAULT_REF_TEXT_HEIGHT, NUMERIC_APPROX_RATIO,
};
pub use fuzzy::{indel_ratio, jaro_winkler_similarity, ocr_score, DEFAULT_OCR_THRESHOLD};
pub use geometry::{color_from_numeric_seq, BBox, Dir, Element, Kind, Overlap, Value};
pub use parser::{
    compile_regex, detect_unsupported_regex_feature, parse_selector, DEFAULT_NEAR_DISTANCE,
    MAX_PARSE_DEPTH,
};
#[cfg(all(feature = "pdf", not(target_arch = "wasm32")))]
pub use pdf::{open, open_with_password};
#[cfg(feature = "pdf")]
pub use pdf::{
    open_bytes, open_bytes_with_password, page_from_pageful, page_from_pageful_with_words,
    pageful_to_elements, pageful_to_elements_with_words, OpenOptions, PdfDocument,
};
pub use region::{CrossSize, Direction, EdgeInclusivity, Match, Page, Region, RegionOptions};
pub use style::{infer_style_from_font, is_opaque_font_name, strip_subset_prefix, FontStyle};

impl std::str::FromStr for Selector {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_selector(s)
    }
}

impl Selector {
    /// Parse a selector string into a compiled [`Selector`] AST.
    pub fn parse(input: &str) -> Result<Self, Error> {
        parse_selector(input)
    }

    /// Return matching element indices in deterministic caller input order
    /// (with branch-order first-occurrence deduplication for `,` unions and
    /// descending score order for `:ocr()`).
    pub fn select_indices(&self, elements: &[Element]) -> Result<Vec<usize>, Error> {
        select_indices(self, elements)
    }

    /// Return references to matching elements.
    pub fn select<'a>(&self, elements: &'a [Element]) -> Result<Vec<&'a Element>, Error> {
        let idxs = self.select_indices(elements)?;
        Ok(idxs.into_iter().map(|i| &elements[i]).collect())
    }
}
