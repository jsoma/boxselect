// Tests Flow, FlowMatch, and StackedPage in the npm WASM bundle (dist/npm/boxselect.js).

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const rootDir = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..");
const distDir = process.env.BOXSELECT_NPM_DIR || path.join(rootDir, "dist", "npm");
const flowCasesPath = path.join(rootDir, "compliance", "flow", "flow_cases.json");
const multipagePdfPath = path.join(rootDir, "tests", "fixtures", "multipage.pdf");
const newsletterPdfPath = path.join(rootDir, "tests", "fixtures", "newsletter_2col.pdf");

const boxselect = await import(pathToFileURL(path.join(distDir, "boxselect.js")).href);
boxselect.initSync({ module: fs.readFileSync(path.join(distDir, "boxselect_bg.wasm")) });

const PNG_MAGIC = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

// 1. Run language-neutral JSON compliance suite
const suite = JSON.parse(fs.readFileSync(flowCasesPath, "utf8"));
for (const tc of suite.cases) {
  const pages = tc.pages.map((p) =>
    boxselect.Page.fromElements(p.elements, p.width, p.height)
  );
  let flow = boxselect.Flow.empty();
  for (const p of pages) {
    const next = flow.concatPage(p);
    flow.free();
    flow = next;
  }
  if (tc.margins) {
    const next = flow.margins(tc.margins);
    flow.free();
    flow = next;
  }
  if (tc.columns) {
    const spec = tc.columns.count !== undefined ? tc.columns.count : tc.columns.cuts;
    const next = flow.columns(spec, tc.columns.gutter || 0);
    flow.free();
    flow = next;
  }
  if (tc.anchor_query) {
    const anchor = flow.find(tc.anchor_query);
    assert.ok(anchor, `${tc.name}: anchor not found`);
    const rawOpts = tc.direction_options || {};
    const jsOpts = {};
    if (rawOpts.until !== undefined) jsOpts.until = rawOpts.until;
    if (rawOpts.size !== undefined) jsOpts.size = rawOpts.size;
    if (rawOpts.cross_size !== undefined) jsOpts.crossSize = rawOpts.cross_size;
    if (rawOpts.include_source !== undefined) jsOpts.includeSource = rawOpts.include_source;
    if (rawOpts.include_endpoint !== undefined) jsOpts.includeEndpoint = rawOpts.include_endpoint;
    if (rawOpts.offset !== undefined) jsOpts.offset = rawOpts.offset;
    const next = tc.direction === "below" ? anchor.below(jsOpts) : anchor.above(jsOpts);
    anchor.free();
    flow.free();
    flow = next;
  }

  if (tc.sections) {
    const secOpts = {};
    if (tc.sections.end !== undefined) secOpts.end = tc.sections.end;
    if (tc.sections.include_start !== undefined) secOpts.includeStart = tc.sections.include_start;
    if (tc.sections.include_end !== undefined) secOpts.includeEnd = tc.sections.include_end;
    const secs = flow.sections(tc.sections.start, secOpts);
    const gotSecs = secs.map((s) => {
      const hs = s.findAll(tc.query);
      const texts = hs.map((h) => h.text);
      for (const h of hs) h.free();
      s.free();
      return texts;
    });
    assert.deepEqual(gotSecs, tc.expected_sections, `case ${tc.name}`);
  } else {
    const hits = flow.findAll(tc.query);
    const got = hits.map((h) => ({ segment: h.segmentIndex, index: h.index, text: h.text }));
    assert.deepEqual(got, tc.expected, `case ${tc.name}`);
    for (const h of hits) h.free();
  }

  flow.free();
  for (const p of pages) p.free();
}

// 2. Multi-page PDF tests
const doc = boxselect.open(fs.readFileSync(multipagePdfPath));
assert.equal(doc.pageCount, 3);

// Lazy page slice: pages(1) -> pages 1..3
const tail = doc.pages(1);
assert.equal(tail.length, 2);
assert.equal(tail.find('text:contains("Annual Inspection Summary")'), undefined);
const v20 = tail.find('text:contains("V-020")');
assert.ok(v20);
assert.equal(v20.pageIndex, 1);
v20.free();
tail.free();

// Margins strip running headers & footers
const body = doc.margins({ top: 50, bottom: 50 });
assert.equal(body.length, 3);
assert.equal(body.find('text:contains("Quarterly Report")'), undefined);
assert.equal(body.find('text:contains("Page 1 of 3")'), undefined);

// Reject unknown margins option and negative margin
assert.throws(
  () => doc.margins({ bogus: 10 }),
  (err) => err instanceof Error && err.code === "invalid_argument"
);
assert.throws(
  () => doc.margins({ top: -10 }),
  (err) => err instanceof Error && err.code === "invalid_argument"
);

// Whole-flow max aggregate finds Appendix A (24 pt) on page 2
const biggest = body.find("text[size=max()]");
assert.ok(biggest);
assert.equal(biggest.text, "Appendix A");
assert.equal(biggest.pageIndex, 2);
biggest.free();

// Cross-page navigation: Violations Table (p0) -> End of Violations (p1)
const heading = body.find('text:contains("Violations Table")');
assert.ok(heading);
assert.equal(heading.pageIndex, 0);
const tableFlow = heading.below({
  until: 'text:contains("End of Violations")',
  includeSource: false,
  includeEndpoint: false,
});
heading.free();
body.free();

const parts = tableFlow.parts;
assert.equal(parts.length, 2);
const seg0Height = parts[0].bbox[3] - parts[0].bbox[1];

