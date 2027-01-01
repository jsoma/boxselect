#!/usr/bin/env python3
"""Render the annotated tenement inspection figure used in README.md from live boxselect WASM boxes."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
SRC_PNG = ROOT / "demo" / "samples" / "tenement-inspection.png"
SRC_JSON = ROOT / "demo" / "samples" / "tenement-inspection.json"
OUT_PNG = ROOT / "assets" / "readme-example.png"
FONT_PATH = "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"

CROP_BOTTOM_PT = 558.0


def draw_dashed_rect(
    draw: ImageDraw.ImageDraw,
    box: tuple[float, float, float, float],
    color: tuple[int, int, int, int],
    width: int,
    dash: int = 18,
    gap: int = 12,
) -> None:
    x0, y0, x1, y1 = box
    x = x0
    while x < x1:
        draw.line([(x, y0), (min(x + dash, x1), y0)], fill=color, width=width)
        draw.line([(x, y1), (min(x + dash, x1), y1)], fill=color, width=width)
        x += dash + gap
    y = y0
    while y < y1:
        draw.line([(x0, y), (x0, min(y + dash, y1))], fill=color, width=width)
        draw.line([(x1, y), (x1, min(y + dash, y1))], fill=color, width=width)
        y += dash + gap


def draw_badge(
    draw: ImageDraw.ImageDraw,
    cx: float,
    cy: float,
    radius: float,
    label: str,
    fill: tuple[int, int, int, int],
    font: ImageFont.FreeTypeFont,
) -> None:
    halo = radius + 4.5
    draw.ellipse((cx - halo, cy - halo, cx + halo, cy + halo), fill=(255, 255, 255, 245))
    draw.ellipse((cx - radius, cy - radius, cx + radius, cy + radius), fill=fill)
    bbox = draw.textbbox((0, 0), label, font=font)
    tx = cx - (bbox[2] - bbox[0]) / 2.0 - bbox[0]
    ty = cy - (bbox[3] - bbox[1]) / 2.0 - bbox[1]
    draw.text((tx, ty), label, font=font, fill=(255, 255, 255, 255))


def main() -> None:
    sample = json.loads(SRC_JSON.read_text(encoding="utf-8"))

    node_code = f"""
