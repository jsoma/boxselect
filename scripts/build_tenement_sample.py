#!/usr/bin/env python3
"""Generate the original Jacob Riis tenement inspection sample PDF, 2x PNG, and boxselect JSON."""

from __future__ import annotations

import json
from pathlib import Path

import pdfplumber
import pypdfium2 as pdfium

ROOT = Path(__file__).resolve().parent.parent
SAMPLES_DIR = ROOT / "demo" / "samples"
PDF_PATH = SAMPLES_DIR / "tenement-inspection.pdf"
PNG_PATH = SAMPLES_DIR / "tenement-inspection.png"
JSON_PATH = SAMPLES_DIR / "tenement-inspection.json"

PAGE_W = 612.0
PAGE_H = 792.0


def _esc(s: str) -> str:
    return s.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def _y(top: float) -> float:
    return PAGE_H - top


def build_pdf_bytes() -> bytes:
    ops: list[str] = []

    def text(x: float, top: float, s: str, *, font: str = "F1", size: float = 10.0, rgb=(0.0, 0.0, 0.0)) -> None:
        baseline = _y(top + size * 0.80)
        ops.append(
            f"BT /{font} {size:.2f} Tf {rgb[0]:.3f} {rgb[1]:.3f} {rgb[2]:.3f} rg {x:.2f} {baseline:.2f} Td ({_esc(s)}) Tj ET"
        )

    def rect(x0: float, top: float, x1: float, bottom: float, *, stroke=(0.15, 0.15, 0.15), fill=None, lw: float = 0.6) -> None:
        y = _y(bottom)
        w = x1 - x0
        h = bottom - top
        parts = ["q", f"{lw:.2f} w"]
        if fill is not None:
            parts.append(f"{fill[0]:.3f} {fill[1]:.3f} {fill[2]:.3f} rg")
        if stroke is not None:
            parts.append(f"{stroke[0]:.3f} {stroke[1]:.3f} {stroke[2]:.3f} RG")
        parts.append(f"{x0:.2f} {y:.2f} {w:.2f} {h:.2f} re")
        parts.append("B" if (fill and stroke) else ("f" if fill else "S"))
        parts.append("Q")
        ops.append(" ".join(parts))

    def hline(x0: float, x1: float, top: float, *, stroke=(0.0, 0.0, 0.0), lw: float = 2.0) -> None:
        y = _y(top)
        ops.append(f"q {lw:.2f} w {stroke[0]:.3f} {stroke[1]:.3f} {stroke[2]:.3f} RG {x0:.2f} {y:.2f} m {x1:.2f} {y:.2f} l S Q")

    def checkbox(cx: float, cy: float, checked: bool) -> None:
        s = 4.0
        rect(cx - s, cy - s, cx + s, cy + s, stroke=(0.1, 0.1, 0.1), lw=0.75)
        if checked:
            y_top = _y(cy - s)
            y_bot = _y(cy + s)
            ops.append(
                f"q 0.9 w 0.1 0.1 0.1 RG {cx - s:.2f} {y_top:.2f} m {cx + s:.2f} {y_bot:.2f} l "
                f"{cx - s:.2f} {y_bot:.2f} m {cx + s:.2f} {y_top:.2f} l S Q"
            )

    # Top-right boxed stamp: rect:has(> text[color~=red]) and rect > text[color~=red]
    rect(370.0, 28.0, 560.0, 68.0, stroke=(0.05, 0.05, 0.05), lw=0.9)
    text(381.0, 36.0, "Tenement Housing Inspection Bureau", font="F1", size=8.5, rgb=(0.08, 0.08, 0.08))
    text(381.0, 49.5, "INS-J4C0BR115", font="F2", size=9.5, rgb=(0.86, 0.14, 0.14))

    # Top-left metadata with tight natural spacing between bold label and regular value
    # Exact Helvetica-Bold 10pt widths: "Property:" ~ 44.5pt, "Date:" ~ 25.0pt, "Violation Count:" ~ 77.2pt
    text(50.0, 74.0, "Property:", font="F2", size=10.0)
    text(98.5, 74.0, "Mulberry Bend Tenement #47", font="F1", size=10.0)
    text(239.0, 74.0, "New York, N.Y.", font="F1", size=10.0, rgb=(0.45, 0.45, 0.45))

    text(50.0, 94.0, "Date:", font="F2", size=10.0)
    text(79.0, 94.0, "May 14, 1890", font="F1", size=10.0)

    text(50.0, 114.0, "Violation Count:", font="F2", size=10.0)
    text(131.5, 114.0, "6", font="F1", size=10.0)

    # Summary paragraph (targeted by page.below('text:contains("Summary:")', until='line[linewidth=2]'))
    text(50.0, 139.0, "Summary:", font="F2", size=10.0)
    summary_lines = [
        "Rear courtyard shafts measure less than thirty inches across, admitting neither",
        "direct sunlight nor steady air into twelve interior sleeping rooms. Wooden",
        "stair treads on the third and fourth landings are splintered and unlit after",
        "dusk. Basement cistern overflow has pooled across the main cellar passage",
        "since April; landlord notified twice without documented repair.",
    ]
    for idx, line in enumerate(summary_lines):
        text(50.0, 159.0 + idx * 16.0, line, font="F1", size=10.0, rgb=(0.1, 0.1, 0.1))

    # 2pt horizontal rule
    hline(50.0, 560.0, 258.0, stroke=(0.0, 0.0, 0.0), lw=2.0)

    # Largest font on the page: text[size=max()]
    text(50.0, 276.0, "Violations", font="F2", size=13.5, rgb=(0.0, 0.0, 0.0))

    # Violations table with bordered cell rects and clean bold Total row
    cols = [50.0, 108.0, 396.0, 474.0, 560.0]
    row_top = 300.0
    row_h = 22.0
    headers = ("Code", "Description", "Severity", "Repeat?")
    for c_idx, h in enumerate(headers):
        rect(cols[c_idx], row_top, cols[c_idx + 1], row_top + row_h, fill=(0.95, 0.96, 0.98), stroke=(0.25, 0.25, 0.25), lw=0.6)
        text(cols[c_idx] + 6.0, row_top + 6.0, h, font="F2", size=9.5)

    rows = [
        ("TH-104", "Interior sleeping rooms lacking exterior window or vent.", "Critical", True),
        ("TH-211", "Unlit stairwell and broken handrail on fourth landing.", "Serious", True),
        ("TH-308", "Standing sewage and damp rot along cellar walls.", "Critical", True),
        ("TH-415", "Fire escape ladder blocked by coal bins and crates.", "Critical", False),
        ("TH-502", "Shared hallway water tap inoperable above floor two.", "Serious", False),
        ("TH-619", "Roof skylight cracked with active rain leak into hall.", "Serious", False),
    ]
    for r_idx, row in enumerate(rows):
        y0 = row_top + (r_idx + 1) * row_h
        y1 = y0 + row_h
        for c_idx in range(4):
            rect(cols[c_idx], y0, cols[c_idx + 1], y1, stroke=(0.3, 0.3, 0.3), lw=0.55)
            if c_idx == 3:
                checkbox((cols[c_idx] + cols[c_idx + 1]) / 2.0, (y0 + y1) / 2.0, bool(row[c_idx]))
            else:
                text(cols[c_idx] + 6.0, y0 + 6.0, str(row[c_idx]), font="F1", size=9.2, rgb=(0.1, 0.1, 0.1))

    # Clean bold Total row (no parenthetical summary clutter)
    ty0 = row_top + (len(rows) + 1) * row_h
    ty1 = ty0 + row_h
    total_vals = ("Total", "", "", "3 / 6")
    for c_idx, val in enumerate(total_vals):
        rect(cols[c_idx], ty0, cols[c_idx + 1], ty1, fill=(0.96, 0.96, 0.96), stroke=(0.2, 0.2, 0.2), lw=0.65)
        if val:
            tx = (cols[c_idx] + cols[c_idx + 1]) / 2.0 - 9.5 if c_idx == 3 else cols[c_idx] + 6.0
            text(tx, ty0 + 6.0, val, font="F2", size=9.5, rgb=(0.05, 0.05, 0.05))

    # Footer matching text:regex("Page \d+ of \d+")
    text(50.0, 524.0, "Tenement Housing Inspection Bureau", font="F1", size=8.0, rgb=(0.45, 0.45, 0.45))
    text(514.0, 524.0, "Page 1 of 1", font="F1", size=8.0, rgb=(0.45, 0.45, 0.45))

    stream = "\n".join(ops).encode("latin-1")
    objs = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        f"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.0f} {PAGE_H:.0f}] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>\nendobj\n".encode("ascii"),
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
        b"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>\nendobj\n",
        f"6 0 obj\n<< /Length {len(stream)} >>\nstream\n".encode("ascii") + stream + b"\nendstream\nendobj\n",
    ]
    out = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for obj in objs:
        offsets.append(len(out))
        out.extend(obj)
    xref_pos = len(out)
    out.extend(f"xref\n0 {len(offsets)}\n0000000000 65535 f \n".encode("ascii"))
    for off in offsets[1:]:
        out.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    out.extend(f"trailer\n<< /Size {len(offsets)} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode("ascii"))
    return bytes(out)


def _norm_color(raw):
    if raw is None:
        return None
    if isinstance(raw, (int, float)):
        return [round(float(raw), 4)]
    if isinstance(raw, (list, tuple)):
        return [round(float(c), 4) for c in raw]
    return None


def main() -> None:
    SAMPLES_DIR.mkdir(parents=True, exist_ok=True)
    PDF_PATH.write_bytes(build_pdf_bytes())

    doc = pdfium.PdfDocument(str(PDF_PATH))
    pil_img = doc[0].render(scale=2.0).to_pil()
    pil_img.save(PNG_PATH, format="PNG", optimize=True)
    doc.close()

    elements = []
    with pdfplumber.open(str(PDF_PATH)) as pdf:
        p = pdf.pages[0]
        words = p.extract_words(
            keep_blank_chars=True,
            x_tolerance=3,
            use_text_flow=False,
            extra_attrs=["fontname", "size", "non_stroking_color"],
        )
        for w in words:
            fname = w.get("fontname") or ""
            elements.append(
                {
                    "kind": "text",
                    "bbox": [round(float(w["x0"]), 2), round(float(w["top"]), 2), round(float(w["x1"]), 2), round(float(w["bottom"]), 2)],
                    "text": w["text"],
                    "font": fname,
                    "size": round(float(w["size"]), 2),
                    "bold": "Bold" in fname,
                    "italic": ("Oblique" in fname or "Italic" in fname),
                    "color": _norm_color(w.get("non_stroking_color")),
                    "source": "native",
                    "confidence": 1.0,
                    "attrs": {},
                }
            )
        for r in p.rects:
            elements.append(
                {
                    "kind": "rect",
                    "bbox": [round(float(r["x0"]), 2), round(float(r["top"]), 2), round(float(r["x1"]), 2), round(float(r["bottom"]), 2)],
                    "color": _norm_color(r.get("non_stroking_color")) if r.get("fill") else None,
                    "stroke_color": _norm_color(r.get("stroking_color")) if r.get("stroke") else None,
                    "filled": bool(r.get("fill")),
                    "stroked": bool(r.get("stroke")),
                    "linewidth": round(float(r.get("linewidth") or 0.0), 2),
                    "attrs": {},
                }
            )
        for l in p.lines:
            elements.append(
                {
                    "kind": "line",
                    "bbox": [round(float(l["x0"]), 2), round(float(l["top"]), 2), round(float(l["x1"]), 2), round(float(l["bottom"]), 2)],
                    "stroke_color": _norm_color(l.get("stroking_color")),
                    "filled": False,
                    "stroked": True,
                    "linewidth": round(float(l.get("linewidth") or 0.0), 2),
                    "source": "line",
                    "attrs": {},
                }
            )

    payload = {
        "id": "tenement-inspection",
        "label": "tenement-inspection.pdf (p1)",
        "subtitle": "Tenement Housing Inspection (INS-J4C0BR115) - boxed red ID, summary band, 2pt rule & Total row",
        "width": PAGE_W,
        "height": PAGE_H,
        "image": "samples/tenement-inspection.png",
        "defaultQuery": "rect > text[color~=red]",
        "presets": [
            {"label": "Box with red ID", "query": "rect:has(> text[color~=red])"},
            {"label": "Red ID inside box", "query": "rect > text[color~=red]"},
            {"label": "OCR typo match", "query": 'text:ocr("New Y0rk, N.Y.")'},
            {"label": "OCR on ID", "query": 'text:ocr("INS-JACOBRIIS")'},
            {"label": "Largest font", "query": "text[size=max()]"},
            {"label": "Total cell", "query": 'rect:has(> text:contains("Total")):innermost'},
            {"label": "Thick rule", "query": "line[linewidth=2]"},
        ],
        "elements": elements,
    }
    JSON_PATH.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    print(f"Generated {PDF_PATH.name} ({PDF_PATH.stat().st_size}B), {PNG_PATH.name} ({pil_img.size}), {len(elements)} elements")


if __name__ == "__main__":
    main()
