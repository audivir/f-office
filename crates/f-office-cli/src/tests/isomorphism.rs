//! The command line and the MCP server are isomorphic: each tool is the command of the same
//! name, with the same parameters by name and by kind, and each command but those of the
//! process has a tool. The test reads both sides from their own definitions, so that a verb that
//! a change adds on both sides passes without a change here.

use std::any::TypeId;
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::PathBuf;

use clap::{Arg, ArgAction, CommandFactory as _};
use rmcp::model::Tool;
use serde_json::{Map, Value};

use crate::args::{Cli, PageRange, PageRegion};
use crate::mcp;

/// The commands without a tool, each with why.
const COMMANDS_WITHOUT_TOOL: [(&str, &str); 10] = [
    (
        "config",
        "it prints the configuration of one process, which the server takes at its start",
    ),
    (
        "skill",
        "it makes the skill of the command line, which a client of the server does not load",
    ),
    (
        "update",
        "it downloads and replaces the local foffice binary",
    ),
    (
        "desktop",
        "it launches the local F-Office desktop GUI application detached",
    ),
    (
        "macros",
        "it is a group of commands about macros, whose engine the server does not load",
    ),
    ("mcp", "it starts the server itself"),
    ("serve", "it starts the local live workspace server itself"),
    (
        "open",
        "it launches or connects to the local workspace server in a browser",
    ),
    (
        "link",
        "it prints a single-use browser pairing URL for a running serve session",
    ),
    (
        "help",
        "it prints the help of the commands, which the tools' descriptions give",
    ),
];

/// The options of the command line that no tool takes, each with why: the global options,
/// which the server takes once, at its start, for every call.
const OPTIONS_WITHOUT_PARAMETER: [(&str, &str); 8] = [
    (
        "format",
        "the output of the command line; a tool's result is always JSON, with its blocks",
    ),
    (
        "color",
        "terminal ANSI color for human-mode command-line output; a tool's result is always plain JSON",
    ),
    (
        "target",
        "a start option of the server, the same for every call",
    ),
    (
        "config",
        "a start option of the server, the same for every call",
    ),
    (
        "set",
        "a start option of the server, the same for every call",
    ),
    (
        "fonts",
        "a start option of the server, the same for every call",
    ),
    (
        "no_system_fonts",
        "a start option of the server, the same for every call",
    ),
    (
        "allow",
        "a start option of the server, which holds every path of every call",
    ),
];

/// The parameters that the two sides take in another form, each with its tool and why.
const OTHER_FORMS: [(&str, &str, &str); 1] = [(
    "edit",
    "edits",
    "the command line reads the edit list from a file or stdin, and a call holds the list itself",
)];

/// The kind of value of an option or a parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// A switch, or true or false.
    Boolean,
    /// A whole number.
    Integer,
    /// A text, such as a path, an address or a length.
    Text,
    /// A page or a range of pages: `3` or `2-4`, or `{"first": 2, "last": 4}`.
    Pages,
    /// A box in points on one page: `72,90,300,120`, or
    /// `{"left_pt": 72, "top_pt": 90, "width_pt": 300, "height_pt": 120}`.
    Region,
    /// A JSON list.
    List,
    /// One of the names.
    Choice(Vec<String>),
}

/// The kind of value of the option or argument `arg`.
fn option_kind(arg: &Arg) -> Kind {
    if matches!(arg.get_action(), ArgAction::SetTrue) {
        return Kind::Boolean;
    }
    let mut names: Vec<String> = (arg.get_possible_values().iter())
        .map(|value| value.get_name().to_owned())
        .collect();
    if !names.is_empty() {
        names.sort();
        return Kind::Choice(names);
    }
    let id = arg.get_value_parser().type_id();
    let is = |types: &[TypeId]| types.iter().any(|known| id == *known);
    if is(&[
        TypeId::of::<PathBuf>(),
        TypeId::of::<String>(),
        TypeId::of::<f_office::Length>(),
    ]) {
        Kind::Text
    } else if is(&[
        TypeId::of::<NonZeroU32>(),
        TypeId::of::<NonZeroUsize>(),
        TypeId::of::<usize>(),
        TypeId::of::<u32>(),
    ]) {
        Kind::Integer
    } else if is(&[TypeId::of::<PageRange>()]) {
        Kind::Pages
    } else if is(&[TypeId::of::<PageRegion>()]) {
        Kind::Region
    } else {
        panic!(
            "{}: this test does not know its kind of value: add it",
            arg.get_id()
        )
    }
}

