//! Thin PyO3 bindings for `boxselect` (`boxselect._core`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use boxselect::{
    color_from_numeric_seq, format_hex, infer_style_from_font as core_infer_style,
    ocr_score as core_ocr_score, parse_color, BBox, Columns, CrossSize, Dir, Direction, Element,
    Error, Flow, FlowMatch, FlowPart, Kind, OpenOptions, Overlap, Page, PdfDocument, Region,
    RegionOptions, SectionOptions, Selector, StackedPage, Value,
};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyIndexError, PyOSError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{
    PyAny, PyBool, PyByteArray, PyBytes, PyDict, PyInt, PySequence, PyString, PyTuple,
};

create_exception!(_core, SelectorError, PyException);
create_exception!(_core, SelectorParseError, SelectorError);
create_exception!(_core, UnsupportedRegexFeatureError, SelectorError);
create_exception!(_core, InvalidRegexError, SelectorError);
create_exception!(_core, InvalidBooleanError, SelectorError);
create_exception!(_core, InvalidArgumentError, SelectorError);
create_exception!(_core, InvalidColorError, SelectorError);
create_exception!(_core, InvalidBBoxError, SelectorError);

fn map_err(err: Error) -> PyErr {
    match err {
        Error::Parse(m) => SelectorParseError::new_err(m),
        Error::UnsupportedRegexFeature { pattern, detail } => {
            UnsupportedRegexFeatureError::new_err(format!("{detail} (pattern={pattern:?})"))
        }
        Error::InvalidRegex { pattern, detail } => {
            InvalidRegexError::new_err(format!("{detail} (pattern={pattern:?})"))
        }
        Error::InvalidBoolean { attr, value } => {
            InvalidBooleanError::new_err(format!("attribute {attr:?}: {value:?} is not a boolean"))
        }
        Error::InvalidColor(m) => InvalidColorError::new_err(m),
        Error::InvalidBBox(m) => InvalidBBoxError::new_err(m),
        Error::InvalidArgument(m) => InvalidArgumentError::new_err(m),
        Error::IndexOutOfRange(m) => PyIndexError::new_err(m),
        Error::Pdf(m) => PyValueError::new_err(m),
        other => PyValueError::new_err(other.to_string()),
    }
}

/// Convert a Python color representation (CSS string, scalar grey, 1-tuple grey,
/// 3-tuple RGB unit-float or 8-bit int, or 4-tuple unit CMYK) into `Option<[u8; 3]>`.
///
/// Unrecognized color strings or unsupported tuples consistently yield `Ok(None)`
/// so one unusual PDF color space never rejects an entire page.
fn py_to_color(obj: &Bound<'_, PyAny>) -> PyResult<Option<[u8; 3]>> {
    if obj.is_none()
        || obj.is_instance_of::<PyBool>()
        || obj.is_instance_of::<PyBytes>()
        || obj.is_instance_of::<PyByteArray>()
    {
        return Ok(None);
    }
    if let Ok(s) = obj.extract::<String>() {
        return Ok(parse_color(&s).ok());
    }
    if let Ok(g) = obj.extract::<f64>() {
        return Ok(color_from_numeric_seq(&[g]));
    }
    if let Ok(seq) = obj.cast::<PySequence>() {
        let len = seq.len()?;
        if matches!(len, 1 | 3 | 4) {
            let mut vals = Vec::with_capacity(len);
            for i in 0..len {
                let item = seq.get_item(i)?;
                if item.is_instance_of::<PyBool>() {
                    return Ok(None);
                }
                let Ok(v) = item.extract::<f64>() else {
                    return Ok(None);
                };
                vals.push(v);
            }
            return Ok(color_from_numeric_seq(&vals));
        }
    }
    Ok(None)
}

fn py_to_value(obj: &Bound<'_, PyAny>) -> Option<Value> {
    if obj.is_none() {
        return None;
    }
    if obj.is_instance_of::<PyBool>() {
        return obj.extract::<bool>().ok().map(Value::Bool);
    }
    if let Ok(n) = obj.extract::<f64>() {
        return Some(Value::Number(n));
    }
    if let Ok(s) = obj.extract::<String>() {
        return Some(Value::String(s));
    }
    if let Ok(Some(rgb)) = py_to_color(obj) {
        return Some(Value::Color(rgb));
    }
    None
}

fn dict_get_non_none<'py>(
    d: &Bound<'py, PyDict>,
    key: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    match d.get_item(key)? {
        Some(v) if !v.is_none() => Ok(Some(v)),
        _ => Ok(None),
    }
}

fn py_to_bbox(obj: &Bound<'_, PyAny>) -> PyResult<BBox> {
    if let Ok(d) = obj.cast::<PyDict>() {
        let get = |k: &str| -> PyResult<f64> {
            d.get_item(k)?
                .ok_or_else(|| InvalidBBoxError::new_err(format!("bbox dict missing {k:?}")))?
                .extract()
        };
        return BBox::new(get("x0")?, get("top")?, get("x1")?, get("bottom")?).map_err(map_err);
    }
    let raw: [f64; 4] = obj
        .extract()
        .map_err(|e| InvalidBBoxError::new_err(format!("invalid bbox: {e}")))?;
    BBox::new(raw[0], raw[1], raw[2], raw[3]).map_err(map_err)
}

