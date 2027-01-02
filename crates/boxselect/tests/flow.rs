//! Tests for multi-page `Flow`, `FlowMatch`, and `StackedPage` (both zero-PDF and PDF-backed).
#![cfg(feature = "serde")]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use boxselect::{
    BBox, Columns, CrossSize, Element, Flow, FlowPart, Kind, Page, RegionOptions, SectionOptions,
    Selector,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct FlowSuite {
    cases: Vec<FlowCase>,
}

#[derive(Deserialize)]
struct FlowPageSpec {
    width: f64,
    height: f64,
    elements: Vec<Element>,
}

#[derive(Deserialize)]
struct MarginsSpec {
    #[serde(default)]
    top: f64,
    #[serde(default)]
    bottom: f64,
    #[serde(default)]
    left: f64,
    #[serde(default)]
    right: f64,
}

#[derive(Deserialize, Default)]
struct DirOptsSpec {
    until: Option<String>,
    size: Option<f64>,
    cross_size: Option<String>,
    include_source: Option<bool>,
    include_endpoint: Option<bool>,
    offset: Option<f64>,
}

#[derive(Deserialize)]
struct ExpectedHit {
    segment: usize,
    index: usize,
    text: String,
}

#[derive(Deserialize)]
struct ColumnsSpec {
    count: Option<usize>,
    cuts: Option<Vec<f64>>,
    #[serde(default)]
    gutter: f64,
}

#[derive(Deserialize)]
struct SectionsSpec {
    start: String,
    end: Option<String>,
    include_start: Option<bool>,
    include_end: Option<bool>,
}

#[derive(Deserialize)]
struct FlowCase {
    name: String,
    pages: Vec<FlowPageSpec>,
    margins: Option<MarginsSpec>,
    columns: Option<ColumnsSpec>,
    sections: Option<SectionsSpec>,
    anchor_query: Option<String>,
    direction: Option<String>,
    direction_options: Option<DirOptsSpec>,
    query: String,
    expected: Option<Vec<ExpectedHit>>,
    expected_sections: Option<Vec<Vec<String>>>,
}

