//! Hand-written recursive-descent parser for self-contained 2D document selectors.
//!
//! Grammar highlights:
//! - Comma `,` is top-level OR (`|` raises a helpful parse error advising `,`).
//! - `>` is center-in-box containment (`rect > text`, `rect > rect > text`); bare whitespace
//!   between selectors (`rect text`) raises an explicit parse error advising `>`.
//! - Attributes support `~=` (approximate color/numeric/text match)
//!   and CSS4 `[attr="val" i]` case-insensitive flags.
//! - `:has(> ...)` requires an explicit leading `>` on each branch.
//! - `:near(sel[, dist])` parses a trailing bare number as distance (`:near(rect, line, 80)`
//!   works; `:near(rect, 80, 90)` is rejected).
//! - `:regex(...)` compiles once at parse time (`Arc<Regex>`) and distinguishes
//!   `UnsupportedRegexFeature` (including Python `(?P=name)`) from `InvalidRegex`.
//! - Bounded recursion depth (`MAX_PARSE_DEPTH = 64`) prevents stack overflow on hostile input.

use std::sync::Arc;

use crate::ast::{
    canonical_field_name, AggregateExpr, AggregateFunc, ArithOp, AttrFilter, AttrOp, AttrValue,
    Branch, Clause, CompiledRegex, Compound, Pseudo, Selector,
};
use crate::color::parse_color;
use crate::error::Error;
use crate::fuzzy::DEFAULT_OCR_THRESHOLD;

/// Legacy default radius for `:near` (kept as a constant for host adapters such as `natural-pdf`;
/// standalone `:near(selector, distance)` requires an explicit distance argument).
pub const DEFAULT_NEAR_DISTANCE: f64 = 50.0;

/// Maximum nesting depth for `:not(...)`, `:has(...)`, and spatial sub-selectors.
pub const MAX_PARSE_DEPTH: usize = 64;

/// Canonical boolean attributes that reject misspelled non-boolean literals like `[bold=ture]`.
pub fn is_boolean_attr(name: &str) -> bool {
    matches!(
        canonical_field_name(name).as_ref(),
        "bold"
            | "italic"
            | "filled"
            | "stroked"
            | "underline"
            | "strike"
            | "highlight"
            | "checked"
            | "horizontal"
            | "vertical"
    )
}

fn is_color_attr(name: &str) -> bool {
    matches!(
        canonical_field_name(name).as_ref(),
        "color" | "stroke_color"
    )
}

fn is_numeric_only_attr(name: &str) -> bool {
    matches!(
        canonical_field_name(name).as_ref(),
        "x0" | "top"
            | "x1"
            | "bottom"
            | "width"
            | "height"
            | "area"
            | "size"
            | "linewidth"
            | "confidence"
    )
}

fn is_text_only_attr(name: &str) -> bool {
    matches!(
        canonical_field_name(name).as_ref(),
        "text" | "font" | "direction" | "source"
    )
}

fn is_valid_attr_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Validate and compile a regex pattern for Rust's linear-time `regex` crate, distinguishing
/// unsupported features (lookaround, numeric or named backreferences, atomic groups) from
/// syntax errors. Compiles first so valid Rust regexes are never falsely rejected.
pub fn compile_regex(pattern: &str, case_sensitive: bool) -> Result<regex::Regex, Error> {
    regex::RegexBuilder::new(pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| {
            if let Some(detail) = detect_unsupported_regex_feature(pattern) {
                Error::UnsupportedRegexFeature {
                    pattern: pattern.to_string(),
                    detail,
                }
            } else {
                Error::InvalidRegex {
                    pattern: pattern.to_string(),
                    detail: e.to_string(),
                }
            }
        })
}

/// Detect lookahead/lookbehind/backreference/atomic-group syntax outside character classes.
pub fn detect_unsupported_regex_feature(pattern: &str) -> Option<String> {
    let bytes = pattern.as_bytes();
    let mut i = 0;
    let mut in_class = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            if !in_class && i + 1 < bytes.len() {
                let next = bytes[i + 1];
                if next.is_ascii_digit() && next != b'0' {
                    return Some("backreferences are not supported by Rust regex".into());
                }
                if next == b'k' && i + 2 < bytes.len() && bytes[i + 2] == b'<' {
                    return Some(
                        "named backreferences (\\k<...>) are not supported by Rust regex".into(),
                    );
                }
            }
            i += 2;
            continue;
        }
        if b == b'[' && !in_class {
            in_class = true;
            i += 1;
            // Leading `]` or `^]` inside a character class is literal, not closing
            if i < bytes.len() && bytes[i] == b'^' {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b']' {
                i += 1;
            }
            continue;
        }
        if b == b']' && in_class {
            in_class = false;
            i += 1;
            continue;
        }
        if !in_class && b == b'(' && i + 2 < bytes.len() && bytes[i + 1] == b'?' {
            let next = bytes[i + 2];
            if next == b'=' || next == b'!' {
                return Some("lookahead assertions are not supported by Rust regex".into());
            }
            if next == b'<' && i + 3 < bytes.len() && (bytes[i + 3] == b'=' || bytes[i + 3] == b'!')
            {
                return Some("lookbehind assertions are not supported by Rust regex".into());
            }
            if next == b'>' {
                return Some("atomic groups are not supported by Rust regex".into());
            }
            if next == b'P' && i + 3 < bytes.len() && bytes[i + 3] == b'=' {
                return Some(
                    "named backreferences (?P=...) are not supported by Rust regex".into(),
                );
            }
        }
        i += 1;
    }
    None
}

