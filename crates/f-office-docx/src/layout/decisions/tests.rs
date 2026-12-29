//! The layout's target decisions on the variants of their quirks.

use super::{
    AskedCell, ChartUnits, ColumnAsk, GridTies, PercentLeast, ShortfallPayers, SingleUnderline,
    SliceStroke, SolidPaint, TableRules, TwipShares, UnnamedBreaks, aligned_check_box_end,
    aligned_object_end, aligned_picture_shift, area_share, box_top_inset, chart_unit_label,
    chart_units, check_box_cross, check_box_square_top, check_box_strokes, check_box_top,
    compound_symbols, end_space_fit, fitted_box_height, floating_wrap_room, grid_single_parts,
    grows_exact_page_row, inline_picture_cut, justifies_east_asian, kept_end_spaces,
    kept_start_moves, line_start_mark, lone_mark_start, lowered_picture_ascent,
    moves_overlapping_table, opening_without_half, own_size_share, play_emf, play_wmf,
    property_date, row_mark_after_table, run_marks_follow_steps, screen_form_share, share_size,
    shrinks_auto_space_alone, shrinks_marks, shrinks_marks_of_every_line, single_underline,
    slice_stroke, start_mark_share, top_band_rows, translucent_paint, unhung_mark_lead,
    unhung_mark_word, unnamed_east_asian_breaks, upright_across, upright_along, upright_form,
    vinculum_rounding, vml_metafile_shift, vml_object_step, wraps_upward,
};
use crate::chart::{
    BarStacking, ChartGroup, Columns, Decimal, DisplayUnits, LineJoin, Series, SeriesFill,
    SeriesLabels, SliceOutline,
};
use crate::dates::DateTime;
use crate::grid::{Device, LineRounding};
use crate::lines::{
    CompoundSymbols, EndSpaceFit, LineStartMark, LoneMarkStart, OpeningWithoutHalf, UnhungMarkLead,
    UnhungMarkWord, VinculumOf,
};
use crate::mode::{CompatibilityMode, ModeRules};
use crate::profile::Profile;
use crate::quirks::{
    AlignedCheckBoxEnd, AlignedDrawingPicture, AlignedObjectEnd, AreaShare, AutoSpaceShrink,
    BoxTextTop, CellTopBand, ChartDisplayUnits, ChartSliceOutline, ChartUnitLabel, CheckBoxCross,
    CheckBoxHeight, CheckBoxStrokes, CheckBoxTop, ContextAfterTable, EastAsianDefaultUse, EastAsianUnderline,
    EastAsianUnderlineForm, EmDashCompound, EmfFrameSpan, ExactPageRowTop, FittedBoxHeight,
    FloatingTableOverlap, FloatingTableUpward, FloatingTableWrap, GridSingleLine, GridStepsTop,
    InlinePictureClip, LoneMarkHang, LoweredPictureAscent, MarkShrinkBefore15, MarkShrinkSwitch,
    MathBarDots, NarrowedPercentTwips, OpeningHalfAfterTab, PercentCellRounding, PercentSpanLeast,
    PropertyDateZone, RightToLeftEndSpace, RunLineSpan, ShareSize, StartMarkShare, TopLinePunct,
    TranslucentPaint, TwipsAskRows, UnderlineRoom, UnderlineSize, UnhungMarkCompound,
    UnhungMarkReach, UnnamedEastAsianBreaks, UprightAcross, UprightAlong, UprightForms,
    VmlObjectSteps, VmlPictureRoom, WidenedPercentTwips, WmfForm, WmfShapeEdges, WrapEdgeMove,
};
use crate::styles::UnnamedLeastWidth;
use crate::text::EastAsianDefault;
use f_office_drawingml::shape::{CompoundLine, Geometry, ShapeLook};
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::{Group, GroupPlaces, Item, Opacity, Point, Rgb};
use f_office_units::Length;

/// A length of `count` half-points.
fn half_points(count: i64) -> Length {
    Length::from_half_points(count).unwrap()
}

/// A red outline of one point's width with the join `join`, dashed or not.
fn red_outline(join: LineJoin, dashed: bool) -> SliceOutline {
    let red = Rgb { r: 255, g: 0, b: 0 };
    SliceOutline {
        look: ShapeLook::plain(
            Geometry::Line,
            None,
            Some((red, Length::from_units(Length::UNITS_PER_POINT))),
        ),
        join,
        dashed,
        solid_fill: true,
    }
}

#[test]
fn strokes_a_solid_slice_outline_with_a_round_join_or_none_where_the_target_does() {
    let round = Profile::base()
        .with_variant(ChartSliceOutline::RoundJoins)
        .quirks();
    let theme = ShapeTheme::default();
    let stroked = SliceStroke::Round {
        paint: SolidPaint::opaque(Rgb { r: 255, g: 0, b: 0 }),
        width: Length::from_units(Length::UNITS_PER_POINT),
    };
    for join in [LineJoin::Unwritten, LineJoin::Round] {
        let found = slice_stroke(&round, Some(&red_outline(join, false)), &theme);
        assert_eq!(found, stroked);
    }
    assert_eq!(slice_stroke(&round, None, &theme), SliceStroke::None);
}

#[test]
fn leaves_out_the_other_slice_outlines_and_every_one_where_the_target_does_not_know_them() {
    let base = Profile::base();
    let round = base.with_variant(ChartSliceOutline::RoundJoins).quirks();
    let theme = ShapeTheme::default();
    let mut double = red_outline(LineJoin::Round, false);
    double.look.compound = CompoundLine::Double;
    let mut gradient = red_outline(LineJoin::Round, false);
    gradient.solid_fill = false;
    let mut unresolved = red_outline(LineJoin::Round, false);
    unresolved.look = ShapeLook::plain(Geometry::Line, None, None);
    let others = [
        red_outline(LineJoin::Miter, false),
        red_outline(LineJoin::Bevel, false),
        red_outline(LineJoin::Round, true),
        double,
        gradient,
        unresolved,
    ];
    for outline in &others {
        let found = slice_stroke(&round, Some(outline), &theme);
        assert_eq!(found, SliceStroke::LeftOut, "{outline:?}");
    }
    let unknown = base.with_variant(ChartSliceOutline::Unknown).quirks();
    let plain = red_outline(LineJoin::Round, false);
    let found = slice_stroke(&unknown, Some(&plain), &theme);
    assert_eq!(found, SliceStroke::LeftOut);
}

#[test]
fn counts_kept_rtl_end_spaces_in_the_fit_in_a_left_to_right_paragraph() {
    let base = Profile::base();
    let kept = base
        .with_variant(RightToLeftEndSpace::RunLevelBesideLeftToRight)
        .quirks();
    let paragraph = base
        .with_variant(RightToLeftEndSpace::ParagraphLevel)
        .quirks();
    let fit = |quirks, bidi| end_space_fit(quirks, bidi) == EndSpaceFit::WithRightToLeftSpaces;
    assert!(fit(&kept, false));
    assert!(!fit(&kept, true));
    assert!(!fit(&paragraph, false));
    // The spaces of runs with `w:rtl` keep their level beside left-to-right text only.
    assert_eq!(kept_end_spaces(&kept, || true, [true, true, false]), 2);
    assert_eq!(kept_end_spaces(&kept, || false, [true]), 0);
    assert_eq!(kept_end_spaces(&paragraph, || true, [true]), 0);
}

#[test]
fn writes_a_date_property_in_utc_or_as_its_local_date() {
    // 23:30 UTC on January 15, which is the next day 8 hours east of UTC.
    let late = DateTime {
        year: 2026,
        month: 1,
        day: 15,
        hour: 23,
        minute: 30,
        second: 0,
    };
    let base = Profile::base();
    let utc = base.with_variant(PropertyDateZone::Utc).quirks();
    let local = base.with_variant(PropertyDateZone::LocalDate).quirks();
    let picture = Some("yyyy-MM-dd HH:mm");
    assert_eq!(
        property_date(&utc, 480, late, picture).as_deref(),
        Some("2026-01-15 23:30")
    );
    assert_eq!(property_date(&utc, 480, late, None), None);
    assert_eq!(
        property_date(&local, 480, late, picture).as_deref(),
        Some("2026-01-16 00:00")
    );
    assert_eq!(
        property_date(&local, 480, late, None).as_deref(),
        Some("16/1/2026")
    );
    assert_eq!(
        property_date(&local, -300, late, None).as_deref(),
        Some("15/1/2026")
    );
}

#[test]
fn paints_a_top_band_from_the_line_also_for_a_merged_cell_that_starts_a_page() {
    // A band from the line, (12, 13), and one below the margin, (13, 37), in layout units.
    let pt = Length::from_units;
    let from_line = || Some((pt(12), pt(13)));
    let below_margin = || Some((pt(13), pt(37)));
    let base = Profile::base();
    let margin = base.with_variant(CellTopBand::BelowMargin).quirks();
    let line = base.with_variant(CellTopBand::FromLineEdge).quirks();
    let band = |quirks, merged| top_band_rows(quirks, merged, below_margin, from_line);
    // A cell that continues no merged region.
    assert_eq!(band(&margin, (false, false)), below_margin());
    assert_eq!(band(&line, (false, false)), from_line());
    // A cell that continues one at the top of a page takes its own line, and its band there.
    assert_eq!(band(&margin, (true, false)), None);
    assert_eq!(band(&line, (true, false)), from_line());
    // A cell that continues one on the same page has neither.
    assert_eq!(band(&margin, (true, true)), None);
    assert_eq!(band(&line, (true, true)), None);
}

#[test]
fn paints_no_top_band_of_no_height_and_one_below_the_margin_without_a_top_line() {
    let pt = Length::from_units;
    let below_margin = || Some((pt(13), pt(37)));
    let line = Profile::base()
        .with_variant(CellTopBand::FromLineEdge)
        .quirks();
    // A line whose band has no height, and a cell without a top line.
    let flat = || Some((pt(12), pt(12)));
    assert_eq!(
        top_band_rows(&line, (false, false), below_margin, flat),
        None
    );
    assert_eq!(
        top_band_rows(&line, (false, false), below_margin, || None),
        below_margin()
    );
}

#[test]
fn cuts_an_inline_picture_only_on_a_target_that_clips_it() {
    let base = Profile::base();
    let band = (Length::from_units(254_000), Length::from_units(762_000));
    let clips = base.with_variant(InlinePictureClip::LineBox).quirks();
    assert_eq!(inline_picture_cut(&clips, || Some(band)), Some(band));
    assert_eq!(
        inline_picture_cut(&clips, || None::<(Length, Length)>),
        None
    );
    let whole = base.with_variant(InlinePictureClip::Unknown).quirks();
    assert_eq!(inline_picture_cut(&whole, || Some(band)), None);
}

