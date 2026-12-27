//! The height of a line in whole 1/4096 pt and the dot of a place with a height rest.

use f_office_units::Length;

use super::{ExactPlace, REST_PARTS, REST_PER_PART, line_box, times_lines, whole_height};
use crate::grid::Device;
use crate::params::{HEIGHT_PARTS_PER_POINT, MAX_FONT_SIZE, MAX_LINE_MULTIPLE};

#[test]
fn gives_a_length_for_the_largest_multiple_of_the_tallest_single_line() {
    // The tallest single line that a face's metrics can give: three lines of 32,768 units on an
    // em of 16 units, 6,144 em, at the largest size that the reader takes.
    let em_points = MAX_FONT_SIZE / 2;
    let single_points = em_points * 6_144;
    let lines = MAX_LINE_MULTIPLE / 240;
    let single = single_points * HEIGHT_PARTS_PER_POINT;
    let exact = i128::from(single) * i128::from(lines) * i128::from(REST_PER_PART);
    let height = i64::try_from(exact / i128::from(REST_PARTS)).unwrap();
    assert_eq!(
        whole_height(single, 0, MAX_LINE_MULTIPLE),
        (Length::from_units(height), 0)
    );
    // Such a line lies beyond the lengths that the reader takes from a file.
    let single = Length::from_units(single_points * Length::UNITS_PER_POINT);
    assert!(single.units() > Length::FILE_LIMIT);
    assert_eq!(
        times_lines(single, MAX_LINE_MULTIPLE),
        Length::from_units(single.units() * lines)
    );
    assert_eq!(
        times_lines(single, -MAX_LINE_MULTIPLE),
        Length::from_units(-single.units() * lines)
    );
}

#[test]
fn gives_the_end_of_the_range_for_a_multiple_of_a_length_far_beyond_a_page() {
    let longest = Length::from_units(i64::MAX);
    assert_eq!(times_lines(longest, MAX_LINE_MULTIPLE), longest);
    assert_eq!(
        times_lines(longest, -MAX_LINE_MULTIPLE),
        Length::from_units(i64::MIN)
    );
}

#[test]
fn holds_a_height_rest_in_parts_that_make_a_4096th_of_a_point_exact() {
    // 1/4096 pt is 25,400 / 4,096 = 3,175 / 512 half-EMUs.
    assert_eq!((REST_PARTS, REST_PER_PART), (512, 3175));
    assert_eq!(
        Length::UNITS_PER_POINT * REST_PARTS,
        crate::params::HEIGHT_PARTS_PER_POINT * REST_PER_PART
    );
}

#[test]
fn rounds_the_height_to_a_whole_4096th_of_a_point_a_half_up_and_keeps_the_rest() {
    // A face whose line is 2,500 of 2,048 units per em at 10.5 pt: 52,500 parts of 1/4096 pt.
    let single = 2500 * 21;
    // Single spacing keeps the exact line: 325,561.52 half-EMUs.
    assert_eq!(
        whole_height(single, 0, 240),
        (Length::from_units(325_562), -244)
    );
    // At 259 240ths, 56,656.25 parts round down to 56,656: 351,333.59 half-EMUs.
    assert_eq!(
        whole_height(single, 0, 259),
        (Length::from_units(351_334), -208)
    );
    // At 262 240ths, 57,312.5 parts round up to 57,313: 355,407.76 half-EMUs.
    assert_eq!(
        whole_height(single, 0, 262),
        (Length::from_units(355_408), -121)
    );
}

#[test]
fn scales_the_single_line_without_the_part_that_comes_once() {
    // The single line of the face above at 10.5 pt, 52,500 parts, of which 4,000 come once: at
    // 276 240ths the other 48,500 give 55,775 parts, and the line is 59,775 parts, 370,675.05
    // half-EMUs.
    let single = 2500 * 21;
    assert_eq!(
        whole_height(single, 4000, 276),
        (Length::from_units(370_675), 25)
    );
    // In single spacing the part that comes once changes nothing.
    assert_eq!(
        whole_height(single, 4000, 240),
        whole_height(single, 0, 240)
    );
}