/// Parse a selector string into a compiled [`Selector`] AST.
pub fn parse_selector(input: &str) -> Result<Selector, Error> {
    parse_selector_depth(input, 0)
}

fn parse_selector_depth(input: &str, depth: usize) -> Result<Selector, Error> {
    if depth > MAX_PARSE_DEPTH {
        return Err(Error::Parse(format!(
            "selector nesting depth limit ({MAX_PARSE_DEPTH}) exceeded"
        )));
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(Error::Parse("selector cannot be empty".into()));
    }
    if has_top_level_char(trimmed, '|')? {
        return Err(Error::Parse(format!(
            "unexpected '|' in {input:?}; use ',' for OR in standalone selectors"
        )));
    }
    let raw_branches = split_top_level(trimmed, |c| c == ',')?;
    let mut branches = Vec::with_capacity(raw_branches.len());
    for part in raw_branches {
        let part = part.trim();
        if part.is_empty() {
            return Err(Error::Parse(format!("empty branch in selector {input:?}")));
        }
        branches.push(parse_branch(part, depth)?);
    }
    Ok(Selector {
        raw: trimmed.to_string(),
        branches,
    })
}

fn has_top_level_char(s: &str, needle: char) -> Result<bool, Error> {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut quote: Option<char> = None;
    let mut escape = false;
    for ch in s.chars() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => paren += 1,
            ')' => {
                paren -= 1;
                if paren < 0 {
                    return Err(Error::Parse(format!("unmatched ')' in {s:?}")));
                }
            }
            '[' => bracket += 1,
            ']' => {
                bracket -= 1;
                if bracket < 0 {
                    return Err(Error::Parse(format!("unmatched ']' in {s:?}")));
                }
            }
            c if paren == 0 && bracket == 0 && c == needle => return Ok(true),
            _ => {}
        }
    }
    Ok(false)
}

fn split_top_level(s: &str, is_sep: impl Fn(char) -> bool) -> Result<Vec<&str>, Error> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut quote: Option<char> = None;
    let mut escape = false;

    for (idx, ch) in s.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => paren += 1,
            ')' => {
                paren -= 1;
                if paren < 0 {
                    return Err(Error::Parse(format!("unmatched ')' in {s:?}")));
                }
            }
            '[' => bracket += 1,
            ']' => {
                bracket -= 1;
                if bracket < 0 {
                    return Err(Error::Parse(format!("unmatched ']' in {s:?}")));
                }
            }
            c if paren == 0 && bracket == 0 && is_sep(c) => {
                out.push(&s[start..idx]);
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return Err(Error::Parse(format!(
            "unterminated string literal in {s:?}"
        )));
    }
    if paren != 0 {
        return Err(Error::Parse(format!("unclosed '(' in {s:?}")));
    }
    if bracket != 0 {
        return Err(Error::Parse(format!("unclosed '[' in {s:?}")));
    }
    out.push(&s[start..]);
    Ok(out)
}

fn parse_branch(s: &str, depth: usize) -> Result<Branch, Error> {
    if has_top_level_char(s, '+')? {
        return Err(Error::Parse(format!(
            "combinator '+' is not supported ({s:?})"
        )));
    }
    if has_top_level_char(s, '~')? {
        return Err(Error::Parse(format!(
            "combinator '~' is not supported ({s:?})"
        )));
    }

    let raw_steps = split_top_level(s, |c| c == '>')?;
    let mut steps = Vec::with_capacity(raw_steps.len());
    for raw_step in raw_steps {
        let step = raw_step.trim();
        if step.is_empty() {
            return Err(Error::Parse(format!(
                "missing selector step around '>' in {s:?}"
            )));
        }
        steps.push(parse_compound(step, depth)?);
    }
    Ok(Branch { steps })
}

fn parse_compound(s: &str, depth: usize) -> Result<Compound, Error> {
    let bytes = s.as_bytes();
    let mut i = 0usize;

    let type_start = i;
    if i < bytes.len() && bytes[i] == b'*' {
        i += 1;
    } else if i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
        i += 1;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
        {
            i += 1;
        }
    }
    let element_type = if i == type_start {
        "*".to_string()
    } else {
        s[type_start..i].to_ascii_lowercase()
    };

    let mut clauses = Vec::new();

    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
                    i += 1;
                }
                if i < bytes.len() {
                    let rest = &s[i..];
                    if bytes[i] == b':' || bytes[i] == b'[' {
                        return Err(Error::Parse(format!(
                            "unexpected whitespace before {rest:?} in {s:?}; omit whitespace for the same box or use '>' for containment (e.g. 'rect > :bold')"
                        )));
                    }
                    return Err(Error::Parse(format!(
                        "unexpected whitespace before {rest:?} in {s:?}; use '>' for containment (e.g. 'rect > text')"
                    )));
                }
            }
            b'[' => {
                let end = find_matching_delim(s, i, '[', ']')?;
                let inner = &s[i + 1..end];
                clauses.push(Clause::Attr(parse_attribute(inner)?));
                i = end + 1;
            }
            b':' => {
                let (pseudo, next_i) = parse_pseudo(s, i, depth)?;
                clauses.push(Clause::Pseudo(pseudo));
                i = next_i;
            }
            _ => {
                return Err(Error::Parse(format!(
                    "unexpected token at {:?} in {s:?}",
                    &s[i..]
                )));
            }
        }
    }

    Ok(Compound {
        element_type,
        clauses,
    })
}

