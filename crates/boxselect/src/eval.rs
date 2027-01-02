//! Scoped selector evaluator returning zero-copy element indices.
//!
//! Design invariants:
//! - Standalone selector strings are 100% self-contained: fixed documented tolerances
//!   (`DEFAULT_COLOR_DELTA_E = 20.0`, `NUMERIC_APPROX_RATIO = 0.10`), in-string `i` flag,
//!   `:regex`, `:ocr` threshold, `:near` distance, and `>` / `:overlaps` / `:within` / `:encloses`.
//! - Caller input order is the base order within each branch, with two documented rules:
//!   1. Comma `,` OR unions preserve branch-order first-occurrence deduplication
//!      (`text:last, text:first, text:last` -> `[last, first]`).
//!   2. `:ocr(...)` ranks matches by descending score (ties broken by caller input order),
//!      including across multiple containers in `rect > text:ocr(...)`.
//! - Regexes are compiled once at parse time (`Pseudo::Regex::compiled`) and reused across
//!   all containers with zero recompilation.

use std::collections::{HashMap, HashSet};

use crate::ast::{
    canonical_field_name, AggregateExpr, AggregateFunc, ArithOp, AttrFilter, AttrOp, AttrValue,
    Branch, Clause, Compound, Pseudo, Selector,
};
use crate::color::{delta_e, parse_color, DEFAULT_COLOR_DELTA_E};
use crate::error::Error;
use crate::fuzzy::ocr_score;
use crate::geometry::{Element, Kind, Value};
use crate::parser::compile_regex;

/// Fixed relative tolerance for numeric extent/scalar fields such as `[size~=12]` (±10%).
pub const NUMERIC_APPROX_RATIO: f64 = 0.10;

/// Fallback reference text height (in page units) used by `~=` on origin coordinates
/// (`x0`, `x1`, `top`, `bottom`) when the current scope contains no positive-height text elements.
pub const DEFAULT_REF_TEXT_HEIGHT: f64 = 12.0;

/// Evaluate `selector` against all valid elements in `elements`.
pub fn select_indices(selector: &Selector, elements: &[Element]) -> Result<Vec<usize>, Error> {
    let scope: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, el)| el.bbox.is_valid())
        .map(|(i, _)| i)
        .collect();
    select_indices_in_scope_unchecked(selector, elements, &scope)
}

/// Evaluate `selector` restricted to the ordered subset of element indices in `scope`.
///
/// Validates every index in `scope` against `elements.len()` before evaluation.
pub fn select_indices_in_scope(
    selector: &Selector,
    elements: &[Element],
    scope: &[usize],
) -> Result<Vec<usize>, Error> {
    for &idx in scope {
        if idx >= elements.len() {
            return Err(Error::InvalidArgument(format!(
                "scope index {idx} out of range (elements length is {})",
                elements.len()
            )));
        }
    }
    select_indices_in_scope_unchecked(selector, elements, scope)
}

pub(crate) fn select_indices_in_scope_unchecked(
    selector: &Selector,
    elements: &[Element],
    scope: &[usize],
) -> Result<Vec<usize>, Error> {
    if selector.branches.len() == 1 {
        return eval_branch(&selector.branches[0], elements, scope, &[]);
    }
    // Preserve branch-order first-occurrence deduplication
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for branch in &selector.branches {
        for idx in eval_branch(branch, elements, scope, &[])? {
            if seen.insert(idx) {
                out.push(idx);
            }
        }
    }
    Ok(out)
}

pub(crate) fn eval_branch(
    branch: &Branch,
    all_elements: &[Element],
    scope: &[usize],
    ancestors: &[usize],
) -> Result<Vec<usize>, Error> {
    let scored = eval_steps(&branch.steps, all_elements, scope, ancestors)?;
    Ok(scored.into_iter().map(|(idx, _)| idx).collect())
}

pub(crate) fn has_ocr_pseudo(compound: &Compound) -> bool {
    compound.pseudos().any(|p| matches!(p, Pseudo::Ocr { .. }))
}

pub(crate) fn has_reordering_slice(compound: &Compound) -> bool {
    compound
        .pseudos()
        .any(|p| matches!(p, Pseudo::Slice { step: Some(st), .. } if *st < 0))
}