/// The kind of value of the parameter of the JSON Schema `value`, in the input schema `root`.
fn parameter_kind(root: &Value, value: &Value) -> Kind {
    if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
        let target =
            (reference.trim_start_matches("#/").split('/')).fold(root, |at, step| &at[step]);
        return parameter_kind(root, target);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(options)) = value.get(key) {
            let mut names: Vec<String> = (options.iter())
                .filter_map(|option| option.get("const").and_then(Value::as_str))
                .map(str::to_owned)
                .collect();
            if names.len() == options.len() {
                names.sort();
                return Kind::Choice(names);
            }
            let kept: Vec<&Value> = (options.iter())
                .filter(|option| option.get("type").and_then(Value::as_str) != Some("null"))
                .collect();
            assert_eq!(kept.len(), 1, "{value}");
            return parameter_kind(root, kept[0]);
        }
    }
    if let Some(Value::Array(values)) = value.get("enum") {
        let mut names: Vec<String> = (values.iter())
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        names.sort();
        return Kind::Choice(names);
    }
    typed_kind(value)
}

/// The fields of a page region in JSON.
const REGION_FIELDS: [&str; 4] = ["left_pt", "top_pt", "width_pt", "height_pt"];

/// The kind of the JSON Schema `value` by its type, other than null, and its fields.
fn typed_kind(value: &Value) -> Kind {
    let types: Vec<&str> = match value.get("type") {
        Some(Value::String(kind)) => vec![kind.as_str()],
        Some(Value::Array(kinds)) => (kinds.iter())
            .filter_map(Value::as_str)
            .filter(|kind| *kind != "null")
            .collect(),
        _ => Vec::new(),
    };
    let has = |field: &str| value["properties"].get(field).is_some();
    match types.as_slice() {
        ["boolean"] => Kind::Boolean,
        ["integer"] => Kind::Integer,
        ["string"] => Kind::Text,
        ["array"] => Kind::List,
        ["object"] if has("first") && has("last") => Kind::Pages,
        ["object"] if REGION_FIELDS.iter().all(|field| has(field)) => Kind::Region,
        _ => panic!("{value}: this test does not know its kind of value: add it"),
    }
}

/// Whether `arg` is an option of clap's own, which prints the help or the version.
fn is_help(arg: &Arg) -> bool {
    matches!(
        arg.get_action(),
        ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong | ArgAction::Version
    )
}

/// The command tree of `foffice`, built, so that each command holds the global options.
fn built() -> clap::Command {
    let mut root = Cli::command();
    root.build();
    root
}

/// Checks that the input schema of `tool` has a parameter of the same name and kind for each
/// argument of `command` but the global options, and no other, each required when the argument
/// is.
#[track_caller]
fn same_parameters(tool: &Tool, command: &clap::Command) {
    let name = &*tool.name;
    let schema = Value::Object(Map::clone(&tool.input_schema));
    let properties = schema["properties"].as_object().unwrap();
    let required: Vec<&str> = (schema["required"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let arguments: BTreeMap<&str, &Arg> = (command.get_arguments())
        .filter(|arg| !arg.is_global_set() && !is_help(arg))
        .map(|arg| (arg.get_id().as_str(), arg))
        .collect();
    let mut parameters: Vec<&str> = properties.keys().map(String::as_str).collect();
    parameters.sort_unstable();
    assert_eq!(
        parameters,
        arguments.keys().copied().collect::<Vec<_>>(),
        "the parameters of the tool {name} and the arguments of its command"
    );
    for (&id, &arg) in &arguments {
        let other_form =
            (OTHER_FORMS.iter()).any(|(tool, parameter, _)| *tool == name && *parameter == id);
        if !other_form {
            assert_eq!(
                parameter_kind(&schema, &properties[id]),
                option_kind(arg),
                "{name} {id}"
            );
        }
        assert_eq!(
            required.contains(&id),
            arg.is_required_set(),
            "whether {name} needs {id}"
        );
    }
}

#[test]
fn leaves_out_of_the_tools_only_the_global_options() {
    let root = built();
    let globals: Vec<&str> = (root.get_arguments())
        .filter(|arg| arg.is_global_set() && !is_help(arg))
        .map(|arg| arg.get_id().as_str())
        .collect();
    let listed = OPTIONS_WITHOUT_PARAMETER.map(|(name, _)| name);
    assert_eq!(globals, listed);
}

#[test]
fn each_tool_is_the_command_of_its_name_with_the_same_parameters() {
    let root = built();
    for tool in mcp::tools() {
        let command = (root.find_subcommand(&*tool.name))
            .unwrap_or_else(|| panic!("the tool {} has no command of its name", tool.name));
        same_parameters(&tool, command);
    }
}

#[test]
fn each_command_but_those_of_the_process_has_a_tool() {
    let tools = mcp::tools();
    for command in built().get_subcommands() {
        let name = command.get_name();
        let without = (COMMANDS_WITHOUT_TOOL.iter()).any(|(command, _)| *command == name);
        assert_eq!(
            tools.iter().any(|tool| tool.name == name),
            !without,
            "whether the command {name} has a tool"
        );
    }
}
