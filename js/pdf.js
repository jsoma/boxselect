import initCore, { Page as CorePage } from "./boxselect.js";

const DEFAULT_PDF_WASM_URL = new URL("./boxselect_pdf.wasm", import.meta.url);
const textDecoder = new TextDecoder();
const textEncoder = new TextEncoder();

let pdfModulePromise = null;

function isResponse(value) {
  return typeof Response !== "undefined" && value instanceof Response;
}

function isBlob(value) {
  return typeof Blob !== "undefined" && value instanceof Blob;
}

function toBufferBytes(value, label) {
  if (value instanceof Uint8Array) {
    return value;
  }
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  if (value instanceof ArrayBuffer) {
    return new Uint8Array(value);
  }
  throw new TypeError(`${label} must be a Uint8Array, ArrayBuffer, or Blob`);
}

async function toPdfBytes(input) {
  if (isBlob(input)) {
    return new Uint8Array(await input.arrayBuffer());
  }
  return toBufferBytes(input, "PDF input");
}

async function compileResponse(response) {
  if (!response.ok) {
    throw new Error(`Failed to fetch boxselect_pdf.wasm: ${response.status} ${response.statusText}`.trim());
  }
  const contentType = response.headers.get("content-type") || "";
  if (typeof WebAssembly.compileStreaming === "function" && contentType.includes("application/wasm")) {
    return WebAssembly.compileStreaming(response);
  }
  return WebAssembly.compile(await response.arrayBuffer());
}

async function compileWasm(source) {
  const resolved = await source;
  if (resolved instanceof WebAssembly.Module) {
    return resolved;
  }
  if (isResponse(resolved)) {
    return compileResponse(resolved);
  }
  if (resolved instanceof Uint8Array || ArrayBuffer.isView(resolved) || resolved instanceof ArrayBuffer) {
    return WebAssembly.compile(toBufferBytes(resolved, "WASM source"));
  }
  if (isBlob(resolved)) {
    return WebAssembly.compile(await resolved.arrayBuffer());
  }

  let url;
  if (resolved instanceof URL) {
    url = resolved;
  } else if (typeof resolved === "string") {
    url = new URL(resolved, import.meta.url);
  } else {
    throw new TypeError("WASM source must be a URL, string, Response, bytes, or WebAssembly.Module");
  }

  if (url.protocol === "file:") {
    const fsPromises = "node:fs/promises";
    const { readFile } = await import(/* @vite-ignore */ fsPromises);
    return WebAssembly.compile(await readFile(url));
  }
  return compileResponse(await fetch(url));
}

/**
 * Load and compile the optional `boxselect_pdf.wasm` reader module.
 *
 * `open()` calls this automatically on first use.
 */
export function initPdf(source) {
  if (source !== undefined) {
    const promise = compileWasm(source).catch((error) => {
      if (pdfModulePromise === promise) {
        pdfModulePromise = null;
      }
      throw error;
    });
    pdfModulePromise = promise;
    return promise;
  }
  if (!pdfModulePromise) {
    const promise = compileWasm(DEFAULT_PDF_WASM_URL).catch((error) => {
      if (pdfModulePromise === promise) {
        pdfModulePromise = null;
      }
      throw error;
    });
    pdfModulePromise = promise;
  }
  return pdfModulePromise;
}

function assertOpenOptions(options) {
  if (options === undefined) {
    return { password: "", words: false };
  }
  if (options === null || typeof options !== "object" || Array.isArray(options)) {
    throw new TypeError("open() options must be a plain object");
  }
  const allowed = new Set(["password", "words"]);
  for (const key of Object.keys(options)) {
    if (!allowed.has(key)) {
      throw new TypeError(`Unknown open() option: ${key}`);
    }
  }
  const password = options.password === undefined ? "" : options.password;
  if (typeof password !== "string") {
    throw new TypeError("open() password option must be a string");
  }
  const words = options.words === undefined ? false : options.words;
  if (typeof words !== "boolean") {
    throw new TypeError("open() words option must be a boolean");
  }
  return { password, words };
}

