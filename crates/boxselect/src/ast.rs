//! Serializable Selector AST and recursive `referenced_fields()` introspection.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Parsed selector consisting of one or more comma-separated OR branches.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Selector {
    pub raw: String,
    pub branches: Vec<Branch>,
}

/// A single selector branch consisting of one or more `>`-chained compounds
/// (e.g. `rect[tag="table"] > text[size>=12]:bold`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Branch {
    pub steps: Vec<Compound>,
}

/// A single clause inside a [`Compound`] selector, stored in written left-to-right order.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(tag = "clause", content = "value", rename_all = "snake_case")
)]
pub enum Clause {
    Attr(AttrFilter),
    Pseudo(Pseudo),
}

/// A single compound selector step (e.g. `text[size>=12]:bold:below(text:contains("Total"))`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Compound {
    /// Element type token (`"text"`, `"line"`, `"rect"`, `"image"`, `"*"`, or custom).
    pub element_type: String,
    /// Ordered attribute filters and pseudo-classes evaluated strictly left-to-right.
    pub clauses: Vec<Clause>,
}

impl Compound {
    /// Iterate over all [`AttrFilter`] clauses in written order.
    pub fn attributes(&self) -> impl Iterator<Item = &AttrFilter> {
        self.clauses.iter().filter_map(|c| match c {
            Clause::Attr(a) => Some(a),
            Clause::Pseudo(_) => None,
        })
    }

    /// Iterate over all [`Pseudo`] clauses in written order.
    pub fn pseudos(&self) -> impl Iterator<Item = &Pseudo> {
        self.clauses.iter().filter_map(|c| match c {
            Clause::Pseudo(p) => Some(p),
            Clause::Attr(_) => None,
        })
    }
}

/// Attribute comparison operator.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum AttrOp {
    /// `[attr]` — field is present and, for boolean fields, `true`.
    Exists,
    /// `[!attr]` — field is absent / unknown (`None`).
    NotExists,
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    /// `*=` substring contains.
    Contains,
    /// `^=` prefix match.
    StartsWith,
    /// `$=` suffix match.
    EndsWith,
    /// `~=` approximate match (Delta-E color closeness, ±0.5 shared text height on origin
    /// coordinates `x0`/`x1`/`top`/`bottom`, ±10% on scalar/extent numbers, or OCR-tolerant text).
    Approx,
}

/// Attribute filter `[name]` / `[!name]` / `[name op value (i|s)]`.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AttrFilter {
    pub name: String,
    pub op: AttrOp,
    pub value: Option<AttrValue>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub case_insensitive: bool,
    /// Original unquoted token text when `value` parsed as `AttrValue::Number`, so
    /// leading-zero custom string attributes like `[code=007]` match `"007"`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub raw_value: Option<String>,
    /// Pre-parsed color RGB when `name` is a color field and `value` is a color string.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub parsed_color: Option<[u8; 3]>,
}

impl PartialEq for AttrFilter {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.op == other.op
            && self.value == other.value
            && self.case_insensitive == other.case_insensitive
            && self.raw_value == other.raw_value
    }
}

/// Right-hand side of an attribute comparison.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(tag = "kind", content = "value", rename_all = "snake_case")
)]
pub enum AttrValue {
    Bool(bool),
    Number(f64),
    String(String),
    Aggregate(AggregateExpr),
}

/// Supported aggregate functions in attribute expressions (`min()`, `max()`, etc.).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum AggregateFunc {
    Min,
    Max,
    Avg,
    Median,
    Mode,
    ClosestColor(String),
}

/// Arithmetic operator applied to an aggregate result (`max()*0.9`, `min()+2`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
}

/// Aggregate function with optional scalar arithmetic (`agg op rhs` or `lhs op agg`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AggregateExpr {
    pub func: AggregateFunc,
    pub arith: Option<(ArithOp, f64, bool)>,
}

/// Compiled regex wrapper that compares by pattern string and skips serde serialization.
#[derive(Clone, Debug)]
pub struct CompiledRegex(pub Arc<regex::Regex>);

impl PartialEq for CompiledRegex {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}

