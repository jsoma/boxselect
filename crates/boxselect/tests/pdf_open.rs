#![cfg(feature = "pdf")]

use std::path::PathBuf;

use boxselect::{
    open, open_bytes, page_from_pageful, pageful_to_elements, BBox, Dir, OpenOptions,
    RegionOptions, Selector,
};

fn sample_pdf() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../demo/samples/tenement-inspection.pdf")
}

fn locked_pdf() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/locked.pdf")
}

fn lines_pdf() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lines.pdf")
}

fn links_pictures_pdf() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/links_pictures.pdf")
}

#[test]
fn open_links_and_pictures_and_query_selectors() {
    let doc = open(links_pictures_pdf(), &OpenOptions::default()).expect("open links_pictures.pdf");
    let page = doc.page(0).expect("page 0");

    let pics = page.pictures().expect("pictures attached");
    assert_eq!(pics.len(), 1);
    assert!((pics[0].x0 - 20.0).abs() < 1.0 && (pics[0].top - 60.0).abs() < 1.0);
    assert!((pics[0].x1 - 100.0).abs() < 1.0 && (pics[0].bottom - 120.0).abs() < 1.0);

    let links = page.links().expect("links attached");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].url, "https://example.com/herbs");

    let img_sel = Selector::parse("image").unwrap();
    let img_hit = page.find(&img_sel).unwrap().expect("image element");
    let img_px = img_hit.render(72.0).expect("render image match");
    assert!(img_px.width >= 78 && img_px.height >= 58);

    let link_sel = Selector::parse(r#"link[url*="example.com"]"#).unwrap();
    let link_hit = page.find(&link_sel).unwrap().expect("link element");
    assert!(link_hit
        .render(72.0)
        .unwrap()
        .to_png()
        .unwrap()
        .starts_with(&[0x89, b'P', b'N', b'G']));

    let has_sel = Selector::parse(r#"link:has(> text:contains("Herb"))"#).unwrap();
    assert!(page.find(&has_sel).unwrap().is_some());
}

#[test]
fn render_horizontal_and_vertical_line_matches() {
    let doc = open(lines_pdf(), &OpenOptions::default()).expect("open lines.pdf");
    let page = doc.page(0).expect("page 0");
    let sel_h = Selector::parse("line[horizontal]").unwrap();
    let sel_v = Selector::parse("line[vertical]").unwrap();

    let h_lines = page.find_all(&sel_h).unwrap();
    assert_eq!(h_lines.len(), 2);
    for m in &h_lines {
        assert_eq!(m.element().bbox.top, m.element().bbox.bottom);
        let img = m.render(144.0).expect("render horizontal line");
        assert_eq!(img.width, 320);
        let expected_h = if m.element().linewidth.unwrap_or(0.0) > 1.0 {
            4
        } else {
            1
        };
        assert_eq!(img.height, expected_h);
        assert!(img
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] < 250 || px[1] < 250 || px[2] < 250));
        assert!(img.to_png().unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
    }

    let v_lines = page.find_all(&sel_v).unwrap();
    assert_eq!(v_lines.len(), 2);
    for m in &v_lines {
        assert_eq!(m.element().bbox.x0, m.element().bbox.x1);
        let img = m.render(144.0).expect("render vertical line");
        assert_eq!(img.height, 240);
        let expected_w = if m.element().linewidth.unwrap_or(0.0) > 1.0 {
            4
        } else {
            1
        };
        assert_eq!(img.width, expected_w);
        assert!(img
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] < 250 || px[1] < 250 || px[2] < 250));
        assert!(img.to_png().unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
    }
}

#[test]
fn open_password_protected_pdf() {
    let err = open(locked_pdf(), &OpenOptions::default())
        .err()
        .expect("missing password should fail");
    assert!(
        err.to_string().contains("password"),
        "unexpected error: {err}"
    );
    let err = open(locked_pdf(), &OpenOptions::with_password("wrong"))
        .err()
        .expect("wrong password should fail");
    assert!(
        err.to_string().contains("password"),
        "unexpected error: {err}"
    );

    let doc = open(locked_pdf(), &OpenOptions::with_password("thyme")).expect("valid password");
    let page = doc.page(0).expect("page 0");
    let sel = Selector::parse("text").unwrap();
    assert_eq!(
        page.find(&sel).unwrap().unwrap().element().text.as_deref(),
        Some("Secret Plant")
    );
}