#[test]
fn gives_a_place_on_half_a_dot_the_dot_on_the_side_of_its_rest() {
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1).units();
    let half = Length::from_units(10 * dot + dot / 2);
    let at = |at, rest| ExactPlace { at, rest }.rested_dot(&device);
    assert_eq!(at(half, 1), Some(Length::from_units(11 * dot)));
    assert_eq!(at(half, -1), Some(Length::from_units(10 * dot)));
    // Without a rest, the rules of ties decide.
    assert_eq!(at(half, 0), None);
    // Off half a dot, the rest does not move the place past it.
    let past = half + Length::from_units(1);
    assert_eq!(
        at(past, -REST_PARTS / 2),
        Some(Length::from_units(11 * dot))
    );
}

#[test]
fn carries_a_rest_into_whole_half_emus() {
    let at = Length::from_units(1_000);
    let place = ExactPlace::carried(at, 3 * REST_PARTS / 2 + 1);
    assert_eq!(place.at, Length::from_units(1_002));
    assert_eq!(place.rest, -REST_PARTS / 2 + 1);
    assert_eq!(ExactPlace::carried(at, -REST_PARTS / 2).at, at);
}

#[test]
fn keeps_the_baseline_of_a_bordered_low_line_at_most_a_dot_below_its_smaller_part() {
    use super::{LineBox, Ties, low_room_baseline};
    use crate::layout::testing::plain_line_box;
    use crate::quirks::BorderRoomBaseline;

    let device =
        |variant: BorderRoomBaseline| Device::per_inch_with(600, |p| p.with_variant(variant));
    let (within, larger) = (
        device(BorderRoomBaseline::WithinOneDot),
        device(BorderRoomBaseline::Larger),
    );
    let dot = within.dots(1).units();
    // `dots` whole dots and `hundredths` of one.
    let at = |dots: i64, hundredths: i64| Length::from_units(dots * dot + hundredths * dot / 100);
    // A line of 0.9 lines whose text is 9 dots above its baseline and 3 below, with its
    // baseline `baseline` below its top, the part `below` under it, the bottom border's room
    // `after` and the frame's bottom `reach`.
    let size =
        |(baseline, below, after): (Length, Length, Length), reach: Option<Length>| LineBox {
            multiple: true,
            after,
            reach,
            ..plain_line_box((at(9, 0), at(3, 0)), baseline + below, baseline)
        };
    // The baseline's dot below dot 1,000, the box's rounded top, of the line below the space
    // `before`.
    let baseline = |device: &Device, before: Length, size: &LineBox| {
        let top = ExactPlace::carried(at(1_000, 0) + before, 0);
        let (at_dot, _) = low_room_baseline(device, (top, before), size, Ties::AwayFromTop)
            .expect("a line below single spacing with a bottom room");
        (at_dot - at(1_000, 0)).units() / dot
    };
    // Each part a little past half a dot: the ascent part, 11 and 9 dots, lies two dots below
    // the descent part, 34 dots of the box less 13 and 3.
    let past = (at(8, 55), at(2, 55), at(12, 55));
    assert_eq!(baseline(&larger, at(10, 55), &size(past, None)), 20);
    assert_eq!(baseline(&within, at(10, 55), &size(past, None)), 19);
    // Each part a little short of half a dot: the descent part, 34 dots of the box less 12 and
    // 2, lies two dots below the ascent part, 10 and 8 dots.
    let short = (at(8, 45), at(2, 45), at(12, 45));
    assert_eq!(baseline(&larger, at(10, 45), &size(short, None)), 20);
    assert_eq!(baseline(&within, at(10, 45), &size(short, None)), 19);
    // On a frame's last line whose box reaches 30.3 dots below it, the descent part takes the
    // box down to there, 52 dots less 30 and 3, one dot above the ascent part.
    let line_bottom = at(1_000, 0) + at(10, 55) + at(11, 10);
    let reach = Some(line_bottom + at(30, 30));
    assert_eq!(baseline(&within, at(10, 55), &size(past, reach)), 20);
    assert_eq!(baseline(&larger, at(10, 55), &size(past, reach)), 20);
    // A frame's bottom above the end of the bottom border's room leaves the box at that room.
    let above = Some(line_bottom + at(12, 0));
    assert_eq!(baseline(&within, at(10, 55), &size(past, above)), 19);
}

