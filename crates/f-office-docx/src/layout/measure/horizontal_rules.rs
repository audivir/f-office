//! The room of a horizontal rule (`o:hr`) on its line. A rule takes the width between its
//! paragraph's indents in its column, so it stands on a line of its own, and its height and
//! `HORIZONTAL_RULE_MARGIN` above and below it. Its shape is its share of the width between the
//! indents in the column of its page, or its written width, wide, in whole dots, and stands at
//! the left, the middle or the right of its room, in whole dots. While a table measures the
//! content of its cells, a rule with a share gives its cell no width, and a rule of its written
//! width gives that width.

use std::rc::Rc;

use f_office_units::Length;

use crate::body::{HorizontalRule, InlineDrawing, RuleAlign, RuleWidth};
use crate::layout::Layout;
use crate::params;
use crate::props::ParaProps;

/// The room of a horizontal rule in a paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RuleRoom {
    /// No room yet: a table measures the content of the rule's cell to choose the cell's width.
    #[default]
    Open,
    /// As [`Self::Open`], in a cell whose grid columns give its content this width, which an
    /// equation array that fills its column takes.
    Cell(Length),
    /// The width between the paragraph's indents in its column, which the rule takes on its
    /// line, and in the column of its page, whose share (`o:hrpct`) the rule's shape takes. In a
    /// table cell the two differ.
    Line { line: Length, page: Length },
}

impl Layout<'_> {
    /// The room of a horizontal rule in a paragraph of the properties `props` in the column
    /// being filled.
    pub(super) fn rule_room_of(&self, props: &ParaProps) -> RuleRoom {
        let left = props.indent_left.unwrap_or(Length::ZERO);
        let right = props.indent_right.unwrap_or(Length::ZERO) + self.grid_right_indent(props);
        let page = self
            .columns
            .get(self.column_index)
            .map_or(self.column.width, |&(_, width)| width);
        RuleRoom::Line {
            line: self.column.width - left - right,
            page: page - left - right,
        }
    }

    /// The drawing of `drawing`, whose horizontal rule is `rule`, with its room in the
    /// paragraph being measured: as wide as the room, and its height and twice
    /// `HORIZONTAL_RULE_MARGIN` high above the baseline, with its shape at the rule's width and
    /// at its place in the room. The shape keeps the rule's height, which the line draws in
    /// whole dots. Without a room yet, a rule of its written width is as wide as its shape, and a
    /// rule with a share, whose width follows the room, has no drawing (`None`).
    pub(super) fn sized_rule(
        &self,
        drawing: &InlineDrawing,
        rule: HorizontalRule,
    ) -> Option<Rc<InlineDrawing>> {
        let (width, line) = match (rule.width, self.measured.rule_room) {
            (RuleWidth::Share(_), RuleRoom::Open | RuleRoom::Cell(_)) => return None,
            (RuleWidth::Share(share), RuleRoom::Line { line, page }) => {
                let part = page.checked_mul(share).map_or(page, |part| {
                    part.div_round(params::HORIZONTAL_RULE_WHOLE_SHARE)
                });
                (part, Some(line))
            }
            (RuleWidth::Written(width), RuleRoom::Open | RuleRoom::Cell(_)) => (width, None),
            (RuleWidth::Written(width), RuleRoom::Line { line, .. }) => (width, Some(line)),
        };
        // The rule is at least one dot wide.
        let width = self.device.snap(width).max(self.device.dots(1));
        let line = line.unwrap_or(width);
        let free = self.device.snap(line) - width;
        let left = match rule.align {
            RuleAlign::Left => Length::ZERO,
            // Half of the free room, down to its dot: the halves of whole dots are exact.
            RuleAlign::Center => self.device.floor(free.div_toward_zero(2)),
            RuleAlign::Right => free,
        };
        let mut shape = drawing.shape.clone();
        shape.width = width;
        shape.height = rule.height;
        Some(Rc::new(InlineDrawing {
            width: line,
            height: rule.height + params::HORIZONTAL_RULE_MARGIN + params::HORIZONTAL_RULE_MARGIN,
            left,
            top: Length::ZERO,
            shape,
            ..drawing.clone()
        }))
    }
}

#[cfg(test)]
mod tests {
    use f_office_paint::{DisplayList, Item, PathCommand};
    use f_office_units::Length;

    use crate::layout::testing::{
        NORMAL, autofit_table, base, find, on_base, on_base_with, p, pass_with, table,
    };
    use crate::numbering::Numbering;
    use crate::params;
    use crate::profile::Profile;
    use crate::quirks::{CellClip, HorizontalRuleRoom, ObjectLineMultiple};