fn py_dict_to_element(obj: &Bound<'_, PyAny>) -> PyResult<Element> {
    let d = obj.cast::<PyDict>()?;
    let kind_str: String = d
        .get_item("kind")?
        .ok_or_else(|| PyValueError::new_err("element missing 'kind'"))?
        .extract()?;
    let bbox_obj = d
        .get_item("bbox")?
        .ok_or_else(|| InvalidBBoxError::new_err("element missing 'bbox'"))?;
    let bbox = py_to_bbox(&bbox_obj)?;

    let mut el = Element::new(Kind::from_type_str(&kind_str), bbox);
    if let Some(v) = dict_get_non_none(d, "text")? {
        el.text = Some(v.extract()?);
    }
    if let Some(v) = match dict_get_non_none(d, "font")? {
        Some(v) => Some(v),
        None => dict_get_non_none(d, "fontname")?,
    } {
        el.font = Some(v.extract()?);
    }
    if let Some(v) = dict_get_non_none(d, "size")? {
        el.size = Some(v.extract()?);
    }
    if let Some(v) = dict_get_non_none(d, "bold")? {
        el.bold = Some(v.extract()?);
    }
    if let Some(v) = dict_get_non_none(d, "italic")? {
        el.italic = Some(v.extract()?);
    }
    for key in ["color", "fill_color", "fillColor", "fill"] {
        if let Some(v) = dict_get_non_none(d, key)? {
            if let Some(rgb) = py_to_color(&v)? {
                el.color = Some(rgb);
                break;
            }
        }
    }
    for key in ["stroke_color", "strokeColor", "stroke"] {
        if let Some(v) = dict_get_non_none(d, key)? {
            if let Some(rgb) = py_to_color(&v)? {
                el.stroke_color = Some(rgb);
                break;
            }
        }
    }
    if let Some(v) = dict_get_non_none(d, "filled")? {
        if v.is_instance_of::<PyBool>() {
            el.filled = Some(v.extract()?);
        }
    }
    if let Some(v) = dict_get_non_none(d, "stroked")? {
        if v.is_instance_of::<PyBool>() {
            el.stroked = Some(v.extract()?);
        }
    }
    if let Some(v) = dict_get_non_none(d, "source")? {
        el.source = Some(v.extract()?);
    }
    if let Some(v) = dict_get_non_none(d, "linewidth")? {
        el.linewidth = Some(v.extract()?);
    }
    if let Some(v) = dict_get_non_none(d, "direction")? {
        let ds: String = v.extract()?;
        el.direction = Some(Dir::from_str(&ds).map_err(map_err)?);
    }
    if let Some(v) = dict_get_non_none(d, "confidence")? {
        el.confidence = Some(v.extract()?);
    }

    let mut attrs = BTreeMap::new();
    if let Some(v) = d.get_item("attrs")? {
        if let Ok(ad) = v.cast::<PyDict>() {
            for (k, val) in ad.iter() {
                let ks: String = k.extract()?;
                if let Some(parsed) = py_to_value(&val) {
                    attrs.insert(ks, parsed);
                }
            }
        }
    }
    for (primary, alias, canonical) in [
        ("underline", Some("underlined"), "underline"),
        ("strike", Some("strikethrough"), "strike"),
        ("highlight", Some("highlighted"), "highlight"),
        ("checked", None, "checked"),
    ] {
        let mut flag_val: Option<bool> = None;
        if let Some(v) = d.get_item(primary)? {
            if v.is_instance_of::<PyBool>() {
                flag_val = Some(v.extract()?);
            }
        }
        if flag_val.is_none() {
            if let Some(alias_key) = alias {
                if let Some(v) = d.get_item(alias_key)? {
                    if v.is_instance_of::<PyBool>() {
                        flag_val = Some(v.extract()?);
                    }
                }
            }
        }
        if let Some(b) = flag_val {
            attrs.entry(canonical.to_string()).or_insert(Value::Bool(b));
        }
    }
    const KNOWN_KEYS: &[&str] = &[
        "kind",
        "bbox",
        "text",
        "font",
        "fontname",
        "size",
        "bold",
        "italic",
        "color",
        "fill_color",
        "fillColor",
        "fill",
        "stroke_color",
        "strokeColor",
        "stroke",
        "filled",
        "stroked",
        "linewidth",
        "source",
        "direction",
        "confidence",
        "underline",
        "underlined",
        "strike",
        "strikethrough",
        "highlight",
        "highlighted",
        "checked",
        "attrs",
    ];
    for (k, val) in d.iter() {
        let Ok(ks) = k.extract::<String>() else {
            continue;
        };
        if KNOWN_KEYS.contains(&ks.as_str()) {
            continue;
        }
        if let Some(parsed) = py_to_value(&val) {
            if matches!(parsed, Value::Bool(_) | Value::Number(_) | Value::String(_)) {
                attrs.entry(ks).or_insert(parsed);
            }
        }
    }
    el.attrs = attrs;
    Ok(el)
}

fn element_to_py_dict(py: Python<'_>, el: &Element) -> PyResult<Py<PyDict>> {
    let d = PyDict::new(py);
    d.set_item("kind", el.kind.canonical_name())?;
    d.set_item(
        "bbox",
        (el.bbox.x0, el.bbox.top, el.bbox.x1, el.bbox.bottom),
    )?;
    d.set_item("text", el.text.as_deref())?;
    d.set_item("font", el.font.as_deref())?;
    d.set_item("size", el.size)?;
    d.set_item("bold", el.bold)?;
    d.set_item("italic", el.italic)?;
    d.set_item("color", el.color.map(format_hex))?;
    d.set_item("stroke_color", el.stroke_color.map(format_hex))?;
    d.set_item("filled", el.filled)?;
    d.set_item("stroked", el.stroked)?;
    d.set_item("linewidth", el.linewidth)?;
    d.set_item("source", el.source.as_deref())?;
    d.set_item("direction", el.direction.map(Dir::as_str))?;
    d.set_item("confidence", el.confidence)?;
    let attrs_dict = PyDict::new(py);
    for (k, v) in &el.attrs {
        match v {
            Value::Bool(b) => attrs_dict.set_item(k, *b)?,
            Value::Number(n) => attrs_dict.set_item(k, *n)?,
            Value::String(s) => attrs_dict.set_item(k, s.as_str())?,
            Value::Color(rgb) => attrs_dict.set_item(k, format_hex(*rgb))?,
        }
    }
    d.set_item("attrs", attrs_dict)?;
    Ok(d.unbind())
}

fn parse_py_elements(elements: &Bound<'_, PyAny>) -> PyResult<Vec<Element>> {
    let mut parsed = Vec::new();
    for item in elements.try_iter()? {
        parsed.push(py_dict_to_element(&item?)?);
    }
    Ok(parsed)
}

fn resolve_selector(query: &Bound<'_, PyAny>) -> PyResult<Arc<Selector>> {
    if let Ok(compiled) = query.extract::<PyRef<'_, PySelector>>() {
        return Ok(Arc::clone(&compiled.inner));
    }
    let s: String = query.extract()?;
    Selector::parse(&s).map(Arc::new).map_err(map_err)
}

fn make_region_opts(
    until: Option<&Bound<'_, PyAny>>,
    size: Option<f64>,
    cross_size: Option<&str>,
    include_source: bool,
    include_endpoint: bool,
    offset: f64,
) -> PyResult<RegionOptions> {
    let until_sel = match until {
        Some(u) if !u.is_none() => Some((*resolve_selector(u)?).clone()),
        _ => None,
    };
    let cs = match cross_size {
        Some(s) => Some(CrossSize::from_str(s).map_err(map_err)?),
        None => None,
    };
    Ok(RegionOptions {
        until: until_sel,
        size,
        cross_size: cs,
        include_source,
        include_endpoint,
        offset,
    })
}

