//! Geometry, overlap semantics, and provider-agnostic `Element` data contract.
//!
//! When the `serde` feature is enabled:
//! - `BBox` deserializes from either `[x0, top, x1, bottom]` arrays or `{x0, top, x1, bottom}`
//!   objects and validates finite non-inverted edges via [`BBox::new`].
//! - `Kind` deserializes from plain strings (`"text"`, `"word"`, `"table"`, etc.) or
//!   `{"custom": "..."}` objects.
//! - `Element::color` / `Element::stroke_color` accept CSS color strings (`"#f00"`, `"red"`),
//!   scalar grey (`0.5`), 1-element grey (`[0.5]`), 3-element RGB (triples whose components all
//!   sit in `0..=1` are unit floats, so `[1, 1, 1]` / `(1, 1, 1)` is white matching pdfplumber;
//!   use `"#rrggbb"` hex strings for unambiguous 0–255 colors), and 4-element CMYK
//!   (`[0, 0, 0, 1]`); unrecognized values yield `None` rather than rejecting the page.
//! - `Element::attrs` silently skips `null` entries.

use std::collections::BTreeMap;
use std::str::FromStr;

#[cfg(feature = "serde")]
use serde::Deserialize;

use crate::error::Error;

/// Axis-aligned bounding box in top-left page coordinates (`x0 <= x1`, `top <= bottom`).
///
/// Zero-width vertical lines (`x0 == x1`) and zero-height horizontal lines
/// (`top == bottom`) are valid. All four coordinates must be finite.
#[derive(Copy, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct BBox {
    pub x0: f64,
    pub top: f64,
    pub x1: f64,
    pub bottom: f64,
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for BBox {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum RawBBox {
            Arr([f64; 4]),
            Obj {
                x0: f64,
                top: f64,
                x1: f64,
                bottom: f64,
            },
        }
        let raw = RawBBox::deserialize(deserializer)?;
        let (x0, top, x1, bottom) = match raw {
            RawBBox::Arr([x0, top, x1, bottom]) => (x0, top, x1, bottom),
            RawBBox::Obj {
                x0,
                top,
                x1,
                bottom,
            } => (x0, top, x1, bottom),
        };
        BBox::new(x0, top, x1, bottom).map_err(serde::de::Error::custom)
    }
}

/// Containment / overlap mode for `Region::select_indices` and geometric predicates.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Overlap {
    /// Element's center lies inside the container (half-open `[x0, x1) x [top, bottom)`).
    #[default]
    Center,
    /// Element's entire box lies inside the container (flush edges allowed).
    Full,
    /// Element overlaps the container with positive area (or zero-thickness line crossing).
    Partial,
}

impl FromStr for Overlap {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "center" => Ok(Overlap::Center),
            "full" => Ok(Overlap::Full),
            "partial" => Ok(Overlap::Partial),
            other => Err(Error::InvalidArgument(format!(
                "invalid overlap mode {other:?}; expected 'center', 'full', or 'partial'"
            ))),
        }
    }
}

impl BBox {
    /// Construct a validated bounding box with finite ordered edges.
    pub fn new(x0: f64, top: f64, x1: f64, bottom: f64) -> Result<Self, Error> {
        if !(x0.is_finite() && top.is_finite() && x1.is_finite() && bottom.is_finite()) {
            return Err(Error::InvalidBBox(format!(
                "coordinates must be finite, got ({x0}, {top}, {x1}, {bottom})"
            )));
        }
        if x1 < x0 || bottom < top {
            return Err(Error::InvalidBBox(format!(
                "inverted edges: ({x0}, {top}, {x1}, {bottom})"
            )));
        }
        Ok(Self {
            x0,
            top,
            x1,
            bottom,
        })
    }

    /// Rescale a normalized `[0, 1]` bounding box (e.g. AWS Textract) into physical
    /// page coordinates `(page_width, page_height)` so non-square aspect ratios
    /// preserve true center distances in `:near(...)`.
    pub fn from_normalized(
        x0: f64,
        top: f64,
        x1: f64,
        bottom: f64,
        page_width: f64,
        page_height: f64,
    ) -> Result<Self, Error> {
        if !(page_width.is_finite()
            && page_height.is_finite()
            && page_width > 0.0
            && page_height > 0.0)
        {
            return Err(Error::InvalidBBox(format!(
                "page dimensions must be positive finite numbers, got ({page_width}, {page_height})"
            )));
        }
        Self::new(
            x0 * page_width,
            top * page_height,
            x1 * page_width,
            bottom * page_height,
        )
    }

