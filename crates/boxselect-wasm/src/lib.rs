//! Thin WASM/JS bindings for `boxselect` (stateless + stateful browser `Page` & `Region` handles).
//!
//! - Throws real JS `Error` instances with a stable `.code` property (e.g. `"parse_error"`,
//!   `"unsupported_regex_feature"`, `"invalid_regex"`, `"invalid_boolean"`, `"invalid_argument"`,
//!   `"invalid_color"`, `"invalid_bbox"`).
//! - Accepts standard `Element` objects with `bbox: [x0, top, x1, bottom]` (or `{x0,top,x1,bottom}`),
//!   plain string `kind` (`"text"`, `"word"`, `"table"`, etc.), CSS/RGB/CMYK/grey colors, and
//!   `null` entries in `attrs`.

use std::rc::Rc;
use std::str::FromStr;

use boxselect::{
    format_hex, infer_style_from_font as core_infer_style, ocr_score as core_ocr_score,
    word_direction, BBox, CrossSize, Dir, Direction, Element, Error, OpenOptions, Overlap,
    Page as CorePage, PdfDocument as CorePdfDocument, Region as CoreRegion, RegionOptions,
    Selector,
};
use pageful::{Color as PfColor, ImageBuf};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &str = r#"
export type BBoxInput =
  | [number, number, number, number]
  | Float64Array
  | { x0: number; top: number; x1: number; bottom: number };

export type ColorInput =
  | string
  | number
  | [number]
  | [number, number, number]
  | [number, number, number, number];

export type OverlapMode = "center" | "full" | "partial";
export type DirectionName = "below" | "above" | "left" | "right";

export interface ElementInput {
  kind: string;
  bbox: BBoxInput;
  text?: string | null;
  font?: string | null;
  fontname?: string | null;
  size?: number | null;
  bold?: boolean | null;
  italic?: boolean | null;
  color?: ColorInput | null;
  fill_color?: ColorInput | null;
  fillColor?: ColorInput | null;
  fill?: ColorInput | null;
  stroke_color?: ColorInput | null;
  strokeColor?: ColorInput | null;
  stroke?: ColorInput | null;
  filled?: boolean | null;
  stroked?: boolean | null;
  linewidth?: number | null;
  source?: string | null;
  direction?: "ltr" | "rtl" | "vertical" | "ttb" | "btt" | null;
  confidence?: number | null;
  underline?: boolean | null;
  strike?: boolean | null;
  highlight?: boolean | null;
  checked?: boolean | null;
  attrs?: Record<string, string | number | boolean | null> | null;
  [key: string]: unknown;
}

export interface RegionOptionsInput {
  until?: string;
  size?: number;
  crossSize?: "full" | "element";
  includeSource?: boolean;
  includeEndpoint?: boolean;
  offset?: number;
}

export interface ExpandOptionsInput {
  top?: number;
  bottom?: number;
  left?: number;
  right?: number;
}

export interface FontStyleResult {
  bold: boolean | null;
  italic: boolean | null;
}

export interface OpenOptionsInput {
  password?: string;
  words?: boolean;
}

export type PdfColor = number | number[] | string | null;

export interface PdfWord {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  text: string;
  font: string | null;
  size: number | null;
  bold: boolean | null;
  italic: boolean | null;
  color: PdfColor;
  isOcr: boolean;
  splitLeft: boolean;
  direction: "ltr" | "rtl" | "vertical";
  underline: boolean;
  strike: boolean;
  highlight: boolean;
}

export interface PdfLine {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  linewidth: number;
  stroked: boolean;
  strokeColor: PdfColor;
  source: string;
}

export interface PdfRect {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  linewidth: number;
  stroked: boolean;
  filled: boolean;
  strokeColor: PdfColor;
  fillColor: PdfColor;
}

export interface PdfPicture {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
}

export interface PdfLink {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  url: string;
}

export type PdfPage = Page & {
  readonly words: PdfWord[];
  readonly lines: PdfLine[];
  readonly rects: PdfRect[];
  readonly pictures: PdfPicture[];
  readonly links: PdfLink[];
};
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "ElementInput[]")]
    pub type JsElements;

    #[wasm_bindgen(typescript_type = "BBoxInput")]
    pub type JsBBoxInput;

    #[wasm_bindgen(typescript_type = "RegionOptionsInput")]
    pub type JsRegionOptionsInput;

    #[wasm_bindgen(typescript_type = "ExpandOptionsInput")]
    pub type JsExpandOptionsInput;

    #[wasm_bindgen(typescript_type = "OpenOptionsInput")]
    pub type JsOpenOptionsInput;

    #[wasm_bindgen(typescript_type = "FontStyleResult")]
    pub type JsFontStyle;
}

