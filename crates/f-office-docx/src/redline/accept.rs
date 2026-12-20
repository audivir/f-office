//! The operations that accept the tracked changes of a redline's documents.
//!
//! A comparison of two documents reads each of them as if every tracked change in it were
//! accepted, in the main document and in its headers, footers, footnotes, endnotes and comments:
//! the redline holds only its own changes, from the accepted text of the original to the
//! accepted text of the revised document.

use f_office_opc::Package;
use f_office_xml::{Document as XmlDoc, NodeId};

use super::{RedlineFault, package_error};
use crate::ns::{STRICT_ALIASES, W};
use crate::patch::{At, EditLimits, Operation, Verb};

/// The last segment of the relationship types of the main part's stories other than its own
/// body, which can hold tracked changes.
const STORIES: [&str; 5] = ["/header", "/footer", "/footnotes", "/endnotes", "/comments"];

/// The elements of a tracked change: content inserted, deleted or moved, a change of
/// properties, and a change of a table's cells or grid.
const CHANGES: [&str; 22] = [
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "moveFromRangeStart",
    "moveToRangeStart",
    "rPrChange",
    "pPrChange",
    "sectPrChange",
    "tblPrChange",
    "tblPrExChange",
    "trPrChange",
    "tcPrChange",
    "tblGridChange",
    "numberingChange",
    "cellIns",
    "cellDel",
    "cellMerge",
    "customXmlInsRangeStart",
    "customXmlDelRangeStart",
    "customXmlMoveFromRangeStart",
    "customXmlMoveToRangeStart",
];

/// The operations of an edit list that accept every tracked change of the stories of
/// `package`: one for each story part that holds a change, the main part first; none when no
/// story holds one.
///
/// # Errors
///
/// Returns [`RedlineFault`] when the package has no main part, or its relationships do not
/// read.
pub fn acceptances(package: &Package, limits: &EditLimits) -> Result<Vec<Operation>, RedlineFault> {
    let main = package.main_document().map_err(package_error)?;
    let stories = package
        .relationships(&main)
        .map_err(package_error)?
        .relationships
        .iter()
        .filter(|relationship| {
            !relationship.external
                && STORIES
                    .iter()
                    .any(|story| relationship.rel_type.ends_with(story))
        })
        .map(|relationship| Some(relationship.target.clone()))
        .collect::<Vec<_>>();
    Ok(std::iter::once(None)
        .chain(stories)
        .filter(|part| {
            package
                .part(part.as_deref().unwrap_or(&main))
                .is_some_and(|xml| holds_changes(xml, limits))
        })
        .map(|part| {
            let mut operation = Operation::new(Verb::Accept);
            operation.part = part;
            operation.at = Some(At::AllRevisions);
            operation
        })
        .collect())
}

/// Whether the part `xml` holds an element of a tracked change. A part that does not parse
/// holds none that F-Office could accept.
fn holds_changes(xml: &[u8], limits: &EditLimits) -> bool {
    XmlDoc::parse_with_aliases(xml, &limits.package.xml, STRICT_ALIASES)
        .is_ok_and(|doc| doc.root().is_ok_and(|root| has_change(&doc, root)))
}

fn has_change(doc: &XmlDoc, node: NodeId) -> bool {
    doc.child_elements(node)
        .any(|child| CHANGES.iter().any(|name| doc.is(child, W, name)) || has_change(doc, child))
}
