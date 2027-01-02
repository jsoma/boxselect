// Runs every compliance/*.json case AND JS boundary/error/perf assertions through
// the compiled Node WASM bundle built by wasm-pack (--target nodejs).

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const wasmPkgDir = process.env.BOXSELECT_WASM_NODE_PKG || "/tmp/boxselect-wasm-node";
const boxselect = require(path.join(wasmPkgDir, "boxselect_wasm.js"));

const complianceDir = path.resolve(path.dirname(new URL(import.meta.url).pathname), "../compliance");
const files = fs.readdirSync(complianceDir).filter((f) => f.endsWith(".json")).sort();

let totalCases = 0;
for (const file of files) {
  const suite = JSON.parse(fs.readFileSync(path.join(complianceDir, file), "utf8"));
  for (const c of suite.cases) {
    totalCases += 1;
    const elems = c.elements.map((el) => {
      const copy = { ...el };
      if (c.normalized_page) {
        const [pw, ph] = c.normalized_page;
        const [x0, t, x1, b] = copy.bbox;
        copy.bbox = [x0 * pw, t * ph, x1 * pw, b * ph];
      }
      return copy;
    });

    if (c.expected_error) {
      let threw = null;
      try {
        boxselect.selectIndices(elems, c.query);
      } catch (e) {
        threw = e;
      }
      assert.ok(threw instanceof Error, `${suite.suite}::${c.name}: expected JS Error instance, got ${typeof threw}`);
      assert.equal(threw.code, c.expected_error, `${suite.suite}::${c.name}: error code mismatch (${threw.message})`);
      continue;
    }

    if (c.expected_referenced_fields) {
      const gotFields = boxselect.referencedFields(c.query);
      assert.deepEqual(gotFields, c.expected_referenced_fields, `${suite.suite}::${c.name}: referencedFields`);
    }

    if (c.expected_indices) {
      const got = Array.from(boxselect.selectIndices(elems, c.query));
      assert.deepEqual(got, c.expected_indices, `${suite.suite}::${c.name}: indices for ${c.query}`);
    }
  }
}

// 1. JS Element boundary checks (Spruce #27109 blocker 1 + #27133 pure unit RGB)
const jsBoundaryElems = [
  { kind: "word", bbox: [0, 0, 20, 10], text: "Alpha", color: "#f00", attrs: { note: null, tag: "ok" } },
  { kind: "table", bbox: { x0: 0, top: 0, x1: 100, bottom: 50 }, color: [1, 1, 1] },
  { kind: "text", bbox: [30, 20, 80, 30], text: "Cmyk", color: [0, 0, 0, 1] },
  { kind: "text", bbox: [30, 35, 80, 45], text: "UnitRed", color: [1, 0, 0] },
];
const page = boxselect.Page.fromElements(jsBoundaryElems, 200, 100);
assert.equal(page.width, 200);
assert.equal(page.height, 100);
assert.equal(page.length, 4);
assert.deepEqual(Array.from(page.selectIndices('text[color~="red"][tag="ok"]')), [0]);
assert.deepEqual(Array.from(page.selectIndices('text[color~=red]')), [0, 3]);
assert.deepEqual(Array.from(page.selectIndices('table[color~=white]')), [1]);
assert.deepEqual(Array.from(page.selectIndices('table > text[color~="black"]')), [2]);

// Shared madder + boxselect canonical fields (#27279, Hazel #27291, Moss #27268)
const sharedPage = boxselect.Page.fromElements([
  { kind: "rect", bbox: [0, 0, 20, 20], filled: true, fill_color: "red", stroked: true, stroke_color: "blue" },
  { kind: "rect", bbox: [30, 0, 50, 20], filled: false, stroked: true },
  { kind: "rect", bbox: [60, 0, 80, 20], filled: false, stroked: false },
  { kind: "line", bbox: [0, 40, 100, 40], stroked: true, stroke_color: "black", source: "curve" },
]);
assert.deepEqual(
  Array.from(sharedPage.selectIndices('rect[filled=true][fill_color~=red][stroked=true][stroke_color~=blue]')),
  [0]
);
assert.deepEqual(Array.from(sharedPage.selectIndices('rect[color~=red]')), [0]);
assert.deepEqual(Array.from(sharedPage.selectIndices('rect[stroked=true][!stroke_color]')), [1]);
assert.deepEqual(Array.from(sharedPage.selectIndices('line[source=curve]')), [3]);
sharedPage.free();

