//! Raw JSON reader and inheritance resolver for target profile files.
//!
//! Reads the four profile sections (`configuration`, `layout`, `writer`, `quirks`), formats each
//! entry's value canonically, walks `inherits` chains with cycle detection, and resolves
//! per-target [`Facts`] and inherited quirk variants. Depends only on `std` and `serde_json` so
//! callers that inspect target profiles do not duplicate profile parsing or depend on the layout
//! engine.

use std::collections::BTreeMap;
use std::fmt;

/// The kinds of values that a profile holds, by the table that holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// A default of the configuration, such as the printer's resolution (`[configuration]`).
    Configuration,
    /// The layout device, such as the step of a tab leader (`[layout.*]`).
    Layout,
    /// How the PDF writer writes numbers, such as the page size (`[writer.*]`). Only the
    /// output stage reads it.
    Writer,
    /// The variant of a quirk (`[quirks.*]`).
    Quirks,
}

impl Section {
    /// Canonical table name for this section.
    #[allow(dead_code)]
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Layout => "layout",
            Self::Writer => "writer",
            Self::Quirks => "quirks",
        }
    }
}

/// One value of a profile file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The table that holds it.
    pub section: Section,
    /// Its name, such as `page_steps_per_inch`, or its path in the configuration, such as
    /// `printer.dots_per_inch`.
    pub name: String,
    /// Its value as written: a number, or a text in double quotes; a quirk's variant without its
    /// quotes.
    pub value: String,
}

/// What a target's own profile says about itself and the values that it sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The target's ID.
    pub id: String,
    /// The ID of the profile that it inherits from, if any.
    pub inherits: Option<String>,
    /// The product, such as its name and version.
    pub product: String,
    /// The values that the file sets, with the value that each one overrides, if the chain that
    /// it inherits sets it.
    pub entries: Vec<(Entry, Option<String>)>,
}

/// One parsed profile layer before inheritance merging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawProfile {
    /// Target identifier.
    pub id: String,
    /// Parent profile identifier when inherited.
    pub inherits: Option<String>,
    /// Product description string.
    pub product: String,
    /// Declared entries across the four profile sections.
    pub entries: Vec<Entry>,
}

/// Error returned when reading or resolving raw target profiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawError {
    /// A profile JSON payload could not be parsed.
    Parse {
        /// Profile name or source path.
        source: String,
        /// Parser error message.
        message: String,
    },
    /// A required top-level profile field is missing or not a string.
    Missing {
        /// Profile name or source path.
        source: String,
        /// Missing field name.
        field: &'static str,
    },
    /// A profile references an unknown profile ID.
    UnknownProfile(String),
    /// A profile inheritance chain contains a cycle.
    CyclicInheritance(String),
}

impl fmt::Display for RawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { source, message } => write!(f, "cannot parse {source}: {message}"),
            Self::Missing { source, field } => write!(f, "{source}: missing `{field}`"),
            Self::UnknownProfile(name) => write!(f, "unknown target profile {name:?}"),
            Self::CyclicInheritance(name) => {
                write!(f, "cyclic profile inheritance at {name:?}")
            }
        }
    }
}

/// Extracts the declared entries of the four profile sections from a JSON object.
#[must_use]
pub fn entries_from_json(value: &serde_json::Value) -> Vec<Entry> {
    let mut entries = Vec::new();
    let Some(table) = value.as_object() else {
        return entries;
    };
    if let Some(cfg) = table
        .get("configuration")
        .and_then(serde_json::Value::as_object)
    {
        collect_config_entries(cfg, "", &mut entries);
    }
    collect_setting_entries(table, "layout", Section::Layout, &mut entries);
    collect_setting_entries(table, "writer", Section::Writer, &mut entries);
    collect_quirk_entries(table, &mut entries);
    entries
}

/// Parses one raw profile from a JSON value.
///
/// # Errors
///
/// Returns [`RawError::Missing`] when required top-level fields (`id`, `product`) are absent.
pub fn parse_json_value(value: &serde_json::Value, source: &str) -> Result<RawProfile, RawError> {
    let Some(table) = value.as_object() else {
        return Err(RawError::Parse {
            source: source.to_owned(),
            message: "expected a JSON object".to_owned(),
        });
    };
    let string_field = |key: &str| {
        table
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let id = string_field("id").ok_or_else(|| RawError::Missing {
        source: source.to_owned(),
        field: "id",
    })?;
    let product = string_field("product").ok_or_else(|| RawError::Missing {
        source: source.to_owned(),
        field: "product",
    })?;
    let inherits = string_field("inherits");
    Ok(RawProfile {
        id,
        inherits,
        product,
        entries: entries_from_json(value),
    })
}

/// Parses one raw profile from a JSON string.
///
/// # Errors
///
/// Returns [`RawError::Parse`] on invalid JSON or [`RawError::Missing`] when required fields are
/// absent.
#[allow(dead_code)]
pub fn parse_json_str(json: &str, source: &str) -> Result<RawProfile, RawError> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|error| RawError::Parse {
        source: source.to_owned(),
        message: error.to_string(),
    })?;
    parse_json_value(&value, source)
}

