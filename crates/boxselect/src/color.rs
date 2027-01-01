//! Pure-Rust CSS color parsing, PDF component conversion (grey/RGB/CMYK), and CIEDE2000 Delta-E.

use crate::error::Error;

/// Default perceptual Delta-E tolerance for `[color~="..."]` (matches natural-pdf).
pub const DEFAULT_COLOR_DELTA_E: f64 = 20.0;

/// Convert a PDF/JS/Python numeric color sequence (1-element grey, 3-element RGB, or
/// 4-element unit CMYK) into 8-bit sRGB `[r, g, b]`.
///
/// - 1-element `[g]`: when `unit_rgb` is `true`, expects `0.0..=1.0` and scales by 255;
///   otherwise expects `0.0..=255.0`.
/// - 3-element `[r, g, b]`: when `unit_rgb` is `true`, expects `0.0..=1.0` and scales by 255;
///   otherwise expects `0.0..=255.0`.
/// - 4-element `[c, m, y, k]`: expects PDF unit CMYK in `0.0..=1.0` and converts via the
///   standard device-independent approximation (`r = 255 * (1 - c) * (1 - k)`).
///
/// Out-of-range or non-finite values return `None`.
pub fn rgb_from_components(vals: &[f64], unit_rgb: bool) -> Option<[u8; 3]> {
    if vals.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let scale_channel = |v: f64, unit: bool| -> Option<u8> {
        if unit {
            if !(0.0..=1.0).contains(&v) {
                return None;
            }
            Some((v * 255.0).round() as u8)
        } else {
            if !(0.0..=255.0).contains(&v) {
                return None;
            }
            Some(v.round() as u8)
        }
    };
    match vals.len() {
        1 => {
            let b = scale_channel(vals[0], unit_rgb)?;
            Some([b, b, b])
        }
        3 => Some([
            scale_channel(vals[0], unit_rgb)?,
            scale_channel(vals[1], unit_rgb)?,
            scale_channel(vals[2], unit_rgb)?,
        ]),
        4 => {
            if vals.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return None;
            }
            let (c, m, y, k) = (vals[0], vals[1], vals[2], vals[3]);
            let r = (255.0 * (1.0 - c) * (1.0 - k)).round() as u8;
            let g = (255.0 * (1.0 - m) * (1.0 - k)).round() as u8;
            let b = (255.0 * (1.0 - y) * (1.0 - k)).round() as u8;
            Some([r, g, b])
        }
        _ => None,
    }
}

/// Format an 8-bit sRGB triple as lowercase `#rrggbb`.
pub fn format_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// Parse a hex (`#rgb`, `#rrggbb`), `rgb(...)`, tuple `(r, g, b)`, or CSS named color into `[r, g, b]`.
pub fn parse_color(input: &str) -> Result<[u8; 3], Error> {
    let s = input.trim();
    if s.is_empty() {
        return Err(Error::InvalidColor("empty color string".into()));
    }

    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex, input);
    }

    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|t| t.strip_suffix(')')) {
        return parse_rgb_components_str(inner, input, false);
    }
    if let Some(inner) = lower.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        return parse_rgb_components_str(inner, input, true);
    }

    named_color(&lower).ok_or_else(|| Error::InvalidColor(format!("unknown color {input:?}")))
}

fn parse_hex(hex: &str, original: &str) -> Result<[u8; 3], Error> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::InvalidColor(format!(
            "invalid hex color {original:?}"
        )));
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).unwrap();
            let g = u8::from_str_radix(&hex[1..2], 16).unwrap();
            let b = u8::from_str_radix(&hex[2..3], 16).unwrap();
            Ok([r * 17, g * 17, b * 17])
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).unwrap();
            let g = u8::from_str_radix(&hex[2..4], 16).unwrap();
            let b = u8::from_str_radix(&hex[4..6], 16).unwrap();
            Ok([r, g, b])
        }
        _ => Err(Error::InvalidColor(format!(
            "expected 3 or 6 hex digits in {original:?}"
        ))),
    }
}

fn parse_rgb_components_str(
    inner: &str,
    original: &str,
    allow_unit_tuple: bool,
) -> Result<[u8; 3], Error> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(Error::InvalidColor(format!(
            "expected 3 RGB components in {original:?}"
        )));
    }
    let mut vals = [0.0f64; 3];
    let mut has_dot = false;
    for (slot, part) in vals.iter_mut().zip(parts.iter()) {
        if part.contains('.') {
            has_dot = true;
        }
        *slot = part.parse::<f64>().map_err(|_| {
            Error::InvalidColor(format!("bad RGB component {part:?} in {original:?}"))
        })?;
        if !slot.is_finite() {
            return Err(Error::InvalidColor(format!(
                "non-finite RGB in {original:?}"
            )));
        }
    }
    let unit_rgb = allow_unit_tuple && has_dot && vals.iter().all(|&v| (0.0..=1.0).contains(&v));
    rgb_from_components(&vals, unit_rgb).ok_or_else(|| Error::InvalidColor(original.into()))
}