#[test]
fn places_an_east_asian_underline_from_the_pixel_depth_where_the_target_does() {
    let base = Profile::base();
    let pixels = base.with_variant(EastAsianUnderline::PixelDescent).quirks();
    let post = base.with_variant(EastAsianUnderline::PostTable).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    let size = Length::from_half_points(21).unwrap();
    let from_post = |_| (-(dot * 6), dot * 2);
    // 10.5 pt is 87.5 pixels at 600 dpi, 88 rounded; a depth of 36 units of 256 there is 12.375
    // pixels, 12 rounded.
    let depth = |pels: u16| (pels == 88).then_some(12);
    // 0.7 of 12 pixels is 8.4, 8 rounded, and 4 more: 12 dots below the baseline. A twentieth of
    // 10.5 pt is 10.5 twips, 11 rounded, which is 0.55 pt or 4.58 dots: 5 dots.
    assert_eq!(
        single_underline(&pixels, &device, (size, true), from_post, depth).line,
        (-(dot * 12), dot * 5)
    );
    assert_eq!(
        single_underline(&pixels, &device, (size, false), from_post, depth).line,
        from_post(None)
    );
    assert_eq!(
        single_underline(&post, &device, (size, true), from_post, depth).line,
        from_post(None)
    );
    // A size whose depth the face does not give keeps the post line.
    assert_eq!(
        single_underline(&pixels, &device, (size, true), from_post, |_| None).line,
        from_post(None)
    );
}

#[test]
fn scales_a_post_underline_at_whole_pixels_and_raises_it_into_its_room_where_the_target_does() {
    let base = Profile::base();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // 9.5 pt is 79.17 pixels at 600 dpi, 79 rounded, where the face is 16 pixels deep.
    let size = Length::from_half_points(19).unwrap();
    let depth = |pels: u16| (pels == 79).then_some(16);
    // The face's post line is 9 dots below the baseline and 6 thick at the exact size, and 11
    // below and 7 thick at 79 pixels per em.
    let post = |pels: Option<u16>| match pels {
        None => (-(dot * 9), dot * 6),
        Some(pels) => (-(dot * i64::from(pels / 7)), dot * 7),
    };
    let exact = base.quirks();
    assert_eq!(
        single_underline(&exact, &device, (size, false), post, depth).line,
        (-(dot * 9), dot * 6)
    );
    let pixels = base.with_variant(UnderlineSize::WholePixels);
    assert_eq!(
        single_underline(&pixels.quirks(), &device, (size, false), post, depth).line,
        (-(dot * 11), dot * 7)
    );
    // The line from 11 to 18 dots below rises until it ends at the depth of 16 dots, and its
    // form stays at 11 dots below.
    let roomed = pixels.with_variant(UnderlineRoom::PixelDepth).quirks();
    assert_eq!(
        single_underline(&roomed, &device, (size, false), post, depth),
        SingleUnderline {
            line: (-(dot * 9), dot * 7),
            form: -(dot * 11),
            gap: None,
        }
    );
    assert_eq!(
        single_underline(&roomed, &device, (size, false), post, |_| None).line,
        (-(dot * 11), dot * 7)
    );
    // An East Asian face's line from its depth keeps its place: 0.7 of 16 pixels is 11.2, 11
    // rounded, and 4 more; a twentieth of 9.5 pt is 9.5 twips, 10 rounded, 4.17 dots.
    let east_asian = pixels
        .with_variant(UnderlineRoom::PixelDepth)
        .with_variant(EastAsianUnderline::PixelDescent)
        .quirks();
    assert_eq!(
        single_underline(&east_asian, &device, (size, true), post, depth),
        SingleUnderline {
            line: (-(dot * 15), dot * 4),
            form: -(dot * 15),
            gap: None,
        }
    );
    // Where the target draws its other kinds from the line itself, the line carries its
    // thickness of 10 whole twips as the gap of its double underline.
    let single_line = pixels
        .with_variant(UnderlineRoom::PixelDepth)
        .with_variant(EastAsianUnderline::PixelDescent)
        .with_variant(EastAsianUnderlineForm::SingleLine)
        .quirks();
    assert_eq!(
        single_underline(&single_line, &device, (size, true), post, depth).gap,
        Length::from_twips(10)
    );
}

#[test]
fn crosses_a_checked_check_box_from_one_dot_past_its_corners_where_the_target_does() {
    let base = Profile::base();
    let diagonals = base.with_variant(CheckBoxCross::Diagonals).quirks();
    let omitted = base.with_variant(CheckBoxCross::Omitted).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // The strokes' middles of a square of 86 dots with its top left corner at dots 100 and 200.
    let corner = Point {
        x: dot * 100,
        y: dot * 200,
    };
    let side = dot * 86;
    let at = |x: i64, y: i64| Point {
        x: dot * x,
        y: dot * y,
    };
    assert_eq!(
        check_box_cross(&diagonals, &device, (corner, (side, side))),
        Some([(at(99, 199), at(187, 287)), (at(187, 199), at(99, 287))])
    );
    assert_eq!(
        check_box_cross(&omitted, &device, (corner, (side, side))),
        None
    );
    // A square 80 dots high joins its own corners.
    assert_eq!(
        check_box_cross(&diagonals, &device, (corner, (side, dot * 80))),
        Some([(at(99, 199), at(187, 281)), (at(187, 199), at(99, 281))])
    );
}

#[test]
fn lowers_a_check_box_square_s_top_to_the_face_s_pixel_line_top_where_the_target_does() {
    let base = Profile::base();
    let line_top = base.with_variant(CheckBoxHeight::PixelLineTop).quirks();
    let side = base.with_variant(CheckBoxHeight::Side).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // A baseline at dot 300, strokes 6 dots wide, and a side whose top stroke's middle lies at
    // dot 210.
    let (baseline, top, stroke) = (dot * 300, dot * 210, dot * 6);
    // A line top of 87 pixels puts the outer edge of the top stroke at dot 213 at the highest,
    // its middle at dot 216.
    assert_eq!(
        check_box_square_top(&line_top, &device, (baseline, top, stroke), Some(87)),
        dot * 216
    );
    // A line top of 95 pixels leaves the side's top, which lies lower.
    assert_eq!(
        check_box_square_top(&line_top, &device, (baseline, top, stroke), Some(95)),
        top
    );
    // A face without pixel heights, and a target that keeps the side, leave it too.
    assert_eq!(
        check_box_square_top(&line_top, &device, (baseline, top, stroke), None),
        top
    );
    assert_eq!(
        check_box_square_top(&side, &device, (baseline, top, stroke), Some(87)),
        top
    );
}

#[test]
fn ends_a_line_of_check_boxes_at_the_whole_dot_step_of_its_last_box_where_the_target_does() {
    let base = Profile::base();
    let stepped = base.with_variant(AlignedCheckBoxEnd::BoxStep).quirks();
    let unended = base.with_variant(AlignedCheckBoxEnd::Unended).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // A box whose room is 11.499 pt wide, 95.83 dots, starts 0.4 dot past dot 500: it starts
    // on dot 500, and its step of 96 whole dots ends the line on dot 596.
    let width = Length::from_units(Length::UNITS_PER_POINT * 11_499 / 1_000);
    let x = dot * 500 + dot.div_toward_zero(5) * 2;
    assert_eq!(
        aligned_check_box_end(&stepped, &device, (x, width)),
        Some(dot * 596)
    );
    // A target that keeps the line's exact start gives it no end.
    assert_eq!(aligned_check_box_end(&unended, &device, (x, width)), None);
}

#[test]
fn ends_a_line_of_text_at_the_whole_dot_width_of_its_last_object_where_the_target_does() {
    let base = Profile::base();
    let stepped = base.with_variant(AlignedObjectEnd::ObjectStep).quirks();
    let unended = base.with_variant(AlignedObjectEnd::Unended).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // The text before the object ends on dot 800. A VML picture of 393 twips, 163.75 dots,
    // counts 164 dots, its width on the nearest dot.
    let before = dot * 800;
    let width = Length::from_units(Length::UNITS_PER_TWIP * 393);
    assert_eq!(
        aligned_object_end(&stepped, &device, (before, width, None)),
        Some(dot * 964)
    );
    // A DrawingML picture counts the step that the device's steps take across it.
    assert_eq!(
        aligned_object_end(&stepped, &device, (before, width, Some(dot * 163))),
        Some(dot * 963)
    );
    // A target that keeps the line's exact start gives it no end.
    assert_eq!(
        aligned_object_end(&unended, &device, (before, width, None)),
        None
    );
}

#[test]
fn steps_across_a_vml_object_by_its_width_on_the_nearest_dot_where_the_target_does() {
    use crate::grid::Advances;
    use crate::quirks::GlyphSegments;
    let stepping = |steps: VmlObjectSteps, segments: GlyphSegments| {
        let profile = Profile::base().with_variant(steps).with_variant(segments);
        let device =
            Device::of(600, &profile.quirks())
                .unwrap()
                .with_advances(Advances::RightEdge {
                    bias: Length::from_units(127),
                    limit: Length::from_units(4_572),
                    segment: Length::from_units(3_121_152),
                    point_steps: std::num::NonZeroU32::new(1_024),
                    start: f_office_paint::WriterOffset::NONE,
                });
        (profile.quirks(), device)
    };
    // A VML picture of 391 twips, 162.92 dots, takes 163 dots, its width on the nearest dot; the
    // step across a DrawingML picture of that width would take 162.
    let width = Length::from_units(Length::UNITS_PER_TWIP * 391);
    let (nearest, device) = stepping(VmlObjectSteps::NearestDotStep, GlyphSegments::FromRestart);
    assert_eq!(
        vml_object_step(&nearest, &device, width),
        Some(device.dots(163))
    );
    // A target whose steps start again after the object takes no step across it.
    let (restarted, device) = stepping(VmlObjectSteps::Restarted, GlyphSegments::FromRestart);
    assert_eq!(vml_object_step(&restarted, &device, width), None);
    // So does a device whose steps start again after every inline object.
    let (nearest, device) = stepping(VmlObjectSteps::NearestDotStep, GlyphSegments::FromLineStart);
    assert_eq!(vml_object_step(&nearest, &device, width), None);
}

