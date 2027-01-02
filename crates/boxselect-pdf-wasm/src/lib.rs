//! Lazy-loaded WebAssembly PDF reader for `boxselect` (powered by `pageful`).
//!
//! Kept in a separate WASM module so `boxselect`'s core selector engine stays small (~0.5 MB)
//! and browsers only download the PDF reader when `open()` is called.
//!
//! Each open PDF owns an isolated `WebAssembly.Instance`, so closing a document frees all of
//! its WASM linear memory without affecting other open documents.

use std::cell::RefCell;

use pageful::{join_words, BBox, Color, Direction, Document, ImageBuf, Page, PixelFormat};
use serde_json::{json, Value};

struct OpenPdf {
    doc: Document,
    /// Last read page, cached so `render_page` / `render_area` after `read_page_json` avoids re-parsing.
    page: Option<(usize, Page)>,
}

thread_local! {
    static OPEN: RefCell<Option<OpenPdf>> = const { RefCell::new(None) };
    static LAST_ERROR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_error(message: impl Into<String>) {
    LAST_ERROR.with(|cell| {
        *cell.borrow_mut() = message.into().into_bytes();
    });
}

fn pack_slice(bytes: &[u8]) -> u64 {
    ((bytes.as_ptr() as u64) << 32) | (bytes.len() as u64)
}

fn pack_output(bytes: Vec<u8>) -> u64 {
    OUTPUT.with(|cell| {
        let mut out = cell.borrow_mut();
        *out = bytes;
        pack_slice(&out)
    })
}

fn pack_tagged_ok(payload: &[u8]) -> u64 {
    let mut buf = Vec::with_capacity(1 + payload.len());
    buf.push(0);
    buf.extend_from_slice(payload);
    pack_output(buf)
}

fn pack_tagged_err(message: impl AsRef<str>) -> u64 {
    let msg = message.as_ref().as_bytes();
    let mut buf = Vec::with_capacity(1 + msg.len());
    buf.push(1);
    buf.extend_from_slice(msg);
    pack_output(buf)
}

fn pack_image(image: ImageBuf) -> u64 {
    let Ok(w) = u32::try_from(image.width) else {
        return pack_tagged_err("rendered image width overflows u32");
    };
    let Ok(h) = u32::try_from(image.height) else {
        return pack_tagged_err("rendered image height overflows u32");
    };
    let mut buf = Vec::with_capacity(1 + 8 + image.data.len());
    buf.push(0);
    buf.extend_from_slice(&w.to_le_bytes());
    buf.extend_from_slice(&h.to_le_bytes());
    buf.extend_from_slice(&image.data);
    pack_output(buf)
}

fn color_to_json(color: &Option<Color>) -> Value {
    match color {
        None => Value::Null,
        Some(Color::Gray(g)) => json!(g),
        Some(Color::Tuple(parts)) => json!(parts),
        Some(Color::Text(s)) => json!(s),
    }
}

fn direction_str(direction: Direction, text: &str) -> &'static str {
    match direction {
        Direction::Up | Direction::Down => "vertical",
        Direction::Right | Direction::Left => {
            if pageful::rtl::contains_rtl(text) {
                "rtl"
            } else {
                "ltr"
            }
        }
    }
}