pub(crate) fn eval_steps(
    steps: &[Compound],
    all_elements: &[Element],
    scope: &[usize],
    ancestors: &[usize],
) -> Result<Vec<(usize, Option<f64>)>, Error> {
    if steps.is_empty() {
        return Ok(Vec::new());
    }
    if steps.len() == 1 {
        return eval_compound(&steps[0], all_elements, scope);
    }

    let containers = eval_compound(&steps[0], all_elements, scope)?;
    if containers.is_empty() {
        return Ok(Vec::new());
    }

    let terminal_is_ocr = steps.last().map(has_ocr_pseudo).unwrap_or(false);
    let terminal_reorders = steps.last().map(has_reordering_slice).unwrap_or(false);
    let mut best_scores: HashMap<usize, Option<f64>> = HashMap::new();
    let mut ordered: Vec<usize> = Vec::new();
    let mut next_ancestors = Vec::with_capacity(ancestors.len() + 1);
    next_ancestors.extend_from_slice(ancestors);

    for (c_idx, _) in containers {
        let c_box = all_elements[c_idx].bbox;
        next_ancestors.push(c_idx);

        let child_scope: Vec<usize> = scope
            .iter()
            .copied()
            .filter(|&idx| {
                !next_ancestors.contains(&idx) && c_box.contains_center(all_elements[idx].bbox)
            })
            .collect();

        if !child_scope.is_empty() {
            let sub_hits = eval_steps(&steps[1..], all_elements, &child_scope, &next_ancestors)?;
            for (hit, score) in sub_hits {
                match best_scores.get_mut(&hit) {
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
                        best_scores.insert(hit, score);
                        ordered.push(hit);
                    }
                }
            }
        }
        next_ancestors.pop();
    }

    if terminal_is_ocr {
        let mut ranked: Vec<(usize, Option<f64>)> = ordered
            .into_iter()
            .map(|idx| (idx, best_scores[&idx]))
            .collect();
        ranked.sort_by(|a, b| {
            let sa = a.1.unwrap_or(0.0);
            let sb = b.1.unwrap_or(0.0);
            sb.total_cmp(&sa).then_with(|| a.0.cmp(&b.0))
        });
        Ok(ranked)
    } else if terminal_reorders {
        Ok(ordered.into_iter().map(|idx| (idx, None)).collect())
    } else {
        ordered.sort_unstable();
        Ok(ordered.into_iter().map(|idx| (idx, None)).collect())
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ComputedAgg {
    Bool(bool),
    Number(f64),
    String(String),
    Color([u8; 3]),
}

pub(crate) fn is_origin_coord_field(name: &str) -> bool {
    matches!(
        canonical_field_name(name).as_ref(),
        "x0" | "x1" | "top" | "bottom"
    )
}

/// Shared page-wide reference text height: median positive height of all valid `Kind::Text`
/// boxes in `all_elements`, falling back to [`DEFAULT_REF_TEXT_HEIGHT`] (`12.0`) when the page
/// contains no positive-height text elements.
pub(crate) fn shared_ref_text_height(all_elements: &[Element]) -> f64 {
    let mut heights: Vec<f64> = all_elements
        .iter()
        .filter_map(|el| {
            if el.kind == Kind::Text && el.bbox.is_valid() {
                let h = el.bbox.height();
                if h.is_finite() && h > 0.0 {
                    return Some(h);
                }
            }
            None
        })
        .collect();
    if heights.is_empty() {
        return DEFAULT_REF_TEXT_HEIGHT;
    }
    heights.sort_by(f64::total_cmp);
    let n = heights.len();
    if n.is_multiple_of(2) {
        0.5 * (heights[n / 2 - 1] + heights[n / 2])
    } else {
        heights[n / 2]
    }
}

fn eval_compound(
    compound: &Compound,
    all_elements: &[Element],
    scope: &[usize],
) -> Result<Vec<(usize, Option<f64>)>, Error> {
    eval_compound_with_pool(compound, all_elements, scope, None)
}

fn eval_compound_with_pool(
    compound: &Compound,
    all_elements: &[Element],
    scope: &[usize],
    pool_override: Option<&[usize]>,
) -> Result<Vec<(usize, Option<f64>)>, Error> {
    // 1. Start from element-type pool within the current scope (preserves input order)
    let mut scored: Vec<(usize, Option<f64>)> = match pool_override {
        Some(p) => p.iter().copied().map(|i| (i, None)).collect(),
        None => scope
            .iter()
            .copied()
            .filter(|&i| {
                all_elements[i]
                    .kind
                    .matches_selector_type(&compound.element_type)
            })
            .map(|i| (i, None))
            .collect(),
    };

    if scored.is_empty() {
        return Ok(Vec::new());
    }

    let mut coord_approx_tol: Option<f64> = None;

    // 2. Evaluate every clause strictly left-to-right against the surviving candidates,
    // while keeping `scope` available for spatial anchors and `:has(...)` children.
    for clause in &compound.clauses {
        if scored.is_empty() {
            break;
        }
        match clause {
            Clause::Attr(attr) => {
                let agg_val = if let Some(AttrValue::Aggregate(expr)) = &attr.value {
                    let cur_pool: Vec<usize> = scored.iter().map(|&(i, _)| i).collect();
                    compute_aggregate(&attr.name, expr, &cur_pool, all_elements)?
                } else {
                    None
                };
                let approx_tol =
                    if matches!(attr.op, AttrOp::Approx) && is_origin_coord_field(&attr.name) {
                        let tol = *coord_approx_tol
                            .get_or_insert_with(|| 0.5 * shared_ref_text_height(all_elements));
                        Some(tol)
                    } else {
                        None
                    };
                let mut next = Vec::with_capacity(scored.len());
                for (idx, sc) in scored {
                    if match_attribute(&all_elements[idx], attr, agg_val.as_ref(), approx_tol)? {
                        next.push((idx, sc));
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
                    scored.retain(|&(idx, _)| {
                        let txt = all_elements[idx].text.as_deref().unwrap_or("");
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
                    scored.retain(|&(idx, _)| {
                        let txt = all_elements[idx].text.as_deref().unwrap_or("");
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
                    scored.retain(|&(idx, _)| {
                        let txt = all_elements[idx].text.as_deref().unwrap_or("");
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
                    scored.retain(|&(idx, _)| {
                        let txt = all_elements[idx].text.as_deref().unwrap_or("");
                        re.is_match(txt)
                    });
                }
                Pseudo::Empty => {
                    scored.retain(|&(idx, _)| {
                        let el = &all_elements[idx];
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
                        !scope.iter().any(|&other| {
                            other != idx && el.bbox.contains_center(all_elements[other].bbox)
                        })
                    });
                }
                Pseudo::BoolFlag { field } => {
                    scored.retain(|&(idx, _)| {
                        resolve_bool_field(&all_elements[idx], field) == Some(true)
                    });
                }
                Pseudo::Not(sub) => {
                    let current_pool: Vec<usize> = scored.iter().map(|&(i, _)| i).collect();
                    let mut excluded = HashSet::new();
                    for sub_branch in &sub.branches {
                        if sub_branch.steps.len() == 1 && sub_branch.steps[0].element_type == "*" {
                            for (idx, _) in eval_compound_with_pool(
                                &sub_branch.steps[0],
                                all_elements,
                                scope,
                                Some(&current_pool),
                            )? {
                                excluded.insert(idx);
                            }
                        } else {
                            for idx in eval_branch(sub_branch, all_elements, scope, &[])? {
                                excluded.insert(idx);
                            }
                        }
                    }
                    scored.retain(|&(idx, _)| !excluded.contains(&idx));
                }
                Pseudo::Has(sub) => {
                    let mut next = Vec::with_capacity(scored.len());
                    for (idx, sc) in scored {
                        let c_box = all_elements[idx].bbox;
                        let child_scope: Vec<usize> = scope
                            .iter()
                            .copied()
                            .filter(|&other| {
                                other != idx && c_box.contains_center(all_elements[other].bbox)
                            })
                            .collect();
                        if child_scope.is_empty() {
                            continue;
                        }
                        let mut found_any = false;
                        for sub_branch in &sub.branches {
                            if !eval_branch(sub_branch, all_elements, &child_scope, &[idx])?
                                .is_empty()
                            {
                                found_any = true;
                                break;
                            }
                        }
                        if found_any {
                            next.push((idx, sc));
                        }
                    }
                    scored = next;
                }
                Pseudo::Above(sub)
                | Pseudo::Below(sub)
                | Pseudo::LeftOf(sub)
                | Pseudo::RightOf(sub) => {
                    let refs = select_indices_in_scope_unchecked(sub, all_elements, scope)?;
                    let Some(&ref_idx) = refs.first() else {
                        return Ok(Vec::new());
                    };
                    let rbox = all_elements[ref_idx].bbox;
                    scored.retain(|&(idx, _)| {
                        if idx == ref_idx {
                            return false;
                        }
                        let b = all_elements[idx].bbox;
                        match pseudo {
                            Pseudo::Above(_) => b.bottom <= rbox.top,
                            Pseudo::Below(_) => b.top >= rbox.bottom,
                            Pseudo::LeftOf(_) => b.x1 <= rbox.x0,
                            Pseudo::RightOf(_) => b.x0 >= rbox.x1,
                            _ => unreachable!(),
                        }
                    });
                }
                Pseudo::Near { target, distance } => {
                    let refs = select_indices_in_scope_unchecked(target, all_elements, scope)?;
                    let Some(&ref_idx) = refs.first() else {
                        return Ok(Vec::new());
                    };
                    let (rcx, rcy) = all_elements[ref_idx].bbox.center();
                    let max_d = *distance;
                    scored.retain(|&(idx, _)| {
                        let (cx, cy) = all_elements[idx].bbox.center();
                        (cx - rcx).hypot(cy - rcy) <= max_d
                    });
                }
                Pseudo::Overlaps(sub) => {
                    let targets = select_indices_in_scope_unchecked(sub, all_elements, scope)?;
                    if targets.is_empty() {
                        return Ok(Vec::new());
                    }
                    scored.retain(|&(idx, _)| {
                        let b = all_elements[idx].bbox;
                        targets
                            .iter()
                            .any(|&t| t != idx && b.overlaps_partial(all_elements[t].bbox))
                    });
                }
                Pseudo::Within(sub) => {
                    let targets = select_indices_in_scope_unchecked(sub, all_elements, scope)?;
                    if targets.is_empty() {
                        return Ok(Vec::new());
                    }
                    scored.retain(|&(idx, _)| {
                        let b = all_elements[idx].bbox;
                        targets
                            .iter()
                            .any(|&t| t != idx && all_elements[t].bbox.contains_full(b))
                    });
                }
                Pseudo::Encloses(sub) => {
                    let targets = select_indices_in_scope_unchecked(sub, all_elements, scope)?;
                    if targets.is_empty() {
                        return Ok(Vec::new());
                    }
                    scored.retain(|&(idx, _)| {
                        let b = all_elements[idx].bbox;
                        targets
                            .iter()
                            .any(|&t| t != idx && b.contains_full(all_elements[t].bbox))
                    });
                }
                Pseudo::Ocr { query, threshold } => {
                    if query.trim().is_empty() {
                        return Ok(Vec::new());
                    }
                    let mut next: Vec<(usize, Option<f64>)> = Vec::new();
                    for (idx, _) in scored {
                        let Some(raw_txt) = all_elements[idx].text.as_deref() else {
                            continue;
                        };
                        if raw_txt.trim().is_empty() {
                            continue;
                        }
                        let score = ocr_score(query, raw_txt);
                        if score >= *threshold {
                            next.push((idx, Some(score)));
                        }
                    }
                    next.sort_by(|a, b| {
                        b.1.unwrap_or(0.0)
                            .total_cmp(&a.1.unwrap_or(0.0))
                            .then_with(|| a.0.cmp(&b.0))
                    });
                    scored = next;
                }
                Pseudo::Innermost => {
                    let snapshot: Vec<usize> = scored.iter().map(|&(i, _)| i).collect();
                    scored.retain(|&(idx, _)| {
                        let b = all_elements[idx].bbox;
                        !snapshot.iter().any(|&other| {
                            other != idx && b.strictly_encloses(all_elements[other].bbox)
                        })
                    });
                }
                Pseudo::Outermost => {
                    let snapshot: Vec<usize> = scored.iter().map(|&(i, _)| i).collect();
                    scored.retain(|&(idx, _)| {
                        let b = all_elements[idx].bbox;
                        !snapshot.iter().any(|&other| {
                            other != idx && all_elements[other].bbox.strictly_encloses(b)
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
                Pseudo::Nth(i) => {
                    let n = scored.len() as isize;
                    let norm = if *i < 0 { n + *i } else { *i };
                    if norm >= 0 && (norm as usize) < scored.len() {
                        scored = vec![scored[norm as usize]];
                    } else {
                        scored.clear();
                    }
                }
                Pseudo::Slice { start, stop, step } => {
                    scored = apply_python_slice(&scored, *start, *stop, *step);
                }
                Pseudo::Limit(n) => {
                    scored.truncate(*n);
                }
            },
        }
    }

    Ok(scored)
}

pub(crate) fn apply_python_slice<T: Copy>(
    items: &[T],
    start: Option<isize>,
    stop: Option<isize>,
    step: Option<isize>,
) -> Vec<T> {
    let len = items.len() as isize;
    let st = step.unwrap_or(1);
    if st == 0 || len == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if st > 0 {
        let mut s = start.unwrap_or(0);
        let mut e = stop.unwrap_or(len);
        if s < 0 {
            s = (len + s).max(0);
        }
        if e < 0 {
            e = (len + e).max(0);
        }
        s = s.clamp(0, len);
        e = e.clamp(0, len);
        let mut idx = s;
        while idx < e {
            out.push(items[idx as usize]);
            match idx.checked_add(st) {
                Some(next) => idx = next,
                None => break,
            }
        }
    } else {
        let mut s = start.unwrap_or(len - 1);
        let mut e = stop.unwrap_or(-len - 1);
        if s < 0 {
            s += len;
        }
        if e < 0 && stop.is_some() {
            e += len;
        }
        s = s.clamp(-1, len - 1);
        e = e.clamp(-1, len - 1);
        let mut idx = s;
        while idx > e {
            if idx >= 0 && idx < len {
                out.push(items[idx as usize]);
            }
            match idx.checked_add(st) {
                Some(next) => idx = next,
                None => break,
            }
        }
    }
    out
}

pub(crate) fn resolve_bool_field(el: &Element, field: &str) -> Option<bool> {
    match canonical_field_name(field).as_ref() {
        "bold" => el.bold,
        "italic" => el.italic,
        "filled" => el.filled.or_else(|| el.attr_bool("filled")),
        "stroked" => el.stroked.or_else(|| el.attr_bool("stroked")),
        "horizontal" => el.is_horizontal(),
        "vertical" => el.is_vertical(),
        other => el.attr_bool(other),
    }
}

#[derive(Clone, Debug)]
enum FieldVal<'a> {
    Bool(bool),
    Number(f64),
    String(&'a str),
    Color([u8; 3]),
}

fn get_field<'a>(el: &'a Element, name: &str) -> Option<FieldVal<'a>> {
    match canonical_field_name(name).as_ref() {
        "x0" => Some(FieldVal::Number(el.bbox.x0)),
        "top" => Some(FieldVal::Number(el.bbox.top)),
        "x1" => Some(FieldVal::Number(el.bbox.x1)),
        "bottom" => Some(FieldVal::Number(el.bbox.bottom)),
        "width" => Some(FieldVal::Number(el.bbox.width())),
        "height" => Some(FieldVal::Number(el.bbox.height())),
        "area" => Some(FieldVal::Number(el.bbox.area())),
        "text" => el.text.as_deref().map(FieldVal::String),
        "font" => el.font.as_deref().map(FieldVal::String),
        "size" => el.size.map(FieldVal::Number),
        "bold" => el.bold.map(FieldVal::Bool),
        "italic" => el.italic.map(FieldVal::Bool),
        "color" => el.color.map(FieldVal::Color),
        "stroke_color" => el.stroke_color.map(FieldVal::Color),
        "filled" => el
            .filled
            .or_else(|| el.attr_bool("filled"))
            .map(FieldVal::Bool),
        "stroked" => el
            .stroked
            .or_else(|| el.attr_bool("stroked"))
            .map(FieldVal::Bool),
        "linewidth" => el.linewidth.map(FieldVal::Number),
        "source" => {
            el.source
                .as_deref()
                .map(FieldVal::String)
                .or_else(|| match el.attrs.get("source") {
                    Some(Value::String(s)) => Some(FieldVal::String(s.as_str())),
                    _ => None,
                })
        }
        "direction" => el.direction.map(|d| FieldVal::String(d.as_str())),
        "confidence" => el.confidence.map(FieldVal::Number),
        "horizontal" => el.is_horizontal().map(FieldVal::Bool),
        "vertical" => el.is_vertical().map(FieldVal::Bool),
        "underline" | "strike" | "highlight" | "checked" => {
            let canon = canonical_field_name(name);
            el.attr_bool(canon.as_ref()).map(FieldVal::Bool)
        }
        other => el
            .attrs
            .get(name)
            .or_else(|| el.attrs.get(other))
            .map(|v| match v {
                Value::Bool(b) => FieldVal::Bool(*b),
                Value::Number(n) => FieldVal::Number(*n),
                Value::String(s) => FieldVal::String(s.as_str()),
                Value::Color(c) => FieldVal::Color(*c),
            }),
    }
}

#[derive(Hash, PartialEq, Eq)]
enum ModeKey<'a> {
    Bool(bool),
    /// Scale-invariant numeric bucket (6 significant figures, `-0.0` normalized to `0.0`).
    Number(i64, i32),
    String(&'a str),
    Color([u8; 3]),
}

fn quantize_mode_f64(n: f64) -> ModeKey<'static> {
    if n == 0.0 || n.abs() < 1e-12 {
        return ModeKey::Number(0, 0);
    }
    let exp = n.abs().log10().floor() as i32;
    let scale = 10.0_f64.powi(5 - exp);
    let mantissa = (n * scale).round() as i64;
    ModeKey::Number(mantissa, exp)
}

fn compute_aggregate(
    attr_name: &str,
    expr: &AggregateExpr,
    pool: &[usize],
    all_elements: &[Element],
) -> Result<Option<ComputedAgg>, Error> {
    let refs: Vec<&Element> = pool.iter().map(|&idx| &all_elements[idx]).collect();
    compute_aggregate_refs(attr_name, expr, &refs)
}

pub(crate) fn compute_aggregate_refs(
    attr_name: &str,
    expr: &AggregateExpr,
    items: &[&Element],
) -> Result<Option<ComputedAgg>, Error> {
    match &expr.func {
        AggregateFunc::ClosestColor(target_str) => {
            let target = parse_color(target_str)?;
            let mut best: Option<(f64, [u8; 3])> = None;
            for &el in items {
                if let Some(FieldVal::Color(rgb)) = get_field(el, attr_name) {
                    let d = delta_e(rgb, target);
                    if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                        best = Some((d, rgb));
                    }
                }
            }
            return Ok(best.map(|(_, rgb)| ComputedAgg::Color(rgb)));
        }
        AggregateFunc::Mode => {
            let mut counts: HashMap<ModeKey<'_>, (usize, usize, ComputedAgg)> = HashMap::new();
            for (pos, &el) in items.iter().enumerate() {
                match get_field(el, attr_name) {
                    Some(FieldVal::Bool(b)) => {
                        counts
                            .entry(ModeKey::Bool(b))
                            .and_modify(|e| e.0 += 1)
                            .or_insert((1, pos, ComputedAgg::Bool(b)));
                    }
                    Some(FieldVal::Number(n)) if n.is_finite() => {
                        let k = quantize_mode_f64(n);
                        counts.entry(k).and_modify(|e| e.0 += 1).or_insert((
                            1,
                            pos,
                            ComputedAgg::Number(if n == 0.0 { 0.0 } else { n }),
                        ));
                    }
                    Some(FieldVal::String(s)) if !s.is_empty() => {
                        counts
                            .entry(ModeKey::String(s))
                            .and_modify(|e| e.0 += 1)
                            .or_insert((1, pos, ComputedAgg::String(s.to_string())));
                    }
                    Some(FieldVal::Color(c)) => {
                        counts
                            .entry(ModeKey::Color(c))
                            .and_modify(|e| e.0 += 1)
                            .or_insert((1, pos, ComputedAgg::Color(c)));
                    }
                    _ => {}
                }
            }
            let winner = counts
                .into_values()
                .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
                .map(|(_, _, v)| v);
            return Ok(apply_agg_arith(winner, expr.arith));
        }
        _ => {}
    }

    let mut nums: Vec<f64> = Vec::new();
    let mut strs: Vec<&str> = Vec::new();
    for &el in items {
        match get_field(el, attr_name) {
            Some(FieldVal::Number(n)) if n.is_finite() => nums.push(n),
            Some(FieldVal::String(s)) if !s.is_empty() => strs.push(s),
            _ => {}
        }
    }

    if !nums.is_empty() {
        let base = match expr.func {
            AggregateFunc::Min => nums.iter().copied().fold(f64::INFINITY, f64::min),
            AggregateFunc::Max => nums.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            AggregateFunc::Avg => nums.iter().sum::<f64>() / nums.len() as f64,
            AggregateFunc::Median => {
                nums.sort_by(f64::total_cmp);
                let n = nums.len();
                if n.is_multiple_of(2) {
                    0.5 * (nums[n / 2 - 1] + nums[n / 2])
                } else {
                    nums[n / 2]
                }
            }
            AggregateFunc::Mode | AggregateFunc::ClosestColor(_) => unreachable!(),
        };
        return Ok(apply_agg_arith(Some(ComputedAgg::Number(base)), expr.arith));
    }

    if !strs.is_empty() {
        let base = match expr.func {
            AggregateFunc::Min => strs
                .into_iter()
                .min()
                .map(|s| ComputedAgg::String(s.to_string())),
            AggregateFunc::Max => strs
                .into_iter()
                .max()
                .map(|s| ComputedAgg::String(s.to_string())),
            _ => None,
        };
        return Ok(base);
    }

    Ok(None)
}

fn apply_agg_arith(
    val: Option<ComputedAgg>,
    arith: Option<(ArithOp, f64, bool)>,
) -> Option<ComputedAgg> {
    let (Some(ComputedAgg::Number(v)), Some((op, scalar, left))) = (val.as_ref(), arith) else {
        return val;
    };
    let (a, b) = if left { (scalar, *v) } else { (*v, scalar) };
    let res = match op {
        ArithOp::Add => a + b,
        ArithOp::Sub => a - b,
        ArithOp::Mul => a * b,
        ArithOp::Div => {
            if b == 0.0 {
                return None;
            }
            a / b
        }
    };
    if res.is_finite() {
        Some(ComputedAgg::Number(res))
    } else {
        None
    }
}

fn match_string_op(a: &str, op: AttrOp, b: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        let lhs = a.to_lowercase();
        let rhs = b.to_lowercase();
        return match_string_op_raw(&lhs, op, &rhs);
    }
    match_string_op_raw(a, op, b)
}

fn match_string_op_raw(lhs: &str, op: AttrOp, rhs: &str) -> bool {
    match op {
        AttrOp::Eq => lhs == rhs,
        AttrOp::Ne => lhs != rhs,
        AttrOp::Contains => lhs.contains(rhs),
        AttrOp::StartsWith => lhs.starts_with(rhs),
        AttrOp::EndsWith => lhs.ends_with(rhs),
        AttrOp::Approx => ocr_score(rhs, lhs) >= crate::fuzzy::DEFAULT_OCR_THRESHOLD,
        AttrOp::Gt => lhs > rhs,
        AttrOp::Gte => lhs >= rhs,
        AttrOp::Lt => lhs < rhs,
        AttrOp::Lte => lhs <= rhs,
        AttrOp::Exists | AttrOp::NotExists => unreachable!(),
    }
}

pub(crate) fn match_attribute(
    el: &Element,
    filter: &AttrFilter,
    agg: Option<&ComputedAgg>,
    coord_approx_tol: Option<f64>,
) -> Result<bool, Error> {
    let field = get_field(el, &filter.name);
    match filter.op {
        AttrOp::Exists => {
            return Ok(match field {
                Some(FieldVal::Bool(b)) => b,
                Some(_) => true,
                None => false,
            });
        }
        AttrOp::NotExists => return Ok(field.is_none()),
        _ => {}
    }

    let Some(actual) = field else {
        return Ok(false);
    };

    if matches!(filter.value, Some(AttrValue::Aggregate(_))) {
        let Some(target) = agg else {
            return Ok(false);
        };
        return Ok(compare_against_agg(
            &actual,
            filter.op,
            target,
            filter.case_insensitive,
            coord_approx_tol,
        ));
    }

    let Some(expected) = &filter.value else {
        return Ok(false);
    };

    match (actual, expected) {
        (FieldVal::Bool(a), AttrValue::Bool(b)) => Ok(match filter.op {
            AttrOp::Eq => a == *b,
            AttrOp::Ne => a != *b,
            _ => false,
        }),
        (FieldVal::Number(a), AttrValue::Number(b)) => {
            Ok(cmp_f64(a, filter.op, *b, coord_approx_tol))
        }
        (FieldVal::Color(rgb), AttrValue::String(color_str)) => {
            let target = match filter.parsed_color {
                Some(c) => c,
                None => parse_color(color_str)?,
            };
            Ok(match filter.op {
                AttrOp::Eq => rgb == target,
                AttrOp::Ne => rgb != target,
                AttrOp::Approx => delta_e(rgb, target) <= DEFAULT_COLOR_DELTA_E,
                _ => false,
            })
        }
        (FieldVal::String(a), AttrValue::String(b)) => {
            Ok(match_string_op(a, filter.op, b, filter.case_insensitive))
        }
        (FieldVal::String(a), AttrValue::Number(b)) => {
            if let Some(raw) = filter.raw_value.as_deref() {
                return Ok(match_string_op(a, filter.op, raw, filter.case_insensitive));
            }
            let b_str = if b.fract() == 0.0 && b.abs() <= (i64::MAX as f64) {
                format!("{}", *b as i64)
            } else {
                b.to_string()
            };
            Ok(match_string_op(
                a,
                filter.op,
                &b_str,
                filter.case_insensitive,
            ))
        }
        _ => Ok(false),
    }
}

fn compare_against_agg(
    actual: &FieldVal<'_>,
    op: AttrOp,
    target: &ComputedAgg,
    case_insensitive: bool,
    coord_approx_tol: Option<f64>,
) -> bool {
    match (actual, target) {
        (FieldVal::Bool(a), ComputedAgg::Bool(b)) => match op {
            AttrOp::Eq => a == b,
            AttrOp::Ne => a != b,
            _ => false,
        },
        (FieldVal::Number(a), ComputedAgg::Number(b)) => cmp_f64(*a, op, *b, coord_approx_tol),
        (FieldVal::String(a), ComputedAgg::String(b)) => {
            match_string_op(a, op, b, case_insensitive)
        }
        (FieldVal::Color(a), ComputedAgg::Color(b)) => match op {
            AttrOp::Eq => a == b,
            AttrOp::Ne => a != b,
            AttrOp::Approx => delta_e(*a, *b) <= DEFAULT_COLOR_DELTA_E,
            _ => false,
        },
        _ => false,
    }
}

fn cmp_f64(a: f64, op: AttrOp, b: f64, coord_approx_tol: Option<f64>) -> bool {
    if a.is_nan() || b.is_nan() {
        return matches!(op, AttrOp::Ne);
    }
    const EPS: f64 = 1e-6;
    let eq_eps = EPS.max(a.abs().max(b.abs()) * 1e-6);
    let approx_eq = a == b || (a - b).abs() <= eq_eps;
    match op {
        AttrOp::Eq => approx_eq,
        AttrOp::Ne => !approx_eq,
        AttrOp::Gt => a > b + eq_eps,
        AttrOp::Gte => a >= b - eq_eps,
        AttrOp::Lt => a < b - eq_eps,
        AttrOp::Lte => a <= b + eq_eps,
        AttrOp::Approx => {
            let tol = coord_approx_tol.unwrap_or_else(|| (b.abs() * NUMERIC_APPROX_RATIO).max(EPS));
            (a - b).abs() <= tol
        }
        _ => false,
    }
}