fn find_matching_delim(s: &str, open_idx: usize, open: char, close: char) -> Result<usize, Error> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escape = false;
    for (rel, ch) in s[open_idx..].char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Ok(open_idx + rel);
            }
        }
    }
    Err(Error::Parse(format!("unclosed '{open}' in {s:?}")))
}

fn reject_ambiguous_y_alias(name: &str) -> Result<(), Error> {
    if name.eq_ignore_ascii_case("y0") {
        return Err(Error::Parse(
            "attribute 'y0' is not supported in standalone boxselect because PDF libraries disagree on bottom-up vs top-down y; use 'top' or 'bottom'".into(),
        ));
    }
    if name.eq_ignore_ascii_case("y1") {
        return Err(Error::Parse(
            "attribute 'y1' is not supported in standalone boxselect because PDF libraries disagree on bottom-up vs top-down y; use 'top' or 'bottom'".into(),
        ));
    }
    Ok(())
}

fn parse_attribute(inner: &str) -> Result<AttrFilter, Error> {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return Err(Error::Parse("empty attribute selector []".into()));
    }
    if let Some(rest) = trimmed.strip_prefix('!') {
        let name = rest.trim();
        if !is_valid_attr_ident(name) {
            return Err(Error::Parse(format!(
                "invalid negated attribute [!{name}] (negated presence takes only an attribute name)"
            )));
        }
        reject_ambiguous_y_alias(name)?;
        return Ok(AttrFilter {
            name: canonical_stored_attr_name(name),
            op: AttrOp::NotExists,
            value: None,
            case_insensitive: false,
            raw_value: None,
            parsed_color: None,
        });
    }

    // Operator table: longest tokens first
    let ops: &[(&str, AttrOp)] = &[
        ("!=", AttrOp::Ne),
        (">=", AttrOp::Gte),
        ("<=", AttrOp::Lte),
        ("*=", AttrOp::Contains),
        ("^=", AttrOp::StartsWith),
        ("$=", AttrOp::EndsWith),
        ("~=", AttrOp::Approx),
        ("=", AttrOp::Eq),
        (">", AttrOp::Gt),
        ("<", AttrOp::Lt),
    ];

    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut found: Option<(usize, usize, AttrOp)> = None;
    for (idx, ch) in trimmed.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        let rest = &trimmed[idx..];
        for &(tok, op) in ops {
            if rest.starts_with(tok) {
                found = Some((idx, tok.len(), op));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }

    let Some((op_idx, op_len, op)) = found else {
        if !is_valid_attr_ident(trimmed) {
            return Err(Error::Parse(format!(
                "invalid attribute selector [{inner}]"
            )));
        }
        reject_ambiguous_y_alias(trimmed)?;
        return Ok(AttrFilter {
            name: canonical_stored_attr_name(trimmed),
            op: AttrOp::Exists,
            value: None,
            case_insensitive: false,
            raw_value: None,
            parsed_color: None,
        });
    };

    let name = trimmed[..op_idx].trim();
    let val_raw = trimmed[op_idx + op_len..].trim();
    if !is_valid_attr_ident(name) {
        return Err(Error::Parse(format!(
            "invalid attribute name {name:?} in [{inner}]"
        )));
    }
    reject_ambiguous_y_alias(name)?;
    if val_raw.is_empty() {
        return Err(Error::Parse(format!(
            "attribute {name:?} must have a value in [{inner}]"
        )));
    }
    // Reject inverted/doubled comparison operator typos like `[size=>12]`, `[text==foo]`, `[text!==foo]`
    if val_raw.starts_with(['=', '>', '<', '!', '~']) {
        return Err(Error::Parse(format!(
            "invalid operator syntax in [{inner}]; quote literal values starting with operator characters"
        )));
    }

    // Validate operator compatibility with known typed fields so impossible combos
    // fail explicitly at parse time instead of returning silent zeros.
    validate_field_op(name, op, inner)?;

    let (val_str, case_flag) = strip_attr_case_flag(val_raw)?;
    if case_flag.is_some()
        && (is_numeric_only_attr(name) || is_boolean_attr(name) || is_color_attr(name))
    {
        return Err(Error::Parse(format!(
            "case sensitivity flag 'i'/'s' is not valid on typed attribute {name:?} in [{inner}]"
        )));
    }
    let case_insensitive = case_flag.unwrap_or(false);
    let (value, raw_value) = parse_attr_value(name, op, val_str)?;
    validate_attr_value_for_field(name, &value, inner)?;

    // Eagerly validate color literals on color fields so typos like `[color~="rde"]`
    // fail deterministically at parse time regardless of page contents.
    let parsed_color = if is_color_attr(name) {
        if let AttrValue::String(ref c_str) = value {
            Some(parse_color(c_str)?)
        } else {
            None
        }
    } else {
        None
    };

    Ok(AttrFilter {
        name: canonical_stored_attr_name(name),
        op,
        value: Some(value),
        case_insensitive,
        raw_value,
        parsed_color,
    })
}

fn canonical_stored_attr_name(name: &str) -> String {
    let trimmed = name.trim();
    if is_boolean_attr(trimmed)
        || is_color_attr(trimmed)
        || is_numeric_only_attr(trimmed)
        || is_text_only_attr(trimmed)
    {
        canonical_field_name(trimmed).into_owned()
    } else {
        trimmed.to_string()
    }
}

