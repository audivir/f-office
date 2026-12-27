//! The messages of the host.

use super::{
    MAX_ARGUMENTS, MAX_ARRAY_ITEMS, MAX_DEPTH, MAX_TEXT_BYTES, Reply, VERSION, WireError, tag,
};
use crate::value::{HostError, HostHandle, HostValue};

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
            put_value(&mut out, value, 0)?;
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
    for argument in arguments {
        put_value(&mut out, argument, 0)?;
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

/// Writes `value`, which lies in `depth` arrays.
fn put_value(out: &mut Vec<u8>, value: &HostValue, depth: usize) -> Result<(), WireError> {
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
        HostValue::Double(value) => put_number(out, tag::DOUBLE, value.to_le_bytes()),
        HostValue::Text(text) => {
            out.push(tag::TEXT);
            put_text(out, text)?;
        }
        HostValue::Object(handle) => {
            out.push(tag::OBJECT);
            put_handle(out, *handle);
        }
        HostValue::Array(items) => put_array(out, items, depth)?,
    }
    Ok(())
}

fn put_array(out: &mut Vec<u8>, items: &[HostValue], depth: usize) -> Result<(), WireError> {
    if depth >= MAX_DEPTH {
        return Err(WireError::TooDeep);
    }
    out.push(tag::ARRAY);
    put_count(out, items.len(), MAX_ARRAY_ITEMS)?;
    for item in items {
        put_value(out, item, depth + 1)?;
    }
    Ok(())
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
