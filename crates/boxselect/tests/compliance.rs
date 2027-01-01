//! Runs every language-neutral JSON compliance suite in `compliance/*.json`
//! plus dedicated directional `Band`, recursion-limit, overflow, and regex-perf invariant tests.
#![cfg(feature = "serde")]

use std::fs;
use std::path::PathBuf;

use boxselect::{
    BBox, CrossSize, Direction, Element, Kind, Overlap, Page, Region, RegionOptions, Selector,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Suite {
    suite: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    #[allow(dead_code)]
    page_bbox: [f64; 4],
    normalized_page: Option<[f64; 2]>,
    elements: Vec<Element>,
    query: String,
    expected_indices: Option<Vec<usize>>,
    expected_referenced_fields: Option<Vec<String>>,
    expected_error: Option<String>,
}

#[test]
fn run_all_json_compliance_suites() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../compliance");
    if !dir.exists() {
        // Standalone packaged `.crate` archive does not bundle workspace-level JSON fixtures.
        return;
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("read compliance/")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "expected compliance JSON files");

    let mut total_cases = 0usize;
    for path in entries {
        let raw = fs::read_to_string(&path).expect("read json");
        let suite: Suite = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
        for mut case in suite.cases {
            total_cases += 1;
            if let Some([pw, ph]) = case.normalized_page {
                for el in &mut case.elements {
                    el.bbox = BBox::from_normalized(
                        el.bbox.x0,
                        el.bbox.top,
                        el.bbox.x1,
                        el.bbox.bottom,
                        pw,
                        ph,
                    )
                    .expect("rescale normalized bbox");
                }
            }

            let parsed = Selector::parse(&case.query);
            if let Some(expected_err) = &case.expected_error {
                let err = match parsed {
                    Err(e) => e,
                    Ok(sel) => sel.select_indices(&case.elements).expect_err(&format!(
                        "{}::{}: expected error {expected_err}",
                        suite.suite, case.name
                    )),
                };
                assert_eq!(
                    err.code(),
                    expected_err.as_str(),
                    "{}::{}: got {err:?}",
                    suite.suite,
                    case.name
                );
                continue;
            }

            let sel = parsed.unwrap_or_else(|e| {
                panic!(
                    "{}::{}: unexpected parse error: {e}",
                    suite.suite, case.name
                )
            });

            if let Some(exp_fields) = &case.expected_referenced_fields {
                let got: Vec<String> = sel.referenced_fields().iter().map(str::to_string).collect();
                assert_eq!(
                    &got, exp_fields,
                    "{}::{}: referenced_fields mismatch",
                    suite.suite, case.name
                );
            }

            if let Some(exp_indices) = &case.expected_indices {
                let got = sel.select_indices(&case.elements).unwrap_or_else(|e| {
                    panic!("{}::{}: unexpected eval error: {e}", suite.suite, case.name)
                });
                assert_eq!(
                    &got, exp_indices,
                    "{}::{}: indices mismatch for {:?}",
                    suite.suite, case.name, case.query
                );
            }
        }
    }
    assert!(
        total_cases >= 75,
        "expected at least 75 compliance cases, ran {total_cases}"
    );
}

