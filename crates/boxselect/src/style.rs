//! Opt-in adapter helpers for inferring bold/italic style from PDF font names.
//!
//! The selector evaluator itself stays strictly consume-only (`bold: Option<bool>`,
//! `italic: Option<bool>`). Adapters for providers that expose real PDF font names
//! (such as `pdfplumber`, `PdfPig`, `Poppler`, `PDFBox`, or `hayro`) can call
//! [`infer_style_from_font`] when building [`Element`](crate::Element) values.
//! Providers with opaque font IDs (such as `pdf.js` `g_d0_f1`) should leave
//! `bold`/`italic` as `None` so elements remain eligible for visual inference later.

/// Inferred typography flags from a PDF font name.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FontStyle {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

/// Strip a leading `/` (raw PDF name) and 6-letter PDF subset prefix like
/// `ABCDEF+Arial-BoldMT` -> `Arial-BoldMT`.
#[cfg(feature = "pdf")]
pub fn strip_subset_prefix(font_name: &str) -> &str {
    pageful::without_subset_prefix(font_name)
}

/// Strip a leading `/` (raw PDF name) and 6-letter PDF subset prefix like
/// `ABCDEF+Arial-BoldMT` -> `Arial-BoldMT`.
#[cfg(not(feature = "pdf"))]
pub fn strip_subset_prefix(font_name: &str) -> &str {
    let trimmed = font_name.trim().trim_start_matches('/');
    if let Some((prefix, rest)) = trimmed.split_once('+') {
        if prefix.len() == 6 && prefix.bytes().all(|b| b.is_ascii_uppercase()) && !rest.is_empty() {
            return rest.trim();
        }
    }
    trimmed
}

/// Infer `(bold, italic)` from a PDF font name via [`pageful::font_style`].
///
/// Returns `None` for opaque or synthetic IDs so adapters do not falsely mark unknown fonts
/// as regular weight. Non-opaque names without recognized style tokens default to
/// `Some(false)`.
#[cfg(feature = "pdf")]
pub fn infer_style_from_font(font_name: &str) -> FontStyle {
    let (bold, italic) = pageful::font_style(font_name);
    FontStyle { bold, italic }
}