#[test]
fn keeps_a_drawing_picture_of_a_moved_aligned_line_at_its_exact_place_where_the_target_does() {
    let base = Profile::base();
    let exact = base
        .with_variant(AlignedDrawingPicture::ExactPlace)
        .quirks();
    let with_line = base.with_variant(AlignedDrawingPicture::WithLine).quirks();
    let moved = Length::from_units(Length::UNITS_PER_POINT * 7 / 100);
    // A DrawingML picture goes back by the line's move; a VML picture moves with the line.
    assert_eq!(aligned_picture_shift(&exact, (moved, false)), -moved);
    assert_eq!(aligned_picture_shift(&exact, (moved, true)), Length::ZERO);
    assert_eq!(
        aligned_picture_shift(&with_line, (moved, false)),
        Length::ZERO
    );
}

#[test]
fn stands_an_upright_glyph_whole_dots_across_its_line_where_the_target_does() {
    let base = Profile::base();
    let drawn = base.with_variant(UprightAcross::DrawnDots).quirks();
    let exact = base.with_variant(UprightAcross::Exact).quirks();
    let device = Device::per_inch(600).unwrap();
    // 10.5 pt is 87.5 dots, drawn at 88; the axis lies 92/256 of the size above the baseline.
    let size = Length::from_half_points(21).unwrap();
    let axis = size.checked_mul(92).unwrap().div_toward_zero(256);
    // Half the drawn size, 44 dots, less the axis at the drawn size, 31.625 dots rounded to 32.
    assert_eq!(
        upright_across(&drawn, &device, (size, axis, None)),
        device.dots(12)
    );
    // The middle of the frame of Yu Mincho's ideographs, 1557/4096 of the size, is 33.45 dots.
    let middle = size.checked_mul(1557).unwrap().div_toward_zero(4096);
    assert_eq!(
        upright_across(&drawn, &device, (size, axis, Some(middle))),
        device.dots(11)
    );
    // The exact distance is 36/256 of the size, about 12.3 dots.
    assert_eq!(
        upright_across(&exact, &device, (size, axis, Some(middle))),
        size.div_toward_zero(2) - axis
    );
}

#[test]
fn puts_an_upright_glyph_on_whole_dots_along_its_line_where_the_target_does() {
    let base = Profile::base();
    let drawn = base.with_variant(UprightAlong::DrawnDots).quirks();
    let exact = base.with_variant(UprightAlong::Exact).quirks();
    let device = Device::per_inch(600).unwrap();
    // SimSun at 11 pt, 91.67 dots drawn at 92: a vertical origin of 220 of its 256 units is
    // 78.77 dots at the size and 79.06 at the drawn size, which rounds to 79.
    let size = Length::from_half_points(22).unwrap();
    let top = size.checked_mul(220).unwrap().div_toward_zero(256);
    // The glyph lies on dot 1815 of the frame, and the writer's place one twip past it; the
    // frame's dots lie a third of a dot before the page's.
    let place = device.dots(1815);
    let x = place + Length::from_twips(1).unwrap();
    let shift = device.dots(1).div_toward_zero(3);
    assert_eq!(
        upright_along(
            &drawn,
            &device,
            (size, top, Length::ZERO),
            (x, place, shift)
        ),
        place + shift + device.dots(79) - x
    );
    // A synthetic bold face moves the glyph a fifty-first of the size further, before the
    // rounding: at 8 pt, 66.67 dots drawn at 67, a vertical origin of 200 of 256 units is 52.34
    // dots and the move 1.31 dots, which round together to 54, where each rounded on its own
    // would give 53.
    let small = Length::from_half_points(16).unwrap();
    let small_top = small.checked_mul(200).unwrap().div_toward_zero(256);
    assert_eq!(
        upright_along(
            &drawn,
            &device,
            (small, small_top, small.div_round(51)),
            (x, place, shift)
        ),
        place + shift + device.dots(54) - x
    );
    let bold = size.div_round(51);
    for moved in [Length::ZERO, bold] {
        assert_eq!(
            upright_along(&exact, &device, (size, top, moved), (x, place, shift)),
            top + moved
        );
    }
}

/// Fonts whose one face gives glyph 7 the vertical alternate 70 and no other glyph one.
struct VerticalSeven;

impl crate::Fonts for VerticalSeven {
    fn face(
        &self,
        _family: &f_office_fonts::FamilyName,
        _bold: bool,
        _italic: bool,
    ) -> Option<crate::ChosenFace> {
        None
    }

    fn glyph(&self, _font: f_office_fonts::FontId, _ch: char) -> Option<u32> {
        None
    }

    fn advance(&self, _font: f_office_fonts::FontId, _glyph: u32) -> Option<u16> {
        None
    }

