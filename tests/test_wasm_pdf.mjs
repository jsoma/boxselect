// Tests the single-file `--target web` npm package (dist/npm/boxselect.js + boxselect_bg.wasm):
// `open(pdfBytes, options?)`, selector queries, `words: true` vs single `page.words`,
// password protection, horizontal/vertical line match rendering, and full/area/match/region rendering.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const rootDir = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..");
const distDir = process.env.BOXSELECT_NPM_DIR || path.join(rootDir, "dist", "npm");
const samplePdfPath = path.join(rootDir, "demo", "samples", "tenement-inspection.pdf");
const lockedPdfPath = path.join(rootDir, "tests", "fixtures", "locked.pdf");
const linesPdfPath = path.join(rootDir, "tests", "fixtures", "lines.pdf");
const linksPicturesPdfPath = path.join(rootDir, "tests", "fixtures", "links_pictures.pdf");

const boxselect = await import(pathToFileURL(path.join(distDir, "boxselect.js")).href);
boxselect.initSync({ module: fs.readFileSync(path.join(distDir, "boxselect_bg.wasm")) });

const PNG_MAGIC = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

// Element-only page keeps `words === undefined` and accepts camelCase strokeColor/fillColor
const plainPage = boxselect.Page.fromElements(
  [
    {
      kind: "text",
      bbox: [0, 0, 40, 12],
      text: "Core only",
      color: "red",
      background_diff: 21.5,
      bold_spans: [[0, 1]],
    },
    {
      kind: "line",
      bbox: [0, 20, 80, 20],
      stroked: true,
      stroke_color: null,
      strokeColor: "#ff0000",
      linewidth: 1,
    },
    {
      kind: "rect",
      bbox: [0, 30, 40, 45],
      filled: true,
      fill_color: null,
      fillColor: "#0000ff",
    },
  ],
  100,
  50
);
const coreHit = plainPage.find('text[color~=red][background_diff>15]:contains("Core")');
assert.equal(coreHit.text, "Core only");
const coreBand = coreHit.below();
const coreExpanded = coreBand.expand({ top: 2, bottom: 3 });
assert.equal(coreExpanded.bbox[1], 10);
assert.equal(coreExpanded.bbox[3], 53);
coreExpanded.free();
coreBand.free();
coreHit.free();
assert.equal(plainPage.find("line[stroke_color~=red]").stroked, true);
assert.equal(plainPage.find("rect[color~=blue]").filled, true);
assert.equal(plainPage.words, undefined);
assert.equal(plainPage.links, undefined);
assert.equal(plainPage.pictures, undefined);
plainPage.free();

const pdfBytes = fs.readFileSync(samplePdfPath);

// Unknown option rejected
assert.throws(
  () => boxselect.open(pdfBytes, { bogus: true }),
  (err) => err instanceof Error && err.code === "invalid_argument"
);
// Invalid PDF bytes rejected
assert.throws(
  () => boxselect.open(new Uint8Array([1, 2, 3, 4])),
  (err) => err instanceof Error && err.code === "pdf_error"
);

// Password-protected PDF: missing password, wrong password, right password
const lockedBytes = fs.readFileSync(lockedPdfPath);
assert.throws(() => boxselect.open(lockedBytes), /password/i);
assert.throws(() => boxselect.open(lockedBytes, { password: "wrong" }), /password/i);
const lockedDoc = boxselect.open(lockedBytes, { password: "thyme" });
const lockedPage = lockedDoc.page(0);
assert.equal(lockedPage.find("text").text, "Secret Plant");
lockedPage.free();
lockedDoc.free();