/// Walks inheritance from the root profile down to `id` (inclusive).
///
/// # Errors
///
/// Returns [`RawError::UnknownProfile`] or [`RawError::CyclicInheritance`] when the chain is
/// broken or cyclic.
pub fn inheritance_chain<'a>(
    raw: &'a BTreeMap<String, RawProfile>,
    id: &str,
) -> Result<Vec<&'a RawProfile>, RawError> {
    let mut chain = Vec::new();
    let mut current = Some(id);
    while let Some(name) = current {
        let layer = raw
            .get(name)
            .ok_or_else(|| RawError::UnknownProfile(name.to_owned()))?;
        if chain.iter().any(|seen: &&RawProfile| seen.id == layer.id) {
            return Err(RawError::CyclicInheritance(name.to_owned()));
        }
        chain.push(layer);
        current = layer.inherits.as_deref();
    }
    chain.reverse();
    Ok(chain)
}

/// Returns profile IDs in canonical order: shallower inheritance depth (roots) first, then
/// lexicographically by ID.
///
/// # Errors
///
/// Returns an error when any profile's inheritance chain is broken or cyclic.
#[allow(dead_code)]
pub fn ordered_ids(raw: &BTreeMap<String, RawProfile>) -> Result<Vec<String>, RawError> {
    let mut keyed = Vec::with_capacity(raw.len());
    for id in raw.keys() {
        let depth = inheritance_chain(raw, id)?.len();
        keyed.push((depth, id.clone()));
    }
    keyed.sort();
    Ok(keyed.into_iter().map(|(_, id)| id).collect())
}

/// Resolves [`Facts`] for one target, attaching the inherited value each entry overrides.
///
/// # Errors
///
/// Returns an error when `id` or any ancestor in its inheritance chain is unknown or cyclic.
pub fn resolve_facts(raw: &BTreeMap<String, RawProfile>, id: &str) -> Result<Facts, RawError> {
    let own = raw
        .get(id)
        .ok_or_else(|| RawError::UnknownProfile(id.to_owned()))?;
    let mut inherited: BTreeMap<(Section, String), String> = BTreeMap::new();
    if let Some(base_id) = &own.inherits {
        for layer in inheritance_chain(raw, base_id)? {
            for entry in &layer.entries {
                inherited.insert((entry.section, entry.name.clone()), entry.value.clone());
            }
        }
    }
    let entries = own
        .entries
        .iter()
        .map(|entry| {
            let overridden = inherited.get(&(entry.section, entry.name.clone())).cloned();
            (entry.clone(), overridden)
        })
        .collect();
    Ok(Facts {
        id: own.id.clone(),
        inherits: own.inherits.clone(),
        product: own.product.clone(),
        entries,
    })
}

/// Resolves the sorted `(quirk, variant)` pairs for `id` after applying its inheritance chain.
///
/// # Errors
///
/// Returns an error when `id` or any ancestor in its inheritance chain is unknown or cyclic.
#[allow(dead_code)]
pub fn resolve_variants(
    raw: &BTreeMap<String, RawProfile>,
    id: &str,
) -> Result<Vec<(String, String)>, RawError> {
    let chain = inheritance_chain(raw, id)?;
    let mut quirks: BTreeMap<String, String> = BTreeMap::new();
    for layer in chain {
        for entry in &layer.entries {
            if entry.section == Section::Quirks {
                quirks.insert(entry.name.clone(), entry.value.clone());
            }
        }
    }
    Ok(quirks.into_iter().collect())
}

/// Flattens `[configuration]` nested objects into dotted leaf entries formatted as JSON.
fn collect_config_entries(
    table: &serde_json::Map<String, serde_json::Value>,
    prefix: &str,
    out: &mut Vec<Entry>,
) {
    for (key, value) in table {
        let name = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if let Some(sub) = value.as_object() {
            collect_config_entries(sub, &name, out);
        } else {
            out.push(Entry {
                section: Section::Configuration,
                name,
                value: value.to_string(),
            });
        }
    }
}

/// Collects `[layout.<name>]` or `[writer.<name>]` `value` entries.
fn collect_setting_entries(
    table: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    section: Section,
    out: &mut Vec<Entry>,
) {
    let Some(section_table) = table.get(key).and_then(serde_json::Value::as_object) else {
        return;
    };
    for (name, item) in section_table {
        let Some(val) = item.as_object().and_then(|t| t.get("value")) else {
            continue;
        };
        out.push(Entry {
            section,
            name: name.clone(),
            value: format_written_json(val),
        });
    }
}

/// Collects `[quirks.<name>]` `value` entries as unquoted variant names.
fn collect_quirk_entries(table: &serde_json::Map<String, serde_json::Value>, out: &mut Vec<Entry>) {
    let Some(quirks) = table.get("quirks").and_then(serde_json::Value::as_object) else {
        return;
    };
    for (name, item) in quirks {
        let Some(val) = item
            .as_object()
            .and_then(|t| t.get("value"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        out.push(Entry {
            section: Section::Quirks,
            name: name.clone(),
            value: val.to_owned(),
        });
    }
}

/// Formats a setting value canonically: bare numbers and booleans, double-quoted strings.
fn format_written_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => format!("{s:?}"),
        serde_json::Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}