    fn vertical_alternate(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u32> {
        (glyph == 7).then_some(70)
    }
}

#[test]
fn draws_an_upright_glyph_as_its_vertical_alternate_where_the_target_does() {
    let base = Profile::base();
    let alternates = base.with_variant(UprightForms::VerticalAlternates).quirks();
    let character_map = base.with_variant(UprightForms::CharacterMap).quirks();
    let font = f_office_fonts::FontId::from_index(0);
    // The face's alternate takes the glyph's place, and a glyph without one keeps its own.
    assert_eq!(upright_form(&alternates, &VerticalSeven, (font, 7)), 70);
    assert_eq!(upright_form(&alternates, &VerticalSeven, (font, 8)), 8);
    // A target that draws the character map's glyph keeps it.
    assert_eq!(upright_form(&character_map, &VerticalSeven, (font, 7)), 7);
}

#[test]
fn moves_a_line_by_its_kept_start_past_a_wrap_edge_where_the_target_or_the_wrap_does() {
    let base = Profile::base();
    let kept = base.with_variant(WrapEdgeMove::KeptPastStart).quirks();
    let edge = base.with_variant(WrapEdgeMove::EdgePastStart).quirks();
    assert!(kept_start_moves(&kept, false));
    assert!(kept_start_moves(&kept, true));
    // A frame or a floating table that keeps the whole start moves the line on every target.
    assert!(kept_start_moves(&edge, true));
    assert!(!kept_start_moves(&edge, false));
}

#[test]
fn hands_a_check_box_its_strokes_middle_lines_where_the_target_strokes_them() {
    let base = Profile::base();
    let lines = base.with_variant(CheckBoxStrokes::MiddleLines).quirks();
    let outlines = base.with_variant(CheckBoxStrokes::Outlines).quirks();
    let width = Length::from_units(18_288);
    assert_eq!(
        check_box_strokes(&lines, width),
        Some(GroupPlaces::MiddleLines { width })
    );
    assert_eq!(check_box_strokes(&outlines, width), None);
}

#[test]
fn stands_a_check_box_cell_on_the_pixel_depth_where_the_target_does() {
    let base = Profile::base();
    let descent = base.with_variant(CheckBoxTop::PixelDescent).quirks();
    let ascent = base.with_variant(CheckBoxTop::Ascent).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    // A baseline 0.4 dots below dot 700, a face with an ascent of 85.3 dots, and a cell of 105
    // dots.
    let baseline = dot * 700 + Length::from_units(dot.units() * 2 / 5);
    let face_ascent = Length::from_units(dot.units() * 853 / 10);
    let cell = dot * 105;
    // The cell ends the face's depth of 20 pixels below the baseline's dot 700 and is 105 dots
    // high: its top is dot 615.
    assert_eq!(
        check_box_top(&descent, &device, (baseline, face_ascent, cell), Some(20)),
        dot * 615
    );
    // The ascent hangs the cell from 615.1 dots, dot 615 too; a smaller ascent moves it.
    let lower = Length::from_units(dot.units() * 80);
    assert_eq!(
        check_box_top(&ascent, &device, (baseline, lower, cell), Some(20)),
        device.snap(baseline - lower)
    );
    assert_eq!(
        check_box_top(&descent, &device, (baseline, lower, cell), Some(20)),
        dot * 615
    );
    // A face that gives no depth keeps the ascent.
    assert_eq!(
        check_box_top(&descent, &device, (baseline, lower, cell), None),
        device.snap(baseline - lower)
    );
}

#[test]
fn an_opening_mark_first_after_a_tab_gives_no_half_only_under_like_line_start() {
    let base = Profile::base();
    let like_line_start = base
        .with_variant(OpeningHalfAfterTab::LikeLineStart)
        .quirks();
    let counts = base.with_variant(OpeningHalfAfterTab::Counts).quirks();
    assert_eq!(
        opening_without_half(&like_line_start),
        OpeningWithoutHalf::LineOrTabStart
    );
    assert_eq!(opening_without_half(&counts), OpeningWithoutHalf::LineStart);
}

#[test]
fn the_em_dash_joins_no_digits_only_under_ends_word() {
    let base = Profile::base();
    let ends_word = base.with_variant(EmDashCompound::EndsWord).quirks();
    let joins = base.with_variant(EmDashCompound::Joins).quirks();
    assert_eq!(compound_symbols(&ends_word), CompoundSymbols::ExceptEmDash);
    assert_eq!(compound_symbols(&joins), CompoundSymbols::All);
}

#[test]
fn the_paragraph_after_a_table_meets_the_row_end_mark_only_under_row_mark() {
    let base = Profile::base();
    let row_mark = base.with_variant(ContextAfterTable::RowMark).quirks();
    let ignored = base.with_variant(ContextAfterTable::Ignored).quirks();
    assert!(row_mark_after_table(&row_mark));
    assert!(!row_mark_after_table(&ignored));
}

#[test]
fn an_unhung_closing_quote_ends_its_word_only_under_ends_word() {
    let base = Profile::base();
    let ends_word = base.with_variant(UnhungMarkCompound::EndsWord).quirks();
    let joins = base.with_variant(UnhungMarkCompound::Joins).quirks();
    assert_eq!(unhung_mark_word(&ends_word), UnhungMarkWord::Ends);
    assert_eq!(unhung_mark_word(&joins), UnhungMarkWord::Joins);
}

#[test]
fn a_lone_mark_hangs_only_from_within_the_width_under_within_width() {
    let base = Profile::base();
    let within = base.with_variant(LoneMarkHang::WithinWidth).quirks();
    let after = base.with_variant(LoneMarkHang::AfterShrink).quirks();
    assert_eq!(lone_mark_start(&within), LoneMarkStart::WithinWidth);
    assert_eq!(lone_mark_start(&after), LoneMarkStart::AfterShrink);
}

#[test]
fn an_unhung_mark_leads_as_a_character_only_under_half_before_where_its_paragraph_turns_hanging_off()
 {
    let base = Profile::base();
    let half = base.with_variant(UnhungMarkReach::HalfBefore).quirks();
    let whole = base.with_variant(UnhungMarkReach::WholeMark).quirks();
    assert_eq!(unhung_mark_lead(&half, false), UnhungMarkLead::AsCharacter);
    // A paragraph that leaves `w:overflowPunct` on and hangs no mark for another reason, such as
    // one in a table cell, keeps no lead.
    assert_eq!(unhung_mark_lead(&half, true), UnhungMarkLead::AsHanging);
    assert_eq!(unhung_mark_lead(&whole, false), UnhungMarkLead::AsHanging);
    assert_eq!(unhung_mark_lead(&whole, true), UnhungMarkLead::AsHanging);
}

#[test]
fn a_line_start_mark_gives_up_its_half_only_under_half_before_in_a_left_to_right_top_line_paragraph_under_east_asian_defaults()
 {
    let base = Profile::base();
    let half = base.with_variant(TopLinePunct::HalfBefore).quirks();
    let ignored = base.with_variant(TopLinePunct::Ignored).quirks();
    for default in [
        EastAsianDefault::ThemeSlot,
        EastAsianDefault::LiteralEastAsian,
        EastAsianDefault::LiteralNonEastAsianCharset,
    ] {
        assert_eq!(
            line_start_mark(&half, true, false, default),
            LineStartMark::GivesHalf
        );
        assert_eq!(
            line_start_mark(&half, false, false, default),
            LineStartMark::KeepsHalf
        );
        assert_eq!(
            line_start_mark(&half, true, true, default),
            LineStartMark::KeepsHalf
        );
        assert_eq!(
            line_start_mark(&ignored, true, false, default),
            LineStartMark::KeepsHalf
        );
    }
    assert_eq!(
        line_start_mark(&half, true, false, EastAsianDefault::None),
        LineStartMark::KeepsHalf
    );
}

#[test]
fn marks_shrink_without_the_east_asian_layout_option_only_under_the_spacing_control_alone() {
    use crate::styles::Punctuation::{Compressed, Kept};
    let base = Profile::base();
    let alone = base
        .with_variant(MarkShrinkSwitch::SpacingControlAlone)
        .quirks();
    let with_option = base
        .with_variant(MarkShrinkSwitch::WithEastAsianLayout)
        .quirks();
    // `compressPunctuation` without `w:useFELayout`, then with it, then `doNotCompress`.
    assert!(shrinks_marks(&alone, Kept, Compressed));
    assert!(!shrinks_marks(&with_option, Kept, Compressed));
    for quirks in [&alone, &with_option] {
        assert!(shrinks_marks(quirks, Compressed, Compressed));
        assert!(!shrinks_marks(quirks, Kept, Kept));
    }
}

#[test]
fn an_unused_east_asian_default_justifies_as_western_text_only_under_in_document() {
    let base = Profile::base();
    let in_document = base.with_variant(EastAsianDefaultUse::InDocument).quirks();
    let always = base.with_variant(EastAsianDefaultUse::Always).quirks();
    for literal in [
        EastAsianDefault::LiteralEastAsian,
        EastAsianDefault::LiteralNonEastAsianCharset,
    ] {
        assert!(!justifies_east_asian(&in_document, literal, false));
        assert!(justifies_east_asian(&in_document, literal, true));
        assert!(justifies_east_asian(&always, literal, false));
    }
    for quirks in [&in_document, &always] {
        assert!(justifies_east_asian(
            quirks,
            EastAsianDefault::ThemeSlot,
            false
        ));
        assert!(!justifies_east_asian(quirks, EastAsianDefault::None, true));
    }
}

/// The answers of `unnamed_east_asian_breaks` under `variant`, for each mode from the oldest,
/// then without and with an East Asian font of the document defaults, then without and with
/// `w:useFELayout`.
fn unnamed_breaks_of(variant: UnnamedEastAsianBreaks) -> Vec<UnnamedBreaks> {
    let quirks = Profile::base().with_variant(variant).quirks();
    let mut answers = Vec::new();
    for default in [false, true] {
        for layout in [UnnamedLeastWidth::Whole, UnnamedLeastWidth::Breaks] {
            answers.push(unnamed_east_asian_breaks(&quirks, default, layout));
        }
    }
    answers
}

#[test]
fn unnamed_east_asian_text_stays_whole_under_whole() {
    assert_eq!(
        unnamed_breaks_of(UnnamedEastAsianBreaks::Whole),
        vec![UnnamedBreaks::Nowhere; 4]
    );
}

#[test]
fn unnamed_east_asian_text_breaks_by_document_defaults_and_east_asian_layout() {
    use UnnamedBreaks::{Everywhere, LeastWidth, Nowhere};
    // An East Asian font of the document's run defaults makes the text break everywhere, and
    // `w:useFELayout` alone in the least width only.
    assert_eq!(
        unnamed_breaks_of(UnnamedEastAsianBreaks::ByDefaults),
        vec![Nowhere, LeastWidth, Everywhere, Everywhere]
    );
}

#[test]
fn shrinks_the_marks_of_every_line_before_mode_15_only_under_every_line() {
    let base = Profile::base();
    let every = base.with_variant(MarkShrinkBefore15::EveryLine).quirks();
    let justified = base
        .with_variant(MarkShrinkBefore15::JustifiedLines)
        .quirks();
    let rules = |mode| ModeRules::of(mode);
    assert!(shrinks_marks_of_every_line(
        &every,
        rules(CompatibilityMode::Mode14)
    ));
    assert!(shrinks_marks_of_every_line(
        &every,
        rules(CompatibilityMode::Below14)
    ));
    // From mode 15 only a justified line shrinks its marks, on every target.
    assert!(!shrinks_marks_of_every_line(
        &every,
        rules(CompatibilityMode::Mode15)
    ));
    assert!(!shrinks_marks_of_every_line(
        &justified,
        rules(CompatibilityMode::Mode14)
    ));
}

#[test]
fn automatic_spaces_shrink_without_the_marks_from_mode_15_only_under_any_spacing_control() {
    let base = Profile::base();
    let any = base
        .with_variant(AutoSpaceShrink::AnySpacingControl)
        .with_variant(MarkShrinkBefore15::EveryLine)
        .quirks();
    let with_marks = base.with_variant(AutoSpaceShrink::WithMarks).quirks();
    let rules = |mode| ModeRules::of(mode);
    assert!(shrinks_auto_space_alone(
        &any,
        rules(CompatibilityMode::Mode15)
    ));
    // Before mode 15 the lines of every alignment shrink their marks, and nothing shrinks
    // without them.
    assert!(!shrinks_auto_space_alone(
        &any,
        rules(CompatibilityMode::Mode14)
    ));
    for mode in [CompatibilityMode::Mode14, CompatibilityMode::Mode15] {
        assert!(!shrinks_auto_space_alone(&with_marks, rules(mode)));
    }
}

#[test]
fn run_marks_follow_the_steps_only_under_steps_on_a_line_without_right_to_left_text() {
    let base = Profile::base();
    let steps = base.with_variant(RunLineSpan::Steps).quirks();
    let advances = base.with_variant(RunLineSpan::Advances).quirks();
    assert!(run_marks_follow_steps(&steps, false));
    assert!(!run_marks_follow_steps(&steps, true));
    assert!(!run_marks_follow_steps(&advances, false));
    assert!(!run_marks_follow_steps(&advances, true));
}

#[test]
fn a_mark_that_starts_a_line_counts_one_quarter_only_under_half_before_from_mode_15() {
    use super::split_start;
    use crate::lines::SplitStart;
    let base = Profile::base();
    for (share, mode, start) in [
        (
            StartMarkShare::HalfBefore,
            CompatibilityMode::Mode15,
            SplitStart::RightQuarter,
        ),
        (
            StartMarkShare::HalfBefore,
            CompatibilityMode::Mode14,
            SplitStart::Whole,
        ),
        (
            StartMarkShare::AllAfter,
            CompatibilityMode::Mode15,
            SplitStart::Whole,
        ),
    ] {
        let quirks = base.with_variant(share).quirks();
        assert_eq!(split_start(&quirks, ModeRules::of(mode)), start);
    }
}

#[test]
fn a_mark_that_starts_a_line_gives_up_half_its_share_before_it_only_before_mode_15() {
    use crate::layout::line::shift::StartShare;
    let base = Profile::base();
    let half = base.with_variant(StartMarkShare::HalfBefore).quirks();
    let all = base.with_variant(StartMarkShare::AllAfter).quirks();
    let rules = ModeRules::of;
    for mode in [CompatibilityMode::Below14, CompatibilityMode::Mode14] {
        assert_eq!(start_mark_share(&half, rules(mode)), StartShare::HalfBefore);
        assert_eq!(start_mark_share(&all, rules(mode)), StartShare::AllAfter);
    }
    assert_eq!(
        start_mark_share(&half, rules(CompatibilityMode::Mode15)),
        StartShare::RightQuarter
    );
    assert_eq!(
        start_mark_share(&all, rules(CompatibilityMode::Mode15)),
        StartShare::AllAfter
    );
}

/// A clustered column chart of one series of the value 2,000,000, whose value axis writes the
/// display units `units`.
fn chart_with_units(units: Option<DisplayUnits>) -> Columns {
    let series = Series {
        fill: SeriesFill::Color(f_office_drawingml::color::DrawColor::rgb(Rgb::BLACK)),
        values: vec![Decimal::parse("2000000")],
        name: None,
        labels: SeriesLabels::Hidden,
    };
    let group = ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let mut chart = Columns::plain(vec![series], 1, group, None);
    chart.display_units = units;
    chart
}

#[test]
fn shows_a_chart_in_its_display_units_only_where_the_target_divides_them() {
    let base = Profile::base();
    let divided = base.with_variant(ChartDisplayUnits::Divided).quirks();
    let unknown = base.with_variant(ChartDisplayUnits::Unknown).quirks();
    let millions = Some(DisplayUnits {
        unit: Decimal::parse("1E6").unwrap(),
        label: false,
    });
    let chart = chart_with_units(millions);
    let ChartUnits::Divided(shown) = chart_units(&divided, &chart) else {
        panic!("the chart is not divided");
    };
    assert_eq!(shown.series[0].values, [Decimal::parse("2")]);
    assert_eq!(chart_units(&unknown, &chart), ChartUnits::LeftOut);
    let plain = chart_with_units(None);
    assert_eq!(chart_units(&divided, &plain), ChartUnits::Whole);
    assert_eq!(chart_units(&unknown, &plain), ChartUnits::Whole);
}

/// A unit label in the theme's minor face at 10 pt, bold, that stands at the top of the axis.
fn unit_label() -> Box<crate::chart::AxisTitle> {
    Box::new(crate::chart::AxisTitle {
        size: half_points(20),
        text: crate::chart::TitleText {
            kern: 0,
            lines: vec!["Millions".to_owned()],
            font: crate::props::FontRef::MinorLatin,
            complex: crate::chart::ComplexText::default(),
            bold: true,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines: None,
        },
        corner: None,
        turn: None,
        along: crate::chart::TitleAlong::BelowTop,
        overlay: false,
    })
}

#[test]
fn draws_the_unit_label_as_the_value_axis_title_only_where_the_target_draws_it() {
    use crate::chart::AxisTitles;
    let base = Profile::base();
    let top = base.with_variant(ChartUnitLabel::TopOfAxis).quirks();
    let unknown = base.with_variant(ChartUnitLabel::Unknown).quirks();
    let mut chart = chart_with_units(Some(DisplayUnits {
        unit: Decimal::parse("1E6").unwrap(),
        label: true,
    }));
    chart.unit_label = Some(unit_label());
    let mut left_out = chart.clone();
    let mut drawn = chart.clone();
    let mut titled = chart.clone();
    titled.axis_titles = AxisTitles::Drawn {
        value: Some(unit_label()),
        category: None,
    };
    let mut other = chart.clone();
    other.unit_label = None;
    let mut plain = chart_with_units(None);
    assert_eq!(
        (
            chart_unit_label(&unknown, &mut left_out),
            left_out.draw_unit_labels,
            chart_unit_label(&top, &mut drawn),
            drawn.draw_unit_labels,
            chart_unit_label(&top, &mut titled),
            titled.draw_unit_labels,
            chart_unit_label(&top, &mut other),
            other.draw_unit_labels,
            chart_unit_label(&unknown, &mut plain),
            plain.draw_unit_labels,
        ),
        (
            false, false, true, true, true, true, false, false, true, false
        )
    );
    assert_eq!(drawn.unit_label, Some(unit_label()));
}

#[test]
fn shifts_vml_metafiles_by_half_a_dot_only_under_natural_scale() {
    let base = Profile::base();
    let natural = base.with_variant(VmlPictureRoom::NaturalScale).quirks();
    let as_written = base.with_variant(VmlPictureRoom::AsWritten).quirks();
    let half_dot = Device::per_inch(600).unwrap().dots(1).div_toward_zero(2);
    assert_eq!(half_dot, Length::from_units(1_524));
    assert_eq!(vml_metafile_shift(&natural, half_dot), half_dot);
    assert_eq!(vml_metafile_shift(&as_written, half_dot), Length::ZERO);
}

#[test]
fn plays_plain_drawingml_emf_with_inclusive_span_and_others_on_whole_pixels_only_under_rule() {
    let record = |kind: u32, words: &[i32]| {
        let size = u32::try_from(8 + words.len() * 4).unwrap();
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        for w in words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    };
    let mut emf = record(
        1,
        &[
            0,
            0,
            99,
            99,
            0,
            0,
            1000,
            1000,
            0x464D_4520,
            0x10000,
            0,
            0,
            0,
            0,
            0,
            0,
            100,
            100,
            10,
            10,
        ],
    );
    emf.extend(record(39, &[1, 0, 0, 0])); // EMR_CREATEBRUSHINDIRECT
    emf.extend(record(37, &[1])); // EMR_SELECTOBJECT
    emf.extend(record(37, &[0x8000_0008u32.cast_signed()])); // NULL_PEN
    emf.extend(record(43, &[50, 50, 100, 100])); // EMR_RECTANGLE
    emf.extend(record(14, &[0, 0, 0])); // EMR_EOF

    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(100).unwrap(),
        height: Length::from_points(100).unwrap(),
    };
    let base = Profile::base();
    let span_frame = base.with_variant(EmfFrameSpan::Frame).quirks();
    let span_inc = base
        .with_variant(EmfFrameSpan::InclusivePlainDrawingMl)
        .quirks();

