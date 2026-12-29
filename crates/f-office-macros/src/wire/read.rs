//! The messages of the engine.

use super::{
    Finished, Invocation, MAX_ARRAY_ITEMS, MAX_DEPTH, MAX_TEXT_BYTES, Message, Request, VERSION,
    WireError, tag,
};
use crate::value::{Array2D, HostHandle, HostValue, InvokeKind, NamedArgument};

/// The message of the engine that `bytes` hold.
///
/// # Errors
///
/// When the bytes are not exactly one message.
pub fn decode_message(bytes: &[u8]) -> Result<Message, WireError> {
    let mut reader = Reader(bytes);
    let version = reader.byte()?;
    if version != VERSION {
        return Err(WireError::Version(version));
    }
    let message = reader.message()?;
    if reader.0.is_empty() {
        Ok(message)
    } else {
        Err(WireError::TrailingBytes)
    }
}

/// The bytes that are left. Each item of a list takes at least one of them, and a list grows
/// only as its items are read, so a wrong count costs no memory.
struct Reader<'b>(&'b [u8]);

impl<'b> Reader<'b> {
    fn take(&mut self, count: usize) -> Result<&'b [u8], WireError> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(WireError::Truncated)?;
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (taken, rest) = self.0.split_first_chunk().ok_or(WireError::Truncated)?;
        self.0 = rest;
        Ok(*taken)
    }

    fn byte(&mut self) -> Result<u8, WireError> {
        self.array().map(u8::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Result<i32, WireError> {
        self.array().map(i32::from_le_bytes)
    }

    fn count(&mut self) -> Result<usize, WireError> {
        usize::try_from(self.u32()?).map_err(|_| WireError::TooLong)
    }

    fn switch(&mut self) -> Result<bool, WireError> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(WireError::UnknownTag(other)),
        }
    }

    fn text(&mut self) -> Result<String, WireError> {
        let length = self.count()?;
        if length > MAX_TEXT_BYTES {
            return Err(WireError::TooLong);
        }
        let text = std::str::from_utf8(self.take(length)?).map_err(|_| WireError::TextNotUtf8)?;
        Ok(text.to_owned())
    }

    /// A list of the items that `item` reads, after their number.
    fn list<T>(
        &mut self,
        mut item: impl FnMut(&mut Self) -> Result<T, WireError>,
    ) -> Result<Vec<T>, WireError> {
        let count = self.count()?;
        (0..count).map(|_| item(self)).collect()
    }

    fn handle(&mut self) -> Result<HostHandle, WireError> {
        Ok(HostHandle {
            session_id: self.array().map(u64::from_le_bytes)?,
            object_id: self.u32()?,
            generation: self.u32()?,
        })
    }

    fn handles(&mut self) -> Result<Vec<HostHandle>, WireError> {
        self.list(Self::handle)
    }

    fn values(&mut self) -> Result<Vec<HostValue>, WireError> {
        self.list(|reader| reader.value(0))
    }

    /// A value that lies in `depth` arrays.
    fn value(&mut self, depth: usize) -> Result<HostValue, WireError> {
        Ok(match self.byte()? {
            tag::EMPTY => HostValue::Empty,
            tag::NULL => HostValue::Null,
            tag::NOTHING => HostValue::Nothing,
            tag::MISSING => HostValue::Missing,
            tag::BOOL => HostValue::Bool(self.switch()?),
            tag::BYTE => HostValue::Byte(self.byte()?),
            tag::INTEGER => HostValue::Integer(self.array().map(i16::from_le_bytes)?),
            tag::LONG => HostValue::Long(self.i32()?),
            tag::CURRENCY => HostValue::Currency(self.array().map(i64::from_le_bytes)?),
            tag::DATE => HostValue::Date(self.array().map(f64::from_le_bytes)?),
            tag::SINGLE => HostValue::Single(self.array().map(f32::from_le_bytes)?),
            tag::DOUBLE => HostValue::Double(self.array().map(f64::from_le_bytes)?),
            tag::TEXT => HostValue::Text(self.text()?),
            tag::OBJECT => HostValue::Object(self.handle()?),
            tag::ARRAY => self.items(depth)?,
            tag::ARRAY_2D => self.table(depth)?,
            tag::ERROR => HostValue::Error(self.i32()?),
            other => return Err(WireError::UnknownTag(other)),
        })
    }

    fn items(&mut self, depth: usize) -> Result<HostValue, WireError> {
        if depth >= MAX_DEPTH {
            return Err(WireError::TooDeep);
        }
        let mut ahead = Reader(self.0);
        if ahead.count()? > MAX_ARRAY_ITEMS {
            return Err(WireError::TooLong);
        }
        self.list(|reader| reader.value(depth + 1))
            .map(HostValue::Array)
    }

    /// An array of rows and columns that lies in `depth` arrays.
    fn table(&mut self, depth: usize) -> Result<HostValue, WireError> {
        if depth >= MAX_DEPTH {
            return Err(WireError::TooDeep);
        }
        let (rows, columns) = (self.u32()?, self.u32()?);
        let lower = (self.i32()?, self.i32()?);
        let count = usize::try_from(u64::from(rows) * u64::from(columns))
            .ok()
            .filter(|count| *count <= MAX_ARRAY_ITEMS)
            .ok_or(WireError::TooLong)?;
        let items = (0..count)
            .map(|_| self.value(depth + 1))
            .collect::<Result<_, _>>()?;
        Array2D::new(rows, columns, lower, items)
            .map(HostValue::Array2D)
            .ok_or(WireError::Dimensions)
    }

    /// The list of the engine's open files, which must be empty: a session offers no files.
    fn no_files(&mut self) -> Result<(), WireError> {
        match self.u32()? {
            0 => Ok(()),
            _ => Err(WireError::OpenFiles),
        }
    }

    fn message(&mut self) -> Result<Message, WireError> {
        match self.byte()? {
            0x01 => self.request(|reader| reader.text().map(Request::GetRoot)),
            0x02 => self.request(|reader| reader.invocation().map(Request::Invoke)),
            0x03 => self.request(|reader| {
                let invocation = reader.invocation()?;
                let named = reader.list(Self::named_argument)?;
                Ok(Request::InvokeNamed(invocation, named))
            }),
            0x10 => self.finished().map(Message::Finished),
            0x11 => {
                let freed = self.handles()?;
                self.no_files()?;
                Ok(Message::Closed { freed })
            }
            other => Err(WireError::UnknownTag(other)),
        }
    }

    /// A request whose fields after the freed objects `fields` reads.
    fn request(
        &mut self,
        fields: impl FnOnce(&mut Self) -> Result<Request, WireError>,
    ) -> Result<Message, WireError> {
        let freed = self.handles()?;
        let request = fields(self)?;
        Ok(Message::Request { freed, request })
    }

    fn invocation(&mut self) -> Result<Invocation, WireError> {
        Ok(Invocation {
            receiver: self.handle()?,
            member: self.text()?,
            kind: self.invoke_kind()?,
            arguments: self.values()?,
        })
    }

    fn invoke_kind(&mut self) -> Result<InvokeKind, WireError> {
        match self.byte()? {
            0 => Ok(InvokeKind::Method),
            1 => Ok(InvokeKind::PropertyGet),
            2 => Ok(InvokeKind::PropertyLet),
            3 => Ok(InvokeKind::PropertySet),
            other => Err(WireError::UnknownTag(other)),
        }
    }

    fn named_argument(&mut self) -> Result<NamedArgument, WireError> {
        Ok(NamedArgument {
            name: self.text()?,
            value: self.value(0)?,
        })
    }

    fn finished(&mut self) -> Result<Finished, WireError> {
        let ended = self.switch()?;
        let has_value = self.switch()?;
        let value_type = self.i32()?;
        let error_line = self.u32()?;
        let vba_error_number = self.i32()?;
        let output = self.text()?;
        let value_text = self.text()?;
        let finished = Finished {
            ended,
            value: has_value.then_some((value_type, value_text)),
            error_line,
            vba_error_number,
            output,
            error_code: self.text()?,
            freed: self.handles()?,
            arguments: self.values()?,
        };
        self.no_files()?;
        Ok(finished)
    }
}
