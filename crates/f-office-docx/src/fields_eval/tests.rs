use super::{
    BookmarkContext, CellAddr, FormulaDecimal, FormulaError, TableFormulaCell,
    TableFormulaEvaluation, TableFormulaGrid, evaluate_formula, evaluate_table_formulas,
    format_numeric_picture, parse_cell_addr, parse_formula,
};
use crate::configuration::NumberSeparators;

fn us_sep() -> NumberSeparators {
    NumberSeparators::new('.', ',').unwrap()
}

fn eval_str(instr: &str, bm: &BookmarkContext) -> String {
    let mut ctx = bm.clone();
    evaluate_formula(instr, &mut ctx, us_sep())
        .unwrap_or_else(|e| panic!("formula `{instr}` failed: {e}"))
        .formatted
}

fn assert_table_cells(eval: &TableFormulaEvaluation, expected: &[((usize, usize), &str)]) {
    assert_eq!(eval.cycles, Vec::<CellAddr>::new());
    for &((row, col), want) in expected {
        let addr = CellAddr { row, col };
        let got = &eval.results[&addr]
            .as_ref()
            .unwrap_or_else(|e| panic!("cell ({row},{col}) failed: {e}"))
            .formatted;
        assert_eq!(got, want, "cell ({row},{col})");
    }
}

#[test]
fn evaluates_operators_and_functions() {
    let mut bm = BookmarkContext::new();
    bm.insert("bm_val", FormulaDecimal::from_i64(42));

    let cases = [
        ("=-2^2", "4"),
        ("=2^3", "8"),
        ("=100*10%", "10"),
        ("=50%", "0.5"),
        ("=100+10%", "100.1"),
        ("=IF(10>5, 100, 200)", "100"),
        ("=IF(10=10, 1, 0)", "1"),
        ("=IF(10<>10, 1, 0)", "0"),
        ("=AND(1, 2)", "1"),
        ("=AND(1, 0)", "0"),
        ("=OR(0, 5)", "1"),
        ("=NOT(0)", "1"),
        ("=NOT(3)", "0"),
        ("=DEFINED(bm_val)", "1"),
        ("=DEFINED(bm_missing)", "0"),
        ("=bm_val*2", "84"),
        ("=SIGN(-5)", "-1"),
        ("=SIGN(0)", "0"),
        ("=SIGN(5)", "1"),
        ("=TRUE", "1"),
        ("=FALSE", "0"),
        ("=INT(-2.3)", "-2"),
        ("=INT(2.9)", "2"),
        ("=ABS(-2.3)", "2.3"),
        ("=ROUND(2.5, 0)", "3"),
        ("=ROUND(-2.5, 0)", "-3"),
        ("=ROUND(1234.56, -2)", "1200"),
        ("=MOD(10, 3)", "1"),
        ("=MOD(-10, 3)", "-1"),
    ];
    for (instr, expected) in cases {
        assert_eq!(eval_str(instr, &bm), expected, "case {instr}");
    }
}