    let drawn_frame = play_emf(&span_frame, false, &emf, frame).unwrap().value;
    let drawn_drawingml = play_emf(&span_inc, false, &emf, frame).unwrap().value;
    let drawn_vml = play_emf(&span_inc, true, &emf, frame).unwrap().value;
    // A frame of whole pixels: a VML picture keeps the span alone.
    assert_eq!(drawn_vml, drawn_frame);
    assert_ne!(drawn_drawingml, drawn_frame);
    // The frame's right side (bytes 32 to 36 of the header) at 1,005 hundredths of a
    // millimeter: a span of 100.5 pixels, which a VML picture puts on 101 pixels of a box of
    // 101.5 under the rule.
    let mut fraction = emf;
    fraction[32..36].copy_from_slice(&1005_i32.to_le_bytes());
    let fraction_frame = play_emf(&span_frame, true, &fraction, frame).unwrap().value;
    let fraction_vml = play_emf(&span_inc, true, &fraction, frame).unwrap().value;
    assert_ne!(fraction_vml, fraction_frame);
}

#[test]
fn cuts_a_share_of_an_area_toward_zero_to_whole_tenths_only_where_the_target_does() {
    let base = Profile::base();
    let tenths = base.with_variant(AreaShare::WholeTenths).quirks();
    assert_eq!(area_share(&tenths, 12_628), 12_600);
    assert_eq!(area_share(&tenths, -10_257), -10_200);
    assert_eq!(area_share(&tenths, 45_500), 45_500);
    let written = base.with_variant(AreaShare::AsWritten).quirks();
    assert_eq!(area_share(&written, 12_628), 12_628);
    assert_eq!(area_share(&written, -10_257), -10_257);
}

#[test]
fn puts_a_size_from_a_share_on_the_nearest_whole_twip_only_where_the_target_does() {
    let twips = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_TWIP / 100);
    let base = Profile::base();
    let nearest = base.with_variant(ShareSize::NearestTwip).quirks();
    assert_eq!(share_size(&nearest, twips(130_968)), twips(131_000));
    assert_eq!(share_size(&nearest, twips(128_520)), twips(128_500));
    let exact = base.with_variant(ShareSize::Exact).quirks();
    assert_eq!(share_size(&exact, twips(130_968)), twips(130_968));
}

#[test]
fn rounds_each_inset_of_a_text_box_with_its_part_of_the_outline_where_the_target_does() {
    let emus = |emus: i64| Length::from_units(2 * emus);
    // The half of an outline of `emus` EMU.
    let half = Length::from_units;
    let twips = |twips: i64| Length::from_units(twips * Length::UNITS_PER_TWIP);
    let base = Profile::base();
    let nearest = base.with_variant(BoxTextTop::NearestTwipTop).quirks();
    // An inset of 100,000 EMU, 157.48 twips, with the half of an outline of 0.25 pt, 2.5 twips,
    // starts the text 160 twips below the box's top, and with the half of 0.5 pt 162 twips. The
    // default inset of 72 twips with the half of 0.75 pt, 7.5 twips, takes the half down.
    assert_eq!(
        box_top_inset(&nearest, emus(100_000), half(3_175)),
        twips(160)
    );
    assert_eq!(
        box_top_inset(&nearest, emus(100_000), half(6_350)),
        twips(162)
    );
    assert_eq!(
        box_top_inset(&nearest, emus(45_720), half(9_525)),
        twips(79)
    );
    let exact_top = base.with_variant(BoxTextTop::ExactTop).quirks();
    assert_eq!(
        box_top_inset(&exact_top, emus(100_000), half(3_175)),
        emus(100_000) + half(3_175)
    );
    // A line of 268.55 twips between the insets of 0.25 pt and 100,000 EMU fills a box of 589
    // twips; under insets of 0.5 pt and 100,000 EMU and a height of 0.1 in in the file, one of
    // 413 twips, its insets capped at 144 twips.
    let text = twips(268) + Length::from_units(698);
    let whole = base.with_variant(FittedBoxHeight::WholeTwips).quirks();
    let fitted = |top: Length, bottom: Length, declared: i64| {
        fitted_box_height(&whole, Length::ZERO, text, (top, bottom), emus(declared))
    };
    let bottom = emus(100_000) + half(3_175);
    assert_eq!(fitted(twips(160), bottom, 457_200), twips(589));
    let bottom = emus(100_000) + half(6_350);
    assert_eq!(fitted(twips(162), bottom, 91_440), twips(413));
    // Under the exact variant the box keeps its exact height.
    let exact = base.with_variant(FittedBoxHeight::Exact).quirks();
    let height = twips(588) + Length::from_units(25);
    assert_eq!(
        fitted_box_height(&exact, height, text, (twips(160), bottom), emus(457_200)),
        height
    );
}

#[test]
fn spreads_the_rounding_residual_of_percent_cells_from_the_first_column_where_the_target_does() {
    let base = Profile::base();
    let each = TableRules::of(&base.with_variant(PercentCellRounding::EachCell).quirks());
    let spread = TableRules::of(
        &base
            .with_variant(PercentCellRounding::SpreadFromFirst)
            .quirks(),
    );
    // 16 %, 16 % and 7 % of 10,221 twips: 1,635.36, 1,635.36 and 715.47, 3,986.19 in all.
    let sixteens = [800, 800, 350];
    assert_eq!(
        each.percent_twips(10_221, &sixteens, 5000),
        [1635, 1635, 715]
    );
    assert_eq!(
        spread.percent_twips(10_221, &sixteens, 5000),
        [1636, 1635, 715]
    );
    // Four quarters of 9,002 twips, 2,250.5 each: rounded alone they ask for two twips more.
    let quarters = [1250; 4];
    assert_eq!(each.percent_twips(9002, &quarters, 5000), [2251; 4]);
    assert_eq!(
        spread.percent_twips(9002, &quarters, 5000),
        [2250, 2250, 2251, 2251]
    );
    assert_eq!(spread.percent_twips(9004, &quarters, 5000), [2251; 4]);
    assert_eq!(spread.percent_twips(9004, &[], 5000), Vec::<i64>::new());
}

#[test]
fn takes_the_top_of_a_grid_line_from_the_sum_where_the_target_says_so() {
    // On a pitch of 360 twips, which binary fixed-point points hold exactly, a half goes down
    // the page by the pitch; with `FixedPointSum` the sum decides the top.
    let twips = |value| Length::from_twips(value).unwrap();
    let parts = (twips(240), twips(60));
    let ties = |variant| {
        let profile = Profile::base()
            .with_variant(GridSingleLine::PartsRounded)
            .with_variant(variant);
        let device = profile.device();
        grid_single_parts(&profile.quirks(), &device, parts, twips(360)).map(|(_, ties)| ties)
    };
    let down = crate::grid::Rounding::HalfUp;
    assert_eq!(ties(GridStepsTop::PitchTies), Some(GridTies::Pitch(down)));
    assert_eq!(
        ties(GridStepsTop::FixedPointSum),
        Some(GridTies::FixedPointSum(down))
    );
}

