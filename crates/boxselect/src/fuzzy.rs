//! OCR-tolerant text matching (`:ocr()`) and Jaro-Winkler similarity.
//!
//! Pipeline summary:
//! - NFKC normalization and Unicode minus normalization before sign/digit checks.
//! - Local numeric and embedded-digit accountability on every candidate window (exact sign,
//!   decimal position, `%`, explicit currency, and digit count; digits only match identical
//!   digits or visual OCR look-alikes like `0/O`, `1/I/l`, `5/S`, `8/B`).
//! - Mark-preserving exact match (`1.0`) ahead of Latin-only diacritic folding (`0.98` cap).
//! - Case-normalized multi-character and single-character visual OCR shape classes.
//! - Whole-word sliding windows plus space-collapsed fallback.

use unicode_normalization::UnicodeNormalization;

/// Default threshold for `:ocr()` matching.
pub const DEFAULT_OCR_THRESHOLD: f64 = 0.85;

/// Multi-character rules safe for short (`<= 3` char) tokens (`Am`/`Ann` and `Fri`/`Fn` excluded).
const MULTI_CHAR_RULES_SHORT: &[(&str, &str)] =
    &[("rn", "m"), ("cl", "d"), ("vv", "w"), ("ii", "u")];

/// Multi-character rules for longer (`>= 4` char) tokens.
const MULTI_CHAR_RULES_LONG: &[(&str, &str)] = &[
    ("rn", "m"),
    ("nn", "m"),
    ("ri", "n"),
    ("cl", "d"),
    ("vv", "w"),
    ("ii", "u"),
];

/// High-confidence visual OCR confusions on lowercased characters for short (`<= 3` char) tokens.
fn shape_class_strict(ch: char) -> char {
    match ch {
        'i' | 'l' | '1' | '|' | '!' => 'I',
        'o' | '0' => 'O',
        's' | '5' | '$' => 'S',
        'b' | '8' => 'B',
        'g' | '6' => 'G',
        '-' | '_' | '~' | '=' => 'H',
        other => other,
    }
}

/// Visual OCR confusions on lowercased characters for longer (`>= 4` char) tokens.
/// Intentionally omits `'e' => 'O'` (prevents `left`/`loft`, `stop`/`step` collisions)
/// and digit-only groups (`2/3/4`, `7/8`).
fn shape_class_long(ch: char) -> char {
    match ch {
        'i' | 'l' | '1' | '|' | '!' => 'I',
        'o' | '0' => 'O',
        's' | '5' | '$' => 'S',
        'b' | '8' => 'B',
        'z' | '2' => 'Z',
        'g' | 'q' | '9' => 'g',
        'u' | 'v' => 'u',
        '-' | '_' | '~' | '=' => 'H',
        other => other,
    }
}

/// Jaro-Winkler similarity in `[0.0, 1.0]` over Unicode scalar values.
pub fn jaro_winkler_similarity(a: &str, b: &str) -> f64 {
    let s1: Vec<char> = a.chars().collect();
    let s2: Vec<char> = b.chars().collect();
    let len1 = s1.len();
    let len2 = s2.len();
    if len1 == 0 && len2 == 0 {
        return 1.0;
    }
    if len1 == 0 || len2 == 0 {
        return 0.0;
    }
    if s1 == s2 {
        return 1.0;
    }

    let match_dist = (len1.max(len2) / 2).saturating_sub(1);
    let mut s1_matches = vec![false; len1];
    let mut s2_matches = vec![false; len2];

    let mut matches = 0usize;
    for i in 0..len1 {
        let start = i.saturating_sub(match_dist);
        let end = (i + match_dist + 1).min(len2);
        for j in start..end {
            if s2_matches[j] || s1[i] != s2[j] {
                continue;
            }
            s1_matches[i] = true;
            s2_matches[j] = true;
            matches += 1;
            break;
        }
    }
    if matches == 0 {
        return 0.0;
    }

    let mut transpositions = 0usize;
    let mut k = 0usize;
    for i in 0..len1 {
        if !s1_matches[i] {
            continue;
        }
        while !s2_matches[k] {
            k += 1;
        }
        if s1[i] != s2[k] {
            transpositions += 1;
        }
        k += 1;
    }

    let m = matches as f64;
    let jaro = (m / len1 as f64 + m / len2 as f64 + (m - transpositions as f64 / 2.0) / m) / 3.0;

    let prefix = s1
        .iter()
        .zip(s2.iter())
        .take(4)
        .take_while(|(c1, c2)| c1 == c2)
        .count() as f64;

    (jaro + prefix * 0.1 * (1.0 - jaro)).min(1.0)
}