/// Compiled selector keeping parsed AST and pre-compiled regexes in Rust memory.
#[pyclass(name = "CompiledSelector")]
struct PySelector {
    inner: Arc<Selector>,
}

#[pymethods]
impl PySelector {
    #[new]
    fn new(query: &str) -> PyResult<Self> {
        let sel = Selector::parse(query).map_err(map_err)?;
        Ok(Self {
            inner: Arc::new(sel),
        })
    }

    #[getter]
    fn raw(&self) -> &str {
        &self.inner.raw
    }

    fn ast_json(&self) -> PyResult<String> {
        serde_json::to_string(self.inner.as_ref()).map_err(|e| PyValueError::new_err(e.to_string()))
    }

    fn referenced_fields(&self) -> Vec<String> {
        self.inner
            .referenced_fields()
            .iter()
            .map(str::to_string)
            .collect()
    }

    fn select_indices(&self, elements: &Bound<'_, PyAny>) -> PyResult<Vec<usize>> {
        let parsed = parse_py_elements(elements)?;
        self.inner.select_indices(&parsed).map_err(map_err)
    }
}

#[pyclass(name = "Region")]
struct PyRegion {
    page: Arc<Page>,
    region: Region,
}

#[pymethods]
impl PyRegion {
    #[getter]
    fn bbox(&self) -> (f64, f64, f64, f64) {
        (
            self.region.bbox.x0,
            self.region.bbox.top,
            self.region.bbox.x1,
            self.region.bbox.bottom,
        )
    }

    #[getter]
    fn source_idx(&self) -> Option<usize> {
        self.region.source_idx
    }

    #[getter]
    fn endpoint_idx(&self) -> Option<usize> {
        self.region.endpoint_idx
    }

    #[pyo3(signature = (*, top=0.0, bottom=0.0, left=0.0, right=0.0))]
    fn expand(&self, top: f64, bottom: f64, left: f64, right: f64) -> PyResult<PyRegion> {
        let next = self
            .region
            .expand(top, bottom, left, right)
            .map_err(map_err)?;
        Ok(PyRegion {
            page: Arc::clone(&self.page),
            region: next,
        })
    }

    #[pyo3(signature = (query, *, overlap="center"))]
    fn select_indices(&self, query: &Bound<'_, PyAny>, overlap: &str) -> PyResult<Vec<usize>> {
        let sel = resolve_selector(query)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        self.region
            .select_indices(&self.page.elements, &sel, ov)
            .map_err(map_err)
    }

    #[pyo3(signature = (direction, source_idx, *, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0, overlap="center"))]
    #[allow(clippy::too_many_arguments)]
    fn direction_from_index(
        &self,
        direction: &str,
        source_idx: isize,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
        overlap: &str,
    ) -> PyResult<Option<PyRegion>> {
        if source_idx < 0 {
            return Err(InvalidArgumentError::new_err(format!(
                "source_idx must be non-negative, got {source_idx}"
            )));
        }
        let dir = Direction::from_str(direction).map_err(map_err)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let res = self
            .region
            .direction_from_index_with_overlap(
                &self.page.elements,
                dir,
                source_idx as usize,
                &opts,
                ov,
            )
            .map_err(map_err)?;
        Ok(res.map(|region| PyRegion {
            page: Arc::clone(&self.page),
            region,
        }))
    }
}

#[pyclass(name = "Document", frozen)]
struct PyDocument {
    doc: PdfDocument,
}

#[pymethods]
impl PyDocument {
    fn __len__(&self) -> usize {
        self.doc.page_count()
    }

    fn page(&self, py: Python<'_>, index: usize) -> PyResult<PyPage> {
        let page = py.detach(|| self.doc.page(index)).map_err(map_err)?;
        Ok(PyPage {
            page: Arc::new(page),
        })
    }

    fn pages_range(&self, start: usize, end: usize) -> PyFlow {
        PyFlow {
            flow: self.doc.pages_range(start, end),
        }
    }

    #[pyo3(signature = (*, top=0.0, bottom=0.0, left=0.0, right=0.0))]
    fn margins(&self, top: f64, bottom: f64, left: f64, right: f64) -> PyResult<PyFlow> {
        let flow = self
            .doc
            .margins(top, bottom, left, right)
            .map_err(map_err)?;
        Ok(PyFlow { flow })
    }

    fn crop(&self, bbox: &Bound<'_, PyAny>) -> PyResult<PyFlow> {
        let b = py_to_bbox(bbox)?;
        Ok(PyFlow {
            flow: self.doc.crop(b),
        })
    }

    #[pyo3(signature = (spec, *, gutter=0.0))]
    fn columns(&self, spec: &Bound<'_, PyAny>, gutter: f64) -> PyResult<PyFlow> {
        let cols = parse_py_columns(spec)?;
        let flow = self.doc.columns(cols, gutter).map_err(map_err)?;
        Ok(PyFlow { flow })
    }

    #[pyo3(signature = (start, end=None, *, include_start=true, include_end=false, overlap="center"))]
    fn sections(
        &self,
        py: Python<'_>,
        start: &Bound<'_, PyAny>,
        end: Option<&Bound<'_, PyAny>>,
        include_start: bool,
        include_end: bool,
        overlap: &str,
    ) -> PyResult<Vec<PyFlow>> {
        let start_sel = resolve_selector(start)?;
        let end_sel = match end {
            Some(e) if !e.is_none() => Some(resolve_selector(e)?),
            _ => None,
        };
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let opts = SectionOptions {
            end: end_sel.map(|s| (*s).clone()),
            include_start,
            include_end,
            overlap: ov,
        };
        let doc = self.doc.clone();
        let secs = py
            .detach(move || doc.sections(&start_sel, &opts))
            .map_err(map_err)?;
        Ok(secs.into_iter().map(|flow| PyFlow { flow }).collect())
    }

    #[pyo3(signature = (query, *, overlap="center"))]
    fn find(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        overlap: &str,
    ) -> PyResult<Option<PyFlowMatch>> {
        let sel = resolve_selector(query)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let doc = self.doc.clone();
        let hit = py
            .detach(move || Flow::from_pdf(doc).find_with_overlap(&sel, ov))
            .map_err(map_err)?;
        Ok(hit.map(|m| PyFlowMatch { inner: m }))
    }