fn validate_attr_value_for_field(name: &str, value: &AttrValue, inner: &str) -> Result<(), Error> {
    if is_color_attr(name) {
        match value {
            AttrValue::String(_) => return Ok(()),
            AttrValue::Aggregate(agg)
                if matches!(
                    agg.func,
                    AggregateFunc::ClosestColor(_) | AggregateFunc::Mode
                ) && agg.arith.is_none() =>
            {
                return Ok(());
            }
            AttrValue::Aggregate(_) => {
                return Err(Error::InvalidArgument(format!(
                    "color attribute {name:?} only supports closest() or mode() without arithmetic in [{inner}]"
                )));
            }
            _ => {
                return Err(Error::InvalidColor(format!(
                    "color attribute {name:?} expects a color string or closest()/mode() in [{inner}]"
                )));
            }
        }
    }
    if is_numeric_only_attr(name) {
        match value {
            AttrValue::Number(_) => return Ok(()),
            AttrValue::Aggregate(agg) if !matches!(agg.func, AggregateFunc::ClosestColor(_)) => {
                return Ok(());
            }
            _ => {
                return Err(Error::InvalidArgument(format!(
                    "numeric attribute {name:?} expects a number or numeric aggregate in [{inner}]"
                )));
            }
        }
    }
    if is_boolean_attr(name) {
        match value {
            AttrValue::Bool(_) => return Ok(()),
            AttrValue::Aggregate(agg)
                if matches!(agg.func, AggregateFunc::Mode) && agg.arith.is_none() =>
            {
                return Ok(());
            }
            _ => {
                return Err(Error::InvalidArgument(format!(
                    "boolean attribute {name:?} expects true/false or mode() in [{inner}]"
                )));
            }
        }
    }
    if is_text_only_attr(name) {
        if let AttrValue::Aggregate(agg) = value {
            if matches!(
                agg.func,
                AggregateFunc::Avg | AggregateFunc::Median | AggregateFunc::ClosestColor(_)
            ) || agg.arith.is_some()
            {
                return Err(Error::InvalidArgument(format!(
                    "text attribute {name:?} does not support numeric/color aggregate in [{inner}]"
                )));
            }
        }
    }
    Ok(())
}

fn validate_field_op(name: &str, op: AttrOp, inner: &str) -> Result<(), Error> {
    if is_color_attr(name) && !matches!(op, AttrOp::Eq | AttrOp::Ne | AttrOp::Approx) {
        return Err(Error::Parse(format!(
            "invalid operator for color attribute {name:?} in [{inner}]; valid operators are '=', '!=', '~='"
        )));
    }
    if is_numeric_only_attr(name)
        && !matches!(
            op,
            AttrOp::Eq
                | AttrOp::Ne
                | AttrOp::Gt
                | AttrOp::Gte
                | AttrOp::Lt
                | AttrOp::Lte
                | AttrOp::Approx
        )
    {
        return Err(Error::Parse(format!(
            "invalid operator for numeric attribute {name:?} in [{inner}]; valid operators are '=', '!=', '>', '>=', '<', '<=', '~='"
        )));
    }
    if is_boolean_attr(name) && !matches!(op, AttrOp::Eq | AttrOp::Ne) {
        return Err(Error::Parse(format!(
            "invalid operator for boolean attribute {name:?} in [{inner}]; valid operators are '=', '!='"
        )));
    }
    Ok(())
}

fn strip_attr_case_flag(raw: &str) -> Result<(&str, Option<bool>), Error> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        let q = trimmed.as_bytes()[0] as char;
        let mut escape = false;
        let mut close_idx = None;
        for (idx, ch) in trimmed[1..].char_indices() {
            if escape {
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                close_idx = Some(idx + 1);
                break;
            }
        }
        if let Some(end) = close_idx {
            let after = trimmed[end + 1..].trim();
            if after.is_empty() {
                return Ok((trimmed, None));
            }
            if after.eq_ignore_ascii_case("i") {
                return Ok((&trimmed[..=end], Some(true)));
            }
            if after.eq_ignore_ascii_case("s") {
                return Ok((&trimmed[..=end], Some(false)));
            }
            return Err(Error::Parse(format!(
                "unexpected trailing flag {after:?} in attribute value {raw:?}; expected 'i' or 's'"
            )));
        }
    }
    Ok((trimmed, None))
}