    #[inline]
    pub fn width(self) -> f64 {
        self.x1 - self.x0
    }

    #[inline]
    pub fn height(self) -> f64 {
        self.bottom - self.top
    }

    #[inline]
    pub fn area(self) -> f64 {
        self.width() * self.height()
    }

    #[inline]
    pub fn center(self) -> (f64, f64) {
        (0.5 * (self.x0 + self.x1), 0.5 * (self.top + self.bottom))
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.x0.is_finite()
            && self.top.is_finite()
            && self.x1.is_finite()
            && self.bottom.is_finite()
            && self.x1 >= self.x0
            && self.bottom >= self.top
    }

    /// Half-open center-in-box containment `[x0, x1) x [top, bottom)`.
    /// Adjacent cells split at `x = 100` never double-claim a word centered at `x = 100`.
    #[inline]
    pub fn contains_center(self, inner: BBox) -> bool {
        let (cx, cy) = inner.center();
        cx >= self.x0 && cx < self.x1 && cy >= self.top && cy < self.bottom
    }

    /// Full-box containment (flush edges allowed).
    #[inline]
    pub fn contains_full(self, inner: BBox) -> bool {
        self.x0 <= inner.x0
            && self.top <= inner.top
            && self.x1 >= inner.x1
            && self.bottom >= inner.bottom
    }

    /// Strict full-box containment (all four edges inside or flush, at least one strictly inset).
    /// Forms a strict partial order used by `:innermost` and `:outermost`.
    #[inline]
    pub fn strictly_encloses(self, inner: BBox) -> bool {
        self.contains_full(inner)
            && (self.x0 < inner.x0
                || self.top < inner.top
                || self.x1 > inner.x1
                || self.bottom > inner.bottom)
    }

    /// Positive-area intersection, excluding edge-only contact and zero-area points.
    /// Zero-thickness horizontal/vertical line segments (positive length along one axis)
    /// count when they pass strictly through the other box or cross a perpendicular rule.
    #[inline]
    pub fn overlaps_partial(self, other: BBox) -> bool {
        if !self.is_valid() || !other.is_valid() {
            return false;
        }
        let x_overlap = self.x0.max(other.x0) < self.x1.min(other.x1);
        let y_overlap = self.top.max(other.top) < self.bottom.min(other.bottom);
        if x_overlap && y_overlap {
            return true;
        }
        let self_h = self.top == self.bottom && self.x1 > self.x0;
        let other_h = other.top == other.bottom && other.x1 > other.x0;
        let self_v = self.x0 == self.x1 && self.bottom > self.top;
        let other_v = other.x0 == other.x1 && other.bottom > other.top;

        // Horizontal line segment crossing a box vertically
        if self_h && other.top < self.top && self.top < other.bottom && x_overlap {
            return true;
        }
        if other_h && self.top < other.top && other.top < self.bottom && x_overlap {
            return true;
        }
        // Vertical line segment crossing a box horizontally
        if self_v && other.x0 < self.x0 && self.x0 < other.x1 && y_overlap {
            return true;
        }
        if other_v && self.x0 < other.x0 && other.x0 < self.x1 && y_overlap {
            return true;
        }
        // Perpendicular zero-thickness lines crossing in a `+`
        if self_h
            && other_v
            && self.x0 < other.x0
            && other.x0 < self.x1
            && other.top < self.top
            && self.top < other.bottom
        {
            return true;
        }
        if other_h
            && self_v
            && other.x0 < self.x0
            && self.x0 < other.x1
            && self.top < other.top
            && other.top < self.bottom
        {
            return true;
        }
        false
    }

    /// Test `inner` against `self` under the given [`Overlap`] mode.
    #[inline]
    pub fn matches_overlap(self, inner: BBox, mode: Overlap) -> bool {
        match mode {
            Overlap::Center => self.contains_center(inner),
            Overlap::Full => self.contains_full(inner),
            Overlap::Partial => self.overlaps_partial(inner),
        }
    }
}