// Horizontal and vertical line matches render with stroke padding (at least 1 px) while bbox stays unchanged
const linesDoc = boxselect.open(fs.readFileSync(linesPdfPath));
const linesPage = linesDoc.page(0);
const hLines = linesPage.findAll("line[horizontal]");
const vLines = linesPage.findAll("line[vertical]");
assert.equal(hLines.length, 2);
assert.equal(vLines.length, 2);
for (const m of hLines) {
  assert.equal(m.bbox[1], m.bbox[3]);
  const img = m.render(144);
  assert.equal(img.width, 320);
  assert.equal(img.height, m.linewidth > 1 ? 4 : 1);
  const data = img.data;
  let hasInk = false;
  for (let i = 0; i < data.length; i += 4) {
    if (data[i] < 250 || data[i + 1] < 250 || data[i + 2] < 250) {
      hasInk = true;
      break;
    }
  }
  assert.ok(hasInk, "expected rendered horizontal line to contain ink pixels");
  assert.deepEqual(Array.from(img.png().slice(0, 8)), PNG_MAGIC);
  img.free();
  m.free();
}
for (const m of vLines) {
  assert.equal(m.bbox[0], m.bbox[2]);
  const img = m.render(144);
  assert.equal(img.height, 240);
  assert.equal(img.width, m.linewidth > 1 ? 4 : 1);
  const data = img.data;
  let hasInk = false;
  for (let i = 0; i < data.length; i += 4) {
    if (data[i] < 250 || data[i + 1] < 250 || data[i + 2] < 250) {
      hasInk = true;
      break;
    }
  }
  assert.ok(hasInk, "expected rendered vertical line to contain ink pixels");
  assert.deepEqual(Array.from(img.png().slice(0, 8)), PNG_MAGIC);
  img.free();
  m.free();
}
linesPage.free();
linesDoc.free();

// Links and pictures on PDF pages + image/link selectors
const lpDoc = boxselect.open(fs.readFileSync(linksPicturesPdfPath));
const lpPage = lpDoc.page(0);
assert.equal(lpPage.pictures.length, 1);
assert.ok(Math.abs(lpPage.pictures[0].x0 - 20) < 1 && Math.abs(lpPage.pictures[0].top - 60) < 1);
assert.equal(lpPage.links.length, 1);
assert.equal(lpPage.links[0].url, "https://example.com/herbs");

const imgHit = lpPage.find("image");
assert.ok(imgHit);
const imgCrop = imgHit.render(72);
assert.ok(imgCrop.width >= 78 && imgCrop.height >= 58);
assert.deepEqual(Array.from(imgCrop.png().slice(0, 8)), PNG_MAGIC);
imgCrop.free();
imgHit.free();

const linkHit = lpPage.find('link[url*="example.com"]');
assert.ok(linkHit);
const linkUrl = linkHit.attrs instanceof Map ? linkHit.attrs.get("url") : linkHit.attrs.url;
assert.equal(linkUrl, "https://example.com/herbs");
linkHit.free();
const linkWithText = lpPage.find('link:has(> text:contains("Herb"))');
assert.ok(linkWithText);
linkWithText.free();
lpPage.free();
lpDoc.free();

// Sample PDF queries, single words, rendering, and doc lifecycle
const doc = boxselect.open(pdfBytes);
assert.equal(doc.pageCount, 1);
assert.throws(() => doc.page(1), (err) => err instanceof Error && err.code === "index_out_of_range");
assert.throws(() => doc.page(-1), (err) => err instanceof Error && err.code === "index_out_of_range");

const page = doc.page(0);
assert.ok(page.width > 500 && page.height > 700);
assert.equal(page.bbox.length, 4);

const idMatch = page.find('text[color~=red]:starts-with("INS-")');
assert.ok(idMatch);
assert.equal(idMatch.text, "INS-J4C0BR115");

const ocrMatch = page.find('text:ocr("New Y0rk, N.Y.")');
assert.ok(ocrMatch);
assert.equal(ocrMatch.text, "New York, N.Y.");

const label = page.find('text:contains("Violation Count:")');
assert.ok(label);
const rightRegion = label.right({ until: "text" });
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
const fullImg = page.render(72);
assert.equal(fullImg.width, Math.round(page.width));
assert.equal(fullImg.height, Math.round(page.height));
assert.equal(fullImg.data.length, fullImg.width * fullImg.height * 4);
assert.deepEqual(Array.from(fullImg.png().slice(0, 8)), PNG_MAGIC);

const areaImg = page.renderArea([10, 20, 110, 70], 72);
assert.equal(areaImg.width, 100);
assert.equal(areaImg.height, 50);
assert.deepEqual(Array.from(areaImg.png().slice(0, 8)), PNG_MAGIC);
areaImg.free();

