//! Tests of `foffice skill`: the skill holds each command, argument and option of the command
//! tree, and `--outdir` writes it with the rule of files that exist.

use clap::{Arg, CommandFactory as _};

use super::{ErrorKind, foffice, has, text};
use crate::args::Cli;
use crate::skill::{commands, heading, typed};

/// The section of `skill` under the heading `heading`, up to the next heading.
fn section<'s>(skill: &'s str, heading: &str) -> &'s str {
    let start = skill
        .find(&format!("\n## {heading}\n"))
        .unwrap_or_else(|| panic!("the skill has no section {heading}"));
    let rest = &skill[start + 1..];
    let end = rest[3..].find("\n## ").map_or(rest.len(), |end| end + 3);
    &rest[..end]
}

/// Checks that `part` has a line for each argument and option of `args` but `--help` and
/// `--version`.
fn lists<'a>(part: &str, args: impl Iterator<Item = &'a Arg>) {
    for arg in
        args.filter(|arg| !arg.is_hide_set() && !matches!(arg.get_long(), Some("help" | "version")))
    {
        has(part, &format!("- `{}`", typed(arg)));
    }
}

#[test]
fn holds_each_command_argument_and_option_of_the_tree() {
    let ran = foffice(&["skill"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let mut root = Cli::command();
    root.build();
    lists(
        section(&ran.stdout, "Options of every command"),
        root.get_arguments(),
    );
    let names: Vec<String> = commands(&root).into_iter().map(heading).collect();
    let mut expected = vec![
        "new", "convert", "read", "edit", "redline", "check", "diff", "config", "skill", "report",
        "update", "desktop",
    ];
    if cfg!(feature = "macros") {
        expected.insert(6, "macros inspect");
        expected.insert(7, "macros run");
    }
    if cfg!(feature = "mcp") {
        expected.push("mcp");
    }
    if cfg!(feature = "serve") {
        expected.push("serve");
        expected.push("open");
        expected.push("link");
    }
    let expected: Vec<String> = (expected.into_iter())
        .map(|name| format!("foffice {name}"))
        .collect();
    assert_eq!(names, expected);
    for command in commands(&root) {
        let part = section(&ran.stdout, &heading(command));
        has(part, &format!("Usage: `{} ", heading(command)));
        lists(
            part,
            command.get_arguments().filter(|arg| !arg.is_global_set()),
        );
    }
    assert_eq!(ran.stdout.matches("\n## foffice ").count(), names.len());
}

#[test]
fn starts_with_its_front_matter_and_keeps_the_notes_of_the_help() {
    let ran = foffice(&["skill"]);
    assert!(
        ran.stdout
            .starts_with("---\nname: foffice\ndescription: \"The Swiss Army knife for DOCX files"),
        "{}",
        ran.stdout
    );
    has(&ran.stdout, "against Microsoft Word.\"\n---\n\n# foffice ");
    has(&ran.stdout, "\n## Quick command index\n");
    has(&ran.stdout, "| `foffice report` |");
    has(&ran.stdout, "\n## Common workflows\n");
    let new = section(&ran.stdout, "foffice new");
    has(
        new,
        "- `--page <PAGE>` (one of a4, letter; default a4): The size of the paper\n",
    );
    has(new, "- `--margins <LENGTH>` (default 1in): ");
    has(
        &ran.stdout,
        "- `--format <FORMAT>` (one of human, agent, json, quiet): The output",
    );
    let diff = section(&ran.stdout, "foffice diff");
    has(diff, "- `<BEFORE>`: The DOCX file before\n");
    has(diff, "- `--dpi <DPI>` (default 96): ");
    has(
        diff,
        "- `--overwrite`: Overwrite region images that exist\n",
    );
    has(diff, "```text\ndiff lays out both files");
    has(
        section(&ran.stdout, "foffice edit"),
        "\n  {\"op\": \"replace\", \"at\": \"p12\", \"text\": ",
    );
    let notes = section(&ran.stdout, "Notes of every command");
    has(notes, "```text\nAddresses:\n");
    has(notes, "  14  edit-not-made");
    assert!(ran.stdout.ends_with("```\n"), "{}", ran.stdout);
    has(&ran.stderr, "next: foffice skill --outdir .agents/skills\n");
}

#[test]
fn writes_the_skill_into_a_folder_once_and_again_only_with_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let skills = dir.path().join("skills");
    let printed = foffice(&["skill"]).stdout;
    let wrote = foffice(&["skill", "--outdir", text(&skills)]);
    assert_eq!(wrote.code, 0, "{}", wrote.stderr);
    let file = skills.join("foffice").join("SKILL.md");
    assert_eq!(wrote.stdout, format!("{}\n", file.display()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), printed);
    let again = foffice(&["skill", "--outdir", text(&skills)]);
    assert_eq!(
        again.code,
        ErrorKind::OutputExists.code(),
        "{}",
        again.stderr
    );
    has(&again.stderr, "pass --overwrite");
    let overwritten = foffice(&["skill", "--outdir", text(&skills), "--overwrite"]);
    assert_eq!(overwritten.code, 0, "{}", overwritten.stderr);
    let forced = foffice(&["skill", "--outdir", text(&skills), "--force"]);
    assert_eq!(forced.code, 0, "{}", forced.stderr);
    let alone = foffice(&["skill", "--overwrite"]);
    assert_eq!(alone.code, ErrorKind::Usage.code(), "{}", alone.stderr);
}

#[test]
fn gives_the_skill_and_its_file_as_json_and_tab_separated_values() {
    let printed = foffice(&["skill", "--format", "json"]);
    let value: serde_json::Value = serde_json::from_str(&printed.stdout).unwrap();
    let skill = value["skill"].as_str().unwrap();
    assert!(skill.starts_with("---\nname: foffice\n"), "{skill}");
    let dir = tempfile::tempdir().unwrap();
    let wrote = foffice(&["skill", "--outdir", text(dir.path()), "--format", "agent"]);
    assert_eq!(wrote.code, 0, "{}", wrote.stderr);
    let file = dir.path().join("foffice").join("SKILL.md");
    assert_eq!(wrote.stdout, format!("path\n{}\n", file.display()));
    let quiet = foffice(&[
        "skill",
        "--outdir",
        text(dir.path()),
        "--overwrite",
        "--format",
        "json",
    ]);
    let value: serde_json::Value = serde_json::from_str(&quiet.stdout).unwrap();
    assert_eq!(value["files"][0]["path"], text(&file));
}