impl From<[f64; 4]> for BBox {
    fn from(b: [f64; 4]) -> Self {
        Self {
            x0: b[0],
            top: b[1],
            x1: b[2],
            bottom: b[3],
        }
    }
}

impl From<BBox> for [f64; 4] {
    fn from(b: BBox) -> Self {
        [b.x0, b.top, b.x1, b.bottom]
    }
}

/// Element category on a 2D document page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    Line,
    Rect,
    Image,
    Custom(String),
}

#[cfg(feature = "serde")]
impl serde::Serialize for Kind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.canonical_name())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Kind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum RawKind {
            Str(String),
            CustomObj { custom: String },
        }
        match RawKind::deserialize(deserializer)? {
            RawKind::Str(s) => Ok(Kind::from_type_str(&s)),
            RawKind::CustomObj { custom } => Ok(Kind::from_type_str(&custom)),
        }
    }
}

impl Kind {
    /// Parse a selector element-type token into a `Kind`.
    pub fn from_type_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "text" | "word" | "char" => Kind::Text,
            "line" => Kind::Line,
            "rect" => Kind::Rect,
            "image" => Kind::Image,
            other => Kind::Custom(other.to_string()),
        }
    }

    /// True if this element matches a selector type string (e.g. `"text"`, `"*"`, `"any"`).
    pub fn matches_selector_type(&self, selector_type: &str) -> bool {
        let st = selector_type.trim();
        if st.is_empty() || st == "*" || st.eq_ignore_ascii_case("any") {
            return true;
        }
        match self {
            Kind::Text => {
                st.eq_ignore_ascii_case("text")
                    || st.eq_ignore_ascii_case("word")
                    || st.eq_ignore_ascii_case("char")
            }
            Kind::Line => st.eq_ignore_ascii_case("line"),
            Kind::Rect => st.eq_ignore_ascii_case("rect"),
            Kind::Image => st.eq_ignore_ascii_case("image"),
            Kind::Custom(name) => name.eq_ignore_ascii_case(st),
        }
    }

    pub fn canonical_name(&self) -> &str {
        match self {
            Kind::Text => "text",
            Kind::Line => "line",
            Kind::Rect => "rect",
            Kind::Image => "image",
            Kind::Custom(s) => s.as_str(),
        }
    }
}

/// Text writing direction when supplied by a provider (`pdf.js`, PDFBox, pdfplumber).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Dir {
    Ltr,
    Rtl,
    Vertical,
}

impl Dir {
    pub fn as_str(self) -> &'static str {
        match self {
            Dir::Ltr => "ltr",
            Dir::Rtl => "rtl",
            Dir::Vertical => "vertical",
        }
    }
}

impl FromStr for Dir {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ltr" => Ok(Dir::Ltr),
            "rtl" => Ok(Dir::Rtl),
            "vertical" | "ttb" | "btt" => Ok(Dir::Vertical),
            other => Err(Error::InvalidArgument(format!(
                "invalid direction {other:?}; expected 'ltr', 'rtl', 'vertical', 'ttb', or 'btt'"
            ))),
        }
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Dir {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        s.parse::<Dir>().map_err(serde::de::Error::custom)
    }
}

/// Dynamic attribute value stored in `Element::attrs`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(untagged))]
pub enum Value {
    Bool(bool),
    Number(f64),
    String(String),
    Color([u8; 3]),
}

/// Convert a dynamic numeric sequence (1-channel grey, 3-channel RGB, or 4-channel unit CMYK)
/// from JS/JSON/Python into `[u8; 3]`.
pub fn color_from_numeric_seq(v: &[f64]) -> Option<[u8; 3]> {
    match v.len() {
        1 => crate::color::rgb_from_components(v, (0.0..=1.0).contains(&v[0])),
        3 => {
            let unit_rgb = v.iter().all(|&x| (0.0..=1.0).contains(&x));
            crate::color::rgb_from_components(v, unit_rgb)
        }
        4 => crate::color::rgb_from_components(v, true),
        _ => None,
    }
}