    #[pyo3(signature = (query, *, overlap="center"))]
    fn find_all(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        overlap: &str,
    ) -> PyResult<Vec<PyFlowMatch>> {
        let sel = resolve_selector(query)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let doc = self.doc.clone();
        let hits = py
            .detach(move || Flow::from_pdf(doc).find_all_with_overlap(&sel, ov))
            .map_err(map_err)?;
        Ok(hits.into_iter().map(|m| PyFlowMatch { inner: m }).collect())
    }

    fn parts(&self, py: Python<'_>) -> PyResult<Vec<(PyPage, PyRegion, Option<usize>)>> {
        let doc = self.doc.clone();
        let parts = py.detach(move || doc.parts()).map_err(map_err)?;
        Ok(parts.into_iter().map(flow_part_to_py).collect())
    }

    fn stack(&self, py: Python<'_>) -> PyResult<PyStackedPage> {
        let doc = self.doc.clone();
        let stacked = py.detach(move || doc.stack()).map_err(map_err)?;
        Ok(PyStackedPage::from_core(stacked))
    }

    #[getter]
    fn _pages_loaded(&self) -> usize {
        self.doc.pages_loaded_count()
    }
}

fn flow_part_to_py(part: FlowPart) -> (PyPage, PyRegion, Option<usize>) {
    let page = PyPage {
        page: Arc::clone(&part.page),
    };
    let region = PyRegion {
        page: part.page,
        region: part.region,
    };
    (page, region, part.page_index)
}

#[allow(clippy::too_many_arguments)]
fn pack_source_parts_py<'py>(
    py: Python<'py>,
    raw_chars: &[pageful::Char],
    page_chars: &[usize],
    raw_words: &[pageful::Word],
    raw_lines: &[pageful::Line],
    raw_rects: &[pageful::Rect],
    raw_pictures: &[pageful::Picture],
    raw_links: &[pageful::Link],
    bbox: (f64, f64, f64, f64),
) -> PyResult<Bound<'py, PyTuple>> {
    let chars: Vec<_> = raw_chars
        .iter()
        .map(|c| (c.x0, c.top, c.x1, c.bottom, c.text.as_str()))
        .collect();
    let mut words = Vec::with_capacity(raw_words.len());
    for w in raw_words {
        let style = (
            w.font.as_deref(),
            w.size,
            w.bold,
            w.italic,
            pageful_color_to_py(py, &w.color)?,
            w.is_ocr,
            w.split_left,
            boxselect::word_direction(w.direction, &w.text).as_str(),
            w.underline,
            w.strike,
            w.highlight,
        );
        words.push((
            (w.x0, w.top, w.x1, w.bottom, w.text.as_str()),
            w.chars.clone(),
            style,
        ));
    }
    let mut lines = Vec::with_capacity(raw_lines.len());
    for l in raw_lines {
        lines.push((
            l.x0,
            l.top,
            l.x1,
            l.bottom,
            l.linewidth,
            l.stroked,
            pageful_color_to_py(py, &l.stroke_color)?,
            l.source.as_str(),
        ));
    }
    let mut rects = Vec::with_capacity(raw_rects.len());
    for r in raw_rects {
        let colors = (
            pageful_color_to_py(py, &r.stroke_color)?,
            pageful_color_to_py(py, &r.fill_color)?,
        );
        rects.push((
            (r.x0, r.top, r.x1, r.bottom),
            r.linewidth,
            r.stroked,
            r.filled,
            colors,
        ));
    }
    let pictures: Vec<_> = raw_pictures
        .iter()
        .map(|p| (p.x0, p.top, p.x1, p.bottom))
        .collect();
    let links: Vec<_> = raw_links
        .iter()
        .map(|l| ((l.x0, l.top, l.x1, l.bottom), l.url.as_str()))
        .collect();
    (
        chars,
        page_chars.to_vec(),
        words,
        lines,
        rects,
        pictures,
        links,
        bbox,
    )
        .into_pyobject(py)
}

fn pageful_color_to_py<'py>(
    py: Python<'py>,
    c: &Option<pageful::Color>,
) -> PyResult<Bound<'py, PyAny>> {
    Ok(match c {
        None => py.None().into_bound(py),
        Some(pageful::Color::Gray(g)) => g.into_pyobject(py)?.into_any(),
        Some(pageful::Color::Tuple(parts)) => PyTuple::new(py, parts)?.into_any(),
        Some(pageful::Color::Text(t)) => t.into_pyobject(py)?.into_any(),
    })
}

#[pyclass(name = "Page")]
struct PyPage {
    page: Arc<Page>,
}

#[pymethods]
impl PyPage {
    #[new]
    #[pyo3(signature = (elements, *, width=None, height=None))]
    fn new(elements: &Bound<'_, PyAny>, width: Option<f64>, height: Option<f64>) -> PyResult<Self> {
        let parsed = parse_py_elements(elements)?;
        let page = Page::new(parsed, width, height).map_err(map_err)?;
        Ok(Self {
            page: Arc::new(page),
        })
    }

    #[getter]
    fn has_pdf(&self) -> bool {
        self.page.source_page().is_some()
    }

    #[getter]
    fn page_index(&self) -> Option<usize> {
        self.page.page_index()
    }

    fn source_parts<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyTuple>>> {
        let Some(src) = self.page.source_page() else {
            return Ok(None);
        };
        let bbox = (src.bbox.x0, src.bbox.top, src.bbox.x1, src.bbox.bottom);
        Ok(Some(pack_source_parts_py(
            py,
            &src.chars,
            &src.page_chars,
            &src.words,
            &src.lines,
            &src.rects,
            &src.pictures,
            &src.links,
            bbox,
        )?))
    }

    #[pyo3(signature = (dpi=144.0, *, area=None))]
    fn render<'py>(
        &self,
        py: Python<'py>,
        dpi: f32,
        area: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<(Bound<'py, PyBytes>, usize, usize, &'static str)> {
        let crop = match area {
            Some(a) if !a.is_none() => Some(py_to_bbox(a)?),
            _ => None,
        };
        let page = Arc::clone(&self.page);
        let image = py
            .detach(|| match crop {
                Some(b) => page.render_area(b, dpi),
                None => page.render(dpi),
            })
            .map_err(map_err)?;
        let mode = match image.format {
            pageful::PixelFormat::Gray => "L",
            pageful::PixelFormat::Rgb => "RGB",
            pageful::PixelFormat::Rgba => "RGBA",
        };
        Ok((
            PyBytes::new(py, &image.data),
            image.width,
            image.height,
            mode,
        ))
    }

