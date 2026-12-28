//! The host by itself: its members, the arguments that it takes, and the ranges that it holds.

use super::*;

use InvokeKind::{Method, PropertyGet, PropertyLet};

/// Uses `member` of `receiver`.
fn use_of(
    host: &mut WordHost<'_, impl f_office_docs::editor::SourceHost>,
    receiver: HostHandle,
    member: &str,
    kind: InvokeKind,
    arguments: &[HostValue],
) -> Result<HostValue, HostError> {
    host.invoke(receiver, member, kind, arguments)
}

/// The object that `result` gives.
fn object(result: Result<HostValue, HostError>) -> HostHandle {
    match result {
        Ok(HostValue::Object(handle)) => handle,
        other => panic!("{other:?}"),
    }
}

/// The range from `start` to `end` of the host's document.
fn range(
    host: &mut WordHost<'_, impl f_office_docs::editor::SourceHost>,
    start: i32,
    end: i32,
) -> HostHandle {
    let places = [HostValue::Long(start), HostValue::Long(end)];
    let document = host.document();
    object(use_of(host, document, "Range", Method, &places))
}

fn number(result: &Result<HostValue, HostError>) -> i32 {
    match result {
        Err(HostError::Vba { number, .. }) => *number,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_roots_are_the_same_objects_each_time() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 9);
    let document = host.get_root("activedocument").unwrap();
    assert_eq!(document.session_id, 9);
    assert_eq!(host.get_root("ThisDocument"), Ok(document));
    assert_eq!(host.document(), document);
    let application = host.get_root("Application").unwrap();
    let same = use_of(&mut host, application, "ActiveDocument", PropertyGet, &[]);
    assert_eq!(object(same), document);
    let selection = host.get_root("Selection").unwrap();
    let same = use_of(&mut host, application, "Selection", PropertyGet, &[]);
    assert_eq!(object(same), selection);
    host.release_handle(document);
    assert_eq!(host.get_root("ActiveDocument"), Ok(document));
    let unknown = HostError::UnknownRoot("Shell".to_owned());
    assert_eq!(host.get_root("Shell"), Err(unknown));
}

/// The policy judges what the host then does, and a member that the host does not know reaches
/// nothing, so that the macro ends with the word that it is unknown.
#[test]
fn each_member_says_what_it_reaches() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let document = host.document();
    let part = range(&mut host, 0, 5);
    let font = object(use_of(&mut host, part, "Font", PropertyGet, &[]));
    let effects = [
        (document, "Range", Method, Effect::Read),
        (part, "text", PropertyGet, Effect::Read),
        (part, "TEXT", PropertyLet, Effect::EditDocument),
        (font, "Bold", PropertyGet, Effect::Read),
        (font, "Bold", PropertyLet, Effect::EditDocument),
        (part, "InsertAfter", Method, Effect::EditDocument),
        (part, "Collapse", Method, Effect::Read),
        (part, "SetRange", Method, Effect::Read),
        (document, "Close", Method, Effect::Outside),
        (document, "SaveAs2", Method, Effect::Read),
    ];
    for (receiver, member, kind, effect) in effects {
        assert_eq!(host.effect(receiver, member, kind), effect, "{member}");
    }
    let unknown = [
        (document, "SaveAs2", Method, "Document.SaveAs2"),
        (part, "Duplicate", PropertyLet, "assigning Range.Duplicate"),
        (font, "Underline", PropertyGet, "Font.Underline"),
    ];
    for (receiver, member, kind, name) in unknown {
        let error = HostError::UnknownMember(name.to_owned());
        let answer = use_of(&mut host, receiver, member, kind, &[HostValue::Long(0)]);
        assert_eq!(answer, Err(error));
    }
}

#[test]
fn a_range_goes_when_the_macro_holds_neither_it_nor_its_font() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let part = range(&mut host, 0, 2);
    let font = object(use_of(&mut host, part, "Font", PropertyGet, &[]));
    host.release_handle(part);
    let stale = use_of(&mut host, part, "Text", PropertyGet, &[]);
    assert_eq!(stale, Err(HostError::StaleHandle));
    assert_eq!(host.editor().held_ranges(), 1);
    let on = [HostValue::Bool(true)];
    use_of(&mut host, font, "Bold", PropertyLet, &on).unwrap();
    host.release_handle(font);
    host.release_handle(font);
    assert_eq!(host.editor().held_ranges(), 0);

    // The next range takes a number that was in use, and the old handles still find nothing.
    let next = range(&mut host, 1, 3);
    assert!(next != part && next != font);
    let stale = use_of(&mut host, part, "Text", PropertyGet, &[]);
    assert_eq!(stale, Err(HostError::StaleHandle));
    drop(host);
    assert_eq!(editor.held_ranges(), 0);
    assert_eq!(content(&mut editor).1, "bb----");
}

/// The font is the range's own, so that it follows new text of the range.
#[test]
fn a_font_follows_its_range() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let part = range(&mut host, 0, 5);
    let font = object(use_of(&mut host, part, "Font", PropertyGet, &[]));
    let text = [HostValue::Text("longer text".to_owned())];
    use_of(&mut host, part, "Text", PropertyLet, &text).unwrap();
    use_of(&mut host, font, "Bold", PropertyLet, &[HostValue::Long(1)]).unwrap();
    drop(host);
    let expected = ("longer text\r".to_owned(), "bbbbbbbbbbb-".to_owned());
    assert_eq!(content(&mut editor), expected);
}