#[cfg(feature = "serde")]
fn serialize_opt_color<S>(color: &Option<[u8; 3]>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match color {
        Some(rgb) => serializer.serialize_str(&crate::color::format_hex(*rgb)),
        None => serializer.serialize_none(),
    }
}

#[cfg(feature = "serde")]
fn deserialize_opt_color<'de, D>(deserializer: D) -> Result<Option<[u8; 3]>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum RawColor {
        #[allow(dead_code)]
        Bool(bool),
        Str(String),
        Scalar(f64),
        Seq(Vec<f64>),
    }
    let opt = Option::<RawColor>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw {
        RawColor::Bool(_) => Ok(None),
        RawColor::Str(s) => Ok(crate::color::parse_color(&s).ok()),
        RawColor::Scalar(g) => Ok(color_from_numeric_seq(&[g])),
        RawColor::Seq(v) => Ok(color_from_numeric_seq(&v)),
    }
}

#[cfg(feature = "serde")]
fn deserialize_attrs<'de, D>(deserializer: D) -> Result<BTreeMap<String, Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<BTreeMap<String, Option<Value>>>::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| v.map(|val| (k, val)))
        .collect())
}

#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ExtraField {
    Bool(bool),
    Number(f64),
    String(String),
    Other(serde::de::IgnoredAny),
}

#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
struct RawElement {
    kind: Kind,
    bbox: BBox,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    font: Option<String>,
    #[serde(default)]
    fontname: Option<String>,
    #[serde(default)]
    size: Option<f64>,
    #[serde(default)]
    bold: Option<bool>,
    #[serde(default)]
    italic: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_color")]
    color: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_color")]
    fill_color: Option<[u8; 3]>,
    #[serde(
        default,
        rename = "fillColor",
        deserialize_with = "deserialize_opt_color"
    )]
    fill_color_camel: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_color")]
    fill: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_color")]
    stroke_color: Option<[u8; 3]>,
    #[serde(
        default,
        rename = "strokeColor",
        deserialize_with = "deserialize_opt_color"
    )]
    stroke_color_camel: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_color")]
    stroke: Option<[u8; 3]>,
    #[serde(default)]
    filled: Option<bool>,
    #[serde(default)]
    stroked: Option<bool>,
    #[serde(default)]
    linewidth: Option<f64>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    direction: Option<Dir>,
    #[serde(default)]
    confidence: Option<f64>,
    #[serde(default)]
    underline: Option<bool>,
    #[serde(default)]
    underlined: Option<bool>,
    #[serde(default)]
    strike: Option<bool>,
    #[serde(default)]
    strikethrough: Option<bool>,
    #[serde(default)]
    highlight: Option<bool>,
    #[serde(default)]
    highlighted: Option<bool>,
    #[serde(default)]
    checked: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_attrs")]
    attrs: BTreeMap<String, Value>,
    #[serde(flatten)]
    extra: BTreeMap<String, ExtraField>,
}

#[cfg(feature = "serde")]
impl From<RawElement> for Element {
    fn from(raw: RawElement) -> Self {
        let mut attrs = raw.attrs;
        let top_flags = [
            ("underline", raw.underline.or(raw.underlined)),
            ("strike", raw.strike.or(raw.strikethrough)),
            ("highlight", raw.highlight.or(raw.highlighted)),
            ("checked", raw.checked),
        ];
        for (key, val) in top_flags {
            if let Some(b) = val {
                attrs.entry(key.to_string()).or_insert(Value::Bool(b));
            }
        }
        for (key, val) in raw.extra {
            let parsed = match val {
                ExtraField::Bool(b) => Some(Value::Bool(b)),
                ExtraField::Number(n) if n.is_finite() => Some(Value::Number(n)),
                ExtraField::String(s) => Some(Value::String(s)),
                ExtraField::Number(_) | ExtraField::Other(_) => None,
            };
            if let Some(v) = parsed {
                attrs.entry(key).or_insert(v);
            }
        }
        Self {
            kind: raw.kind,
            bbox: raw.bbox,
            text: raw.text,
            font: raw.font.or(raw.fontname),
            size: raw.size,
            bold: raw.bold,
            italic: raw.italic,
            color: raw
                .color
                .or(raw.fill_color)
                .or(raw.fill_color_camel)
                .or(raw.fill),
            stroke_color: raw
                .stroke_color
                .or(raw.stroke_color_camel)
                .or(raw.stroke),
            filled: raw.filled,
            stroked: raw.stroked,
            linewidth: raw.linewidth,
            source: raw.source,
            direction: raw.direction,
            confidence: raw.confidence,
            attrs,
        }
    }
}