#[test]
fn run_flow_json_compliance_suite() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../compliance/flow/flow_cases.json");
    if !path.exists() {
        return;
    }
    let raw = fs::read_to_string(&path).expect("read flow_cases.json");
    let suite: FlowSuite = serde_json::from_str(&raw).expect("parse flow_cases.json");
    assert!(!suite.cases.is_empty());

    for case in suite.cases {
        let pages: Vec<Arc<Page>> = case
            .pages
            .into_iter()
            .map(|p| Arc::new(Page::new(p.elements, Some(p.width), Some(p.height)).unwrap()))
            .collect();
        let mut flow = Flow::from_pages(pages);
        if let Some(m) = case.margins {
            flow = flow
                .margins(m.top, m.bottom, m.left, m.right)
                .unwrap_or_else(|e| panic!("{}: margins error: {e}", case.name));
        }
        if let Some(c) = case.columns {
            let col_spec = match (c.count, c.cuts) {
                (Some(n), None) => Columns::Count(n),
                (None, Some(xs)) => Columns::Cuts(xs),
                _ => panic!("{}: columns needs count or cuts", case.name),
            };
            flow = flow
                .columns(col_spec, c.gutter)
                .unwrap_or_else(|e| panic!("{}: columns error: {e}", case.name));
        }
        if let Some(anchor_q) = case.anchor_query {
            let anchor_sel = Selector::parse(&anchor_q).unwrap();
            let hit = flow
                .find(&anchor_sel)
                .unwrap()
                .unwrap_or_else(|| panic!("{}: anchor not found", case.name));
            let spec = case.direction_options.unwrap_or_default();
            let opts = RegionOptions {
                until: spec.until.map(|u| Selector::parse(&u).unwrap()),
                size: spec.size,
                cross_size: spec.cross_size.map(|s| s.parse::<CrossSize>().unwrap()),
                include_source: spec.include_source.unwrap_or(false),
                include_endpoint: spec.include_endpoint.unwrap_or(true),
                offset: spec.offset.unwrap_or(0.0),
            };
            flow = match case.direction.as_deref() {
                Some("below") => hit.below(&opts).unwrap(),
                Some("above") => hit.above(&opts).unwrap(),
                other => panic!("{}: unexpected direction {other:?}", case.name),
            };
        }

        let sel = Selector::parse(&case.query).unwrap();
        if let Some(sec_spec) = case.sections {
            let start_sel = Selector::parse(&sec_spec.start).unwrap();
            let opts = SectionOptions {
                end: sec_spec.end.map(|e| Selector::parse(&e).unwrap()),
                include_start: sec_spec.include_start.unwrap_or(true),
                include_end: sec_spec.include_end.unwrap_or(false),
                ..Default::default()
            };
            let secs = flow
                .sections(&start_sel, &opts)
                .unwrap_or_else(|e| panic!("{}: sections failed: {e}", case.name));
            let got: Vec<Vec<String>> = secs
                .iter()
                .map(|s| {
                    s.find_all(&sel)
                        .unwrap()
                        .into_iter()
                        .map(|h| h.element().text.clone().unwrap_or_default())
                        .collect()
                })
                .collect();
            let exp = case
                .expected_sections
                .unwrap_or_else(|| panic!("{}: missing expected_sections", case.name));
            assert_eq!(got, exp, "case {}", case.name);
        } else {
            let hits = flow
                .find_all(&sel)
                .unwrap_or_else(|e| panic!("{}: find_all failed: {e}", case.name));
            let got: Vec<(usize, usize, String)> = hits
                .iter()
                .map(|h| {
                    (
                        h.segment_index(),
                        h.index(),
                        h.element().text.clone().unwrap_or_default(),
                    )
                })
                .collect();
            let exp: Vec<(usize, usize, String)> = case
                .expected
                .unwrap_or_else(|| panic!("{}: missing expected", case.name))
                .into_iter()
                .map(|e| (e.segment, e.index, e.text))
                .collect();
            assert_eq!(got, exp, "case {}", case.name);
        }
    }
}