// Inverted / NaN bbox must throw structured JS Error with code "invalid_bbox" (#27438)
assert.throws(
  () => boxselect.Page.fromElements([{ kind: "text", bbox: [20, 0, 10, 10] }]),
  (err) => err instanceof Error && err.code === "invalid_bbox"
);

// Unknown camelCase/snake_case option in Band options must throw (#27109)
const firstText = page.find("text");
assert.ok(firstText);
assert.throws(
  () => firstText.below({ includesource: true }),
  (err) => err instanceof Error && err.code === "invalid_argument"
);

// Find-then-move API + optional Band.expand arguments (top, bottom) default omitted left/right to 0
const alpha = page.find('text:contains("Alpha")');
assert.ok(alpha);
assert.equal(alpha.index, 0);
assert.equal(alpha.text, "Alpha");
const band = alpha.below();
assert.ok(band);
const expanded = band.expand({ top: 2, bottom: 2 });
assert.equal(expanded.bbox[1], 8);
assert.equal(page.find('text:contains("Nonexistent")'), undefined);

// findAll keeps each match's exact index (two-row Count 6 / Count 9, #27696)
const rowsPage = boxselect.Page.fromElements(
  [
    { kind: "text", bbox: [10, 10, 50, 20], text: "Count" },
    { kind: "text", bbox: [60, 10, 75, 20], text: "6" },
    { kind: "text", bbox: [10, 30, 50, 40], text: "Count" },
    { kind: "text", bbox: [60, 30, 75, 40], text: "9" },
  ],
  200,
  100
);
const counts = rowsPage.findAll('text:contains("Count")');
assert.equal(counts.length, 2);
assert.equal(counts[0].right({ until: "text" }).find("text").text, "6");
assert.equal(counts[1].right({ until: "text" }).find("text").text, "9");

// Nested band findAll must use O(1) shared scope (not O(N^2) HashSet cloning, #27703 finding 1)
const nestedElems = [
  { kind: "text", bbox: [0, 0, 100, 10], text: "Header" },
  { kind: "text", bbox: [0, 12, 100, 22], text: "Subheader" },
];
for (let i = 0; i < 1000; i++) {
  const y = 24 + i * 12;
  nestedElems.push({ kind: "text", bbox: [0, y, 100, y + 10], text: `row_${i}` });
}
const nestedPage = boxselect.Page.fromElements(nestedElems, 200, 13000);
const innerBand = nestedPage.find("text").below().find("text").below();
const heapBefore = process.memoryUsage().rss;
const nestedMatches = innerBand.findAll("text");
const heapAfter = process.memoryUsage().rss;
assert.equal(nestedMatches.length, 1000);
assert.equal(nestedMatches[999].text, "row_999");
assert.ok(
  heapAfter - heapBefore < 4 * 1024 * 1024,
  `Expected linear memory growth on 1000 nested band matches, got ${heapAfter - heapBefore} bytes`
);
for (const m of nestedMatches) m.free();
innerBand.free();
nestedPage.free();

// 1b. npm type contract parity (#27517 finding 3):
// - inferStyleFromFont returns boolean | null (never undefined)
const opaqueStyle = boxselect.inferStyleFromFont("ABCDEE+F1");
assert.strictEqual(opaqueStyle.bold, null);
assert.strictEqual(opaqueStyle.italic, null);
const boldStyle = boxselect.inferStyleFromFont("Helvetica-Bold");
assert.strictEqual(boldStyle.bold, true);
assert.strictEqual(boldStyle.italic, false);
// - attrs: null is accepted per ElementInput
const nullAttrsPage = boxselect.Page.fromElements([
  { kind: "rect", bbox: [0, 1, 2, 3], attrs: null },
]);
assert.deepEqual(Array.from(nullAttrsPage.selectIndices("rect")), [0]);
// - color: null with fill_color: "red" succeeds without duplicate-field error
const aliasColorPage = boxselect.Page.fromElements([
  { kind: "rect", bbox: [0, 1, 2, 3], color: null, fill_color: "red" },
  { kind: "rect", bbox: [0, 5, 2, 8], color: "blue", fill_color: "red" },
]);
assert.deepEqual(Array.from(aliasColorPage.selectIndices("rect[color=red]")), [0]);
assert.deepEqual(Array.from(aliasColorPage.selectIndices("rect[color=blue]")), [1]);

