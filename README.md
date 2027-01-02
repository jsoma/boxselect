# `boxselect`

**boxselect** is a **CSS-like selector engine for PDFs**, OCR'd images, and other positioned 2D document boxes. It's built in Rust and also available in Python and JS/WebAssembly.

```py
/* Reddish text that starts with INS- */
text[color~=red]:starts-with("INS-")

/* Bold text inside of a rectangle */
rect > text:bold

/* Big Comic Sans header */
text[font='Comic Sans'][size=max()]
```

Once you've selected an element you can use **spatial navigation** to find other content on the page. You might ask for content below headers, find values to the right of labels, join content across columns or tables, and a hundred other things.

Just supply positioned elements from your favorite tooling – `pdfplumber`, `PyMuPDF`, `pdf.js`, `hayro`, `PDFium`, `Poppler`, `PDFBox`, `PdfPig`, AWS Textract, Azure Document Intelligence, Tesseract, RapidOCR, `natural-pdf`, *literally anything else* – and use 2D selector queries to pick out the pieces you're interested in.

Originally extracted from [Natural PDF](https://github.com/jsoma/natural-pdf).

## What it looks like on a page

![Sample tenement inspection page with numbered callouts 1 through 7](https://raw.githubusercontent.com/jsoma/boxselect/main/assets/readme-example.png)

*Big shout out to Jeremy Singer-Vine's [Upton Sinclair sample PDF](https://github.com/jsvine/nicar-2025-pdfplumber-workshop).*

| # | Query | What it selects |
| --- | --- | --- |
| **①** | `rect:has(> text[color~=red])` | The outer stamp box, a rectangle that has red text inside. |
| **②** | `rect > text[color~=red]:starts-with("INS-")` | The red inspection ID `INS-J4C0BR115` inside that same box. |
| **③** | `text:ocr("New Y0rk, N.Y.")` | `New York, N.Y.`, even with OCR typos like `0` instead of `o`. |
| **④** | `page.find('text:contains("Summary:")').below(until='line[linewidth=2]')` | Below the bold "Summary" text down to the 2pt horizontal rule. |
| **⑤** | `text[size=max()]` | `Violations`, the largest text on the page. |
| **⑥** | `rect:has(> text:contains("Total")):innermost` | The `Total` cell in the violations table. |
| **⑦** | `page.find('text:contains("Violation Count:")').right(until="text").find("text")` | The `6` to the right of `Violation Count:` on the same row. |

## Quick examples

### Python

```python
import boxselect, pymupdf

pdf = pymupdf.open("inspection.pdf")
page = boxselect.from_pymupdf(pdf[0])  # the first page

# red id
red_id = page.find('text[color~=red]:starts-with("INS-")')

# rectangles with Total inside
total_cells = page.find_all('rect:has(> text:contains("Total")):innermost')

# Auto-normalize text search
# for common 0CR m15t4kes
ocr_hits = page.find_all('text:ocr("New Y0rk, N.Y.")')

# Find a label, then move right on the same row
count = page.find('text:contains("Violation Count:")').right(until="text").find("text")

# Grab an entire section of the page
region = page.find('text:contains("Violations")[size=max()]').below(
    until=r'text:regex("Page \d+ of \d+")',
    include_source=False,
    include_endpoint=False,
)
bold_items = region.find_all("text:bold")
```

Using pdfplumber? Open the page with `boxselect.from_pdfplumber(pdf.pages[0])`.

For OCR or anything else, pass in the boxes yourself:

```python
page = boxselect.Page(
    [
        {"kind": "text", "text": "Total", "bbox": [10, 10, 80, 22]},
        {"kind": "text", "text": "$61.50", "bbox": [90, 10, 140, 22]},
    ],
    width=612,
    height=792,
)
```

### JavaScript / WebAssembly

```js
import init, { Page } from "boxselect";

await init();
const page = Page.fromElements(elements, 612, 792);

const totalCells = page.findAll('rect:has(> text:contains("Total")):innermost');
const count = page
  .find('text:contains("Violation Count:")')
  ?.right({ until: "text" })
  .find("text");

const region = page.find('text:contains("Violations")')?.below({
  until: 'text:regex("Page \\\\d+ of \\\\d+")',
  includeEndpoint: false,
});
```

### Rust

```rust
use boxselect::{BBox, Element, Page, RegionOptions, Selector};

let page = Page::new(
    vec![Element::text(BBox::new(10.0, 10.0, 80.0, 22.0)?, "Total")],
    None,
    None,
)?;
let sel = Selector::parse(r#"text:contains("Total")"#)?;
if let Some(hit) = page.find(&sel)? {
    let region = hit.below(&RegionOptions::default())?;
}
```

## Selector grammar

### Element kinds

Start a selector with a built-in element kind (`text`, `line`, `rect`, `image`), `*` (anything), or any custom kind name you pass in. You can give a box your own kind, like `table`, and a tag in `attrs`, like `{"tag": "prices"}`, then find it with `table[tag=prices]`.

### Combining selectors

| Type | Example | Description |
| --- | --- | --- |
| OR union | `text:bold, text[color~=red]` | Match any of the listed selectors (deduplicated in branch order). |
| Containment | `rect > text` | Text whose center sits inside a rectangle at any depth. Use `>` rather than a bare space. |
| Container check | `rect:has(> text:contains("Total"))` | Match the outer element when it contains a matching child. |
| Negation | `text:not(:bold)` | Exclude elements that match the inner selector. |

### Attribute filters

| Operator | Example | Description |
| --- | --- | --- |
| `[attr]` | `text[bold]`, `rect[color]` | True for boolean fields; present (non-null) for everything else. |
| `[!attr]` | `text[!bold]` | Field is missing or unknown (`None`/`null`). |
| `=`, `!=` | `text[font="Arial"]`, `rect[filled!=false]` | Exact match or mismatch. |
| `>`, `>=`, `<`, `<=` | `text[size>=12]`, `rect[width<200]` | Numeric comparison. |
| `*=`, `^=`, `$=` | `text[font*="Bold" i]` | Substring, prefix, or suffix match. Add `i` before `]` for case-insensitive matching. |
| `~=` | `text[color~=red]`, `text[size~=12]` | Approximate match for colors, numbers, or OCR text. |
| Aggregates | `text[size=max()]`, `text[size>=avg()*1.2]` | Compare against `min()`, `max()`, `avg()`, `median()`, `mode()`, or `closest("red")`, with optional math (`+`, `-`, `*`, `/`). |

Since you never know exactly what you're getting in a PDF, `~=` gives you a little flexibility: 20.0 Delta-E for colors, +/- 0.5 page-wide median text height (fallback `12.0` if the page has no text) for position coordinates (`x0`, `x1`, `top`, `bottom`), +/- 10% for sizes and extents (`size`, `linewidth`, `width`, `height`, `area`), and 0.85 similarity for OCR text.

### Pseudo-classes

#### Style and shape

| Pseudo | Example | Description |
| --- | --- | --- |
| `:bold`, `:italic` | `text:bold` | Text weight and slant. |
| `:highlighted`, `:underlined`, `:strikethrough`, `:checked` | `text:underlined` | Text decorations and checkbox state (from `attrs`). |
| `:horizontal`, `:vertical` | `line:horizontal` | Line or text orientation. |
| `:empty` | `text:empty` | Empty or whitespace-only text. |

#### Text matching

| Pseudo | Example | Description |
| --- | --- | --- |
| `:contains("...")` | `text:contains("Total", i)` | Substring match (add `, i` for case-insensitive). |
| `:starts-with("...")`, `:ends-with("...")` | `text:starts-with("INS-")` | Prefix or suffix match (optional `, i`). |
| `:regex("...")` | `text:regex("Page \d+")` | Regular expression match (optional `, i`). |
| `:ocr("..."[, score])` | `text:ocr("New Y0rk, N.Y.", 0.8)` | Fuzzy match for common OCR errors (default threshold `0.85`, best matches first). Numeric tokens require exact sign, decimal position, `%`, and digit count; conflicting currencies reject when both sides include one (pair with a literal check when currency presence itself matters). |

#### Spatial and position

| Pseudo | Example | Description |
| --- | --- | --- |
| `:above`, `:below`, `:left-of`, `:right-of` | `text:below(text:contains("Date"))` | Positioned relative to another matched element. |
| `:near(sel, dist)` | `text:near(rect, 30)` | Center within `dist` page units of the first matched anchor (distance is required). |
| `:overlaps`, `:within`, `:encloses` | `text:within(rect)` | Bounding box overlap or full containment against another selector. |
| `:innermost`, `:outermost` | `rect:has(> text):innermost` | Keep only the smallest or largest boxes in a nested set. |
| `:first`, `:last`, `:nth(i)` | `text:first`, `text:nth(-1)` | Pick a single match by index (supports negative indices). |
| `:slice(start, stop)` / `:limit(n)` | `text:slice(0, 5)`, `text:limit(3)` | Slice or cap the result list. |

Clauses inside a selector step run strictly left to right (`text:first:contains("Total")` checks whether the first text contains `"Total"`, while `text:contains("Total"):first` picks the first text containing `"Total"`). Matches come back in input order, except `,` unions (first-seen branch order) and `:ocr()` (highest similarity first).

## Element schema

Only `kind` and `bbox` are required. Leave out any field your PDF or OCR tool does not give you (`None`/`null` means unknown).

| Field | Type | Notes |
| --- | --- | --- |
| `kind` | `string` | `"text"` (`"word"` and `"char"` also map to `"text"`), `"line"`, `"rect"`, `"image"`, or any custom string (`"table"`, `"cell"`). |
| `bbox` | `[x0, top, x1, bottom]` | Top-left coordinates (`x0 <= x1`, `top <= bottom`). Also accepts `{x0, top, x1, bottom}` in JSON/JS. |
| `text` | `string?` | Text content (empty strings are kept as-is). |
| `font` | `string?` | Font name (`fontname` also works in the Python adapter). |
| `size` | `number?` | Font size in page units. |
| `bold`, `italic` | `bool?` | Tri-state: `None`/`null` means unknown (matches `:not(:bold)` and `[!bold]`, does not match `[bold=false]`). |
| `color` / `fill_color` | `color?` | Text color or shape fill. Accepts CSS names/hex (`"red"`, `"#f00"`, `"#010101"`), grey (`0.5` or `[1.0]`), RGB (`[255, 0, 0]` or unit `0..1` triples such as `[1, 1, 1]` = white, matching `pdfplumber`; use hex strings for unambiguous 0–255 colors), or CMYK (`[0, 0, 0, 1]`). |
| `stroke_color` | `color?` | Shape or line outline color (same formats as `color`; JS also accepts `strokeColor` / `fillColor`). |
| `filled`, `stroked` | `bool?` | Whether a shape or line is filled or stroked. |
| `linewidth`, `confidence` | `number?` | Line stroke thickness / OCR confidence. |
| `source` | `string?` | Where the element came from (such as `"native"` or `"ocr"`). |
| `direction` | `"ltr" \| "rtl" \| "vertical"?` | Writing direction. |
| `attrs` | `object?` | Any extra fields (`tag`, `type`, `underline`, `strike`, `highlight`, `checked`, etc.; `null` entries are ignored). |

## Spatial regions

Find a starting element with `page.find(...)` (or `region.find(...)`), then move from it with `.below(...)`, `.above(...)`, `.left(...)`, or `.right(...)`, optionally stopping at an `until` selector or a fixed `size`. Each directional call returns a `Region` you can keep searching with `.find(...)` or `.find_all(...)`. Pass explicit `width` and `height` when constructing `Page` (otherwise bounds are inferred from the outermost element edges, so open-ended `.below()` or `.right()` stops at the last element).

| Option | Default | Description |
| --- | --- | --- |
| `include_source` | `false` | Include the starting element inside the cropped region. |
| `include_endpoint` | `true` | Include the `until` stopping element inside the cropped region. |
| `offset` | `0.0` | Gap (in page units) between the source element and the region edge. |
| `cross_size` | `"full"` (`below`/`above`) or `"element"` (`left`/`right`) | Span the full page width/height or stay aligned to the source element. |

## Multi-page, columns, and sections

`boxselect.open()` returns a `Document` whose pages load on demand. Use `margins()`, `crop()`, `columns()`, slices (`pdf[1:]`), and `+` to build a lazy `Flow` across pages and columns, then run selectors, cross-page `.below()`/`.above()`, and `.sections()` across segment boundaries.

![Two-page, two-column bulletin showing margins trimmed, banner anchor, and reading-order columns 1 through 4](https://raw.githubusercontent.com/jsoma/boxselect/main/assets/readme-flow-columns.png)

```python
import boxselect

with boxselect.open("newsletter.pdf") as pdf:
    # Strip running headers and footers lazily across every page
    body_pages = pdf.margins(top=50, bottom=50)

    # Full-width banner on page 1, then two columns across all pages
    title = pdf[0].find("text[size=max()]")
    body = title.below().columns(2) + pdf[1:].columns(2)

    # Or, when the banner sits at the top of page 1:
    body = body_pages.find("text[size=max()]").below().columns(2)

    # Split into logical sections across column and page breaks
    articles = body.sections('text:starts-with("Article")')
```

![Same two-page spread split into three color-coded sections across column and page breaks](https://raw.githubusercontent.com/jsoma/boxselect/main/assets/readme-flow-sections.png)

Pass an integer count (`columns(2, gutter=12)`) or explicit x-coordinate cuts (`columns([0, 290, 612])`).

For downstream table and style tools:

- **`flow.parts`** yields each physical page or column `Region`. Pair it with `madder.find_table(part)` and `madder.stitch_tables(...)` as the default path for multi-page tables (handles ruled page frames, repeated headers, and scanned x-drift).
- **`flow.stack()`** builds a virtual page stacking all segments vertically (duck-typing a `Page` for `inkcue.styles(stacked)` and for borderless digital tables with sparse tail pages or blank continuation columns). Call `flow.locate(bbox)` or `stacked.locate(bbox)` to map any stacked box back to its physical page `Region`(s).

## FAQ

### I want to try it, but hate installing things!

That isn't a question, but you can poke around using the [docs and browser playground](https://jsoma.github.io/boxselect/).

### Why use this in a world where agents can just do this all for us???? I just point Claude at a PDF and I say 'find the stuff' and it does!

Sending 10,000 PDFs to an LLM is slow, expensive, provides [imperfect results](https://benchmark.runpulse.com/), and sacrifices privacy.

Instead, you have a coding agent write **boxselect** code (or [Natural PDF](https://github.com/jsoma/natural-pdf), honestly) to wrangle your documents. Reproducible, free to run, and your PDFs never touch anything outside of your computer.