#[test]
fn holds_the_room_below_the_text_in_the_held_box_of_a_line_above_single_spacing() {
    use crate::props::LineSpacing;
    use crate::quirks::{HeldBoxRoom, MultipleBaseline};

    let device = |variant: HeldBoxRoom| {
        Device::per_inch_with(600, |p| {
            p.with_variant(MultipleBaseline::DescentAboveExtraOneDot)
                .with_variant(variant)
        })
    };
    let dot = device(HeldBoxRoom::Text).dots(1).units();
    let tenths = |n: i64| Length::from_units(dot * n / 10);
    // A line of 1.5 lines whose equation rises 84.5 dots above the text, with its ascent 100.3
    // dots and its descent 4.6 dots, adds 10.2 dots below its single line; the equation's parts
    // reach 25.5 dots below the descent.
    let (ascent, descent, rise, room) = (tenths(1003), tenths(46), tenths(845), tenths(255));
    let baseline = |variant| {
        let device = device(variant);
        let held = device.held_box_room(room);
        let parts = (ascent, descent, rise);
        line_box(
            &device,
            parts,
            LineSpacing::Auto(360),
            (Length::ZERO, false, held),
        )
        .1
    };
    // Without the room, the box of 115.1 dots rounds to 115, and its descent part, 115 less 10
    // less 5, is 100 dots, the rounded ascent.
    assert_eq!(baseline(HeldBoxRoom::Text), tenths(1000));
    // With it, the box of 140.6 dots rounds to 141, and its descent part, 141 less 10 less the
    // rounded 30.1, is 101 dots, one below the ascent part.
    assert_eq!(baseline(HeldBoxRoom::RoomBelow), tenths(1010));
}

#[test]
fn scales_the_room_below_the_text_on_a_line_below_single_spacing() {
    use crate::props::LineSpacing;
    use crate::quirks::HeldBoxRoom;

    let device = |variant: HeldBoxRoom| Device::per_inch_with(600, |p| p.with_variant(variant));
    let units = Length::from_units;
    // A line of 220/240 (11/12) lines whose equation rises 120 units above the text, with
    // text ascent 960, descent 240, and 480 units of room below the text.
    let (ascent, descent, rise, room) = (units(1080), units(240), units(120), units(480));
    let baseline = |variant, spacing| {
        let device = device(variant);
        let held = device.held_box_room(room);
        line_box(
            &device,
            (ascent, descent, rise),
            LineSpacing::Auto(spacing),
            (Length::ZERO, false, held),
        )
        .1
    };
    // Without HeldBoxRoom::RoomBelow, only the text ascent scales: 120 + 960 * 11/12 = 1000.
    assert_eq!(baseline(HeldBoxRoom::Text, 220), units(1000));
    // With it, room below the baseline scales too: 1000 + (480 - 480 * 11/12) = 1040.
    assert_eq!(baseline(HeldBoxRoom::RoomBelow, 220), units(1040));
    // At 180/240 (3/4), even when room (1200) exceeds text ascent (960), the formula does not
    // clamp: 120 + 960 * 3/4 + (1200 - 1200 * 3/4) = 1140.
    let big_room = units(1200);
    let device_below = device(HeldBoxRoom::RoomBelow);
    let held_big = device_below.held_box_room(big_room);
    assert_eq!(
        line_box(
            &device_below,
            (ascent, descent, rise),
            LineSpacing::Auto(180),
            (Length::ZERO, false, held_big),
        )
        .1,
        units(1140),
    );
}

#[test]
fn gives_a_moved_limit_of_a_grown_operator_the_rest_that_its_variant_says() {
    use crate::quirks::GrownLimitRest;

    let device = |variant: GrownLimitRest| Device::per_inch_with(600, |p| p.with_variant(variant));
    let dot = device(GrownLimitRest::Kept).dots(1).units();
    let units = Length::from_units;
    // The limit's rest before the move, which its line's room adds to its drawn place, is a
    // fifth of a dot; the move takes its glyphs 3 dots down and its exact place 3.4 dots down,
    // so that its exact place lies a fifth of a dot below its drawn one after the move.
    let rest = units(dot / 5);
    let by = units(-3 * dot);
    let exact = by - units(2 * dot / 5);
    let after = |variant| device(variant).grown_limit_rest(rest, (by, exact));
    assert_eq!(after(GrownLimitRest::Kept), rest);
    assert_eq!(after(GrownLimitRest::Exact), units(dot / 5 - 2 * dot / 5));
}
