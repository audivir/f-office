//! The balloons of the changes of formatting on the pages, on each target.

use f_office_paint::{Item, Rgb};
use f_office_units::Length;

/// A run of `text` whose properties `rpr` hold a change by `author`, from no properties.
fn changed_run(rpr: &str, author: &str, text: &str) -> String {
    format!(
        r#"<w:r><w:rPr>{rpr}<w:rPrChange w:id="1" w:author="{author}" w:date="2026-12-09T00:00:00Z"><w:rPr/></w:rPrChange></w:rPr><w:t>{text}</w:t></w:r>"#
    )
}

/// The number of balloons of changes of formatting on the first page of the document of `body`
/// on `target` with all markup, as Word's export of a PDF prints it, with the variant `variant`
/// of `FormatBalloons` or else the target's own: the white boxes, square or round, which no
/// other item of these pages draws.
fn balloons(body: &str, target: crate::profile::testing::Machine, variant: Option<&str>) -> usize {
    let overrides = variant.map_or_else(
        || target.overrides(),
        |variant| target.overrides().with_quirk("FormatBalloons", variant),
    );
    balloons_with(body, target.configuration(), overrides)
}

/// The number of those balloons with `configuration` and `overrides`.
fn balloons_with(
    body: &str,
    configuration: crate::Configuration,
    overrides: crate::profile::Overrides,
) -> usize {
    first_page(body, configuration, overrides)
        .iter()
        .filter(|item| match item {
            Item::Rect(rect) => rect.color == Rgb::WHITE,
            Item::Path(path) => path.color == Rgb::WHITE,
            _ => false,
        })
        .count()
}

/// The items of the first page of the document of `body` with `configuration` and `overrides`,
/// with all markup.
fn first_page(
    body: &str,
    configuration: crate::Configuration,
    overrides: crate::profile::Overrides,
) -> Vec<Item> {
    let bytes = crate::testing::docx(body).zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        configuration,
        overrides,
        markup_mode: crate::revisions::MarkupMode::AllMarkup,
        ..crate::Options::default()
    };
    let pages = crate::layout(
        &package,
        (&crate::layout::testing::Fake, &crate::ArtPictures::new()),
        &options,
    )
    .unwrap()
    .value;
    pages.pages()[0].items().to_vec()
}

#[test]
fn shows_a_balloon_for_each_change_that_changes_what_the_text_shows() {
    let section = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;
    // A run made bold; a run whose color becomes automatic, which it showed already; two
    // adjacent runs with one change, which share a balloon; and a paragraph centered.
    let body = [
        format!("<w:p>{}</w:p>", changed_run("<w:b/>", "Ann", "bold")),
        format!(
            "<w:p>{}</w:p>",
            changed_run(r#"<w:color w:val="auto"/>"#, "Ann", "auto")
        ),
        format!(
            "<w:p>{}{}</w:p>",
            changed_run("<w:i/>", "Ann", "one "),
            changed_run("<w:i/>", "Ann", "two")
        ),
        r#"<w:p><w:pPr><w:jc w:val="center"/><w:pPrChange w:id="2" w:author="Ann" w:date="2026-12-09T00:00:00Z"><w:pPr/></w:pPrChange></w:pPr><w:r><w:t>centered</w:t></w:r></w:p>"#.to_owned(),
        section.to_owned(),
    ]
    .concat();
    for target in crate::profile::testing::Machine::all() {
        let shown = target
            .profile()
            .unwrap()
            .variants()
            .contains(&("FormatBalloons", "Shown"));
        assert_eq!(
            balloons(&body, target, None),
            if shown { 3 } else { 0 },
            "{target:?}"
        );
        assert_eq!(balloons(&body, target, Some("Hidden")), 0, "{target:?}");
    }
}

#[test]
fn shows_no_balloon_for_the_change_of_removed_text() {
    let body = format!(
        r#"<w:p><w:del w:id="3" w:author="Ann" w:date="2026-12-09T00:00:00Z"><w:r><w:rPr><w:b/><w:rPrChange w:id="1" w:author="Ann"><w:rPr/></w:rPrChange></w:rPr><w:delText>gone</w:delText></w:r></w:del>{}</w:p>"#,
        "<w:r><w:t>kept</w:t></w:r>"
    );
    for target in crate::profile::testing::Machine::all() {
        assert_eq!(balloons(&body, target, Some("Shown")), 0, "{target:?}");
    }
}

/// The top of the first balloon beside a changed run on a line of the spacing `rule` of 30 pt, in
/// the variant `fill` of `CommentFill` on `target`.
fn balloon_top(target: crate::profile::testing::Machine, rule: &str, fill: &str) -> Length {
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="600" w:lineRule="{rule}"/></w:pPr>{}</w:p>"#,
        changed_run("<w:b/>", "Ann", "bold")
    );
    let overrides = target
        .overrides()
        .with_quirk("FormatBalloons", "Shown")
        .with_quirk("CommentFill", fill);
    let tops = first_page(&body, target.configuration(), overrides)
        .into_iter()
        .filter_map(|item| match item {
            Item::Rect(rect) if rect.color == Rgb::WHITE => Some(rect.y),
            Item::Path(path) if path.color == Rgb::WHITE => path
                .commands
                .iter()
                .flat_map(f_office_paint::PathCommand::points)
                .map(|point| point.y)
                .min(),
            _ => None,
        });
    tops.min().unwrap()
}

#[test]
fn starts_a_balloon_at_the_top_of_the_text_and_not_of_the_room_of_at_least_spacing() {
    for target in crate::profile::testing::Machine::all() {
        let top = |rule, fill| balloon_top(target, rule, fill);
        assert!(top("atLeast", "TextBox") > top("atLeast", "LineBox"));
        assert_eq!(top("exact", "TextBox"), top("exact", "LineBox"));
    }
}

#[test]
fn steps_the_words_of_a_change_by_whole_dots_of_the_paper_as_the_quirk_says() {
    let body = format!("<w:p>{}</w:p>", changed_run("<w:b/>", "Ann", "bold"));
    // Whether each letter of the label starts a whole number of dots after the last one, within
    // half-EMU rounding, and where the label starts.
    let label = |shape: &str| {
        let overrides = crate::profile::Overrides::default()
            .with_quirk("FormatBalloons", "Shown")
            .with_quirk("BalloonShape", shape);
        let items = first_page(
            &body,
            crate::Configuration::of(crate::Target::default()),
            overrides,
        );
        let run = items
            .iter()
            .find_map(|item| match item {
                Item::Glyphs(run) if run.text.starts_with("Formatted") => Some(run),
                _ => None,
            })
            .unwrap();
        let dot = crate::grid::DOT / 2;
        run.glyphs.windows(2).all(|pair| {
            let rest = (pair[1].x - pair[0].x).units().rem_euclid(dot);
            rest.min(dot - rest) <= 2
        })
    };
    assert!(!label("Square"));
    assert!(label("Round"));
}