    /// Lays out `body` without a compatibility mode, on a target that lays out a horizontal rule
    /// on a line of its own.
    fn own_line(body: &str) -> DisplayList {
        let target = on_base_with(|profile| profile.with_variant(HorizontalRuleRoom::OwnLine));
        pass_with(body, (NORMAL, None), None, Numbering::default(), target).list
    }

    /// A paragraph of the properties `paragraph` that holds a black horizontal rule without a
    /// line, of the style `style` and the further attributes `attributes`.
    fn rule(paragraph: &str, style: &str, attributes: &str) -> String {
        format!(
            r##"<w:p><w:pPr>{paragraph}</w:pPr><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><v:rect style="{style}" fillcolor="#000000" stroked="f" o:hr="t" {attributes}/></w:pict></w:r></w:p>"##
        )
    }

    /// The box of each path of the first page, in painting order: its left, top, right and
    /// bottom, in units.
    fn paths(list: &DisplayList) -> Vec<[i64; 4]> {
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Path(path) => {
                    let points: Vec<_> = path
                        .commands
                        .iter()
                        .filter_map(|c| match c {
                            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => {
                                Some((p.x.units(), p.y.units()))
                            }
                            _ => None,
                        })
                        .collect();
                    let xs = points.iter().map(|p| p.0);
                    let ys = points.iter().map(|p| p.1);
                    Some([xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?])
                }
                _ => None,
            })
            .collect()
    }

    /// `points` points.
    fn pt(points: i64) -> Length {
        Length::from_points(points).unwrap()
    }

    /// A length to the nearest twip, in units.
    fn twip(length: Length) -> i64 {
        length.nearest_whole(Length::UNITS_PER_TWIP).units()
    }

    #[test]
    fn a_rule_takes_the_room_between_its_indents_and_draws_its_share_at_its_place() {
        let style = "width:100pt;height:1.5pt";
        let body = [
            rule("", style, ""),
            rule(r#"<w:ind w:left="1440" w:right="720"/>"#, style, ""),
            rule(
                r#"<w:jc w:val="center"/>"#,
                style,
                r#"o:hrpct="250" o:hralign="center""#,
            ),
            rule("", style, r#"o:hrpct="0" o:hralign="right""#),
        ]
        .concat();
        let boxes = paths(&own_line(&body));
        let (device, _) = on_base();
        // Without `o:hrpct` a rule spans the 468 pt between the margins, whatever its width,
        // and between the indents.
        assert_eq!([boxes[0][0], boxes[0][2]], [pt(72), pt(540)].map(twip));
        assert_eq!([boxes[1][0], boxes[1][2]], [pt(144), pt(504)].map(twip));
        // A quarter of the room in whole dots, half of the rest from the left, down to its dot;
        // the paragraph's alignment does not move it.
        let width = device.snap(pt(468).div_round(4));
        let left = pt(72) + device.floor((device.snap(pt(468)) - width).div_toward_zero(2));
        assert_eq!([boxes[2][0], boxes[2][2]], [left, left + width].map(twip));
        // A written width at the right.
        let width = device.snap(pt(100));
        assert_eq!(
            [boxes[3][0], boxes[3][2]],
            [pt(540) - width, pt(540)].map(twip)
        );
    }

    #[test]
    fn a_tall_rule_makes_its_line_its_height_and_twice_its_margin_high() {
        // A rule of 12 pt takes 17 pt on its line, as a line of that exact height does, and
        // stands 2.5 pt above its bottom, each in whole dots.
        let tall = own_line(&[rule("", "width:0;height:12pt", ""), p("x")].concat());
        let exact = own_line(
            &[
                r#"<w:p><w:pPr><w:spacing w:line="340" w:lineRule="exact"/></w:pPr></w:p>"#
                    .to_owned(),
                p("x"),
            ]
            .concat(),
        );
        assert_eq!(find(&tall, 'x'), find(&exact, 'x'));
        let (device, _) = on_base();
        let bottom = device.snap(pt(72) + pt(17)) - device.snap(params::HORIZONTAL_RULE_MARGIN);
        let top = bottom - device.snap(pt(12));
        let boxes = paths(&tall);
        assert_eq!([boxes[0][1], boxes[0][3]], [top, bottom].map(twip));
        // A short rule keeps the line of its font.
        let short = own_line(&[rule("", "width:0;height:1.5pt", ""), p("x")].concat());
        let text = own_line(&[p("y"), p("x")].concat());
        assert_eq!(find(&short, 'x'), find(&text, 'x'));
    }

    #[test]
    fn a_rule_on_a_line_of_at_least_spacing_stands_at_the_bottom_of_its_line() {
        let own_line = crate::Target::all()
            .map(|target| Profile::of(target).unwrap())
            .filter(|profile| profile.quirks().horizontal_rule_room == HorizontalRuleRoom::OwnLine)
            .collect::<Vec<_>>();
        assert_ne!(
            own_line.len(),
            0,
            "no target puts a rule on a line of its own"
        );
        for profile in &own_line {
            // The rule's fill, below a paragraph of text or at the top of the page, without a
            // compatibility mode or in `mode`: the one path of the page more than a point high.
            let fill = |paragraph: &str, text: &str, mode: Option<u32>| {
                let body = [text.to_owned(), rule(paragraph, "width:0;height:1.5pt", "")].concat();
                let target = (profile.device(), profile.quirks());
                let list = pass_with(&body, (NORMAL, mode), None, Numbering::default(), target);
                paths(&list.list)
                    .into_iter()
                    .find(|b| b[3] - b[1] > pt(1).units())
            };
            let at_least = r#"<w:spacing w:line="360" w:lineRule="atLeast"/>"#;
            // On a line of at least 18 pt, the rule stands 2.5 pt above the line's bottom, each
            // in whole dots.
            let device = profile.device();
            let margin = device.snap(params::HORIZONTAL_RULE_MARGIN);
            let bottom = device.snap(pt(72) + pt(18)) - margin;
            assert_eq!(fill(at_least, "", None).map(|b| b[3]), Some(twip(bottom)));
            // A bottom border's room or a space after, which the line's box holds below its
            // text, leaves the rule where it is.
            let border = format!(
                r#"<w:pBdr><w:bottom w:val="single" w:sz="4" w:space="1" w:color="auto"/></w:pBdr>{at_least}"#
            );
            let after = r#"<w:spacing w:after="240" w:line="360" w:lineRule="atLeast"/>"#;
            for (text, mode) in [(String::new(), None), (p("x"), None), (p("x"), Some(11))] {
                let alone = fill(at_least, &text, mode);
                assert!(alone.is_some());
                assert_eq!(fill(&border, &text, mode), alone, "border, mode {mode:?}");
                assert_eq!(fill(after, &text, mode), alone, "after, mode {mode:?}");
            }
        }
    }

    #[test]
    fn below_mode_15_a_rule_without_the_paragraph_mark_takes_only_its_own_room() {
        // A rule with text after it ends its line, which the mark is not on: without a mode the
        // line is the rule's 1.5 pt and twice its margin, 6.5 pt (130 twips), and the text's
        // line starts below it, below the margin of 1440 twips. In mode 15, on a target whose
        // objects' runs size their lines, the rule's run gives its line its font's line, as a
        // line of text does.
        let rule = rule("", "width:0;height:1.5pt", "");
        let after = rule.replace("</w:r></w:p>", "</w:r><w:r><w:t>x</w:t></w:r></w:p>");
        let text = [p("y"), p("x")].concat();
        let on = |body: &str, mode| {
            let target = on_base_with(|profile| {
                profile
                    .with_variant(ObjectLineMultiple::ObjectRun)
                    .with_variant(HorizontalRuleRoom::OwnLine)
            });
            let pass = pass_with(body, (NORMAL, mode), None, Numbering::default(), target);
            find(&pass.list, 'x')
        };
        assert_eq!(on(&after, None).2, base(1440 + 130));
        assert_eq!(on(&after, Some(15)), on(&text, Some(15)));
    }

    #[test]
    fn no_cell_clip_cuts_a_rule_in_a_table_cell() {
        // A rule in a cell of 2 inches spans the 468 pt of the page's column, past its cell, on
        // a target that clips what a cell draws: its shape stays out of the cell's clip.
        let cell = rule("", "width:0;height:1.5pt", "");
        let body = table("", &[2880], &[("", &[&cell])]) + &p("x");
        let quirks = on_base_with(|profile| {
            profile
                .with_variant(CellClip::InsideLines)
                .with_variant(HorizontalRuleRoom::OwnLine)
        });
        let list = pass_with(&body, ("", None), None, Numbering::default(), quirks).list;
        let unclipped = paths(&list);
        assert_eq!(unclipped.len(), 1);
        assert_eq!(unclipped[0][2] - unclipped[0][0], twip(pt(468)));
    }

    #[test]
    fn a_rule_with_a_share_gives_its_autofit_cell_no_width_and_a_written_rule_its_width() {
        // An autofit table of two cells of no width: the first holds "Ab" and a rule, the
        // second "x". A rule with a share leaves the table as it is without the rule; a rule
        // of `o:hrpct="0"` makes its cell at least its written width wide.
        let cell = r#"<w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr>"#;
        let x_with = |rule: &str| {
            let first = format!("{cell}{}{rule}", p("Ab"));
            let second = format!("{cell}{}", p("x"));
            let body = autofit_table(
                r#"<w:tblW w:w="0" w:type="auto"/>"#,
                &[1440, 1440],
                &[("", &[&first, &second])],
            );
            find(&own_line(&body), 'x').1
        };
        let none = x_with("");
        let share = rule("", "width:300pt;height:1.5pt", "");
        assert_eq!(x_with(&share), none);
        let written = rule("", "width:100pt;height:1.5pt", r#"o:hrpct="0""#);
        // The page's margin is 72 pt.
        assert!(x_with(&written) >= (pt(72) + pt(100)).units());
    }

    #[test]
    fn a_standard_rule_paints_its_engraved_edge_after_its_shape() {
        let edges = |attributes: &str| {
            let list = own_line(&rule("", "width:0;height:3pt", attributes));
            list.pages()[0]
                .items()
                .iter()
                .filter_map(|item| match item {
                    Item::Rect(rect) => Some([rect.color.r, rect.color.g, rect.color.b]),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let [dark, light] = [
            params::HORIZONTAL_RULE_DARK_EDGE,
            params::HORIZONTAL_RULE_LIGHT_EDGE,
        ];
        assert_eq!(edges(r#"o:hrstd="t""#), [dark, dark, light, light]);
        assert_eq!(
            edges(r#"o:hrstd="t" o:hrnoshade="t""#),
            Vec::<[u8; 3]>::new()
        );
        assert_eq!(edges(""), Vec::<[u8; 3]>::new());
    }

    #[test]
    fn justified_line_before_a_horizontal_rule_is_aligned_as_last_unlike_a_plain_shape() {
        // A justified line immediately before an inline VML horizontal rule (`o:hr="t"`) aligns
        // as a last line (unstretched), both with and without text after the rule, and in RTL
        // paragraphs. A plain overflowing inline VML rectangle without `o:hr="t"` still justifies
        // its preceding line.
        let both = r#"<w:jc w:val="both"/>"#;
        let hr = r#"<w:pict xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><v:rect style="width:0;height:1.5pt" o:hralign="center" o:hrstd="t" o:hr="t"/></w:pict>"#;
        let plain_wide = r##"<w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:rect style="width:453.6pt;height:6pt" fillcolor="#cccccc" stroked="f"/></w:pict>"##;
        let para = |props: &str, before: &str, obj: &str, after: &str| {
            format!(
                r#"<w:p><w:pPr>{props}</w:pPr><w:r><w:t xml:space="preserve">{before}</w:t>{obj}<w:t>{after}</w:t></w:r></w:p>"#
            )
        };
        let plain_left = own_line(&para("", "aa b", "", ""));
        let hr_both = own_line(&para(both, "aa b", hr, ""));
        let hr_both_after = own_line(&para(both, "aa b", hr, "cc"));
        assert_eq!(find(&hr_both, 'b').1, find(&plain_left, 'b').1);
        assert_eq!(find(&hr_both_after, 'b').1, find(&plain_left, 'b').1);

        // In a two-line justified paragraph before a horizontal rule, the wrapped first line still
        // justifies while the second line immediately before the rule does not.
        let first_line = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen ";
        let multiline_hr = own_line(&para(both, &format!("{first_line}aa z"), hr, ""));
        let multiline_plain = own_line(&para(both, &format!("{first_line}aa z"), "", ""));
        assert_eq!(find(&multiline_hr, 'z').1, find(&multiline_plain, 'z').1);

        // Control: an ordinary wide VML rectangle without `o:hr="t"` still justifies the line
        // before it.
        let wide_both = own_line(&para(both, "aa b c", plain_wide, ""));
        assert!(find(&wide_both, 'b').1 > find(&plain_left, 'b').1 + pt(100).units());

        // Control: a manual line break (`<w:br/>`) before a horizontal rule still justifies when
        // `w:doNotExpandShiftReturn` is off.
        let br_hr = own_line(&format!(
            "<w:p><w:pPr>{both}</w:pPr><w:r><w:t>aa b</w:t><w:br/>{hr}</w:r></w:p>"
        ));
        assert!(find(&br_hr, 'b').1 > find(&plain_left, 'b').1 + pt(100).units());

        // Right-to-left justified line before a horizontal rule aligns to the right edge without
        // stretching its spaces.
        let rtl_both = r#"<w:bidi/><w:jc w:val="both"/>"#;
        let rtl_hr = own_line(&para(rtl_both, "aa b", hr, ""));
        let rtl_last = own_line(&para(rtl_both, "aa b", "", ""));
        assert_eq!(find(&rtl_hr, 'b').1, find(&rtl_last, 'b').1);
    }
}
