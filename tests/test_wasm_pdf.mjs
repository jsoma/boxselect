// Tests the published `--target web` npm package (dist/npm/boxselect.js):
// 1. Core selector engine works WITHOUT `pdf.js` or `boxselect_pdf.wasm` present (true lazy loading).
// 2. `open(pdfBytes)` lazily loads `boxselect_pdf.wasm`, runs selector queries, preserves single words,
//    renders full page / area / match / region to RGBA and PNG, validates options, and isolates open docs.

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const rootDir = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..");
const distDir = process.env.BOXSELECT_NPM_DIR || path.join(rootDir, "dist", "npm");
const samplePdfPath = path.join(rootDir, "demo", "samples", "tenement-inspection.pdf");
const lockedPdfPath = path.join(rootDir, "tests", "fixtures", "locked.pdf");
const linesPdfPath = path.join(rootDir, "tests", "fixtures", "lines.pdf");

// 1. Verify core works in complete isolation when `pdf.js` and `boxselect_pdf.wasm` do NOT exist.
const coreOnlyDir = fs.mkdtempSync(path.join(os.tmpdir(), "boxselect-core-only-"));
try {
  for (const name of ["boxselect.js", "boxselect_core.js", "boxselect_bg.wasm"]) {
    fs.copyFileSync(path.join(distDir, name), path.join(coreOnlyDir, name));
  }
  const coreMod = await import(pathToFileURL(path.join(coreOnlyDir, "boxselect.js")).href);
  await coreMod.default();
  const page = coreMod.Page.fromElements(
    [{ kind: "text", bbox: [0, 0, 40, 12], text: "Core only", color: "red" }],
    100,
    50
  );
  assert.equal(page.find('text[color~=red]:contains("Core")').text, "Core only");
  page.free();
} finally {
  fs.rmSync(coreOnlyDir, { recursive: true, force: true });
}

// 2. Test full `open()` flow from `dist/npm/boxselect.js`.
const boxselect = await import(pathToFileURL(path.join(distDir, "boxselect.js")).href);
const pdfBytes = fs.readFileSync(samplePdfPath);

// Unknown option rejected
await assert.rejects(() => boxselect.open(pdfBytes, { bogus: true }), TypeError);
// Invalid PDF bytes rejected
await assert.rejects(() => boxselect.open(new Uint8Array([1, 2, 3, 4])), /PDF/i);

// Password-protected PDF: missing password, wrong password, right password
const lockedBytes = fs.readFileSync(lockedPdfPath);
await assert.rejects(() => boxselect.open(lockedBytes), /password/i);
await assert.rejects(() => boxselect.open(lockedBytes, { password: "wrong" }), /password/i);
const lockedDoc = await boxselect.open(lockedBytes, { password: "thyme" });
const lockedPage = lockedDoc.page(0);
assert.equal(lockedPage.find("text").text, "Secret Plant");
lockedPage.free();
lockedDoc.close();

// Horizontal and vertical line matches render with stroke padding (at least 1 px) while bbox stays unchanged
const linesDoc = await boxselect.open(fs.readFileSync(linesPdfPath));
const linesPage = linesDoc.page(0);
const hLines = linesPage.findAll("line[horizontal]");
const vLines = linesPage.findAll("line[vertical]");
assert.equal(hLines.length, 2);
assert.equal(vLines.length, 2);
const PNG_MAGIC_EARLY = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
for (const m of hLines) {
  assert.equal(m.bbox[1], m.bbox[3]);
  const img = m.render(144);
  assert.equal(img.width, 320);
  assert.equal(img.height, m.linewidth > 1 ? 4 : 1);
  let hasInk = false;
  for (let i = 0; i < img.data.length; i += 4) {
    if (img.data[i] < 250 || img.data[i + 1] < 250 || img.data[i + 2] < 250) {
      hasInk = true;
      break;
    }
  }
  assert.ok(hasInk, "expected rendered horizontal line to contain ink pixels");
  assert.deepEqual(Array.from(img.png().slice(0, 8)), PNG_MAGIC_EARLY);
  m.free();
}
for (const m of vLines) {
  assert.equal(m.bbox[0], m.bbox[2]);
  const img = m.render(144);
  assert.equal(img.height, 240);
  assert.equal(img.width, m.linewidth > 1 ? 4 : 1);
  let hasInk = false;
  for (let i = 0; i < img.data.length; i += 4) {
    if (img.data[i] < 250 || img.data[i + 1] < 250 || img.data[i + 2] < 250) {
      hasInk = true;
      break;
    }
  }
  assert.ok(hasInk, "expected rendered vertical line to contain ink pixels");
  assert.deepEqual(Array.from(img.png().slice(0, 8)), PNG_MAGIC_EARLY);
  m.free();
}
linesPage.free();
linesDoc.close();

