//! The messages against the byte-exact vectors that the engine's own tests use, and against
//! wrong bytes.

use serde_json::Value;

use super::*;
use crate::value::Array2D;

const VECTORS: &str = include_str!("vectors.json");

fn vectors(list: &str) -> Vec<Value> {
    let all: Value = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(all["tlv_version"], VERSION);
    all[list].as_array().unwrap().clone()
}

fn bytes(vector: &Value) -> Vec<u8> {
    let hex = vector["hex"].as_str().unwrap();
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

fn integer<T: TryFrom<i64, Error: std::fmt::Debug>>(value: &Value) -> T {
    let number = value
        .as_i64()
        .unwrap_or_else(|| value.as_str().unwrap().parse().unwrap());
    T::try_from(number).unwrap()
}

fn handle(value: &Value) -> HostHandle {
    HostHandle {
        session_id: integer(&value["sessionId"]),
        object_id: integer(&value["objectId"]),
        generation: integer(&value["generation"]),
    }
}

fn list<T>(value: &Value, item: impl Fn(&Value) -> T) -> Vec<T> {
    value.as_array().unwrap().iter().map(item).collect()
}

fn host_value(json: &Value) -> HostValue {
    let value = &json["value"];
    match json["kind"].as_str().unwrap() {
        "empty" => HostValue::Empty,
        "null" => HostValue::Null,
        "nothing" => HostValue::Nothing,
        "missing" => HostValue::Missing,
        "bool" => HostValue::Bool(value.as_bool().unwrap()),
        "byte" => HostValue::Byte(integer(value)),
        "integer" => HostValue::Integer(integer(value)),
        "long" => HostValue::Long(integer(value)),
        "currency" => HostValue::Currency(integer(value)),
        "date" => HostValue::Date(value.as_f64().unwrap()),
        "single" => HostValue::Single(value.to_string().parse().unwrap()),
        "double" => HostValue::Double(value.as_f64().unwrap()),
        "string" => HostValue::Text(text(value)),
        "object" => HostValue::Object(handle(&json["handle"])),
        "array" => HostValue::Array(list(&json["items"], host_value)),
        "error" => HostValue::Error(integer(&json["code"])),
        "array2d" => HostValue::Array2D(
            Array2D::new(
                integer(&json["rows"]),
                integer(&json["cols"]),
                (integer(&json["lowerRow"]), integer(&json["lowerCol"])),
                list(&json["items"], host_value),
            )
            .unwrap(),
        ),
        other => panic!("the vectors hold the new kind {other}"),
    }
}

fn host_error(json: &Value) -> HostError {
    match json["kind"].as_str().unwrap() {
        "denied" => HostError::Denied(text(&json["message"])),
        "stale_handle" => HostError::StaleHandle,
        "vba" => HostError::Vba {
            number: integer(&json["number"]),
            message: text(&json["message"]),
        },
        other => panic!("the vectors hold the new error {other}"),
    }
}

/// The vectors of the messages that a session of this crate gets, and of the others.
fn step_messages() -> (Vec<Value>, Vec<Value>) {
    vectors("step_messages").into_iter().partition(|vector| {
        let kind = vector["expected"]["kind"].as_str().unwrap();
        !["file_request", "event_done"].contains(&kind)
    })
}

fn message(json: &Value) -> Message {
    let freed = list(&json["freed"], handle);
    let request = match json["kind"].as_str().unwrap() {
        "closed" => return Message::Closed { freed },
        "get_root" => Request::GetRoot(text(&json["name"])),
        "invoke" => {
            assert_eq!(json["invokeKind"], 1);
            Request::Invoke(Invocation {
                receiver: handle(&json["receiver"]),
                member: text(&json["member"]),
                kind: InvokeKind::PropertyGet,
                arguments: list(&json["args"], host_value),
            })
        }
        other => panic!("the vectors hold the new message {other}"),
    };
    Message::Request { freed, request }
}

#[test]
fn a_reply_has_the_bytes_of_the_engines_vectors() {
    let vectors = vectors("host_replies");
    assert_eq!(vectors.len(), 18);
    for vector in vectors {
        let reply = match vector["reply"].get("ok") {
            Some(value) => Ok(host_value(value)),
            None => Err(host_error(&vector["reply"]["err"])),
        };
        assert_eq!(
            encode_reply(&reply).unwrap(),
            bytes(&vector),
            "{}",
            vector["name"]
        );
    }
}

#[test]
fn the_arguments_of_an_event_have_the_bytes_of_the_engines_vectors() {
    for vector in vectors("event_args") {
        let arguments = list(&vector["args"], host_value);
        assert_eq!(encode_arguments(&arguments).unwrap(), bytes(&vector));
    }
}

#[test]
fn a_message_of_the_engines_vectors_reads() {
    let (read, others) = step_messages();
    assert_eq!((read.len(), others.len()), (3, 2));
    for vector in read {
        let expected = message(&vector["expected"]);
        assert_eq!(decode_message(&bytes(&vector)).unwrap(), expected);
    }
}

/// The engine asks for a file, or tells the end of an event in the middle of a run, only when
/// its host offers files or raises such an event.
#[test]
fn a_message_that_a_session_never_gets_is_refused() {
    let (_, others) = step_messages();
    for (vector, kind) in others.iter().zip([0x04, 0x05]) {
        assert_eq!(
            decode_message(&bytes(vector)),
            Err(WireError::UnknownTag(kind))
        );
    }
}

#[test]
fn a_message_that_is_cut_or_longer_is_refused() {
    for vector in step_messages().0 {
        let mut bytes = bytes(&vector);
        for end in 0..bytes.len() {
            assert_eq!(decode_message(&bytes[..end]), Err(WireError::Truncated));
        }
        bytes.push(0);
        assert_eq!(decode_message(&bytes), Err(WireError::TrailingBytes));
    }
}

/// The errors that no vector holds have the tags of the interface's description.
#[test]
fn the_other_errors_have_their_tags() {
    let encoded = |error| encode_reply(&Err(error)).unwrap();
    let name = || "n".to_owned();
    let expected = |tag| vec![1, 1, tag, 1, 0, 0, 0, b'n'];
    assert_eq!(encoded(HostError::UnknownRoot(name())), expected(3));
    assert_eq!(encoded(HostError::UnknownMember(name())), expected(4));
    assert_eq!(encoded(HostError::InvalidArguments(name())), expected(5));
}

/// A request with named arguments and the end of a run, which no vector holds, by the
/// interface's description.
#[test]
fn a_named_request_and_the_end_of_a_run_read() {
    let mut named = vec![1, 3, 0, 0, 0, 0];
    named.extend(7u64.to_le_bytes());
    named.extend([2, 0, 0, 0, 3, 0, 0, 0]);
    named.extend([1, 0, 0, 0, b'F', 0]);
    named.extend([1, 0, 0, 0, 0x0d]);
    named.extend([1, 0, 0, 0, 1, 0, 0, 0, b'W', 0x02, 1]);
    let receiver = HostHandle {
        session_id: 7,
        object_id: 2,
        generation: 3,
    };
    let invocation = Invocation {
        receiver,
        member: "F".to_owned(),
        kind: InvokeKind::Method,
        arguments: vec![HostValue::Missing],
    };
    let argument = NamedArgument {
        name: "W".to_owned(),
        value: HostValue::Bool(true),
    };
    assert_eq!(
        decode_message(&named),
        Ok(Message::Request {
            freed: Vec::new(),
            request: Request::InvokeNamed(invocation, vec![argument]),
        })
    );

    let mut finished = vec![1, 0x10, 1, 1];
    finished.extend(3i32.to_le_bytes());
    finished.extend(9u32.to_le_bytes());
    finished.extend(4608i32.to_le_bytes());
    finished.extend([1, 0, 0, 0, b'o', 1, 0, 0, 0, b'v', 1, 0, 0, 0, b'e']);
    finished.extend([0, 0, 0, 0, 1, 0, 0, 0, 0x0c]);
    finished.extend([0; 4]);
    assert_eq!(
        decode_message(&finished),
        Ok(Message::Finished(Finished {
            ended: true,
            value: Some((3, "v".to_owned())),
            error_line: 9,
            vba_error_number: 4608,
            output: "o".to_owned(),
            error_code: "e".to_owned(),
            freed: Vec::new(),
            arguments: vec![HostValue::Nothing],
        }))
    );
}

fn nested(depth: usize) -> HostValue {
    (0..depth).fold(HostValue::Empty, |value, _| HostValue::Array(vec![value]))
}

#[test]
fn a_value_past_a_limit_is_refused() {
    assert!(encode_reply(&Ok(nested(MAX_DEPTH))).is_ok());
    let deep = encode_reply(&Ok(nested(MAX_DEPTH + 1)));
    assert_eq!(deep, Err(WireError::TooDeep));
    let long = HostValue::Array(vec![HostValue::Empty; MAX_ARRAY_ITEMS + 1]);
    assert_eq!(encode_reply(&Ok(long)), Err(WireError::TooLong));
    let many = vec![HostValue::Empty; MAX_ARGUMENTS + 1];
    assert_eq!(encode_arguments(&many), Err(WireError::TooLong));
    let text = HostValue::Text("a".repeat(MAX_TEXT_BYTES + 1));
    assert_eq!(encode_reply(&Ok(text)), Err(WireError::TooLong));
    let items = vec![HostValue::Empty; MAX_ARRAY_ITEMS + 1];
    let wide = Array2D::new(1, 65_537, (0, 0), items).unwrap();
    let wide = encode_reply(&Ok(HostValue::Array2D(wide)));
    assert_eq!(wide, Err(WireError::TooLong));
}

/// The values of all arguments count together, and each array counts as one more.
#[test]
fn the_values_of_a_message_have_a_limit() {
    let array = |items| HostValue::Array(vec![HostValue::Empty; items]);
    let mut arguments = vec![array(MAX_ARRAY_ITEMS - 1), array(MAX_ARRAY_ITEMS - 1)];
    assert!(encode_arguments(&arguments).is_ok());
    arguments.push(HostValue::Empty);
    assert_eq!(encode_arguments(&arguments), Err(WireError::TooLong));
}

#[test]
fn an_array_of_rows_has_as_many_values_as_places() {
    let array = |rows, columns, lower, items| {
        Array2D::new(rows, columns, lower, vec![HostValue::Null; items])
    };
    assert!(array(2, 3, (0, -5), 6).is_some());
    assert!(array(1, 2, (i32::MAX, i32::MAX - 1), 2).is_some());
    assert!(array(1, 2, (0, i32::MAX), 2).is_none());
    assert!(array(2, 3, (0, 0), 5).is_none());
    assert!(array(0, 3, (0, 0), 0).is_none());
}

/// The end of a run whose first argument after the run has the bytes `value`.
fn finished_with(value: &[u8]) -> Vec<u8> {
    let mut bytes = vec![1, 0x10, 0, 0];
    bytes.extend([0; 12 + 12 + 4]);
    bytes.extend([1, 0, 0, 0]);
    bytes.extend(value);
    bytes.extend([0; 4]);
    bytes
}

/// The engine's vectors have a `Single` in a reply only.
#[test]
fn a_single_reads_as_it_is_written() {
    let bytes = finished_with(&[0x10, 0, 0, 0x50, 0xc0]);
    let Ok(Message::Finished(finished)) = decode_message(&bytes) else {
        panic!("no end of a run");
    };
    assert_eq!(finished.arguments, [HostValue::Single(-3.25)]);
    let short = decode_message(&finished_with(&[0x10]));
    assert_eq!(short, Err(WireError::Truncated));
}

#[test]
fn wrong_bytes_are_refused() {
    let error = |value: &[u8]| decode_message(&finished_with(value)).unwrap_err();
    assert_eq!(error(&[0x02, 2]), WireError::UnknownTag(2));
    assert_eq!(error(&[0x11]), WireError::UnknownTag(0x11));
    let array = |rows: u8, items: u8| [vec![0x0e, rows, 0, 0, 0], vec![1, 0, items, 0], vec![0; 8]];
    assert_eq!(error(&array(0, 0).concat()), WireError::Dimensions);
    assert_eq!(error(&array(1, 1).concat()), WireError::TooLong);
    assert_eq!(error(&[0x09, 1, 0, 0, 0, 0xff]), WireError::TextNotUtf8);
    assert_eq!(error(&[0x09, 0, 0, 0, 0x7f]), WireError::TooLong);
    assert_eq!(error(&[0x0b, 1, 0, 1, 0]), WireError::TooLong);
}

#[test]
fn a_deep_value_or_another_message_is_refused() {
    assert!(decode_message(&finished_with(&[0x02, 1])).is_ok());
    let deep = [0x0b, 1, 0, 0, 0].repeat(MAX_DEPTH + 1);
    assert_eq!(
        decode_message(&finished_with(&deep)),
        Err(WireError::TooDeep)
    );
    assert_eq!(decode_message(&[2, 1]), Err(WireError::Version(2)));
    assert_eq!(decode_message(&[1, 9]), Err(WireError::UnknownTag(9)));
}

#[test]
fn an_open_file_of_the_engine_is_refused() {
    let mut closed = vec![1, 0x11, 0, 0, 0, 0, 1, 0, 0, 0];
    closed.extend([0; 8]);
    assert_eq!(decode_message(&closed), Err(WireError::OpenFiles));
}

/// A count of 4 billion items in a short message ends at the message's end.
#[test]
fn a_wrong_count_costs_no_memory() {
    let bytes = [1, 0x11, 0xff, 0xff, 0xff, 0xff];
    assert_eq!(decode_message(&bytes), Err(WireError::Truncated));
}