#[test]
fn band_zero_height_horizontal_rules_four_edge_modes_across_overlaps_26909_27101() {
    let elements = vec![
        Element::new(Kind::Line, BBox::new(0.0, 10.0, 200.0, 10.0).unwrap()),
        Element::text(BBox::new(20.0, 40.0, 80.0, 50.0).unwrap(), "Body"),
        Element::new(Kind::Line, BBox::new(0.0, 90.0, 200.0, 90.0).unwrap()),
    ];
    let page = Page::new(elements, Some(200.0), Some(120.0)).unwrap();
    let src = Selector::parse("line:first").unwrap();
    let end = Selector::parse("line:last").unwrap();
    let all = Selector::parse("*").unwrap();

    for overlap in [Overlap::Center, Overlap::Full, Overlap::Partial] {
        for (inc_src, inc_end, expected) in [
            (false, false, vec![1]),
            (true, false, vec![0, 1]),
            (false, true, vec![1, 2]),
            (true, true, vec![0, 1, 2]),
        ] {
            let opts = RegionOptions {
                until: Some(end.clone()),
                include_source: inc_src,
                include_endpoint: inc_end,
                offset: 0.0,
                ..Default::default()
            };
            let band = page
                .find(&src)
                .unwrap()
                .expect("source exists")
                .below(&opts)
                .unwrap();
            assert_eq!(band.bbox, BBox::new(0.0, 10.0, 200.0, 90.0).unwrap());
            let got = band.select_indices(&page.elements, &all, overlap).unwrap();
            assert_eq!(
                got, expected,
                "failed for overlap={overlap:?} (include_source={inc_src}, include_endpoint={inc_end})"
            );
        }
    }
}

#[test]
fn band_parent_scope_intersection_when_until_absent_or_misses_26928() {
    let elements = vec![
        Element::text(BBox::new(10.0, 20.0, 40.0, 30.0).unwrap(), "Label"),
        Element::text(BBox::new(50.0, 20.0, 80.0, 30.0).unwrap(), "InCell"),
        Element::text(
            BBox::new(90.0, 20.0, 110.0, 30.0).unwrap(),
            "AdjCellCenter100",
        ),
    ];
    let page = Page::new(elements, Some(200.0), Some(100.0)).unwrap();
    let cell = Region::from_bbox(BBox::new(0.0, 0.0, 100.0, 60.0).unwrap());
    let src = Selector::parse("text:contains(\"Label\")").unwrap();
    let missing = Selector::parse("text:contains(\"Missing\")").unwrap();
    let text_sel = Selector::parse("text").unwrap();

    for until in [None, Some(missing)] {
        let mut results = Vec::new();
        for inc_end in [false, true] {
            let opts = RegionOptions {
                until: until.clone(),
                include_endpoint: inc_end,
                ..Default::default()
            };
            let band = cell
                .find(&page, &src, Overlap::Center)
                .unwrap()
                .expect("source exists")
                .right(&opts)
                .unwrap();
            assert_eq!(band.endpoint_idx, None);
            let hits = band
                .select_indices(&page.elements, &text_sel, Overlap::Center)
                .unwrap();
            assert_eq!(hits, vec![1]);
            results.push(hits);
        }
        assert_eq!(results[0], results[1]);
    }
}