const doc = await boxselect.open(pdfBytes);
assert.equal(doc.pageCount, 1);
assert.throws(() => doc.page(1), RangeError);
assert.throws(() => doc.page(-1), RangeError);

const page = doc.page(0);
assert.ok(page.width > 500 && page.height > 700);
assert.equal(page.bbox.length, 4);

// README queries on joined phrases
const idMatch = page.find('text[color~=red]:starts-with("INS-")');
assert.ok(idMatch);
assert.equal(idMatch.text, "INS-J4C0BR115");
assert.equal(idMatch.page, page);

const ocrMatch = page.find('text:ocr("New Y0rk, N.Y.")');
assert.ok(ocrMatch);
assert.equal(ocrMatch.text, "New York, N.Y.");

const label = page.find('text:contains("Violation Count:")');
assert.ok(label);
const rightRegion = label.right({ until: "text" });
assert.equal(rightRegion.page, page);
const countMatch = rightRegion.find("text");
assert.ok(countMatch);
assert.equal(countMatch.text, "6");

// Single unjoined words preserved on `page.words` (for table finders such as madder)
const wordTexts = page.words.map((w) => w.text);
assert.ok(wordTexts.includes("Violation"));
assert.ok(wordTexts.includes("Count:"));
assert.ok(page.words.length > page.findAll("text").length);
assert.ok(Array.isArray(page.lines) && Array.isArray(page.rects));

// Render full page, area, match, and region to RGBA + PNG
const PNG_MAGIC = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const fullImg = page.render(72);
assert.equal(fullImg.width, Math.round(page.width));
assert.equal(fullImg.height, Math.round(page.height));
assert.equal(fullImg.data.length, fullImg.width * fullImg.height * 4);
const fullPng = fullImg.png();
assert.deepEqual(Array.from(fullPng.slice(0, 8)), PNG_MAGIC);

const areaImg = page.renderArea([10, 20, 110, 70], 72);
assert.equal(areaImg.width, 100);
assert.equal(areaImg.height, 50);
assert.deepEqual(Array.from(areaImg.png().slice(0, 8)), PNG_MAGIC);

const matchPng = idMatch.render(72).png();
assert.deepEqual(Array.from(matchPng.slice(0, 8)), PNG_MAGIC);

const regionPng = rightRegion.render(72).png();
assert.deepEqual(Array.from(regionPng.slice(0, 8)), PNG_MAGIC);

// Two simultaneously open documents remain isolated when one is closed
const doc2 = await boxselect.open(pdfBytes, { words: true });
doc.close();
assert.throws(() => doc.page(0), /closed/i);
const page2 = doc2.page(0);
assert.equal(page2.find('text[color~=red]:starts-with("INS-")').text, "INS-J4C0BR115");
const wordsMatches = page2.findAll("text").map((m) => m.text);
assert.equal(wordsMatches.length, page2.words.length);
assert.ok(wordsMatches.includes("Violation"));
assert.ok(wordsMatches.includes("Count:"));
assert.ok(!wordsMatches.includes("Violation Count:"));

idMatch.free();
ocrMatch.free();
label.free();
rightRegion.free();
countMatch.free();
page.free();
page2.free();
doc2.close();

// Check file sizes so we verify core stays small and PDF reader is separate
const coreSize = fs.statSync(path.join(distDir, "boxselect_bg.wasm")).size;
const pdfSize = fs.statSync(path.join(distDir, "boxselect_pdf.wasm")).size;
console.log(
  `JS/WASM PDF open OK: core=${(coreSize / 1024).toFixed(0)}KB, pdf=${(pdfSize / 1024).toFixed(0)}KB, words=${wordTexts.length}`
);
