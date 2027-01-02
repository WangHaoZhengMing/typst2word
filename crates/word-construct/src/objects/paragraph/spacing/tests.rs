use super::*;
use ir::{EquationIr, EquationLayoutMetricsIr, ScriptKindIr, TextRunIr};

fn run(text: &str, script: ScriptKindIr) -> InlineNode {
    InlineNode::Text(TextRunIr {
        text: text.into(),
        font_family: Some("Times New Roman".into()),
        font_size_pt: Some(12.0),
        tracking_pt: Some(0.18),
        script,
        ..Default::default()
    })
}

fn reference(text: &str, xs: &[i32]) -> ir::LineOriginsIr {
    ir::LineOriginsIr {
        first_x_centipt: 0,
        text: text.into(),
        x_centipt: xs.to_vec(),
    }
}

#[test]
fn native_pairs_share_one_gap_even_between_runs() {
    for pair in ["》，", "。）", "（《", "，（"] {
        let content: Vec<_> = pair
            .chars()
            .map(|ch| run(&ch.to_string(), ScriptKindIr::Normal))
            .collect();
        let p = MeasuredParagraph::measure(&content, 12.0).unwrap();
        let [left, right] = p.tokens.as_slice() else {
            panic!("expected a pair")
        };
        assert_eq!(punctuation::capacity(left, Some(right), None), Some(0.0));
        assert!((word_width(&p.tokens, false) - 18.1).abs() < 0.11);
        let line = p.map_origins(0..2, &reference(pair, &[0, 609])).unwrap();
        let mut offsets = [0; 2];
        p.align_origins(&line, None, &mut offsets);
        assert_eq!(offsets, [0; 2], "{pair}");
    }
}

#[test]
fn measured_gaps_override_automatic_spacing_only_for_verified_text() {
    let content = [run("甲1乙", ScriptKindIr::Normal)];
    let style = ParagraphStyleIr::default().with_align(HAlignIr::Justify);
    let solve = |origins: &[Option<ir::LineOriginsIr>]| {
        ParagraphConstruct::solve_inlines_with_layout(
            &content,
            &style,
            8000,
            InlineLayout {
                counts: &[3],
                origins,
                auto_space: true,
                ..Default::default()
            },
        )
    };
    let plan = solve(&[Some(reference("甲1乙", &[0, 1420, 2440]))]).unwrap();
    assert!(plan.disable_auto_space);
    let adjustments: Vec<_> = plan
        .items
        .into_iter()
        .filter_map(|item| match item {
            ParagraphInlineConstruct::Text {
                char_spacing_dxa, ..
            } => char_spacing_dxa,
            _ => None,
        })
        .collect();
    assert_eq!(adjustments, [40, 80]);
    for invalid in [
        reference("甲2乙", &[0, 1420, 2440]),
        reference("甲1乙", &[0, 1420]),
        reference("甲1乙", &[0, 1420, 1419]),
    ] {
        assert!(solve(&[Some(invalid)]).is_none());
    }
}

#[test]
fn measured_origins_preserve_latin_words_and_remove_tracking_drift() {
    let content = [run(
        "甲甲甲甲甲甲甲甲甲甲甲甲甲甲甲甲甲甲甲甲",
        ScriptKindIr::Normal,
    )];
    let p = MeasuredParagraph::measure(&content, 12.0).unwrap();
    let text = "甲".repeat(20);
    let source = reference(&text, &(0..20).map(|i| i * 1218).collect::<Vec<_>>());
    let origins = p.map_origins(0..20, &source).unwrap();
    let mut offsets = [0; 20];
    p.align_origins(&origins, None, &mut offsets);
    let mut x = 0.0;
    for (i, dx) in offsets.iter().enumerate() {
        assert!((x - i as f64 * 12.18).abs() < 0.11);
        x += 12.2 + f64::from(*dx) / 20.0;
    }
    let latin = [run("甲ABC乙", ScriptKindIr::Normal)];
    let p = MeasuredParagraph::measure(&latin, 12.0).unwrap();
    let origins = p
        .map_origins(0..3, &reference("甲ABC乙", &[0, 1500, 2350, 3100, 4200]))
        .unwrap();
    let mut offsets = [0; 5];
    p.align_origins(&origins, None, &mut offsets);
    assert_eq!(offsets[1..3], [0, 0]);
    assert_eq!(offsets[0], 56);
}

#[test]
fn measured_short_column_requires_room_for_the_last_line() {
    let p = MeasuredParagraph::measure(&[run("甲乙丙丁", ScriptKindIr::Normal)], 12.0).unwrap();
    let rows = [
        p.map_origins(0..3, &reference("甲乙丙", &[0, 1400, 2800]))
            .unwrap(),
        p.map_origins(3..4, &reference("丁", &[0])).unwrap(),
    ];
    let gap = p.short_column_inset(&rows, 60.0, 60.0);
    assert!((gap - 19.55).abs() < 0.01);
    assert_eq!(p.short_column_inset(&rows, 60.0, 27.0), 0.0);
    assert_eq!(p.short_column_inset(&rows, 43.0, 60.0), 0.0);
}