/// Indel-based normalized similarity matching `rapidfuzz.fuzz.ratio(a, b) / 100.0`.
pub fn indel_ratio(a: &str, b: &str) -> f64 {
    let s1: Vec<char> = a.chars().collect();
    let s2: Vec<char> = b.chars().collect();
    let total = s1.len() + s2.len();
    if total == 0 {
        return 1.0;
    }
    if s1.is_empty() || s2.is_empty() {
        return 0.0;
    }
    let mut prev = vec![0usize; s2.len() + 1];
    let mut curr = vec![0usize; s2.len() + 1];
    for &c1 in &s1 {
        for (j, &c2) in s2.iter().enumerate() {
            curr[j + 1] = if c1 == c2 {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    (2.0 * prev[s2.len()] as f64) / total as f64
}

fn is_latin_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

/// Non-ASCII combining / spacing vowel marks in Indic, Arabic, Hebrew, Thai, SE Asian, etc.
/// Excludes geometric shapes, checkbox glyphs (`☐`, `☑`), dingbats (`✓`, `✗`), and punctuation.
fn is_script_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F     // Combining Diacritical Marks
        | 0x1AB0..=0x1AFF   // Combining Diacritical Marks Extended
        | 0x1DC0..=0x1DFF   // Combining Diacritical Marks Supplement
        | 0xFE20..=0xFE2F   // Combining Half Marks
        | 0x0591..=0x05BD   // Hebrew accents/points
        | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C7
        | 0x0610..=0x061A   // Arabic harakat
        | 0x064B..=0x065F
        | 0x0670
        | 0x06D6..=0x06ED
        | 0x0900..=0x0903   // Devanagari marks & vowel signs (matras)
        | 0x093A..=0x094F
        | 0x0951..=0x0957
        | 0x0962..=0x0963
        | 0x0981..=0x0983   // Bengali
        | 0x09BC..=0x09CD
        | 0x0A01..=0x0A03   // Gurmukhi
        | 0x0A3C..=0x0A51
        | 0x0A81..=0x0A83   // Gujarati
        | 0x0ABC..=0x0ACD
        | 0x0B01..=0x0B03   // Oriya
        | 0x0B3C..=0x0B57
        | 0x0B82..=0x0BCD   // Tamil
        | 0x0C00..=0x0C4D   // Telugu
        | 0x0C81..=0x0CCD   // Kannada
        | 0x0D00..=0x0D4D   // Malayalam
        | 0x0D81..=0x0DF3   // Sinhala
        | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E // Thai marks
        | 0x0EB1 | 0x0EB4..=0x0EBC | 0x0EC8..=0x0ECD // Lao marks
        | 0x0F18..=0x0F19 | 0x0F35 | 0x0F37 | 0x0F39 | 0x0F71..=0x0F87 | 0x0F8D..=0x0FBC // Tibetan
        | 0x102B..=0x103E | 0x1056..=0x1059 // Myanmar
        | 0x17B4..=0x17D3   // Khmer
        | 0x3099..=0x309A   // Japanese combining dakuten / handakuten
    )
}

fn is_latin_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(
            ch as u32,
            0x00C0..=0x024F | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF
        )
}

/// Strip Latin diacritical marks only (preserves Devanagari, Arabic, Hebrew, Thai marks).
fn fold_latin_diacritics(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_was_latin = false;
    for ch in s.nfkd() {
        if prev_was_latin && is_latin_combining_mark(ch) {
            continue;
        }
        prev_was_latin = is_latin_letter(ch);
        out.push(ch);
    }
    out.nfc().collect()
}

/// Unicode-aware edge trim: keeps Unicode alphanumerics, script marks, and meaningful
/// trailing technical symbols (`+`, `#`, `%`), while trimming punctuation and checkbox symbols.
fn trim_edge_punct(s: &str) -> &str {
    let s = s.trim_start_matches(|c: char| !c.is_alphanumeric() && !is_script_mark(c));
    s.trim_end_matches(|c: char| {
        !c.is_alphanumeric() && !is_script_mark(c) && !matches!(c, '+' | '#' | '%')
    })
}

fn is_currency_char(c: char) -> bool {
    matches!(c, '$' | '€' | '£' | '¥' | '₹')
}

