//! Tests for multi-page `Flow`, `FlowMatch`, and `StackedPage` (both zero-PDF and PDF-backed).
#![cfg(feature = "serde")]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use boxselect::{BBox, CrossSize, Element, Flow, FlowPart, Kind, Page, RegionOptions, Selector};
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
struct FlowCase {
    name: String,
    pages: Vec<FlowPageSpec>,
    margins: Option<MarginsSpec>,
    anchor_query: Option<String>,
    direction: Option<String>,
    direction_options: Option<DirOptsSpec>,
    query: String,
    expected: Vec<ExpectedHit>,
}

#[test]
fn run_flow_json_compliance_suite() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../compliance/flow/flow_cases.json");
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
                cross_size: spec
                    .cross_size
                    .map(|s| s.parse::<CrossSize>().unwrap()),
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
            .into_iter()
            .map(|e| (e.segment, e.index, e.text))
            .collect();
        assert_eq!(got, exp, "case {}", case.name);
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
    assert_eq!(texts[1].bbox(), BBox::new(10.0, 140.0, 90.0, 154.0).unwrap());

    // Vertical lines were clipped to segment height (0..120 and 120..240)
    let lines = stacked.find_all(&Selector::parse("line").unwrap()).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].bbox(), BBox::new(0.0, 0.0, 0.0, 120.0).unwrap());
    assert_eq!(lines[1].bbox(), BBox::new(0.0, 120.0, 0.0, 240.0).unwrap());

    // Locate a box spanning the seam (y=100..150 -> page 0 y=140..160, page 1 y=40..70)
    let seam_box = BBox::new(5.0, 100.0, 100.0, 150.0).unwrap();
    let located = stacked.locate(seam_box);
    assert_eq!(located.len(), 2);
    assert_eq!(located[0].region.bbox, BBox::new(5.0, 140.0, 100.0, 160.0).unwrap());
    assert_eq!(located[1].region.bbox, BBox::new(5.0, 40.0, 100.0, 70.0).unwrap());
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
            vec![Element::text(BBox::new(10.0, 10.0, 80.0, 22.0).unwrap(), "P0")],
            Some(100.0),
            Some(100.0),
        )
        .unwrap(),
    );
    let p1 = Arc::new(
        Page::new(
            vec![Element::text(BBox::new(10.0, 10.0, 80.0, 22.0).unwrap(), "P1")],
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

    let pdf_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/multipage.pdf");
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