    #[pyo3(signature = (dpi=144.0, *, area=None))]
    fn render_png<'py>(
        &self,
        py: Python<'py>,
        dpi: f32,
        area: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let crop = match area {
            Some(a) if !a.is_none() => Some(py_to_bbox(a)?),
            _ => None,
        };
        let page = Arc::clone(&self.page);
        let png = py
            .detach(|| {
                let image = match crop {
                    Some(b) => page.render_area(b, dpi)?,
                    None => page.render(dpi)?,
                };
                image.to_png().map_err(|e| Error::Pdf(e.to_string()))
            })
            .map_err(map_err)?;
        Ok(PyBytes::new(py, &png))
    }

    #[pyo3(signature = (index, dpi=144.0))]
    fn render_element<'py>(
        &self,
        py: Python<'py>,
        index: usize,
        dpi: f32,
    ) -> PyResult<(Bound<'py, PyBytes>, usize, usize, &'static str)> {
        let page = Arc::clone(&self.page);
        let image = py
            .detach(|| page.render_element(index, dpi))
            .map_err(map_err)?;
        let mode = match image.format {
            pageful::PixelFormat::Gray => "L",
            pageful::PixelFormat::Rgb => "RGB",
            pageful::PixelFormat::Rgba => "RGBA",
        };
        Ok((
            PyBytes::new(py, &image.data),
            image.width,
            image.height,
            mode,
        ))
    }

    #[pyo3(signature = (index, dpi=144.0))]
    fn render_element_png<'py>(
        &self,
        py: Python<'py>,
        index: usize,
        dpi: f32,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let page = Arc::clone(&self.page);
        let png = py
            .detach(|| {
                let image = page.render_element(index, dpi)?;
                image.to_png().map_err(|e| Error::Pdf(e.to_string()))
            })
            .map_err(map_err)?;
        Ok(PyBytes::new(py, &png))
    }

    #[getter]
    fn width(&self) -> f64 {
        self.page.width
    }

    #[getter]
    fn height(&self) -> f64 {
        self.page.height
    }

    fn __len__(&self) -> usize {
        self.page.elements.len()
    }

    fn element_dict(&self, py: Python<'_>, index: usize) -> PyResult<Py<PyDict>> {
        let el = self.page.elements.get(index).ok_or_else(|| {
            InvalidArgumentError::new_err(format!(
                "index {index} out of range (page has {} elements)",
                self.page.elements.len()
            ))
        })?;
        element_to_py_dict(py, el)
    }

    fn all_elements(&self, py: Python<'_>) -> PyResult<Vec<Py<PyDict>>> {
        self.page
            .elements
            .iter()
            .map(|el| element_to_py_dict(py, el))
            .collect()
    }

    fn select_indices(&self, query: &Bound<'_, PyAny>) -> PyResult<Vec<usize>> {
        let sel = resolve_selector(query)?;
        self.page.select_indices(&sel).map_err(map_err)
    }

    #[pyo3(signature = (bbox, query, *, overlap="center"))]
    fn select_in(
        &self,
        bbox: &Bound<'_, PyAny>,
        query: &Bound<'_, PyAny>,
        overlap: &str,
    ) -> PyResult<Vec<usize>> {
        let b = py_to_bbox(bbox)?;
        let sel = resolve_selector(query)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        self.page.select_in(b, &sel, ov).map_err(map_err)
    }

    #[pyo3(signature = (direction, source_idx, *, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0))]
    #[allow(clippy::too_many_arguments)]
    fn direction_from_index(
        &self,
        direction: &str,
        source_idx: isize,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
    ) -> PyResult<Option<PyRegion>> {
        if source_idx < 0 || (source_idx as usize) >= self.page.elements.len() {
            return Err(InvalidArgumentError::new_err(format!(
                "source_idx {source_idx} out of range (page has {} elements)",
                self.page.elements.len()
            )));
        }
        let dir = Direction::from_str(direction).map_err(map_err)?;
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let res = self
            .page
            .direction_from_index(dir, source_idx as usize, &opts)
            .map_err(map_err)?;
        Ok(res.map(|region| PyRegion {
            page: Arc::clone(&self.page),
            region,
        }))
    }
}

fn parse_py_columns(spec: &Bound<'_, PyAny>) -> PyResult<Columns> {
    if spec.is_instance_of::<PyBool>()
        || spec.is_instance_of::<PyString>()
        || spec.is_instance_of::<PyBytes>()
        || spec.is_instance_of::<PyByteArray>()
        || spec.is_instance_of::<PyDict>()
    {
        return Err(InvalidArgumentError::new_err(
            "columns spec must be a positive integer or a sequence of x-coordinates",
        ));
    }
    if spec.is_instance_of::<PyInt>() {
        let n: isize = spec.extract().map_err(|_| {
            InvalidArgumentError::new_err("column count must fit in a signed integer")
        })?;
        if n < 1 {
            return Err(InvalidArgumentError::new_err(format!(
                "column count must be at least 1, got {n}"
            )));
        }
        return Ok(Columns::Count(n as usize));
    }
    if let Ok(iter) = spec.try_iter() {
        let mut xs = Vec::new();
        for item_res in iter {
            let item = item_res?;
            if item.is_instance_of::<PyBool>()
                || item.is_instance_of::<PyString>()
                || item.is_instance_of::<PyBytes>()
                || item.is_instance_of::<PyByteArray>()
            {
                return Err(InvalidArgumentError::new_err(
                    "column boundaries must be finite numbers",
                ));
            }
            let x: f64 = item.extract().map_err(|_| {
                InvalidArgumentError::new_err("column boundaries must be finite numbers")
            })?;
            xs.push(x);
        }
        return Ok(Columns::Cuts(xs));
    }
    Err(InvalidArgumentError::new_err(
        "columns spec must be a positive integer or a sequence of x-coordinates",
    ))
}

#[pyclass(name = "Flow")]
struct PyFlow {
    flow: Flow,
}