fn named_color(name: &str) -> Option<[u8; 3]> {
    Some(match name {
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "lime" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" | "aqua" => [0, 255, 255],
        "magenta" | "fuchsia" => [255, 0, 255],
        "gray" | "grey" => [128, 128, 128],
        "silver" => [192, 192, 192],
        "darkgray" | "darkgrey" => [169, 169, 169],
        "lightgray" | "lightgrey" => [211, 211, 211],
        "maroon" => [128, 0, 0],
        "darkred" => [139, 0, 0],
        "crimson" => [220, 20, 60],
        "orange" => [255, 165, 0],
        "darkorange" => [255, 140, 0],
        "gold" => [255, 215, 0],
        "olive" => [128, 128, 0],
        "darkgreen" => [0, 100, 0],
        "teal" => [0, 128, 128],
        "navy" => [0, 0, 128],
        "darkblue" => [0, 0, 139],
        "royalblue" => [65, 105, 225],
        "skyblue" => [135, 206, 235],
        "lightblue" => [173, 216, 230],
        "purple" => [128, 0, 128],
        "indigo" => [75, 0, 130],
        "violet" => [238, 130, 238],
        "pink" => [255, 192, 203],
        "brown" => [165, 42, 42],
        "tan" => [210, 180, 140],
        "beige" => [245, 245, 220],
        "coral" => [255, 127, 80],
        "salmon" => [250, 128, 114],
        "turquoise" => [64, 224, 208],
        _ => return None,
    })
}

/// Convert sRGB `[0..=255]` to CIE Lab (D65 illuminant).
pub fn rgb_to_lab(rgb: [u8; 3]) -> (f64, f64, f64) {
    let linearize = |c: u8| -> f64 {
        let v = c as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let r = linearize(rgb[0]);
    let g = linearize(rgb[1]);
    let b = linearize(rgb[2]);

    let x = (r * 0.4124564 + g * 0.3575761 + b * 0.1804375) / 0.95047;
    let y = r * 0.2126729 + g * 0.7151522 + b * 0.0721750;
    let z = (r * 0.0193339 + g * 0.1191920 + b * 0.9503041) / 1.08883;

    const LAB_EPSILON: f64 = 216.0 / 24389.0;
    const LAB_KAPPA_DIV_116: f64 = 841.0 / 108.0;
    let f = |t: f64| -> f64 {
        if t > LAB_EPSILON {
            t.cbrt()
        } else {
            LAB_KAPPA_DIV_116 * t + 16.0 / 116.0
        }
    };
    let fx = f(x);
    let fy = f(y);
    let fz = f(z);

    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

/// CIEDE2000 perceptual color distance between two CIE Lab triples (`kL = kC = kH = 1.0`).
pub fn ciede2000(lab1: (f64, f64, f64), lab2: (f64, f64, f64)) -> f64 {
    const POW25_7: f64 = 6_103_515_625.0;
    let (l1, a1, b1) = lab1;
    let (l2, a2, b2) = lab2;

    let c1 = a1.hypot(b1);
    let c2 = a2.hypot(b2);
    let c_bar = 0.5 * (c1 + c2);
    let c_bar7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c_bar7 / (c_bar7 + POW25_7)).sqrt());

    let a1_p = (1.0 + g) * a1;
    let a2_p = (1.0 + g) * a2;
    let c1_p = a1_p.hypot(b1);
    let c2_p = a2_p.hypot(b2);
    let c_prod_zero = c1_p == 0.0 || c2_p == 0.0;

    let hue_deg = |b: f64, a_p: f64| -> f64 {
        if b == 0.0 && a_p == 0.0 {
            0.0
        } else {
            let deg = b.atan2(a_p).to_degrees();
            if deg < 0.0 {
                deg + 360.0
            } else {
                deg
            }
        }
    };
    let h1_p = hue_deg(b1, a1_p);
    let h2_p = hue_deg(b2, a2_p);

    let delta_l_p = l2 - l1;
    let delta_c_p = c2_p - c1_p;

    let delta_h_p = if c_prod_zero {
        0.0
    } else {
        let diff = h2_p - h1_p;
        if diff.abs() <= 180.0 {
            diff
        } else if diff > 180.0 {
            diff - 360.0
        } else {
            diff + 360.0
        }
    };
    let delta_big_h_p = 2.0 * (c1_p * c2_p).sqrt() * (0.5 * delta_h_p).to_radians().sin();

    let l_bar_p = 0.5 * (l1 + l2);
    let c_bar_p = 0.5 * (c1_p + c2_p);
    let h_bar_p = if c_prod_zero {
        h1_p + h2_p
    } else if (h1_p - h2_p).abs() <= 180.0 {
        0.5 * (h1_p + h2_p)
    } else if h1_p + h2_p < 360.0 {
        0.5 * (h1_p + h2_p + 360.0)
    } else {
        0.5 * (h1_p + h2_p - 360.0)
    };

    let t = 1.0 - 0.17 * (h_bar_p - 30.0).to_radians().cos()
        + 0.24 * (2.0 * h_bar_p).to_radians().cos()
        + 0.32 * (3.0 * h_bar_p + 6.0).to_radians().cos()
        - 0.20 * (4.0 * h_bar_p - 63.0).to_radians().cos();

    let delta_theta = 30.0 * (-((h_bar_p - 275.0) / 25.0).powi(2)).exp();
    let c_bar_p7 = c_bar_p.powi(7);
    let r_c = 2.0 * (c_bar_p7 / (c_bar_p7 + POW25_7)).sqrt();
    let l_bar_m50 = (l_bar_p - 50.0).powi(2);
    let s_l = 1.0 + (0.015 * l_bar_m50) / (20.0 + l_bar_m50).sqrt();
    let s_c = 1.0 + 0.045 * c_bar_p;
    let s_h = 1.0 + 0.015 * c_bar_p * t;
    let r_t = -(2.0 * delta_theta).to_radians().sin() * r_c;

    let dl = delta_l_p / s_l;
    let dc = delta_c_p / s_c;
    let dh = delta_big_h_p / s_h;
    (dl * dl + dc * dc + dh * dh + r_t * dc * dh)
        .max(0.0)
        .sqrt()
}

