import coreInit from "./boxselect_core.js";
export * from "./boxselect_core.js";

const DEFAULT_CORE_WASM_URL = new URL("./boxselect_bg.wasm", import.meta.url);

let coreInitPromise = null;

async function resolveCoreSource(source) {
  if (source !== undefined) {
    return source;
  }
  if (DEFAULT_CORE_WASM_URL.protocol === "file:") {
    const fsPromises = "node:fs/promises";
    const { readFile } = await import(/* @vite-ignore */ fsPromises);
    return readFile(DEFAULT_CORE_WASM_URL);
  }
  return DEFAULT_CORE_WASM_URL;
}

function wrapCoreInitArg(src) {
  if (src === undefined) {
    return undefined;
  }
  if (src !== null && typeof src === "object" && Object.getPrototypeOf(src) === Object.prototype) {
    return src;
  }
  return { module_or_path: src };
}

/**
 * Initialize the core `boxselect` WebAssembly module (`boxselect_bg.wasm`).
 *
 * Does NOT download or compile the PDF reader (`boxselect_pdf.wasm`).
 */
export default function init(source) {
  if (source !== undefined) {
    const promise = Promise.resolve(source)
      .then((src) => coreInit(wrapCoreInitArg(src)))
      .catch((error) => {
        if (coreInitPromise === promise) {
          coreInitPromise = null;
        }
        throw error;
      });
    coreInitPromise = promise;
    return promise;
  }
  if (!coreInitPromise) {
    const promise = resolveCoreSource(undefined)
      .then((src) => coreInit(wrapCoreInitArg(src)))
      .catch((error) => {
        if (coreInitPromise === promise) {
          coreInitPromise = null;
        }
        throw error;
      });
    coreInitPromise = promise;
  }
  return coreInitPromise;
}

/**
 * Preload the optional PDF reader WebAssembly module (`boxselect_pdf.wasm`).
 *
 * `open()` calls this automatically on first use.
 */
export async function initPdf(source) {
  const pdfMod = await import("./pdf.js");
  return pdfMod.initPdf(source);
}

/**
 * Open a PDF directly in JavaScript/WebAssembly.
 *
 * Lazily loads `pdf.js` and `boxselect_pdf.wasm` on first call so users who
 * bring their own element boxes never download the PDF reader.
 */
export async function open(input, options) {
  const pdfMod = await import("./pdf.js");
  return pdfMod.open(input, options);
}
