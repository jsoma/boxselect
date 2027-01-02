#!/usr/bin/env python3
"""Generate the two multi-page, two-column README flow figures in assets/ matching
assets/readme-example.png using live boxselect WASM coordinates."""

from __future__ import annotations

import json
import math
import subprocess
import tempfile
from pathlib import Path

import pymupdf
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FIG1_OUT = ROOT / "assets" / "readme-flow-columns.png"
FIG2_OUT = ROOT / "assets" / "readme-flow-sections.png"

FONT_BOLD = "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"

PAGE_W = 612.0
PAGE_H = 524.0

MARGIN_TOP = 50.0
MARGIN_BOTTOM = 50.0
MARGIN_X = 22.0
COL_GUTTER = 22.0


def build_bulletin_pdf(out_path: Path) -> None:
    doc = pymupdf.open()

    def add_chrome(page: pymupdf.Page, page_num: int, total_pages: int) -> None:
        # Running header inside top margin (0..50)
        page.insert_text(
            (32, 18),
            "Tenement Housing Inspection Bureau  |  District 4",
            fontsize=8.0,
            fontname="helv",
            color=(0.45, 0.48, 0.52),
        )
        page.insert_text(
            (540, 18),
            "May 1890",
            fontsize=8.0,
            fontname="helv",
            color=(0.45, 0.48, 0.52),
        )
        page.draw_line((32, 26), (580, 26), color=(0.80, 0.83, 0.87), width=0.6)

        # Running footer inside bottom margin (474..524)
        page.draw_line((32, 498), (580, 498), color=(0.80, 0.83, 0.87), width=0.6)
        page.insert_text(
            (32, 511),
            "Municipal Archives  |  Lower East Side Field Report",
            fontsize=8.0,
            fontname="helv",
            color=(0.45, 0.48, 0.52),
        )
        page.insert_text(
            (534, 511),
            f"Page {page_num} of {total_pages}",
            fontsize=8.0,
            fontname="helv",
            color=(0.45, 0.48, 0.52),
        )

    def draw_col_lines(
        page: pymupdf.Page,
        x: float,
        y_start: float,
        items: list[tuple[str, str]],
    ) -> float:
        y = y_start
        for kind, txt in items:
            if kind == "head":
                page.insert_text((x, y), txt, fontsize=11.0, fontname="hebo", color=(0.06, 0.08, 0.12))
                y += 17.0
            elif kind == "meta":
                page.insert_text((x, y), txt, fontsize=8.8, fontname="hebo", color=(0.35, 0.39, 0.45))
                y += 15.0
            elif kind == "body":
                page.insert_text((x, y), txt, fontsize=9.6, fontname="helv", color=(0.12, 0.14, 0.18))
                y += 14.5
            elif kind == "gap":
                y += float(txt)
        return y

    # ---------------- Page 1 ----------------
    p1 = doc.new_page(width=PAGE_W, height=PAGE_H)
    add_chrome(p1, 1, 2)

    # Full-width banner (largest text in the document -> text[size=max()])
    p1.insert_text(
        (36, 74),
        "Monthly District Inspection Bulletin",
        fontsize=15.5,
        fontname="hebo",
        color=(0.05, 0.07, 0.10),
    )

    col_left_x = 36.0
    col_right_x = 328.0

    p1_col1 = [
        ("head", "Article 1: Mulberry Bend"),
        ("meta", "INS-104  |  47 Mulberry St.  |  6 Violations"),
        ("gap", "3"),
        ("body", "Inspectors visited the rear tenement block"),
        ("body", "along Mulberry Bend at dawn on May 14."),
        ("body", "Courtyard air shafts measure under thirty"),
        ("body", "inches across, leaving twelve interior"),
        ("body", "sleeping rooms without light or draft."),
        ("gap", "8"),
        ("body", "Wooden stair treads on the third and"),
        ("body", "fourth landings are splintered and unlit"),
        ("body", "after dusk. Handrails on the upper flight"),
        ("body", "have pulled loose from the plaster wall."),
        ("gap", "8"),
        ("body", "In the cellar, cistern overflow has pooled"),
        ("body", "across the main coal passage since April."),
        ("body", "Tenants report standing water after every"),
        ("body", "heavy rain; landlord cited twice in March"),
        ("body", "with no documented masonry repair."),
        ("gap", "8"),
        ("body", "Hallway water taps above the second floor"),
        ("body", "remain inoperable, forcing families on the"),
        ("body", "upper stories to haul pails from the yard"),
        ("body", "pump before daybreak."),
    ]
    draw_col_lines(p1, col_left_x, 106.0, p1_col1)

    p1_col2 = [
        ("body", "Roof skylight glazing is cracked above the"),
        ("body", "west stairwell, letting rainwater drip onto"),
        ("body", "the top landing. Re-inspection ordered for"),
        ("body", "June 1 with structural fine notice posted."),
        ("gap", "8"),
        ("body", "Fire escape landings on floors two and"),
        ("body", "three were cleared of coal bins during the"),
        ("body", "visit; compliance verified by deputy clerk."),
        ("gap", "30"),
        ("head", "Article 2: Baxter Street"),
        ("meta", "INS-219  |  82 Baxter St.  |  4 Violations"),
        ("gap", "3"),
        ("body", "Front and rear brick buildings share a"),
        ("body", "narrow alley obstructed by timber crates"),
        ("body", "and rag-sorting carts. Ground-floor baker"),
        ("body", "ovens vent directly beneath the first-floor"),
        ("body", "sleeping windows without a brick flue."),
        ("gap", "8"),
        ("body", "Basement drainage grates are choked with"),
        ("body", "ash and refuse. Two cellar rooms remain"),
        ("body", "occupied despite the April condemnation"),
        ("body", "order posted on the street door."),
    ]
    draw_col_lines(p1, col_right_x, 106.0, p1_col2)

    # ---------------- Page 2 ----------------
    p2 = doc.new_page(width=PAGE_W, height=PAGE_H)
    add_chrome(p2, 2, 2)

    p2_col1 = [
        ("body", "Inspectors recorded damp rot along the"),
        ("body", "north foundation wall and cracked mortar"),
        ("body", "around the cellar entrance lintel. Owner"),
        ("body", "summoned to the sanitary board hearing"),
        ("body", "scheduled for May 28 at City Hall."),
        ("gap", "8"),
        ("body", "Upper hallway gas jets lacked glass globes"),
        ("body", "and remained unlit at 8 p.m. check; building"),
        ("body", "agent fined $25 under Section 14."),
        ("gap", "30"),
        ("head", "Article 3: Mott Street"),
        ("meta", "INS-308  |  19 Mott St.  |  3 Violations"),
        ("gap", "3"),
        ("body", "Five-story brick front house inspected on"),
        ("body", "May 16 following tenant petition. Stairwell"),
        ("body", "walls were recently whitewashed, and the"),
        ("body", "yard privy was connected to the street"),
        ("body", "sewer earlier this spring."),
        ("gap", "8"),
        ("body", "Remaining defects concern the rear iron"),
        ("body", "fire escape ladder, whose drop-bar is rusted"),
        ("body", "shut at the second-story balcony, and two"),
        ("body", "broken sash cords on the fourth-floor hall"),
        ("body", "ventilation window."),
    ]
    draw_col_lines(p2, col_left_x, 72.0, p2_col1)

    p2_col2 = [
        ("body", "Roof bulkheads were unlocked and clear of"),
        ("body", "storage, meeting fire code standards. Water"),
        ("body", "pressure reached the fifth-floor sink during"),
        ("body", "afternoon testing."),
        ("gap", "8"),
        ("body", "Agent agreed to replace the rusted ladder"),
        ("body", "hinge and sash cords within ten days;"),
        ("body", "follow-up check set for May 27."),
        ("gap", "20"),
        ("meta", "District 4 Monthly Totals (May 1890)"),
        ("gap", "4"),
        ("body", "Buildings inspected: 3"),
        ("body", "Open violations: 13  (5 Critical, 8 Serious)"),
        ("body", "Re-inspections scheduled: 3"),
    ]
    draw_col_lines(p2, col_right_x, 72.0, p2_col2)

    doc.save(out_path)
    doc.close()


