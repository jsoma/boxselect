# Selector reference

`boxselect` selectors follow CSS selector syntax adapted to 2D document boxes. Clauses inside a single step run strictly left to right.

## Element kinds

Start any step with a built-in kind (`text`, `line`, `rect`, `image`), wildcard `*`, or a custom kind string you assign to your elements (for example `table` or `form_cell`). Both `word` and `char` inputs map to `text`.

<!-- try: tenement-inspection | rect:has(> text:contains("Total")):innermost | Try innermost Total cell -->

## Combinators

| Syntax | Example | Meaning |
| --- | --- | --- |
| `,` | `text:bold, text[color~=red]` | Union of branches, deduplicated in first-seen branch order. |
| `>` | `rect > text` | Containment: right-hand element whose center falls inside a left-hand element (at any depth). Bare whitespace is not a descendant combinator. |
| `:has(...)` | `rect:has(> text:contains("Total"))` | Keep containers that have at least one matching inner element. |
| `:not(...)` | `text:not(:bold)` | Exclude elements matching the inner selector. |

## Attribute filters

| Operator | Example | Meaning |
| --- | --- | --- |
| `[attr]` | `text[bold]`, `rect[color]` | True for boolean fields; present (non-null) for other fields. |
| `[!attr]` | `text[!bold]` | Field is missing or `null` / `None`. |
| `=`, `!=` | `text[font="Arial"]`, `rect[filled!=false]` | Exact equality or inequality. |
| `>`, `>=`, `<`, `<=` | `text[size>=12]`, `rect[width<200]` | Numeric comparison. |
| `*=`, `^=`, `$=` | `text[font*="Bold" i]` | Substring, prefix, or suffix match. Add `i` before `]` for case-insensitive matching. |
| `~=` | `text[color~=red]`, `text[top~=120]` | Approximate match for colors, positions, sizes, or OCR text. |

### Computed geometry attributes

Every element automatically exposes `x0`, `top`, `x1`, `bottom`, `width` (`x1 - x0`), `height` (`bottom - top`), and `area` (`width * height`).

### Aggregates

Compare numeric attributes against the current pool using `min()`, `max()`, `avg()`, `median()`, or `mode()`, with optional arithmetic (`+`, `-`, `*`, `/`), or compare colors with `closest("red")`:

```python
page.find_all("text[size=max()]")
page.find_all("text[size>=avg()*1.25]")
page.find_all('text[color=closest("red")]')
```

```js
page.findAll("text[size=max()]");
page.findAll("text[size>=avg()*1.25]");
page.findAll('text[color=closest("red")]');
```

```rust
let largest = Selector::parse("text[size=max()]")?;
let big = Selector::parse("text[size>=avg()*1.25]")?;
let reddest = Selector::parse(r#"text[color=closest("red")]"#)?;
```

<!-- try: tenement-inspection | text[size=max()] | Try largest text aggregate -->

## Pseudo-classes

### Style and shape

| Pseudo | Example | Meaning |
| --- | --- | --- |
| `:bold`, `:italic` | `text:bold` | Text weight and slant (`true` only; `null` does not match). |
| `:highlighted`, `:underlined`, `:strikethrough`, `:checked` | `text:underlined` | Decoration or checkbox booleans read from `attrs`. |
| `:horizontal`, `:vertical` | `line:horizontal` | Orientation (`attrs` flag overrides line width vs height). |
| `:empty` | `text:empty` | Empty or whitespace-only text. |

### Text matching

| Pseudo | Example | Meaning |
| --- | --- | --- |
| `:contains("...")` | `text:contains("Total", i)` | Substring match (optional `, i` for case-insensitive). |
| `:starts-with("...")`, `:ends-with("...")` | `text:starts-with("INS-")` | Prefix or suffix match (optional `, i`). |
| `:regex("...")` | `text:regex("Page \\d+")` | Regular expression match using Rust's linear-time regex engine. |
| `:ocr("..."[, threshold])` | `text:ocr("New Y0rk, N.Y.", 0.8)` | Fuzzy OCR match (default threshold `0.85`), sorted highest similarity first. |

### Spatial and positional

| Pseudo | Example | Meaning |
| --- | --- | --- |
| `:above`, `:below`, `:left-of`, `:right-of` | `text:below(line[linewidth=2])` | Element positioned strictly relative to a matched anchor (never matches itself). |
| `:near(sel, dist)` | `text:near(rect, 30)` | Center within `dist` page units of the first matched anchor (`dist` is required). |
| `:overlaps`, `:within`, `:encloses` | `text:overlaps(rect)` | Bounding box overlap or containment relative to another selector. |
| `:innermost`, `:outermost` | `rect:has(> text):innermost` | Keep only innermost or outermost boxes among nested matches. |
| `:first`, `:last`, `:nth(i)` | `text:first`, `text:nth(-1)` | Pick a single match by index (negative indices count from the end). |
| `:slice(start, stop)`, `:limit(n)` | `text:slice(0, 5)`, `text:limit(3)` | Slice or cap the current match list. |

## Left-to-right clause order

Clauses in a compound step evaluate strictly from left to right. Order determines what each aggregate or positional filter sees:

- `text:bold[x0=min()]` computes `min(x0)` across bold text elements.
- `text[x0=min()]:bold` computes `min(x0)` across all text elements, then keeps only those that are bold.
- `text:contains("Total"):first` finds all `"Total"` elements, then takes the first one.
- `text:first:contains("Total")` takes the first text element on the page, then checks whether it contains `"Total"`.