/// A WMF file with a placeable header of `size` logical units at `inch` units an inch, holding
/// `records`, each its function and its 16-bit words.
fn placeable_wmf(size: (i16, i16), inch: u16, records: &[(u16, Vec<i16>)]) -> Vec<u8> {
    placeable_wmf_at((0, 0), size, inch, records)
}

/// A WMF file whose placeable header's bounding box starts at `origin` and is `size` logical
/// units at `inch` units an inch, holding `records`, each its function and its 16-bit words.
fn placeable_wmf_at(
    origin: (i16, i16),
    size: (i16, i16),
    inch: u16,
    records: &[(u16, Vec<i16>)],
) -> Vec<u8> {
    let mut body = Vec::new();
    for (function, words) in records {
        body.extend_from_slice(&u32::try_from(3 + words.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&function.to_le_bytes());
        for word in words {
            body.extend_from_slice(&word.to_le_bytes());
        }
    }
    // META_EOF.
    body.extend_from_slice(&3_u32.to_le_bytes());
    body.extend_from_slice(&0_u16.to_le_bytes());
    let mut file = Vec::new();
    file.extend_from_slice(&0x9AC6_CDD7_u32.to_le_bytes());
    file.extend_from_slice(&0_u16.to_le_bytes());
    for side in [origin.0, origin.1, origin.0 + size.0, origin.1 + size.1] {
        file.extend_from_slice(&side.to_le_bytes());
    }
    file.extend_from_slice(&inch.to_le_bytes());
    file.extend_from_slice(&[0; 6]);
    // META_HEADER: a file in memory, 9 words of header, version 0x0300, then its size in words,
    // no objects, no largest record and no parameters.
    for word in [1_u16, 9, 0x0300] {
        file.extend_from_slice(&word.to_le_bytes());
    }
    file.extend_from_slice(&u32::try_from(9 + body.len() / 2).unwrap().to_le_bytes());
    file.extend_from_slice(&[0; 8]);
    file.extend(body);
    file
}

/// `META_STRETCHDIB` of a bitmap of one blue pixel over `left`, `top`, `width` and `height`.
fn stretch_dib(left: i16, top: i16, width: i16, height: i16) -> (u16, Vec<i16>) {
    let mut dib = Vec::new();
    for value in [40_i32, 1, 1] {
        dib.extend_from_slice(&value.to_le_bytes());
    }
    dib.extend_from_slice(&1_u16.to_le_bytes());
    dib.extend_from_slice(&24_u16.to_le_bytes());
    dib.extend_from_slice(&[0; 24]);
    dib.extend_from_slice(&[200, 90, 30, 0]);
    let mut words = vec![0x0020, 0x00CC, 0, 1, 1, 0, 0, height, width, top, left];
    words.extend(
        dib.as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair)),
    );
    (0x0F43, words)
}

#[test]
fn fills_the_window_over_the_held_size_in_whole_pixels() {
    // A screen of 2,560 by 1,600 pixels over 344 by 215 mm, whose pixel is 0.380906 pt.
    let whole = |values: [u32; 2]| values.map(|value| std::num::NonZeroU32::new(value).unwrap());
    let screen = crate::configuration::ScreenPixels::of(crate::configuration::Screen {
        pixels: Some(whole([2_560, 1_600])),
        millimeters: Some(whole([344, 215])),
    })
    .unwrap();
    // 1,000 by 800 units at 1,440 an inch: 1,763 by 1,411 hundredths of a millimeter, rounded
    // down, which are 131.200 by 105.004 pixels of 0.134375 mm; the window fills 131 by 105 of
    // them, which are 131.80 by 106.00 of the form's 132 by 106 whole pixels.
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    // The share is 131 over 131.200 (1,763 * 2,560 / 34,400) across and 105 over 105.004
    // (1,411 * 1,600 / 21,500) down, on a grid of 131 by 105 pixels from the screen's pixel 0.
    assert_eq!(
        screen_form_share(screen, &file),
        f_office_emf::WindowShare::new(
            (131 * 34_400, 1_763 * 2_560),
            (105 * 21_500, 1_411 * 1_600)
        )
        .map(|share| super::WmfPlacement {
            share: Some((share, f_office_emf::ScreenGrid::new((131, 105), (0, 0), 16))),
            skip_wmfc: false,
            vml_bbox_px: Some((132, 106)),
        })
    );
    // 100 by 80 units at 96 an inch: 2,645 by 2,116 hundredths of a millimeter, rounded down,
    // which are 196.837 by 157.470 pixels; the window fills the nearest whole pixels, 197 across,
    // rounded up, by 157 down, rounded down.
    let bitmap = placeable_wmf((100, 80), 96, &[stretch_dib(0, 0, 100, 80)]);
    assert_eq!(
        screen_form_share(screen, &bitmap).and_then(|p| p.share.map(|(share, _)| share)),
        f_office_emf::WindowShare::new(
            (197 * 34_400, 2_645 * 2_560),
            (157 * 21_500, 2_116 * 1_600)
        )
    );
    assert_eq!(screen_form_share(screen, &file[22..]), None);
}

#[test]
fn starts_a_drawingml_picture_window_at_its_origin_on_whole_pixels() {
    // A screen of 2,560 by 1,600 pixels over 344 by 215 mm, whose pixel is 0.380906 pt.
    let whole = |values: [u32; 2]| values.map(|value| std::num::NonZeroU32::new(value).unwrap());
    let screen = crate::configuration::ScreenPixels::of(crate::configuration::Screen {
        pixels: Some(whole([2_560, 1_600])),
        millimeters: Some(whole([344, 215])),
    })
    .unwrap();
    // A bounding box of 47 by 65 units at 72 an inch from 238 and 539: its own size is 123.390
    // (30,561,280 over 247,680) by 170.646 (26,416,000 over 154,800) pixels, whose window fills
    // 123 by 171. Its origin is 624.827 and 1,415.049 pixels, 625 and 1,415 whole, and 8,396
    // and 19,015 hundredths of a millimeter held, 624.819 and 1,415.070 pixels: the window
    // starts 6,240 over 34,400 pixels right of the box's corner and 1,500 over 21,500 above it,
    // on a grid of 123 by 171 pixels from the screen's pixels 625 and 1,415.
    let file = placeable_wmf_at((238, 539), (47, 65), 72, &[]);
    assert_eq!(
        own_size_share(screen, &file),
        f_office_emf::WindowShare::new((123 * 247_680, 30_561_280), (171 * 154_800, 26_416_000))
            .and_then(|share| share.starting_at(
                (6_240 * 247_680, 34_400 * 30_561_280),
                (-1_500 * 154_800, 21_500 * 26_416_000)
            ))
            .map(|share| (
                share,
                f_office_emf::ScreenGrid::new((123, 171), (625, 1_415), 16)
            ))
    );
    // 333 units at 72 an inch are 11,747.5 hundredths of a millimeter, held as 11,747, a half
    // down: 874.195 pixels, from the whole 874 of the exact 874.233. -250 units are -8,819
    // hundredths, -656.298 pixels, from the whole -656 of the exact -656.331.
    let tie = placeable_wmf_at((333, -250), (144, 72), 72, &[]);
    assert_eq!(
        own_size_share(screen, &tie),
        f_office_emf::WindowShare::new((378 * 247_680, 93_634_560), (189 * 154_800, 29_260_800))
            .and_then(|share| share.starting_at(
                (-6_720 * 247_680, 34_400 * 93_634_560),
                (6_400 * 154_800, 21_500 * 29_260_800)
            ))
            .map(|share| (
                share,
                f_office_emf::ScreenGrid::new((378, 189), (874, -656), 16)
            ))
    );
}

#[test]
fn starts_the_window_of_a_file_with_a_palette_at_the_box_corner() {
    let whole = |values: [u32; 2]| values.map(|value| std::num::NonZeroU32::new(value).unwrap());
    let screen = crate::configuration::ScreenPixels::of(crate::configuration::Screen {
        pixels: Some(whole([2_560, 1_600])),
        millimeters: Some(whole([344, 215])),
    })
    .unwrap();
    // The file of the test above, with a palette of one color (`META_CREATEPALETTE`: version
    // 0x0300, one entry) before its end: the window keeps its span and starts at the corner,
    // and its grid at the screen's pixel 0.
    let palette = (0x00F7, vec![0x0300, 1, 0, 0]);
    let file = placeable_wmf_at((238, 539), (47, 65), 72, &[palette]);
    assert!(f_office_emf::creates_palette(&file));
    assert_eq!(
        own_size_share(screen, &file),
        f_office_emf::WindowShare::new((123 * 247_680, 30_561_280), (171 * 154_800, 26_416_000))
            .map(|share| (share, f_office_emf::ScreenGrid::new((123, 171), (0, 0), 16)))
    );
}

/// `META_RECTANGLE` over the window of 1,000 by 800 units.
fn rectangle_of_window() -> (u16, Vec<i16>) {
    (0x041B, vec![800, 1_000, 0, 0])
}

/// For each target whose profile has a screen, what `play_wmf` draws of `file` in a frame of 50
/// by 40 pt under `WmfForm::ScreenForm` and under `WmfForm::WholeBox`, for a VML picture when
/// `from_vml` is set and for a DrawingML picture otherwise.
fn drawn_on_screens(
    from_vml: bool,
    file: &[u8],
) -> Vec<(Vec<f_office_emf::Drawing>, Vec<f_office_emf::Drawing>)> {
    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(50).unwrap(),
        height: Length::from_points(40).unwrap(),
    };
    crate::profile::testing::Machine::all()
        .filter_map(|target| {
            let profile = target.profile().unwrap();
            let own = profile.screen()?;
            let drawn = |quirks| {
                play_wmf(&quirks, Some(own), (from_vml, false), file, frame)
                    .unwrap()
                    .value
            };
            Some((
                drawn(profile.with_variant(WmfForm::ScreenForm).quirks()),
                drawn(profile.with_variant(WmfForm::WholeBox).quirks()),
            ))
        })
        .collect()
}