def query_live_boxes(pdf_path: Path) -> dict:
    node_code = f"""
import fs from "node:fs";
import {{ initSync, open }} from {json.dumps(str(ROOT / "demo" / "pkg" / "boxselect.js"))};
initSync({{ module: fs.readFileSync({json.dumps(str(ROOT / "demo" / "pkg" / "boxselect_bg.wasm"))}) }});
const doc = open(fs.readFileSync({json.dumps(str(pdf_path))}));
const margined = doc.margins({{ top: {MARGIN_TOP}, bottom: {MARGIN_BOTTOM}, left: {MARGIN_X}, right: {MARGIN_X} }});
const title = margined.find("text[size=max()]");
const body = title.below({{ offset: 8 }}).columns(2, {COL_GUTTER});
const parts = body.parts.map(r => ({{ pageIndex: r.page.pageIndex, bbox: Array.from(r.bbox) }}));
const sections = body.sections('text:starts-with("Article")').map(sec => {{
  const heading = sec.find('text:starts-with("Article")');
  const secParts = sec.parts.map(r => ({{ pageIndex: r.page.pageIndex, bbox: Array.from(r.bbox) }}));
  const texts = sec.findAll("text").map(m => m.text);
  return {{
    headingText: heading ? heading.text : null,
    headingPage: heading ? heading.pageIndex : null,
    headingBbox: heading ? Array.from(heading.bbox) : null,
    parts: secParts,
    firstText: texts[0],
    lastText: texts[texts.length - 1],
    count: texts.length,
  }};
}});
console.log(JSON.stringify({{
  titleText: title.text,
  titlePage: title.pageIndex,
  titleBbox: Array.from(title.bbox),
  parts,
  sections,
}}));
"""
    res = subprocess.run(
        ["node", "--input-type=module", "-e", node_code],
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(res.stdout)


def draw_dashed_rect(
    draw: ImageDraw.ImageDraw,
    box: tuple[float, float, float, float],
    color: tuple[int, int, int, int],
    width: int,
    dash: int,
    gap: int,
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
    halo = radius + 4.0
    draw.ellipse((cx - halo, cy - halo, cx + halo, cy + halo), fill=(255, 255, 255, 248))
    draw.ellipse((cx - radius, cy - radius, cx + radius, cy + radius), fill=fill)
    bbox = draw.textbbox((0, 0), label, font=font)
    tx = cx - (bbox[2] - bbox[0]) / 2.0 - bbox[0]
    ty = cy - (bbox[3] - bbox[1]) / 2.0 - bbox[1]
    draw.text((tx, ty), label, font=font, fill=(255, 255, 255, 255))


def sample_cubic(
    p0: tuple[float, float],
    p1: tuple[float, float],
    p2: tuple[float, float],
    p3: tuple[float, float],
    steps: int = 44,
) -> list[tuple[float, float]]:
    pts = []
    for i in range(steps + 1):
        t = i / steps
        mt = 1.0 - t
        x = (mt**3) * p0[0] + 3 * (mt**2) * t * p1[0] + 3 * mt * (t**2) * p2[0] + (t**3) * p3[0]
        y = (mt**3) * p0[1] + 3 * (mt**2) * t * p1[1] + 3 * mt * (t**2) * p2[1] + (t**3) * p3[1]
        pts.append((x, y))
    return pts


def draw_bottom_to_top_flow_arrow(
    draw: ImageDraw.ImageDraw,
    b_from: tuple[float, float, float, float],
    b_to: tuple[float, float, float, float],
    s: float,
    color: tuple[int, int, int, int],
    width: int,
    head_len: float,
    head_half_w: float,
) -> None:
    """Draw a smooth flowing connector starting inside the bottom of `b_from`, looping through
    the gutter or page gap, arching over the top, and entering inside the top of `b_to`."""
    w_from = b_from[2] - b_from[0]
    w_to = b_to[2] - b_to[0]

    x_exit = b_from[0] + 0.64 * w_from
    y_bot = b_from[3]
    x_mid = 0.5 * (b_from[2] + b_to[0])
    x_entry = b_to[0] + 0.30 * w_to
    y_top = b_to[1]

    inset = 6.0 * s
    pull = 46.0 * s
    shaft_lead = 26.0 * s

    bot_curve = sample_cubic(
        (x_exit, y_bot - inset),
        (x_exit, y_bot + pull),
        (x_mid, y_bot + pull),
        (x_mid, y_bot - shaft_lead),
        steps=44,
    )
    top_curve = sample_cubic(
        (x_mid, y_top + shaft_lead),
        (x_mid, y_top - pull),
        (x_entry, y_top - pull),
        (x_entry, y_top + inset - head_len * 0.55),
        steps=48,
    )

    pts = bot_curve + top_curve
    draw.line(pts, fill=color, width=width, joint="curve")

    r_dot = width * 0.95
    y_dot = y_bot - inset
    draw.ellipse((x_exit - r_dot, y_dot - r_dot, x_exit + r_dot, y_dot + r_dot), fill=color)

    tx, ty = top_curve[-4]
    lx, ly = top_curve[-1]
    ang = math.atan2(ly - ty, lx - tx)
    tip_x = lx + head_len * 0.65 * math.cos(ang)
    tip_y = ly + head_len * 0.65 * math.sin(ang)
    base_x = tip_x - head_len * math.cos(ang)
    base_y = tip_y - head_len * math.sin(ang)
    px = -math.sin(ang) * head_half_w
    py = math.cos(ang) * head_half_w

    draw.polygon(
        [(tip_x, tip_y), (base_x + px, base_y + py), (base_x - px, base_y - py)],
        fill=color,
    )


def render_page_images(pdf_path: Path, dpi: int = 144) -> list[Image.Image]:
    doc = pymupdf.open(pdf_path)
    imgs = []
    for p in doc:
        pix = p.get_pixmap(dpi=dpi, alpha=False)
        imgs.append(Image.frombytes("RGB", (pix.width, pix.height), pix.samples).convert("RGBA"))
    doc.close()
    return imgs


def make_spread_canvas(
    page_imgs: list[Image.Image],
) -> tuple[Image.Image, list[tuple[int, int]], float, int, int]:
    pw, ph = page_imgs[0].size
    scale = pw / PAGE_W
    pad_x = int(round(20 * scale))
    pad_top = int(round(32 * scale))
    pad_bot = int(round(18 * scale))
    gap_x = int(round(34 * scale))

    total_w = pad_x * 2 + pw * 2 + gap_x + 4
    total_h = pad_top + ph + pad_bot + 2

    canvas = Image.new("RGBA", (total_w, total_h), (248, 250, 252, 255))
    draw = ImageDraw.Draw(canvas)
    hdr_font = ImageFont.truetype(FONT_BOLD, int(round(11.5 * scale)))

    origins: list[tuple[int, int]] = []
    for idx, pimg in enumerate(page_imgs):
        ox = pad_x + idx * (pw + gap_x + 2)
        oy = pad_top
        draw.rectangle((ox - 1, oy - 1, ox + pw, oy + ph), outline=(203, 213, 225, 255), width=1)
        canvas.paste(pimg, (ox, oy))
        origins.append((ox, oy))

        label = f"Page {idx + 1}"
        lb = draw.textbbox((0, 0), label, font=hdr_font)
        lx = ox + (pw - (lb[2] - lb[0])) / 2.0 - lb[0]
        ly = oy - int(round(20 * scale)) - lb[1]
        draw.text((lx, ly), label, font=hdr_font, fill=(71, 85, 105, 255))

    return canvas, origins, scale, pw, ph


def shade_margins(
    draw: ImageDraw.ImageDraw,
    origins: list[tuple[int, int]],
    s: float,
    ss: int,
    pw: int,
    ph: int,
) -> None:
    fill = (148, 163, 184, 34)
    line_col = (148, 163, 184, 150)
    dash = int(round(5 * s))
    gap = int(round(4 * s))
    lw = max(1, int(round(1.0 * s)))
    for ox_base, oy_base in origins:
        ox = ox_base * ss
        oy = oy_base * ss
        w = pw * ss
        h = ph * ss
        mt = MARGIN_TOP * s
        mb = MARGIN_BOTTOM * s
        draw.rectangle((ox, oy, ox + w, oy + mt), fill=fill)
        draw.rectangle((ox, oy + h - mb, ox + w, oy + h), fill=fill)
        x = ox
        while x < ox + w:
            x2 = min(x + dash, ox + w)
            draw.line([(x, oy + mt), (x2, oy + mt)], fill=line_col, width=lw)
            draw.line([(x, oy + h - mb), (x2, oy + h - mb)], fill=line_col, width=lw)
            x += dash + gap


def render_fig1_columns(page_imgs: list[Image.Image], data: dict, out_path: Path) -> None:
    base, origins, scale, pw, ph = make_spread_canvas(page_imgs)
    ss = 2
    s = scale * ss
    overlay = Image.new("RGBA", (base.size[0] * ss, base.size[1] * ss), (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    badge_font = ImageFont.truetype(FONT_BOLD, int(round(11.5 * s)))
    badge_r = 9.5 * s

    shade_margins(draw, origins, s, ss, pw, ph)

    def pt_box(page_idx: int, bbox: list[float], pad_pt: float = 0.0) -> tuple[float, float, float, float]:
        ox, oy = origins[page_idx]
        return (
            ox * ss + (bbox[0] - pad_pt) * s,
            oy * ss + (bbox[1] - pad_pt) * s,
            ox * ss + (bbox[2] + pad_pt) * s,
            oy * ss + (bbox[3] + pad_pt) * s,
        )

    tb = pt_box(data["titlePage"], data["titleBbox"], pad_pt=3.0)
    draw.rounded_rectangle(
        tb,
        radius=3.5 * s,
        fill=(217, 119, 6, 30),
        outline=(217, 119, 6, 240),
        width=int(round(1.8 * s)),
    )

    col_palette = [
        ((37, 99, 235, 22), (37, 99, 235, 225), (37, 99, 235, 255)),
        ((13, 148, 136, 22), (13, 148, 136, 225), (13, 148, 136, 255)),
        ((124, 58, 237, 22), (124, 58, 237, 225), (124, 58, 237, 255)),
        ((5, 150, 105, 22), (5, 150, 105, 225), (5, 150, 105, 255)),
    ]

    part_boxes_px = []
    for idx, part in enumerate(data["parts"]):
        fill, stroke, solid = col_palette[idx]
        bx = pt_box(part["pageIndex"], part["bbox"], pad_pt=-1.0)
        part_boxes_px.append((part["pageIndex"], bx))
        draw.rectangle(bx, fill=fill)
        draw_dashed_rect(
            draw,
            bx,
            stroke,
            width=int(round(1.7 * s)),
            dash=int(round(7 * s)),
            gap=int(round(5 * s)),
        )
        draw_badge(draw, bx[2] - 15.0 * s, bx[1] + 15.0 * s, badge_r, str(idx + 1), solid, badge_font)

    arrow_col = (185, 28, 28, 248)
    aw = int(round(2.7 * s))
    hl = 13.0 * s
    hw = 7.5 * s
    draw_bottom_to_top_flow_arrow(draw, part_boxes_px[0][1], part_boxes_px[1][1], s, arrow_col, aw, hl, hw)
    draw_bottom_to_top_flow_arrow(draw, part_boxes_px[1][1], part_boxes_px[2][1], s, arrow_col, aw, hl, hw)
    draw_bottom_to_top_flow_arrow(draw, part_boxes_px[2][1], part_boxes_px[3][1], s, arrow_col, aw, hl, hw)

    overlay_smooth = overlay.resize(base.size, Image.Resampling.LANCZOS)
    composed = Image.alpha_composite(base, overlay_smooth).convert("RGB")
    framed = Image.new("RGB", (composed.size[0] + 2, composed.size[1] + 2), (203, 213, 225))
    framed.paste(composed, (1, 1))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    framed.save(out_path, format="PNG", optimize=True)
    print(f"Wrote {out_path} ({framed.size[0]}x{framed.size[1]}, {out_path.stat().st_size} bytes)")


def render_fig2_sections(page_imgs: list[Image.Image], data: dict, out_path: Path) -> None:
    base, origins, scale, pw, ph = make_spread_canvas(page_imgs)
    ss = 2
    s = scale * ss
    overlay = Image.new("RGBA", (base.size[0] * ss, base.size[1] * ss), (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    badge_font = ImageFont.truetype(FONT_BOLD, int(round(11.5 * s)))
    badge_r = 9.5 * s

    shade_margins(draw, origins, s, ss, pw, ph)

    def pt_box(page_idx: int, bbox: list[float], pad_pt: float = 0.0) -> tuple[float, float, float, float]:
        ox, oy = origins[page_idx]
        return (
            ox * ss + (bbox[0] - pad_pt) * s,
            oy * ss + (bbox[1] - pad_pt) * s,
            ox * ss + (bbox[2] + pad_pt) * s,
            oy * ss + (bbox[3] + pad_pt) * s,
        )

    sec_palette = [
        ((37, 99, 235, 24), (37, 99, 235, 230), (37, 99, 235, 255)),
        ((5, 150, 105, 24), (5, 150, 105, 230), (5, 150, 105, 255)),
        ((217, 119, 6, 24), (217, 119, 6, 230), (217, 119, 6, 255)),
    ]

    aw = int(round(2.6 * s))
    hl = 13.0 * s
    hw = 7.5 * s

    for s_idx, sec in enumerate(data["sections"]):
        fill, stroke, solid = sec_palette[s_idx]
        part_pxs = []
        for p in sec["parts"]:
            bx = pt_box(p["pageIndex"], p["bbox"], pad_pt=-2.5)
            part_pxs.append((p["pageIndex"], bx))
            draw.rectangle(bx, fill=fill)
            draw_dashed_rect(
                draw,
                bx,
                stroke,
                width=int(round(1.7 * s)),
                dash=int(round(7 * s)),
                gap=int(round(5 * s)),
            )

        hb = pt_box(sec["headingPage"], sec["headingBbox"], pad_pt=2.5)
        draw.rounded_rectangle(
            hb,
            radius=3.0 * s,
            fill=(solid[0], solid[1], solid[2], 32),
            outline=solid,
            width=int(round(1.8 * s)),
        )
        draw_badge(
            draw,
            part_pxs[0][1][2] - 15.0 * s,
            0.5 * (hb[1] + hb[3]),
            badge_r,
            str(s_idx + 1),
            solid,
            badge_font,
        )

        for k in range(len(part_pxs) - 1):
            _, b_a = part_pxs[k]
            _, b_b = part_pxs[k + 1]
            draw_bottom_to_top_flow_arrow(draw, b_a, b_b, s, solid, aw, hl, hw)

    overlay_smooth = overlay.resize(base.size, Image.Resampling.LANCZOS)
    composed = Image.alpha_composite(base, overlay_smooth).convert("RGB")
    framed = Image.new("RGB", (composed.size[0] + 2, composed.size[1] + 2), (203, 213, 225))
    framed.paste(composed, (1, 1))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    framed.save(out_path, format="PNG", optimize=True)
    print(f"Wrote {out_path} ({framed.size[0]}x{framed.size[1]}, {out_path.stat().st_size} bytes)")


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        pdf_path = Path(tmp) / "tenement-bulletin-2col.pdf"
        build_bulletin_pdf(pdf_path)
        data = query_live_boxes(pdf_path)
        assert len(data["parts"]) == 4
        assert len(data["sections"]) == 3
        assert [len(s["parts"]) for s in data["sections"]] == [2, 2, 2]
        page_imgs = render_page_images(pdf_path, dpi=144)
        render_fig1_columns(page_imgs, data, FIG1_OUT)
        render_fig2_sections(page_imgs, data, FIG2_OUT)


if __name__ == "__main__":
    main()
