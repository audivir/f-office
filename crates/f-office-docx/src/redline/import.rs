//! The relationships that the content of the revised document carries into a redline.
//!
//! A redline inserts content copied from a part of the revised document into a part of the
//! original package. That content names relationships of the revised part by their IDs (`r:id`
//! of a hyperlink, `r:embed` of a picture, `r:id` of a chart), and the original part has no such
//! relationships, or has other ones under the same IDs. Each relationship that the inserted
//! content names comes into the original package: an equal relationship of the original part
//! when it has one, else a new relationship under a new ID, with a copy of its target part (its
//! content type, its own relationships and their parts) when the target is a part. The inserted
//! content then names the relationship's ID in the original. A part that only the revised
//! document has, such as a new header, comes in as a new part with its relationships.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use f_office_opc::{
    CONTENT_TYPES_PART, ContentTypes, Package, RELATIONSHIPS_NAMESPACE, Relationship,
    relationships_part,
};
use f_office_xml::{empty_element, qualified};

use super::RedlineFault;
use super::markup::with_last_children;
use super::stage::Stage;
use super::{package_error, part_error};

/// The namespaces of the attributes that name a relationship of their part, transitional and
/// strict (ECMA-376 Part 1, 22.8).
pub const RELATIONSHIP_ATTRIBUTES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];

/// The start of the ID of a new relationship.
const RELATIONSHIP_ID: &str = "rId";

/// The packages of a redline: the original, which the redline changes, and the revised, from
/// which its inserted content comes, each with the name of its main part.
pub(super) struct Packages<'a> {
    pub(super) original_docx: &'a [u8],
    pub(super) original: &'a Package,
    pub(super) original_main: &'a str,
    pub(super) revised: &'a Package,
    pub(super) revised_main: &'a str,
}

/// The fault of an edit that found no node to write at.
pub(super) fn unplaced() -> RedlineFault {
    part_error(f_office_xml::Error::NoSuchNode)
}

/// What the relationships of parts of the revised package add to the original package.
pub(super) struct Import<'a> {
    packages: &'a Packages<'a>,
    /// The relationships of each part of the original package that gains one, by the part's
    /// name.
    relations: BTreeMap<String, Relations>,
    /// The name in the original package of each part of the revised package that the new
    /// relationships name.
    copied: HashMap<String, String>,
    /// The names, in lower case, that a new part may not take: those of the original's parts
    /// and content type overrides, and of the copies.
    taken: HashSet<String>,
    /// The copies, each with its relationships.
    parts: Vec<CopiedPart>,
    /// The new content type defaults: extension and content type.
    defaults: Vec<(String, String)>,
    /// The new content type overrides: part name and content type.
    overrides: Vec<(String, String)>,
    /// The content types of the original package.
    original_types: ContentTypes,
    /// The content types of the revised package.
    revised_types: ContentTypes,
}

/// The relationships of one part of the original package: those that it holds and the new
/// ones.
struct Relations {
    held: Vec<Relationship>,
    /// The IDs of the held relationships and of the new ones.
    ids: HashSet<String>,
    /// The number of the next new ID.
    next_id: u64,
    added: Vec<NewRelationship>,
}

impl Relations {
    fn of(package: &Package, part: &str) -> Result<Self, RedlineFault> {
        let held = (package.relationships(part))
            .map_err(package_error)?
            .relationships
            .clone();
        let ids: HashSet<String> = held.iter().map(|rel| rel.id.clone()).collect();
        let next_id = (ids.iter())
            .filter_map(|id| id.strip_prefix(RELATIONSHIP_ID)?.parse::<u64>().ok())
            .max()
            .map_or(1, |largest| largest.saturating_add(1));
        Ok(Self {
            held,
            ids,
            next_id,
            added: Vec::new(),
        })
    }

    /// An ID that no relationship of the part has.
    fn new_id(&mut self) -> String {
        loop {
            let id = format!("{RELATIONSHIP_ID}{}", self.next_id);
            self.next_id = self.next_id.saturating_add(1);
            if self.ids.insert(id.clone()) {
                return id;
            }
        }
    }
}

/// A new relationship: its ID, type and target, a part name or an external URI.
struct NewRelationship {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

/// A copied part: its name in the original package, its bytes and its own relationships.
struct CopiedPart {
    name: String,
    data: Vec<u8>,
    relationships: Vec<NewRelationship>,
}

impl<'a> Import<'a> {
    /// The import into the original package of `packages`, which reads the content types of
    /// both packages.
    ///
    /// # Errors
    ///
    /// Returns [`RedlineFault`] when the content types part of either package does not read
    /// within the package's limits.
    pub(super) fn new(packages: &'a Packages<'a>) -> Result<Self, RedlineFault> {
        let types = |package: &Package| {
            (package.content_types())
                .map(Option::unwrap_or_default)
                .map_err(package_error)
        };
        let original_types = types(packages.original)?;
        let revised_types = types(packages.revised)?;
        let taken = (packages.original.part_names())
            .map(str::to_ascii_lowercase)
            .chain(original_types.overridden().map(str::to_owned))
            .collect();
        Ok(Self {
            packages,
            relations: BTreeMap::new(),
            copied: HashMap::new(),
            taken,
            parts: Vec::new(),
            defaults: Vec::new(),
            overrides: Vec::new(),
            original_types,
            revised_types,
        })
    }

