//! Typed errors for `boxselect`.
//!
//! `UnsupportedRegexFeature` is intentionally distinct from `InvalidRegex` so hosts
//! like `natural-pdf` can route lookaround/backreference queries to a compatibility
//! fallback while surfacing genuine syntax errors immediately.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    Parse(String),
    InvalidBBox(String),
    InvalidColor(String),
    InvalidBoolean { attr: String, value: String },
    InvalidRegex { pattern: String, detail: String },
    UnsupportedRegexFeature { pattern: String, detail: String },
    InvalidArgument(String),
    Pdf(String),
    IndexOutOfRange(String),
}

impl Error {
    /// Stable machine-readable error code exposed across Rust, Python, and JS/WASM.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Parse(_) => "parse_error",
            Error::InvalidBBox(_) => "invalid_bbox",
            Error::InvalidColor(_) => "invalid_color",
            Error::InvalidBoolean { .. } => "invalid_boolean",
            Error::InvalidRegex { .. } => "invalid_regex",
            Error::UnsupportedRegexFeature { .. } => "unsupported_regex_feature",
            Error::InvalidArgument(_) => "invalid_argument",
            Error::Pdf(_) => "pdf_error",
            Error::IndexOutOfRange(_) => "index_out_of_range",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse(msg) => write!(f, "selector parse error: {msg}"),
            Error::InvalidBBox(msg) => write!(f, "invalid bounding box: {msg}"),
            Error::InvalidColor(msg) => write!(f, "invalid color: {msg}"),
            Error::InvalidBoolean { attr, value } => {
                write!(
                    f,
                    "invalid boolean value {value:?} for attribute {attr:?} (expected true or false)"
                )
            }
            Error::InvalidRegex { pattern, detail } => {
                write!(f, "invalid regex {pattern:?}: {detail}")
            }
            Error::UnsupportedRegexFeature { pattern, detail } => {
                write!(f, "unsupported regex feature in {pattern:?}: {detail}")
            }
            Error::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            Error::Pdf(msg) => write!(f, "{msg}"),
            Error::IndexOutOfRange(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for Error {}
