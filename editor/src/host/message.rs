//! The names under which a host action and the host's state cross to a host that is not Rust,
//! such as the React app of the web host: each [`HostAction`] as a type name and its text
//! fields, each [`HostActionKind`] by the same name, the two messages that are no host action
//! ([`CUSTOM_TYPE`] and [`RENAME_TYPE`]), the save states by their names, the formatting of the
//! selection as the fields that a page shows in controls of its own, the chrome's state as the
//! fields that a header of the page's own follows, and the person's unit as the fields that a
//! page keeps for the next start.

use crate::chrome::command::{alignment_name, list_name, style_name, subscript, superscript};
use crate::chrome::measure::unit_name;
use crate::contract::{
    HighlightColor, HostAction, HostActionKind, MeasurementUnit, SelectionFormat, SyncStatus,
    TriState,
};

/// A host action as the web host sends it: its type name and its text fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionMessage {
    /// The action's name, such as `share` or `renameDocument`.
    pub kind: &'static str,
    /// The action's text fields by name, such as `title` or `url`.
    pub fields: Vec<(&'static str, String)>,
}

/// The name of each host action kind, in the order of [`HostActionKind::ALL`].
pub const KIND_NAMES: [(HostActionKind, &str); HostActionKind::ALL.len()] = [
    (HostActionKind::OpenDocumentList, "openDocumentList"),
    (HostActionKind::NewDocument, "newDocument"),
    (HostActionKind::OpenFile, "openFile"),
    (HostActionKind::RenameDocument, "renameDocument"),
    (HostActionKind::Share, "share"),
    (HostActionKind::ConnectAgent, "connectAgent"),
    (HostActionKind::DownloadDocx, "downloadDocx"),
    (HostActionKind::ExportPdf, "exportPdf"),
    (HostActionKind::ExportDocx, "exportDocx"),
    (HostActionKind::ExportText, "exportText"),
    (HostActionKind::ExportMarkdown, "exportMarkdown"),
    (HostActionKind::Print, "print"),
    (HostActionKind::MoveToTrash, "moveToTrash"),
    (HostActionKind::CloseDocument, "closeDocument"),
    (HostActionKind::About, "about"),
    (HostActionKind::OpenUrl, "openUrl"),
];

/// The type of the message of a page's own menu item, which also carries the item's `id`.
pub const CUSTOM_TYPE: &str = "custom";

/// The type of the message that asks the page to start a rename in its own title field: File >
/// Rename of a chrome without its header, whose page draws the title. It carries no field; the
/// page renames the document as its title field does.
pub const RENAME_TYPE: &str = "rename";

/// The chrome's state as the fields of the object that a page gets each time it changes:
/// `compact`, whether the person hid the menus.
#[must_use]
pub fn chrome_fields(compact: bool) -> Vec<(&'static str, bool)> {
    vec![("compact", compact)]
}

/// The unit of the rulers and the dialogs' lengths as the fields of the object that a page gets
/// each time the person chooses another: `unit`, the unit's name (`in`, `cm` or `mm`), which the
/// page may give back as its `unit` at the next start.
#[must_use]
pub fn unit_fields(unit: MeasurementUnit) -> Vec<(&'static str, &'static str)> {
    vec![("unit", unit_name(unit))]
}

/// The name of a host action kind.
#[must_use]
pub fn kind_name(kind: HostActionKind) -> &'static str {
    KIND_NAMES
        .iter()
        .find(|(each, _)| *each == kind)
        .map_or("", |(_, name)| name)
}

/// The host action kind of a name; none for a name that no kind has.
#[must_use]
pub fn kind_of_name(name: &str) -> Option<HostActionKind> {
    KIND_NAMES
        .iter()
        .find(|(_, each)| *each == name)
        .map(|(kind, _)| *kind)
}

/// A host action as its type name and its text fields.
#[must_use]
pub fn action_message(action: &HostAction) -> ActionMessage {
    let fields = match action {
        HostAction::RenameDocument { title } => vec![("title", title.clone())],
        HostAction::OpenUrl { url } => vec![("url", url.clone())],
        HostAction::OpenDocumentList
        | HostAction::NewDocument
        | HostAction::OpenFile
        | HostAction::Share
        | HostAction::ConnectAgent
        | HostAction::DownloadDocx
        | HostAction::ExportPdf
        | HostAction::ExportDocx
        | HostAction::ExportText
        | HostAction::ExportMarkdown
        | HostAction::Print
        | HostAction::MoveToTrash
        | HostAction::CloseDocument
        | HostAction::About => Vec::new(),
    };
    ActionMessage {
        kind: kind_name(action.kind()),
        fields,
    }
}

/// The save state of its name (`local` with the file's place, `saved`, `saving`, `notSaved`
/// with an optional reason, or `agentUpdated` with the agent's name); none for another name.
#[must_use]
pub fn sync_of_name(name: &str, detail: Option<String>) -> Option<SyncStatus> {
    sync_of_name_with_modified(name, detail, false)
}

