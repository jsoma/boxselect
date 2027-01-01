# Spatial regions

Once you find an anchor element with `page.find(...)`, move outward in any direction with `.below()`, `.above()`, `.left()`, or `.right()`. Each directional method returns a `Region` you can inspect, `.expand()`, and query again with `.find()` or `.find_all()`.

## Cropping between an anchor and a stopping rule

```python
import boxselect

page = boxselect.Page(elements, width=612, height=792)

summary = page.find('text:contains("Summary:")').below(
    until="line[linewidth=2]",
    include_source=False,
    include_endpoint=False,
)
lines_in_summary = summary.find_all("text")
```

```js
import { readFileSync } from "node:fs";
import { initSync, Page } from "boxselect";

// In a browser/bundler, use `await init()` instead of `initSync(...)`.
initSync({
  module: readFileSync(new URL(import.meta.resolve("boxselect/boxselect_bg.wasm"))),
});
const page = Page.fromElements(elements, 612, 792);

const summary = page.find('text:contains("Summary:")')?.below({
  until: "line[linewidth=2]",
  includeSource: false,
  includeEndpoint: false,
});
const linesInSummary = summary ? summary.findAll("text") : [];
```

```rust
use boxselect::{Overlap, Page, RegionOptions, Selector};

let anchor_sel = Selector::parse(r#"text:contains("Summary:")"#)?;
let text_sel = Selector::parse("text")?;
let opts = RegionOptions {
    until: Some(Selector::parse("line[linewidth=2]")?),
    include_source: false,
    include_endpoint: false,
    ..Default::default()
};

if let Some(hit) = page.find(&anchor_sel)? {
    let summary = hit.below(&opts)?;
    let hits = summary.select_indices(&page.elements, &text_sel, Overlap::Center)?;
}
```

<!-- try-region: tenement-inspection | text:contains("Summary:") | below | line[linewidth=2] | text | Try Summary-to-rule region in Playground -->

## Directional options

| Option (Python / Rust) | Option (JS) | Default | Behavior |
| --- | --- | --- | --- |
| `until` | `until` | `None` | Stop at the nearest matching element in the travel direction that intersects the region strip. |
| `size` | `size` | `None` | Maximum span in page units from the starting edge. Caps `until` when both are given. |
| `cross_size` | `crossSize` | `"full"` (`below`/`above`), `"element"` (`left`/`right`) | `"full"` spans the full page width or height; `"element"` restricts the cross-axis to the source element's edges. |
| `include_source` | `includeSource` | `false` | Start from the source element's outer edge so the source itself is inside the region. |
| `include_endpoint` | `includeEndpoint` | `true` | Stop at the far edge of the `until` element rather than its near edge. |
| `offset` | `offset` | `0.0` | Gap in page units past the source edge before the region begins. |

## Chaining and overlap modes

Inside a `Region`, `.find(query, overlap=...)` and `.find_all(query, overlap=...)` support three overlap modes:

- `"center"` (default): element center falls inside the region.
- `"partial"`: element bounding box touches or overlaps the region (including zero-thickness lines crossing a region).
- `"full"`: element bounding box is completely enclosed by the region.

Calling `.right()` or `.below()` on a `Match` returned by `region.find(...)` stays clipped to that parent region and inherits its overlap mode.

```python
row_val = (
    page.find('text:contains("Count")')
    .right(until="text")
    .find("text")
)
```

```js
const rowVal = page
  .find('text:contains("Count")')
  ?.right({ until: "text" })
  .find("text");
```

```rust
let count_sel = Selector::parse(r#"text:contains("Count")"#)?;
let text_sel = Selector::parse("text")?;
let opts = RegionOptions {
    until: Some(text_sel.clone()),
    ..Default::default()
};
if let Some(m) = page.find(&count_sel)? {
    let val = m.right(&opts)?.find(&page, &text_sel, Overlap::Center)?;
}
```

<!-- try-region: tenement-inspection | text:contains("Count") | right | text | text | Try Count-to-value right region in Playground -->

## Page bounds when width or height is omitted

Pass explicit `width` and `height` to `Page` whenever your PDF parser knows them. When omitted, `boxselect` infers the page extent from the outermost element edges, so open-ended `.below()` or `.right()` stops at the last element rather than the physical page margin.