fn parse_attr_value(
    attr_name: &str,
    op: AttrOp,
    raw: &str,
) -> Result<(AttrValue, Option<String>), Error> {
    if let Some(agg) = parse_aggregate_expr(raw)? {
        return Ok((AttrValue::Aggregate(agg), None));
    }

    let unquoted = unquote(raw)?;
    if let Some(s) = unquoted {
        if is_boolean_attr(attr_name) && matches!(op, AttrOp::Eq | AttrOp::Ne) {
            return Ok((AttrValue::Bool(parse_strict_bool(attr_name, &s)?), None));
        }
        if is_numeric_only_attr(attr_name) {
            return Err(Error::InvalidArgument(format!(
                "numeric attribute {attr_name:?} expects an unquoted number, got {raw:?}"
            )));
        }
        return Ok((AttrValue::String(s), None));
    }

    // For text-only fields (`text`, `font`, `direction`, `source`), keep unquoted tokens as strings.
    if is_text_only_attr(attr_name) {
        return Ok((AttrValue::String(raw.to_string()), None));
    }

    let lower = raw.to_ascii_lowercase();
    if lower == "true" {
        return Ok((AttrValue::Bool(true), None));
    }
    if lower == "false" {
        return Ok((AttrValue::Bool(false), None));
    }
    if is_boolean_attr(attr_name) && matches!(op, AttrOp::Eq | AttrOp::Ne) {
        return Err(Error::InvalidBoolean {
            attr: attr_name.to_string(),
            value: raw.to_string(),
        });
    }
    if !is_color_attr(attr_name) {
        if let Ok(num) = raw.parse::<f64>() {
            if num.is_finite() {
                return Ok((AttrValue::Number(num), Some(raw.to_string())));
            }
        }
    }
    if is_numeric_only_attr(attr_name) {
        return Err(Error::InvalidArgument(format!(
            "numeric attribute {attr_name:?} expects a number or aggregate, got {raw:?}"
        )));
    }
    Ok((AttrValue::String(raw.to_string()), None))
}

fn parse_strict_bool(attr: &str, s: &str) -> Result<bool, Error> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Error::InvalidBoolean {
            attr: attr.to_string(),
            value: s.to_string(),
        }),
    }
}

fn unquote(raw: &str) -> Result<Option<String>, Error> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || (bytes[0] != b'"' && bytes[0] != b'\'') {
        return Ok(None);
    }
    let q = bytes[0] as char;
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw[1..].char_indices();
    while let Some((rel, c)) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'r')) => out.push('\r'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, esc)) if esc == q => out.push(esc),
                Some((_, other)) => {
                    out.push('\\');
                    out.push(other);
                }
                None => {
                    return Err(Error::Parse(format!(
                        "unterminated string escape in {raw:?}"
                    )));
                }
            }
        } else if c == q {
            let end_pos = 1 + rel + c.len_utf8();
            if end_pos == raw.len() {
                return Ok(Some(out));
            }
            return Err(Error::Parse(format!(
                "unexpected characters after closing quote in {raw:?}"
            )));
        } else {
            out.push(c);
        }
    }
    Err(Error::Parse(format!("unterminated string literal {raw:?}")))
}

fn parse_aggregate_expr(raw: &str) -> Result<Option<AggregateExpr>, Error> {
    let s = raw.trim();
    if let Some(func) = parse_single_aggregate(s)? {
        return Ok(Some(AggregateExpr { func, arith: None }));
    }

    let bytes = s.as_bytes();
    let mut paren = 0i32;
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut op_pos: Option<(usize, ArithOp)> = None;
    for (idx, ch) in s.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => paren += 1,
            ')' => paren -= 1,
            '+' | '-' if paren == 0 && idx > 0 => {
                // Skip scientific notation exponent signs like `1e-3*max()`
                let prev = bytes[idx - 1];
                if (prev == b'e' || prev == b'E') && idx >= 2 && bytes[idx - 2].is_ascii_digit() {
                    continue;
                }
                op_pos = Some((
                    idx,
                    if ch == '+' {
                        ArithOp::Add
                    } else {
                        ArithOp::Sub
                    },
                ));
                break;
            }
            '*' if paren == 0 && idx > 0 => {
                op_pos = Some((idx, ArithOp::Mul));
                break;
            }
            '/' if paren == 0 && idx > 0 => {
                op_pos = Some((idx, ArithOp::Div));
                break;
            }
            _ => {}
        }
    }

    let Some((pos, op)) = op_pos else {
        return Ok(None);
    };
    let lhs = s[..pos].trim();
    let rhs = s[pos + 1..].trim();

    if let Some(func) = parse_single_aggregate(lhs)? {
        let num: f64 = rhs
            .parse()
            .map_err(|_| Error::Parse(format!("invalid arithmetic operand {rhs:?} in {raw:?}")))?;
        if !num.is_finite() {
            return Err(Error::InvalidArgument(format!(
                "aggregate arithmetic operand must be finite in {raw:?}"
            )));
        }
        if matches!(op, ArithOp::Div) && num == 0.0 {
            return Err(Error::InvalidArgument(format!(
                "division by zero in aggregate expression {raw:?}"
            )));
        }
        return Ok(Some(AggregateExpr {
            func,
            arith: Some((op, num, false)),
        }));
    }
    if let Some(func) = parse_single_aggregate(rhs)? {
        let num: f64 = lhs
            .parse()
            .map_err(|_| Error::Parse(format!("invalid arithmetic operand {lhs:?} in {raw:?}")))?;
        if !num.is_finite() {
            return Err(Error::InvalidArgument(format!(
                "aggregate arithmetic operand must be finite in {raw:?}"
            )));
        }
        return Ok(Some(AggregateExpr {
            func,
            arith: Some((op, num, true)),
        }));
    }
    Ok(None)
}