/// Trim outer sentence punctuation (`.`, `,`, `;`, `:`, `!`, `?`, quotes, brackets, checkboxes)
/// WITHOUT stripping minus/plus signs, currency symbols, `%`, accounting parentheses `(...)`,
/// or a leading decimal point immediately before a digit (`.42`).
fn trim_outer_sentence_punct(s: &str) -> &str {
    let is_trim = |c: char| -> bool {
        if c.is_alphanumeric() || is_script_mark(c) {
            return false;
        }
        !matches!(c, '-' | '+' | '(' | ')' | '%') && !is_currency_char(c)
    };
    let mut cur = s.trim();
    while let Some(first) = cur.chars().next() {
        if first == '.' {
            let mut rest = cur.chars();
            let _ = rest.next();
            if rest.next().map(is_decimal_digit).unwrap_or(false) {
                break;
            }
            cur = &cur[first.len_utf8()..];
            continue;
        }
        if is_trim(first) {
            cur = &cur[first.len_utf8()..];
        } else {
            break;
        }
    }
    cur = cur.trim_end_matches(is_trim);
    cur.trim()
}

/// Normalize NFKC + Unicode minus signs (`−`, `–`, `—`, `－`) to ASCII `'-'`.
fn nfkc_and_minus(raw: &str) -> String {
    raw.nfkc()
        .map(|c| match c {
            '\u{2212}' | '\u{2013}' | '\u{2014}' | '\u{FE63}' | '\u{FF0D}' => '-',
            other => other,
        })
        .collect()
}

/// Map ASCII and common Unicode decimal digits (`Nd`) to their `'0'..='9'` value.
fn decimal_digit_value(c: char) -> Option<u8> {
    let cp = c as u32;
    let base = match cp {
        0x0030..=0x0039 => 0x0030, // ASCII
        0x0660..=0x0669 => 0x0660, // Arabic-Indic
        0x06F0..=0x06F9 => 0x06F0, // Extended Arabic-Indic
        0x0966..=0x096F => 0x0966, // Devanagari
        0x09E6..=0x09EF => 0x09E6, // Bengali
        0x0A66..=0x0A6F => 0x0A66, // Gurmukhi
        0x0AE6..=0x0AEF => 0x0AE6, // Gujarati
        0x0B66..=0x0B6F => 0x0B66, // Oriya
        0x0BE6..=0x0BEF => 0x0BE6, // Tamil
        0x0C66..=0x0C6F => 0x0C66, // Telugu
        0x0CE6..=0x0CEF => 0x0CE6, // Kannada
        0x0D66..=0x0D6F => 0x0D66, // Malayalam
        0x0E50..=0x0E59 => 0x0E50, // Thai
        0x0ED0..=0x0ED9 => 0x0ED0, // Lao
        0x0F20..=0x0F29 => 0x0F20, // Tibetan
        0x1040..=0x1049 => 0x1040, // Myanmar
        0x17E0..=0x17E9 => 0x17E0, // Khmer
        _ => return None,
    };
    Some((cp - base) as u8)
}

fn is_decimal_digit(c: char) -> bool {
    decimal_digit_value(c).is_some()
}

fn is_ocr_digit_like(c: char) -> bool {
    is_decimal_digit(c)
        || matches!(
            c,
            'O' | 'o'
                | 'Q'
                | 'I'
                | 'i'
                | 'l'
                | 'L'
                | '|'
                | '!'
                | 'S'
                | 's'
                | '$'
                | 'B'
                | 'b'
                | 'G'
                | 'g'
                | 'q'
                | 'Z'
                | 'z'
        )
}

/// True when a decimal digit `digit` can match `other` (either the exact same digit value
/// or a visual OCR look-alike letter, never a different decimal digit).
fn digit_compatible_char(digit: char, other: char) -> bool {
    let Some(d1) = decimal_digit_value(digit) else {
        return false;
    };
    if let Some(d2) = decimal_digit_value(other) {
        return d1 == d2;
    }
    match d1 {
        0 => matches!(other, 'o' | 'O' | 'Q'),
        1 => matches!(other, 'i' | 'I' | 'l' | 'L' | '|' | '!'),
        2 => matches!(other, 'z' | 'Z'),
        5 => matches!(other, 's' | 'S' | '$'),
        6 => matches!(other, 'g' | 'G'),
        8 => matches!(other, 'b' | 'B'),
        9 => matches!(other, 'g' | 'q'),
        _ => false,
    }
}

/// Parsed numeric/signed structure of a token AFTER NFKC and outer sentence-punctuation trimming.
struct SignedNumeric {
    negative: bool,
    percent: bool,
    currency: Option<char>,
    pure_digits: bool,
    canonical: String,
}