/// Canonical pseudo-class clause on a compound step.
#[derive(Clone, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(tag = "name", content = "args", rename_all = "kebab-case")
)]
pub enum Pseudo {
    Contains {
        text: String,
        #[cfg_attr(feature = "serde", serde(default))]
        case_insensitive: bool,
    },
    StartsWith {
        text: String,
        #[cfg_attr(feature = "serde", serde(default))]
        case_insensitive: bool,
    },
    EndsWith {
        text: String,
        #[cfg_attr(feature = "serde", serde(default))]
        case_insensitive: bool,
    },
    Regex {
        pattern: String,
        #[cfg_attr(feature = "serde", serde(default))]
        case_insensitive: bool,
        #[cfg_attr(feature = "serde", serde(skip))]
        compiled: Option<CompiledRegex>,
    },
    Ocr {
        query: String,
        threshold: f64,
    },
    Empty,
    BoolFlag {
        field: String,
    },
    Above(Box<Selector>),
    Below(Box<Selector>),
    LeftOf(Box<Selector>),
    RightOf(Box<Selector>),
    Near {
        target: Box<Selector>,
        distance: f64,
    },
    /// Symmetric positive-area bbox overlap (or zero-thickness line crossing) against any match.
    Overlaps(Box<Selector>),
    /// Candidate box fully inside any matching target box (flush edges allowed, excludes self).
    Within(Box<Selector>),
    /// Candidate box fully encloses any matching target box (flush edges allowed, excludes self).
    Encloses(Box<Selector>),
    /// Relational containment predicate `:has(> ...)` evaluated inside the candidate's scope.
    Has(Box<Selector>),
    /// Set complement within the current candidate pool / enclosing scope.
    Not(Box<Selector>),
    /// Keep every match that strictly encloses no other match (strict full-box containment).
    Innermost,
    /// Keep every match strictly enclosed by no other match (strict full-box containment).
    Outermost,
    First,
    Last,
    Nth(isize),
    Slice {
        start: Option<isize>,
        stop: Option<isize>,
        step: Option<isize>,
    },
    Limit(usize),
}

impl PartialEq for Pseudo {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Contains {
                    text: t1,
                    case_insensitive: c1,
                },
                Self::Contains {
                    text: t2,
                    case_insensitive: c2,
                },
            ) => t1 == t2 && c1 == c2,
            (
                Self::StartsWith {
                    text: t1,
                    case_insensitive: c1,
                },
                Self::StartsWith {
                    text: t2,
                    case_insensitive: c2,
                },
            ) => t1 == t2 && c1 == c2,
            (
                Self::EndsWith {
                    text: t1,
                    case_insensitive: c1,
                },
                Self::EndsWith {
                    text: t2,
                    case_insensitive: c2,
                },
            ) => t1 == t2 && c1 == c2,
            (
                Self::Regex {
                    pattern: p1,
                    case_insensitive: c1,
                    ..
                },
                Self::Regex {
                    pattern: p2,
                    case_insensitive: c2,
                    ..
                },
            ) => p1 == p2 && c1 == c2,
            (
                Self::Ocr {
                    query: q1,
                    threshold: t1,
                },
                Self::Ocr {
                    query: q2,
                    threshold: t2,
                },
            ) => q1 == q2 && t1 == t2,
            (Self::Empty, Self::Empty) => true,
            (Self::BoolFlag { field: f1 }, Self::BoolFlag { field: f2 }) => f1 == f2,
            (Self::Above(a), Self::Above(b))
            | (Self::Below(a), Self::Below(b))
            | (Self::LeftOf(a), Self::LeftOf(b))
            | (Self::RightOf(a), Self::RightOf(b))
            | (Self::Overlaps(a), Self::Overlaps(b))
            | (Self::Within(a), Self::Within(b))
            | (Self::Encloses(a), Self::Encloses(b))
            | (Self::Has(a), Self::Has(b))
            | (Self::Not(a), Self::Not(b)) => a == b,
            (
                Self::Near {
                    target: t1,
                    distance: d1,
                },
                Self::Near {
                    target: t2,
                    distance: d2,
                },
            ) => t1 == t2 && d1 == d2,
            (Self::Innermost, Self::Innermost)
            | (Self::Outermost, Self::Outermost)
            | (Self::First, Self::First)
            | (Self::Last, Self::Last) => true,
            (Self::Nth(a), Self::Nth(b)) => a == b,
            (
                Self::Slice {
                    start: s1,
                    stop: e1,
                    step: k1,
                },
                Self::Slice {
                    start: s2,
                    stop: e2,
                    step: k2,
                },
            ) => s1 == s2 && e1 == e2 && k1 == k2,
            (Self::Limit(a), Self::Limit(b)) => a == b,
            _ => false,
        }
    }
}