fn parse_single_aggregate(s: &str) -> Result<Option<AggregateFunc>, Error> {
    let Some(open) = s.find('(') else {
        return Ok(None);
    };
    if !s.ends_with(')') {
        return Ok(None);
    }
    // Ensure the opening '(' matches the final ')' so `max()-min()` is NOT misparsed as `max()`!
    let matching_close = find_matching_delim(s, open, '(', ')')?;
    if matching_close != s.len() - 1 {
        return Ok(None);
    }

    let fname = s[..open].trim().to_ascii_lowercase();
    let arg_raw = s[open + 1..s.len() - 1].trim();

    match fname.as_str() {
        "min" | "max" | "avg" | "median" | "mode" => {
            if !arg_raw.is_empty() {
                return Err(Error::InvalidArgument(format!(
                    "{fname}() takes no arguments, got {arg_raw:?}"
                )));
            }
            Ok(Some(match fname.as_str() {
                "min" => AggregateFunc::Min,
                "max" => AggregateFunc::Max,
                "avg" => AggregateFunc::Avg,
                "median" => AggregateFunc::Median,
                "mode" => AggregateFunc::Mode,
                _ => unreachable!(),
            }))
        }
        "mean" => Err(Error::Parse(
            "use canonical aggregate 'avg()' instead of 'mean()'".into(),
        )),
        "most_common" => Err(Error::Parse(
            "use canonical aggregate 'mode()' instead of 'most_common()'".into(),
        )),
        "closest" => {
            if arg_raw.is_empty() {
                return Err(Error::InvalidArgument(
                    "closest() requires a color argument".into(),
                ));
            }
            let color_str = unquote(arg_raw)?.unwrap_or_else(|| arg_raw.to_string());
            let _ = parse_color(&color_str)?;
            Ok(Some(AggregateFunc::ClosestColor(color_str)))
        }
        _ => Ok(None),
    }
}

fn parse_text_and_case_arg(label: &str, raw: &str) -> Result<(String, bool), Error> {
    if raw.trim().is_empty() {
        return Err(Error::Parse(format!(
            ":{label}() requires an argument (use \"\" for an empty string)"
        )));
    }
    let parts = split_top_level(raw, |c| c == ',')?;
    match parts.len() {
        1 => {
            let s = parts[0].trim();
            if s.is_empty() {
                return Err(Error::Parse(format!(
                    ":{label}() requires an argument (use \"\" for an empty string)"
                )));
            }
            Ok((unquote(s)?.unwrap_or_else(|| s.to_string()), false))
        }
        2 => {
            let s = parts[0].trim();
            if s.is_empty() {
                return Err(Error::Parse(format!(
                    ":{label}() text argument cannot be empty (use \"\" for an empty string)"
                )));
            }
            let flag = parts[1].trim();
            let ci = if flag.eq_ignore_ascii_case("i") {
                true
            } else if flag.eq_ignore_ascii_case("s") {
                false
            } else {
                return Err(Error::InvalidArgument(format!(
                    ":{label}() second argument must be 'i' or 's', got {flag:?}"
                )));
            };
            Ok((unquote(s)?.unwrap_or_else(|| s.to_string()), ci))
        }
        _ => Err(Error::InvalidArgument(format!(
            ":{label}() takes 1 or 2 arguments (text[, i|s]), got {raw:?}"
        ))),
    }
}

fn parse_ocr_args(raw: &str) -> Result<(String, f64), Error> {
    if raw.trim().is_empty() {
        return Err(Error::Parse(":ocr() requires a non-empty query".into()));
    }
    let parts = split_top_level(raw, |c| c == ',')?;
    match parts.len() {
        1 => {
            let s = parts[0].trim();
            let query = unquote(s)?.unwrap_or_else(|| s.to_string());
            Ok((query, DEFAULT_OCR_THRESHOLD))
        }
        2 => {
            let s = parts[0].trim();
            if s.is_empty() {
                return Err(Error::Parse(":ocr() requires a non-empty query".into()));
            }
            let query = unquote(s)?.unwrap_or_else(|| s.to_string());
            let thr_str = parts[1].trim();
            let thr: f64 = thr_str.parse().map_err(|_| {
                Error::InvalidArgument(format!(
                    ":ocr() threshold must be a number in 0..=1, got {thr_str:?}"
                ))
            })?;
            if !thr.is_finite() || !(0.0..=1.0).contains(&thr) {
                return Err(Error::InvalidArgument(format!(
                    ":ocr() threshold must be in 0.0..=1.0, got {thr}"
                )));
            }
            Ok((query, thr))
        }
        _ => Err(Error::InvalidArgument(format!(
            ":ocr() takes 1 or 2 arguments (query[, threshold]), got {raw:?}"
        ))),
    }
}

fn parse_near_args(raw: &str, depth: usize) -> Result<(Selector, f64), Error> {
    let parts = split_top_level(raw, |c| c == ',')?;
    if parts.len() < 2 {
        return Err(Error::InvalidArgument(format!(
            ":near() requires an explicit distance argument (e.g. ':near(rect, 50)'), got {raw:?}"
        )));
    }
    let last = parts.last().unwrap().trim();
    let dist: f64 = last.parse().map_err(|_| {
        Error::InvalidArgument(format!(
            ":near() requires a numeric distance as its final argument (e.g. ':near(rect, 50)'), got {last:?}"
        ))
    })?;
    let prev = parts[parts.len() - 2].trim();
    if prev.parse::<f64>().is_ok() {
        return Err(Error::InvalidArgument(format!(
            ":near() accepts at most one distance argument, got {raw:?}"
        )));
    }
    if !dist.is_finite() || dist < 0.0 {
        return Err(Error::InvalidArgument(format!(
            ":near() distance must be a non-negative finite number, got {dist}"
        )));
    }
    let sel_str = parts[..parts.len() - 1].join(",");
    Ok((parse_selector_depth(&sel_str, depth + 1)?, dist))
}