fn is_valid_us_thousands(int_part: &str) -> bool {
    let mut parts = int_part.split(',');
    let Some(first) = parts.next() else {
        return false;
    };
    let first_len = first.chars().count();
    if first_len == 0 || first_len > 3 {
        return false;
    }
    let mut count = 0usize;
    for grp in parts {
        if grp.chars().count() != 3 {
            return false;
        }
        count += 1;
    }
    count > 0
}

fn strip_leading_currency<'a>(s: &'a str, cur: &mut Option<char>) -> &'a str {
    let mut r = s.trim();
    while let Some(c) = r.chars().next() {
        if is_currency_char(c) {
            if cur.is_none() {
                *cur = Some(c);
            }
            r = r[c.len_utf8()..].trim_start();
        } else {
            break;
        }
    }
    r
}

fn strip_trailing_currency<'a>(s: &'a str, cur: &mut Option<char>) -> &'a str {
    let mut r = s.trim();
    while let Some(c) = r.chars().next_back() {
        if is_currency_char(c) {
            if cur.is_none() {
                *cur = Some(c);
            }
            r = r[..r.len() - c.len_utf8()].trim_end();
        } else {
            break;
        }
    }
    r
}

fn parse_signed_numeric(raw_nfkc: &str) -> Option<SignedNumeric> {
    let t = trim_outer_sentence_punct(raw_nfkc);
    if t.is_empty() {
        return None;
    }
    let mut currency: Option<char> = None;

    // Accounting parentheses: `(42)`, `(-42)`, `($42)`, `(42€)`, `(€ 42)`
    let (neg, mut inner) = if t.starts_with('(') && t.ends_with(')') && t.len() > 2 {
        let inside = t[1..t.len() - 1].trim();
        let inside = strip_leading_currency(inside, &mut currency);
        let inside = inside
            .strip_prefix('-')
            .or_else(|| inside.strip_prefix('+'))
            .map(str::trim)
            .unwrap_or(inside);
        (true, inside)
    } else {
        let s = strip_leading_currency(t, &mut currency);
        if let Some(rest) = s.strip_prefix('-') {
            (true, rest.trim())
        } else if let Some(rest) = s.strip_prefix('+') {
            (false, rest.trim())
        } else {
            (false, s)
        }
    };

    inner = strip_leading_currency(inner, &mut currency);
    inner = strip_trailing_currency(inner, &mut currency);
    let mut percent = false;
    if let Some(before_pct) = inner.strip_suffix('%') {
        percent = true;
        inner = before_pct.trim_end();
    }
    // Re-check currency after stripping `%` (e.g. `-42€`)
    inner = strip_trailing_currency(inner, &mut currency);
    let core = inner.trim().trim_end_matches(['.', ',', ';', ':']);
    if core.is_empty() {
        return None;
    }

    let (int_part, frac_part) = match core.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (core, None),
    };
    let strip_commas = int_part.contains(',')
        && frac_part.map(|f| !f.contains(',')).unwrap_or(true)
        && is_valid_us_thousands(int_part);

    let mut has_digit = false;
    let mut all_digits = true;
    let mut all_ocr_digit_like = true;
    let mut canonical = String::with_capacity(core.len());
    for ch in core.chars() {
        if ch == ',' {
            if !strip_commas {
                canonical.push(',');
            }
            continue;
        }
        if ch == '.' {
            canonical.push('.');
            continue;
        }
        if is_decimal_digit(ch) {
            has_digit = true;
        } else {
            all_digits = false;
            if !is_ocr_digit_like(ch) {
                all_ocr_digit_like = false;
            }
        }
        canonical.push(ch);
    }
    if !has_digit || !all_ocr_digit_like {
        return None;
    }
    Some(SignedNumeric {
        negative: neg,
        percent,
        currency,
        pure_digits: all_digits,
        canonical,
    })
}

fn signed_numeric_compatible(qn: &SignedNumeric, cn: &SignedNumeric) -> bool {
    if qn.negative != cn.negative || qn.percent != cn.percent {
        return false;
    }
    if let (Some(qc), Some(cc)) = (qn.currency, cn.currency) {
        if qc != cc {
            return false;
        }
    }
    let qc: Vec<char> = qn.canonical.chars().collect();
    let cc: Vec<char> = cn.canonical.chars().collect();
    if qc.len() != cc.len() {
        return false;
    }
    for (&a, &b) in qc.iter().zip(cc.iter()) {
        if a == '.' || b == '.' || a == ',' || b == ',' {
            if a != b {
                return false;
            }
            continue;
        }
        if is_decimal_digit(a) {
            if !digit_compatible_char(a, b) {
                return false;
            }
        } else if is_decimal_digit(b) {
            if !digit_compatible_char(b, a) {
                return false;
            }
        } else if a.to_lowercase().ne(b.to_lowercase()) {
            return false;
        }
    }
    true
}

