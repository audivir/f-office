//! The arguments of a macro's call, as VBA converts them for Word.

use f_office_docs::editor::RangeSide;
use f_office_macros::{HostError, HostValue, NamedArgument};

use crate::host::vba;

/// The value that says nothing, for an argument that the macro left out.
const MISSING: HostValue = HostValue::Missing;

/// The arguments of one call, one for each parameter of the member.
#[derive(Debug)]
pub(crate) struct Arguments(Vec<HostValue>);

impl Arguments {
    /// The arguments `positional` and `named` in the order of `parameters`.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::InvalidArguments`] for an argument without a parameter, or two for
    /// one.
    pub(crate) fn new(
        member: &str,
        parameters: &[&str],
        positional: &[HostValue],
        named: &[NamedArgument],
    ) -> Result<Self, HostError> {
        if positional.len() > parameters.len() {
            return Err(HostError::InvalidArguments(format!(
                "{member} takes {} arguments at most",
                parameters.len()
            )));
        }
        let mut values = positional.to_vec();
        values.resize(parameters.len(), MISSING);
        for NamedArgument { name, value } in named {
            let place = parameters
                .iter()
                .position(|parameter| parameter.eq_ignore_ascii_case(name))
                .and_then(|index| values.get_mut(index))
                .filter(|place| **place == MISSING);
            let Some(place) = place else {
                return Err(HostError::InvalidArguments(format!(
                    "{member} takes no other argument {name}"
                )));
            };
            *place = value.clone();
        }
        Ok(Self(values))
    }

    /// The argument `index`, which is [`HostValue::Missing`] when the macro left it out.
    pub(crate) fn at(&self, index: usize) -> &HostValue {
        self.0.get(index).unwrap_or(&MISSING)
    }

    /// Whether the macro left out every argument from `index` on.
    pub(crate) fn are_missing_from(&self, index: usize) -> bool {
        self.0.iter().skip(index).all(|value| *value == MISSING)
    }
}

/// Why the host does not take `value` for `what`.
fn refused(what: &str, value: &HostValue) -> HostError {
    HostError::InvalidArguments(format!("{what} does not take {}", kind_of(value)))
}

/// The kind of `value`, without the value itself, which can be a text of the document.
const fn kind_of(value: &HostValue) -> &'static str {
    match value {
        HostValue::Empty => "Empty",
        HostValue::Null => "Null",
        HostValue::Bool(_) => "a Boolean",
        HostValue::Byte(_) | HostValue::Integer(_) | HostValue::Long(_) => "this number",
        HostValue::Currency(_) => "a Currency",
        HostValue::Date(_) => "a Date",
        HostValue::Double(_) => "a Double",
        HostValue::Text(_) => "a String",
        HostValue::Object(_) => "an object",
        HostValue::Array(_) | HostValue::Array2D(_) => "an array",
        HostValue::Error(_) => "an error value",
        HostValue::Nothing => "Nothing",
        HostValue::Missing => "a missing argument",
    }
}

/// The whole number `value`.
fn whole(value: &HostValue) -> Option<i32> {
    match value {
        HostValue::Byte(number) => Some(i32::from(*number)),
        HostValue::Integer(number) => Some(i32::from(*number)),
        HostValue::Long(number) => Some(*number),
        _ => None,
    }
}

/// The place in the text that `value` gives for `what`; none for a place before the text.
pub(crate) fn place(what: &str, value: &HostValue) -> Result<Option<usize>, HostError> {
    whole(value)
        .map(|number| usize::try_from(number).ok())
        .ok_or_else(|| refused(what, value))
}

/// The text that `value` gives for `what`. VBA writes a whole number in decimal digits.
pub(crate) fn text(what: &str, value: &HostValue) -> Result<String, HostError> {
    match value {
        HostValue::Text(text) => Ok(text.clone()),
        _ => whole(value)
            .map(|number| number.to_string())
            .ok_or_else(|| refused(what, value)),
    }
}

/// The side to which `value` collapses a range for `what`: `wdCollapseEnd` (0), or
/// `wdCollapseStart` (1), which is also the default. Word has an error for another number.
pub(crate) fn side(what: &str, value: &HostValue) -> Result<RangeSide, HostError> {
    match (value, whole(value)) {
        (HostValue::Missing, _) | (_, Some(1)) => Ok(RangeSide::Start),
        (HostValue::Bool(false), _) | (_, Some(0)) => Ok(RangeSide::End),
        (HostValue::Bool(true), _) | (_, Some(_)) => Err(vba(4120, "Bad parameter")),
        _ => Err(refused(what, value)),
    }
}

/// Whether `value` is Word's `wdToggle`.
pub(crate) fn is_toggle(value: &HostValue) -> bool {
    whole(value) == Some(9_999_998)
}

/// The switch that `value` gives for `what`: a `Boolean`, or 0, 1 or -1 as Word's own constants
/// have it. The other numbers are not supported.
pub(crate) fn switch(what: &str, value: &HostValue) -> Result<bool, HostError> {
    match (value, whole(value)) {
        (HostValue::Bool(on), _) => Ok(*on),
        (_, Some(0)) => Ok(false),
        (_, Some(1 | -1)) => Ok(true),
        _ => Err(refused(what, value)),
    }
}
