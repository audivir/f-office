use f_office_units::Length;
use f_office_warnings::{Name, Warnings};
use f_office_xml::{Document, Limits};

use super::{RectAlignment, ShadowOffset, ShadowScale, effects, picture_effects};
use crate::{A, Feature, Warning};

/// The features that the effects of the properties `props` warn of, in their order.
fn features_of(
    props: &str,
    read: fn(&Document, f_office_xml::NodeId, &mut Warnings<Warning>),
) -> Vec<Feature> {
    let doc = Document::parse(
        format!(r#"<a:spPr xmlns:a="{A}">{props}</a:spPr>"#).as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let mut warnings = Warnings::new();
    read(&doc, doc.root().unwrap(), &mut warnings);
    warnings
        .iter()
        .map(|(warning, _)| match warning {
            Warning::FeatureNotSupported { feature } => *feature,
            other => panic!("{other}"),
        })
        .collect()
}

#[test]
fn warns_once_of_each_effect_and_of_a_3d_look_and_not_of_a_flat_or_empty_one() {
    let cases: [(&str, &[Feature]); 9] = [
        ("<a:effectLst/>", &[]),
        (
            r#"<a:effectLst><a:outerShdw blurRad="40000"/><a:innerShdw/><a:glow rad="1"/><a:softEdge rad="1"/><a:reflection/><a:blur/></a:effectLst>"#,
            &[
                Feature::Shadow,
                Feature::Glow,
                Feature::SoftEdge,
                Feature::Reflection,
                Feature::OtherEffect,
            ],
        ),
        ("<a:effectDag/>", &[]),
        (
            "<a:effectDag><a:cont/></a:effectDag>",
            &[Feature::OtherEffect],
        ),
        // The flat view from the front, with a light rig, an unturned camera and a flat shape.
        (
            r#"<a:scene3d><a:camera prst="orthographicFront"><a:rot lat="0" lon="0" rev="0"/></a:camera><a:lightRig rig="threePt" dir="t"/></a:scene3d><a:sp3d extrusionH="0"><a:bevelT w="0" h="0"/></a:sp3d>"#,
            &[],
        ),
        (
            r#"<a:scene3d><a:camera prst="perspectiveFront"/><a:lightRig rig="threePt" dir="t"/></a:scene3d>"#,
            &[Feature::ThreeD],
        ),
        (
            r#"<a:scene3d><a:camera prst="orthographicFront"><a:rot lat="0" lon="1200000" rev="0"/></a:camera><a:lightRig rig="threePt" dir="t"/></a:scene3d>"#,
            &[Feature::ThreeD],
        ),
        // A bevel without a size takes the schema's default.
        ("<a:sp3d><a:bevelT/></a:sp3d>", &[Feature::ThreeD]),
        (r#"<a:sp3d contourW="12700"/>"#, &[Feature::ThreeD]),
    ];
    for (props, want) in cases {
        let read = |doc: &Document, props, warnings: &mut Warnings<Warning>| {
            effects(doc, props, warnings);
        };
        assert_eq!(features_of(props, read), want, "{props}");
    }
}

#[test]
fn warns_of_a_3d_value_that_does_not_read_and_counts_it_as_zero() {
    let warned = |props: &str| {
        let doc = Document::parse(
            format!(r#"<a:spPr xmlns:a="{A}">{props}</a:spPr>"#).as_bytes(),
            &Limits::default(),
        )
        .unwrap();
        let mut warnings = Warnings::new();
        effects(&doc, doc.root().unwrap(), &mut warnings);
        warnings
            .iter()
            .map(|(warning, _)| warning.clone())
            .collect::<Vec<_>>()
    };
    let invalid = |element: &str, attribute: &str| Warning::InvalidValue {
        element: Name::new(element),
        attribute: Name::new(attribute),
    };
    let three_d = Warning::FeatureNotSupported {
        feature: Feature::ThreeD,
    };
    // A bevel's size that is given and does not read counts as zero, so a flat bevel stays
    // flat, while a missing size takes the schema's default.
    assert_eq!(
        warned(r#"<a:sp3d><a:bevelT w="x" h="0"/></a:sp3d>"#),
        [invalid("bevelT", "w")]
    );
    assert_eq!(
        warned(r#"<a:sp3d><a:bevelT w="x"/></a:sp3d>"#),
        [invalid("bevelT", "w"), three_d]
    );
    // An extrusion and an angle that do not read are none.
    assert_eq!(
        warned(r#"<a:sp3d extrusionH="1.5"/>"#),
        [invalid("sp3d", "extrusionH")]
    );
    assert_eq!(
        warned(
            r#"<a:scene3d><a:camera prst="orthographicFront"><a:rot lat="x"/></a:camera></a:scene3d>"#
        ),
        [invalid("rot", "lat")]
    );
}

#[test]
fn reads_supported_picture_color_effects_and_warns_only_of_unsupported_ones() {
    let cases: [(&str, &[Feature], usize); 8] = [
        (
            r#"<a:alphaModFix amt="50000"/><a:grayscl/><a:extLst/>"#,
            &[],
            1,
        ),
        (r#"<a:lum bright="0" contrast="0%"/>"#, &[], 0),
        (r#"<a:lum bright="20000"/>"#, &[], 1),
        (
            r#"<a:biLevel thresh="50000"/><a:duotone><a:srgbClr val="000000"/><a:srgbClr val="FFFFFF"/></a:duotone>"#,
            &[],
            2,
        ),
        (
            r#"<a:clrChange><a:clrFrom><a:srgbClr val="FFFFFF"/></a:clrFrom><a:clrTo><a:srgbClr val="000000"/></a:clrTo></a:clrChange>"#,
            &[],
            1,
        ),
        (
            r#"<a:duotone/><a:biLevel thresh="50000"/>"#,
            &[Feature::PictureEffect],
            1,
        ),
        (
            "<a:clrChange><a:clrFrom/><a:clrTo/></a:clrChange>",
            &[Feature::PictureEffect],
            0,
        ),
        (
            r#"<a:tint hue="0" amt="50000"/>"#,
            &[Feature::PictureEffect],
            0,
        ),
    ];
    for (blip, want, count) in cases {
        let doc = Document::parse(
            format!(r#"<a:blip xmlns:a="{A}">{blip}</a:blip>"#).as_bytes(),
            &Limits::default(),
        )
        .unwrap();
        let mut warnings = Warnings::new();
        let parsed = picture_effects(&doc, doc.root().unwrap(), &mut warnings);
        let got: Vec<Feature> = warnings
            .iter()
            .map(|(warning, _)| match warning {
                Warning::FeatureNotSupported { feature } => *feature,
                other => panic!("{other}"),
            })
            .collect();
        assert_eq!(got, want, "{blip}");
        assert_eq!(parsed.len(), count, "{blip}");
    }
}

/// The outer shadow that the effects of the properties `props` give, and the features that
/// they warn of.
fn shadow_of(props: &str) -> (Option<super::OuterShadow>, Vec<Feature>) {
    let doc = Document::parse(
        format!(r#"<a:spPr xmlns:a="{A}">{props}</a:spPr>"#).as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let mut warnings = Warnings::new();
    let shadow = effects(&doc, doc.root().unwrap(), &mut warnings);
    let features = warnings
        .iter()
        .map(|(warning, _)| match warning {
            Warning::FeatureNotSupported { feature } => *feature,
            other => panic!("{other}"),
        })
        .collect();
    (shadow, features)
}

#[test]
fn gives_an_outer_shadow_of_the_shape_s_size_and_warns_of_the_other_effects() {
    let (shadow, features) = shadow_of(
        r#"<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="43000"/></a:srgbClr></a:outerShdw><a:glow rad="1"><a:srgbClr val="FF0000"/></a:glow></a:effectLst>"#,
    );
    let shadow = shadow.unwrap();
    assert_eq!(features, [Feature::Glow]);
    assert_eq!(shadow.blur, Length::from_emus(50_800).unwrap());
    assert_eq!(shadow.distance, Length::from_emus(38_100).unwrap());
    assert_eq!(shadow.direction, 2_700_000);
    assert!(!shadow.turns_with_shape());
    // 3 pt at 45 degrees: 76,200 half-EMUs times the cosine, 53,881.5, rounded.
    let part = Length::from_units(53_882);
    assert_eq!(
        shadow.offset(),
        ShadowOffset {
            across: part,
            down: part
        }
    );
}

#[test]
fn moves_a_shadow_along_its_direction_clockwise_from_the_right() {
    let offset = |direction: i64| {
        let props = format!(
            r#"<a:effectLst><a:outerShdw dist="12700" dir="{direction}"><a:prstClr val="black"/></a:outerShdw></a:effectLst>"#
        );
        shadow_of(&props).0.unwrap().offset()
    };
    let (zero, point) = (Length::ZERO, Length::from_units(Length::UNITS_PER_POINT));
    let at = |across: Length, down: Length| ShadowOffset { across, down };
    assert_eq!(offset(0), at(point, zero));
    assert_eq!(offset(5_400_000), at(zero, point));
    assert_eq!(offset(16_200_000), at(zero, zero - point));
}

#[test]
fn reads_a_scaled_shadow_and_warns_of_a_skewed_one_or_one_without_a_color() {
    let (scaled, features) = shadow_of(
        r#"<a:effectLst><a:outerShdw sx="90000" sy="120000" algn="ctr"><a:prstClr val="black"/></a:outerShdw></a:effectLst>"#,
    );
    let scale = scaled.unwrap().scale;
    assert_eq!(
        (scale, scale.is_whole(), features),
        (
            ShadowScale::new(90_000, 120_000, RectAlignment::Center),
            false,
            vec![]
        )
    );
    let (plain, _) = shadow_of(
        r#"<a:effectLst><a:outerShdw algn="tl"><a:prstClr val="black"/></a:outerShdw></a:effectLst>"#,
    );
    let plain = plain.unwrap().scale;
    assert!(plain.is_whole());
    assert_eq!(plain.align, RectAlignment::TopLeft);
    for shadow in [
        r#"<a:outerShdw kx="600000"><a:prstClr val="black"/></a:outerShdw>"#,
        r#"<a:outerShdw blurRad="40000"/>"#,
    ] {
        let (found, features) = shadow_of(&format!("<a:effectLst>{shadow}</a:effectLst>"));
        assert_eq!((found, features), (None, vec![Feature::Shadow]), "{shadow}");
    }
}

#[test]
fn leaves_out_a_scaled_shadow_of_a_shape_with_a_warning() {
    let props = r#"<a:effectLst><a:outerShdw sx="90000"><a:prstClr val="black"/></a:outerShdw></a:effectLst>"#;
    let read = |doc: &Document, node, warnings: &mut Warnings<Warning>| {
        assert!(
            super::shape_effects_of(doc, node, warnings)
                .outer_shadow
                .is_none()
        );
    };
    assert_eq!(features_of(props, read), [Feature::Shadow]);
}

fn parse_shape_reflection(props: &str) -> (Option<super::Reflection>, Vec<Feature>) {
    let doc = Document::parse(
        format!(r#"<a:spPr xmlns:a="{A}">{props}</a:spPr>"#).as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let mut warnings = Warnings::new();
    let refl = super::shape_effects_of(&doc, doc.root().unwrap(), &mut warnings).reflection;
    let features = warnings
        .iter()
        .map(|(w, _)| match w {
            Warning::FeatureNotSupported { feature } => *feature,
            other => panic!("{other}"),
        })
        .collect();
    (refl, features)
}

#[test]
fn reads_supported_downward_reflection() {
    let (refl, features) = parse_shape_reflection(
        r#"<a:effectLst><a:reflection blurRad="12700" stA="38000" endPos="28000" dist="5000" dir="5400000" sy="-100000" algn="bl" rotWithShape="0"/></a:effectLst>"#,
    );
    assert_eq!(features, []);
    let refl = refl.unwrap();
    assert_eq!(
        (
            refl.blur,
            refl.distance,
            refl.start_alpha,
            refl.start_pos,
            refl.end_alpha,
            refl.end_pos,
        ),
        (
            Length::from_emus(12_700).unwrap(),
            Length::from_emus(5_000).unwrap(),
            38_000,
            0,
            0,
            28_000,
        )
    );
    let empty = parse_shape_reflection(
        r#"<a:effectLst><a:reflection stA="0" endA="0" sy="-100000" algn="bl"/></a:effectLst>"#,
    );
    assert_eq!(empty, (None, vec![]));
}

#[test]
fn warns_on_unsupported_reflection() {
    for xml in [
        r#"<a:reflection sy="100000" algn="bl"/>"#,
        r#"<a:reflection sy="-100000" kx="600000" algn="bl"/>"#,
        r#"<a:reflection sy="-100000" dist="12700" dir="0" algn="bl"/>"#,
    ] {
        let got = parse_shape_reflection(&format!("<a:effectLst>{xml}</a:effectLst>"));
        assert_eq!(got, (None, vec![Feature::Reflection]), "{xml}");
    }
}

fn parse_shape_inner_shadow(props: &str) -> (Option<super::InnerShadow>, Vec<Feature>) {
    let doc = Document::parse(
        format!(r#"<a:spPr xmlns:a="{A}">{props}</a:spPr>"#).as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let mut warnings = Warnings::new();
    let inner = super::shape_effects_of(&doc, doc.root().unwrap(), &mut warnings).inner_shadow;
    let features = warnings
        .iter()
        .map(|(w, _)| match w {
            Warning::FeatureNotSupported { feature } => *feature,
            other => panic!("{other}"),
        })
        .collect();
    (inner, features)
}

#[test]
fn reads_supported_inner_shadow() {
    let (inner, features) = parse_shape_inner_shadow(
        r#"<a:effectLst><a:innerShdw blurRad="63500" dist="50800" dir="5400000"><a:srgbClr val="000000"><a:alpha val="50000"/></a:srgbClr></a:innerShdw></a:effectLst>"#,
    );
    assert_eq!(features, []);
    let inner = inner.unwrap();
    let (offset, color) = inner.resolve(&crate::theme::ShapeTheme::default()).unwrap();
    assert_eq!(
        (
            inner.blur,
            inner.distance,
            inner.direction,
            offset,
            color.opacity.share()
        ),
        (
            Length::from_emus(63_500).unwrap(),
            Length::from_emus(50_800).unwrap(),
            5_400_000,
            ShadowOffset {
                across: Length::ZERO,
                down: Length::from_emus(50_800).unwrap(),
            },
            50_000,
        )
    );
}

#[test]
fn warns_on_invalid_inner_shadow() {
    for xml in [
        r#"<a:innerShdw blurRad="63500"/>"#,
        r#"<a:innerShdw dir="-1"><a:prstClr val="black"/></a:innerShdw>"#,
    ] {
        let got = parse_shape_inner_shadow(&format!("<a:effectLst>{xml}</a:effectLst>"));
        assert_eq!(got, (None, vec![Feature::Shadow]), "{xml}");
    }
}

#[test]
fn reads_shape_bevel_defaults_presets_and_theme_effect_styles() {
    use crate::color::{DrawColor, SchemeSlot};
    use crate::effect::{BevelPreset, LightRigKind, ShapeBevel};
    use crate::theme::ShapeTheme;

    let xml = format!(
        r#"<a:spPr xmlns:a="{A}"><a:scene3d><a:camera prst="orthographicFront"/><a:lightRig rig="flat" dir="tl"/></a:scene3d><a:sp3d><a:bevelT prst="relaxedInset"/></a:sp3d></a:spPr>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut warnings = Warnings::new();
    let bevel = ShapeBevel::read(&doc, doc.root().unwrap(), &mut warnings).unwrap();
    assert_eq!(bevel.width, Length::from_emus(76_200).unwrap());
    assert_eq!(bevel.height, Length::from_emus(76_200).unwrap());
    assert_eq!(bevel.preset, BevelPreset::RelaxedInset);
    assert_eq!(bevel.light_rig, LightRigKind::Flat);
    assert_eq!(bevel.light_angle_60k, 2_700_000);
    assert!(warnings.is_empty());

    let theme_xml = format!(
        r#"<a:theme xmlns:a="{A}" name="O07"><a:themeElements>
        <a:clrScheme name="O07">
          <a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
          <a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2>
          <a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2>
          <a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4>
          <a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6>
          <a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink>
        </a:clrScheme>
        <a:fmtScheme name="O07">
          <a:fillStyleLst>
            <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
            <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
            <a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="phClr"><a:shade val="51000"/></a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="phClr"><a:shade val="94000"/></a:schemeClr></a:gs></a:gsLst><a:lin ang="16200000" scaled="0"/></a:gradFill>
          </a:fillStyleLst>
          <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
          <a:effectStyleLst>
            <a:effectStyle><a:effectLst><a:outerShdw blurRad="40000" dist="20000" dir="5400000"><a:srgbClr val="000000"><a:alpha val="38000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle>
            <a:effectStyle><a:effectLst><a:outerShdw blurRad="40000" dist="23000" dir="5400000"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle>
            <a:effectStyle><a:effectLst><a:outerShdw blurRad="40000" dist="23000" dir="5400000"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw></a:effectLst><a:scene3d><a:camera prst="orthographicFront"/><a:lightRig rig="threePt" dir="t"><a:rot lat="0" lon="0" rev="1200000"/></a:lightRig></a:scene3d><a:sp3d><a:bevelT w="63500" h="25400"/></a:sp3d></a:effectStyle>
          </a:effectStyleLst>
          <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
        </a:fmtScheme></a:themeElements></a:theme>"#
    );
    let tdoc = Document::parse(theme_xml.as_bytes(), &Limits::default()).unwrap();
    let theme = ShapeTheme::read(&tdoc, tdoc.root().unwrap(), &mut Warnings::new());
    let accent = DrawColor::scheme(SchemeSlot::Accent1);
    assert!(theme.fill_style_linear_gradient(1, &accent).is_none());
    assert!(theme.fill_style_linear_gradient(3, &accent).is_some());
    assert!(theme.effect_style_shadow(1, None).is_some());
    assert!(theme.effect_style_shadow(2, None).is_some());
    assert!(theme.effect_style_shadow(3, None).is_some());
    assert!(theme.effect_style_bevel(1).is_none());
    assert!(theme.effect_style_bevel(2).is_none());
    let b3 = theme.effect_style_bevel(3).unwrap();
    assert_eq!(b3.width, Length::from_emus(63_500).unwrap());
    assert_eq!(b3.height, Length::from_emus(25_400).unwrap());
    assert_eq!(b3.preset, BevelPreset::Circle);
    assert_eq!(b3.light_rig, LightRigKind::ThreePt);
    assert_eq!(b3.light_angle_60k, 0);
}