#[cfg(not(feature = "pdf"))]
fn is_opaque_clean(clean: &str) -> bool {
    if clean.is_empty() {
        return true;
    }
    let lower = clean.to_ascii_lowercase();
    // pdf.js / Chromium / Skia synthetic IDs
    if lower.starts_with("g_d")
        || lower.starts_with("g_p")
        || lower.starts_with("g_font")
        || lower.starts_with("cidfont+")
        || lower.starts_with("identity-")
    {
        return true;
    }
    // Generic CSS family fallbacks
    if matches!(
        lower.as_str(),
        "sans-serif"
            | "serif"
            | "monospace"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
    ) {
        return true;
    }
    // PDF resource labels like F1, F12, F10000, R7, R14, C2_0, TT0, T1_0, Font1
    if let Some(rest) = lower.strip_prefix("font") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    }
    if let Some(rest) = lower.strip_prefix("tt") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    }
    let bytes = lower.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'f' | b't' | b'c' | b'r') {
        let rest = &bytes[1..];
        if rest.iter().all(|b| b.is_ascii_digit() || *b == b'_')
            && rest.iter().any(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

#[cfg(not(feature = "pdf"))]
fn strip_vendor_suffixes(mut s: &str) -> &str {
    loop {
        let next = s
            .strip_suffix("MT")
            .or_else(|| s.strip_suffix("PS"))
            .or_else(|| s.strip_suffix("Std"))
            .or_else(|| s.strip_suffix("Pro"))
            .or_else(|| s.strip_suffix("Disp"))
            .or_else(|| s.strip_suffix("Subh"))
            .or_else(|| s.strip_suffix("Capt"))
            .or_else(|| s.strip_suffix("SmText"));
        match next {
            Some(stripped) if !stripped.is_empty() => s = stripped,
            _ => return s,
        }
    }
}

#[cfg(not(feature = "pdf"))]
fn split_camel_tokens(part: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = part.chars().collect();
    let mut start = 0usize;
    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let cur = chars[i];
        let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
        let boundary = (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
            || (prev.is_ascii_uppercase() && cur.is_ascii_uppercase() && next_is_lower)
            || (prev.is_ascii_alphabetic() && cur.is_ascii_digit())
            || (prev.is_ascii_digit() && cur.is_ascii_alphabetic());
        if boundary {
            tokens.push(
                chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase(),
            );
            start = i;
        }
    }
    if start < chars.len() {
        tokens.push(
            chars[start..]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase(),
        );
    }
    tokens
}

#[cfg(not(feature = "pdf"))]
fn classify_style_tokens(tokens: &[String], has_separator: bool) -> (bool, bool) {
    let mut bold = false;
    let mut italic = false;

    for (idx, tok) in tokens.iter().enumerate() {
        let is_style_pos = has_separator || idx > 0;
        match tok.as_str() {
            "bold" | "semibold" | "demibold" | "extrabold" | "ultrabold" | "heavy" | "fett"
            | "gras" | "negrita" => bold = true,
            "black" | "demi" | "bd" | "b" | "700" | "800" | "900" | "w6" | "w7" | "w8" | "w9"
                if is_style_pos =>
            {
                bold = true;
            }
            "italic" | "ital" | "oblique" | "slanted" | "kursiv" | "italique" | "cursiva" => {
                italic = true;
            }
            "it" | "obl" | "ob" | "sl" | "i" if is_style_pos => {
                italic = true;
            }
            "bolditalic" | "boldoblique" | "bdit" | "bo" | "bi" if is_style_pos => {
                bold = true;
                italic = true;
            }
            _ => {
                if tok.contains("bold") {
                    bold = true;
                }
                if tok.contains("italic") || tok.contains("oblique") || tok.contains("slanted") {
                    italic = true;
                }
            }
        }
    }

    (bold, italic)
}

/// Infer `(bold, italic)` from a PDF font name.
///
/// Returns `None` for opaque or synthetic IDs so adapters do not falsely mark unknown fonts
/// as regular weight. Non-opaque names without recognized style tokens default to
/// `Some(false)`.
#[cfg(not(feature = "pdf"))]
pub fn infer_style_from_font(font_name: &str) -> FontStyle {
    let clean = strip_subset_prefix(font_name);
    if is_opaque_clean(clean) {
        return FontStyle {
            bold: None,
            italic: None,
        };
    }

    // TeX Computer Modern families (e.g. CMBX10, CMTI10, CMSL10, CMBI10)
    let lower = clean.to_ascii_lowercase();
    if lower.starts_with("cm") {
        let rest = lower.trim_end_matches(|c: char| c.is_ascii_digit());
        if matches!(
            rest,
            "cmbx" | "cmbxsl" | "cmbxti" | "cmbi" | "cmssbx" | "cmb"
        ) {
            let is_it = rest.ends_with("ti") || rest.ends_with("sl") || rest == "cmbi";
            return FontStyle {
                bold: Some(true),
                italic: Some(is_it),
            };
        }
        if matches!(rest, "cmti" | "cmsl" | "cmmi" | "cmsltt" | "cmssi") {
            return FontStyle {
                bold: Some(false),
                italic: Some(true),
            };
        }
    }

    // Split on explicit style separators (-, _, ,, whitespace). When separators are present,
    // inspect the style suffix tokens first so base family names like "BlackadderITC-Regular"
    // or "Academic-Regular" do not trigger false positives.
    let parts: Vec<&str> = clean
        .split(['-', '_', ',', ' '])
        .filter(|p| !p.is_empty())
        .collect();

    let (bold, italic) = if parts.len() > 1 {
        let mut style_tokens = Vec::new();
        for part in &parts[1..] {
            let stripped = strip_vendor_suffixes(part);
            style_tokens.extend(split_camel_tokens(stripped));
        }
        classify_style_tokens(&style_tokens, true)
    } else {
        let stripped = strip_vendor_suffixes(clean);
        // Handle compact Windows TTF names like "ArialBD", "TimesBI", "ArialIT"
        let bytes = stripped.as_bytes();
        let compact_suffix = if bytes.len() > 4 && bytes[bytes.len() - 3].is_ascii_lowercase() {
            match &bytes[bytes.len() - 2..] {
                b"BD" | b"Bd" => Some("bd".to_string()),
                b"BI" => Some("bi".to_string()),
                b"IT" | b"It" => Some("it".to_string()),
                _ => None,
            }
        } else {
            None
        };
        let mut tokens = split_camel_tokens(stripped);
        if let Some(suf) = compact_suffix {
            tokens.push(suf);
        }
        classify_style_tokens(&tokens, false)
    };

    FontStyle {
        bold: Some(bold),
        italic: Some(italic),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_non_ascii_font_names_without_panicking() {
        for name in ["宋体", "微软雅黑", "Минчо", "ABCDEF+宋体"] {
            assert_eq!(
                infer_style_from_font(name),
                FontStyle {
                    bold: Some(false),
                    italic: Some(false),
                }
            );
        }
        assert_eq!(
            infer_style_from_font("ArialBD"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("TimesBI"),
            FontStyle {
                bold: Some(true),
                italic: Some(true),
            }
        );
        assert_eq!(
            infer_style_from_font("ArialIT"),
            FontStyle {
                bold: Some(false),
                italic: Some(true),
            }
        );
    }

    #[test]
    fn recognizes_subset_bold_and_italic() {
        assert_eq!(
            infer_style_from_font("ABCDEF+Arial-BoldMT"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("TimesNewRomanPS-BoldItalicMT"),
            FontStyle {
                bold: Some(true),
                italic: Some(true),
            }
        );
        assert_eq!(
            infer_style_from_font("Helvetica"),
            FontStyle {
                bold: Some(false),
                italic: Some(false),
            }
        );
    }

    #[test]
    fn opaque_fonts_stay_unknown() {
        assert_eq!(
            infer_style_from_font("g_d0_f1"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            infer_style_from_font("sans-serif"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            infer_style_from_font("F1"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            infer_style_from_font(" ABCDEF+F1"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            infer_style_from_font("R14"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            infer_style_from_font("CIDFont+F1"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
        #[cfg(feature = "pdf")]
        assert_eq!(
            infer_style_from_font("TTE1ED4B98t00"),
            FontStyle {
                bold: None,
                italic: None,
            }
        );
    }

    #[test]
    fn handles_real_world_fonts_without_false_positives() {
        assert_eq!(
            infer_style_from_font("ArialBD"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("Arial-BdMT"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("NimbusRomNo9L-ReguItal"),
            FontStyle {
                bold: Some(false),
                italic: Some(true),
            }
        );
        assert_eq!(
            infer_style_from_font("CMBX10"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("Inter-700"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("Academic"),
            FontStyle {
                bold: Some(false),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("BlackadderITC-Regular"),
            FontStyle {
                bold: Some(false),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("BAMBI"),
            FontStyle {
                bold: Some(false),
                italic: Some(false),
            }
        );
    }
}