#[test]
fn arguments_go_by_place_or_by_name() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let document = host.document();
    let named = |name: &str, value: i16| NamedArgument {
        name: name.to_owned(),
        value: HostValue::Integer(value),
    };
    let mut call = |arguments: &[HostValue], named: &[NamedArgument]| {
        host.invoke_named(document, "Range", Method, arguments, named)
            .map(|part| object(Ok(part)))
            .and_then(|part| host.invoke(part, "", PropertyGet, &[]))
    };
    let text = |text: &str| Ok(HostValue::Text(text.to_owned()));
    assert_eq!(call(&[], &[]), text("draft\r"));
    assert_eq!(call(&[], &[named("end", 3), named("Start", 1)]), text("ra"));
    assert_eq!(call(&[HostValue::Byte(1)], &[named("End", 3)]), text("ra"));
    let wrong = [
        call(&[HostValue::Long(0)], &[]),
        call(&[HostValue::Long(0)], &[named("Start", 1)]),
        call(&[], &[named("Begin", 1)]),
        call(&[HostValue::Double(0.5), HostValue::Long(1)], &[]),
        call(&[const { HostValue::Long(0) }; 3], &[]),
    ];
    for answer in wrong {
        assert!(matches!(answer, Err(HostError::InvalidArguments(_))));
    }
}

/// What the editor does not do for a range ends the macro, and is no error that the macro could
/// take for Word's.
#[test]
fn what_the_editor_does_not_do_is_no_error_of_word() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let part = range(&mut host, 0, 5);
    let bell = [HostValue::Text("\u{7}".to_owned())];
    let answer = use_of(&mut host, part, "Text", PropertyLet, &bell);
    assert!(matches!(answer, Err(HostError::InvalidArguments(_))));
    let font = object(use_of(&mut host, part, "Font", PropertyGet, &[]));
    let answer = use_of(&mut host, font, "Bold", PropertyLet, &[HostValue::Long(2)]);
    assert!(matches!(answer, Err(HostError::InvalidArguments(_))));
    drop(host);
    assert_eq!(content(&mut editor).0, "draft\r");
}

#[test]
fn a_document_closes_only_without_a_save() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let document = host.document();
    for arguments in [vec![], vec![HostValue::Long(-1)]] {
        let answer = use_of(&mut host, document, "Close", Method, &arguments);
        assert!(matches!(answer, Err(HostError::InvalidArguments(_))));
    }
    assert!(!host.is_closed());
    let no = [HostValue::Integer(0)];
    use_of(&mut host, document, "Close", Method, &no).unwrap();
    assert!(host.is_closed());
}

#[test]
fn a_closed_document_gives_its_ranges_the_error_of_word_and_no_root() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let document = host.document();
    let part = range(&mut host, 0, 5);
    let no = [HostValue::Bool(false)];
    use_of(&mut host, document, "Close", Method, &no).unwrap();
    let answer = use_of(&mut host, part, "Text", PropertyGet, &[]);
    assert_eq!(number(&answer), 5825);
    let application = host.get_root("Application").unwrap();
    let answers = [
        host.get_root("ActiveDocument").map(HostValue::Object),
        host.get_root("Selection").map(HostValue::Object),
        use_of(&mut host, application, "ActiveDocument", PropertyGet, &[]),
    ];
    assert_eq!(answers, [const { Err(HostError::StaleHandle) }; 3]);
}

/// Where `part` lies.
fn places(
    host: &mut WordHost<'_, impl f_office_docs::editor::SourceHost>,
    part: HostHandle,
) -> [HostValue; 2] {
    ["Start", "End"].map(|end| use_of(host, part, end, PropertyGet, &[]).unwrap())
}

#[test]
fn a_duplicate_is_a_range_of_its_own() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let part = range(&mut host, 1, 3);
    let copy = object(use_of(&mut host, part, "Duplicate", PropertyGet, &[]));
    assert_ne!(copy, part);
    use_of(&mut host, copy, "Collapse", Method, &[HostValue::Long(0)]).unwrap();
    assert_eq!(places(&mut host, copy), [const { HostValue::Long(3) }; 2]);
    let first = [HostValue::Long(1), HostValue::Long(3)];
    assert_eq!(places(&mut host, part), first);
    host.release_handle(part);
    host.release_handle(copy);
    assert_eq!(host.editor().held_ranges(), 0);
}

#[test]
fn a_range_compares_with_a_range_only() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let part = range(&mut host, 1, 3);
    let others = [
        HostValue::Object(host.document()),
        HostValue::Nothing,
        HostValue::Missing,
    ];
    for other in others {
        let answer = use_of(&mut host, part, "IsEqual", Method, &[other]);
        assert!(matches!(answer, Err(HostError::InvalidArguments(_))));
    }
}

#[test]
fn new_text_at_an_end_belongs_to_the_range() {
    let mut editor = document("draft", false);
    let mut host = WordHost::new(&mut editor, 1);
    let part = range(&mut host, 1, 3);
    for (member, text) in [("InsertAfter", "XY"), ("InsertBefore", "-")] {
        let text = [HostValue::Text(text.to_owned())];
        use_of(&mut host, part, member, Method, &text).unwrap();
    }
    let text = use_of(&mut host, part, "Text", PropertyGet, &[]);
    assert_eq!(text, Ok(HostValue::Text("-raXY".to_owned())));
    let font = object(use_of(&mut host, part, "Font", PropertyGet, &[]));
    use_of(
        &mut host,
        font,
        "Italic",
        PropertyLet,
        &[HostValue::Bool(true)],
    )
    .unwrap();
    let italic = use_of(&mut host, font, "Italic", PropertyGet, &[]);
    assert_eq!(italic, Ok(HostValue::Long(-1)));
    drop(host);
    assert_eq!(content(&mut editor).0, "d-raXYft\r");
}