/// A positioned element on a 2D document page.
///
/// Only `kind` and `bbox` are required. Every style and provider-specific field
/// is optional (`None` = unknown / not supplied by the provider).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(from = "RawElement"))]
pub struct Element {
    pub kind: Kind,
    pub bbox: BBox,

    pub text: Option<String>,
    pub font: Option<String>,
    pub size: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_opt_color"))]
    pub color: Option<[u8; 3]>,
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_opt_color"))]
    pub stroke_color: Option<[u8; 3]>,
    pub filled: Option<bool>,
    pub stroked: Option<bool>,
    pub linewidth: Option<f64>,
    pub source: Option<String>,
    pub direction: Option<Dir>,
    pub confidence: Option<f64>,

    pub attrs: BTreeMap<String, Value>,
}

impl Element {
    /// Create a minimal element with only `kind` and `bbox`.
    pub fn new(kind: Kind, bbox: BBox) -> Self {
        Self {
            kind,
            bbox,
            text: None,
            font: None,
            size: None,
            bold: None,
            italic: None,
            color: None,
            stroke_color: None,
            filled: None,
            stroked: None,
            linewidth: None,
            source: None,
            direction: None,
            confidence: None,
            attrs: BTreeMap::new(),
        }
    }

    /// Convenience constructor for a text element.
    pub fn text(bbox: BBox, text: impl Into<String>) -> Self {
        let mut el = Self::new(Kind::Text, bbox);
        el.text = Some(text.into());
        el
    }

    /// Resolve orientation once: explicit `attrs` (`horizontal` / `vertical`) take precedence
    /// over geometry so an element can never be simultaneously horizontal and vertical.
    fn orientation_horizontal(&self) -> Option<bool> {
        if let Some(Value::Bool(b)) = self
            .attrs
            .get("horizontal")
            .or_else(|| self.attrs.get("is_horizontal"))
        {
            return Some(*b);
        }
        if let Some(Value::Bool(b)) = self
            .attrs
            .get("vertical")
            .or_else(|| self.attrs.get("is_vertical"))
        {
            return Some(!*b);
        }
        match self.kind {
            Kind::Line => Some(self.bbox.width() >= self.bbox.height()),
            Kind::Text => match self.direction {
                Some(Dir::Vertical) => Some(false),
                Some(Dir::Ltr | Dir::Rtl) => Some(true),
                None => None,
            },
            _ => None,
        }
    }

    /// True if this element is horizontal (explicit attr, `Line` with `width >= height`,
    /// or `Text` with `ltr`/`rtl` direction).
    pub fn is_horizontal(&self) -> Option<bool> {
        self.orientation_horizontal()
    }

    /// True if this element is vertical (exact inverse of [`Element::is_horizontal`]).
    pub fn is_vertical(&self) -> Option<bool> {
        self.orientation_horizontal().map(|h| !h)
    }

    /// Look up an optional boolean style/decoration flag from `attrs` using canonical + alias keys.
    pub fn attr_bool(&self, key: &str) -> Option<bool> {
        let aliases: &[&str] = match key {
            "underline" | "underlined" => &["underline", "underlined"],
            "strike" | "strikethrough" | "strikeout" => &["strike", "strikethrough", "strikeout"],
            "highlight" | "highlighted" | "is_highlighted" => {
                &["highlight", "highlighted", "is_highlighted"]
            }
            "checked" | "is_checked" => &["checked", "is_checked"],
            other => {
                return match self.attrs.get(other) {
                    Some(Value::Bool(b)) => Some(*b),
                    _ => None,
                };
            }
        };
        for alias in aliases {
            if let Some(Value::Bool(b)) = self.attrs.get(*alias) {
                return Some(*b);
            }
        }
        None
    }
}