#[test]
fn plays_a_vml_picture_window_over_its_share_only_where_the_target_draws_on_a_screen() {
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    let drawn = drawn_on_screens(true, &file);
    // A target that draws on the screen needs one: each target whose profile has one.
    assert!(!drawn.is_empty(), "no target draws on a screen");
    for (form, whole) in drawn {
        assert_ne!(form, whole);
    }
    // One bitmap over the whole window fills the frame; one that reaches past it does not, nor
    // one after a fill.
    let over = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_000, 800)]);
    for (form, whole) in drawn_on_screens(true, &over) {
        assert_eq!(form, whole);
    }
    let past = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_013, 800)]);
    let filled = placeable_wmf(
        (1_000, 800),
        1_440,
        &[rectangle_of_window(), stretch_dib(0, 0, 1_000, 800)],
    );
    for (form, whole) in drawn_on_screens(true, &past)
        .into_iter()
        .chain(drawn_on_screens(true, &filled))
    {
        assert_ne!(form, whole);
    }
}

#[test]
fn plays_a_drawingml_picture_window_over_its_own_share_where_the_target_draws_on_a_screen() {
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    let drawingml = drawn_on_screens(false, &file);
    assert!(!drawingml.is_empty(), "no target draws on a screen");
    // A DrawingML picture's file fills its own share, not the share of a VML picture.
    for ((form, whole), (vml_form, _)) in drawingml.iter().zip(drawn_on_screens(true, &file)) {
        assert_ne!(form, whole);
        assert_ne!(*form, vml_form);
    }
    // One bitmap over the whole window of a DrawingML picture keeps its share.
    let over = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_000, 800)]);
    for (form, whole) in drawn_on_screens(false, &over) {
        assert_ne!(form, whole);
    }
}

#[test]
fn plays_a_vml_color_effect_wmf_over_its_logical_window_plus_one_unit() {
    let (profile, own) = crate::profile::testing::Machine::all()
        .find_map(|target| {
            let profile = target.profile().ok()?;
            let own = profile.screen()?;
            Some((profile, own))
        })
        .expect("a target with a screen");
    let quirks = profile.with_variant(WmfForm::ScreenForm).quirks();
    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(91).unwrap(),
        height: Length::from_points(67).unwrap(),
    };
    // Multi-record WMF (rectangle + DIB) with a color effect scales uniformly by (w+1)/w, (h+1)/h.
    let multi = placeable_wmf(
        (91, 67),
        85,
        &[rectangle_of_window(), stretch_dib(0, 0, 91, 67)],
    );
    let plain = play_wmf(&quirks, Some(own), (true, false), &multi, frame)
        .unwrap()
        .value;
    let colored = play_wmf(&quirks, Some(own), (true, true), &multi, frame)
        .unwrap()
        .value;
    assert_ne!(colored, plain);
    let image = colored
        .iter()
        .find_map(|item| match item {
            f_office_emf::Drawing::Item(f_office_paint::Item::Image(image)) => Some(image),
            _ => None,
        })
        .expect("expected image item");
    assert_eq!(image.width, Length::from_points(92).unwrap());
    assert_eq!(image.height, Length::from_points(68).unwrap());

    // Single bitmap covering the whole window still fills the exact frame without +1 expansion.
    let single = placeable_wmf((91, 67), 85, &[stretch_dib(0, 0, 91, 67)]);
    let single_colored = play_wmf(&quirks, Some(own), (true, true), &single, frame)
        .unwrap()
        .value;
    let single_whole = play_wmf(
        &profile.with_variant(WmfForm::WholeBox).quirks(),
        Some(own),
        (true, true),
        &single,
        frame,
    )
    .unwrap()
    .value;
    assert_eq!(single_colored, single_whole);
}

#[test]
fn detects_single_bitmap_wmf_within_one_logical_unit_of_window() {
    let (profile, own) = crate::profile::testing::Machine::all()
        .find_map(|target| {
            let profile = target.profile().ok()?;
            let own = profile.screen()?;
            Some((profile, own))
        })
        .expect("a target with a screen");
    let quirks = profile.with_variant(WmfForm::ScreenForm).quirks();
    let frame = f_office_emf::Frame {
        x: Length::from_points(72).unwrap(),
        y: Length::from_points(72).unwrap(),
        width: Length::from_points(95).unwrap(),
        height: Length::from_points(67).unwrap(),
    };
    let check = |colored: bool, records: &[(u16, Vec<i16>)]| {
        let wmf = placeable_wmf((140, 100), 144, records);
        super::play_wmf_checked(&quirks, Some(own), (true, colored), &wmf, frame).expect("played")
    };
    // Exact, -1, +1, and dx=1 all draw as a direct image covering the exact frame.
    for rect in [
        (0, 0, 140, 100),
        (0, 0, 139, 99),
        (0, 0, 141, 100),
        (0, 0, 140, 101),
        (1, 0, 139, 100),
    ] {
        let (played, direct) = check(false, &[stretch_dib(rect.0, rect.1, rect.2, rect.3)]);
        assert!(direct, "expected direct image for {rect:?}");
        let [f_office_emf::Drawing::Item(f_office_paint::Item::Image(image))] =
            played.value.as_slice()
        else {
            panic!("expected single image for {rect:?}");
        };
        assert_eq!(
            (image.x, image.y, image.width, image.height),
            (frame.x, frame.y, frame.width, frame.height)
        );
    }
    // Color-effect single bitmap within 1 logical unit also takes the direct image path.
    assert!(check(true, &[stretch_dib(0, 0, 140, 100)]).1);
    // Any edge off by 2+ logical units, or an extra drawing record, stays a form.
    for records in [
        vec![stretch_dib(0, 0, 142, 100)],
        vec![stretch_dib(0, 0, 138, 100)],
        vec![stretch_dib(2, 0, 138, 100)],
        vec![stretch_dib(0, 0, 140, 100), rectangle_of_window()],
    ] {
        assert!(!check(false, &records).1, "expected form for {records:?}");
    }
}

#[test]
fn snaps_vml_wmf_form_image_edges_to_sixteenths_of_plus_one_bbox_pixel() {
    let (profile, own) = crate::profile::testing::Machine::all()
        .find_map(|target| {
            let profile = target.profile().ok()?;
            let own = profile.screen()?;
            Some((profile, own))
        })
        .expect("a target with a screen");
    let quirks = profile
        .with_variant(WmfForm::ScreenForm)
        .with_variant(WmfShapeEdges::ScreenSteps)
        .quirks();
    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(110).unwrap(),
        height: Length::from_points(81).unwrap(),
    };
    // 596x434 @ 400 dpi with overflowing DIB (600x434): held P=(282, 205), Form /BBox=(283, 206).
    // 206 * (205 / 205.023) = 205.977 -> rounds to 206.000/206 = exact frame.height (81.0000 pt),
    // rather than 80.9908 pt.
    let wmf = placeable_wmf((596, 434), 400, &[stretch_dib(0, 0, 600, 434)]);
    let (played, direct) =
        super::play_wmf_checked(&quirks, Some(own), (true, false), &wmf, frame).expect("played");
    assert!(!direct);
    let [f_office_emf::Drawing::Item(f_office_paint::Item::Image(image))] = played.value.as_slice()
    else {
        panic!("expected single image");
    };
    assert_eq!(image.height, frame.height);
}

/// For each target whose profile has a screen, what `play_wmf` draws of `file` in a frame of 50
/// by 40 pt under `WmfForm::ScreenForm`, with `WmfShapeEdges::ScreenSteps` and with
/// `WmfShapeEdges::Exact`, for a VML picture when `from_vml` is set and for a DrawingML picture
/// otherwise.
fn edges_on_screens(
    from_vml: bool,
    file: &[u8],
) -> Vec<(Vec<f_office_emf::Drawing>, Vec<f_office_emf::Drawing>)> {
    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(50).unwrap(),
        height: Length::from_points(40).unwrap(),
    };
    crate::profile::testing::Machine::all()
        .filter_map(|target| {
            let profile = target.profile().unwrap();
            let own = profile.screen()?;
            let form = profile.with_variant(WmfForm::ScreenForm);
            let drawn = |quirks| {
                play_wmf(&quirks, Some(own), (from_vml, false), file, frame)
                    .unwrap()
                    .value
            };
            Some((
                drawn(form.with_variant(WmfShapeEdges::ScreenSteps).quirks()),
                drawn(form.with_variant(WmfShapeEdges::Exact).quirks()),
            ))
        })
        .collect()
}

#[test]
fn puts_the_edges_of_a_wmf_box_on_the_screen_steps_by_its_variant() {
    // A box from 0 to 1,000 by 800 units at 1,440 an inch: its right and bottom edges move one
    // pixel in, in a VML and in a DrawingML picture.
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    for from_vml in [true, false] {
        let drawn = edges_on_screens(from_vml, &file);
        assert!(!drawn.is_empty(), "no target draws on a screen");
        for (steps, exact) in drawn {
            assert_ne!(steps, exact);
        }
    }
    // A bitmap is no box: it stays where it is.
    let over = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_000, 800)]);
    for from_vml in [true, false] {
        for (steps, exact) in edges_on_screens(from_vml, &over) {
            assert_eq!(steps, exact);
        }
    }
}

#[test]
fn lowered_picture_ascent_follows_its_variant() {
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let whole = profile
            .with_variant(LoweredPictureAscent::WholeDots)
            .quirks();
        let exact = profile.with_variant(LoweredPictureAscent::Exact).quirks();
        assert_eq!(lowered_picture_ascent(&whole, || 161), Some(161));
        assert_eq!(lowered_picture_ascent(&exact, || 161), None);
    }
}

#[test]
fn rounds_a_math_bar_by_its_variant_and_a_border_box_line_to_the_nearest_dot() {
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let sixty_fourths = profile.with_variant(MathBarDots::SixtyFourths).quirks();
        let nearest = profile.with_variant(MathBarDots::Nearest).quirks();
        for of in [VinculumOf::Radical, VinculumOf::Bar] {
            assert_eq!(
                vinculum_rounding(&sixty_fourths, of),
                LineRounding::SixtyFourths
            );
            assert_eq!(vinculum_rounding(&nearest, of), LineRounding::Nearest);
        }
        for quirks in [&sixty_fourths, &nearest] {
            assert_eq!(
                vinculum_rounding(quirks, VinculumOf::BorderBox),
                LineRounding::Nearest
            );
        }
    }
}

/// Red, and red at half its opacity mixed with white.
const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const PINK: Rgb = Rgb {
    r: 255,
    g: 128,
    b: 128,
};