#[pymethods]
impl PyFlow {
    #[staticmethod]
    fn from_items(items: &Bound<'_, PyAny>) -> PyResult<Self> {
        let mut flow = Flow::empty();
        let iter = items.try_iter()?;
        for item_res in iter {
            let item = item_res?;
            if let Ok(f) = item.cast::<PyFlow>() {
                flow = flow.concat(&f.borrow().flow);
            } else if let Ok(p) = item.cast::<PyPage>() {
                let next = Flow::from_pages(vec![Arc::clone(&p.borrow().page)]);
                flow = flow.concat(&next);
            } else if let Ok(r) = item.cast::<PyRegion>() {
                let rb = r.borrow();
                let next = Flow::from_parts(vec![FlowPart {
                    page: Arc::clone(&rb.page),
                    region: rb.region.clone(),
                    page_index: rb.page.page_index(),
                }]);
                flow = flow.concat(&next);
            } else if let Ok(d) = item.cast::<PyDocument>() {
                let next = Flow::from_pdf(d.borrow().doc.clone());
                flow = flow.concat(&next);
            } else {
                return Err(PyValueError::new_err(
                    "Flow items must be Page, Region, Flow, or Document objects",
                ));
            }
        }
        Ok(Self { flow })
    }

    fn __len__(&self) -> usize {
        self.flow.len()
    }

    fn concat(&self, other: &PyFlow) -> PyFlow {
        PyFlow {
            flow: self.flow.concat(&other.flow),
        }
    }

    #[pyo3(signature = (*, top=0.0, bottom=0.0, left=0.0, right=0.0))]
    fn margins(&self, top: f64, bottom: f64, left: f64, right: f64) -> PyResult<PyFlow> {
        let flow = self
            .flow
            .margins(top, bottom, left, right)
            .map_err(map_err)?;
        Ok(PyFlow { flow })
    }

    fn crop(&self, bbox: &Bound<'_, PyAny>) -> PyResult<PyFlow> {
        let b = py_to_bbox(bbox)?;
        Ok(PyFlow {
            flow: self.flow.crop(b),
        })
    }

    #[pyo3(signature = (spec, *, gutter=0.0))]
    fn columns(&self, spec: &Bound<'_, PyAny>, gutter: f64) -> PyResult<PyFlow> {
        let cols = parse_py_columns(spec)?;
        let flow = self.flow.columns(cols, gutter).map_err(map_err)?;
        Ok(PyFlow { flow })
    }

    #[pyo3(signature = (start, end=None, *, include_start=true, include_end=false, overlap="center"))]
    fn sections(
        &self,
        py: Python<'_>,
        start: &Bound<'_, PyAny>,
        end: Option<&Bound<'_, PyAny>>,
        include_start: bool,
        include_end: bool,
        overlap: &str,
    ) -> PyResult<Vec<PyFlow>> {
        let start_sel = resolve_selector(start)?;
        let end_sel = match end {
            Some(e) if !e.is_none() => Some(resolve_selector(e)?),
            _ => None,
        };
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let opts = SectionOptions {
            end: end_sel.map(|s| (*s).clone()),
            include_start,
            include_end,
            overlap: ov,
        };
        let flow = self.flow.clone();
        let secs = py
            .detach(move || flow.sections(&start_sel, &opts))
            .map_err(map_err)?;
        Ok(secs.into_iter().map(|flow| PyFlow { flow }).collect())
    }

    fn parts(&self, py: Python<'_>) -> PyResult<Vec<(PyPage, PyRegion, Option<usize>)>> {
        let flow = self.flow.clone();
        let parts = py.detach(move || flow.parts()).map_err(map_err)?;
        Ok(parts.into_iter().map(flow_part_to_py).collect())
    }

    #[pyo3(signature = (query, *, overlap="center"))]
    fn find(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        overlap: &str,
    ) -> PyResult<Option<PyFlowMatch>> {
        let sel = resolve_selector(query)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let flow = self.flow.clone();
        let hit = py
            .detach(move || flow.find_with_overlap(&sel, ov))
            .map_err(map_err)?;
        Ok(hit.map(|m| PyFlowMatch { inner: m }))
    }

    #[pyo3(signature = (query, *, overlap="center"))]
    fn find_all(
        &self,
        py: Python<'_>,
        query: &Bound<'_, PyAny>,
        overlap: &str,
    ) -> PyResult<Vec<PyFlowMatch>> {
        let sel = resolve_selector(query)?;
        let ov = Overlap::from_str(overlap).map_err(map_err)?;
        let flow = self.flow.clone();
        let hits = py
            .detach(move || flow.find_all_with_overlap(&sel, ov))
            .map_err(map_err)?;
        Ok(hits.into_iter().map(|m| PyFlowMatch { inner: m }).collect())
    }

    fn stack(&self, py: Python<'_>) -> PyResult<PyStackedPage> {
        let flow = self.flow.clone();
        let stacked = py.detach(move || flow.stack()).map_err(map_err)?;
        Ok(PyStackedPage::from_core(stacked))
    }

    fn locate(
        &self,
        py: Python<'_>,
        bbox: &Bound<'_, PyAny>,
    ) -> PyResult<Vec<(PyPage, PyRegion, Option<usize>)>> {
        let b = py_to_bbox(bbox)?;
        let flow = self.flow.clone();
        let parts = py.detach(move || flow.locate(b)).map_err(map_err)?;
        Ok(parts.into_iter().map(flow_part_to_py).collect())
    }
}

#[pyclass(name = "FlowMatch")]
struct PyFlowMatch {
    inner: FlowMatch,
}

#[pymethods]
impl PyFlowMatch {
    #[getter]
    fn page(&self) -> PyPage {
        PyPage {
            page: Arc::clone(self.inner.page()),
        }
    }

    #[getter]
    fn page_index(&self) -> Option<usize> {
        self.inner.page_index()
    }

    #[getter]
    fn segment_index(&self) -> usize {
        self.inner.segment_index()
    }

    #[getter]
    fn index(&self) -> usize {
        self.inner.index()
    }

    #[getter]
    fn bbox(&self) -> (f64, f64, f64, f64) {
        let b = self.inner.bbox();
        (b.x0, b.top, b.x1, b.bottom)
    }