/// The save state of its name, carrying `modified` when `name` is `"local"`.
#[must_use]
pub fn sync_of_name_with_modified(
    name: &str,
    detail: Option<String>,
    modified: bool,
) -> Option<SyncStatus> {
    Some(match name {
        "local" => SyncStatus::Local {
            path: detail,
            modified,
        },
        "saved" => SyncStatus::Saved,
        "saving" => SyncStatus::Saving,
        "notSaved" => SyncStatus::NotSaved { reason: detail },
        "agentUpdated" => SyncStatus::AgentUpdated {
            agent_name: detail.unwrap_or_default(),
        },
        _ => return None,
    })
}

/// Strips a trailing `.docx` or `.doc` extension (ASCII case-insensitively) when the stem before
/// it is non-empty, preventing doubled extensions such as `report.docx.docx`, `report.doc.docx`,
/// or `report.docx.pdf`.
#[must_use]
pub fn strip_docx_extension(title: &str) -> &str {
    for ext in [".docx", ".doc"] {
        let len = ext.len();
        if title.len() > len
            && title
                .get(title.len() - len..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(ext))
        {
            return &title[..title.len() - len];
        }
    }
    title
}

/// The value of a field of the formatting that a page gets.
#[derive(Clone, Debug, PartialEq)]
pub enum FormatValue {
    /// A toggle that is on or off across the selection.
    Flag(bool),
    /// A number, such as a size in points.
    Number(f64),
    /// A name, such as a font's or an alignment's.
    Text(String),
    /// No one value: the selection mixes values, or the field has none, such as a link outside
    /// a link.
    None,
}

impl FormatValue {
    fn toggle(state: TriState) -> FormatValue {
        match state {
            TriState::On => FormatValue::Flag(true),
            TriState::Off => FormatValue::Flag(false),
            _ => FormatValue::None,
        }
    }

    fn text(text: Option<impl Into<String>>) -> FormatValue {
        text.map_or(FormatValue::None, |text| FormatValue::Text(text.into()))
    }
}