    /// Whether the import adds no relationship to the original package.
    pub(super) fn adds_nothing(&self) -> bool {
        self.relations
            .values()
            .all(|relations| relations.added.is_empty())
    }

    /// The relationships of the original package's part `part`.
    fn relations(&mut self, part: &str) -> Result<&mut Relations, RedlineFault> {
        Ok(match self.relations.entry(part.to_owned()) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(new) => new.insert(Relations::of(self.packages.original, part)?),
        })
    }

    /// The ID in the original package's part `part` of the relationship `rel` of a part of
    /// the revised package: the ID of an equal relationship of `part`, or of a new one, whose
    /// target part comes into the original package when it is a part.
    pub(super) fn relationship(
        &mut self,
        part: &str,
        rel: &Relationship,
    ) -> Result<String, RedlineFault> {
        let target = if rel.external {
            rel.target.clone()
        } else {
            self.copy(&rel.target)?
        };
        let relations = self.relations(part)?;
        let same = relations.held.iter().find(|held| {
            held.rel_type == rel.rel_type && held.external == rel.external && held.target == target
        });
        if let Some(same) = same {
            return Ok(same.id.clone());
        }
        let id = relations.new_id();
        relations.added.push(NewRelationship {
            id: id.clone(),
            rel_type: rel.rel_type.clone(),
            target,
            external: rel.external,
        });
        Ok(id)
    }

    /// A new part of the original package with the bytes `data` and the content type of the
    /// revised package's part `like`, and a new relationship of the type `rel_type` to it from
    /// the original package's part `source`. Returns the new part's name and the relationship's
    /// ID.
    pub(super) fn add_part(
        &mut self,
        source: &str,
        rel_type: &str,
        like: &str,
        data: Vec<u8>,
    ) -> Result<(String, String), RedlineFault> {
        let name = self.free_name(like);
        self.give_type(like, &name);
        self.parts.push(CopiedPart {
            name: name.clone(),
            data,
            relationships: Vec::new(),
        });
        let relations = self.relations(source)?;
        let id = relations.new_id();
        relations.added.push(NewRelationship {
            id: id.clone(),
            rel_type: rel_type.to_owned(),
            target: name.clone(),
            external: false,
        });
        Ok((name, id))
    }

    /// The name in the original package of the revised package's part `name`: the original's
    /// part of that name when it holds the same bytes, or a copy, with its content type, its
    /// own relationships and their parts.
    fn copy(&mut self, name: &str) -> Result<String, RedlineFault> {
        if let Some(copied) = self.copied.get(name) {
            return Ok(copied.clone());
        }
        let data = (self.packages.revised.read_part(name))
            .map_err(package_error)?
            .unwrap_or_default();
        let held = self
            .packages
            .original
            .read_part(name)
            .map_err(package_error)?;
        if held.as_deref() == Some(data.as_slice()) {
            self.copied.insert(name.to_owned(), name.to_owned());
            return Ok(name.to_owned());
        }
        let new_name = self.free_name(name);
        self.copied.insert(name.to_owned(), new_name.clone());
        self.give_type(name, &new_name);
        let own = (self.packages.revised.relationships(name))
            .map_err(package_error)?
            .relationships
            .clone();
        let mut relationships = Vec::with_capacity(own.len());
        for rel in &own {
            let target = if rel.external {
                rel.target.clone()
            } else {
                self.copy(&rel.target)?
            };
            relationships.push(NewRelationship {
                id: rel.id.clone(),
                rel_type: rel.rel_type.clone(),
                target,
                external: rel.external,
            });
        }
        self.parts.push(CopiedPart {
            name: new_name.clone(),
            data,
            relationships,
        });
        Ok(new_name)
    }

    /// Gives the new part `name` of [`Import::add_part`] the bytes `data`.
    pub(super) fn fill_part(&mut self, name: &str, data: Vec<u8>) {
        if let Some(part) = self.parts.iter_mut().find(|part| part.name == name) {
            part.data = data;
        }
    }

    /// The bytes of the new part `name` of [`Import::add_part`].
    pub(super) fn part_data(&self, name: &str) -> Option<&[u8]> {
        (self.parts.iter())
            .find(|part| part.name == name)
            .map(|part| part.data.as_slice())
    }

    /// `name`, or `name` with a number before its extension, that no part of the original
    /// package or copy has.
    fn free_name(&mut self, name: &str) -> String {
        let file_start = name.rfind('/').map_or(0, |slash| slash + 1);
        let (stem, extension) = match name[file_start..].rfind('.') {
            Some(dot) => name.split_at(file_start + dot),
            None => (name, ""),
        };
        let mut candidate = name.to_owned();
        let mut number = 2_u32;
        while self.taken.contains(&candidate.to_ascii_lowercase()) {
            candidate = format!("{stem}{number}{extension}");
            number = number.saturating_add(1);
        }
        self.taken.insert(candidate.to_ascii_lowercase());
        candidate
    }

