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
    format_hex, infer_style_from_font as core_infer_style, ocr_score as core_ocr_score, BBox,
    CrossSize, Dir, Direction, Element, Error, Overlap, Page as CorePage, Region as CoreRegion,
    RegionOptions, Selector,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &str = r#"
export type BBoxInput =
  | [number, number, number, number]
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
  fill?: ColorInput | boolean | null;
  stroke_color?: ColorInput | null;
  stroke?: ColorInput | boolean | null;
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
}

export interface RegionOptionsInput {
  until?: string;
  size?: number;
  crossSize?: "full" | "element";
  includeSource?: boolean;
  includeEndpoint?: boolean;
  offset?: number;
}

export interface FontStyleResult {
  bold: boolean | null;
  italic: boolean | null;
}
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "ElementInput[]")]
    pub type JsElements;

    #[wasm_bindgen(typescript_type = "BBoxInput")]
    pub type JsBBoxInput;

    #[wasm_bindgen(typescript_type = "RegionOptionsInput")]
    pub type JsRegionOptionsInput;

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
        let elems: Vec<Element> =
            serde_wasm_bindgen::from_value(elements.into()).map_err(js_serde_err)?;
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
    let elems: Vec<Element> =
        serde_wasm_bindgen::from_value(elements.into()).map_err(js_serde_err)?;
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

    pub fn expand(
        &self,
        top: Option<f64>,
        bottom: Option<f64>,
        left: Option<f64>,
        right: Option<f64>,
    ) -> Result<Region, JsValue> {
        let next = self
            .region
            .expand(
                top.unwrap_or(0.0),
                bottom.unwrap_or(0.0),
                left.unwrap_or(0.0),
                right.unwrap_or(0.0),
            )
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
        let elems: Vec<Element> =
            serde_wasm_bindgen::from_value(elements.into()).map_err(js_serde_err)?;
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
        let b: BBox = serde_wasm_bindgen::from_value(bbox.into())
            .map_err(|e| js_typed_err("invalid_bbox", &e.to_string()))?;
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
}