/// CIEDE2000 perceptual color distance between two sRGB triples (matches natural-pdf).
pub fn delta_e(a: [u8; 3], b: [u8; 3]) -> f64 {
    ciede2000(rgb_to_lab(a), rgb_to_lab(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_color_formats() {
        assert_eq!(parse_color("red").unwrap(), [255, 0, 0]);
        assert_eq!(parse_color("#f0a").unwrap(), [255, 0, 170]);
        assert_eq!(parse_color("#102030").unwrap(), [16, 32, 48]);
        assert_eq!(parse_color("rgb(255, 128, 0)").unwrap(), [255, 128, 0]);
        assert_eq!(parse_color("rgb(1.0, 0, 0)").unwrap(), [1, 0, 0]);
        assert_eq!(parse_color("rgb(1, 0, 0)").unwrap(), [1, 0, 0]);
        assert_eq!(parse_color("(1.0, 0.0, 0.5)").unwrap(), [255, 0, 128]);
        assert!(parse_color("rgb(-1, 0, 0)").is_err());
        assert!(parse_color("rgb(300, 0, 0)").is_err());
        assert!(parse_color("#€abc").is_err());
        assert_eq!(rgb_from_components(&[0.5], true), Some([128, 128, 128]));
        assert_eq!(rgb_from_components(&[1.0], true), Some([255, 255, 255]));
        assert_eq!(rgb_from_components(&[1.0], false), Some([1, 1, 1]));
        assert_eq!(
            rgb_from_components(&[1.0, 1.0, 1.0], false),
            Some([1, 1, 1])
        );
        assert_eq!(
            rgb_from_components(&[1.0, 1.0, 1.0], true),
            Some([255, 255, 255])
        );
        assert_eq!(
            rgb_from_components(&[0.0, 0.0, 0.0, 1.0], true),
            Some([0, 0, 0])
        );
        assert_eq!(
            rgb_from_components(&[0.0, 1.0, 1.0, 0.0], true),
            Some([255, 0, 0])
        );
        assert_eq!(rgb_from_components(&[0.0, 0.0, 0.0, 50.0], true), None);
        assert_eq!(format_hex([1, 0, 255]), "#0100ff");
    }

    #[test]
    fn delta_e_orders_perceptual_distance() {
        assert_eq!(delta_e([12, 34, 56], [12, 34, 56]), 0.0);
        let d_near = delta_e([255, 0, 0], [235, 20, 20]);
        let d_yellow_gold = delta_e([255, 255, 0], [255, 204, 0]);
        let d_far = delta_e([255, 0, 0], [0, 0, 255]);
        assert!(d_near < DEFAULT_COLOR_DELTA_E);
        assert!(d_yellow_gold < DEFAULT_COLOR_DELTA_E);
        assert!(d_far > 50.0);
    }

    #[test]
    fn ciede2000_matches_sharma_wu_dalal_reference() {
        // Sharma, Wu, Dalal (2005) Table 1 reference pairs
        let cases = [
            ((50.0, 2.6772, -79.7751), (50.0, 0.0, -82.7485), 2.0425),
            ((50.0, 3.1571, -77.2803), (50.0, 0.0, -82.7485), 2.8615),
            ((50.0, -1.3802, -84.2814), (50.0, 0.0, -82.7485), 1.0000),
            ((50.0, 0.0, 0.0), (50.0, -1.0, 2.0), 2.3669),
            (
                (60.2574, -34.0099, 36.2677),
                (60.4626, -34.1751, 39.4387),
                1.2644,
            ),
        ];
        for (lab1, lab2, expected) in cases {
            let got = ciede2000(lab1, lab2);
            assert!(
                (got - expected).abs() < 1e-3,
                "ciede2000({lab1:?}, {lab2:?}) = {got}, expected {expected}"
            );
        }
    }
}