fn alnum_chars(s: &str) -> Vec<char> {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Check whether a digit-bearing query token `qt` is numerically compatible with candidate token `ct`.
fn digit_token_compatible(qt: &str, ct: &str) -> bool {
    match (parse_signed_numeric(qt), parse_signed_numeric(ct)) {
        (Some(qn), Some(cn)) => signed_numeric_compatible(&qn, &cn),
        (Some(_), None) | (None, Some(_)) => false,
        (None, None) => {
            // Mixed alphanumeric ID token containing digits (e.g. `INS-1234`, `Y0rk`)
            if qt.ends_with('%') != ct.ends_with('%') {
                return false;
            }
            let qa = alnum_chars(qt);
            let ca = alnum_chars(ct);
            if qa.len() != ca.len() || qa.is_empty() {
                return false;
            }
            for (&a, &b) in qa.iter().zip(ca.iter()) {
                if is_decimal_digit(a) {
                    if !digit_compatible_char(a, b) {
                        return false;
                    }
                } else if is_decimal_digit(b) && !digit_compatible_char(b, a) {
                    return false;
                }
            }
            true
        }
    }
}

/// Ensure numeric and digit-bearing tokens agree locally inside a candidate window:
/// - Standalone `SignedNumeric` tokens in query and candidate window must match 1-to-1 in order
///   (exact sign, decimal position, `%`, explicit currency, digit count, OCR look-alikes only).
///   This prevents skipping a conflicting number (e.g. `"Inspection Number 8"` matching
///   `"Inspection Number 7 of 8"`).
/// - Mixed alphanumeric tokens containing digits (e.g. `"INS-1234"`, `"Y0rk"`) must each match
///   an ordered compatible token in the candidate window.
fn window_numbers_compatible(q_toks: &[String], c_toks: &[String]) -> bool {
    let q_signed: Vec<SignedNumeric> = q_toks
        .iter()
        .filter_map(|t| parse_signed_numeric(t))
        .collect();
    let c_signed: Vec<SignedNumeric> = c_toks
        .iter()
        .filter_map(|t| parse_signed_numeric(t))
        .collect();

    if q_signed.len() != c_signed.len() {
        return false;
    }
    for (qn, cn) in q_signed.iter().zip(c_signed.iter()) {
        if !signed_numeric_compatible(qn, cn) {
            return false;
        }
    }

    // Check mixed alphanumeric tokens containing decimal digits (not standalone SignedNumeric)
    let mut c_pos = 0usize;
    for qt in q_toks {
        if parse_signed_numeric(qt).is_some() || !qt.chars().any(is_decimal_digit) {
            continue;
        }
        let mut matched = false;
        while c_pos < c_toks.len() {
            let ct = &c_toks[c_pos];
            c_pos += 1;
            if digit_token_compatible(qt, ct) {
                matched = true;
                break;
            }
        }
        if !matched {
            return false;
        }
    }
    true
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_preserving_marks(raw_nfkc: &str) -> String {
    let trimmed = trim_edge_punct(raw_nfkc.trim());
    collapse_ws(trimmed).to_lowercase()
}

fn shape_compress(raw_nfkc: &str, strict: bool) -> String {
    let trimmed = trim_edge_punct(raw_nfkc.trim());
    let mut s = collapse_ws(&fold_latin_diacritics(trimmed)).to_lowercase();
    let rules = if strict {
        MULTI_CHAR_RULES_SHORT
    } else {
        MULTI_CHAR_RULES_LONG
    };
    for &(pat, rep) in rules {
        s = s.replace(pat, rep);
    }
    if strict {
        s.chars().map(shape_class_strict).collect()
    } else {
        s.chars().map(shape_class_long).collect()
    }
}

fn score_pair_v2(q_nfkc: &str, c_nfkc: &str) -> f64 {
    // 1. Check signed / numeric structure BEFORE stripping punctuation
    let q_num = parse_signed_numeric(q_nfkc);
    let c_num = parse_signed_numeric(c_nfkc);
    match (&q_num, &c_num) {
        (Some(qn), Some(cn)) => {
            if !signed_numeric_compatible(qn, cn) {
                return 0.0;
            }
            if qn.pure_digits && cn.pure_digits {
                return 1.0;
            }
        }
        (Some(_), None) => return 0.0,
        (None, Some(cn)) if cn.negative || cn.percent => return 0.0,
        (None, _) => {}
    }

    // 2. Local token-level numeric & embedded-digit agreement
    let q_toks = clean_tokens(q_nfkc);
    let c_toks = clean_tokens(c_nfkc);
    if !q_toks.is_empty() && !window_numbers_compatible(&q_toks, &c_toks) {
        return 0.0;
    }

    // 3. Mark-preserving exact match scores 1.0 (`"sí"` beats `"si"`)
    let q_exact = normalize_preserving_marks(q_nfkc);
    let c_exact = normalize_preserving_marks(c_nfkc);
    if q_exact.is_empty() || c_exact.is_empty() {
        return 0.0;
    }
    if q_exact == c_exact {
        return 1.0;
    }

    // 4. Per-window digit requirement for digits-only queries
    if q_exact.chars().all(is_decimal_digit) && !c_exact.chars().any(is_decimal_digit) {
        return 0.0;
    }

    // 5. Latin-only diacritic-folded exact match scores 0.98
    let q_fold = fold_latin_diacritics(&q_exact);
    let c_fold = fold_latin_diacritics(&c_exact);
    if q_fold == c_fold {
        return 0.98;
    }

    let q_len = q_fold.chars().count();
    let c_len = c_fold.chars().count();

    // 6. Short tokens (`<= 3` chars on either side): strict OCR shape equivalence only
    if q_len <= 3 {
        let sq = shape_compress(q_nfkc, true);
        let sc = shape_compress(c_nfkc, true);
        return if !sq.is_empty() && sq == sc {
            0.95
        } else {
            0.0
        };
    }

    // 7. Symmetric forward + reverse Jaro-Winkler + case-normalized shape Indel + length ratio
    let jw_f = jaro_winkler_similarity(&q_fold, &c_fold);
    let q_rev: String = q_fold.chars().rev().collect();
    let c_rev: String = c_fold.chars().rev().collect();
    let jw_r = jaro_winkler_similarity(&q_rev, &c_rev);
    let jw = 0.5 * (jw_f + jw_r);

    let sq = shape_compress(q_nfkc, false);
    let sc = shape_compress(c_nfkc, false);
    let shape_lev = indel_ratio(&sq, &sc);
    let lr = (q_len.min(c_len) as f64) / (q_len.max(c_len) as f64);

    0.35 * jw + 0.45 * shape_lev + 0.20 * lr
}

fn is_prefix_punct_only(tok: &str) -> bool {
    !tok.is_empty()
        && tok
            .chars()
            .all(|c| matches!(c, '(' | '-' | '+') || is_currency_char(c))
}

fn is_suffix_punct_only(tok: &str) -> bool {
    !tok.is_empty()
        && tok
            .chars()
            .all(|c| matches!(c, ')' | '%' | '.' | ',' | ';' | ':') || is_currency_char(c))
        && tok
            .chars()
            .any(|c| matches!(c, ')' | '%') || is_currency_char(c))
}

/// Split into whitespace tokens while binding spaced sign/currency/accounting-paren prefixes
/// and trailing `%`/currency/closing-`)` suffixes onto **at most one** numeric body token
/// (`"- 42 7"` -> `["-42", "7"]`, `"42 %"` -> `["42%"]`, `"42 €"` -> `["42€"]`, `"( $ 42 )"` -> `["($42)"]`).
fn clean_tokens(raw_nfkc: &str) -> Vec<String> {
    let raw_toks: Vec<&str> = raw_nfkc.split_whitespace().collect();
    let mut merged: Vec<String> = Vec::with_capacity(raw_toks.len());
    let mut i = 0;
    while i < raw_toks.len() {
        // 1. Collect optional prefix-only tokens: `(`, `-`/`+`, currency (at most 3, no digits)
        let mut j = i;
        while j < raw_toks.len() && j < i + 3 && is_prefix_punct_only(raw_toks[j]) {
            j += 1;
        }
        // 2. Expect exactly ONE numeric body token at raw_toks[j]
        if j < raw_toks.len() && raw_toks[j].chars().any(is_decimal_digit) {
            let mut end = j + 1;
            // 3. Attach optional trailing `%`, currency, or closing `)` suffix tokens (no digits!)
            while end < raw_toks.len() && end <= j + 3 && is_suffix_punct_only(raw_toks[end]) {
                end += 1;
            }
            if end > i + 1 {
                let candidate: String = raw_toks[i..end].concat();
                if parse_signed_numeric(&candidate).is_some() {
                    merged.push(candidate);
                    i = end;
                    continue;
                }
            }
        }
        merged.push(raw_toks[i].to_string());
        i += 1;
    }

    merged
        .into_iter()
        .filter_map(|tok| {
            if parse_signed_numeric(&tok).is_some() {
                Some(trim_outer_sentence_punct(&tok).to_string())
            } else {
                let t = trim_edge_punct(&tok);
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            }
        })
        .collect()
}

/// OCR-tolerant score in `[0.0, 1.0]` using whole-word token windows, case-normalized
/// visual shape classes, symmetric Jaro-Winkler, and local numeric/sign accountability.
pub fn ocr_score(query: &str, candidate: &str) -> f64 {
    if query.trim().is_empty() || candidate.trim().is_empty() {
        return 0.0;
    }

    let q_nfkc = nfkc_and_minus(query);
    let c_nfkc = nfkc_and_minus(candidate);

    let q_toks = clean_tokens(&q_nfkc);
    let c_toks = clean_tokens(&c_nfkc);
    if q_toks.is_empty() || c_toks.is_empty() {
        return score_pair_v2(&q_nfkc, &c_nfkc);
    }

    let q_clean = q_toks.join(" ");
    let n_q = q_toks.len();
    let n_c = c_toks.len();

    let mut best = score_pair_v2(&q_nfkc, &c_nfkc);
    if best >= 1.0 {
        return 1.0;
    }
    if q_clean != q_nfkc {
        let s = score_pair_v2(&q_clean, &c_toks.join(" "));
        if s > best {
            best = s;
            if best >= 1.0 {
                return 1.0;
            }
        }
    }

    // Space-collapsed fallback when token counts differ (e.g. "Date of Birth" vs "DateofBirth").
    // Must still satisfy local numeric accountability against the original token lists.
    if n_q != n_c
        && parse_signed_numeric(&q_nfkc).is_none()
        && window_numbers_compatible(&q_toks, &c_toks)
    {
        let q_nosp = q_toks.join("");
        let c_nosp = c_toks.join("");
        if q_nosp.chars().count() >= 4 {
            let s = score_pair_v2(&q_nosp, &c_nosp) * 0.96;
            if s > best {
                best = s;
            }
        }
    }

    // Whole-word sliding windows when candidate has at least as many tokens as query
    if n_c >= n_q {
        let mut window_sizes = vec![n_q];
        if n_q < n_c {
            window_sizes.push(n_q + 1);
        }
        if n_q >= 2 {
            window_sizes.push(n_q - 1);
        }
        for ws in window_sizes {
            for i in 0..=(n_c - ws) {
                let win_slice = &c_toks[i..i + ws];
                if !window_numbers_compatible(&q_toks, win_slice) {
                    continue;
                }
                let win = win_slice.join(" ");
                let s = score_pair_v2(&q_clean, &win);
                if s > best {
                    best = s;
                    if best >= 1.0 {
                        return 1.0;
                    }
                }
            }
        }
    }

    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_v2_true_positives() {
        assert!(ocr_score("Chicago, Ill.", "Chicago, II..") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Total", "T0tal") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Total", "Grand T0tal") >= DEFAULT_OCR_THRESHOLD);
        assert_eq!(ocr_score("Total", "Grand Total: $42.00"), 1.0);
        assert!(ocr_score("Total", "(T0tal) $42") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Reviewer", "Rev1ewer") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("arm", "arrn") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("ARM", "ARRN") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("DOB", "D0B") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("DOB", "d0b") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("ALL", "A11") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("LABEL", "1abe1") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Policy 12345", "Policy 1234S") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("New Y0rk, N.Y.", "New York, N.Y.") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Inspection Number 7", "Inspection Nurnber 7") >= DEFAULT_OCR_THRESHOLD);
        assert_eq!(
            ocr_score(
                "Inspection Number 7",
                "Inspection Number 8 / Inspection Number 7"
            ),
            1.0
        );
        assert_eq!(ocr_score("A - B", "Item: A - B total"), 1.0);
        assert!(ocr_score("Resume", "Résumé") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Date of Birth", "DateofBirth") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("2024", "2O24") >= DEFAULT_OCR_THRESHOLD);
        assert_eq!(ocr_score("2024", "2024."), 1.0);
        assert_eq!(ocr_score("42", "42,"), 1.0);
        assert_eq!(ocr_score("1,000", "1000"), 1.0);
        assert_eq!(ocr_score("Yes", "☐Yes"), 1.0);
        assert_eq!(ocr_score("Yes", "Yes✓"), 1.0);
        assert!(ocr_score("15", "1S") >= DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("50", "5O") >= DEFAULT_OCR_THRESHOLD);
    }

    #[test]
    fn ocr_v2_rejects_false_positives() {
        assert!(ocr_score("Total", "Subtotal") < DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("Total", "Subtotal: $42.00") < DEFAULT_OCR_THRESHOLD);
        assert_eq!(ocr_score("Age", "Page"), 0.0);
        assert!(ocr_score("Date", "Updated") < DEFAULT_OCR_THRESHOLD);
        assert_eq!(ocr_score("Tax", "Syntax"), 0.0);
        assert_eq!(ocr_score("2024", "4042"), 0.0);
        assert_eq!(ocr_score("2024", "2023"), 0.0);
        assert_eq!(ocr_score("cat", "eat"), 0.0);
        assert_eq!(ocr_score("bat", "hat"), 0.0);
        assert_eq!(ocr_score("Tax", "Fax"), 0.0);
        assert_eq!(ocr_score("Net", "Not"), 0.0);
        assert_eq!(ocr_score("Am", "Ann"), 0.0);
        assert_eq!(ocr_score("Fri", "Fn"), 0.0);
        assert_eq!(ocr_score("15", "IS"), 0.0);
        assert_eq!(ocr_score("15", "IS 88"), 0.0);
        assert_eq!(ocr_score("50", "SO"), 0.0);
    }

    #[test]
    fn ocr_v2_unicode_and_signs_preserved() {
        assert_eq!(ocr_score("合計", "合計"), 1.0);
        assert_eq!(ocr_score("Итого", "Итого"), 1.0);
        assert_eq!(ocr_score("الإجمالي", "الإجمالي"), 1.0);
        assert_eq!(ocr_score("कुल", "कुल"), 1.0);
        assert!(ocr_score("कुल", "कल") < DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("कुल", "कला") < DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("sí", "sí") > ocr_score("sí", "si"));
        assert_eq!(ocr_score("42", "-42"), 0.0);
        assert_eq!(ocr_score("42", "-42;"), 0.0);
        assert_eq!(ocr_score("42", "(42)."), 0.0);
        assert_eq!(ocr_score("42", "\u{2212}42"), 0.0);
        assert_eq!(ocr_score("42", "－４２"), 0.0);
        assert_eq!(ocr_score("42", "- 42"), 0.0);
        assert_eq!(ocr_score("42", "( 42 )"), 0.0);
        assert_eq!(ocr_score("٤٢", "-٤٢"), 0.0);
        assert_eq!(ocr_score("2024", "-2O24"), 0.0);
        assert_eq!(ocr_score("-42", "-42"), 1.0);
        assert_eq!(ocr_score("42", "-42€"), 0.0);
        assert_eq!(ocr_score("42", "(-42)"), 0.0);
        assert_eq!(ocr_score("42", "42%"), 0.0);
        assert_eq!(ocr_score("$100", "€100"), 0.0);
        assert_eq!(ocr_score("Total -42", "Total 42"), 0.0);
        assert_eq!(ocr_score("Total 42", "Total 42%"), 0.0);
        assert_eq!(ocr_score("Total 12.50", "Total 125.0"), 0.0);
        assert_eq!(ocr_score("INS-1234", "INS-1284"), 0.0);
        assert_eq!(ocr_score("INS-1234", "INS-12345"), 0.0);
        assert_eq!(ocr_score("Policy 12345", "Policy 12346"), 0.0);
        assert_eq!(ocr_score("Room 101", "Room 107"), 0.0);
        assert_eq!(ocr_score("Inspection Number 7", "Inspection Number"), 0.0);
        assert_eq!(ocr_score("Inspection Number 7", "Inspection Number 8"), 0.0);
        assert!(ocr_score("Inspection Number 8", "Inspection Number 7 of 8") < 0.5);
        assert_eq!(ocr_score("Total -427", "Total - 42 7"), 0.0);
        assert_eq!(ocr_score("Total -42", "Total - 42 7"), 1.0);
        assert_eq!(ocr_score("Total $427", "Total $ 42 7"), 0.0);
        assert_eq!(ocr_score("Total 42", "Total 42 %"), 0.0);
        assert_eq!(ocr_score("Total 42%", "Total 42 %"), 1.0);
        assert_eq!(ocr_score("Total 42", "Total 42\u{00a0}%"), 0.0);
        assert_eq!(ocr_score("Total 42%", "Total 42\u{00a0}%"), 1.0);
        assert_eq!(ocr_score("Total $42", "Total 42 €"), 0.0);
        assert!(ocr_score("left", "loft") < DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("stop", "step") < DEFAULT_OCR_THRESHOLD);
        assert!(ocr_score("C++", "Vitamin C") < DEFAULT_OCR_THRESHOLD);
    }
}