#[test]
fn band_size_cap_ignores_distant_endpoint_all_four_directions_27096() {
    // Source at center (40..50, 40..50), cap size=10, distant endpoint far away,
    // plus a word centered right on the cap edge (at 60, 30, etc.).
    let elements = vec![
        Element::text(BBox::new(40.0, 40.0, 50.0, 50.0).unwrap(), "Src"),
        Element::text(BBox::new(80.0, 40.0, 90.0, 50.0).unwrap(), "FarRight"),
        Element::text(BBox::new(55.0, 40.0, 65.0, 50.0).unwrap(), "CapRight60"),
        Element::text(BBox::new(0.0, 40.0, 10.0, 50.0).unwrap(), "FarLeft"),
        Element::text(BBox::new(25.0, 40.0, 35.0, 50.0).unwrap(), "CapLeft30"),
        Element::text(BBox::new(40.0, 80.0, 50.0, 90.0).unwrap(), "FarBelow"),
        Element::text(BBox::new(40.0, 55.0, 50.0, 65.0).unwrap(), "CapBelow60"),
        Element::text(BBox::new(40.0, 0.0, 50.0, 10.0).unwrap(), "FarAbove"),
        Element::text(BBox::new(40.0, 25.0, 50.0, 35.0).unwrap(), "CapAbove30"),
    ];
    let page = Page::new(elements, Some(100.0), Some(100.0)).unwrap();
    let src = Selector::parse("text:contains(\"Src\")").unwrap();
    let text_sel = Selector::parse("text").unwrap();

    for (dir, end_q) in [
        (Direction::Right, "text:contains(\"FarRight\")"),
        (Direction::Left, "text:contains(\"FarLeft\")"),
        (Direction::Below, "text:contains(\"FarBelow\")"),
        (Direction::Above, "text:contains(\"FarAbove\")"),
    ] {
        let end = Selector::parse(end_q).unwrap();
        let src_match = page.find(&src).unwrap().unwrap();
        let b_true = src_match
            .direction(
                dir,
                &RegionOptions {
                    until: Some(end.clone()),
                    size: Some(10.0),
                    include_endpoint: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let b_false = src_match
            .direction(
                dir,
                &RegionOptions {
                    until: Some(end),
                    size: Some(10.0),
                    include_endpoint: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            b_true.endpoint_idx, None,
            "distant endpoint must be ignored for {dir:?}"
        );
        assert_eq!(
            b_false.endpoint_idx, None,
            "distant endpoint must be ignored for {dir:?}"
        );
        assert_eq!(b_true.bbox, b_false.bbox);
        assert_eq!(
            b_true
                .select_indices(&page.elements, &text_sel, Overlap::Center)
                .unwrap(),
            b_false
                .select_indices(&page.elements, &text_sel, Overlap::Center)
                .unwrap(),
            "include_endpoint must not change a size-capped band for {dir:?}"
        );
    }
}

#[test]
fn band_expand_preserves_inherited_excluded_top_edge_27101() {
    // Moss #27101 blocker 2: expanding right by 1 must not reopen excluded top edge at y=10
    let elements = vec![
        Element::new(Kind::Line, BBox::new(0.0, 10.0, 100.0, 10.0).unwrap()),
        Element::text(BBox::new(5.0, 5.0, 15.0, 25.0).unwrap(), "A"),
        Element::text(BBox::new(20.0, 9.0, 30.0, 11.0).unwrap(), "B"),
    ];
    let page = Page::new(elements, Some(100.0), Some(100.0)).unwrap();
    let line_sel = Selector::parse("line").unwrap();
    let first_text = Selector::parse("text:first").unwrap();
    let text_sel = Selector::parse("text").unwrap();

    let below_line = page
        .find(&line_sel)
        .unwrap()
        .unwrap()
        .below(&RegionOptions::default())
        .unwrap();
    let right_band = below_line
        .find(&page, &first_text, Overlap::Center)
        .unwrap()
        .unwrap()
        .right(&RegionOptions {
            size: Some(30.0),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        right_band
            .select_indices(&page.elements, &text_sel, Overlap::Center)
            .unwrap(),
        Vec::<usize>::new()
    );
    let expanded = right_band.expand(0.0, 0.0, 0.0, 1.0).unwrap();
    assert_eq!(
        expanded
            .select_indices(&page.elements, &text_sel, Overlap::Center)
            .unwrap(),
        Vec::<usize>::new(),
        "expanding right must preserve excluded top edge at y=10"
    );
}

#[test]
fn band_above_offset_clamps_inside_page_bounds_27101() {
    let elements = vec![Element::new(
        Kind::Line,
        BBox::new(0.0, 10.0, 100.0, 10.0).unwrap(),
    )];
    let page = Page::new(elements, Some(100.0), Some(100.0)).unwrap();
    let src = Selector::parse("line:first").unwrap();
    let band = page
        .find(&src)
        .unwrap()
        .unwrap()
        .above(&RegionOptions {
            offset: 20.0,
            ..Default::default()
        })
        .unwrap();
    assert!(band.bbox.top >= 0.0 && band.bbox.bottom >= 0.0);
    assert_eq!(band.bbox, BBox::new(0.0, 0.0, 100.0, 0.0).unwrap());
}

#[test]
fn band_expand_and_overlap_partial_real_doc_jobs() {
    let elements = vec![
        Element::text(BBox::new(10.0, 20.0, 50.0, 32.0).unwrap(), "NUMBER"),
        Element::text(BBox::new(100.0, 18.0, 150.0, 30.0).unwrap(), "NAME"),
        Element::text(BBox::new(10.0, 40.0, 120.0, 52.0).unwrap(), "2024-001829"),
    ];
    let page = Page::new(elements, Some(300.0), Some(100.0)).unwrap();
    let num_sel = Selector::parse("text:contains(\"NUMBER\")").unwrap();
    let text_sel = Selector::parse("text").unwrap();

    let num_match = page.find(&num_sel).unwrap().unwrap();
    let col = num_match
        .below(&RegionOptions {
            cross_size: Some(CrossSize::Element),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        col.select_indices(&page.elements, &text_sel, Overlap::Center)
            .unwrap(),
        Vec::<usize>::new()
    );
    assert_eq!(
        col.select_indices(&page.elements, &text_sel, Overlap::Partial)
            .unwrap(),
        vec![2]
    );

    let row = num_match
        .right(&RegionOptions {
            include_source: true,
            ..Default::default()
        })
        .unwrap()
        .expand(3.0, 3.0, 0.0, 0.0)
        .unwrap();
    assert_eq!(
        row.select_indices(&page.elements, &text_sel, Overlap::Center)
            .unwrap(),
        vec![0, 1]
    );
}

#[test]
fn slice_isize_max_and_deep_nesting_do_not_panic_27101_27109() {
    let elements = vec![
        Element::text(BBox::new(0.0, 0.0, 10.0, 10.0).unwrap(), "a"),
        Element::text(BBox::new(0.0, 10.0, 10.0, 20.0).unwrap(), "b"),
    ];
    let q = format!("text:slice(1, 2, {})", isize::MAX);
    let sel = Selector::parse(&q).unwrap();
    assert_eq!(sel.select_indices(&elements).unwrap(), vec![1]);

    let deep = format!("text{}text{}", ":not(".repeat(5000), ")".repeat(5000));
    let err = Selector::parse(&deep).expect_err("deep nesting must return ParseError");
    assert_eq!(err.code(), "parse_error");
}

#[test]
fn band_same_direction_chaining_and_empty_partial_crop_27130() {
    // 1. Same-direction Band chaining must preserve excluded parent top edge after expand
    let elements = vec![
        Element::new(Kind::Line, BBox::new(0.0, 10.0, 100.0, 10.0).unwrap()),
        Element::text(BBox::new(5.0, 5.0, 15.0, 25.0).unwrap(), "A"),
    ];
    let page = Page::new(elements, Some(100.0), Some(100.0)).unwrap();
    let line_sel = Selector::parse("line").unwrap();
    let text_sel = Selector::parse("text").unwrap();
    let b = page
        .find(&line_sel)
        .unwrap()
        .unwrap()
        .below(&RegionOptions::default())
        .unwrap()
        .find(&page, &text_sel, Overlap::Center)
        .unwrap()
        .unwrap()
        .below(&RegionOptions {
            include_source: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        b.select_indices(&page.elements, &line_sel, Overlap::Center)
            .unwrap(),
        Vec::<usize>::new()
    );
    let expanded = b.expand(0.0, 0.0, 0.0, 1.0).unwrap();
    for mode in [Overlap::Center, Overlap::Full, Overlap::Partial] {
        assert_eq!(
            expanded
                .select_indices(&page.elements, &line_sel, mode)
                .unwrap(),
            Vec::<usize>::new(),
            "same-direction chained band expand leaked excluded top line under {mode:?}"
        );
    }

    // 2. Empty crop (size=0, offset=2 -> y=12..12 with both edges excluded) must return [] under Partial
    let elements2 = vec![
        Element::new(Kind::Line, BBox::new(0.0, 10.0, 100.0, 10.0).unwrap()),
        Element::text(BBox::new(0.0, 11.0, 10.0, 15.0).unwrap(), "Crossing"),
    ];
    let page2 = Page::new(elements2, Some(100.0), Some(100.0)).unwrap();
    let empty_crop = page2
        .find(&line_sel)
        .unwrap()
        .unwrap()
        .below(&RegionOptions {
            size: Some(0.0),
            offset: 2.0,
            ..Default::default()
        })
        .unwrap();
    for mode in [Overlap::Center, Overlap::Full, Overlap::Partial] {
        assert_eq!(
            empty_crop
                .select_indices(&page2.elements, &text_sel, mode)
                .unwrap(),
            Vec::<usize>::new(),
            "empty crop leaked text under {mode:?}"
        );
    }

    // 3. find_all preserves each match's exact index (two-row Count 6 / Count 9, #27696)
    let rows_page = Page::new(
        vec![
            Element::text(BBox::new(10.0, 10.0, 50.0, 20.0).unwrap(), "Count"),
            Element::text(BBox::new(60.0, 10.0, 75.0, 20.0).unwrap(), "6"),
            Element::text(BBox::new(10.0, 30.0, 50.0, 40.0).unwrap(), "Count"),
            Element::text(BBox::new(60.0, 30.0, 75.0, 40.0).unwrap(), "9"),
        ],
        Some(200.0),
        Some(100.0),
    )
    .unwrap();
    let counts = rows_page
        .find_all(&Selector::parse(r#"text:contains("Count")"#).unwrap())
        .unwrap();
    assert_eq!(counts.len(), 2);
    let until_text = RegionOptions {
        until: Some(text_sel.clone()),
        ..Default::default()
    };
    let first_val = counts[0]
        .right(&until_text)
        .unwrap()
        .find(&rows_page, &text_sel, Overlap::Center)
        .unwrap()
        .unwrap();
    let second_val = counts[1]
        .right(&until_text)
        .unwrap()
        .find(&rows_page, &text_sel, Overlap::Center)
        .unwrap()
        .unwrap();
    assert_eq!(first_val.element().text.as_deref(), Some("6"));
    assert_eq!(second_val.element().text.as_deref(), Some("9"));

    // 4. Custom kinds serialize as flat strings (not {"custom": ...}, #27761)
    assert_eq!(
        serde_json::to_string(&Kind::from_type_str("table")).unwrap(),
        "\"table\""
    );
    assert_eq!(
        serde_json::to_string(&Kind::from_type_str("region")).unwrap(),
        "\"region\""
    );
    assert_eq!(serde_json::to_string(&Kind::Text).unwrap(), "\"text\"");
}

#[test]
fn wave1_pre_release_audit_regressions() {
    let text_sel = Selector::parse("text").unwrap();
    let line_sel = Selector::parse("line").unwrap();

    // 1. Hazel #27794 blocker 1: neighboring row clipping label by 1 unit must NOT stop right(until="text"),
    // across all 4 directions, scales, include_endpoint=false, offset=14, and crossing rules.
    for scale in [1.0, 4.0] {
        let s = |v: f64| v * scale;
        let elems = vec![
            Element::text(BBox::new(s(0.0), s(10.0), s(10.0), s(20.0)).unwrap(), "key"),
            Element::text(
                BBox::new(s(12.0), s(19.0), s(20.0), s(29.0)).unwrap(),
                "other",
            ),
            Element::text(
                BBox::new(s(25.0), s(10.0), s(40.0), s(20.0)).unwrap(),
                "value",
            ),
        ];
        let page = Page::new(elems, Some(s(100.0)), Some(s(100.0))).unwrap();
        let key = page
            .find(&Selector::parse(r#"text:contains("key")"#).unwrap())
            .unwrap()
            .unwrap();
        let reg = key
            .right(&RegionOptions {
                until: Some(text_sel.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(reg.endpoint_idx, Some(2));
        let hit = reg
            .find(&page, &text_sel, Overlap::Center)
            .unwrap()
            .unwrap();
        assert_eq!(hit.element().text.as_deref(), Some("value"));

        // offset=14 skips `other` behind start and finds `value`
        let reg_off = key
            .right(&RegionOptions {
                until: Some(text_sel.clone()),
                offset: s(14.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(reg_off.endpoint_idx, Some(2));

        // Overlap::Partial carry-through on Region::find -> right(include_source=true)
        let r1 = key.right(&RegionOptions::default()).unwrap();
        let m_other = r1
            .find(&page, &text_sel, Overlap::Partial)
            .unwrap()
            .unwrap();
        assert_eq!(m_other.element().text.as_deref(), Some("other"));
        let r2 = m_other
            .right(&RegionOptions {
                include_source: true,
                ..Default::default()
            })
            .unwrap();
        let back = r2
            .find(&page, &text_sel, Overlap::Partial)
            .unwrap()
            .unwrap();
        assert_eq!(back.element().text.as_deref(), Some("other"));
    }

    // Crossing vertical rule wider than column still stops right(until="line")
    let rule_page = Page::new(
        vec![
            Element::text(BBox::new(10.0, 10.0, 50.0, 20.0).unwrap(), "key"),
            Element::new(Kind::Line, BBox::new(70.0, 0.0, 70.0, 100.0).unwrap()),
            Element::text(BBox::new(80.0, 10.0, 120.0, 20.0).unwrap(), "after_rule"),
        ],
        Some(200.0),
        Some(100.0),
    )
    .unwrap();
    let r_rule = rule_page
        .find(&Selector::parse(r#"text:contains("key")"#).unwrap())
        .unwrap()
        .unwrap()
        .right(&RegionOptions {
            until: Some(line_sel.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(r_rule.endpoint_idx, Some(1));
    assert_eq!(r_rule.bbox.x1, 70.0);

    // Claude #27810 item 5: kerned neighbor starting slightly inside label edge (39.8 vs 40) stops right(until="text")
    let kern_page = Page::new(
        vec![
            Element::text(BBox::new(0.0, 10.0, 40.0, 20.0).unwrap(), "Label"),
            Element::text(BBox::new(39.8, 10.0, 60.0, 20.0).unwrap(), "Value"),
            Element::text(BBox::new(240.0, 10.0, 280.0, 20.0).unwrap(), "Far"),
        ],
        Some(300.0),
        Some(50.0),
    )
    .unwrap();
    let r_kern = kern_page
        .find(&Selector::parse(r#"text:contains("Label")"#).unwrap())
        .unwrap()
        .unwrap()
        .right(&RegionOptions {
            until: Some(text_sel.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(r_kern.endpoint_idx, Some(1));

    // 2. Hazel #27794 blocker 3: serde round-trip preserves all 8 dark RGB triples made of 0/1
    for r in [0u8, 1] {
        for g in [0u8, 1] {
            for b in [0u8, 1] {
                let mut el = Element::new(
                    Kind::from_type_str("table"),
                    BBox::new(0.0, 0.0, 10.0, 10.0).unwrap(),
                );
                el.color = Some([r, g, b]);
                el.stroke_color = Some([b, g, r]);
                let json = serde_json::to_string(&el).unwrap();
                let back: Element = serde_json::from_str(&json).unwrap();
                assert_eq!(back.color, Some([r, g, b]));
                assert_eq!(back.stroke_color, Some([b, g, r]));
            }
        }
    }

    // 3. Hazel #27794 blocker 4: select_indices_in_scope bounds-checks caller indices
    let err = boxselect::select_indices_in_scope(&text_sel, &[], &[0]).unwrap_err();
    assert_eq!(err.code(), "invalid_argument");

    // 4. Left-to-right clause evaluation (#27835, #27837)
    let mut invoice = Element::text(BBox::new(10.0, 10.0, 80.0, 30.0).unwrap(), "Invoice");
    invoice.size = Some(20.0);
    invoice.bold = Some(false);
    let mut t1 = Element::text(BBox::new(10.0, 40.0, 80.0, 58.0).unwrap(), "Total due");
    t1.size = Some(18.0);
    t1.bold = Some(true);
    let mut t2 = Element::text(BBox::new(10.0, 70.0, 80.0, 86.0).unwrap(), "Total paid");
    t2.size = Some(16.0);
    t2.bold = Some(true);
    let ltr_elems = vec![invoice, t1, t2];
    assert_eq!(
        Selector::parse(r#"text:first:contains("Total")"#)
            .unwrap()
            .select_indices(&ltr_elems)
            .unwrap(),
        Vec::<usize>::new()
    );
    assert_eq!(
        Selector::parse(r#"text:contains("Total"):first"#)
            .unwrap()
            .select_indices(&ltr_elems)
            .unwrap(),
        vec![1]
    );
    assert_eq!(
        Selector::parse("text[bold][size=max()]")
            .unwrap()
            .select_indices(&ltr_elems)
            .unwrap(),
        vec![1]
    );
    assert_eq!(
        Selector::parse("text[size=max()][bold]")
            .unwrap()
            .select_indices(&ltr_elems)
            .unwrap(),
        Vec::<usize>::new()
    );
    assert_eq!(
        Selector::parse("text[bold]:not(:first)")
            .unwrap()
            .select_indices(&ltr_elems)
            .unwrap(),
        vec![2]
    );

    // 5. Hazel #27808 fixture checks: valid Rust regexes compile before classification;
    // rect > text:slice(2,-4,-1) preserves reverse slice order; perpendicular lines overlap;
    // single line does not match :above(line)/:below(line); attrs.vertical=true not both orient.
    assert!(Selector::parse(r#"text:regex("[^](?=a)]")"#).is_ok());
    assert!(Selector::parse(r#"text:regex("(?x)a # (?=b)")"#).is_ok());
    let slice_elems = vec![
        Element::new(Kind::Rect, BBox::new(0.0, 0.0, 100.0, 100.0).unwrap()),
        Element::text(BBox::new(10.0, 10.0, 30.0, 20.0).unwrap(), "A"),
        Element::text(BBox::new(10.0, 30.0, 30.0, 40.0).unwrap(), "B"),
        Element::text(BBox::new(10.0, 50.0, 30.0, 60.0).unwrap(), "C"),
    ];
    assert_eq!(
        Selector::parse("rect > text:slice(2,-4,-1)")
            .unwrap()
            .select_indices(&slice_elems)
            .unwrap(),
        vec![3, 2, 1]
    );

    let mut hline = Element::new(Kind::Line, BBox::new(0.0, 10.0, 100.0, 10.0).unwrap());
    let vline = Element::new(Kind::Line, BBox::new(50.0, 0.0, 50.0, 100.0).unwrap());
    assert!(hline.bbox.overlaps_partial(vline.bbox));
    assert_eq!(
        Selector::parse("line:above(line), line:below(line)")
            .unwrap()
            .select_indices(std::slice::from_ref(&hline))
            .unwrap(),
        Vec::<usize>::new()
    );
    hline
        .attrs
        .insert("vertical".into(), boxselect::Value::Bool(true));
    assert_eq!(
        Selector::parse("line:horizontal:vertical")
            .unwrap()
            .select_indices(std::slice::from_ref(&hline))
            .unwrap(),
        Vec::<usize>::new()
    );

    // 6. Scale-invariant mode(), shared text-height coordinate ~= (including 0-height hline & 500-tall vline, #27863),
    // required :near distance (#27859), leading-zero custom attr (#27810), [text=Section I] (#27806),
    // and serde Selector PartialEq round-trip.
    assert!(Selector::parse("text:near(rect)").is_err());
    assert!(Selector::parse("text:near(rect, 50px)").is_err());
    // y0/y1 raise an explicit parse error pointing to top/bottom (#27904)
    assert_eq!(
        Selector::parse("text[y0>10]").unwrap_err().code(),
        "parse_error"
    );
    assert_eq!(
        Selector::parse("text[y1<50]").unwrap_err().code(),
        "parse_error"
    );

    // Coordinate ~= uses ±0.5 * page-wide median text height (consistent across root and rect > text, #27905)
    let scoped_coord_elems = vec![
        Element::new(Kind::Rect, BBox::new(0.0, 0.0, 100.0, 40.0).unwrap()),
        Element::text(BBox::new(10.0, 14.0, 50.0, 18.0).unwrap(), "Inside4"),
        Element::text(BBox::new(10.0, 50.0, 50.0, 70.0).unwrap(), "Outside20a"),
        Element::text(BBox::new(10.0, 80.0, 50.0, 100.0).unwrap(), "Outside20b"),
    ];
    assert_eq!(
        Selector::parse("text[top~=10]")
            .unwrap()
            .select_indices(&scoped_coord_elems)
            .unwrap(),
        vec![1]
    );
    assert_eq!(
        Selector::parse("rect > text[top~=10]")
            .unwrap()
            .select_indices(&scoped_coord_elems)
            .unwrap(),
        vec![1]
    );

    // Coordinate ~= uses ±0.5 * median text height (here text height = 10 -> ±5.0)
    let coord_elems = vec![
        Element::text(BBox::new(10.0, 100.0, 60.0, 110.0).unwrap(), "Body"),
        Element::new(Kind::Line, BBox::new(0.0, 104.0, 100.0, 104.0).unwrap()), // 0-height hline within ±5 of 100
        Element::new(Kind::Line, BBox::new(50.0, 104.0, 50.0, 604.0).unwrap()), // 500-tall vline within ±5 of 100
        Element::new(Kind::Line, BBox::new(50.0, 120.0, 50.0, 620.0).unwrap()), // 500-tall vline outside ±5 of 100
    ];
    assert_eq!(
        Selector::parse("line[top~=100]")
            .unwrap()
            .select_indices(&coord_elems)
            .unwrap(),
        vec![1, 2]
    );

    // Scale-invariant mode()
    for scale in [1.0, 100.0] {
        let mode_elems: Vec<Element> = [10.0, 10.0000002, 10.0000003, 12.0, 12.0]
            .into_iter()
            .map(|sz| {
                let mut e = Element::text(BBox::new(0.0, 0.0, 10.0, 10.0).unwrap(), "x");
                e.size = Some(sz * scale);
                e
            })
            .collect();
        assert_eq!(
            Selector::parse("text[size=mode()]")
                .unwrap()
                .select_indices(&mode_elems)
                .unwrap(),
            vec![0, 1, 2]
        );
    }

    // Leading-zero custom attr [code=007] & [text=Section I]
    let mut code_el = Element::text(BBox::new(0.0, 0.0, 40.0, 10.0).unwrap(), "Section I");
    code_el
        .attrs
        .insert("code".into(), boxselect::Value::String("007".into()));
    assert_eq!(
        Selector::parse("text[code=007][text=Section I]")
            .unwrap()
            .select_indices(std::slice::from_ref(&code_el))
            .unwrap(),
        vec![0]
    );

    // Selector serde round-trip equality with cached regex + parsed color
    let s_orig = Selector::parse(r#"text[color="red"]:regex("^foo")"#).unwrap();
    let s_round: Selector = serde_json::from_str(&serde_json::to_string(&s_orig).unwrap()).unwrap();
    assert_eq!(s_orig, s_round);
}