// Red bold V-022 on page 1 + in-segment right()
const v22 = tableFlow.find('text[color~=red]:bold:contains("V-022")');
assert.ok(v22);
assert.equal(v22.pageIndex, 1);
const rightReg = v22.right({ until: "text" });
const catHit = rightReg.find("text");
assert.ok(catHit && catHit.text.includes("Electrical Issue 22"));
catHit.free();
rightReg.free();

const v22Img = v22.render(72);
assert.ok(v22Img.width > 0 && v22Img.height > 0);
assert.deepEqual(Array.from(v22Img.png().slice(0, 8)), PNG_MAGIC);
v22Img.free();
v22.free();

// StackedPage + locate + renderArea across seam
const stacked = tableFlow.stack();
assert.ok(stacked.width > 500 && stacked.height > seg0Height + 100);
assert.ok(stacked.words.some((w) => w.text === "V-001"));
assert.ok(stacked.words.some((w) => w.text === "V-025"));
assert.ok(!stacked.words.some((w) => w.text === "Quarterly"));

const seamBox = [50, seg0Height - 30, 550, seg0Height + 30];
const located = stacked.locate(seamBox);
assert.equal(located.length, 2);
for (const r of located) r.free();

const seamImg = stacked.renderArea(seamBox, 72);
assert.equal(seamImg.width, 500);
assert.equal(seamImg.height, 60);
assert.deepEqual(Array.from(seamImg.png().slice(0, 8)), PNG_MAGIC);
seamImg.free();

// StackedPage.find() preserves PDF rendering on both Match and derived Region (#29360)
const stV22 = stacked.find('text:contains("V-022")');
assert.ok(stV22);
const stV22Img = stV22.render(72);
assert.ok(stV22Img.width > 0 && stV22Img.height > 0);
assert.deepEqual(Array.from(stV22Img.png().slice(0, 8)), PNG_MAGIC);
stV22Img.free();
stV22.free();

const stV01 = stacked.find('text:contains("V-001")');
assert.ok(stV01);
const stBelow = stV01.below({ until: 'text:contains("V-022")' });
const stBelowImg = stBelow.render(72);
assert.ok(stBelowImg.width > 0 && stBelowImg.height > 0);
assert.deepEqual(Array.from(stBelowImg.png().slice(0, 8)), PNG_MAGIC);
stBelowImg.free();
stBelow.free();
stV01.free();

// pageIndex preserved across toFlow / concatPage for PDF pages, undefined for element-only
const p1 = doc.page(1);
const p2 = doc.page(2);
assert.equal(p2.pageIndex, 2);
const joinedFlow = p1.toFlow().concatPage(p2);
const joinedApp = joinedFlow.find('text:contains("Appendix A")');
assert.ok(joinedApp);
assert.equal(joinedApp.pageIndex, 2);
assert.equal(joinedApp.segmentIndex, 1);
joinedApp.free();
joinedFlow.free();
p1.free();
p2.free();

const plain = boxselect.Page.fromElements(
  [{ kind: "text", bbox: [0, 0, 50, 12], text: "Plain" }],
  100,
  100
);
const plainFlow = plain.toFlow();
const plainHit = plainFlow.find("text");
assert.ok(plainHit);
assert.equal(plainHit.pageIndex, undefined);
plainHit.free();
plainFlow.free();
plain.free();

for (const r of parts) r.free();
stacked.free();
tableFlow.free();
doc.free();

// 3. Wave 2: columns() and sections() on 2-page 2-column newsletter PDF
const newsDoc = boxselect.open(fs.readFileSync(newsletterPdfPath));
assert.throws(
  () => newsDoc.columns(0),
  (e) => e instanceof Error && e.code === "invalid_argument"
);
assert.throws(
  () => newsDoc.columns([300, 100]),
  (e) => e instanceof Error && e.code === "invalid_argument"
);
assert.throws(
  () => newsDoc.sections("text", { bogus: true }),
  (e) => e instanceof Error && e.code === "invalid_argument"
);

const newsMargins = newsDoc.margins({ top: 45, bottom: 45 });
const banner = newsMargins.find('text:contains("Spring Newsletter")');
assert.ok(banner);
const belowBanner = banner.below();
const newsCols = belowBanner.columns(2);
assert.equal(newsCols.length, 4);

const articles = newsCols.sections('text:starts-with("Article")');
assert.equal(articles.length, 3);
const art2Hits = articles[1].findAll("text");
assert.deepEqual(
  art2Hits.map((h) => h.text),
  ["Article 2: Transit", "Art2-R1", "Art2-R2", "Art2-P2L1", "Art2-P2L2"]
);
for (const h of art2Hits) h.free();

const art2Stack = articles[1].stack();
assert.ok(art2Stack.width < 320);
const art2P2 = art2Stack.find('text:contains("Art2-P2L1")');
assert.ok(art2P2);
const art2Loc = art2Stack.locate(art2P2.bbox);
assert.equal(art2Loc.length, 1);
assert.equal(art2Loc[0].page.pageIndex, 1);
assert.ok(art2Loc[0].bbox[0] < 100);
for (const r of art2Loc) r.free();
art2P2.free();
art2Stack.free();

for (const a of articles) a.free();
newsCols.free();
belowBanner.free();
banner.free();
newsMargins.free();
newsDoc.free();

console.log(`JS/WASM Flow suite OK (${suite.cases.length} compliance cases + multipage & 2-col PDFs)`);