import fs from "node:fs";
import {{ initSync, Page }} from {json.dumps(str(ROOT / "demo" / "pkg" / "boxselect.js"))};
initSync({{ module: fs.readFileSync({json.dumps(str(ROOT / "demo" / "pkg" / "boxselect_bg.wasm"))}) }});
const d = JSON.parse(fs.readFileSync({json.dumps(str(SRC_JSON))}, "utf8"));
const page = Page.fromElements(d.elements, d.width, d.height);
const out = {{
  r1: Array.from(page.selectIndices('rect:has(> text[color~=red])')).map(i => d.elements[i].bbox),
  r2: Array.from(page.selectIndices('rect > text[color~=red]')).map(i => d.elements[i].bbox),
  r3: Array.from(page.selectIndices('text:ocr("New Y0rk, N.Y.")')).map(i => d.elements[i].bbox),
  r4: Array.from(page.find('text:contains("Summary:")').below({{ until: 'line[linewidth=2]', includeSource: false, includeEndpoint: false }}).bbox),
  r5: Array.from(page.selectIndices('text[size=max()]')).map(i => d.elements[i].bbox),
  r6: Array.from(page.selectIndices('rect:has(> text:contains("Total")):innermost')).map(i => d.elements[i].bbox),
  r7_band: Array.from(page.find('text:contains("Violation Count:")').right({{ until: "text" }}).bbox),
  r7_text: Array.from(page.find('text:contains("Violation Count:")').right({{ until: "text" }}).selectIndices('text')).map(i => d.elements[i].bbox),
  id_prefix: Array.from(page.selectIndices('text:starts-with("INS-")')).map(i => d.elements[i].text),
  page_rx: Array.from(page.selectIndices('text:regex("Page \\\\d+ of \\\\d+")')).map(i => d.elements[i].text),
}};
console.log(JSON.stringify(out));
"""
    res = subprocess.run(["node", "--input-type=module", "-e", node_code], check=True, capture_output=True, text=True)
    boxes = json.loads(res.stdout)
    for k in ("r1", "r2", "r3", "r5", "r6", "r7_text"):
        assert len(boxes[k]) == 1, f"{k} expected 1 hit, got {boxes[k]}"
    assert boxes["id_prefix"] == ["INS-J4C0BR115"], boxes["id_prefix"]
    assert boxes["page_rx"] == ["Page 1 of 1"], boxes["page_rx"]

    outer_rect = boxes["r1"][0]
    red_id = boxes["r2"][0]
    city_box = boxes["r3"][0]
    band_box = (16.0, boxes["r4"][1], 596.0, boxes["r4"][3])
    viol_box = boxes["r5"][0]
    total_box = boxes["r6"][0]
    right_text = boxes["r7_text"][0]

    base = Image.open(SRC_PNG).convert("RGBA")
    img_w, _ = base.size
    scale = img_w / float(sample["width"])
    crop_h = int(round(CROP_BOTTOM_PT * scale))
    base = base.crop((0, 0, img_w, crop_h))

    ss = 2
    s = scale * ss
    overlay = Image.new("RGBA", (img_w * ss, crop_h * ss), (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    badge_font = ImageFont.truetype(FONT_PATH, int(round(11.5 * s)))
    badge_r = 9.0 * s

    def rect_px(box, pad_pt: float = 0.0):
        return (
            (box[0] - pad_pt) * s,
            (box[1] - pad_pt) * s,
            (box[2] + pad_pt) * s,
            (box[3] + pad_pt) * s,
        )

    # 4. Emerald directional band
    band_px = rect_px(band_box)
    draw.rectangle(band_px, fill=(5, 150, 105, 24))
    draw_dashed_rect(draw, band_px, (5, 150, 105, 220), width=int(round(1.6 * s)), dash=int(7 * s), gap=int(5 * s))
    draw_badge(draw, 574.0 * s, ((band_box[1] + band_box[3]) / 2.0) * s, badge_r, "4", (5, 150, 105, 255), badge_font)

    # 1. Purple outer stamp box
    draw.rounded_rectangle(rect_px(outer_rect, 4.0), radius=4 * s, fill=(124, 58, 237, 18), outline=(124, 58, 237, 235), width=int(round(2.0 * s)))
    draw_badge(draw, (outer_rect[0] - 18.0) * s, ((outer_rect[1] + outer_rect[3]) / 2.0) * s, badge_r, "1", (124, 58, 237, 255), badge_font)

    # 2. Crimson red ID
    draw.rounded_rectangle(rect_px(red_id, 2.5), radius=3 * s, fill=(220, 38, 38, 34), outline=(220, 38, 38, 240), width=int(round(1.7 * s)))
    draw_badge(draw, (red_id[2] + 17.0) * s, ((red_id[1] + red_id[3]) / 2.0) * s, badge_r, "2", (220, 38, 38, 255), badge_font)

    # 3. Blue OCR city
    draw.rounded_rectangle(rect_px(city_box, 2.8), radius=3 * s, fill=(37, 99, 235, 30), outline=(37, 99, 235, 240), width=int(round(1.7 * s)))
    draw_badge(draw, (city_box[2] + 17.0) * s, ((city_box[1] + city_box[3]) / 2.0) * s, badge_r, "3", (37, 99, 235, 255), badge_font)

    # 5. Amber max size
    draw.rounded_rectangle(rect_px(viol_box, 3.0), radius=3 * s, fill=(217, 119, 6, 32), outline=(217, 119, 6, 240), width=int(round(1.7 * s)))
    draw_badge(draw, (viol_box[2] + 18.0) * s, ((viol_box[1] + viol_box[3]) / 2.0) * s, badge_r, "5", (217, 119, 6, 255), badge_font)

    # 6. Teal Total cell
    draw.rounded_rectangle(rect_px(total_box, 2.0), radius=3 * s, fill=(13, 148, 136, 26), outline=(13, 148, 136, 235), width=int(round(1.8 * s)))
    draw_badge(draw, (total_box[0] - 18.0) * s, ((total_box[1] + total_box[3]) / 2.0) * s, badge_r, "6", (13, 148, 136, 255), badge_font)

    # 7. Pink right(until="text").find("text") matched "6"
    draw.rounded_rectangle(rect_px(right_text, 2.8), radius=3 * s, fill=(219, 39, 119, 36), outline=(219, 39, 119, 240), width=int(round(1.8 * s)))
    draw_badge(draw, (right_text[2] + 17.0) * s, ((right_text[1] + right_text[3]) / 2.0) * s, badge_r, "7", (219, 39, 119, 255), badge_font)

    overlay_smooth = overlay.resize((img_w, crop_h), Image.Resampling.LANCZOS)
    composed = Image.alpha_composite(base, overlay_smooth).convert("RGB")
    framed = Image.new("RGB", (img_w + 2, crop_h + 2), (203, 213, 225))
    framed.paste(composed, (1, 1))

    OUT_PNG.parent.mkdir(parents=True, exist_ok=True)
    framed.save(OUT_PNG, format="PNG", optimize=True)
    print(f"Wrote {OUT_PNG} ({framed.size[0]}x{framed.size[1]}, {OUT_PNG.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