#[test]
fn synthetic_bold_changes_only_the_tested_faces() {
    for (family, bold, width) in [
        ("SimSun", true, 12.234375),
        ("黑体", true, 12.234375),
        ("Songti SC", true, 12.0),
        ("SimSun", false, 12.0),
    ] {
        let text = InlineNode::Text(TextRunIr {
            text: "甲".into(),
            font_size_pt: Some(12.0),
            font_family: Some(family.into()),
            bold,
            ..Default::default()
        });
        let measured = MeasuredParagraph::measure(&[text], 12.0).unwrap();
        assert_eq!(measured.tokens[0].width_pt, width, "{family}");
    }
}

#[test]
fn word_tracking_is_rounded_once_and_trimmed_only_at_real_run_ends() {
    let inlines = [
        run("甲，", ScriptKindIr::Normal),
        run("。乙", ScriptKindIr::Normal),
    ];
    let measured = MeasuredParagraph::measure(&inlines, 12.0).unwrap();
    let widths: Vec<_> = measured.tokens.iter().map(|t| t.width_pt).collect();
    assert_eq!(widths, [12.2, 12.2, 12.2, 12.0]);
    let adjacent =
        MeasuredParagraph::measure(&[run("》，甲", ScriptKindIr::Normal)], 12.0).unwrap();
    assert_eq!(adjacent.tokens[0].width_pt, 12.2);
    let text = [run("AB C", ScriptKindIr::Normal)];
    let latin = MeasuredParagraph::measure(&text, 12.0).unwrap();
    for t in latin.tokens {
        assert!((t.width_pt - t.char_widths_pt.iter().sum::<f64>()).abs() < 1e-8);
    }
}

#[test]
fn a_line_can_start_with_a_script_but_cannot_split_a_word() {
    let content = [
        run("甲乙", ScriptKindIr::Normal),
        run("[14]", ScriptKindIr::Super),
        run("正文", ScriptKindIr::Normal),
    ];
    let measured = MeasuredParagraph::measure(&content, 12.0).unwrap();
    assert_eq!(measured.reference_lines(&[2, 6]), Some(vec![0..2, 2..5]));
    assert_eq!(measured.reference_lines(&[6, 2]), Some(vec![0..3, 3..5]));
    assert!(measured.reference_lines(&[3, 5]).is_none());
    assert!(measured.reference_lines(&[2, 4]).is_none());
    assert!(measured.tokens[2].font_size_pt < 8.0);
}

#[test]
fn tracking_alone_can_require_compression_without_hard_breaks() {
    let style = ParagraphStyleIr::default().with_align(HAlignIr::Justify);
    let content = [run("甲，乙丙丁", ScriptKindIr::Normal)];
    let solve = |v: &[InlineNode]| {
        ParagraphConstruct::solve_inlines_with_layout(
            v,
            &style,
            965,
            InlineLayout {
                counts: &[4, 1],
                ..Default::default()
            },
        )
        .is_some()
    };
    assert!(solve(&content));
    let mut plain = content;
    if let InlineNode::Text(t) = &mut plain[0] {
        t.tracking_pt = None;
    }
    assert!(!solve(&plain));
}

#[test]
fn scripts_equation_and_bookmark_keep_their_identity_during_compensation() {
    let equation = EquationIr {
        id: ir::NodeId::UNSET,
        is_block: false,
        body: vec![],
        source_text: "x".into(),
        numbering_text: None,
        numbering_runs: vec![],
        bookmark: None,
        math_font_family: None,
        font_size_pt: Some(12.0),
        align: HAlignIr::Left,
        left_indent_pt: 0.0,
        layout_metrics: EquationLayoutMetricsIr::Measured {
            context_font_size_pt: 12.0,
            width_pt: 9.5,
            height_pt: 12.0,
            max_glyph_pt: None,
            min_glyph_pt: None,
            max_available_width_pt: None,
        },
    };
    let content = [
        run("甲", ScriptKindIr::Normal),
        run("1", ScriptKindIr::Super),
        InlineNode::EquationInline(equation),
        InlineNode::Bookmark("target".into()),
        run("2", ScriptKindIr::Sub),
        run("乙，丙丁", ScriptKindIr::Normal),
    ];
    let measured = MeasuredParagraph::measure(&content, 12.0).unwrap();
    assert_eq!(measured.tokens[2].width_pt, 9.5);
    let style = ParagraphStyleIr::default().with_align(HAlignIr::Justify);
    let items = ParagraphConstruct::solve_inlines_with_layout(
        &content,
        &style,
        1280,
        InlineLayout {
            counts: &[6, 1],
            ..Default::default()
        },
    )
    .unwrap();
    for original in &content[1..5] {
        assert!(items.items.iter().any(|item| match (item, original) {
            (ParagraphInlineConstruct::Passthrough(node), _) => std::ptr::eq(*node, original),
            (ParagraphInlineConstruct::Text { run, .. }, InlineNode::Text(t)) =>
                std::ptr::eq(run.as_ref(), t),
            _ => false,
        }));
    }
    assert!(items.items.iter().any(|item| matches!(
        item,
        ParagraphInlineConstruct::Text { run, char_spacing_dxa: Some(delta), .. }
            if run.text == "，" && *delta < 0
    )));
}