#[test]
fn paints_a_translucent_color_mixed_with_white_or_as_itself_at_its_opacity() {
    let half = Opacity::clamped(50_000);
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let on_white = profile.with_variant(TranslucentPaint::OnWhite).quirks();
        let layered = profile.with_variant(TranslucentPaint::Layered).quirks();
        // Mixed with white, the color draws opaque.
        assert_eq!(
            translucent_paint(&on_white, (RED, half)),
            SolidPaint::opaque(PINK)
        );
        // Layered, the color stays with its opacity, and shows the mix over white.
        let laid = translucent_paint(&layered, (RED, half));
        assert_eq!(
            (laid.color, laid.opacity, laid.over_white()),
            (RED, half, PINK)
        );
        // An opaque color is the same under either variant.
        for quirks in [&on_white, &layered] {
            assert_eq!(
                translucent_paint(quirks, (RED, Opacity::FULL)),
                SolidPaint::opaque(RED)
            );
        }
    }
}

#[test]
fn lays_each_item_of_a_translucent_paint_in_a_layer_of_its_opacity_and_an_opaque_one_s_as_they_are()
{
    let half = Opacity::clamped(50_000);
    let square = Item::Rect(f_office_paint::Rect {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(Length::UNITS_PER_POINT),
        height: Length::from_units(Length::UNITS_PER_POINT),
        color: RED,
    });
    let laid = SolidPaint {
        color: RED,
        opacity: half,
    };
    // A group of the page's items, clipped by nothing, at the paint's opacity, for each item:
    // each item is one paint, whose parts that overlap another item do not join it.
    let layer = |item: Item| {
        Item::Group(Group {
            items: vec![item],
            clip: None,
            places: GroupPlaces::Page,
            opacity: half,
            mask: None,
        })
    };
    let two = vec![square.clone(), square.clone()];
    assert_eq!(
        laid.layered(two.clone()),
        vec![layer(square.clone()), layer(square.clone())]
    );
    assert_eq!(laid.layered_item(square.clone()), layer(square.clone()));
    assert_eq!(laid.layered(Vec::new()), Vec::<Item>::new());
    let opaque = SolidPaint::opaque(RED);
    assert_eq!(opaque.layered(two.clone()), two);
    assert_eq!(opaque.layered_item(square.clone()), square);
}

#[test]
fn moves_a_floating_table_off_an_earlier_one_where_the_target_does() {
    let base = Profile::base();
    let placed = base.with_variant(FloatingTableOverlap::AtPlace).quirks();
    let moved = base.with_variant(FloatingTableOverlap::Moved).quirks();
    assert!(!moves_overlapping_table(&placed));
    assert!(moves_overlapping_table(&moved));
}

#[test]
fn grows_an_exact_row_that_starts_a_page_where_the_target_does() {
    let base = Profile::base();
    let within = base.with_variant(ExactPageRowTop::WithinHeight).quirks();
    let added = base.with_variant(ExactPageRowTop::LineRoomAdded).quirks();
    assert!(!grows_exact_page_row(&within));
    assert!(grows_exact_page_row(&added));
}

#[test]
fn keeps_the_text_beside_a_floating_table_from_its_grid_line_or_from_its_outer_line_edge() {
    let twips = |twips: i64| Length::from_units(twips * Length::UNITS_PER_TWIP);
    let base = Profile::base();
    let grid = base.with_variant(FloatingTableWrap::GridLines).quirks();
    assert_eq!(floating_wrap_room(&grid, twips(8), twips(180)), twips(180));
    assert_eq!(
        floating_wrap_room(&grid, twips(8), Length::ZERO),
        Length::ZERO
    );
    let outer = base.with_variant(FloatingTableWrap::OuterEdges).quirks();
    // Half a line of 15 twips (7.5 twips) and a distance of 180 twips.
    let half = Length::from_units(15 * Length::UNITS_PER_TWIP / 2);
    assert_eq!(
        floating_wrap_room(&outer, half, twips(180)),
        half + twips(180)
    );
    // A distance below 10 twips counts as 10 twips, and one above it as itself.
    assert_eq!(
        floating_wrap_room(&outer, half, Length::ZERO),
        half + twips(10)
    );
    assert_eq!(floating_wrap_room(&outer, half, twips(8)), half + twips(10));
    assert_eq!(
        floating_wrap_room(&outer, Length::ZERO, twips(11)),
        twips(11)
    );
}

/// Whether a floating table at each of the offsets down -20, 0, 1, 119 and 120 twips, with a top
/// distance of 120 twips, wraps the lines before it, in the edge-aligned mode (`edge_mode`) or
/// before it.
fn upward_wraps(quirks: &crate::quirks::Quirks, edge_mode: bool) -> [bool; 5] {
    let twips = |twips: i64| Length::from_units(twips * Length::UNITS_PER_TWIP);
    [-20, 0, 1, 119, 120].map(|down| wraps_upward(quirks, twips(down), twips(120), edge_mode))
}

#[test]
fn wraps_the_lines_before_a_floating_table_only_below_zero_where_the_target_does() {
    let zero = Profile::base()
        .with_variant(FloatingTableUpward::BelowZero)
        .quirks();
    assert_eq!(
        upward_wraps(&zero, true),
        [true, false, false, false, false]
    );
    assert_eq!(
        upward_wraps(&zero, false),
        [true, false, false, false, false]
    );
}

#[test]
fn wraps_the_lines_before_a_floating_table_below_its_top_distance_where_the_target_does() {
    let top = Profile::base()
        .with_variant(FloatingTableUpward::BelowTopDistance)
        .quirks();
    // An offset of 0 wraps only in the edge-aligned mode.
    assert_eq!(upward_wraps(&top, true), [true, true, true, true, false]);
    assert_eq!(upward_wraps(&top, false), [true, false, true, true, false]);
    // Without a top distance, only an offset below 0 wraps.
    let below = Length::from_units(-20 * Length::UNITS_PER_TWIP);
    assert!(wraps_upward(&top, below, Length::ZERO, true));
    assert!(!wraps_upward(&top, Length::ZERO, Length::ZERO, true));
}

/// A length of `twips` twips.
fn twips(twips: i64) -> Length {
    Length::from_units(twips * Length::UNITS_PER_TWIP)
}

/// What a column asks for under `rows` after `cells` from the first row down, in twips.
fn column_ask_of(rows: TwipsAskRows, cells: &[AskedCell]) -> (Option<i64>, i64) {
    let rules = TableRules::of(&Profile::base().with_variant(rows).quirks());
    let ask = cells.iter().fold(ColumnAsk::default(), |ask, &cell| {
        rules.column_ask(ask, cell)
    });
    let in_twips = |length: Length| length.units() / Length::UNITS_PER_TWIP;
    (ask.twips.map(in_twips), in_twips(ask.widening))
}

#[test]
fn widens_a_column_in_twips_by_the_cells_that_ask_for_nothing_in_the_rows_that_the_target_counts() {
    let cells = [
        AskedCell::Nothing(twips(3_000)),
        AskedCell::Twips(twips(1_500)),
        AskedCell::Nothing(twips(2_400)),
        AskedCell::Twips(twips(1_000)),
        AskedCell::Nothing(twips(1_200)),
    ];
    assert_eq!(
        column_ask_of(TwipsAskRows::AnyRow, &cells),
        (Some(1_500), 3_000)
    );
    assert_eq!(
        column_ask_of(TwipsAskRows::BelowFirstTwips, &cells),
        (Some(1_500), 2_400)
    );
    let without_twips = [
        AskedCell::Nothing(twips(3_000)),
        AskedCell::Nothing(twips(2_400)),
    ];
    for rows in [TwipsAskRows::AnyRow, TwipsAskRows::BelowFirstTwips] {
        assert_eq!(column_ask_of(rows, &without_twips), (None, 3_000));
    }
}

#[test]
fn shares_widened_percent_twips_in_the_form_of_each_variant() {
    let widened = |variant: WidenedPercentTwips| {
        TableRules::of(&Profile::base().with_variant(variant).quirks()).widened_percent_twips()
    };
    for (variant, form) in [
        (WidenedPercentTwips::DownFromLast, TwipShares::DownFromLast),
        (
            WidenedPercentTwips::DownFromFirst,
            TwipShares::DownFromFirst,
        ),
        (
            WidenedPercentTwips::NearestFromFirst,
            TwipShares::NearestFromFirst,
        ),
        (
            WidenedPercentTwips::LargestRemainder,
            TwipShares::LargestRemainder,
        ),
        (
            WidenedPercentTwips::NearestEdgesLastDown,
            TwipShares::NearestEdgesLastDown,
        ),
        (
            WidenedPercentTwips::DownEdgesLastNearest,
            TwipShares::DownEdgesLastNearest,
        ),
        (
            WidenedPercentTwips::WholeFiftieths,
            TwipShares::WholeFiftieths,
        ),
        (
            WidenedPercentTwips::FiftiethsMadeUpFromFirst,
            TwipShares::FiftiethsMadeUpFromFirst,
        ),
    ] {
        assert_eq!(widened(variant), form);
    }
}

#[test]
fn shares_narrowed_percent_twips_in_the_form_of_each_variant() {
    let narrowed = |variant: NarrowedPercentTwips| {
        TableRules::of(&Profile::base().with_variant(variant).quirks()).narrowed_percent_twips()
    };
    for (variant, form) in [
        (
            NarrowedPercentTwips::LargestRemainder,
            TwipShares::LargestRemainder,
        ),
        (
            NarrowedPercentTwips::WholeFiftiethsSpareToAll,
            TwipShares::WholeFiftiethsSpareToAll,
        ),
    ] {
        assert_eq!(narrowed(variant), form);
    }
}

#[test]
fn counts_the_least_width_over_columns_in_percents_as_each_variant_says() {
    let least = |variant: PercentSpanLeast| {
        TableRules::of(&Profile::base().with_variant(variant).quirks()).percent_least()
    };
    assert_eq!(
        least(PercentSpanLeast::WhatTheyLack),
        PercentLeast::WhatTheyLack
    );
    assert_eq!(
        least(PercentSpanLeast::SharesPaidRightThenLeft),
        PercentLeast::RoundedSharesOrAfterTheFit
    );
}

#[test]
fn names_the_columns_that_pay_for_a_column_under_a_cell_across_percent_columns() {
    // The third of six columns.
    let payers = |variant: PercentSpanLeast| {
        TableRules::of(&Profile::base().with_variant(variant).quirks()).percent_span_payers(2, 6)
    };
    assert_eq!(payers(PercentSpanLeast::WhatTheyLack), None);
    assert_eq!(
        payers(PercentSpanLeast::SharesPaidRightThenLeft),
        Some(ShortfallPayers {
            in_order: 3..6,
            equally: 0..2
        })
    );
}