#[test]
fn default_formatting_and_numeric_pictures() {
    let bm = BookmarkContext::new();
    let cases = [
        ("=1234.5", "1234.5"),
        ("=1234.567", "1234.567"),
        ("=10/3", "3.33"),
        ("=-42.5", "-42.5"),
        ("=0", "0"),
        ("=1/8", "0.13"),
        ("=1/3", "0.33"),
        ("=1.1234", "1.1234"),
        ("=1.1234+0", "1.1234"),
        ("=1.1234/2", "0.5617"),
        ("=1000+1/3", "1000.33"),
        (r##"=1234.5 \# "#,##0.00""##, "1,234.50"),
        (r#"=1234.5 \# "$#,##0.00;($#,##0.00);'-'""#, "$1,234.50"),
        (r#"=-1234.5 \# "$#,##0.00;($#,##0.00);'-'""#, "($1,234.50)"),
        (r#"=0 \# "$#,##0.00;($#,##0.00);'-'""#, "-"),
        (r#"=0.125 \# "0.0%""#, "0.1%"),
        (r#"=42 \# "0000""#, "0042"),
        (r#"=12.3 \# "0.0##""#, "12.3"),
        (r#"=12.345 \# "0.0##""#, "12.345"),
        (r#"=42 \# "0000" \* MERGEFORMAT"#, "0042"),
    ];
    for (instr, expected) in cases {
        assert_eq!(eval_str(instr, &bm), expected, "case {instr}");
    }
}

#[test]
fn formula_error_messages() {
    let mut bm = BookmarkContext::new();
    let err_div = evaluate_formula("=1/0", &mut bm, us_sep()).unwrap_err();
    assert_eq!(err_div, FormulaError::ZeroDivide);
    assert_eq!(err_div.word_message(), "!Zero Divide");

    let err_bm = evaluate_formula("=no_such_bm+1", &mut bm, us_sep()).unwrap_err();
    assert_eq!(
        err_bm,
        FormulaError::UndefinedBookmark("NO_SUCH_BM".to_owned())
    );
    assert_eq!(err_bm.word_message(), "!Undefined Bookmark, NO_SUCH_BM");
}

#[test]
fn vertical_directional_ranges() {
    let t = TableFormulaCell::text;
    let f = TableFormulaCell::formula;
    let grid = TableFormulaGrid::new(vec![
        vec![t("Item"), t("Qty"), f("=SUM(BELOW)")],
        vec![t("10"), t("10"), t("5")],
        vec![t("20"), t("20"), t("15")],
        vec![t(""), t("mid"), t("25")],
        vec![t("30"), t("30"), t("")],
        vec![t("40"), t("40"), t("")],
        vec![f("=SUM(ABOVE)"), f("=SUM(ABOVE)"), t("")],
    ]);
    let eval = evaluate_table_formulas(&grid, &BookmarkContext::new(), us_sep());
    assert_table_cells(&eval, &[((6, 0), "70"), ((6, 1), "70"), ((0, 2), "45")]);
}

#[test]
fn horizontal_directional_chaining() {
    let t = TableFormulaCell::text;
    let f = TableFormulaCell::formula;
    let grid = TableFormulaGrid::new(vec![
        vec![
            t("10"),
            t("20"),
            t("30"),
            f("=SUM(LEFT)"),
            f("=AVERAGE(LEFT)"),
            f("=COUNT(LEFT)"),
        ],
        vec![
            t("10"),
            t("20"),
            t("30"),
            f("=MIN(LEFT)"),
            f("=MAX(LEFT)"),
            f("=PRODUCT(LEFT)"),
        ],
        vec![f("=SUM(RIGHT)"), t("2"), t("4"), t("6"), t(""), t("")],
    ]);
    let eval = evaluate_table_formulas(&grid, &BookmarkContext::new(), us_sep());
    assert_table_cells(
        &eval,
        &[
            ((0, 3), "60"),
            ((0, 4), "30"),
            ((0, 5), "5"),
            ((1, 3), "10"),
            ((1, 4), "30"),
            ((1, 5), "1800000"),
            ((2, 0), "12"),
        ],
    );
}

#[test]
fn a1_refs_and_chained_formulas() {
    let t = TableFormulaCell::text;
    let f = TableFormulaCell::formula;
    let grid = TableFormulaGrid::new(vec![
        vec![t("10"), t("20"), t("30"), f("=A1+B1"), f("=D1*2")],
        vec![
            t("5"),
            t("-2.3"),
            t("2.5"),
            f("=SUM(A1:C1)"),
            f("=AVERAGE(A1:B2)"),
        ],
        vec![
            f("=A1+B1*C1"),
            f("=(A1+B1)*C1"),
            f("=ABS(B2)"),
            f("=INT(B2)"),
            f("=INT(2.9)"),
        ],
    ]);
    let eval = evaluate_table_formulas(&grid, &BookmarkContext::new(), us_sep());
    assert_table_cells(
        &eval,
        &[
            ((0, 3), "30"),
            ((0, 4), "60"),
            ((1, 3), "60"),
            ((1, 4), "8.18"),
            ((2, 0), "610"),
            ((2, 1), "900"),
            ((2, 2), "2.3"),
            ((2, 3), "-2"),
            ((2, 4), "2"),
        ],
    );
}

#[test]
fn empty_range_aggregates() {
    let t = TableFormulaCell::text;
    let f = TableFormulaCell::formula;
    let grid = TableFormulaGrid::new(vec![
        vec![
            t(""),
            f("=SUM(A1:A1)"),
            f("=AVERAGE(A1:A1)"),
            f("=COUNT(A1:A1)"),
        ],
        vec![
            t("M"),
            f("=MIN(A1:A1)"),
            f("=MAX(A1:A1)"),
            f("=PRODUCT(A1:A1)"),
        ],
    ]);
    let eval = evaluate_table_formulas(&grid, &BookmarkContext::new(), us_sep());
    assert_table_cells(
        &eval,
        &[
            ((0, 1), "0"),
            ((0, 2), ""),
            ((0, 3), "0"),
            ((1, 1), "0"),
            ((1, 2), "0"),
            ((1, 3), "0"),
        ],
    );
}

#[test]
fn currency_and_accounting_cell_parsing() {
    let sep = us_sep();
    let fmt = |text: &str, pic: &str| {
        FormulaDecimal::parse_cell_value(text, sep)
            .map(|d| format_numeric_picture(d, pic, sep).unwrap())
    };
    assert_eq!(fmt("$1,200.50", "0.00"), Some("1200.50".to_owned()));
    assert_eq!(fmt("(200.50)", "0.0"), Some("-200.5".to_owned()));
    assert_eq!(fmt("($200.50)", "0.00"), Some("-200.50".to_owned()));
    assert_eq!(FormulaDecimal::parse_cell_value("Item", sep), None);
}

#[test]
fn topological_forward_dependency_and_cycles() {
    let t = TableFormulaCell::text;
    let f = TableFormulaCell::formula;

    let fwd = TableFormulaGrid::new(vec![vec![f("=C1*2"), t("15"), f("=B1+5")]]);
    let fwd_eval = evaluate_table_formulas(&fwd, &BookmarkContext::new(), us_sep());
    assert_table_cells(&fwd_eval, &[((0, 0), "40"), ((0, 2), "20")]);

    let cyc = TableFormulaGrid::new(vec![
        vec![f("=A1+1")],
        vec![f("=B2+1"), f("=A2+1")],
        vec![f("=SUM(RIGHT)"), f("=SUM(LEFT)")],
    ]);
    let cyc_eval = evaluate_table_formulas(&cyc, &BookmarkContext::new(), us_sep());
    let expected_cycles = [(0, 0), (1, 0), (1, 1), (2, 0), (2, 1)];
    for (row, col) in expected_cycles {
        assert_eq!(
            cyc_eval.results[&CellAddr { row, col }],
            Err(FormulaError::Cycle)
        );
    }
    assert_eq!(cyc_eval.cycles.len(), expected_cycles.len());
}

#[test]
fn limits_and_powers() {
    let deep = format!("={}1{}", "(".repeat(40), ")".repeat(40));
    assert_eq!(
        parse_formula(&deep, us_sep()),
        Err(FormulaError::DepthLimit)
    );

    let wide = format!("=1{}", "+1".repeat(200));
    assert_eq!(parse_formula(&wide, us_sep()), Err(FormulaError::NodeLimit));

    let mut bm = BookmarkContext::new();
    assert_eq!(
        evaluate_formula("=2^5000", &mut bm, us_sep()),
        Err(FormulaError::Overflow)
    );
    assert_eq!(eval_str("=2^-3", &bm), "0.13");
    assert_eq!(eval_str("=4^0.5", &bm), "2");
}

#[test]
fn locale_separators_and_cell_addr_bounds() {
    let mut bm = BookmarkContext::new();
    let eu = NumberSeparators::new(',', '.').unwrap();
    let res = evaluate_formula(r##"=SUM(1,5; 2,5) + 1000 \# "#,##0.00""##, &mut bm, eu).unwrap();
    assert_eq!(res.formatted, "1.004,00");

    assert_eq!(parse_cell_addr("A1"), Some(CellAddr { row: 0, col: 0 }));
    assert_eq!(parse_cell_addr("AA10"), Some(CellAddr { row: 9, col: 26 }));
    assert_eq!(parse_cell_addr("A0"), None);
    assert_eq!(parse_cell_addr("ZZZZZ1"), None);
}

#[test]
fn seq_field_counters_and_switches() {
    use super::SeqTracker;

    let sep = us_sep();
    let mut seq = SeqTracker::new();
    let cases = [
        ("SEQ Fig", "1"),
        ("SEQ Fig", "2"),
        (r"SEQ Fig \c", "2"),
        (r"SEQ Fig \r 5", "5"),
        ("SEQ Fig", "6"),
        (r"SEQ Fig \h", ""),
        ("SEQ Fig", "8"),
        (r"SEQ Fig \h \r 10", ""),
        ("SEQ Fig", "11"),
        (r"SEQ Fig \n", "12"),
        ("SEQ fig", "13"),
        (r"SEQ Fresh \c", "0"),
        (r#"SEQ HidePic \h \# "00""#, "01"),
        (r"SEQ Tbl \* Roman", "I"),
        (r"SEQ Tbl \* roman", "ii"),
        (r"SEQ Tbl \* ALPHABETIC", "C"),
        (r"SEQ Tbl \* alphabetic", "d"),
        (r"SEQ Tbl \* Ordinal", "5th"),
        (r#"SEQ Tbl \# "00""#, "06"),
    ];
    for (instr, want) in cases {
        assert_eq!(seq.evaluate(instr, sep).as_deref(), Some(want), "{instr}");
    }
    seq.on_heading(1);
    assert_eq!(seq.evaluate(r"SEQ Sec \s 1", sep).as_deref(), Some("1"));
    assert_eq!(seq.evaluate(r"SEQ Sec \s 1", sep).as_deref(), Some("2"));
    seq.on_heading(1);
    assert_eq!(seq.evaluate(r"SEQ Sec \s 1", sep).as_deref(), Some("1"));

    // Footer read-only \c matches body counter without incrementing.
    assert_eq!(
        seq.evaluate_readonly(r"SEQ Fig \c", sep).as_deref(),
        Some("13")
    );
    assert_eq!(seq.evaluate_readonly("SEQ Fig", sep), None);
}

#[test]
fn toc_field_switch_parsing() {
    use super::{TocKind, parse_toc_field};

    let std_toc = parse_toc_field(r#"TOC \o "1-3" \h \z \u"#).unwrap();
    assert_eq!(
        (
            std_toc.kind,
            std_toc.hyperlinks,
            std_toc.omit_page_numbers,
            std_toc.separator
        ),
        (
            TocKind::Headings {
                min_level: 1,
                max_level: 3,
            },
            true,
            None,
            None,
        )
    );

    let no_pages = parse_toc_field(r#"TOC \o "1-2" \n "2-2" \p " - ""#).unwrap();
    assert!(!no_pages.omits_page_number(1) && no_pages.omits_page_number(2));
    assert_eq!(no_pages.separator.as_deref(), Some(" - "));
    assert_eq!(parse_toc_field("SEQ Figure"), None);
}

#[test]
fn toc_field_figure_and_custom_switches() {
    use super::{TocKind, parse_toc_field};

    let tof = parse_toc_field(r#"TOC \c "Figure" \h"#).unwrap();
    assert_eq!(
        (tof.kind, tof.hyperlinks),
        (
            TocKind::Sequence {
                identifier: "FIGURE".to_owned(),
                omit_label: false,
            },
            true,
        )
    );

    let tof_a = parse_toc_field(r#"TOC \a "Figure" \h"#).unwrap();
    assert_eq!(
        (tof_a.kind, tof_a.hyperlinks),
        (
            TocKind::Sequence {
                identifier: "FIGURE".to_owned(),
                omit_label: true,
            },
            true,
        )
    );

    let custom_t = parse_toc_field(r#"TOC \t "Style1,1,Style2,2" \h"#).unwrap();
    assert_eq!(
        (
            custom_t.kind,
            custom_t.switches.outline_levels,
            custom_t.switches.styles
        ),
        (
            TocKind::Custom,
            None,
            vec![("Style1".to_owned(), 0), ("Style2".to_owned(), 1)],
        )
    );

    let tc_only = parse_toc_field(r#"TOC \f x \l "2-3""#).unwrap();
    assert_eq!(
        (
            tc_only.kind,
            tc_only.switches.outline_levels,
            tc_only.switches.entry_fields.is_some()
        ),
        (TocKind::Custom, None, true)
    );
}

#[test]
fn deep_table_formula_chain_evaluates_iteratively_and_enforces_depth_cap() {
    // 2,500-row chain of `=A{r+2}+1` resolves iteratively without stack overflow.
    let len = 2_500usize;
    let mut rows: Vec<Vec<TableFormulaCell>> = (0..len)
        .map(|row| vec![TableFormulaCell::formula(format!("=A{}+1", row + 2))])
        .collect();
    rows.push(vec![TableFormulaCell::text("1")]);
    let grid = TableFormulaGrid::new(rows);
    let eval = evaluate_table_formulas(&grid, &BookmarkContext::new(), us_sep());
    assert_eq!(eval.cycles, Vec::new());
    assert_eq!(
        eval.results[&CellAddr::new(0, 0)]
            .as_ref()
            .unwrap()
            .formatted,
        "2501"
    );

    // A chain exceeding MAX_FORMULA_RANGE_CELLS fails closed with DepthLimit.
    let over_limit = crate::params::MAX_FORMULA_RANGE_CELLS + 5;
    let mut deep_rows: Vec<Vec<TableFormulaCell>> = (0..over_limit)
        .map(|row| vec![TableFormulaCell::formula(format!("=A{}+1", row + 2))])
        .collect();
    deep_rows.push(vec![TableFormulaCell::text("1")]);
    let deep_grid = TableFormulaGrid::new(deep_rows);
    let deep_eval = evaluate_table_formulas(&deep_grid, &BookmarkContext::new(), us_sep());
    assert_eq!(
        deep_eval.results[&CellAddr::new(0, 0)],
        Err(FormulaError::DepthLimit)
    );
}

#[test]
fn bookmark_context_matches_ascii_and_unicode_case_insensitively() {
    let mut bm = BookmarkContext::new();
    bm.insert("TotalMark", FormulaDecimal::from_i64(42));
    bm.insert("Übersicht", FormulaDecimal::from_i64(7));
    bm.insert("Раздел", FormulaDecimal::from_i64(10));
    for (expr, expected) in [
        ("=totalmark+1", "43"),
        ("=TOTALMARK+1", "43"),
        ("=übersicht+3", "10"),
        ("=ÜBERSICHT+3", "10"),
        ("=раздел*2", "20"),
    ] {
        assert_eq!(eval_str(expr, &bm), expected, "{expr}");
    }
}
