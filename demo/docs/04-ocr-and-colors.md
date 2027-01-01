# Fuzzy OCR and colors

PDF extraction and OCR output are rarely exact: scanned letters swap `0` for `O` or `rn` for `m`, font sizes vary by tenths of a point, and red text in a scan is rarely `#ff0000`. `boxselect` handles these cases explicitly with `:ocr(...)` and `~=`.

## Fuzzy OCR matching

`:ocr("target"[, threshold])` normalizes case, punctuation, and common OCR confusions (`0`/`O`, `1`/`l`/`I`, `5`/`S`, `rn`/`m`, `cl`/`d`, `vv`/`w`) before scoring similarity in `[0.0, 1.0]` (default threshold `0.85`). Matches return sorted highest similarity first.

```python
# Match "New York, N.Y." despite OCR typos
hits = page.find_all('text:ocr("New Y0rk, N.Y.")')

# Score two strings directly
score = boxselect.ocr_score("New Y0rk, N.Y.", "New York, N.Y.")
```

```js
import { ocrScore } from "boxselect";

const hits = page.findAll('text:ocr("New Y0rk, N.Y.")');
const score = ocrScore("New Y0rk, N.Y.", "New York, N.Y.");
```

```rust
use boxselect::{ocr_score, Selector};

let sel = Selector::parse(r#"text:ocr("New Y0rk, N.Y.")"#)?;
let score = ocr_score("New Y0rk, N.Y.", "New York, N.Y.");
```

<!-- try: tenement-inspection | text:ocr("New Y0rk, N.Y.") | Try OCR typo match in Playground -->

### Numeric and currency safeguards

Fuzzy matching is restricted on numbers so distinct IDs, amounts, and counts do not collide:

- Pure numeric tokens require exact agreement on sign, decimal placement, `%` suffix, and digit sequence (`Total 12.50` never matches `Total 125.0`; `Total 42` never matches `Total 42%`; `Inspection Number 8` rejects `Inspection Number 7 of 8`).
- Conflicting currency symbols reject when both strings specify a currency (`$42` rejects `42€`). Pair `:ocr(...)` with a literal check when currency presence itself is required.
- Alphanumeric identifiers allow known OCR look-alike letters (`Policy 12345` matches `Policy 1234S`; `INS-JACOBRIIS` vs `INS-J4C0BR115` scores `0.84`, matching with an explicit `0.8` threshold), while differing pure-digit substitutions (`INS-1234` vs `INS-1284`) are rejected.

## Approximate matching (`~=`)

The `~=` operator adapts to the attribute being tested:

| Attribute type | Tolerance | Example |
| --- | --- | --- |
| Color (`color`, `fill_color`, `stroke_color`) | CIEDE2000 Delta-E `<= 20.0` | `text[color~=red]`, `rect[fill_color~="#ffcc00"]` |
| Position (`x0`, `x1`, `top`, `bottom`) | `+/- 0.5 * median_text_height` (fallback `12.0` if no text) | `text[top~=150]` |
| Size / extent (`size`, `linewidth`, `width`, `height`, `area`) | `+/- 10%` of the target value | `text[size~=12]` |
| Text (`text`) | OCR similarity `>= 0.85` | `text[text~="Total"]` |

## Color input formats

`color`, `fill_color`, and `stroke_color` accept any of the following formats when constructing elements:

- CSS named colors (`"red"`, `"navy"`, `"yellow"`) and hex (`"#f00"`, `"#cc2222"`).
- RGB strings (`"rgb(255, 0, 0)"`) or 3-element arrays in unit `[0.0, 1.0]` or `[0, 255]` range.
- Grayscale scalars (`0.5`) or 1-element arrays (`[1.0]`).
- CMYK 4-element arrays (`[0.0, 0.0, 0.0, 1.0]`).

Unrecognized color strings (for example PDF pattern names like `"P0"`) parse as unknown (`null`) instead of failing page construction, so you can still match them with `[!color]`.