    fn element_dict(&self, py: Python<'_>) -> PyResult<Py<PyDict>> {
        element_to_py_dict(py, self.inner.element())
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0))]
    fn below(
        &self,
        py: Python<'_>,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
    ) -> PyResult<PyFlow> {
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let inner = self.inner.clone();
        let flow = py.detach(move || inner.below(&opts)).map_err(map_err)?;
        Ok(PyFlow { flow })
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0))]
    fn above(
        &self,
        py: Python<'_>,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
    ) -> PyResult<PyFlow> {
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let inner = self.inner.clone();
        let flow = py.detach(move || inner.above(&opts)).map_err(map_err)?;
        Ok(PyFlow { flow })
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0))]
    fn left(
        &self,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
    ) -> PyResult<PyRegion> {
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let region = self.inner.left(&opts).map_err(map_err)?;
        Ok(PyRegion {
            page: Arc::clone(self.inner.page()),
            region,
        })
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0))]
    fn right(
        &self,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
    ) -> PyResult<PyRegion> {
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let region = self.inner.right(&opts).map_err(map_err)?;
        Ok(PyRegion {
            page: Arc::clone(self.inner.page()),
            region,
        })
    }

    #[pyo3(signature = (dpi=144.0))]
    fn render<'py>(
        &self,
        py: Python<'py>,
        dpi: f32,
    ) -> PyResult<(Bound<'py, PyBytes>, usize, usize, &'static str)> {
        let inner = self.inner.clone();
        let image = py.detach(move || inner.render(dpi)).map_err(map_err)?;
        let mode = match image.format {
            pageful::PixelFormat::Gray => "L",
            pageful::PixelFormat::Rgb => "RGB",
            pageful::PixelFormat::Rgba => "RGBA",
        };
        Ok((
            PyBytes::new(py, &image.data),
            image.width,
            image.height,
            mode,
        ))
    }

    #[pyo3(signature = (dpi=144.0))]
    fn render_png<'py>(&self, py: Python<'py>, dpi: f32) -> PyResult<Bound<'py, PyBytes>> {
        let inner = self.inner.clone();
        let png = py
            .detach(move || {
                let image = inner.render(dpi)?;
                image.to_png().map_err(|e| Error::Pdf(e.to_string()))
            })
            .map_err(map_err)?;
        Ok(PyBytes::new(py, &png))
    }
}

#[pyclass(name = "StackedPage")]
struct PyStackedPage {
    stacked: Arc<StackedPage>,
    page: Arc<Page>,
}

impl PyStackedPage {
    fn from_core(stacked: StackedPage) -> Self {
        let page = Arc::new(stacked.page.clone());
        Self {
            stacked: Arc::new(stacked),
            page,
        }
    }
}

#[pymethods]
impl PyStackedPage {
    #[getter]
    fn has_pdf(&self) -> bool {
        self.stacked.has_pdf()
    }

    #[getter]
    fn width(&self) -> f64 {
        self.stacked.width()
    }

    #[getter]
    fn height(&self) -> f64 {
        self.stacked.height()
    }

    #[getter]
    fn bbox(&self) -> (f64, f64, f64, f64) {
        let b = self.stacked.bbox();
        (b.x0, b.top, b.x1, b.bottom)
    }

    fn __len__(&self) -> usize {
        self.stacked.page.elements.len()
    }

    fn source_parts<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyTuple>>> {
        if !self.stacked.has_pdf() {
            return Ok(None);
        }
        let b = self.stacked.bbox();
        Ok(Some(pack_source_parts_py(
            py,
            self.stacked.chars().unwrap_or(&[]),
            self.stacked.page_chars().unwrap_or(&[]),
            self.stacked.words().unwrap_or(&[]),
            self.stacked.lines().unwrap_or(&[]),
            self.stacked.rects().unwrap_or(&[]),
            self.stacked.pictures().unwrap_or(&[]),
            self.stacked.links().unwrap_or(&[]),
            (b.x0, b.top, b.x1, b.bottom),
        )?))
    }

    #[pyo3(signature = (dpi=144.0, *, area=None))]
    fn render<'py>(
        &self,
        py: Python<'py>,
        dpi: f32,
        area: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<(Bound<'py, PyBytes>, usize, usize, &'static str)> {
        let crop = match area {
            Some(a) if !a.is_none() => Some(py_to_bbox(a)?),
            _ => None,
        };
        let stacked = Arc::clone(&self.stacked);
        let image = py
            .detach(move || match crop {
                Some(b) => stacked.render_area(b, dpi),
                None => stacked.render(dpi),
            })
            .map_err(map_err)?;
        let mode = match image.format {
            pageful::PixelFormat::Gray => "L",
            pageful::PixelFormat::Rgb => "RGB",
            pageful::PixelFormat::Rgba => "RGBA",
        };
        Ok((
            PyBytes::new(py, &image.data),
            image.width,
            image.height,
            mode,
        ))
    }