// 2. Deep nesting must return structured parse_error without trapping WASM (#27109)
const deep = "text" + ":not(".repeat(1000) + "text" + ")".repeat(1000);
assert.throws(
  () => page.selectIndices(deep),
  (err) => err instanceof Error && err.code === "parse_error"
);
// Page handle must remain healthy after error!
assert.deepEqual(Array.from(page.selectIndices('text:contains("Alpha")')), [0]);

// 3. Pre-compiled regex perf check across 100 rects x 1,000 words (Spruce #27109 blocker 3)
const perfElems = [];
for (let r = 0; r < 100; r++) {
  const y = r * 20;
  perfElems.push({ kind: "rect", bbox: [0, y, 500, y + 18] });
  for (let w = 0; w < 10; w++) {
    perfElems.push({ kind: "text", bbox: [w * 45 + 2, y + 2, w * 45 + 40, y + 14], text: `word${r}_${w}` });
  }
}
const perfPage = boxselect.Page.fromElements(perfElems, 600, 2200);
const t0 = performance.now();
const perfHits = Array.from(perfPage.selectIndices('rect:has(> text:regex("word7\\\\d+_3"))'));
const dtMs = performance.now() - t0;
assert.equal(perfHits.length, 10);
assert.ok(dtMs < 20.0, `Expected pre-compiled regex :has across 100 rects < 20ms, got ${dtMs.toFixed(2)}ms`);

// 4. Wave 1 audit regressions in WASM: clipping-row until, Overlap::Partial carry-through,
// fontname/fill/btt parity, CompiledSelector, Region.directionFromIndex, NaN sourceIdx rejection,
// and full Match getters.
const clipPage = boxselect.Page.fromElements(
  [
    { kind: "text", bbox: [0, 10, 10, 20], text: "key", fontname: "Helvetica", fill: true },
    { kind: "text", bbox: [12, 19, 20, 29], text: "other", direction: "btt" },
    { kind: "text", bbox: [25, 10, 40, 20], text: "value", color: "#010101" },
  ],
  100,
  100,
);
const keyM = clipPage.find('text[font="Helvetica"]');
assert.ok(keyM);
assert.equal(keyM.color, undefined);
const rightReg = keyM.right({ until: "text" });
assert.equal(rightReg.endpointIdx, 2);
const valM = rightReg.find("text");
assert.ok(valM);
assert.equal(valM.text, "value");
assert.equal(valM.color, "#010101");

// Partial carry-through on Region.find -> right(includeSource: true)
const rOpen = keyM.right();
const mPartial = rOpen.find("text", "partial");
assert.ok(mPartial && mPartial.text === "other");
assert.equal(mPartial.direction, "vertical");
const rBack = mPartial.right({ includeSource: true });
const mBack = rBack.find("text", "partial");
assert.ok(mBack && mBack.text === "other");

// CompiledSelector + NaN / negative sourceIdx rejection + object BBoxInput in selectIn
const compiled = new boxselect.CompiledSelector('text[direction="vertical"]');
assert.deepEqual(
  Array.from(compiled.selectIndices([{ kind: "text", bbox: [0, 0, 10, 20], text: "V", direction: "btt" }])),
  [0],
);
assert.throws(() => clipPage.directionFromIndex("right", Number.NaN), (e) => e.code === "invalid_argument");
assert.throws(() => clipPage.directionFromIndex("right", -1), (e) => e.code === "invalid_argument");
assert.deepEqual(Array.from(clipPage.selectIn({ x0: 20, top: 0, x1: 50, bottom: 30 }, "text")), [2]);
assert.ok(rOpen.directionFromIndex("right", 0) !== undefined);

console.log(`WASM/Node compliance OK: ${totalCases} JSON cases + Wave 1 regressions + perf (${dtMs.toFixed(2)}ms for 100x1000 :has regex)`);
