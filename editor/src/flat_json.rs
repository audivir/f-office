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
        while bytes
            .get(*idx)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            *idx += 1;
        }
    };
    skip_ws(&mut i);
    if bytes.get(i) != Some(&b'{') {
        return Err(format!("expected '{{' at byte {i}"));
    }
    i += 1;
    let mut pairs = Vec::new();
    skip_ws(&mut i);
    if bytes.get(i) == Some(&b'}') {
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
        if bytes.get(i) != Some(&b':') {
            return Err(format!("expected ':' after key {key:?} at byte {i}"));
        }
        i += 1;
        skip_ws(&mut i);
        let val = parse_json_string(input, &mut i)?;
        pairs.push((key, val));
        skip_ws(&mut i);
        let Some(&next) = bytes.get(i) else {
            return Err("unexpected EOF inside JSON object".to_owned());
        };
        match next {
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
    if bytes.get(*i) != Some(&b'"') {
        return Err(format!("expected '\"' at byte {}", *i));
    }
    *i += 1;
    let mut out = String::new();
    while let Some(&b) = bytes.get(*i) {
        if b == b'"' {
            *i += 1;
            return Ok(out);
        }
        if b == b'\\' {
            *i += 1;
            let Some(&esc) = bytes.get(*i) else {
                return Err("unterminated escape sequence".to_owned());
            };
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
                        if i.checked_add(2).and_then(|end| bytes.get(*i..end)) != Some(b"\\u") {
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
            let ch = input
                .get(*i..)
                .and_then(|rest| rest.chars().next())
                .ok_or_else(|| "unexpected EOF in string".to_owned())?;
            out.push(ch);
            *i += ch.len_utf8();
        }
    }
    Err("unterminated JSON string".to_owned())
}

fn parse_hex4(input: &str, i: &mut usize) -> Result<u16, String> {
    let Some(end) = i.checked_add(4) else {
        return Err("truncated \\uXXXX escape".to_owned());
    };
    let Some(hex) = input.get(*i..end) else {
        return Err("truncated or non-ASCII \\uXXXX escape".to_owned());
    };
    *i = end;
    u16::from_str_radix(hex, 16).map_err(|_| format!("invalid hex escape \\u{hex}"))
}

#[cfg(test)]
mod tests {
    use super::parse_flat_json_object;

    #[test]
    fn rejects_non_ascii_inside_unicode_escape_without_panicking() {
        let err = parse_flat_json_object(r#"{"k":"\u123é"}"#).expect_err("must return Err");
        assert!(err.contains("\\uXXXX"), "{err}");

        let err2 = parse_flat_json_object(r#"{"k":"\u12"}"#).expect_err("must return Err");
        assert!(err2.contains("invalid hex escape"), "{err2}");

        let err3 = parse_flat_json_object(r#"{"k":"\u12"#).expect_err("must return Err");
        assert!(err3.contains("\\uXXXX"), "{err3}");
    }

    #[test]
    fn decodes_valid_unicode_and_surrogate_pair_escapes() {
        let pairs =
            parse_flat_json_object(r#"{"a":"\u0041","b":"\uD83D\uDE00"}"#).expect("valid JSON");
        assert_eq!(
            pairs,
            vec![
                ("a".to_owned(), "A".to_owned()),
                ("b".to_owned(), "😀".to_owned()),
            ]
        );
    }
}