fn page_to_json(page: &Page, single_words: bool) -> Value {
    let text_items: std::borrow::Cow<'_, [pageful::Word]> = if single_words {
        std::borrow::Cow::Borrowed(&page.words)
    } else {
        std::borrow::Cow::Owned(join_words(&page.words))
    };
    let mut elements = Vec::with_capacity(text_items.len() + page.rects.len() + page.lines.len());

    for w in text_items.iter() {
        if !(w.x0.is_finite()
            && w.top.is_finite()
            && w.x1.is_finite()
            && w.bottom.is_finite()
            && w.x1 >= w.x0
            && w.bottom >= w.top)
        {
            continue;
        }
        let dir = direction_str(w.direction, &w.text);
        elements.push(json!({
            "kind": "text",
            "bbox": [w.x0, w.top, w.x1, w.bottom],
            "text": w.text,
            "font": w.font,
            "size": w.size,
            "bold": w.bold,
            "italic": w.italic,
            "color": color_to_json(&w.color),
            "source": if w.is_ocr { "ocr" } else { "native" },
            "direction": dir,
            "underline": w.underline,
            "strike": w.strike,
            "highlight": w.highlight,
        }));
    }

    for r in &page.rects {
        if !(r.x0.is_finite()
            && r.top.is_finite()
            && r.x1.is_finite()
            && r.bottom.is_finite()
            && r.x1 >= r.x0
            && r.bottom >= r.top)
        {
            continue;
        }
        elements.push(json!({
            "kind": "rect",
            "bbox": [r.x0, r.top, r.x1, r.bottom],
            "color": if r.filled { color_to_json(&r.fill_color) } else { Value::Null },
            "stroke_color": if r.stroked { color_to_json(&r.stroke_color) } else { Value::Null },
            "filled": r.filled,
            "stroked": r.stroked,
            "linewidth": r.linewidth,
        }));
    }

    for l in &page.lines {
        if !(l.x0.is_finite()
            && l.top.is_finite()
            && l.x1.is_finite()
            && l.bottom.is_finite()
            && l.x1 >= l.x0
            && l.bottom >= l.top)
        {
            continue;
        }
        elements.push(json!({
            "kind": "line",
            "bbox": [l.x0, l.top, l.x1, l.bottom],
            "stroke_color": if l.stroked { color_to_json(&l.stroke_color) } else { Value::Null },
            "stroked": l.stroked,
            "linewidth": l.linewidth,
            "source": if l.source.is_empty() { Value::Null } else { json!(l.source) },
        }));
    }

    let words: Vec<Value> = page
        .words
        .iter()
        .map(|w| {
            json!({
                "x0": w.x0,
                "top": w.top,
                "x1": w.x1,
                "bottom": w.bottom,
                "text": w.text,
                "font": w.font,
                "size": w.size,
                "bold": w.bold,
                "italic": w.italic,
                "color": color_to_json(&w.color),
                "isOcr": w.is_ocr,
                "splitLeft": w.split_left,
                "direction": direction_str(w.direction, &w.text),
                "underline": w.underline,
                "strike": w.strike,
                "highlight": w.highlight,
            })
        })
        .collect();

    let lines: Vec<Value> = page
        .lines
        .iter()
        .map(|l| {
            json!({
                "x0": l.x0,
                "top": l.top,
                "x1": l.x1,
                "bottom": l.bottom,
                "linewidth": l.linewidth,
                "stroked": l.stroked,
                "strokeColor": color_to_json(&l.stroke_color),
                "source": l.source,
            })
        })
        .collect();

    let rects: Vec<Value> = page
        .rects
        .iter()
        .map(|r| {
            json!({
                "x0": r.x0,
                "top": r.top,
                "x1": r.x1,
                "bottom": r.bottom,
                "linewidth": r.linewidth,
                "stroked": r.stroked,
                "filled": r.filled,
                "strokeColor": color_to_json(&r.stroke_color),
                "fillColor": color_to_json(&r.fill_color),
            })
        })
        .collect();

    json!({
        "width": page.bbox.x1.max(0.0),
        "height": page.bbox.bottom.max(0.0),
        "bbox": [page.bbox.x0, page.bbox.top, page.bbox.x1, page.bbox.bottom],
        "elements": elements,
        "words": words,
        "lines": lines,
        "rects": rects,
    })
}

fn with_cached_page<T>(
    index: usize,
    f: impl FnOnce(&Page) -> Result<T, String>,
) -> Result<T, String> {
    OPEN.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(open) = borrow.as_mut() else {
            return Err("no PDF is open".to_string());
        };
        let needs_load = !matches!(&open.page, Some((i, _)) if *i == index);
        if needs_load {
            let loaded = open.doc.page(index).map_err(|e| e.to_string())?;
            open.page = Some((index, loaded));
        }
        let (_, page) = open.page.as_ref().expect("page was just loaded");
        f(page)
    })
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// # Safety
/// `ptr` and `len` must come from a matching [`alloc`] call.
#[no_mangle]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        let _ = Vec::from_raw_parts(ptr, 0, len);
    }
}

#[no_mangle]
pub extern "C" fn last_error() -> u64 {
    LAST_ERROR.with(|cell| pack_slice(&cell.borrow()))
}

