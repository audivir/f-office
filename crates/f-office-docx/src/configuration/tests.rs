use std::num::NonZeroU32;

use super::{
    Configuration, Fonts, KEYS, NumberSeparators, PageOffset, Printer, Region, Screen,
    ScreenPixels, rank,
};
use crate::Target;

#[test]
fn gives_each_target_the_defaults_of_its_profile() {
    let win = Configuration::of("word-win".parse().unwrap());
    assert_eq!(win.target, Some("word-win".parse::<Target>().unwrap()));
    assert_eq!(win.printer.dots_per_inch, NonZeroU32::new(600));
    assert_eq!(win.printer.page_offset, None);
    assert_eq!(win.zone_minutes, Some(480));
    assert_eq!(
        win.number_separators,
        Some(NumberSeparators::new('.', ',').unwrap())
    );
    assert_eq!(win.region, Some(Region::EnSg));
    assert!(win.fonts.installed.is_empty() && win.fonts.uses.is_empty());
}

#[test]
fn gives_word_for_windows_the_screen_of_its_machine() {
    let win = Configuration::of("word-win".parse().unwrap());
    let sides = |across, down| Some([across, down].map(|side| NonZeroU32::new(side).unwrap()));
    assert_eq!(win.screen.pixels, sides(2_560, 1_600));
    assert_eq!(win.screen.millimeters, sides(344, 215));
    let whole = |value| NonZeroU32::new(value).unwrap();
    assert_eq!(
        ScreenPixels::of(win.screen).unwrap().sides(),
        [(whole(2_560), whole(344)), (whole(1_600), whole(215))]
    );
}

#[test]
fn gives_no_zone_to_a_target_whose_profile_gives_none() {
    let mac = Configuration::of(Target::base());
    assert_eq!(mac.printer.dots_per_inch, NonZeroU32::new(300));
    assert_eq!(mac.zone_minutes, None);
    assert_eq!(mac.screen, Screen::default());
    assert_eq!(ScreenPixels::of(mac.screen), Err("screen.pixels"));
    assert_eq!(
        Configuration::of("word-web".parse().unwrap())
            .printer
            .dots_per_inch,
        NonZeroU32::new(288)
    );
}

#[test]
fn reads_and_writes_the_keys_by_their_names() {
    let json = r#"{"target":"word-win","printer":{"dots_per_inch":1200,"page_offset":"none"},"zone_minutes":-300,"number_separators":",.","region":"en-US","fonts":{"installed":{"Aptos":true,"Arial":false},"use":{"Calibri":"Carlito"}}}"#;
    let configuration: Configuration = serde_json::from_str(json).unwrap();
    assert_eq!(configuration.printer.page_offset, Some(PageOffset::None));
    assert_eq!(configuration.fonts.uses["Calibri"], "Carlito");
    assert_eq!(serde_json::to_string(&configuration).unwrap(), json);
    // An empty configuration sets nothing and writes nothing.
    assert_eq!(
        serde_json::to_string(&Configuration::default()).unwrap(),
        "{}"
    );
}

#[test]
fn refuses_an_unknown_key_target_or_value() {
    for json in [
        r#"{"quirks":{"Markup":"PrintsNoMarkup"}}"#,
        r#"{"layout":{"device_dots_per_inch":600}}"#,
        r#"{"writer":{"offset":"off"}}"#,
        r#"{"target":"word-ios"}"#,
        r#"{"printer":{"resolution":600}}"#,
        r#"{"printer":{"dots_per_inch":0}}"#,
        r#"{"printer":{"page_offset":"some"}}"#,
        r#"{"number_separators":".."}"#,
        r#"{"region":"xx-XX"}"#,
        r#"{"fonts":{"environment":"fonts/word-mac.toml"}}"#,
        r#"{"fonts":{"installed":{"Aptos":"yes"}}}"#,
    ] {
        assert!(
            serde_json::from_str::<Configuration>(json).is_err(),
            "{json}"
        );
    }
    assert_eq!(
        "some".parse::<PageOffset>().unwrap_err().to_string(),
        "\"some\" is no page offset: write none"
    );
}