// Float64Array bboxes returned by boxselect work directly in both `renderArea` and `selectIn` (#29217)
assert.ok(idMatch.bbox instanceof Float64Array);
assert.ok(rightRegion.bbox instanceof Float64Array);
assert.ok(page.bbox instanceof Float64Array);

const hitAreaImg = page.renderArea(idMatch.bbox, 72);
assert.ok(hitAreaImg.width > 0 && hitAreaImg.height > 0);
assert.deepEqual(Array.from(hitAreaImg.png().slice(0, 8)), PNG_MAGIC);
hitAreaImg.free();

const regAreaImg = page.renderArea(rightRegion.bbox, 72);
assert.ok(regAreaImg.width > 0 && regAreaImg.height > 0);
regAreaImg.free();

const pageAreaImg = page.renderArea(page.bbox, 72);
assert.equal(pageAreaImg.width, fullImg.width);
assert.equal(pageAreaImg.height, fullImg.height);
pageAreaImg.free();

const inHits = Array.from(page.selectIn(rightRegion.bbox, "text"));
assert.ok(inHits.includes(countMatch.index));

// Float64Array bboxes also work in ElementInput.bbox across Page.fromElements, selectIndices, CompiledSelector (#29219)
const elemInput = { kind: "text", text: idMatch.text, bbox: idMatch.bbox };
const rebuiltPage = boxselect.Page.fromElements([elemInput], page.width, page.height);
assert.equal(rebuiltPage.find("text").text, idMatch.text);
assert.ok(elemInput.bbox instanceof Float64Array, "caller element must not be mutated");
rebuiltPage.free();
assert.deepEqual(Array.from(boxselect.selectIndices([elemInput], "text")), [0]);
const cs = new boxselect.CompiledSelector("text");
assert.deepEqual(Array.from(cs.selectIndices([elemInput])), [0]);
cs.free();

for (const bad of [
  new Float64Array([0, 0, 10]),
  new Float64Array([0, 0, 10, 10, 20]),
  new Float64Array([20, 0, 10, 10]),
  new Float64Array([Number.NaN, 0, 10, 10]),
]) {
  assert.throws(() => page.renderArea(bad, 72), (e) => e instanceof Error && e.code === "invalid_bbox");
  assert.throws(() => page.selectIn(bad, "text"), (e) => e instanceof Error && e.code === "invalid_bbox");
  assert.throws(
    () => boxselect.Page.fromElements([{ kind: "text", text: "x", bbox: bad }]),
    (e) => e instanceof Error && e.code === "invalid_bbox"
  );
  assert.throws(
    () => boxselect.selectIndices([{ kind: "text", text: "x", bbox: bad }], "text"),
    (e) => e instanceof Error && e.code === "invalid_bbox"
  );
}

const matchImg = idMatch.render(72);
assert.deepEqual(Array.from(matchImg.png().slice(0, 8)), PNG_MAGIC);
matchImg.free();

const regionImg = rightRegion.render(72);
assert.deepEqual(Array.from(regionImg.png().slice(0, 8)), PNG_MAGIC);
regionImg.free();

// Two simultaneously open documents; `words: true` exposes single words as `text` elements
const doc2 = boxselect.open(pdfBytes, { words: true });
doc.close();
assert.throws(() => doc.page(0), /closed/i);
// Previously rendered image can still encode PNG after doc.close()
assert.deepEqual(Array.from(fullImg.png().slice(0, 8)), PNG_MAGIC);
fullImg.free();

const page2 = doc2.page(0);
assert.equal(page2.find('text[color~=red]:starts-with("INS-")').text, "INS-J4C0BR115");
const wordsMatches = page2.findAll("text").map((m) => {
  const t = m.text;
  m.free();
  return t;
});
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
doc.free();
page2.free();
doc2.free();

const wasmSize = fs.statSync(path.join(distDir, "boxselect_bg.wasm")).size;
console.log(
  `JS/WASM unified PDF open OK: boxselect_bg.wasm=${(wasmSize / 1024).toFixed(0)}KB, words=${wordTexts.length}`
);