    /// Gives the copy `new_name` the content type of the revised package's part `name`: by
    /// the default of its extension when the original package has that default, or when the
    /// revised package gives it by a default that the original lacks; else by an override.
    fn give_type(&mut self, name: &str, new_name: &str) {
        let revised = &self.revised_types;
        let by_override = (revised.of_override(name)).map(|content_type| (content_type, false));
        let Some((content_type, by_default)) = by_override.or_else(|| {
            let content_type = revised.of_extension(&extension(name)?)?;
            Some((content_type, true))
        }) else {
            return;
        };
        let content_type = content_type.to_owned();
        let extension = extension(new_name);
        let held = extension.as_ref().and_then(|extension| {
            (self.original_types.of_extension(extension)).or_else(|| {
                (self.defaults.iter())
                    .find(|(added, _)| added == extension)
                    .map(|(_, content_type)| content_type.as_str())
            })
        });
        match (held, extension) {
            (Some(held), _) if held.eq_ignore_ascii_case(&content_type) => {}
            (None, Some(extension)) if by_default => {
                self.defaults.push((extension, content_type));
            }
            _ => self.overrides.push((new_name.to_owned(), content_type)),
        }
    }

    /// Stages the changes of the original package in `stage`: the relationships of its parts
    /// that gain some, its content types, and the copies with their relationships parts, the
    /// new parts in that order.
    ///
    /// # Errors
    ///
    /// Returns [`RedlineFault`] when a relationships part or the content types part does not
    /// read, or when its new entries cannot be put in it.
    pub(super) fn stage(self, stage: &mut Stage<'_>) -> Result<(), RedlineFault> {
        for (part, relations) in &self.relations {
            if relations.added.is_empty() {
                continue;
            }
            let name = relationships_part(part);
            let entries =
                |prefix: Option<&str>| relationship_elements(prefix, part, &relations.added);
            match stage.xml(&name, &[])? {
                Some(held) => with_last_children(held, entries).map_err(part_error)?,
                None => stage.add(&name, relationships_xml(&entries(None))),
            }
        }
        if !(self.defaults.is_empty() && self.overrides.is_empty())
            && let Some(held) = stage.xml(CONTENT_TYPES_PART, &[])?
        {
            let types = |prefix: Option<&str>| {
                let default = qualified(prefix, "Default");
                let overriding = qualified(prefix, "Override");
                (self.defaults.iter())
                    .map(|(extension, content_type)| {
                        let attributes = [
                            ("Extension", extension.as_str()),
                            ("ContentType", content_type),
                        ];
                        empty_element(&default, &attributes)
                    })
                    .chain(self.overrides.iter().map(|(name, content_type)| {
                        let name = format!("/{name}");
                        let attributes =
                            [("PartName", name.as_str()), ("ContentType", content_type)];
                        empty_element(&overriding, &attributes)
                    }))
                    .collect()
            };
            with_last_children(held, types).map_err(part_error)?;
        }
        for part in self.parts {
            if !part.relationships.is_empty() {
                let entries = relationship_elements(None, &part.name, &part.relationships);
                stage.add(&relationships_part(&part.name), relationships_xml(&entries));
            }
            stage.add(&part.name, part.data);
        }
        Ok(())
    }
}

/// The extension of the part `name`, in lower case.
fn extension(name: &str) -> Option<String> {
    let file = name.rsplit('/').next()?;
    let (_, extension) = file.rsplit_once('.')?;
    Some(extension.to_ascii_lowercase())
}

/// The `Relationship` elements of `relationships` of the part `source`, with the prefix `prefix`
/// of the relationships part's root, each part target written relative to the source's folder
/// when it lies in that folder, else from the root.
fn relationship_elements(
    prefix: Option<&str>,
    source: &str,
    relationships: &[NewRelationship],
) -> String {
    let name = qualified(prefix, "Relationship");
    let folder = source.rfind('/').map_or("", |slash| &source[..=slash]);
    (relationships.iter())
        .map(|rel| {
            let target = if rel.external {
                rel.target.clone()
            } else {
                (rel.target.strip_prefix(folder))
                    .map_or_else(|| format!("/{}", rel.target), str::to_owned)
            };
            let mut attributes = vec![
                ("Id", rel.id.as_str()),
                ("Type", rel.rel_type.as_str()),
                ("Target", target.as_str()),
            ];
            if rel.external {
                attributes.push(("TargetMode", "External"));
            }
            empty_element(&name, &attributes)
        })
        .collect()
}

/// A relationships part of the `Relationship` elements `entries`, in its default namespace.
fn relationships_xml(entries: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{RELATIONSHIPS_NAMESPACE}">{entries}</Relationships>"#
    )
    .into_bytes()
}