fn canonical_builtin_field(lower: &str) -> Option<&'static str> {
    Some(match lower {
        "x0" => "x0",
        "top" => "top",
        "x1" => "x1",
        "bottom" => "bottom",
        "width" => "width",
        "height" => "height",
        "area" => "area",
        "text" => "text",
        "font" | "fontname" | "font_name" => "font",
        "size" => "size",
        "bold" => "bold",
        "italic" => "italic",
        "color" | "fill_color" | "fill" | "non_stroking_color" => "color",
        "stroke_color" | "stroking_color" | "stroke" => "stroke_color",
        "filled" => "filled",
        "stroked" => "stroked",
        "linewidth" => "linewidth",
        "source" => "source",
        "direction" => "direction",
        "confidence" => "confidence",
        "horizontal" | "is_horizontal" => "horizontal",
        "vertical" | "is_vertical" => "vertical",
        "underline" | "underlined" => "underline",
        "strike" | "strikethrough" | "strikeout" => "strike",
        "highlight" | "highlighted" | "is_highlighted" => "highlight",
        "checked" | "is_checked" => "checked",
        _ => return None,
    })
}

/// Canonical field name normalization (zero-allocation for already-lowercase names).
pub fn canonical_field_name(name: &str) -> Cow<'_, str> {
    let trimmed = name.trim();
    if !trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        if let Some(canon) = canonical_builtin_field(trimmed) {
            return Cow::Borrowed(canon);
        }
        return Cow::Borrowed(trimmed);
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(canon) = canonical_builtin_field(&lower) {
        Cow::Borrowed(canon)
    } else {
        Cow::Owned(lower)
    }
}

/// Set of canonical element fields referenced anywhere in a compiled [`Selector`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FieldSet(pub BTreeSet<String>);

impl FieldSet {
    pub fn contains(&self, field: &str) -> bool {
        self.0.contains(canonical_field_name(field).as_ref())
    }

    /// True if the selector references any text-decoration/style boolean flag
    /// (`bold`, `italic`, `underline`, `strike`, `highlight`). Excludes font name,
    /// font size, and color fields.
    pub fn has_any_style(&self) -> bool {
        ["bold", "italic", "underline", "strike", "highlight"]
            .iter()
            .any(|f| self.0.contains(*f))
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl Selector {
    /// Return every canonical field/style attribute referenced anywhere in this selector,
    /// walking all branches, `>` steps, `:has(> ...)`, `:not(...)`, and spatial references.
    pub fn referenced_fields(&self) -> FieldSet {
        let mut fields = BTreeSet::new();
        self.collect_fields(&mut fields);
        FieldSet(fields)
    }

    pub(crate) fn collect_fields(&self, out: &mut BTreeSet<String>) {
        for branch in &self.branches {
            if branch.steps.len() > 1 {
                out.insert("bbox".into());
            }
            for step in &branch.steps {
                step.collect_fields(out);
            }
        }
    }
}

impl Compound {
    fn collect_fields(&self, out: &mut BTreeSet<String>) {
        for clause in &self.clauses {
            match clause {
                Clause::Attr(attr) => {
                    out.insert(canonical_field_name(&attr.name).into_owned());
                }
                Clause::Pseudo(pseudo) => match pseudo {
                    Pseudo::Contains { .. }
                    | Pseudo::StartsWith { .. }
                    | Pseudo::EndsWith { .. }
                    | Pseudo::Regex { .. }
                    | Pseudo::Ocr { .. }
                    | Pseudo::Empty => {
                        out.insert("text".into());
                    }
                    Pseudo::BoolFlag { field } => {
                        out.insert(canonical_field_name(field).into_owned());
                    }
                    Pseudo::Above(sub)
                    | Pseudo::Below(sub)
                    | Pseudo::LeftOf(sub)
                    | Pseudo::RightOf(sub)
                    | Pseudo::Near { target: sub, .. }
                    | Pseudo::Overlaps(sub)
                    | Pseudo::Within(sub)
                    | Pseudo::Encloses(sub)
                    | Pseudo::Has(sub) => {
                        out.insert("bbox".into());
                        sub.collect_fields(out);
                    }
                    Pseudo::Not(sub) => {
                        sub.collect_fields(out);
                    }
                    Pseudo::Innermost | Pseudo::Outermost => {
                        out.insert("bbox".into());
                    }
                    Pseudo::First
                    | Pseudo::Last
                    | Pseudo::Nth(_)
                    | Pseudo::Slice { .. }
                    | Pseudo::Limit(_) => {}
                },
            }
        }
    }
}
