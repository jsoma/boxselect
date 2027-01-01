# Element schema

Only `kind` and `bbox` are required on each element. Omit any field your PDF or OCR engine does not supply. Missing fields are treated as unknown (`null` / `None`), never silently coerced to `false`.

## Canonical fields

| Field | Type | Notes |
| --- | --- | --- |
| `kind` | `string` | `"text"` (`"word"` and `"char"` also map to `"text"`), `"line"`, `"rect"`, `"image"`, or any custom kind string. |
| `bbox` | `[x0, top, x1, bottom]` | Top-left coordinates (`x0 <= x1`, `top <= bottom`). JSON/JS also accepts `{x0, top, x1, bottom}`. |
| `text` | `string?` | Text content. Empty strings are preserved as-is. |
| `font` | `string?` | Font name (`fontname` is also accepted as an input alias). |
| `size` | `number?` | Font size in page units. |
| `bold`, `italic` | `bool?` | Tri-state: `null` matches `[!bold]` and `:not(:bold)`, never `[bold=false]`. |
| `color` / `fill_color` | `color?` | Text color or shape fill color. |
| `stroke_color` | `color?` | Shape or line outline color. |
| `filled`, `stroked` | `bool?` | Whether a shape or line is filled or stroked. |
| `linewidth`, `confidence` | `number?` | Line stroke thickness / OCR confidence score. |
| `source` | `string?` | Origin tag such as `"native"` or `"ocr"`. |
| `direction` | `"ltr" \| "rtl" \| "vertical"?` | Writing direction (`"ttb"` and `"btt"` also normalize to `"vertical"`). |
| `attrs` | `object?` | Arbitrary custom key-value pairs (`tag`, `type`, `underline`, `strike`, `highlight`, `checked`, etc.). |

## Building elements from your PDF or OCR library

`boxselect` does not parse PDFs itself. Map your existing extractor's boxes into canonical dicts/objects and pass them to `Page`. Use `infer_style_from_font` / `inferStyleFromFont` when you want opt-in bold/italic inference from PDF font names.

```python
import pdfplumber
import boxselect

with pdfplumber.open("tenement-inspection.pdf") as pdf:
    p = pdf.pages[0]
    elements = []
    for w in p.extract_words(extra_attrs=["fontname", "size", "non_stroking_color"]):
        bold, italic = boxselect.infer_style_from_font(w.get("fontname") or "")
        elements.append({
            "kind": "text",
            "bbox": [w["x0"], w["top"], w["x1"], w["bottom"]],
            "text": w["text"],
            "font": w.get("fontname"),
            "size": w.get("size"),
            "bold": bold,
            "italic": italic,
            "color": w.get("non_stroking_color"),
        })
    page = boxselect.Page(elements, width=p.width, height=p.height)
```

```js
import init, { Page, inferStyleFromFont } from "boxselect";

await init();

// Convert pdf.js textContent items (flipping bottom-left PDF Y into top-left)
const elements = textContent.items.map((item) => {
  const [a, b, c, d, x, y] = item.transform;
  const size = Math.hypot(a, b);
  const top = viewport.height - y - size;
  const style = inferStyleFromFont(item.fontName);
  return {
    kind: "text",
    bbox: [x, top, x + item.width, top + size],
    text: item.str,
    font: item.fontName,
    size,
    bold: style.bold,
    italic: style.italic,
  };
});

const page = Page.fromElements(elements, viewport.width, viewport.height);
```

```rust
use boxselect::{BBox, Element, Page, infer_style_from_font};

let mut el = Element::text(BBox::new(50.0, 80.0, 140.0, 94.0)?, "Summary:");
let style = infer_style_from_font("Helvetica-Bold");
el.font = Some("Helvetica-Bold".into());
el.size = Some(12.0);
el.bold = style.bold;
el.italic = style.italic;

let page = Page::new(vec![el], Some(612.0), Some(792.0))?;
```

## Sample datasets

All four playground sample pages are plain JSON files you can download directly and inspect:

- [tenement-inspection.json](samples/tenement-inspection.json) (88 elements, plus [tenement-inspection.pdf](samples/tenement-inspection.pdf))
- [types-of-type.json](samples/types-of-type.json) (16 elements)
- [m27.json](samples/m27.json) (275 elements)
- [24480polcompleted.json](samples/24480polcompleted.json) (471 elements)