#[test]
fn flow_stack_and_locate_across_seam_and_line_clipping() {
    let p0 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(10.0, 10.0, 90.0, 22.0).unwrap(), "Header"),
                Element::text(BBox::new(10.0, 60.0, 90.0, 74.0).unwrap(), "Row 1"),
                Element::new(Kind::Line, BBox::new(0.0, 0.0, 0.0, 200.0).unwrap()),
                Element::text(BBox::new(10.0, 180.0, 90.0, 192.0).unwrap(), "Footer"),
            ],
            Some(200.0),
            Some(200.0),
        )
        .unwrap(),
    );
    let p1 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(10.0, 10.0, 90.0, 22.0).unwrap(), "Header"),
                Element::text(BBox::new(10.0, 60.0, 90.0, 74.0).unwrap(), "Row 2"),
                Element::new(Kind::Line, BBox::new(0.0, 0.0, 0.0, 200.0).unwrap()),
                Element::text(BBox::new(10.0, 180.0, 90.0, 192.0).unwrap(), "Footer"),
            ],
            Some(220.0),
            Some(200.0),
        )
        .unwrap(),
    );

    let flow = Flow::from_pages(vec![Arc::clone(&p0), Arc::clone(&p1)])
        .margins(40.0, 40.0, 0.0, 0.0)
        .unwrap();
    let stacked = flow.stack().unwrap();
    // Each segment is 120 pt tall (40..160), widths 200 and 220
    assert_eq!(stacked.width(), 220.0);
    assert_eq!(stacked.height(), 240.0);

    let texts = stacked.find_all(&Selector::parse("text").unwrap()).unwrap();
    let labels: Vec<&str> = texts
        .iter()
        .map(|m| m.element().text.as_deref().unwrap())
        .collect();
    assert_eq!(labels, vec!["Row 1", "Row 2"]);
    // Row 1 was at y=60..74 inside 40..160 -> stacked y=20..34
    assert_eq!(texts[0].bbox(), BBox::new(10.0, 20.0, 90.0, 34.0).unwrap());
    // Row 2 was at y=60..74 inside second segment -> stacked y=140..154
    assert_eq!(
        texts[1].bbox(),
        BBox::new(10.0, 140.0, 90.0, 154.0).unwrap()
    );

    // Vertical lines were clipped to segment height (0..120 and 120..240)
    let lines = stacked.find_all(&Selector::parse("line").unwrap()).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].bbox(), BBox::new(0.0, 0.0, 0.0, 120.0).unwrap());
    assert_eq!(lines[1].bbox(), BBox::new(0.0, 120.0, 0.0, 240.0).unwrap());

    // Locate a box spanning the seam (y=100..150 -> page 0 y=140..160, page 1 y=40..70)
    let seam_box = BBox::new(5.0, 100.0, 100.0, 150.0).unwrap();
    let located = stacked.locate(seam_box);
    assert_eq!(located.len(), 2);
    assert_eq!(
        located[0].region.bbox,
        BBox::new(5.0, 140.0, 100.0, 160.0).unwrap()
    );
    assert_eq!(
        located[1].region.bbox,
        BBox::new(5.0, 40.0, 100.0, 70.0).unwrap()
    );
    // flow.locate matches stacked.locate
    let located_flow = flow.locate(seam_box).unwrap();
    assert_eq!(located_flow.len(), 2);
    assert_eq!(located_flow[0].region.bbox, located[0].region.bbox);
    assert_eq!(located_flow[1].region.bbox, located[1].region.bbox);
}

