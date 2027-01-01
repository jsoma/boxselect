# Quickstart

`boxselect` runs CSS-like 2D selectors and directional region crops over positioned document boxes from PDFs, OCR engines, or layout parsers. The core engine is written in Rust and ships identically for Python, JavaScript/WebAssembly, and Rust.

## Install

```python
pip install boxselect
```

```js
npm install boxselect
```

```rust
cargo add boxselect
```

## Run your first query

Every query runs on a `Page` constructed from positioned elements (`kind` and `[x0, top, x1, bottom]` bounding box, plus optional text, font, size, style, and color fields). You can download any sample document's JSON from the Playground tab to run these snippets locally.

```python
import json
import boxselect

with open("tenement-inspection.json") as f:
    doc = json.load(f)

page = boxselect.Page(doc["elements"], width=doc["width"], height=doc["height"])

# 1. Select the red inspection ID inside a box
red_id = page.find('rect > text[color~=red]:starts-with("INS-")')
print(red_id.text, red_id.bbox)

# 2. Fuzzy OCR match for "New York, N.Y."
ocr_hits = page.find_all('text:ocr("New Y0rk, N.Y.")')

# 3. Find a label, move right to the next text element
count = page.find('text:contains("Count")').right(until="text").find("text")
print("Violation count:", count.text)
```

```js
import { readFileSync } from "node:fs";
import { initSync, Page } from "boxselect";
import doc from "./tenement-inspection.json" with { type: "json" };

// In Node.js, load the WASM binary from disk (in a browser/bundler, use: await init()).
initSync({
  module: readFileSync(new URL(import.meta.resolve("boxselect/boxselect_bg.wasm"))),
});
const page = Page.fromElements(doc.elements, doc.width, doc.height);

// 1. Select the red inspection ID inside a box
const redId = page.find('rect > text[color~=red]:starts-with("INS-")');
console.log(redId?.text, redId?.bbox);

// 2. Fuzzy OCR match for "New York, N.Y."
const ocrHits = page.findAll('text:ocr("New Y0rk, N.Y.")');

// 3. Find a label, move right to the next text element
const count = page
  .find('text:contains("Count")')
  ?.right({ until: "text" })
  .find("text");
console.log("Violation count:", count?.text);
```

```rust
use boxselect::{BBox, Element, Page, RegionOptions, Selector};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let elements = vec![
        Element::text(BBox::new(50.0, 200.0, 150.0, 214.0)?, "Violation Count:"),
        Element::text(BBox::new(165.0, 200.0, 180.0, 214.0)?, "6"),
    ];
    let page = Page::new(elements, Some(612.0), Some(792.0))?;

    let label_sel = Selector::parse(r#"text:contains("Count")"#)?;
    let text_sel = Selector::parse("text")?;
    let opts = RegionOptions {
        until: Some(text_sel.clone()),
        ..Default::default()
    };

    if let Some(hit) = page.find(&label_sel)? {
        let region = hit.right(&opts)?;
        if let Some(val) = region.find(&page, &text_sel, boxselect::Overlap::Center)? {
            println!("Violation count: {:?}", val.element().text);
        }
    }
    Ok(())
}
```

<!-- try: tenement-inspection | rect > text[color~=red]:starts-with("INS-") | Try the red ID selector in Playground -->

## Compiling selectors for repeated pages

When scanning hundreds of pages with the same query, compile the selector once to avoid re-parsing the selector string or recompiling regexes per page.

```python
import boxselect

sel = boxselect.Selector('text[size>=12]:regex("Page \\d+ of \\d+")')
for page in pages:
    hits = page.find_all(sel)
```

```js
import { CompiledSelector } from "boxselect";

const sel = new CompiledSelector('text[size>=12]:regex("Page \\\\d+ of \\\\d+")');
for (const doc of docs) {
  const indices = sel.selectIndices(doc.elements);
}
sel.free();
```

```rust
use boxselect::Selector;

let sel = Selector::parse(r#"text[size>=12]:regex("Page \d+ of \d+")"#)?;
for page in &pages {
    let hits = page.select_indices(&sel)?;
}
```