/// The formatting of the selection as the fields of the object that a page gets when it
/// changes: the text toggles (`bold`, `italic`, `underline`, `strikethrough`, `superscript`,
/// `subscript`), `fontFamily`, `fontSize` in points, `textColor` as hexadecimal RGB, `highlight`
/// by Word's name, the paragraph's `style`, `alignment` and `listKind` by the names of the
/// command table, and the `link` at the caret.
#[must_use]
pub fn format_fields(format: &SelectionFormat) -> Vec<(&'static str, FormatValue)> {
    vec![
        ("bold", FormatValue::toggle(format.bold)),
        ("italic", FormatValue::toggle(format.italic)),
        ("underline", FormatValue::toggle(format.underline)),
        ("strikethrough", FormatValue::toggle(format.strike)),
        ("superscript", FormatValue::toggle(superscript(format))),
        ("subscript", FormatValue::toggle(subscript(format))),
        ("fontFamily", FormatValue::text(format.font_family.clone())),
        (
            "fontSize",
            format.font_size_half_pt.map_or(FormatValue::None, |half| {
                FormatValue::Number(f64::from(half) / 2.0)
            }),
        ),
        (
            "textColor",
            FormatValue::text(format.text_color_hex.clone()),
        ),
        (
            "highlight",
            FormatValue::text(format.highlight.map(HighlightColor::name)),
        ),
        ("style", FormatValue::text(format.style.map(style_name))),
        (
            "alignment",
            FormatValue::text(format.alignment.map(alignment_name)),
        ),
        (
            "listKind",
            FormatValue::text(format.list_kind.map(list_name)),
        ),
        ("link", FormatValue::text(format.active_link_url.clone())),
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        CUSTOM_TYPE, FormatValue, KIND_NAMES, RENAME_TYPE, action_message, chrome_fields,
        format_fields, kind_name, kind_of_name, strip_docx_extension, sync_of_name,
        sync_of_name_with_modified, unit_fields,
    };
    use crate::contract::{
        Alignment, BuiltInStyle, HostAction, HostActionKind, ListKind, MeasurementUnit,
        SelectionFormat, SyncStatus, TriState,
    };

    #[test]
    fn the_format_crosses_by_the_names_of_the_command_table() {
        let mut format = SelectionFormat::default();
        format.bold = TriState::On;
        format.italic = TriState::Mixed;
        format.font_family = Some("Aptos".to_owned());
        format.font_size_half_pt = Some(21);
        format.style = Some(BuiltInStyle::Heading(1));
        format.alignment = Some(Alignment::Center);
        format.list_kind = Some(ListKind::Bulleted);
        let fields = format_fields(&format);
        let field = |name: &str| {
            fields
                .iter()
                .find(|(each, _)| *each == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(field("bold"), Some(FormatValue::Flag(true)));
        assert_eq!(field("italic"), Some(FormatValue::None));
        assert_eq!(field("underline"), Some(FormatValue::Flag(false)));
        assert_eq!(
            field("fontFamily"),
            Some(FormatValue::Text("Aptos".to_owned()))
        );
        assert_eq!(field("fontSize"), Some(FormatValue::Number(10.5)));
        assert_eq!(
            field("style"),
            Some(FormatValue::Text("heading1".to_owned()))
        );
        assert_eq!(
            field("alignment"),
            Some(FormatValue::Text("center".to_owned()))
        );
        assert_eq!(
            field("listKind"),
            Some(FormatValue::Text("bulleted".to_owned()))
        );
        assert_eq!(field("link"), Some(FormatValue::None));
        assert_eq!(fields.len(), 14);
    }

    #[test]
    fn every_kind_has_one_name_that_reads_back() {
        for (kind, name) in KIND_NAMES {
            assert_eq!(kind_name(kind), name);
            assert_eq!(kind_of_name(name), Some(kind));
        }
        assert_eq!(kind_of_name("drive"), None);
    }

    /// The page tells the messages that are no host action from the host actions by their type.
    #[test]
    fn the_messages_besides_the_actions_have_types_of_their_own() {
        assert_eq!((CUSTOM_TYPE, RENAME_TYPE), ("custom", "rename"));
        for name in [CUSTOM_TYPE, RENAME_TYPE] {
            assert_eq!(kind_of_name(name), None, "{name} is no action's name");
        }
        assert_eq!(chrome_fields(true), vec![("compact", true)]);
        assert_eq!(chrome_fields(false), vec![("compact", false)]);
    }

    #[test]
    fn the_unit_crosses_by_its_name() {
        assert_eq!(unit_fields(MeasurementUnit::Inches), vec![("unit", "in")]);
        assert_eq!(
            unit_fields(MeasurementUnit::Centimeters),
            vec![("unit", "cm")]
        );
        assert_eq!(
            unit_fields(MeasurementUnit::Millimeters),
            vec![("unit", "mm")]
        );
    }

    #[test]
    fn an_action_carries_its_text_fields() {
        let rename = action_message(&HostAction::RenameDocument {
            title: "Plan".to_owned(),
        });
        assert_eq!(rename.kind, "renameDocument");
        assert_eq!(rename.fields, vec![("title", "Plan".to_owned())]);
        let open = action_message(&HostAction::OpenUrl {
            url: "https://example.com/".to_owned(),
        });
        assert_eq!(open.kind, "openUrl");
        assert_eq!(
            open.fields,
            vec![("url", "https://example.com/".to_owned())]
        );
        let share = action_message(&HostAction::Share);
        assert_eq!((share.kind, share.fields.len()), ("share", 0));
        assert_eq!(kind_name(HostActionKind::ExportPdf), "exportPdf");
        let trash = action_message(&HostAction::MoveToTrash);
        assert_eq!((trash.kind, trash.fields.len()), ("moveToTrash", 0));
        assert_eq!(kind_name(HostActionKind::ExportMarkdown), "exportMarkdown");
        assert_eq!(kind_name(HostActionKind::CloseDocument), "closeDocument");
    }

    #[test]
    fn the_save_states_read_by_name() {
        assert_eq!(sync_of_name("saving", None), Some(SyncStatus::Saving));
        assert_eq!(
            sync_of_name("notSaved", Some("offline".to_owned())),
            Some(SyncStatus::NotSaved {
                reason: Some("offline".to_owned())
            })
        );
        assert_eq!(
            sync_of_name("agentUpdated", Some("Claude".to_owned())),
            Some(SyncStatus::AgentUpdated {
                agent_name: "Claude".to_owned()
            })
        );
        assert_eq!(
            sync_of_name("local", Some("plan.docx".to_owned())),
            Some(SyncStatus::Local {
                path: Some("plan.docx".to_owned()),
                modified: false
            })
        );
        assert_eq!(sync_of_name("lost", None), None);
        assert_eq!(
            sync_of_name_with_modified("local", Some("plan.docx".to_owned()), true),
            Some(SyncStatus::Local {
                path: Some("plan.docx".to_owned()),
                modified: true
            })
        );
        assert_eq!(strip_docx_extension("Quarterly.docx"), "Quarterly");
        assert_eq!(strip_docx_extension("Quarterly.DOCX"), "Quarterly");
        assert_eq!(strip_docx_extension("Quarterly.doc"), "Quarterly");
        assert_eq!(strip_docx_extension("Quarterly.DOC"), "Quarterly");
        assert_eq!(strip_docx_extension("Quarterly"), "Quarterly");
        assert_eq!(strip_docx_extension(".docx"), ".docx");
        assert_eq!(strip_docx_extension(".doc"), ".doc");
    }
}
