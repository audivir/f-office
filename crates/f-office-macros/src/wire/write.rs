//! The messages of the host.

use super::{
    MAX_ARGUMENTS, MAX_ARRAY_ITEMS, MAX_DEPTH, MAX_TEXT_BYTES, MAX_VALUES, Reply, VERSION,
    WireError, tag,
};
use crate::value::{Array2D, HostError, HostHandle, HostValue};

/// The message of the answer `reply` to a request.
///
/// # Errors
///
/// When a value of it breaks a limit of the form.
pub fn encode_reply(reply: &Reply) -> Result<Vec<u8>, WireError> {
    let mut out = vec![VERSION];
    match reply {
        Ok(value) => {
            out.push(0);
            put_value(&mut out, value, 0, &mut 0)?;
        }
        Err(error) => {
            out.push(1);
            put_error(&mut out, error)?;
        }
    }
    Ok(out)
}

/// The message of the arguments `arguments` of an event.
///
/// # Errors
///
/// When there are more than [`MAX_ARGUMENTS`], or a value breaks a limit of the form.
pub fn encode_arguments(arguments: &[HostValue]) -> Result<Vec<u8>, WireError> {
    let mut out = vec![VERSION];
    put_count(&mut out, arguments.len(), MAX_ARGUMENTS)?;
    let mut values = 0;
    for argument in arguments {
        put_value(&mut out, argument, 0, &mut values)?;
    }
    Ok(out)
}

/// Writes the number `count` of items that follow, at most `limit`.
fn put_count(out: &mut Vec<u8>, count: usize, limit: usize) -> Result<(), WireError> {
    if count > limit {
        return Err(WireError::TooLong);
    }
    let count = u32::try_from(count).map_err(|_| WireError::TooLong)?;
    out.extend(count.to_le_bytes());
    Ok(())
}

fn put_text(out: &mut Vec<u8>, text: &str) -> Result<(), WireError> {
    put_count(out, text.len(), MAX_TEXT_BYTES)?;
    out.extend(text.as_bytes());
    Ok(())
}

fn put_handle(out: &mut Vec<u8>, handle: HostHandle) {
    out.extend(handle.session_id.to_le_bytes());
    out.extend(handle.object_id.to_le_bytes());
    out.extend(handle.generation.to_le_bytes());
}

/// Writes `tag` and the bytes of a number.
fn put_number<const N: usize>(out: &mut Vec<u8>, tag: u8, bytes: [u8; N]) {
    out.push(tag);
    out.extend(bytes);
}

/// Writes `value`, which lies in `depth` arrays, after `values` other values of the message.
fn put_value(
    out: &mut Vec<u8>,
    value: &HostValue,
    depth: usize,
    values: &mut usize,
) -> Result<(), WireError> {
    if *values >= MAX_VALUES {
        return Err(WireError::TooLong);
    }
    *values += 1;
    match value {
        HostValue::Empty => out.push(tag::EMPTY),
        HostValue::Null => out.push(tag::NULL),
        HostValue::Nothing => out.push(tag::NOTHING),
        HostValue::Missing => out.push(tag::MISSING),
        HostValue::Bool(value) => put_number(out, tag::BOOL, [u8::from(*value)]),
        HostValue::Byte(value) => put_number(out, tag::BYTE, [*value]),
        HostValue::Integer(value) => put_number(out, tag::INTEGER, value.to_le_bytes()),
        HostValue::Long(value) => put_number(out, tag::LONG, value.to_le_bytes()),
        HostValue::Currency(value) => put_number(out, tag::CURRENCY, value.to_le_bytes()),
        HostValue::Date(value) => put_number(out, tag::DATE, value.to_le_bytes()),
        HostValue::Single(value) => put_number(out, tag::SINGLE, value.to_le_bytes()),
        HostValue::Double(value) => put_number(out, tag::DOUBLE, value.to_le_bytes()),
        HostValue::Text(text) => {
            out.push(tag::TEXT);
            put_text(out, text)?;
        }
        HostValue::Object(handle) => {
            out.push(tag::OBJECT);
            put_handle(out, *handle);
        }
        HostValue::Error(number) => put_number(out, tag::ERROR, number.to_le_bytes()),
        HostValue::Array(items) => {
            out.push(tag::ARRAY);
            put_count(out, items.len(), MAX_ARRAY_ITEMS)?;
            put_items(out, items, depth, values)?;
        }
        HostValue::Array2D(array) => {
            put_dimensions(out, array)?;
            put_items(out, array.items(), depth, values)?;
        }
    }
    Ok(())
}

/// Writes what stands before the values of `array`.
fn put_dimensions(out: &mut Vec<u8>, array: &Array2D) -> Result<(), WireError> {
    if array.items().len() > MAX_ARRAY_ITEMS {
        return Err(WireError::TooLong);
    }
    out.push(tag::ARRAY_2D);
    out.extend(array.rows().to_le_bytes());
    out.extend(array.columns().to_le_bytes());
    let (row, column) = array.lower();
    out.extend(row.to_le_bytes());
    out.extend(column.to_le_bytes());
    Ok(())
}

/// Writes the values `items` of an array that lies in `depth` others.
fn put_items(
    out: &mut Vec<u8>,
    items: &[HostValue],
    depth: usize,
    values: &mut usize,
) -> Result<(), WireError> {
    if depth >= MAX_DEPTH {
        return Err(WireError::TooDeep);
    }
    items
        .iter()
        .try_for_each(|item| put_value(out, item, depth + 1, values))
}

fn put_error(out: &mut Vec<u8>, error: &HostError) -> Result<(), WireError> {
    let (tag, text) = match error {
        HostError::StaleHandle => {
            out.push(0x02);
            return Ok(());
        }
        HostError::Vba { number, message } => {
            put_number(out, 0x06, number.to_le_bytes());
            return put_text(out, message);
        }
        HostError::Denied(message) => (0x01, message),
        HostError::UnknownRoot(name) => (0x03, name),
        HostError::UnknownMember(name) => (0x04, name),
        HostError::InvalidArguments(message) => (0x05, message),
    };
    out.push(tag);
    put_text(out, text)
}