function parseBox(box) {
  let x0;
  let top;
  let x1;
  let bottom;
  if (Array.isArray(box) || ArrayBuffer.isView(box)) {
    if (box.length !== 4) {
      throw new RangeError(`Expected bbox with 4 coordinates [x0, top, x1, bottom], got ${box.length}`);
    }
    [x0, top, x1, bottom] = box;
  } else if (box && typeof box === "object") {
    ({ x0, top, x1, bottom } = box);
  } else {
    throw new TypeError("Expected bbox as [x0, top, x1, bottom] or { x0, top, x1, bottom }");
  }
  const coords = [x0, top, x1, bottom];
  if (!coords.every((v) => typeof v === "number" && Number.isFinite(v))) {
    throw new RangeError("Bounding box coordinates must be finite numbers");
  }
  if (x1 <= x0 || bottom <= top) {
    throw new RangeError("Bounding box must have x1 > x0 and bottom > top");
  }
  return [x0, top, x1, bottom];
}

function assertDpi(dpi) {
  if (typeof dpi !== "number" || !Number.isFinite(dpi) || dpi <= 0) {
    throw new RangeError(`dpi must be a positive finite number, got ${dpi}`);
  }
  return dpi;
}

function unpack(packed) {
  const ptr = Number(packed >> 32n);
  const len = Number(packed & 0xffffffffn);
  return { ptr, len };
}

function readTaggedBytes(exports, packed) {
  const { ptr, len } = unpack(packed);
  if (len === 0) {
    throw new Error("Empty response from boxselect_pdf.wasm");
  }
  const view = new Uint8Array(exports.memory.buffer, ptr, len);
  const status = view[0];
  const payload = view.slice(1);
  if (status !== 0) {
    throw new Error(textDecoder.decode(payload));
  }
  return payload;
}

function decodeImagePayload(payload, doc) {
  if (payload.length < 8) {
    throw new Error("Truncated rendered image payload");
  }
  const view = new DataView(payload.buffer, payload.byteOffset, 8);
  const width = view.getUint32(0, true);
  const height = view.getUint32(4, true);
  const rgba = payload.slice(8);
  return new RenderedImage(width, height, rgba, doc);
}

/**
 * RGBA pixel buffer returned by `page.render()`, `page.renderArea()`, `region.render()`, and `match.render()`.
 */
export class RenderedImage {
  #doc;

  constructor(width, height, data, doc) {
    this.width = width;
    this.height = height;
    this.data = data;
    this.#doc = doc;
  }

  /**
   * Draw these RGBA pixels onto a browser `HTMLCanvasElement`.
   */
  toCanvas() {
    if (typeof document === "undefined" || typeof document.createElement !== "function") {
      throw new Error("toCanvas() requires a browser document");
    }
    const canvas = document.createElement("canvas");
    canvas.width = this.width;
    canvas.height = this.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      throw new Error("Could not acquire 2D canvas context");
    }
    const clamped = new Uint8ClampedArray(this.data.buffer, this.data.byteOffset, this.data.byteLength);
    ctx.putImageData(new ImageData(clamped, this.width, this.height), 0, 0);
    return canvas;
  }

  /**
   * Encode this image as PNG bytes (requires the parent `PdfDocument` to still be open).
   */
  png() {
    return this.#doc._encodePng(this.data, this.width, this.height);
  }
}

/**
 * Matched element on a PDF-backed page, adding `.page` and `.render(dpi)` to `Match`.
 */
export class PdfMatch {
  #inner;
  #page;

  constructor(inner, page) {
    this.#inner = inner;
    this.#page = page;
  }