fn parse_has_arg(raw: &str, depth: usize) -> Result<Selector, Error> {
    if depth + 1 > MAX_PARSE_DEPTH {
        return Err(Error::Parse(format!(
            "selector nesting depth limit ({MAX_PARSE_DEPTH}) exceeded"
        )));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::Parse(
            ":has() requires a relative selector starting with '>'".into(),
        ));
    }
    if has_top_level_char(trimmed, '|')? {
        return Err(Error::Parse(format!(
            "unexpected '|' in :has({raw}); use ',' for OR"
        )));
    }
    let raw_branches = split_top_level(trimmed, |c| c == ',')?;
    let mut branches = Vec::with_capacity(raw_branches.len());
    for part in raw_branches {
        let p = part.trim();
        let Some(rest) = p.strip_prefix('>') else {
            return Err(Error::Parse(format!(
                ":has() requires an explicit leading '>' combinator (e.g. ':has(> text:contains(\"Total\"))'), got {p:?}"
            )));
        };
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(Error::Parse(format!(
                "empty selector after '>' in :has({raw})"
            )));
        }
        branches.push(parse_branch(rest, depth + 1)?);
    }
    Ok(Selector {
        raw: trimmed.to_string(),
        branches,
    })
}

fn reject_args(name: &str, arg_str: Option<&str>) -> Result<(), Error> {
    if arg_str.is_some() {
        return Err(Error::Parse(format!(":{name} does not accept arguments")));
    }
    Ok(())
}

