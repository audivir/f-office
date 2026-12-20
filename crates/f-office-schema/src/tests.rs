use f_office_xml::{Document, Limits};

use crate::{SchemaFinding, SchemaFindingKind, check};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The findings of a main document whose body is `body`.
fn body(body: &str) -> Vec<SchemaFinding> {
    part(&format!(
        r#"<w:document xmlns:w="{W}" xmlns:mc="{MC}" xmlns:w14="{W14}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#
    ))
}

/// The findings of the part `xml`.
fn part(xml: &str) -> Vec<SchemaFinding> {
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    check(&doc)
}

/// The kind, path and subject of each finding.
fn summary(findings: &[SchemaFinding]) -> Vec<(SchemaFindingKind, &str, &str)> {
    (findings.iter())
        .map(|f| (f.kind, f.path.as_str(), f.subject.as_str()))
        .collect()
}

#[test]
fn finds_nothing_in_a_document_that_keeps_the_schemas() {
    let findings = body(
        r#"<w:p w14:paraId="1A2B3C4D"><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="center"/></w:pPr>
           <w:r><w:rPr><w:i/><w:b/></w:rPr><w:t xml:space="preserve"> text </w:t></w:r></w:p>
           <w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>
           <w:sectPr><w:headerReference w:type="default" r:id="rId1"/><w:footerReference w:type="default" r:id="rId2"/>
           <w:headerReference w:type="first" r:id="rId3"/><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>"#,
    );
    assert_eq!(findings, []);
}