#[test]
fn flow_margins_rejects_negative_and_concat_works() {
    let p0 = Arc::new(
        Page::new(
            vec![Element::text(
                BBox::new(10.0, 10.0, 80.0, 22.0).unwrap(),
                "P0",
            )],
            Some(100.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let p1 = Arc::new(
        Page::new(
            vec![Element::text(
                BBox::new(10.0, 10.0, 80.0, 22.0).unwrap(),
                "P1",
            )],
            Some(100.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let f0 = Flow::from_pages(vec![p0]);
    let f1 = Flow::from_pages(vec![p1]);
    assert!(f0.margins(-5.0, 0.0, 0.0, 0.0).is_err());

    let combined = f0.concat(&f1);
    assert_eq!(combined.len(), 2);
    let parts: Vec<FlowPart> = combined.parts().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].page.elements[0].text.as_deref(), Some("P0"));
    assert_eq!(parts[1].page.elements[0].text.as_deref(), Some("P1"));
}

#[cfg(feature = "pdf")]
#[test]
fn flow_multipage_pdf_queries_stack_and_render() {
    use boxselect::{OpenOptions, PdfDocument};

    let pdf_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/multipage.pdf");
    let doc = PdfDocument::open(&pdf_path, &OpenOptions::default()).unwrap();
    assert_eq!(doc.page_count(), 3);

    // Strip headers & footers lazily across all 3 pages
    let body = doc.margins(50.0, 50.0, 0.0, 0.0).unwrap();
    assert_eq!(body.len(), 3);
    assert!(body
        .find(&Selector::parse(r#"text:contains("Quarterly Report")"#).unwrap())
        .unwrap()
        .is_none());
    assert!(body
        .find(&Selector::parse(r#"text:contains("Page 1 of 3")"#).unwrap())
        .unwrap()
        .is_none());

    // Whole-flow aggregate finds "Appendix A" (24 pt) on page 2
    let biggest = body
        .find(&Selector::parse("text[size=max()]").unwrap())
        .unwrap()
        .expect("max size text");
    assert_eq!(biggest.page_index(), Some(2));
    assert_eq!(biggest.element().text.as_deref(), Some("Appendix A"));

    // Cross-page navigation: "Violations Table" on page 0 -> below until "End of Violations" on page 1
    let start = body
        .find(&Selector::parse(r#"text:contains("Violations Table")"#).unwrap())
        .unwrap()
        .expect("Violations Table");
    assert_eq!(start.page_index(), Some(0));

    let opts = RegionOptions {
        until: Some(Selector::parse(r#"text:contains("End of Violations")"#).unwrap()),
        include_source: false,
        include_endpoint: false,
        ..Default::default()
    };
    let table_flow = start.below(&opts).unwrap();
    let parts = table_flow.parts().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].page_index, Some(0));
    assert_eq!(parts[1].page_index, Some(1));

    // Red bold V-022 sits on page 1 inside table_flow
    let red_hit = table_flow
        .find(&Selector::parse(r#"text[color~=red]:bold:contains("V-022")"#).unwrap())
        .unwrap()
        .expect("V-022");
    assert_eq!(red_hit.page_index(), Some(1));
    let hit_img = red_hit.render(72.0).unwrap();
    assert!(hit_img.width > 0 && hit_img.height > 0);

    // Stacked page preserves PDF words, lines, and renders area across the page 0 -> page 1 seam
    let stacked = table_flow.stack().unwrap();
    assert!(stacked.has_pdf());
    let words = stacked.words().unwrap();
    assert!(words.iter().any(|w| w.text == "V-001"));
    assert!(words.iter().any(|w| w.text == "V-025"));
    assert!(!words.iter().any(|w| w.text == "Quarterly"));
    assert!(!words.iter().any(|w| w.text == "Appendix"));

    let seam_y = parts[0].region.bbox.height();
    let seam_box = BBox::new(50.0, seam_y - 30.0, 550.0, seam_y + 30.0).unwrap();
    let located = stacked.locate(seam_box);
    assert_eq!(located.len(), 2);
    assert_eq!(located[0].page_index, Some(0));
    assert_eq!(located[1].page_index, Some(1));

    let strip = stacked.render_area(seam_box, 72.0).unwrap();
    assert_eq!(strip.width, 500);
    assert_eq!(strip.height, 60);
    assert!(strip
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[0] < 240 || px[1] < 240 || px[2] < 240));

    // Lazy page slice: doc.pages_range(1, 3) skips page 0
    let tail = doc.pages_range(1, 3);
    assert_eq!(tail.len(), 2);
    let first_on_tail = tail
        .find(&Selector::parse(r#"text:contains("V-020")"#).unwrap())
        .unwrap()
        .expect("V-020");
    assert_eq!(first_on_tail.page_index(), Some(1));
}

#[cfg(feature = "pdf")]
#[test]
fn flow_laziness_page_index_and_stacked_render_regressions() {
    use boxselect::{CrossSize, OpenOptions, PdfDocument};

    let pdf_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/multipage.pdf");
    let doc = PdfDocument::open(&pdf_path, &OpenOptions::default()).unwrap();
    assert_eq!(doc.pages_loaded_count(), 0);

    // Building lazy slices, margins, and crops loads 0 pages
    let body = doc.pages_range(0, 3).margins(50.0, 50.0, 0.0, 0.0).unwrap();
    let _cropped = body.crop(BBox::new(0.0, 50.0, 612.0, 700.0).unwrap());
    assert_eq!(doc.pages_loaded_count(), 0);

    // Streaming find stopping on page 0 loads exactly 1 page
    let hit = body
        .find(&Selector::parse(r#"text:contains("Violations Table")"#).unwrap())
        .unwrap()
        .expect("Violations Table");
    assert_eq!(doc.pages_loaded_count(), 1);

    // Open-ended below() (both Full and Element cross_size) loads 0 additional pages
    let below_full = hit.below(&RegionOptions::default()).unwrap();
    assert_eq!(below_full.len(), 3);
    assert_eq!(doc.pages_loaded_count(), 1);
    let below_el = hit
        .below(&RegionOptions {
            cross_size: Some(CrossSize::Element),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(below_el.len(), 3);
    assert_eq!(doc.pages_loaded_count(), 1);

    // locate() for a box on page 0 stops before loading pages 1 and 2
    let before_locate = doc.pages_loaded_count();
    let loc = body
        .locate(BBox::new(50.0, 10.0, 200.0, 40.0).unwrap())
        .unwrap();
    assert_eq!(loc.len(), 1);
    assert_eq!(loc[0].page_index, Some(0));
    assert_eq!(doc.pages_loaded_count(), before_locate + 1);

    // Joining explicit PDF pages preserves their true page_index
    let p1 = Arc::new(doc.page(1).unwrap());
    let p2 = Arc::new(doc.page(2).unwrap());
    let joined = Flow::from_pages(vec![p1, p2]);
    let app = joined
        .find(&Selector::parse(r#"text:contains("Appendix A")"#).unwrap())
        .unwrap()
        .expect("Appendix A");
    assert_eq!(app.page_index(), Some(2));
    assert_eq!(app.segment_index(), 1);

    // Standalone element-only pages report page_index = None (not misleading 0)
    let plain = Arc::new(
        Page::new(
            vec![Element::text(
                BBox::new(0.0, 0.0, 50.0, 12.0).unwrap(),
                "Plain",
            )],
            Some(100.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let plain_hit = Flow::from_pages(vec![plain])
        .find(&Selector::parse("text").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(plain_hit.page_index(), None);

    // StackedPage::render_element renders an element on page 1 cleanly
    let stacked = body.stack().unwrap();
    let v22_idx = stacked
        .page
        .select_indices(&Selector::parse(r#"text:contains("V-022")"#).unwrap())
        .unwrap()[0];
    let img = stacked.render_element(v22_idx, 72.0).unwrap();
    assert!(img.width > 0 && img.height > 0);

    // Streaming `:first` / `:limit(n)` / `:nth(k)` does not load later pages
    let doc2 = PdfDocument::open(&pdf_path, &OpenOptions::default()).unwrap();
    let b2 = doc2.margins(50.0, 50.0, 0.0, 0.0).unwrap();
    let first_v = b2
        .find(&Selector::parse(r#"text:starts-with("V-"):first"#).unwrap())
        .unwrap()
        .expect("first V-");
    assert_eq!(first_v.page_index(), Some(0));
    assert_eq!(doc2.pages_loaded_count(), 1);
    let top3 = b2
        .find_all(&Selector::parse(r#"text:starts-with("V-"):limit(3)"#).unwrap())
        .unwrap();
    assert_eq!(top3.len(), 3);
    assert_eq!(doc2.pages_loaded_count(), 2);

    // StackedPage PDF lines exclude boundary rule when include_endpoint=false (#29363 blocker 3)
    let hdr = body
        .find(&Selector::parse(r#"text:contains("Violations Table")"#).unwrap())
        .unwrap()
        .unwrap();
    let to_rule = hdr
        .below(&RegionOptions {
            until: Some(Selector::parse("line").unwrap()),
            include_source: false,
            include_endpoint: false,
            ..Default::default()
        })
        .unwrap();
    let st_to_rule = to_rule.stack().unwrap();
    assert_eq!(
        st_to_rule
            .find_all(&Selector::parse("line").unwrap())
            .unwrap()
            .len(),
        0
    );
    assert_eq!(st_to_rule.lines().unwrap().len(), 0);
}

#[test]
fn flow_gemini_review_parity_and_cross_page_geometry_regressions() {
    // Blocker 1 (#29363): `>` evaluates per container matching single-page Page semantics
    let mut r1_a = Element::text(BBox::new(15.0, 15.0, 60.0, 25.0).unwrap(), "R1-A");
    r1_a.size = Some(10.0);
    let mut r1_b = Element::text(BBox::new(15.0, 30.0, 60.0, 44.0).unwrap(), "R1-B");
    r1_b.size = Some(14.0);
    let mut r2_a = Element::text(BBox::new(15.0, 115.0, 60.0, 131.0).unwrap(), "R2-A");
    r2_a.size = Some(16.0);
    let mut r2_b = Element::text(BBox::new(15.0, 135.0, 60.0, 155.0).unwrap(), "R2-B");
    r2_b.size = Some(20.0);
    let p_rects = Arc::new(
        Page::new(
            vec![
                Element::new(Kind::Rect, BBox::new(10.0, 10.0, 100.0, 60.0).unwrap()),
                r1_a,
                r1_b,
                Element::new(Kind::Rect, BBox::new(10.0, 110.0, 100.0, 160.0).unwrap()),
                r2_a,
                r2_b,
            ],
            Some(200.0),
            Some(200.0),
        )
        .unwrap(),
    );
    let f_rects = Flow::from_pages(vec![Arc::clone(&p_rects)]);
    for q in ["rect > text:first", "rect > text[size=max()]"] {
        let sel = Selector::parse(q).unwrap();
        let page_texts: Vec<String> = p_rects
            .find_all(&sel)
            .unwrap()
            .into_iter()
            .map(|m| m.element().text.clone().unwrap())
            .collect();
        let flow_texts: Vec<String> = f_rects
            .find_all(&sel)
            .unwrap()
            .into_iter()
            .map(|m| m.element().text.clone().unwrap())
            .collect();
        assert_eq!(flow_texts, page_texts, "parity mismatch for {q}");
    }

    // Blocker 2 (#29363): cross-page until="line" catches wide rules under cross_size="element"
    // and respects opts.offset when include_endpoint=false
    let wp0 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(20.0, 10.0, 80.0, 22.0).unwrap(), "Anchor"),
                Element::text(BBox::new(20.0, 50.0, 80.0, 62.0).unwrap(), "Val0"),
            ],
            Some(600.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let wp1 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(20.0, 10.0, 80.0, 22.0).unwrap(), "Val1"),
                Element::text(BBox::new(20.0, 42.0, 80.0, 48.0).unwrap(), "NearRule"),
                Element::new(Kind::Line, BBox::new(0.0, 50.0, 600.0, 50.0).unwrap()),
                Element::text(BBox::new(20.0, 70.0, 80.0, 82.0).unwrap(), "AfterRule"),
            ],
            Some(600.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let wf = Flow::from_pages(vec![wp0, wp1]);
    let w_anchor = wf
        .find(&Selector::parse(r#"text:contains("Anchor")"#).unwrap())
        .unwrap()
        .unwrap();
    let w_below = w_anchor
        .below(&RegionOptions {
            until: Some(Selector::parse("line").unwrap()),
            cross_size: Some(CrossSize::Element),
            include_source: false,
            include_endpoint: false,
            offset: 10.0,
            ..Default::default()
        })
        .unwrap();
    let w_texts: Vec<String> = w_below
        .find_all(&Selector::parse("text").unwrap())
        .unwrap()
        .into_iter()
        .map(|m| m.element().text.clone().unwrap())
        .collect();
    assert_eq!(w_texts, vec!["Val0", "Val1"]);

    // Blocker 4 (#29363): cross-page size measures from host far edge regardless of include_source
    let sp0 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(10.0, 60.0, 90.0, 80.0).unwrap(), "Anchor"),
                Element::text(BBox::new(10.0, 85.0, 90.0, 95.0).unwrap(), "P0-Tail"),
            ],
            Some(200.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let sp1 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(10.0, 5.0, 90.0, 15.0).unwrap(), "P1-Near"),
                Element::text(BBox::new(10.0, 40.0, 90.0, 50.0).unwrap(), "P1-Far"),
            ],
            Some(200.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let sf = Flow::from_pages(vec![sp0, sp1]);
    let s_anchor = sf
        .find(&Selector::parse(r#"text:contains("Anchor")"#).unwrap())
        .unwrap()
        .unwrap();
    let s_inc = s_anchor
        .below(&RegionOptions {
            size: Some(40.0),
            include_source: true,
            ..Default::default()
        })
        .unwrap();
    let s_inc_texts: Vec<String> = s_inc
        .find_all(&Selector::parse("text").unwrap())
        .unwrap()
        .into_iter()
        .map(|m| m.element().text.clone().unwrap())
        .collect();
    assert_eq!(s_inc_texts, vec!["Anchor", "P0-Tail", "P1-Near"]);

    // Non-blocking note: until at y=0 on page 2 with include_endpoint=false skips 0-height part
    let zp0 = Arc::new(
        Page::new(
            vec![Element::text(
                BBox::new(10.0, 20.0, 90.0, 32.0).unwrap(),
                "Start",
            )],
            Some(200.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let zp1 = Arc::new(
        Page::new(
            vec![Element::text(
                BBox::new(10.0, 0.0, 90.0, 12.0).unwrap(),
                "StopAtTop",
            )],
            Some(200.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let zf = Flow::from_pages(vec![zp0, zp1]);
    let z_below = zf
        .find(&Selector::parse(r#"text:contains("Start")"#).unwrap())
        .unwrap()
        .unwrap()
        .below(&RegionOptions {
            until: Some(Selector::parse(r#"text:contains("StopAtTop")"#).unwrap()),
            include_source: false,
            include_endpoint: false,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(z_below.len(), 1);

    // #29367 Gemini non-blocking note: margin-clipped continuation heading (top=48..62, center=55
    // inside top=50 margin) still stops cross-page below(until=...)
    let mp0 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(10.0, 60.0, 90.0, 72.0).unwrap(), "Start"),
                Element::text(BBox::new(10.0, 120.0, 90.0, 132.0).unwrap(), "Body0"),
            ],
            Some(200.0),
            Some(200.0),
        )
        .unwrap(),
    );
    let mp1 = Arc::new(
        Page::new(
            vec![
                Element::text(BBox::new(10.0, 48.0, 90.0, 62.0).unwrap(), "StopHeading"),
                Element::text(BBox::new(10.0, 100.0, 90.0, 112.0).unwrap(), "AfterStop"),
            ],
            Some(200.0),
            Some(200.0),
        )
        .unwrap(),
    );
    let mf = Flow::from_pages(vec![mp0, mp1])
        .margins(50.0, 0.0, 0.0, 0.0)
        .unwrap();
    let m_below = mf
        .find(&Selector::parse(r#"text:contains("Start")"#).unwrap())
        .unwrap()
        .unwrap()
        .below(&RegionOptions {
            until: Some(Selector::parse(r#"text:contains("StopHeading")"#).unwrap()),
            include_source: false,
            include_endpoint: false,
            ..Default::default()
        })
        .unwrap();
    let m_texts: Vec<String> = m_below
        .find_all(&Selector::parse("text").unwrap())
        .unwrap()
        .into_iter()
        .map(|m| m.element().text.clone().unwrap())
        .collect();
    assert_eq!(m_texts, vec!["Body0"]);
}

#[cfg(feature = "pdf")]
#[test]
fn flow_columns_and_sections_multipage_newsletter_pdf() {
    use boxselect::{OpenOptions, PdfDocument};

    let pdf_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/newsletter_2col.pdf");
    let doc = PdfDocument::open(&pdf_path, &OpenOptions::default()).unwrap();
    assert_eq!(doc.pages_loaded_count(), 0);

    // Building lazy columns loads 0 pages
    let lazy_cols = doc.columns(2, 0.0).unwrap();
    assert_eq!(lazy_cols.len(), 4);
    assert_eq!(doc.pages_loaded_count(), 0);

    // Validation errors on bad columns/gutter
    assert!(doc.columns(0, 0.0).is_err());
    assert!(doc.columns(2, -1.0).is_err());
    assert!(doc.columns(vec![100.0], 0.0).is_err());
    assert!(doc.columns(vec![300.0, 100.0], 0.0).is_err());
    assert!(doc.columns(vec![0.0, 10.0, 612.0], 30.0).is_err());

    // Composed flow: strip headers/footers, drop below full-width banner, then split into 2 columns
    let body = doc
        .margins(45.0, 45.0, 0.0, 0.0)
        .unwrap()
        .find(&Selector::parse(r#"text:contains("Spring Newsletter")"#).unwrap())
        .unwrap()
        .expect("Spring Newsletter")
        .below(&RegionOptions::default())
        .unwrap()
        .columns(2, 0.0)
        .unwrap();
    assert_eq!(body.len(), 4);
    // Page 1 was NOT loaded yet (only page 0 for find())!
    assert_eq!(doc.pages_loaded_count(), 1);

    let articles = body
        .sections(
            &Selector::parse(r#"text:starts-with("Article")"#).unwrap(),
            &SectionOptions::default(),
        )
        .unwrap();
    assert_eq!(articles.len(), 3);

    let text_sel = Selector::parse("text").unwrap();
    let art_texts: Vec<Vec<String>> = articles
        .iter()
        .map(|sec| {
            sec.find_all(&text_sel)
                .unwrap()
                .into_iter()
                .map(|m| m.element().text.clone().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(
        art_texts[0],
        vec![
            "Article 1: Parks",
            "Art1-L1",
            "Art1-L2",
            "Art1-L3",
            "Art1-L4",
            "Art1-L5",
            "Art1-R1",
            "Art1-R2"
        ]
    );
    assert_eq!(
        art_texts[1],
        vec![
            "Article 2: Transit",
            "Art2-R1",
            "Art2-R2",
            "Art2-P2L1",
            "Art2-P2L2"
        ]
    );
    assert_eq!(
        art_texts[2],
        vec![
            "Article 3: Budget",
            "Art3-L1",
            "Art3-L2",
            "Art3-R1",
            "Art3-R2",
            "END OF ISSUE"
        ]
    );

    // Article 2 spans page 0 right col -> page 1 left col; stacking aligns both to x=0 and locate() maps back
    let st = articles[1].stack().unwrap();
    assert!(st.width() < 320.0);
    let art2_p2 = st
        .find(&Selector::parse(r#"text:contains("Art2-P2L1")"#).unwrap())
        .unwrap()
        .expect("Art2-P2L1");
    let located = st.locate(art2_p2.bbox());
    assert_eq!(located.len(), 1);
    assert_eq!(located[0].page_index, Some(1));
    assert!(located[0].region.bbox.x0 < 100.0);

    // Sections with explicit `end` stops Article 3 before END OF ISSUE
    let bounded = body
        .sections(
            &Selector::parse(r#"text:starts-with("Article")"#).unwrap(),
            &SectionOptions {
                end: Some(Selector::parse(r#"text:contains("END OF ISSUE")"#).unwrap()),
                include_start: true,
                include_end: false,
                ..Default::default()
            },
        )
        .unwrap();
    let art3_bounded: Vec<String> = bounded[2]
        .find_all(&text_sel)
        .unwrap()
        .into_iter()
        .map(|m| m.element().text.clone().unwrap())
        .collect();
    assert!(!art3_bounded.iter().any(|t| t == "END OF ISSUE"));
    assert_eq!(art3_bounded.last().map(String::as_str), Some("Art3-R2"));
}