  get page() { return this.#page; }
  get index() { return this.#inner.index; }
  get kind() { return this.#inner.kind; }
  get bbox() { return this.#inner.bbox; }
  get text() { return this.#inner.text; }
  get font() { return this.#inner.font; }
  get size() { return this.#inner.size; }
  get bold() { return this.#inner.bold; }
  get italic() { return this.#inner.italic; }
  get color() { return this.#inner.color; }
  get strokeColor() { return this.#inner.strokeColor; }
  get filled() { return this.#inner.filled; }
  get stroked() { return this.#inner.stroked; }
  get linewidth() { return this.#inner.linewidth; }
  get source() { return this.#inner.source; }
  get direction() { return this.#inner.direction; }
  get confidence() { return this.#inner.confidence; }
  get attrs() { return this.#inner.attrs; }
  get element() { return this.#inner.element; }

  directionRegion(direction, options) {
    return new PdfRegion(this.#inner.directionRegion(direction, options), this.#page);
  }

  below(options) { return new PdfRegion(this.#inner.below(options), this.#page); }
  above(options) { return new PdfRegion(this.#inner.above(options), this.#page); }
  left(options) { return new PdfRegion(this.#inner.left(options), this.#page); }
  right(options) { return new PdfRegion(this.#inner.right(options), this.#page); }

  render(dpi = 144) {
    const d = assertDpi(dpi);
    let [x0, top, x1, bottom] = this.bbox;
    if (this.kind === "line") {
      const lw = typeof this.linewidth === "number" && Number.isFinite(this.linewidth) && this.linewidth > 0
        ? this.linewidth
        : 0;
      const pad = Math.max(0.5 * lw, 0.5 * (72 / d));
      const w = x1 - x0;
      const h = bottom - top;
      if (w === 0 && h === 0) {
        x0 -= pad;
        top -= pad;
        x1 += pad;
        bottom += pad;
      } else if (h <= 1 && w > h) {
        top -= pad;
        bottom += pad;
      } else if (w <= 1 && h > w) {
        x0 -= pad;
        x1 += pad;
      } else {
        x0 -= pad;
        top -= pad;
        x1 += pad;
        bottom += pad;
      }
    }
    return this.#page.renderArea([x0, top, x1, bottom], d);
  }

  free() {
    this.#inner.free();
  }
}

/**
 * Directional region on a PDF-backed page, adding `.page` and `.render(dpi)` to `Region`.
 */
export class PdfRegion {
  #inner;
  #page;

  constructor(inner, page) {
    this.#inner = inner;
    this.#page = page;
  }

  get page() { return this.#page; }
  get bbox() { return this.#inner.bbox; }
  get sourceIdx() { return this.#inner.sourceIdx; }
  get endpointIdx() { return this.#inner.endpointIdx; }

  expand(top = 0, bottom = 0, left = 0, right = 0) {
    return new PdfRegion(this.#inner.expand(top, bottom, left, right), this.#page);
  }

  selectIndices(query, overlap) {
    return this.#inner.selectIndices(query, overlap);
  }

  find(query, overlap) {
    const hit = this.#inner.find(query, overlap);
    return hit ? new PdfMatch(hit, this.#page) : undefined;
  }

  findAll(query, overlap) {
    return this.#inner.findAll(query, overlap).map((hit) => new PdfMatch(hit, this.#page));
  }

  directionFromIndex(direction, sourceIdx, options, overlap) {
    const reg = this.#inner.directionFromIndex(direction, sourceIdx, options, overlap);
    return reg ? new PdfRegion(reg, this.#page) : undefined;
  }

  render(dpi = 144) {
    return this.#page.renderArea(this.bbox, dpi);
  }

  free() {
    this.#inner.free();
  }
}

/**
 * PDF-backed `boxselect` page holding selector elements (joined phrases + rects + lines),
 * single unjoined `words` (for table finders such as `madder`), `lines`, `rects`, `bbox`,
 * and pixel rendering (`render`, `renderArea`).
 */
export class PdfPage {
  #core;
  #doc;
  #index;
  #bbox;
  #words;
  #lines;
  #rects;

  constructor(corePage, doc, index, raw) {
    this.#core = corePage;
    this.#doc = doc;
    this.#index = index;
    this.#bbox = Object.freeze([...raw.bbox]);
    this.#words = raw.words;
    this.#lines = raw.lines;
    this.#rects = raw.rects;
  }

  get width() { return this.#core.width; }
  get height() { return this.#core.height; }
  get length() { return this.#core.length; }
  get bbox() { return this.#bbox; }
  get words() { return this.#words; }
  get lines() { return this.#lines; }
  get rects() { return this.#rects; }

  selectIndices(query) {
    return this.#core.selectIndices(query);
  }

  selectIn(bbox, query, overlap) {
    return this.#core.selectIn(bbox, query, overlap);
  }

  find(query) {
    const hit = this.#core.find(query);
    return hit ? new PdfMatch(hit, this) : undefined;
  }

  findAll(query) {
    return this.#core.findAll(query).map((hit) => new PdfMatch(hit, this));
  }

  directionFromIndex(direction, sourceIdx, options) {
    const reg = this.#core.directionFromIndex(direction, sourceIdx, options);
    return reg ? new PdfRegion(reg, this) : undefined;
  }

  render(dpi = 144) {
    return this.#doc._renderPage(this.#index, dpi);
  }

  renderArea(bbox, dpi = 144) {
    return this.#doc._renderArea(this.#index, bbox, dpi);
  }

  free() {
    this.#core.free();
  }
}

/**
 * Open PDF document backed by an isolated `boxselect_pdf.wasm` instance.
 */
export class PdfDocument {
  #exports;
  #pageCount;
  #singleWords;
  #closed = false;

  constructor(exports, pageCount, singleWords = false) {
    this.#exports = exports;
    this.#pageCount = pageCount;
    this.#singleWords = Boolean(singleWords);
  }

  #assertOpen() {
    if (this.#closed || !this.#exports) {
      throw new Error("PDF document has been closed");
    }
  }

  #validateIndex(index) {
    if (typeof index !== "number" || !Number.isInteger(index)) {
      throw new RangeError(`Page index must be an integer, got ${index}`);
    }
    if (index < 0 || index >= this.#pageCount) {
      throw new RangeError(`no page ${index}: the PDF has ${this.#pageCount} pages`);
    }
  }

  get pageCount() {
    this.#assertOpen();
    return this.#pageCount;
  }

  page(index) {
    this.#assertOpen();
    this.#validateIndex(index);
    const bytes = readTaggedBytes(
      this.#exports,
      this.#exports.read_page_json(index, this.#singleWords ? 1 : 0)
    );
    const raw = JSON.parse(textDecoder.decode(bytes));
    const corePage = CorePage.fromElements(raw.elements, raw.width, raw.height);
    return new PdfPage(corePage, this, index, raw);
  }

  _renderPage(index, dpi = 144) {
    this.#assertOpen();
    this.#validateIndex(index);
    const d = assertDpi(dpi);
    const payload = readTaggedBytes(this.#exports, this.#exports.render_page(index, d));
    return decodeImagePayload(payload, this);
  }

  _renderArea(index, bbox, dpi = 144) {
    this.#assertOpen();
    this.#validateIndex(index);
    const [x0, top, x1, bottom] = parseBox(bbox);
    const d = assertDpi(dpi);
    const payload = readTaggedBytes(
      this.#exports,
      this.#exports.render_area(index, x0, top, x1, bottom, d)
    );
    return decodeImagePayload(payload, this);
  }

  _encodePng(rgba, width, height) {
    this.#assertOpen();
    const exports = this.#exports;
    const ptr = exports.alloc(rgba.length);
    try {
      new Uint8Array(exports.memory.buffer, ptr, rgba.length).set(rgba);
      return readTaggedBytes(exports, exports.encode_png(ptr, rgba.length, width, height));
    } finally {
      exports.dealloc(ptr, rgba.length);
    }
  }

  close() {
    this.#closed = true;
    this.#exports = null;
  }

  free() {
    this.close();
  }
}

/**
 * Open a PDF in JavaScript/WebAssembly using the lazy-loaded `boxselect_pdf.wasm` reader.
 */
export async function open(input, options) {
  const { password, words } = assertOpenOptions(options);
  const [pdfBytes, , pdfModule] = await Promise.all([
    toPdfBytes(input),
    initCore(),
    initPdf(),
  ]);
  const instance = await WebAssembly.instantiate(pdfModule, {});
  const exports = instance.exports;
  const pwBytes = textEncoder.encode(password);

  const pdfPtr = pdfBytes.length > 0 ? exports.alloc(pdfBytes.length) : 0;
  const pwPtr = pwBytes.length > 0 ? exports.alloc(pwBytes.length) : 0;
  try {
    if (pdfBytes.length > 0) {
      new Uint8Array(exports.memory.buffer, pdfPtr, pdfBytes.length).set(pdfBytes);
    }
    if (pwBytes.length > 0) {
      new Uint8Array(exports.memory.buffer, pwPtr, pwBytes.length).set(pwBytes);
    }
    const count = exports.open_pdf(pdfPtr, pdfBytes.length, pwPtr, pwBytes.length);
    if (count < 0) {
      const { ptr, len } = unpack(exports.last_error());
      const msg = len > 0
        ? textDecoder.decode(new Uint8Array(exports.memory.buffer, ptr, len))
        : "Failed to open PDF";
      throw new Error(msg);
    }
    return new PdfDocument(exports, count, words);
  } finally {
    if (pdfPtr) exports.dealloc(pdfPtr, pdfBytes.length);
    if (pwPtr) exports.dealloc(pwPtr, pwBytes.length);
  }
}