#[test]
fn finds_a_child_out_of_its_order_where_it_stands() {
    let findings = body(r#"<w:p><w:pPr><w:jc w:val="center"/><w:pStyle w:val="A"/></w:pPr></w:p>"#);
    let path = "w:document/w:body/w:p/w:pPr/w:pStyle";
    assert_eq!(
        summary(&findings),
        [(SchemaFindingKind::ChildOrder, path, "w:pPr/w:pStyle")]
    );
    assert!(
        findings[0].message.contains("before `w:jc`"),
        "{}",
        findings[0].message
    );
}

#[test]
fn finds_a_child_that_occurs_too_often() {
    let findings = body(r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:pStyle w:val="B"/></w:pPr></w:p>"#);
    let path = "w:document/w:body/w:p/w:pPr/w:pStyle[2]";
    assert_eq!(
        summary(&findings),
        [(SchemaFindingKind::ChildRepeated, path, "w:pPr/w:pStyle")]
    );
    assert!(
        findings[0].message.contains("at most once"),
        "{}",
        findings[0].message
    );
}

#[test]
fn finds_a_child_that_its_parent_does_not_allow() {
    let findings = body("<w:p><w:tbl/></w:p>");
    let path = "w:document/w:body/w:p/w:tbl";
    assert_eq!(
        summary(&findings),
        [(SchemaFindingKind::ChildUnexpected, path, "w:p/w:tbl")]
    );
}

#[test]
fn finds_the_children_missing_before_a_child_and_at_the_end() {
    let row = "<w:tr><w:tc><w:p/></w:tc></w:tr>";
    let findings = body(&format!("<w:tbl>{row}</w:tbl><w:tbl><w:tblPr/></w:tbl>"));
    let expected = [
        (
            SchemaFindingKind::ChildMissing,
            "w:document/w:body/w:tbl[1]",
            "w:tbl/w:tblPr",
        ),
        (
            SchemaFindingKind::ChildMissing,
            "w:document/w:body/w:tbl[2]",
            "w:tbl/w:tblGrid",
        ),
    ];
    assert_eq!(summary(&findings), expected);
    let before = "`w:tbl` needs `w:tblPr`, then `w:tblGrid` before `w:tr`: add it";
    assert_eq!(findings[0].message, before);
    assert!(
        findings[1].message.contains("at its end"),
        "{}",
        findings[1].message
    );
}

#[test]
fn finds_the_faults_of_attributes() {
    let findings = body(
        r#"<w:p><w:pPr><w:jc w:val="middle" w:other="1"/></w:pPr></w:p><w:p><w:pPr><w:jc/></w:pPr></w:p>"#,
    );
    let expected = [
        (
            SchemaFindingKind::ValueInvalid,
            "w:document/w:body/w:p[1]/w:pPr/w:jc",
            "w:jc/@w:val",
        ),
        (
            SchemaFindingKind::AttributeUnknown,
            "w:document/w:body/w:p[1]/w:pPr/w:jc",
            "w:jc/@w:other",
        ),
        (
            SchemaFindingKind::AttributeMissing,
            "w:document/w:body/w:p[2]/w:pPr/w:jc",
            "w:jc/@w:val",
        ),
    ];
    assert_eq!(summary(&findings), expected);
    assert!(
        findings[0].message.contains("one of `start`, `center`"),
        "{}",
        findings[0].message
    );
}

#[test]
fn reads_names_by_their_namespaces_whatever_their_prefixes() {
    let findings = part(&format!(
        r#"<doc:document xmlns:doc="{W}"><doc:body><doc:p><doc:pPr><doc:jc doc:val="x"/></doc:pPr></doc:p></doc:body></doc:document>"#
    ));
    let path = "doc:document/doc:body/doc:p/doc:pPr/doc:jc";
    assert_eq!(
        summary(&findings),
        [(SchemaFindingKind::ValueInvalid, path, "w:jc/@w:val")]
    );
}

#[test]
fn checks_the_values_of_xml_attributes_and_of_text() {
    let findings = body(r#"<w:p><w:r><w:t xml:space="keep">a</w:t></w:r></w:p>"#);
    let path = "w:document/w:body/w:p/w:r/w:t";
    assert_eq!(
        summary(&findings),
        [(SchemaFindingKind::ValueInvalid, path, "w:t/@xml:space")]
    );
    let extended = "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties";
    let findings = part(&format!(
        r#"<Properties xmlns="{extended}"><Pages>many</Pages></Properties>"#
    ));
    assert_eq!(
        summary(&findings),
        [(
            SchemaFindingKind::ValueInvalid,
            "Properties/Pages",
            "ep:Pages"
        )]
    );
}

#[test]
fn finds_text_where_the_content_allows_none() {
    let findings = body("<w:p>loose</w:p>");
    assert_eq!(
        summary(&findings),
        [(
            SchemaFindingKind::TextUnexpected,
            "w:document/w:body/w:p",
            "w:p"
        )]
    );
}

#[test]
fn finds_names_of_unknown_namespaces_and_passes_over_ignorable_ones() {
    let findings = body(r#"<w:p x:a="1" xmlns:x="urn:x"><x:b/></w:p>"#);
    let expected = [
        (
            SchemaFindingKind::AttributeUnknown,
            "w:document/w:body/w:p",
            "w:p/@{urn:x}a",
        ),
        (
            SchemaFindingKind::NamespaceUnknown,
            "w:document/w:body/w:p/x:b",
            "urn:x",
        ),
    ];
    assert_eq!(summary(&findings), expected);
    let ignored =
        body(r#"<w:p x:a="1" xmlns:x="urn:x" mc:Ignorable="x"><x:b><w:bogus/></x:b></w:p>"#);
    assert_eq!(ignored, []);
}

#[test]
fn passes_over_the_namespaces_of_words_extensions() {
    let findings = body(r#"<w:p w14:paraId="1"><w14:anything><w:bogus/></w14:anything></w:p>"#);
    assert_eq!(findings, []);
}

#[test]
fn lets_an_element_of_words_extensions_fill_the_place_of_a_wildcard() {
    let chart = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    let c16 = "http://schemas.microsoft.com/office/drawing/2014/chart";
    let findings = part(&format!(
        r#"<c:chartSpace xmlns:c="{chart}"><c:chart><c:plotArea><c:layout/></c:plotArea>
           <c:extLst><c:ext uri="{{C3380CC4}}"><c16:uniqueId val="1" xmlns:c16="{c16}"/></c:ext></c:extLst></c:chart></c:chartSpace>"#
    ));
    // The plot area lacks a chart, which is no matter here.
    let of_ext = |findings: &[SchemaFinding]| -> Vec<SchemaFinding> {
        (findings.iter())
            .filter(|f| f.subject.starts_with("c:ext"))
            .cloned()
            .collect()
    };
    assert_eq!(of_ext(&findings), []);
    let empty = part(&format!(
        r#"<c:chartSpace xmlns:c="{chart}"><c:chart><c:plotArea><c:layout/></c:plotArea>
           <c:extLst><c:ext uri="{{C3380CC4}}"/></c:extLst></c:chart></c:chartSpace>"#
    ));
    let path = "c:chartSpace/c:chart/c:extLst/c:ext";
    let empty = of_ext(&empty);
    assert_eq!(
        summary(&empty),
        [(SchemaFindingKind::ChildMissing, path, "c:ext/an element")]
    );
}

#[test]
fn takes_text_between_the_children_of_mixed_content() {
    let core = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
    let findings = part(&format!(
        r#"<cp:coreProperties xmlns:cp="{core}"><cp:keywords>one, two</cp:keywords></cp:coreProperties>"#
    ));
    assert_eq!(findings, []);
}

#[test]
fn checks_the_fallback_of_alternate_content_in_its_place() {
    let findings = body(
        r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14"><w:bogus/></mc:Choice>
           <mc:Fallback><w:r><w:t>a</w:t></w:r><w:tbl/></mc:Fallback></mc:AlternateContent></w:p>"#,
    );
    let path = "w:document/w:body/w:p/mc:AlternateContent/mc:Fallback/w:tbl";
    assert_eq!(
        summary(&findings),
        [(SchemaFindingKind::ChildUnexpected, path, "w:p/w:tbl")]
    );
}

#[test]
fn finds_alternate_content_out_of_its_form_and_undeclared_prefixes() {
    let findings = body(
        r#"<w:p><mc:AlternateContent><mc:Fallback/></mc:AlternateContent></w:p>
           <w:p><mc:AlternateContent><mc:Choice Requires="zz"/></mc:AlternateContent></w:p>"#,
    );
    let expected = [
        (
            SchemaFindingKind::AlternateContent,
            "w:document/w:body/w:p[1]/mc:AlternateContent",
            "mc:AlternateContent",
        ),
        (
            SchemaFindingKind::PrefixUndeclared,
            "w:document/w:body/w:p[2]/mc:AlternateContent/mc:Choice",
            "mc:Requires",
        ),
    ];
    assert_eq!(summary(&findings), expected);
}

#[test]
fn finds_nothing_in_a_part_whose_root_the_schemas_do_not_declare() {
    assert_eq!(part(r#"<root xmlns="urn:custom"><anything/></root>"#), []);
    assert_eq!(part("<root><anything/></root>"), []);
}

#[test]
fn names_each_kind_with_a_name_of_its_own() {
    let kinds = [
        SchemaFindingKind::ChildMissing,
        SchemaFindingKind::ChildOrder,
        SchemaFindingKind::ChildRepeated,
        SchemaFindingKind::ChildUnexpected,
        SchemaFindingKind::TextUnexpected,
        SchemaFindingKind::AttributeMissing,
        SchemaFindingKind::AttributeUnknown,
        SchemaFindingKind::ValueInvalid,
        SchemaFindingKind::NamespaceUnknown,
        SchemaFindingKind::PrefixUndeclared,
        SchemaFindingKind::AlternateContent,
    ];
    let mut names: Vec<&str> = kinds.iter().map(|kind| kind.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), kinds.len());
}

#[test]
fn finds_a_cell_and_a_row_that_hold_nothing_but_their_properties() {
    let table = |row: &str| {
        body(&format!(
            "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/></w:tblGrid>{row}</w:tbl><w:p/>"
        ))
    };
    assert_eq!(
        summary(&table("<w:tr><w:tc><w:tcPr/></w:tc></w:tr>")),
        [(
            SchemaFindingKind::ChildMissing,
            "w:document/w:body/w:tbl/w:tr/w:tc",
            "w:tc/w:p"
        )]
    );
    assert_eq!(
        summary(&table("<w:tr><w:trPr/></w:tr>")),
        [(
            SchemaFindingKind::ChildMissing,
            "w:document/w:body/w:tbl/w:tr",
            "w:tr/w:tc"
        )]
    );
    assert_eq!(table("<w:tr><w:tc><w:p/></w:tc></w:tr>"), []);
}

#[test]
fn passes_over_an_element_of_an_unknown_namespace_that_a_wildcard_admits() {
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:extLst><a:ext uri="x"><x:data xmlns:x="urn:x"/></a:ext></a:extLst></a:theme>"#;
    let findings = part(theme);
    assert!(
        (findings.iter()).all(|finding| finding.kind != SchemaFindingKind::NamespaceUnknown),
        "{findings:?}"
    );
}

#[test]
fn enforces_tracked_deletion_text_element_context() {
    // Valid forms: <w:t> outside <w:del> (bare, <w:ins>, <w:moveFrom>, <w:moveTo>),
    // and <w:delText> inside <w:del> (including nested <w:del><w:ins> and <w:ins><w:del>).
    let valid = concat!(
        "<w:p>",
        "<w:r><w:t>plain</w:t></w:r>",
        r#"<w:ins w:id="1" w:author="A"><w:r><w:t>ins</w:t></w:r></w:ins>"#,
        r#"<w:del w:id="2" w:author="A"><w:r><w:delText>del</w:delText></w:r></w:del>"#,
        r#"<w:del w:id="3" w:author="A"><w:ins w:id="4" w:author="B"><w:r><w:delText>del-ins</w:delText></w:r></w:ins></w:del>"#,
        r#"<w:ins w:id="5" w:author="A"><w:del w:id="6" w:author="B"><w:r><w:delText>ins-del</w:delText></w:r></w:del></w:ins>"#,
        r#"<w:moveFrom w:id="7" w:author="A"><w:r><w:t>moved</w:t></w:r></w:moveFrom>"#,
        r#"<w:moveTo w:id="8" w:author="A"><w:r><w:t>moved</w:t></w:r></w:moveTo>"#,
        "</w:p>",
    );
    assert_eq!(body(valid), []);

    // Invalid forms that trigger Word 16.0 repair-dialog (0x80020009).
    let t_in_del = r#"<w:p><w:del w:id="1" w:author="A"><w:r><w:t>bad</w:t></w:r></w:del></w:p>"#;
    assert_eq!(
        summary(&body(t_in_del)),
        [(
            SchemaFindingKind::ChildUnexpected,
            "w:document/w:body/w:p/w:del/w:r/w:t",
            "w:del/w:t"
        )]
    );

    let t_in_del_ins = r#"<w:p><w:del w:id="1" w:author="A"><w:ins w:id="2" w:author="B"><w:r><w:t>bad</w:t></w:r></w:ins></w:del></w:p>"#;
    assert_eq!(
        summary(&body(t_in_del_ins)),
        [(
            SchemaFindingKind::ChildUnexpected,
            "w:document/w:body/w:p/w:del/w:ins/w:r/w:t",
            "w:del/w:t"
        )]
    );

    let deltext_in_ins =
        r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:delText>bad</w:delText></w:r></w:ins></w:p>"#;
    assert_eq!(
        summary(&body(deltext_in_ins)),
        [(
            SchemaFindingKind::ChildUnexpected,
            "w:document/w:body/w:p/w:ins/w:r/w:delText",
            "w:r/w:delText"
        )]
    );

    let deltext_bare = "<w:p><w:r><w:delText>bad</w:delText></w:r></w:p>";
    assert_eq!(
        summary(&body(deltext_bare)),
        [(
            SchemaFindingKind::ChildUnexpected,
            "w:document/w:body/w:p/w:r/w:delText",
            "w:r/w:delText"
        )]
    );

    let deltext_in_movefrom = r#"<w:p><w:moveFrom w:id="1" w:author="A"><w:r><w:delText>bad</w:delText></w:r></w:moveFrom></w:p>"#;
    assert_eq!(
        summary(&body(deltext_in_movefrom)),
        [(
            SchemaFindingKind::ChildUnexpected,
            "w:document/w:body/w:p/w:moveFrom/w:r/w:delText",
            "w:r/w:delText"
        )]
    );
}

#[test]
fn finds_each_measure_with_a_fraction_and_a_page_margin_without_its_gutter() {
    fn invalid<'a>(path: &'a str, subject: &'a str) -> (SchemaFindingKind, &'a str, &'a str) {
        (SchemaFindingKind::ValueInvalid, path, subject)
    }
    // Twips and half points with a fraction, as Google Docs writes them, where the schemas take
    // whole numbers, and a page margin without the gutter that the schemas require. The package
    // check gives each finding the severity of the target Word's open outcome.
    let fractions = concat!(
        r#"<w:p><w:pPr><w:spacing w:before="120.0" w:after="80.0" w:line="276.0" w:lineRule="auto"/>"#,
        r#"<w:ind w:left="720.0" w:right="-120.5" w:firstLine="360.0"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:sz w:val="22.0"/><w:szCs w:val="22.0"/></w:rPr><w:t>ok</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360.0" w:type="dxa"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680.0"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4680.0" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#,
        r#"<w:sectPr><w:pgSz w:w="12240.0" w:h="15840.0"/>"#,
        r#"<w:pgMar w:top="1440.0" w:right="1440.0" w:bottom="1440.0" w:left="1440.0" w:header="720.0" w:footer="720.0"/></w:sectPr>"#,
    );
    let paragraph = "w:document/w:body/w:p/w:pPr";
    let spacing = format!("{paragraph}/w:spacing");
    let indents = format!("{paragraph}/w:ind");
    let run = "w:document/w:body/w:p/w:r/w:rPr";
    let (size, complex_size) = (format!("{run}/w:sz"), format!("{run}/w:szCs"));
    let section = "w:document/w:body/w:sectPr";
    let (page, margins) = (format!("{section}/w:pgSz"), format!("{section}/w:pgMar"));
    assert_eq!(
        summary(&body(fractions)),
        [
            invalid(&spacing, "w:spacing/@w:before"),
            invalid(&spacing, "w:spacing/@w:after"),
            invalid(&spacing, "w:spacing/@w:line"),
            invalid(&indents, "w:ind/@w:left"),
            invalid(&indents, "w:ind/@w:right"),
            invalid(&indents, "w:ind/@w:firstLine"),
            invalid(&size, "w:sz/@w:val"),
            invalid(&complex_size, "w:szCs/@w:val"),
            invalid("w:document/w:body/w:tbl/w:tblPr/w:tblW", "w:tblW/@w:w"),
            invalid(
                "w:document/w:body/w:tbl/w:tblGrid/w:gridCol",
                "w:gridCol/@w:w"
            ),
            invalid(
                "w:document/w:body/w:tbl/w:tr/w:tc/w:tcPr/w:tcW",
                "w:tcW/@w:w"
            ),
            invalid(&page, "w:pgSz/@w:w"),
            invalid(&page, "w:pgSz/@w:h"),
            invalid(&margins, "w:pgMar/@w:top"),
            invalid(&margins, "w:pgMar/@w:right"),
            invalid(&margins, "w:pgMar/@w:bottom"),
            invalid(&margins, "w:pgMar/@w:left"),
            invalid(&margins, "w:pgMar/@w:header"),
            invalid(&margins, "w:pgMar/@w:footer"),
            (
                SchemaFindingKind::AttributeMissing,
                margins.as_str(),
                "w:pgMar/@w:gutter"
            ),
        ]
    );
}
