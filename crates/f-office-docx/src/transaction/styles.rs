//! The definitions of a document's styles part that its edits take, for both frontends of
//! editing: the style of the paragraph that follows a paragraph of each style (`w:next`, ECMA-376
//! Part 1, 17.7.4.10), which the Enter key at the end of a paragraph gives the new paragraph, the
//! default paragraph style, and the level of the list of each paragraph style that puts its
//! paragraphs in a list. They read the styles as the layout reads them.

use std::collections::HashMap;

use f_office_opc::{Package, Relationship};
use f_office_xml::{Document, Limits as XmlLimits};

use super::EditDefinitions;
use crate::body::ParagraphIds;
use crate::ns::{self, W};
use crate::reader::PartReader;
use crate::styles::{StyleKind, is_default, style_kind};

/// What a paragraph style says of lists: the style that it is based on, and the list
/// (`w:numId`) and the level (`w:ilvl`) of its own list reference, when it gives them.
#[derive(Default)]
struct ListOfStyle {
    based_on: Option<String>,
    list: Option<String>,
    level: Option<u8>,
}

/// The level of the list of each paragraph style of `styles` whose properties, its own or
/// those of the styles that it is based on, put its paragraphs in a list: the nearest list
/// reference of the chain that names a list decides, and the list `0` is none.
fn listed(styles: &HashMap<String, ListOfStyle>) -> HashMap<String, u8> {
    let mut found = HashMap::new();
    for id in styles.keys() {
        let (mut list, mut level) = (None, None);
        let mut at = Some(id);
        for _ in 0..crate::params::MAX_STYLE_CHAIN {
            let Some(style) = at.and_then(|id| styles.get(id)) else {
                break;
            };
            level = level.or(style.level);
            list = list.or(style.list.as_deref());
            if list.is_some() && level.is_some() {
                break;
            }
            at = style.based_on.as_ref();
        }
        if list.is_some_and(|list| list != "0") {
            found.insert(id.clone(), level.unwrap_or(0));
        }
    }
    found
}

/// What the paragraph style `style` of `styles` says of lists.
fn list_of_style(styles: &Document, style: f_office_xml::NodeId) -> ListOfStyle {
    let value = |node: Option<f_office_xml::NodeId>, local: &str| {
        node.and_then(|node| styles.child(node, W, local))
            .and_then(|child| styles.attribute(child, Some(W), "val"))
    };
    let reference = styles
        .child(style, W, "pPr")
        .and_then(|properties| styles.child(properties, W, "numPr"));
    ListOfStyle {
        based_on: value(Some(style), "basedOn").map(str::to_owned),
        list: value(reference, "numId").map(|list| list.trim().to_owned()),
        level: value(reference, "ilvl").and_then(|level| level.trim().parse().ok()),
    }
}

/// The definitions that the styles part `styles`, of the name `name`, gives the edits. As the
/// layout reads the styles, a style without a kind, or with a kind outside `ST_StyleType`, is a
/// paragraph style, and the last paragraph style that says that it is the default one
/// (`w:default`) is.
pub(crate) fn read(styles: &Document, name: &str) -> EditDefinitions {
    let mut definitions = EditDefinitions::default();
    let Ok(root) = styles.root() else {
        return definitions;
    };
    let ids = ParagraphIds::default();
    let mut reader = PartReader::of_part(styles, name, &ids);
    let mut lists = HashMap::new();
    for style in styles
        .child_elements(root)
        .filter(|node| styles.is(*node, W, "style"))
    {
        let Some(id) = styles.attribute(style, Some(W), "styleId") else {
            continue;
        };
        if style_kind(&mut reader, style) != StyleKind::Paragraph {
            continue;
        }
        if is_default(styles, style) {
            definitions.default_paragraph = Some(id.to_owned());
        }
        lists.insert(id.to_owned(), list_of_style(styles, style));
        if let Some(next) = styles
            .child(style, W, "next")
            .and_then(|next| styles.attribute(next, Some(W), "val"))
        {
            definitions.following.insert(id.to_owned(), next.to_owned());
        }
    }
    definitions.listed = listed(&lists);
    definitions
}

/// The definitions that the styles part of the main part `main` of `package`, read within
/// `limits`, gives the edits: none when the part is missing or does not read, as the reader
/// skips such a part.
pub(crate) fn of_package(package: &Package, main: &str, limits: &XmlLimits) -> EditDefinitions {
    let Some(name) = package
        .relationships(main)
        .ok()
        .and_then(|read| Relationship::by_type(&read.relationships, ns::REL_STYLES))
        .map(|relationship| relationship.target.clone())
    else {
        return EditDefinitions::default();
    };
    package
        .part(&name)
        .and_then(|bytes| Document::parse_with_aliases(bytes, limits, ns::STRICT_ALIASES).ok())
        .map_or_else(EditDefinitions::default, |styles| read(&styles, &name))
}
