use std::collections::BTreeMap;

use f_office_fonts::FamilyName;

use super::{TargetFileMetrics, in_units};
use crate::FaceMetrics;
use crate::profile::fonts::{FileMetrics, FileMetricsEntry};

/// A table entry of a file of `units_per_em` whose `hhea` ascender is `ascender`.
fn entry(units_per_em: u16, ascender: i16) -> FileMetricsEntry {
    FileMetricsEntry {
        units_per_em: Some(units_per_em),
        metrics: Some(FileMetrics {
            hhea: [ascender, -200, 0],
            ..FileMetrics::default()
        }),
        ..FileMetricsEntry::default()
    }
}

#[test]
fn takes_the_file_of_the_style_that_word_draws_with() {
    let styles: BTreeMap<String, FileMetricsEntry> = [
        ("Regular".to_owned(), entry(1000, 800)),
        ("Bold".to_owned(), entry(1000, 900)),
    ]
    .into();
    let table = [("Yu Gothic".to_owned(), styles)].into();
    let files = TargetFileMetrics::of(&table).unwrap();
    let family = FamilyName::from_static("yu gothic");
    let ascender = |style| files.get(&family, style).map(|m| m.hhea_ascender);
    assert_eq!(ascender((false, false)), Some(800));
    assert_eq!(ascender((true, false)), Some(900));
    // Without an italic file, Word slants the upright one of the same weight.
    assert_eq!(ascender((false, true)), Some(800));
    assert_eq!(ascender((true, true)), Some(900));
    assert_eq!(
        files.get(&FamilyName::from_static("MS Gothic"), (false, false)),
        None
    );
}

#[test]
fn refuses_a_style_that_is_not_one_of_the_four_and_an_entry_without_numbers() {
    let refused = |style: &str, entry: FileMetricsEntry| {
        let table = [("MS Gothic".to_owned(), [(style.to_owned(), entry)].into())].into();
        TargetFileMetrics::of(&table).err()
    };
    assert_eq!(refused("Light", entry(256, 220)), Some("file_metrics"));
    assert_eq!(refused("Regular", entry(0, 220)), Some("file_metrics"));
    let without = FileMetricsEntry {
        metrics: None,
        ..entry(256, 220)
    };
    assert_eq!(refused("Regular", without), Some("file_metrics"));
}

#[test]
fn scales_each_number_to_the_stand_ins_em_with_halves_away_from_zero() {
    let metrics = FaceMetrics {
        units_per_em: 1000,
        hhea_ascender: 891,
        hhea_descender: -217,
        descent: 217,
        line_top: 891,
        underline_position: -105,
        emoji_advance: Some(1373),
        ..FaceMetrics::default()
    };
    let scaled = in_units(metrics, 2048);
    assert_eq!(scaled.units_per_em, 2048);
    assert_eq!(scaled.target_units_per_em, Some(1000));
    // 891 * 2.048 = 1824.768, -217 * 2.048 = -444.416, -105 * 2.048 = -215.04.
    assert_eq!(
        (scaled.hhea_ascender, scaled.hhea_descender, scaled.descent),
        (1825, -444, 444)
    );
    assert_eq!((scaled.line_top, scaled.underline_position), (1825, -215));
    // 1373 * 2.048 = 2811.904.
    assert_eq!(scaled.emoji_advance, Some(2812));
    // The same em keeps every number, and no target em is set.
    assert_eq!(in_units(metrics, 1000), metrics);
}
