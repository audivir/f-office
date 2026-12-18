//! Minimal strict RFC 8259 parser for flat JSON objects (`{ "key": "value", ... }`), shared
//! between `editor/build.rs` and `editor/src/i18n.rs` with zero extra build dependencies.

/// Parses a flat JSON object mapping string keys to string values.
///
/// # Errors
///
/// Returns a descriptive syntax error when the input is not a valid flat JSON string object.
pub fn parse_flat_json_object(input: &str) -> Result<Vec<(String, String)>, String> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let skip_ws = |idx: &mut usize| {
        while *idx < bytes.len() && matches!(bytes[*idx], b' ' | b'\t' | b'\r' | b'\n') {
            *idx += 1;
        }
    };
    skip_ws(&mut i);
    if i >= bytes.len() || bytes[i] != b'{' {
        return Err(format!("expected '{{' at byte {i}"));
    }
    i += 1;
    let mut pairs = Vec::new();
    skip_ws(&mut i);
    if i < bytes.len() && bytes[i] == b'}' {
        i += 1;
        skip_ws(&mut i);
        if i != bytes.len() {
            return Err(format!("trailing bytes after JSON object at byte {i}"));
        }
        return Ok(pairs);
    }
    loop {
        skip_ws(&mut i);
        let key = parse_json_string(input, &mut i)?;
        skip_ws(&mut i);
        if i >= bytes.len() || bytes[i] != b':' {
            return Err(format!("expected ':' after key {key:?} at byte {i}"));
        }
        i += 1;
        skip_ws(&mut i);
        let val = parse_json_string(input, &mut i)?;
        pairs.push((key, val));
        skip_ws(&mut i);
        if i >= bytes.len() {
            return Err("unexpected EOF inside JSON object".to_owned());
        }
        match bytes[i] {
            b',' => i += 1,
            b'}' => {
                i += 1;
                break;
            }
            other => {
                return Err(format!(
                    "expected ',' or '}}' at byte {i}, got {:?}",
                    other as char
                ));
            }
        }
    }
    skip_ws(&mut i);
    if i != bytes.len() {
        return Err(format!("trailing bytes after JSON object at byte {i}"));
    }
    Ok(pairs)
}

fn parse_json_string(input: &str, i: &mut usize) -> Result<String, String> {
    let bytes = input.as_bytes();
    if *i >= bytes.len() || bytes[*i] != b'"' {
        return Err(format!("expected '\"' at byte {}", *i));
    }
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' {
            *i += 1;
            return Ok(out);
        }
        if b == b'\\' {
            *i += 1;
            if *i >= bytes.len() {
                return Err("unterminated escape sequence".to_owned());
            }
            let esc = bytes[*i];
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let code = parse_hex4(input, i)?;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if *i + 6 > bytes.len() || &bytes[*i..*i + 2] != b"\\u" {
                            return Err("unpaired high UTF-16 surrogate".to_owned());
                        }
                        *i += 2;
                        let low = parse_hex4(input, i)?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return Err("invalid low UTF-16 surrogate".to_owned());
                        }
                        let scalar = 0x10000
                            + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                        let ch = char::from_u32(scalar)
                            .ok_or_else(|| "invalid Unicode scalar".to_owned())?;
                        out.push(ch);
                    } else {
                        let ch = char::from_u32(u32::from(code))
                            .ok_or_else(|| "invalid Unicode scalar".to_owned())?;
                        out.push(ch);
                    }
                }
                other => return Err(format!("unknown escape \\{}", other as char)),
            }
        } else {
            let ch = input[*i..]
                .chars()
                .next()
                .ok_or_else(|| "unexpected EOF in string".to_owned())?;
            out.push(ch);
            *i += ch.len_utf8();
        }
    }
    Err("unterminated JSON string".to_owned())
}

fn parse_hex4(input: &str, i: &mut usize) -> Result<u16, String> {
    if *i + 4 > input.len() {
        return Err("truncated \\uXXXX escape".to_owned());
    }
    let hex = &input[*i..*i + 4];
    *i += 4;
    u16::from_str_radix(hex, 16).map_err(|_| format!("invalid hex escape \\u{hex}"))
}