fn parse_pseudo(s: &str, colon_idx: usize, depth: usize) -> Result<(Pseudo, usize), Error> {
    let bytes = s.as_bytes();
    let mut i = colon_idx + 1;
    let name_start = i;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_')
    {
        i += 1;
    }
    if i == name_start {
        return Err(Error::Parse(format!("missing pseudo-class name in {s:?}")));
    }
    let name = s[name_start..i].to_ascii_lowercase();

    let (arg_str, next_i) = if i < bytes.len() && bytes[i] == b'(' {
        let close = find_matching_delim(s, i, '(', ')')?;
        (Some(s[i + 1..close].trim()), close + 1)
    } else {
        (None, i)
    };

    let pseudo = match name.as_str() {
        "contains" => {
            let raw = arg_str
                .ok_or_else(|| Error::Parse(format!(":contains() requires an argument in {s:?}")))?;
            let (text, case_insensitive) = parse_text_and_case_arg("contains", raw)?;
            Pseudo::Contains {
                text,
                case_insensitive,
            }
        }
        "starts-with" => {
            let raw = arg_str.ok_or_else(|| {
                Error::Parse(format!(":starts-with() requires an argument in {s:?}"))
            })?;
            let (text, case_insensitive) = parse_text_and_case_arg("starts-with", raw)?;
            Pseudo::StartsWith {
                text,
                case_insensitive,
            }
        }
        "ends-with" => {
            let raw = arg_str.ok_or_else(|| {
                Error::Parse(format!(":ends-with() requires an argument in {s:?}"))
            })?;
            let (text, case_insensitive) = parse_text_and_case_arg("ends-with", raw)?;
            Pseudo::EndsWith {
                text,
                case_insensitive,
            }
        }
        "regex" => {
            let raw = arg_str
                .ok_or_else(|| Error::Parse(format!(":regex() requires a pattern in {s:?}")))?;
            let (pattern, case_insensitive) = parse_text_and_case_arg("regex", raw)?;
            let re = compile_regex(&pattern, !case_insensitive)?;
            Pseudo::Regex {
                pattern,
                case_insensitive,
                compiled: Some(CompiledRegex(Arc::new(re))),
            }
        }
        "ocr" => {
            let raw = arg_str
                .ok_or_else(|| Error::Parse(format!(":ocr() requires a query in {s:?}")))?;
            let (query, threshold) = parse_ocr_args(raw)?;
            Pseudo::Ocr { query, threshold }
        }
        "empty" => {
            reject_args("empty", arg_str)?;
            Pseudo::Empty
        }
        "bold" => {
            reject_args("bold", arg_str)?;
            Pseudo::BoolFlag { field: "bold".into() }
        }
        "italic" => {
            reject_args("italic", arg_str)?;
            Pseudo::BoolFlag { field: "italic".into() }
        }
        "highlighted" => {
            reject_args("highlighted", arg_str)?;
            Pseudo::BoolFlag {
                field: "highlight".into(),
            }
        }
        "underlined" => {
            reject_args("underlined", arg_str)?;
            Pseudo::BoolFlag {
                field: "underline".into(),
            }
        }
        "strikethrough" => {
            reject_args("strikethrough", arg_str)?;
            Pseudo::BoolFlag {
                field: "strike".into(),
            }
        }
        "checked" => {
            reject_args("checked", arg_str)?;
            Pseudo::BoolFlag {
                field: "checked".into(),
            }
        }
        "horizontal" => {
            reject_args("horizontal", arg_str)?;
            Pseudo::BoolFlag {
                field: "horizontal".into(),
            }
        }
        "vertical" => {
            reject_args("vertical", arg_str)?;
            Pseudo::BoolFlag {
                field: "vertical".into(),
            }
        }
        "above" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":above() requires a selector".into()))?;
            Pseudo::Above(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "below" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":below() requires a selector".into()))?;
            Pseudo::Below(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "left-of" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":left-of() requires a selector".into()))?;
            Pseudo::LeftOf(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "right-of" => {
            let raw =
                arg_str.ok_or_else(|| Error::Parse(":right-of() requires a selector".into()))?;
            Pseudo::RightOf(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "near" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":near() requires a selector".into()))?;
            let (target, distance) = parse_near_args(raw, depth)?;
            Pseudo::Near {
                target: Box::new(target),
                distance,
            }
        }
        "overlaps" => {
            let raw =
                arg_str.ok_or_else(|| Error::Parse(":overlaps() requires a selector".into()))?;
            Pseudo::Overlaps(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "within" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":within() requires a selector".into()))?;
            Pseudo::Within(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "encloses" => {
            let raw =
                arg_str.ok_or_else(|| Error::Parse(":encloses() requires a selector".into()))?;
            Pseudo::Encloses(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "has" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":has() requires a selector".into()))?;
            Pseudo::Has(Box::new(parse_has_arg(raw, depth)?))
        }
        "not" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":not() requires a selector".into()))?;
            Pseudo::Not(Box::new(parse_selector_depth(raw, depth + 1)?))
        }
        "innermost" => {
            reject_args("innermost", arg_str)?;
            Pseudo::Innermost
        }
        "outermost" => {
            reject_args("outermost", arg_str)?;
            Pseudo::Outermost
        }
        "first" => {
            reject_args("first", arg_str)?;
            Pseudo::First
        }
        "last" => {
            reject_args("last", arg_str)?;
            Pseudo::Last
        }
        "nth" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":nth() requires an integer".into()))?;
            let idx: isize = raw.parse().map_err(|_| {
                Error::InvalidArgument(format!(":nth requires an integer, got {raw:?}"))
            })?;
            Pseudo::Nth(idx)
        }
        "slice" => {
            let raw =
                arg_str.ok_or_else(|| Error::Parse(":slice() requires slice arguments".into()))?;
            parse_slice_args(raw)?
        }
        "limit" => {
            let raw = arg_str.ok_or_else(|| Error::Parse(":limit() requires an integer".into()))?;
            let n: usize = raw.parse().map_err(|_| {
                Error::InvalidArgument(format!(
                    ":limit requires a non-negative integer, got {raw:?}"
                ))
            })?;
            Pseudo::Limit(n)
        }
        "startswith" => {
            return Err(Error::Parse(
                "use canonical ':starts-with()' instead of ':startswith()'".into(),
            ))
        }
        "endswith" => {
            return Err(Error::Parse(
                "use canonical ':ends-with()' instead of ':endswith()'".into(),
            ))
        }
        "strike" | "strikeout" => {
            return Err(Error::Parse(format!(
                "use canonical ':strikethrough' instead of ':{name}'"
            )))
        }
        "underline" => {
            return Err(Error::Parse(
                "use canonical ':underlined' instead of ':underline'".into(),
            ))
        }
        "highlight" => {
            return Err(Error::Parse(
                "use canonical ':highlighted' instead of ':highlight'".into(),
            ))
        }
        "not-bold" => {
            return Err(Error::Parse(
                "':not-bold' was retired; use '[bold=false]' for known non-bold or ':not(:bold)' for complement".into(),
            ))
        }
        "not-italic" => {
            return Err(Error::Parse(
                "':not-italic' was retired; use '[italic=false]' for known non-italic or ':not(:italic)' for complement".into(),
            ))
        }
        "not-empty" => {
            return Err(Error::Parse(
                "':not-empty' was retired; use ':not(:empty)'".into(),
            ))
        }
        "unchecked" => {
            return Err(Error::Parse(
                "':unchecked' was retired; use '[checked=false]' or ':not(:checked)'".into(),
            ))
        }
        "closest" => {
            return Err(Error::Parse(
                "':closest()' is not in the standalone core; use ':ocr()' for OCR-tolerant matching".into(),
            ))
        }
        "first-child" | "last-child" => {
            return Err(Error::Parse(format!(
                "':{name}' is a DOM tree pseudo and is not supported on flat 2D boxes; use ':first' or ':last'"
            )))
        }
        other => {
            return Err(Error::Parse(format!(
                "unknown pseudo-class :{other} in {s:?}"
            )));
        }
    };

    Ok((pseudo, next_i))
}

fn parse_slice_args(raw: &str) -> Result<Pseudo, Error> {
    if raw.trim().is_empty() {
        return Err(Error::InvalidArgument(
            ":slice() requires 1 to 3 arguments".into(),
        ));
    }
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(Error::InvalidArgument(format!(
            ":slice expects 1 to 3 arguments, got {raw:?}"
        )));
    }
    let parse_opt = |p: &str| -> Result<Option<isize>, Error> {
        if p.is_empty() || p.eq_ignore_ascii_case("none") {
            Ok(None)
        } else {
            p.parse::<isize>().map(Some).map_err(|_| {
                Error::InvalidArgument(format!(":slice requires integer args, got {p:?}"))
            })
        }
    };
    let (start, stop, step) = match parts.len() {
        1 => (None, parse_opt(parts[0])?, None),
        2 => (parse_opt(parts[0])?, parse_opt(parts[1])?, None),
        3 => (
            parse_opt(parts[0])?,
            parse_opt(parts[1])?,
            parse_opt(parts[2])?,
        ),
        _ => unreachable!(),
    };
    if step == Some(0) {
        return Err(Error::InvalidArgument(":slice step cannot be 0".into()));
    }
    Ok(Pseudo::Slice { start, stop, step })
}
