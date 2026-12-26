//! What each target's profile says about itself and the values that it sets, for the checks of
//! the target rules ([`Facts`]).

use std::collections::BTreeMap;

use super::raw::{self, RawError, RawProfile};
use super::{BUILT_IN, Error, Target};

pub use super::raw::{Entry, Facts, Section};

fn map_raw_error(error: RawError) -> Error {
    match error {
        RawError::Parse { source, message } => Error::Read {
            profile: source,
            message,
        },
        RawError::Missing { field, .. } => Error::Missing(field),
        RawError::UnknownProfile(name) => Error::UnknownProfile(name),
        RawError::CyclicInheritance(name) => Error::Inherits(name),
    }
}

fn built_in_raw() -> Result<BTreeMap<String, RawProfile>, Error> {
    let mut map = BTreeMap::new();
    for (name, json) in BUILT_IN {
        let parsed = raw::parse_json_str(json, name).map_err(map_raw_error)?;
        if parsed.id != name {
            return Err(Error::Missing("id"));
        }
        map.insert(name.to_owned(), parsed);
    }
    Ok(map)
}

impl Facts {
    /// The facts of every target's profile, for the checks of the target rules.
    ///
    /// # Errors
    ///
    /// Returns an error when a profile does not read.
    pub fn all() -> Result<Vec<Self>, Error> {
        let raw = built_in_raw()?;
        Target::all()
            .map(|target| raw::resolve_facts(&raw, target.name()).map_err(map_raw_error))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn of(target: Target) -> Result<Self, Error> {
        let raw = built_in_raw()?;
        raw::resolve_facts(&raw, target.name()).map_err(map_raw_error)
    }
}