/// Open a PDF from raw bytes and an optional UTF-8 password.
///
/// Returns page count (`>= 0`) on success, or `-1` on failure (details in [`last_error`]).
///
/// # Safety
/// `ptr..ptr+len` and `pw_ptr..pw_ptr+pw_len` must be readable allocations in WASM memory.
#[no_mangle]
pub unsafe extern "C" fn open_pdf(
    ptr: *const u8,
    len: usize,
    pw_ptr: *const u8,
    pw_len: usize,
) -> i32 {
    let pdf_bytes = if len == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(ptr, len).to_vec()
    };
    let password = if pw_len == 0 {
        String::new()
    } else {
        match std::str::from_utf8(std::slice::from_raw_parts(pw_ptr, pw_len)) {
            Ok(s) => s.to_string(),
            Err(_) => {
                set_error("password must be valid UTF-8");
                return -1;
            }
        }
    };
    match Document::from_bytes_with_password(pdf_bytes, &password) {
        Ok(doc) => {
            let count = doc.page_count();
            OPEN.with(|cell| {
                *cell.borrow_mut() = Some(OpenPdf { doc, page: None });
            });
            i32::try_from(count).unwrap_or(i32::MAX)
        }
        Err(err) => {
            set_error(err.to_string());
            -1
        }
    }
}

/// Read page *index* as UTF-8 JSON with 1-byte status tag (`0` = ok, `1` = error).
/// When `single_words != 0`, keeps single unjoined words as the `text` elements.
#[no_mangle]
pub extern "C" fn read_page_json(index: usize, single_words: i32) -> u64 {
    match with_cached_page(index, |page| {
        serde_json::to_vec(&page_to_json(page, single_words != 0)).map_err(|e| e.to_string())
    }) {
        Ok(bytes) => pack_tagged_ok(&bytes),
        Err(err) => pack_tagged_err(err),
    }
}

/// Render full page *index* at *dpi* into RGBA pixels (1-byte status + u32 w + u32 h + RGBA).
#[no_mangle]
pub extern "C" fn render_page(index: usize, dpi: f32) -> u64 {
    let res = OPEN.with(|cell| {
        let borrow = cell.borrow();
        let Some(open) = borrow.as_ref() else {
            return Err("no PDF is open".to_string());
        };
        open.doc.render_page(index, dpi).map_err(|e| e.to_string())
    });
    match res {
        Ok(image) => pack_image(image),
        Err(err) => pack_tagged_err(err),
    }
}

/// Render cropped area `[x0, top, x1, bottom]` of page *index* at *dpi* into RGBA pixels.
#[no_mangle]
pub extern "C" fn render_area(
    index: usize,
    x0: f64,
    top: f64,
    x1: f64,
    bottom: f64,
    dpi: f32,
) -> u64 {
    if !(x0.is_finite()
        && top.is_finite()
        && x1.is_finite()
        && bottom.is_finite()
        && x1 > x0
        && bottom > top)
    {
        return pack_tagged_err(
            "render area must have finite coordinates with x1 > x0 and bottom > top",
        );
    }
    let area = BBox::new(x0, top, x1, bottom);
    match with_cached_page(index, |page| {
        page.render_area(area, dpi).map_err(|e| e.to_string())
    }) {
        Ok(image) => pack_image(image),
        Err(err) => pack_tagged_err(err),
    }
}

/// Encode RGBA pixels in `ptr..ptr+len` as a PNG file (1-byte status + PNG bytes).
///
/// # Safety
/// `ptr..ptr+len` must be a readable allocation of `width * height * 4` RGBA bytes.
#[no_mangle]
pub unsafe extern "C" fn encode_png(
    ptr: *const u8,
    len: usize,
    width: usize,
    height: usize,
) -> u64 {
    let data = if len == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(ptr, len).to_vec()
    };
    let image = match ImageBuf::new(width, height, PixelFormat::Rgba, data) {
        Ok(img) => img,
        Err(err) => return pack_tagged_err(err.to_string()),
    };
    match image.to_png() {
        Ok(png) => pack_tagged_ok(&png),
        Err(err) => pack_tagged_err(err.to_string()),
    }
}