    #[pyo3(signature = (dpi=144.0, *, area=None))]
    fn render_png<'py>(
        &self,
        py: Python<'py>,
        dpi: f32,
        area: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let crop = match area {
            Some(a) if !a.is_none() => Some(py_to_bbox(a)?),
            _ => None,
        };
        let stacked = Arc::clone(&self.stacked);
        let png = py
            .detach(move || {
                let image = match crop {
                    Some(b) => stacked.render_area(b, dpi)?,
                    None => stacked.render(dpi)?,
                };
                image.to_png().map_err(|e| Error::Pdf(e.to_string()))
            })
            .map_err(map_err)?;
        Ok(PyBytes::new(py, &png))
    }

    fn all_elements(&self, py: Python<'_>) -> PyResult<Vec<Py<PyDict>>> {
        self.stacked
            .page
            .elements
            .iter()
            .map(|el| element_to_py_dict(py, el))
            .collect()
    }

    fn select_indices(&self, query: &Bound<'_, PyAny>) -> PyResult<Vec<usize>> {
        let sel = resolve_selector(query)?;
        self.page.select_indices(&sel).map_err(map_err)
    }

    fn element_dict(&self, py: Python<'_>, index: usize) -> PyResult<Py<PyDict>> {
        let el = self.page.elements.get(index).ok_or_else(|| {
            PyIndexError::new_err(format!(
                "element index {index} out of range (page has {} elements)",
                self.page.elements.len()
            ))
        })?;
        element_to_py_dict(py, el)
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (direction, source_idx, *, until=None, size=None, cross_size=None, include_source=false, include_endpoint=true, offset=0.0))]
    fn direction_from_index(
        &self,
        direction: &str,
        source_idx: isize,
        until: Option<&Bound<'_, PyAny>>,
        size: Option<f64>,
        cross_size: Option<&str>,
        include_source: bool,
        include_endpoint: bool,
        offset: f64,
    ) -> PyResult<Option<PyRegion>> {
        if source_idx < 0 || (source_idx as usize) >= self.page.elements.len() {
            return Err(InvalidArgumentError::new_err(format!(
                "source_idx {source_idx} out of range (page has {} elements)",
                self.page.elements.len()
            )));
        }
        let dir = Direction::from_str(direction).map_err(map_err)?;
        let opts = make_region_opts(
            until,
            size,
            cross_size,
            include_source,
            include_endpoint,
            offset,
        )?;
        let res = self
            .page
            .direction_from_index(dir, source_idx as usize, &opts)
            .map_err(map_err)?;
        Ok(res.map(|region| PyRegion {
            page: Arc::clone(&self.page),
            region,
        }))
    }

    #[pyo3(signature = (index, dpi=144.0))]
    fn render_element<'py>(
        &self,
        py: Python<'py>,
        index: usize,
        dpi: f32,
    ) -> PyResult<(Bound<'py, PyBytes>, usize, usize, &'static str)> {
        let stacked = Arc::clone(&self.stacked);
        let image = py
            .detach(move || stacked.render_element(index, dpi))
            .map_err(map_err)?;
        let mode = match image.format {
            pageful::PixelFormat::Gray => "L",
            pageful::PixelFormat::Rgb => "RGB",
            pageful::PixelFormat::Rgba => "RGBA",
        };
        Ok((
            PyBytes::new(py, &image.data),
            image.width,
            image.height,
            mode,
        ))
    }

    #[pyo3(signature = (index, dpi=144.0))]
    fn render_element_png<'py>(
        &self,
        py: Python<'py>,
        index: usize,
        dpi: f32,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let stacked = Arc::clone(&self.stacked);
        let png = py
            .detach(move || {
                let image = stacked.render_element(index, dpi)?;
                image.to_png().map_err(|e| Error::Pdf(e.to_string()))
            })
            .map_err(map_err)?;
        Ok(PyBytes::new(py, &png))
    }

    fn locate(&self, bbox: &Bound<'_, PyAny>) -> PyResult<Vec<(PyPage, PyRegion, Option<usize>)>> {
        let b = py_to_bbox(bbox)?;
        Ok(self
            .stacked
            .locate(b)
            .into_iter()
            .map(flow_part_to_py)
            .collect())
    }
}

#[pyfunction]
#[pyo3(signature = (data, password="", words=false))]
fn open_pdf(
    py: Python<'_>,
    data: PyBackedBytes,
    password: &str,
    words: bool,
) -> PyResult<PyDocument> {
    let opts = OpenOptions {
        password: password.to_string(),
        words,
    };
    let doc = py
        .detach(|| PdfDocument::from_shared(Arc::new(data), &opts))
        .map_err(map_err)?;
    Ok(PyDocument { doc })
}

#[pyfunction]
#[pyo3(signature = (path, password="", words=false))]
fn open_pdf_file(
    py: Python<'_>,
    path: PathBuf,
    password: &str,
    words: bool,
) -> PyResult<PyDocument> {
    let pf_doc = py
        .detach(|| pageful::Document::open_with_password(&path, password))
        .map_err(|err| match err {
            pageful::Error::Io(io) if io.raw_os_error().is_some() => {
                let errno = io.raw_os_error().unwrap_or_default();
                let text = io.to_string();
                let message = text
                    .strip_suffix(&format!(" (os error {errno})"))
                    .unwrap_or(&text)
                    .to_string();
                PyOSError::new_err((errno, message, path.clone().into_os_string(), errno))
            }
            pageful::Error::IndexOutOfRange(m) => PyIndexError::new_err(m),
            other => PyValueError::new_err(other.to_string()),
        })?;
    Ok(PyDocument {
        doc: PdfDocument::from_pageful(pf_doc, words),
    })
}

#[pyfunction]
fn parse_json(query: &str) -> PyResult<String> {
    let sel = Selector::parse(query).map_err(map_err)?;
    serde_json::to_string(&sel).map_err(|e| PyValueError::new_err(e.to_string()))
}

#[pyfunction]
fn referenced_fields(query: &str) -> PyResult<Vec<String>> {
    let sel = Selector::parse(query).map_err(map_err)?;
    Ok(sel.referenced_fields().iter().map(str::to_string).collect())
}

#[pyfunction]
fn select_indices(elements: &Bound<'_, PyAny>, query: &Bound<'_, PyAny>) -> PyResult<Vec<usize>> {
    let sel = resolve_selector(query)?;
    let parsed_elements = parse_py_elements(elements)?;
    sel.select_indices(&parsed_elements).map_err(map_err)
}

#[pyfunction]
fn ocr_score(query: &str, candidate: &str) -> f64 {
    core_ocr_score(query, candidate)
}

#[pyfunction]
fn infer_style_from_font(font_name: &str) -> (Option<bool>, Option<bool>) {
    let st = core_infer_style(font_name);
    (st.bold, st.italic)
}

#[pymodule]
fn _core(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("SelectorError", py.get_type::<SelectorError>())?;
    m.add("SelectorParseError", py.get_type::<SelectorParseError>())?;
    m.add(
        "UnsupportedRegexFeatureError",
        py.get_type::<UnsupportedRegexFeatureError>(),
    )?;
    m.add("InvalidRegexError", py.get_type::<InvalidRegexError>())?;
    m.add("InvalidBooleanError", py.get_type::<InvalidBooleanError>())?;
    m.add(
        "InvalidArgumentError",
        py.get_type::<InvalidArgumentError>(),
    )?;
    m.add("InvalidColorError", py.get_type::<InvalidColorError>())?;
    m.add("InvalidBBoxError", py.get_type::<InvalidBBoxError>())?;
    m.add_class::<PySelector>()?;
    m.add_class::<PyDocument>()?;
    m.add_class::<PyPage>()?;
    m.add_class::<PyRegion>()?;
    m.add_class::<PyFlow>()?;
    m.add_class::<PyFlowMatch>()?;
    m.add_class::<PyStackedPage>()?;
    m.add_function(wrap_pyfunction!(open_pdf, m)?)?;
    m.add_function(wrap_pyfunction!(open_pdf_file, m)?)?;
    m.add_function(wrap_pyfunction!(parse_json, m)?)?;
    m.add_function(wrap_pyfunction!(referenced_fields, m)?)?;
    m.add_function(wrap_pyfunction!(select_indices, m)?)?;
    m.add_function(wrap_pyfunction!(ocr_score, m)?)?;
    m.add_function(wrap_pyfunction!(infer_style_from_font, m)?)?;
    Ok(())
}
