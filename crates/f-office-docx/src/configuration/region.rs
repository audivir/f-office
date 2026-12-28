//! The region of Word's machine (`region`).

use serde::{Deserialize, Serialize};

/// The region that Windows is set to on a machine, by its language tag. Word writes a chart date
/// whose format names no language with the region's month names and in the order of its short
/// date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "development", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum Region {
    /// English (United States): `Sep` and `9/15/2024`.
    #[default]
    #[serde(rename = "en-US")]
    EnUs,
    /// English (Singapore): `Sept` and `15/9/2024`.
    #[serde(rename = "en-SG")]
    EnSg,
}

impl Region {
    /// The region's language tag, which Word gives the text of a run or a paragraph mark that
    /// names no language.
    #[must_use]
    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::EnSg => "en-SG",
        }
    }
}