#[test]
fn open_sample_pdf_and_run_readme_queries() {
    let doc = open(sample_pdf(), &OpenOptions::default()).expect("open sample pdf");
    assert_eq!(doc.page_count(), 1);
    let page = doc.page(0).expect("read page 0");
    assert!(page.width > 500.0 && page.height > 700.0);

    let sel_id = Selector::parse(r#"text[color~=red]:starts-with("INS-")"#).unwrap();
    let hit = page.find(&sel_id).unwrap().expect("red INS- id");
    assert_eq!(hit.element().text.as_deref(), Some("INS-J4C0BR115"));

    let sel_ocr = Selector::parse(r#"text:ocr("New Y0rk, N.Y.")"#).unwrap();
    let city = page.find(&sel_ocr).unwrap().expect("New York OCR match");
    assert_eq!(city.element().text.as_deref(), Some("New York, N.Y."));

    let sel_label = Selector::parse(r#"text:contains("Violation Count:")"#).unwrap();
    let label = page
        .find(&sel_label)
        .unwrap()
        .expect("Violation Count label");
    let sel_text = Selector::parse("text").unwrap();
    let region = label
        .right(&RegionOptions {
            until: Some(sel_text.clone()),
            ..Default::default()
        })
        .unwrap();
    let val = region
        .find(&page, &sel_text, boxselect::Overlap::Center)
        .unwrap()
        .expect("count value");
    assert_eq!(val.element().text.as_deref(), Some("6"));

    // Single unjoined words remain intact on the page for downstream table finders (e.g. madder).
    let words = page.words().expect("single words attached");
    assert!(words.iter().any(|w| w.text == "Violation"));
    assert!(words.iter().any(|w| w.text == "Count:"));
    let source = page.source_page().expect("source pageful::Page attached");
    assert_eq!(source.words.len(), words.len());
    assert!(words.len() > page.find_all(&sel_text).unwrap().len());

    // Opening with `words: true` exposes single unjoined words directly as `text` elements.
    let doc_words = boxselect::PdfDocument::open(sample_pdf(), &OpenOptions::with_words(true))
        .expect("open with words=true");
    let words_page = doc_words.page(0).expect("page 0 with words=true");
    let texts: Vec<&str> = words_page
        .find_all(&sel_text)
        .unwrap()
        .into_iter()
        .filter_map(|m| m.element().text.as_deref())
        .collect();
    assert_eq!(texts.len(), words.len());
    assert!(texts.contains(&"Violation"));
    assert!(texts.contains(&"Count:"));
    assert!(!texts.contains(&"Violation Count:"));
}

#[test]
fn open_bytes_and_render_full_and_area() {
    let bytes = std::fs::read(sample_pdf()).expect("read pdf bytes");
    let doc = open_bytes(bytes, &OpenOptions::default()).expect("open from bytes");
    assert!(doc.page(1).is_err());

    let page = doc.page(0).expect("page 0");
    let full = page.render(72.0).expect("render full page");
    assert_eq!(full.width, page.width.round() as usize);
    assert_eq!(full.height, page.height.round() as usize);
    let png = full.to_png().expect("encode png");
    assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]));

    let crop = BBox::new(10.0, 20.0, 110.0, 70.0).unwrap();
    let area = page.render_area(crop, 72.0).expect("render area");
    assert_eq!(area.width, 100);
    assert_eq!(area.height, 50);
}

#[test]
fn direction_and_decoration_flags_map_from_pageful() {
    let words = vec![
        pageful::Word {
            x0: 10.0,
            top: 10.0,
            x1: 50.0,
            bottom: 22.0,
            text: "Plain".into(),
            size: Some(12.0),
            direction: pageful::Direction::Right,
            underline: true,
            ..Default::default()
        },
        pageful::Word {
            x0: 10.0,
            top: 40.0,
            x1: 22.0,
            bottom: 90.0,
            text: "Sideways".into(),
            size: Some(12.0),
            direction: pageful::Direction::Up,
            strike: true,
            ..Default::default()
        },
        pageful::Word {
            x0: 100.0,
            top: 10.0,
            x1: 150.0,
            bottom: 22.0,
            text: "مرحبا".into(),
            size: Some(12.0),
            direction: pageful::Direction::Right,
            highlight: true,
            ..Default::default()
        },
    ];
    let pf_page = pageful::Page::builder([0.0, 0.0, 200.0, 120.0])
        .words(words)
        .build();
    let elems = pageful_to_elements(&pf_page, false);
    assert_eq!(elems.len(), 3);
    assert_eq!(elems[0].direction, Some(Dir::Ltr));
    assert_eq!(elems[1].direction, Some(Dir::Vertical));
    assert_eq!(elems[2].direction, Some(Dir::Rtl));

    let page = page_from_pageful(pf_page, false).unwrap();
    assert_eq!(
        page.select_indices(&Selector::parse("text:underlined").unwrap())
            .unwrap(),
        vec![0]
    );
    assert_eq!(
        page.select_indices(&Selector::parse("text:strikethrough[direction=vertical]").unwrap())
            .unwrap(),
        vec![1]
    );
    assert_eq!(
        page.select_indices(&Selector::parse("text:highlighted[direction=rtl]").unwrap())
            .unwrap(),
        vec![2]
    );
}