fn js_typed_err(code: &str, message: &str) -> JsValue {
    let err = js_sys::Error::new(message);
    let _ = js_sys::Reflect::set(&err, &JsValue::from_str("code"), &JsValue::from_str(code));
    err.into()
}

fn js_core_err(err: Error) -> JsValue {
    js_typed_err(err.code(), &err.to_string())
}

fn js_serde_err(err: impl std::fmt::Display) -> JsValue {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    let code = if lower.contains("invalid bounding box") || lower.contains("invalid bbox") {
        "invalid_bbox"
    } else {
        "invalid_argument"
    };
    js_typed_err(code, &msg)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JsRegionOptions {
    until: Option<String>,
    size: Option<f64>,
    cross_size: Option<String>,
    include_source: Option<bool>,
    include_endpoint: Option<bool>,
    offset: Option<f64>,
}

fn validate_js_index(idx: f64, len: usize) -> Result<usize, JsValue> {
    if !idx.is_finite() || idx.fract() != 0.0 || idx < 0.0 {
        return Err(js_typed_err(
            "invalid_argument",
            &format!("sourceIdx must be a non-negative integer, got {idx}"),
        ));
    }
    let u = idx as usize;
    if u >= len {
        return Err(js_typed_err(
            "invalid_argument",
            &format!("sourceIdx {u} out of range (page has {len} elements)"),
        ));
    }
    Ok(u)
}

const ALLOWED_REGION_OPTION_KEYS: &[&str] = &[
    "until",
    "size",
    "crossSize",
    "includeSource",
    "includeEndpoint",
    "offset",
];

fn parse_region_opts(options: Option<JsRegionOptionsInput>) -> Result<RegionOptions, JsValue> {
    let Some(opts_wrapped) = options else {
        return Ok(RegionOptions::default());
    };
    let options: JsValue = opts_wrapped.into();
    if options.is_undefined() || options.is_null() {
        return Ok(RegionOptions::default());
    }
    if !options.is_object() || js_sys::Array::is_array(&options) {
        return Err(js_typed_err(
            "invalid_argument",
            "region options must be a plain object",
        ));
    }
    // `serde-wasm-bindgen` reads struct fields via Reflect::get and ignores extra JS keys,
    // so validate unknown keys explicitly here.
    let keys = js_sys::Object::keys(&js_sys::Object::from(options.clone()));
    for k in keys.iter() {
        let Some(name) = k.as_string() else {
            continue;
        };
        if !ALLOWED_REGION_OPTION_KEYS.contains(&name.as_str()) {
            return Err(js_typed_err(
                "invalid_argument",
                &format!("unknown region option {name:?}"),
            ));
        }
    }
    let raw: JsRegionOptions = serde_wasm_bindgen::from_value(options).map_err(js_serde_err)?;
    let until = match raw.until {
        Some(u) => Some(Selector::parse(&u).map_err(js_core_err)?),
        None => None,
    };
    let cross_size = match raw.cross_size {
        Some(s) => Some(CrossSize::from_str(&s).map_err(js_core_err)?),
        None => None,
    };
    Ok(RegionOptions {
        until,
        size: raw.size,
        cross_size,
        include_source: raw.include_source.unwrap_or(false),
        include_endpoint: raw.include_endpoint.unwrap_or(true),
        offset: raw.offset.unwrap_or(0.0),
    })
}

/// Parse a selector string and return its JSON-compatible AST.
#[wasm_bindgen(js_name = parseSelector)]
pub fn parse_selector_js(query: &str) -> Result<JsValue, JsValue> {
    let sel = Selector::parse(query).map_err(js_core_err)?;
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
    sel.serialize(&serializer).map_err(js_serde_err)
}

/// Compiled selector handle keeping parsed AST and pre-compiled regexes in WASM memory.
#[wasm_bindgen]
pub struct CompiledSelector {
    inner: Selector,
}

#[wasm_bindgen]
impl CompiledSelector {
    #[wasm_bindgen(constructor)]
    pub fn new(query: &str) -> Result<CompiledSelector, JsValue> {
        let inner = Selector::parse(query).map_err(js_core_err)?;
        Ok(CompiledSelector { inner })
    }

    #[wasm_bindgen(getter)]
    pub fn raw(&self) -> String {
        self.inner.raw.clone()
    }

    #[wasm_bindgen(js_name = referencedFields)]
    pub fn referenced_fields(&self) -> Vec<String> {
        self.inner
            .referenced_fields()
            .iter()
            .map(str::to_string)
            .collect()
    }

    #[wasm_bindgen(js_name = selectIndices)]
    pub fn select_indices(&self, elements: JsElements) -> Result<Vec<usize>, JsValue> {
        let elems = parse_elements_js(elements)?;
        self.inner.select_indices(&elems).map_err(js_core_err)
    }
}

/// Return the canonical fields referenced anywhere in `query` (for lazy enrichment).
#[wasm_bindgen(js_name = referencedFields)]
pub fn referenced_fields_js(query: &str) -> Result<Vec<String>, JsValue> {
    let sel = Selector::parse(query).map_err(js_core_err)?;
    Ok(sel.referenced_fields().iter().map(str::to_string).collect())
}

/// Stateless query over an array of JS `ElementInput` objects; returns matching indices.
#[wasm_bindgen(js_name = selectIndices)]
pub fn select_indices_js(elements: JsElements, query: &str) -> Result<Vec<usize>, JsValue> {
    let sel = Selector::parse(query).map_err(js_core_err)?;
    let elems = parse_elements_js(elements)?;
    sel.select_indices(&elems).map_err(js_core_err)
}

/// OCR-tolerant text similarity score in `[0.0, 1.0]`.
#[wasm_bindgen(js_name = ocrScore)]
pub fn ocr_score_js(query: &str, candidate: &str) -> f64 {
    core_ocr_score(query, candidate)
}

/// Opt-in font-name style helper for JS adapters (`pdf.js`, etc.).
#[wasm_bindgen(js_name = inferStyleFromFont)]
pub fn infer_style_from_font_js(font_name: &str) -> Result<JsFontStyle, JsValue> {
    let st = core_infer_style(font_name);
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
    let val = st.serialize(&serializer).map_err(js_serde_err)?;
    Ok(val.unchecked_into())
}

/// A matched element bound to its `Page` (and optional enclosing `Region` scope)
/// so callers can inspect the match and move directionally from it.
#[wasm_bindgen]
pub struct Match {
    page: Rc<CorePage>,
    scope: Option<Rc<CoreRegion>>,
    scope_overlap: Overlap,
    index: usize,
}

#[wasm_bindgen]
impl Match {
    #[wasm_bindgen(getter)]
    pub fn index(&self) -> usize {
        self.index
    }

    #[wasm_bindgen(getter)]
    pub fn bbox(&self) -> Vec<f64> {
        let b = self.page.elements[self.index].bbox;
        vec![b.x0, b.top, b.x1, b.bottom]
    }

    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        self.page.elements[self.index]
            .kind
            .canonical_name()
            .to_string()
    }

    #[wasm_bindgen(getter)]
    pub fn text(&self) -> Option<String> {
        self.page.elements[self.index].text.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn font(&self) -> Option<String> {
        self.page.elements[self.index].font.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> Option<f64> {
        self.page.elements[self.index].size
    }

    #[wasm_bindgen(getter)]
    pub fn bold(&self) -> Option<bool> {
        self.page.elements[self.index].bold
    }

    #[wasm_bindgen(getter)]
    pub fn italic(&self) -> Option<bool> {
        self.page.elements[self.index].italic
    }

    #[wasm_bindgen(getter)]
    pub fn color(&self) -> Option<String> {
        self.page.elements[self.index].color.map(format_hex)
    }

    #[wasm_bindgen(getter, js_name = strokeColor)]
    pub fn stroke_color(&self) -> Option<String> {
        self.page.elements[self.index].stroke_color.map(format_hex)
    }

    #[wasm_bindgen(getter)]
    pub fn filled(&self) -> Option<bool> {
        self.page.elements[self.index].filled
    }

    #[wasm_bindgen(getter)]
    pub fn stroked(&self) -> Option<bool> {
        self.page.elements[self.index].stroked
    }

    #[wasm_bindgen(getter)]
    pub fn linewidth(&self) -> Option<f64> {
        self.page.elements[self.index].linewidth
    }

    #[wasm_bindgen(getter)]
    pub fn source(&self) -> Option<String> {
        self.page.elements[self.index].source.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn direction(&self) -> Option<String> {
        self.page.elements[self.index]
            .direction
            .map(|d: Dir| d.as_str().to_string())
    }

    #[wasm_bindgen(getter)]
    pub fn confidence(&self) -> Option<f64> {
        self.page.elements[self.index].confidence
    }

    #[wasm_bindgen(getter)]
    pub fn attrs(&self) -> Result<JsValue, JsValue> {
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
        self.page.elements[self.index]
            .attrs
            .serialize(&serializer)
            .map_err(js_serde_err)
    }

    pub fn below(&self, options: Option<JsRegionOptionsInput>) -> Result<Region, JsValue> {
        self.dir_impl(Direction::Below, options)
    }

    pub fn above(&self, options: Option<JsRegionOptionsInput>) -> Result<Region, JsValue> {
        self.dir_impl(Direction::Above, options)
    }

    pub fn left(&self, options: Option<JsRegionOptionsInput>) -> Result<Region, JsValue> {
        self.dir_impl(Direction::Left, options)
    }

    pub fn right(&self, options: Option<JsRegionOptionsInput>) -> Result<Region, JsValue> {
        self.dir_impl(Direction::Right, options)
    }

    pub fn render(&self, dpi: Option<f64>) -> Result<RenderedImage, JsValue> {
        let d = validate_dpi(dpi)?;
        let image = self
            .page
            .render_element(self.index, d)
            .map_err(js_core_err)?;
        Ok(RenderedImage { image })
    }

    fn dir_impl(
        &self,
        dir: Direction,
        options: Option<JsRegionOptionsInput>,
    ) -> Result<Region, JsValue> {
        let opts = parse_region_opts(options)?;
        let res = match &self.scope {
            Some(region) => region
                .direction_from_index_with_overlap(
                    &self.page.elements,
                    dir,
                    self.index,
                    &opts,
                    self.scope_overlap,
                )
                .map_err(js_core_err)?,
            None => self
                .page
                .direction_from_index(dir, self.index, &opts)
                .map_err(js_core_err)?,
        };
        let region = res.ok_or_else(|| {
            js_typed_err(
                "invalid_argument",
                &format!("matched element {} has an invalid bbox", self.index),
            )
        })?;
        Ok(Region {
            page: Rc::clone(&self.page),
            region: Rc::new(region),
        })
    }
}

/// Generated directional region view on a WASM `Page`.
#[wasm_bindgen]
pub struct Region {
    page: Rc<CorePage>,
    region: Rc<CoreRegion>,
}

#[wasm_bindgen]
impl Region {
    #[wasm_bindgen(getter)]
    pub fn bbox(&self) -> Vec<f64> {
        vec![
            self.region.bbox.x0,
            self.region.bbox.top,
            self.region.bbox.x1,
            self.region.bbox.bottom,
        ]
    }

    #[wasm_bindgen(getter, js_name = sourceIdx)]
    pub fn source_idx(&self) -> Option<usize> {
        self.region.source_idx
    }

    #[wasm_bindgen(getter, js_name = endpointIdx)]
    pub fn endpoint_idx(&self) -> Option<usize> {
        self.region.endpoint_idx
    }

    pub fn expand(&self, options: Option<JsExpandOptionsInput>) -> Result<Region, JsValue> {
        let (top, bottom, left, right) = parse_expand_opts(options)?;
        let next = self
            .region
            .expand(top, bottom, left, right)
            .map_err(js_core_err)?;
        Ok(Region {
            page: Rc::clone(&self.page),
            region: Rc::new(next),
        })
    }

    #[wasm_bindgen(js_name = selectIndices)]
    pub fn select_indices(
        &self,
        query: &str,
        overlap: Option<String>,
    ) -> Result<Vec<usize>, JsValue> {
        let sel = Selector::parse(query).map_err(js_core_err)?;
        let ov = match overlap {
            Some(s) => Overlap::from_str(&s).map_err(js_core_err)?,
            None => Overlap::Center,
        };
        self.region
            .select_indices(&self.page.elements, &sel, ov)
            .map_err(js_core_err)
    }

    pub fn find(&self, query: &str, overlap: Option<String>) -> Result<Option<Match>, JsValue> {
        let ov = match &overlap {
            Some(s) => Overlap::from_str(s).map_err(js_core_err)?,
            None => Overlap::Center,
        };
        let sel = Selector::parse(query).map_err(js_core_err)?;
        let hits = self
            .region
            .select_indices(&self.page.elements, &sel, ov)
            .map_err(js_core_err)?;
        Ok(hits.into_iter().next().map(|index| Match {
            page: Rc::clone(&self.page),
            scope: Some(Rc::clone(&self.region)),
            scope_overlap: ov,
            index,
        }))
    }

    #[wasm_bindgen(js_name = findAll)]
    pub fn find_all(&self, query: &str, overlap: Option<String>) -> Result<Vec<Match>, JsValue> {
        let ov = match &overlap {
            Some(s) => Overlap::from_str(s).map_err(js_core_err)?,
            None => Overlap::Center,
        };
        let sel = Selector::parse(query).map_err(js_core_err)?;
        let hits = self
            .region
            .select_indices(&self.page.elements, &sel, ov)
            .map_err(js_core_err)?;
        Ok(hits
            .into_iter()
            .map(|index| Match {
                page: Rc::clone(&self.page),
                scope: Some(Rc::clone(&self.region)),
                scope_overlap: ov,
                index,
            })
            .collect())
    }

    #[wasm_bindgen(js_name = directionFromIndex)]
    pub fn direction_from_index(
        &self,
        direction: &str,
        source_idx: f64,
        options: Option<JsRegionOptionsInput>,
        overlap: Option<String>,
    ) -> Result<Option<Region>, JsValue> {
        let idx = validate_js_index(source_idx, self.page.elements.len())?;
        let dir = Direction::from_str(direction).map_err(js_core_err)?;
        let ov = match overlap {
            Some(s) => Overlap::from_str(&s).map_err(js_core_err)?,
            None => Overlap::Center,
        };
        let opts = parse_region_opts(options)?;
        let res = self
            .region
            .direction_from_index_with_overlap(&self.page.elements, dir, idx, &opts, ov)
            .map_err(js_core_err)?;
        Ok(res.map(|region| Region {
            page: Rc::clone(&self.page),
            region: Rc::new(region),
        }))
    }

    pub fn render(&self, dpi: Option<f64>) -> Result<RenderedImage, JsValue> {
        let d = validate_dpi(dpi)?;
        let image = self
            .page
            .render_area(self.region.bbox, d)
            .map_err(js_core_err)?;
        Ok(RenderedImage { image })
    }
}

/// Stateful browser handle holding parsed elements inside WASM memory so live
/// selector inspectors run per-keystroke queries with zero re-serialization.
#[wasm_bindgen]
pub struct Page {
    page: Rc<CorePage>,
}

#[wasm_bindgen]
impl Page {
    #[wasm_bindgen(js_name = fromElements)]
    pub fn from_elements(
        elements: JsElements,
        width: Option<f64>,
        height: Option<f64>,
    ) -> Result<Page, JsValue> {
        let elems = parse_elements_js(elements)?;
        let core_page = CorePage::new(elems, width, height).map_err(js_core_err)?;
        Ok(Page {
            page: Rc::new(core_page),
        })
    }

    #[wasm_bindgen(getter)]
    pub fn width(&self) -> f64 {
        self.page.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> f64 {
        self.page.height
    }

    #[wasm_bindgen(getter)]
    pub fn length(&self) -> usize {
        self.page.elements.len()
    }

    #[wasm_bindgen(js_name = selectIndices)]
    pub fn select_indices(&self, query: &str) -> Result<Vec<usize>, JsValue> {
        let sel = Selector::parse(query).map_err(js_core_err)?;
        self.page.select_indices(&sel).map_err(js_core_err)
    }

    pub fn find(&self, query: &str) -> Result<Option<Match>, JsValue> {
        let hits = self.select_indices(query)?;
        Ok(hits.into_iter().next().map(|index| Match {
            page: Rc::clone(&self.page),
            scope: None,
            scope_overlap: Overlap::Center,
            index,
        }))
    }

    #[wasm_bindgen(js_name = findAll)]
    pub fn find_all(&self, query: &str) -> Result<Vec<Match>, JsValue> {
        let hits = self.select_indices(query)?;
        Ok(hits
            .into_iter()
            .map(|index| Match {
                page: Rc::clone(&self.page),
                scope: None,
                scope_overlap: Overlap::Center,
                index,
            })
            .collect())
    }

    #[wasm_bindgen(js_name = selectIn)]
    pub fn select_in(
        &self,
        bbox: JsBBoxInput,
        query: &str,
        overlap: Option<String>,
    ) -> Result<Vec<usize>, JsValue> {
        let b = parse_bbox_js(bbox)?;
        let sel = Selector::parse(query).map_err(js_core_err)?;
        let ov = match overlap {
            Some(s) => Overlap::from_str(&s).map_err(js_core_err)?,
            None => Overlap::Center,
        };
        self.page.select_in(b, &sel, ov).map_err(js_core_err)
    }

    #[wasm_bindgen(js_name = directionFromIndex)]
    pub fn direction_from_index(
        &self,
        direction: &str,
        source_idx: f64,
        options: Option<JsRegionOptionsInput>,
    ) -> Result<Option<Region>, JsValue> {
        let idx = validate_js_index(source_idx, self.page.elements.len())?;
        let dir = Direction::from_str(direction).map_err(js_core_err)?;
        let opts = parse_region_opts(options)?;
        let res = self
            .page
            .direction_from_index(dir, idx, &opts)
            .map_err(js_core_err)?;
        Ok(res.map(|region| Region {
            page: Rc::clone(&self.page),
            region: Rc::new(region),
        }))
    }

    #[wasm_bindgen(getter)]
    pub fn bbox(&self) -> Vec<f64> {
        match self.page.source_page() {
            Some(src) => vec![src.bbox.x0, src.bbox.top, src.bbox.x1, src.bbox.bottom],
            None => vec![0.0, 0.0, self.page.width, self.page.height],
        }
    }

    #[wasm_bindgen(getter, unchecked_return_type = "PdfWord[] | undefined")]
    pub fn words(&self) -> Result<JsValue, JsValue> {
        let Some(src) = self.page.source_page() else {
            return Ok(JsValue::UNDEFINED);
        };
        let out: Vec<JsPdfWord<'_>> = src
            .words
            .iter()
            .map(|w| JsPdfWord {
                x0: w.x0,
                top: w.top,
                x1: w.x1,
                bottom: w.bottom,
                text: &w.text,
                font: w.font.as_deref(),
                size: w.size,
                bold: w.bold,
                italic: w.italic,
                color: w.color.as_ref().map(JsPdfColor::from_pf),
                is_ocr: w.is_ocr,
                split_left: w.split_left,
                direction: word_direction(w.direction, &w.text).as_str(),
                underline: w.underline,
                strike: w.strike,
                highlight: w.highlight,
            })
            .collect();
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
        out.serialize(&serializer).map_err(js_serde_err)
    }

    #[wasm_bindgen(getter, unchecked_return_type = "PdfLine[] | undefined")]
    pub fn lines(&self) -> Result<JsValue, JsValue> {
        let Some(src) = self.page.source_page() else {
            return Ok(JsValue::UNDEFINED);
        };
        let out: Vec<JsPdfLine<'_>> = src
            .lines
            .iter()
            .map(|l| JsPdfLine {
                x0: l.x0,
                top: l.top,
                x1: l.x1,
                bottom: l.bottom,
                linewidth: l.linewidth,
                stroked: l.stroked,
                stroke_color: l.stroke_color.as_ref().map(JsPdfColor::from_pf),
                source: &l.source,
            })
            .collect();
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
        out.serialize(&serializer).map_err(js_serde_err)
    }

    #[wasm_bindgen(getter, unchecked_return_type = "PdfRect[] | undefined")]
    pub fn rects(&self) -> Result<JsValue, JsValue> {
        let Some(src) = self.page.source_page() else {
            return Ok(JsValue::UNDEFINED);
        };
        let out: Vec<JsPdfRect<'_>> = src
            .rects
            .iter()
            .map(|r| JsPdfRect {
                x0: r.x0,
                top: r.top,
                x1: r.x1,
                bottom: r.bottom,
                linewidth: r.linewidth,
                stroked: r.stroked,
                filled: r.filled,
                stroke_color: r.stroke_color.as_ref().map(JsPdfColor::from_pf),
                fill_color: r.fill_color.as_ref().map(JsPdfColor::from_pf),
            })
            .collect();
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
        out.serialize(&serializer).map_err(js_serde_err)
    }

    #[wasm_bindgen(getter, unchecked_return_type = "PdfPicture[] | undefined")]
    pub fn pictures(&self) -> Result<JsValue, JsValue> {
        let Some(src) = self.page.source_page() else {
            return Ok(JsValue::UNDEFINED);
        };
        let out: Vec<JsPdfPicture> = src
            .pictures
            .iter()
            .map(|p| JsPdfPicture {
                x0: p.x0,
                top: p.top,
                x1: p.x1,
                bottom: p.bottom,
            })
            .collect();
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
        out.serialize(&serializer).map_err(js_serde_err)
    }

    #[wasm_bindgen(getter, unchecked_return_type = "PdfLink[] | undefined")]
    pub fn links(&self) -> Result<JsValue, JsValue> {
        let Some(src) = self.page.source_page() else {
            return Ok(JsValue::UNDEFINED);
        };
        let out: Vec<JsPdfLink<'_>> = src
            .links
            .iter()
            .map(|l| JsPdfLink {
                x0: l.x0,
                top: l.top,
                x1: l.x1,
                bottom: l.bottom,
                url: &l.url,
            })
            .collect();
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
        out.serialize(&serializer).map_err(js_serde_err)
    }

    pub fn render(&self, dpi: Option<f64>) -> Result<RenderedImage, JsValue> {
        let d = validate_dpi(dpi)?;
        let image = self.page.render(d).map_err(js_core_err)?;
        Ok(RenderedImage { image })
    }

    #[wasm_bindgen(js_name = renderArea)]
    pub fn render_area(
        &self,
        bbox: JsBBoxInput,
        dpi: Option<f64>,
    ) -> Result<RenderedImage, JsValue> {
        let b = parse_bbox_js(bbox)?;
        let d = validate_dpi(dpi)?;
        let image = self.page.render_area(b, d).map_err(js_core_err)?;
        Ok(RenderedImage { image })
    }
}

fn parse_bbox_js(bbox: JsBBoxInput) -> Result<BBox, JsValue> {
    let val: JsValue = bbox.into();
    if let Some(arr) = val.dyn_ref::<js_sys::Float64Array>() {
        if arr.length() != 4 {
            return Err(js_typed_err(
                "invalid_bbox",
                &format!("expected bbox with 4 coordinates, got {}", arr.length()),
            ));
        }
        let mut coords = [0.0f64; 4];
        arr.copy_to(&mut coords);
        return BBox::new(coords[0], coords[1], coords[2], coords[3]).map_err(js_core_err);
    }
    serde_wasm_bindgen::from_value(val).map_err(|e| js_typed_err("invalid_bbox", &e.to_string()))
}

fn parse_elements_js(elements: JsElements) -> Result<Vec<Element>, JsValue> {
    let val: JsValue = elements.into();
    let Some(arr) = val.dyn_ref::<js_sys::Array>() else {
        return serde_wasm_bindgen::from_value(val).map_err(js_serde_err);
    };
    let bbox_key = JsValue::from_str("bbox");
    let mut out = Vec::with_capacity(arr.length() as usize);
    for item in arr.iter() {
        let normalized = if item.is_object() && !item.is_null() {
            if let Ok(raw_bbox) = js_sys::Reflect::get(&item, &bbox_key) {
                if let Some(f64_arr) = raw_bbox.dyn_ref::<js_sys::Float64Array>() {
                    if f64_arr.length() != 4 {
                        return Err(js_typed_err(
                            "invalid_bbox",
                            &format!("expected bbox with 4 coordinates, got {}", f64_arr.length()),
                        ));
                    }
                    let mut coords = [0.0f64; 4];
                    f64_arr.copy_to(&mut coords);
                    // Validate finite and non-inverted edges before shallow cloning.
                    let _ = BBox::new(coords[0], coords[1], coords[2], coords[3])
                        .map_err(js_core_err)?;
                    let clone = js_sys::Object::assign(
                        &js_sys::Object::new(),
                        item.unchecked_ref::<js_sys::Object>(),
                    );
                    let plain = js_sys::Array::new_with_length(4);
                    for (i, v) in coords.iter().enumerate() {
                        plain.set(i as u32, JsValue::from_f64(*v));
                    }
                    let _ = js_sys::Reflect::set(&clone, &bbox_key, &plain);
                    JsValue::from(clone)
                } else {
                    item
                }
            } else {
                item
            }
        } else {
            item
        };
        let el: Element = serde_wasm_bindgen::from_value(normalized).map_err(js_serde_err)?;
        out.push(el);
    }
    Ok(out)
}

fn validate_dpi(dpi: Option<f64>) -> Result<f32, JsValue> {
    let d = dpi.unwrap_or(144.0);
    if !d.is_finite() || d <= 0.0 {
        return Err(js_typed_err(
            "invalid_argument",
            &format!("dpi must be a positive finite number, got {d}"),
        ));
    }
    Ok(d as f32)
}

const ALLOWED_OPEN_OPTION_KEYS: &[&str] = &["password", "words"];
const ALLOWED_EXPAND_OPTION_KEYS: &[&str] = &["top", "bottom", "left", "right"];

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct JsExpandOptions {
    top: Option<f64>,
    bottom: Option<f64>,
    left: Option<f64>,
    right: Option<f64>,
}

fn parse_expand_opts(
    options: Option<JsExpandOptionsInput>,
) -> Result<(f64, f64, f64, f64), JsValue> {
    let Some(opts_wrapped) = options else {
        return Ok((0.0, 0.0, 0.0, 0.0));
    };
    let options: JsValue = opts_wrapped.into();
    if options.is_undefined() || options.is_null() {
        return Ok((0.0, 0.0, 0.0, 0.0));
    }
    if !options.is_object() || js_sys::Array::is_array(&options) {
        return Err(js_typed_err(
            "invalid_argument",
            "expand() options must be a plain object such as { top, bottom, left, right }",
        ));
    }
    let keys = js_sys::Object::keys(&js_sys::Object::from(options.clone()));
    for k in keys.iter() {
        let Some(name) = k.as_string() else {
            continue;
        };
        if !ALLOWED_EXPAND_OPTION_KEYS.contains(&name.as_str()) {
            return Err(js_typed_err(
                "invalid_argument",
                &format!("unknown expand() option {name:?}"),
            ));
        }
    }
    let raw: JsExpandOptions = serde_wasm_bindgen::from_value(options).map_err(js_serde_err)?;
    Ok((
        raw.top.unwrap_or(0.0),
        raw.bottom.unwrap_or(0.0),
        raw.left.unwrap_or(0.0),
        raw.right.unwrap_or(0.0),
    ))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct JsOpenOptions {
    password: Option<String>,
    words: Option<bool>,
}

fn parse_open_opts(options: Option<JsOpenOptionsInput>) -> Result<OpenOptions, JsValue> {
    let Some(opts_wrapped) = options else {
        return Ok(OpenOptions::default());
    };
    let options: JsValue = opts_wrapped.into();
    if options.is_undefined() || options.is_null() {
        return Ok(OpenOptions::default());
    }
    if !options.is_object() || js_sys::Array::is_array(&options) {
        return Err(js_typed_err(
            "invalid_argument",
            "open() options must be a plain object",
        ));
    }
    let keys = js_sys::Object::keys(&js_sys::Object::from(options.clone()));
    for k in keys.iter() {
        let Some(name) = k.as_string() else {
            continue;
        };
        if !ALLOWED_OPEN_OPTION_KEYS.contains(&name.as_str()) {
            return Err(js_typed_err(
                "invalid_argument",
                &format!("unknown open() option {name:?}"),
            ));
        }
    }
    let raw: JsOpenOptions = serde_wasm_bindgen::from_value(options).map_err(js_serde_err)?;
    Ok(OpenOptions {
        password: raw.password.unwrap_or_default(),
        words: raw.words.unwrap_or(false),
    })
}

#[derive(Serialize)]
#[serde(untagged)]
enum JsPdfColor<'a> {
    Gray(f64),
    Tuple(&'a [f64]),
    Text(&'a str),
}

impl<'a> JsPdfColor<'a> {
    fn from_pf(c: &'a PfColor) -> Self {
        match c {
            PfColor::Gray(g) => JsPdfColor::Gray(*g),
            PfColor::Tuple(parts) => JsPdfColor::Tuple(parts),
            PfColor::Text(s) => JsPdfColor::Text(s),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsPdfWord<'a> {
    x0: f64,
    top: f64,
    x1: f64,
    bottom: f64,
    text: &'a str,
    font: Option<&'a str>,
    size: Option<f64>,
    bold: Option<bool>,
    italic: Option<bool>,
    color: Option<JsPdfColor<'a>>,
    is_ocr: bool,
    split_left: bool,
    direction: &'static str,
    underline: bool,
    strike: bool,
    highlight: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsPdfLine<'a> {
    x0: f64,
    top: f64,
    x1: f64,
    bottom: f64,
    linewidth: f64,
    stroked: bool,
    stroke_color: Option<JsPdfColor<'a>>,
    source: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsPdfRect<'a> {
    x0: f64,
    top: f64,
    x1: f64,
    bottom: f64,
    linewidth: f64,
    stroked: bool,
    filled: bool,
    stroke_color: Option<JsPdfColor<'a>>,
    fill_color: Option<JsPdfColor<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsPdfPicture {
    x0: f64,
    top: f64,
    x1: f64,
    bottom: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsPdfLink<'a> {
    x0: f64,
    top: f64,
    x1: f64,
    bottom: f64,
    url: &'a str,
}

/// RGBA pixel buffer returned by `page.render()`, `page.renderArea()`, `region.render()`, and `match.render()`.
#[wasm_bindgen]
pub struct RenderedImage {
    image: ImageBuf,
}

#[wasm_bindgen]
impl RenderedImage {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> usize {
        self.image.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> usize {
        self.image.height
    }

    #[wasm_bindgen(getter)]
    pub fn data(&self) -> js_sys::Uint8Array {
        js_sys::Uint8Array::from(&self.image.data[..])
    }

    /// Encode this image as PNG bytes.
    pub fn png(&self) -> Result<js_sys::Uint8Array, JsValue> {
        let bytes = self
            .image
            .to_png()
            .map_err(|e| js_typed_err("pdf_error", &e.to_string()))?;
        Ok(js_sys::Uint8Array::from(&bytes[..]))
    }
}

/// An open PDF document in WebAssembly backed by `pageful`.
#[wasm_bindgen]
pub struct PdfDocument {
    doc: Option<CorePdfDocument>,
}

#[wasm_bindgen]
impl PdfDocument {
    #[wasm_bindgen(getter, js_name = pageCount)]
    pub fn page_count(&self) -> Result<usize, JsValue> {
        let doc = self
            .doc
            .as_ref()
            .ok_or_else(|| js_typed_err("pdf_error", "PDF document has been closed"))?;
        Ok(doc.page_count())
    }

    #[wasm_bindgen(unchecked_return_type = "PdfPage")]
    pub fn page(&self, index: f64) -> Result<Page, JsValue> {
        let doc = self
            .doc
            .as_ref()
            .ok_or_else(|| js_typed_err("pdf_error", "PDF document has been closed"))?;
        if !index.is_finite() || index.fract() != 0.0 || index < 0.0 {
            return Err(js_typed_err(
                "index_out_of_range",
                &format!("page index must be a non-negative integer, got {index}"),
            ));
        }
        let core_page = doc.page(index as usize).map_err(js_core_err)?;
        Ok(Page {
            page: Rc::new(core_page),
        })
    }

    pub fn close(&mut self) {
        self.doc = None;
    }
}

/// Open a PDF from bytes in WebAssembly (`Uint8Array`), with optional `{ password, words }`.
#[wasm_bindgen]
pub fn open(bytes: &[u8], options: Option<JsOpenOptionsInput>) -> Result<PdfDocument, JsValue> {
    let opts = parse_open_opts(options)?;
    let doc = CorePdfDocument::from_bytes(bytes, &opts).map_err(js_core_err)?;
    Ok(PdfDocument { doc: Some(doc) })
}