#[test]
fn merges_a_later_configuration_key_by_key_with_the_path_of_each_value() {
    let mut configuration = Configuration::of("word-win".parse().unwrap());
    let later: Configuration = serde_json::from_str(
        r#"{"printer":{"page_offset":"none"},"fonts":{"installed":{"Aptos":true}}}"#,
    )
    .unwrap();
    let mut paths = Vec::new();
    configuration.merge(&later, &mut |path| paths.push(path));
    assert_eq!(paths, ["printer.page_offset", "fonts.installed.Aptos"]);
    assert_eq!(configuration.printer.dots_per_inch, NonZeroU32::new(600));
    assert_eq!(configuration.printer.page_offset, Some(PageOffset::None));
    // Only the values that differ from the defaults are changes.
    let changes = configuration.changes_from(&Configuration::of("word-win".parse().unwrap()));
    assert_eq!(
        changes,
        Configuration {
            target: None,
            ..later
        }
    );
}

/// A configuration that sets every field: a field that it leaves out does not compile.
fn every_field() -> Configuration {
    Configuration {
        target: Some("word-web".parse().unwrap()),
        printer: Printer {
            dots_per_inch: NonZeroU32::new(1200),
            page_offset: Some(PageOffset::None),
        },
        screen: Screen {
            pixels: Some([1_920, 1_080].map(|side| NonZeroU32::new(side).unwrap())),
            millimeters: Some([344, 194].map(|side| NonZeroU32::new(side).unwrap())),
        },
        zone_minutes: Some(-300),
        number_separators: Some(NumberSeparators::new(',', '.').unwrap()),
        region: Some(Region::EnUs),
        proofing_languages: Some(["de".to_owned(), "en".to_owned()].into()),
        format_balloons: Some(false),
        format_words: Some(crate::configuration::FormatLanguage::UnitedStates),
        format_unit: Some(crate::configuration::FormatLengthUnit::Centimeters),
        deletion_balloons: Some(true),
        fonts: Fonts {
            installed: [("Comic Sans MS".to_owned(), true)].into(),
            uses: [("Aptos".to_owned(), "Carlito".to_owned())].into(),
        },
    }
}

#[test]
fn gives_each_field_a_path_of_its_keys_in_their_order_and_merges_each_one() {
    let every = every_field();
    for (keys, _) in every.leaves() {
        assert!(rank(&keys) < KEYS.len(), "{keys:?} has no key of KEYS");
    }
    let paths: Vec<String> = every.values().into_iter().map(|(path, _)| path).collect();
    assert_eq!(
        paths,
        [
            "target",
            "printer.dots_per_inch",
            "printer.page_offset",
            "screen.pixels",
            "screen.millimeters",
            "zone_minutes",
            "number_separators",
            "region",
            "proofing_languages",
            "format_balloons",
            "format_words",
            "format_unit",
            "deletion_balloons",
            r#"fonts.installed."Comic Sans MS""#,
            "fonts.use.Aptos",
        ]
    );
    let mut merged = Configuration::default();
    let mut set = Vec::new();
    merged.merge(&every, &mut |path| set.push(path));
    assert_eq!((merged, set), (every.clone(), paths));
    let changes = every.changes_from(&Configuration::default());
    assert_eq!(
        changes,
        Configuration {
            target: None,
            ..every
        }
    );
}

#[test]
fn writes_a_key_of_a_path_as_toml_does() {
    let mut configuration = Configuration::default();
    configuration
        .fonts
        .installed
        .insert("A\"\\\u{1}".to_owned(), false);
    let (path, value) = configuration.values().remove(0);
    assert_eq!(path, r#"fonts.installed."A\"\\\u0001""#);
    assert_eq!(value, serde_json::Value::Bool(false));
}
