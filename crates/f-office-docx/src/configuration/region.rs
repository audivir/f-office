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
