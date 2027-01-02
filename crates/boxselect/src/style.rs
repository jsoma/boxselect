//! Opt-in adapter helpers for inferring bold/italic style from PDF font names.
//!
//! Delegates to [`pageful::font_style`] and [`pageful::without_subset_prefix`] so PDF opening
//! and external adapters (`pdfplumber`, `PyMuPDF`, `madder`, `pdf.js`, etc.) always share one
//! font-style rule. The selector evaluator itself stays strictly consume-only (`bold: Option<bool>`,
//! `italic: Option<bool>`).

/// Inferred typography flags from a PDF font name.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FontStyle {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

/// Strip a leading `/` (raw PDF name) and 6-letter PDF subset prefix like
/// `ABCDEF+Arial-BoldMT` -> `Arial-BoldMT`.
pub fn strip_subset_prefix(font_name: &str) -> &str {
    pageful::without_subset_prefix(font_name)
}

/// Infer `(bold, italic)` from a PDF font name via [`pageful::font_style`].
///
/// Returns `None` for opaque or synthetic IDs so adapters do not falsely mark unknown fonts
/// as regular weight. Non-opaque names without recognized style tokens default to
/// `Some(false)`.
pub fn infer_style_from_font(font_name: &str) -> FontStyle {
    let (bold, italic) = pageful::font_style(font_name);
    FontStyle { bold, italic }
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
        for name in [
            "g_d0_f1",
            "sans-serif",
            "F1",
            " ABCDEF+F1",
            "R14",
            "CIDFont+F1",
            "TTE1ED4B98t00",
        ] {
            assert_eq!(
                infer_style_from_font(name),
                FontStyle {
                    bold: None,
                    italic: None,
                },
                "expected {name:?} to be unknown"
            );
        }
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
            infer_style_from_font("HelveticaNeueLTStd-Bd"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("ArialBold-Identity-H"),
            FontStyle {
                bold: Some(true),
                italic: Some(false),
            }
        );
        assert_eq!(
            infer_style_from_font("TimesItalic-WinAnsi"),
            FontStyle {
                bold: Some(false),
                italic: Some(true),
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
