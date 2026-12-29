//! The arguments of `foffice`, its help texts with their examples, and the typed values that
//! its options take: the target, the pages and the resolution of page images.

use std::fmt;
use std::io::Write;
use std::num::{NonZeroU32, NonZeroUsize};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::str::FromStr;

use clap::builder::{PossibleValuesParser, TypedValueParser as _};
use clap::{Args, Parser, Subcommand, ValueEnum};
use f_office::{Address, Length, Target};
use serde::Serialize;

use crate::Environment;
use crate::color::{ColorChoice, clap_styles};
use crate::context::GlobalOptions;
use crate::failure::{ErrorKind, Failure};
use crate::output::Format;

/// Concise examples shown after bare `foffice` and `foffice -h`.
const MAIN_AFTER_SHORT_HELP: &str = "\
Examples:
  foffice convert report.docx --to pdf --outdir out
  foffice read report.docx
  foffice diff v1.docx v2.docx --pages 1-3
  foffice report.docx
  foffice check report.docx

Run `foffice --help` for addresses, output formats, fonts, and exit codes,
or `foffice <COMMAND> --help` for command details.";

/// Detailed reference shown after `foffice --help` and included in `foffice skill`.
const MAIN_AFTER_LONG_HELP: &str = "\
Addresses:
  An address names a paragraph or a table of the body. Each number counts from 1 among the
  paragraphs (p), the tables (t), the rows (r) or the cells (c) of one place:
    p12            the twelfth paragraph of the body
    t2             the second table of the body
    t2/r4/c1       the first cell of the fourth row of that table
    t2/r4/c1/p1    the first paragraph of that cell; a cell holds tables too (t2/r4/c1/t1/r1/c1/p1)
  Grammar: block = \"p\" N | \"t\" N [\"/r\" N [\"/c\" N [\"/\" block]]], with N a number from 1.

Pages count from 1 in every option and output of foffice.

Output (--format):
  human   readable lines; the default when no agent runs the command
  agent   tab-separated values with a header line, nothing cut; the default when one of the
          variables CLAUDECODE, CLAUDE_CODE, CODEX_SANDBOX, CURSOR_AGENT, OPENCODE,
          PI_CODING_AGENT, WINDSURF_AGENT, GEMINI_CLI or AI_AGENT is set
  json    one JSON value on stdout; warnings and errors as JSON lines on stderr
  quiet   only the names: one address or one written file on each line; no hints or warnings
  Data goes to stdout. Hints, warnings and errors go to stderr. In the text of human and agent
  output, a backslash is written \\\\, a tab \\t, a line break \\n and a carriage return \\r, so
  that each block takes one line.

Color (--color):
  auto    color on interactive terminals; honors NO_COLOR, CLICOLOR, and CLICOLOR_FORCE (default)
  always  force ANSI color in human output and help, even when piped
  never   disable all ANSI escape sequences
  Machine formats (--format agent, json, quiet) and `foffice skill` output never emit ANSI escapes.

Fonts:
  The pages are Word's pages only with the target's fonts. foffice adds the fonts of each
  --fonts folder first, then those of the system's font folders, with their subfolders; links
  to folders are not followed. Then it adds the open fonts where the folders lack them, which
  draw Arial, Arial Narrow, Arial Black, Times New Roman, Calibri, Cambria, Cambria Math, Aptos,
  Aptos Display, Courier New, Georgia, Segoe UI, Comic Sans MS, Tahoma, Verdana and Leelawadee UI
  with their widths, and the symbol fonts with their widths and other symbols. Each font that
  the document asks for and another font draws gives a warning (font-substituted), and so does
  each font file that does not load.

Exit codes:
  0   success
  1   pages-differ: foffice diff found a page that changed, was added or was removed;
      file-has-errors: foffice check found a finding that is an error
  2   usage: an unknown option or a wrong value, such as a page range, an address or a key
      of the configuration
  3   input-unreadable: the input file cannot be read
  4   not-docx: the file is not a DOCX package, or its content cannot be laid out
  5   no-fonts: no font file was found in the font folders, in a build without the open fonts
  6   font-folder: a folder of --fonts cannot be read
  7   output-exists: an output file exists, and --overwrite is not given
  8   output-unwritable: an output file or folder cannot be written
  9   page-out-of-range: --pages names a page past the last page
  10  address-not-found: --at names a block that the body does not have
  11  render: the PDF file or a page image cannot be made
  12  target: the target's profile or font environment does not read, a fault of foffice
  13  edit-list: the edit list is not JSON, or an entry of it is not an edit
  14  edit-not-made: an edit does not fit the file, or the edited file does not open in F-Office
  15  limit-exceeded: a call asks for more than a named limit, such as --dpi above 600
  16  path-not-allowed: a path lies outside the folders of --allow
  17  network: a network request, Fidelity Check reply, or release download failed
  18  macros: the macro engine cannot be loaded, it cannot read the macros of the file, or a
      macro stopped with an error or at a limit

Configuration:
  The configuration is the setup of Word's machine that changes its pages: the target, the
  printer, the time zone, the separators of numbers and the fonts. Each value comes from the
  target's profile unless --target, the --config file or a --set changes it, in that order;
  foffice config prints each value and where it comes from, and foffice config --help lists
  the keys.

Examples:
  foffice new report.docx --page letter
  foffice convert report.docx --to pdf --outdir out
  foffice convert report.docx --to pdf --set printer.dots_per_inch=1200
  foffice convert report.docx --to png --pages 2-3 --dpi 96
  foffice read report.docx
  foffice read report.docx --at t2 --format json
  foffice read report.docx --part word/document.xml --at 'w:document/w:body/w:p[3]'
  foffice read report.docx --revisions --comments --format json
  foffice edit report.docx edits.json --track-changes --author \"Ann\" --out report-2.docx
  foffice redline v1.docx v2.docx --author \"Ann\" --out redline.docx
  foffice check report-2.docx
  foffice diff report.docx report-2.docx --pages 2-3
  foffice report report.docx --pages 2 --note \"Table wraps early\" --wait
  foffice report.docx
  foffice desktop
  foffice config --config my-office.toml
  foffice skill --outdir .agents/skills
  foffice update --check";

/// The text after the help of `foffice new`.
const NEW_AFTER_HELP: &str = "\
The new file holds one empty paragraph in one section, with the page's size, its side and its
margins, and the header and footer half an inch from the edges. Its text is 11 pt Arial, and it
has the styles Normal, Title, Heading1 to Heading3, Caption, ListParagraph and TableGrid, a
bullet list (w:numId 1) and a numbered list (w:numId 2), and compatibility mode 15. No file is
written when FILE exists, unless --overwrite.

Examples:
  foffice new report.docx
  foffice new letter.docx --page letter --margins 2.5cm
  foffice new wide.docx --landscape --overwrite";

/// The text after the help of `foffice convert`.
const CONVERT_AFTER_HELP: &str = "\
A PDF file holds every page, and its name is the input's name with .pdf unless --out names the
file. Pass several files or folders to convert a batch into --outdir in parallel (--jobs N),
preserving folder structure and skipping temporary ~$ lock files. Page images are PNG files, one
for each page, named NAME-N.png with the page's number from 1, padded with zeros to the digits of
the last page. With --region, the image of the one page of --pages shows only that box, in
points from the page's top left corner. No file is written when one of them exists, unless
--overwrite.

Examples:
  foffice convert report.docx --to pdf --outdir out
  foffice convert a.docx b.docx reports/ --to pdf --outdir out --jobs 4
  foffice convert report.docx --to pdf --out out/report.pdf --markup all-markup
  foffice convert report.docx --to png --pages 3
  foffice convert report.docx --to png --pages 2-4 --dpi 150 --outdir pages --overwrite
  foffice convert report.docx --to png --pages 3 --region 72,90,300,120 --dpi 300";

/// The text after the help of `foffice read`.
const READ_AFTER_HELP: &str = "\
Each line is a paragraph or a table, in the order of the document: those of the body, then
those of each header (h1, h2, ...) and of each footer (f1, ...), with its address, the path of its
element in its part, its kind, the pages that its lines lie on, its paragraph style, its text,
the part that holds it when that is not word/document.xml, and its formatting: what Word's
formatting panes report after the styles, the list and the own properties, where it differs from
the defaults that the json format gives (a paragraph of the default style without properties of
its own), with a list's label as Word shows it and the number of runs whose font differs. The
paragraphs of a table's cells follow the table. Tabs show as \\t and line breaks as \\n; a field
that Word computes, such as the page number, shows as {PAGE} or {NUMPAGES}, a note's reference as
{FOOTNOTE} or {ENDNOTE}, and a picture or a drawing as {PICTURE}, {OBJECT} or {DRAWING}. Notes
and text boxes are not listed yet.

With --part, --at is a path in that part, as an operation names it and as the lines give it for
word/document.xml, and read prints each node that it matches as an expect takes it: an element's
XML as the part holds it, an attribute's value or an element's text. A step without [N] or
[@name='value'] matches every child of its name, and // in place of / matches at any depth, so
a path can match several nodes: then read prints each one's own path before it, the path that an
operation's at takes. An operation's at must match exactly one node.

Examples:
  foffice read report.docx
  foffice read report.docx --at p12
  foffice read report.docx --at t2/r4 --format agent
  foffice read report.docx --at h1/p1 --format json
  foffice read report.docx --format json --fonts fonts --no-system-fonts
  foffice read report.docx --part word/styles.xml --at \"w:styles/w:style[@w:styleId='Heading1']\"
  foffice read report.docx --part word/document.xml --at w:document//w:drawing --format agent
  foffice read report.docx --revisions --comments --format json";

/// The text after the help of `foffice edit`.
const EDIT_AFTER_HELP: &str = "\
The edit list is a JSON list of patch operations after XML Patch (RFC 5261), made all or none:
when one operation fails, nothing is written. Each target names the file as it was before the
list, so addresses and paths do not move.

  op       add, replace or remove
  part     the part, such as word/styles.xml; the main document part when it is left out
  at       an address that foffice read prints, such as p12 or t2/r4/c1/p1, or a path from the
           part's root element, such as w:document/w:body/w:p[3]/w:pPr/w:jc/@w:val: each step a
           name with an optional [N], from 1 among the siblings of that name, or
           [@prefix:name='value'], with the prefixes that the root element declares; an
           attribute (@prefix:name) or text() may end it; leave at out to change a whole part
  text     a range of the paragraph's text, which it holds once, also across runs
  pos      before, after, prepend or append, for add
  value    the new content: XML for an element or a part, plain text for an attribute, a text
           node or a range of text
  file     the path of a part's new content, such as a picture
  comment  {author, initials, date, value}: a comment on the paragraph or on its range of
           text; the author is --author when it is left out
  inline   {file, descr, cx, cy}: a picture in line with the text, before or after a block in
           a paragraph of its own, or at the start or the end of a paragraph; cx and cy are
           lengths such as 12cm, 4in or 200pt, or EMUs, and the other keeps the aspect; with
           neither, the picture takes its own size, no wider than the text column
  expect   the element, the attribute or the text as it is now; required to replace or remove
           an element; foffice read FILE --part PART --at PATH prints it
  rel      {from, id}: the relationship to a new part, from the part from with the ID id,
           which no relationship of that part has

  {\"op\": \"replace\", \"at\": \"p12\", \"text\": \"30 days\", \"value\": \"45 days\"}
  {\"op\": \"replace\", \"at\": \"w:document/w:body/w:p[3]/w:pPr/w:jc/@w:val\", \"value\": \"center\"}
  {\"op\": \"add\", \"at\": \"p12\", \"pos\": \"after\", \"value\": \"<w:p><w:r><w:t>New.</w:t></w:r></w:p>\"}
  {\"op\": \"remove\", \"at\": \"t2/r4\", \"expect\": \"<w:tr>...</w:tr>\"}
  {\"op\": \"add\", \"at\": \"p12\", \"text\": \"45 days\", \"comment\": {\"author\": \"Ann\", \"value\": \"Was 30.\"}}
  {\"op\": \"add\", \"at\": \"p4\", \"pos\": \"after\", \"inline\": {\"file\": \"chart.png\", \"descr\": \"Sales\", \"cx\": \"12cm\"}}
  {\"op\": \"add\", \"part\": \"word/header1.xml\", \"value\": \"<w:hdr ...>...</w:hdr>\", \"rel\": {\"from\": \"word/document.xml\", \"id\": \"rIdH1\"}}

A range of text across a tab, a break, a field code or an equation, or across the edge of a
hyperlink, a content control or a field, is an error, and new text takes the formatting of the
run that it joins. An expect equals the node by namespace: names by their URI, attributes in
any order, text exactly. An operation that changes a node conflicts with every other operation
on it or inside it; several adds at one place keep the order of the list. Pass --track-changes
with --author to record content edits as tracked revisions (w:ins/w:del), and use op \"accept\" or
\"reject\" with at \"revision:<id>\" or \"revisions\", or \"comment:<id>\" to reply, resolve or delete
comments. A remove of a part also removes its content type and the relationships to it.

After the edits, foffice lays out the new file and prints the pages whose display list changed,
the pages added and removed, and each new warning. When the new file has more errors of the
package check (foffice check) of one kind in one part than the file before, or does not open in
F-Office, nothing is written. When the operations change blocks in a way that F-Office knows,
the new file must also have the text blocks that they make. --out is written through a temporary file
and a rename, and --dry-run makes the same checks without writing.

Examples:
  foffice read report.docx --part word/document.xml --at 'w:document/w:body/w:p[3]'
  foffice edit report.docx edits.json --dry-run
  foffice edit report.docx edits.json --out report-2.docx
  foffice edit report.docx - --out report.docx --overwrite < edits.json";

/// The text after the help of `foffice redline`.
const REDLINE_AFTER_HELP: &str = "\
Computes a deterministic tracked-change redline DOCX from ORIGINAL to REVISED, as Word's
comparison of two documents does. It compares the body, the headers and footers, the footnotes
and endnotes and the text boxes word by word, marks moved paragraphs when --date is given,
records format changes and keeps the comments of both files. The revisions are attributed to
--author, and every part of ORIGINAL that no change touches (styles, numbering, images, themes)
stays byte-for-byte.

Examples:
  foffice redline v1.docx v2.docx --author \"Alice\" --out redline.docx
  foffice redline v1.docx v2.docx --author \"Alice\" --enable-track-revisions --out redline.docx --overwrite";

/// The text after the help of `foffice macros inspect`.
#[cfg(feature = "macros")]
const MACROS_INSPECT_AFTER_HELP: &str = "\
inspect prints the modules of a file's macro project, its public macros, the procedures that an
event such as Document_Open starts, and each place that asks for the computer, such as a file or
another program. It compiles the macros to know this and runs none. With --json it prints the
source of each module too, unless the author locked it with a password.

The macros are read by Visual Blood, in a WebAssembly sandbox without files and network. foffice
takes its engine from the file visualblood.wasm beside the foffice program, or from --engine, and
only the one build that this version of foffice knows, by its SHA-256 checksum.

Examples:
  foffice macros inspect letter.docm
  foffice macros inspect budget.xlsm --json
  foffice macros inspect letter.docm --engine visualblood.wasm";

/// The text after the help of `foffice macros run`.
#[cfg(feature = "macros")]
const MACROS_RUN_AFTER_HELP: &str = "\
run starts the one public Sub or Function that --entry names, as Name or Module.Name, and gives
it each --arg as a text. Nothing else starts: opening the file starts no AutoOpen and no
Document_Open. foffice macros inspect lists the names.

The macro runs in Visual Blood's WebAssembly sandbox, which has no files, no network and no other
programs. With --policy document-only it reads and changes this document, and with
--policy safe-read-only it only reads it. It knows a part of Word's objects so far: the text,
the places, bold and italic of ranges, and the selection. A macro that uses another member stops
there.

The output is what Debug.Print wrote, and then the value of a Function. --out gets the document
after the macro, with its macros. When the macro ends with an error or reaches a limit, the exit
code is 18 and no file is written.

Examples:
  foffice macros run letter.docm --entry Tidy --out letter-2.docm
  foffice macros run letter.docm --entry Tools.Count --arg Ann --arg 3 --dry-run
  foffice macros run letter.docm --entry Report --policy safe-read-only --dry-run --format json";

/// The text after the help of `foffice check`.
const CHECK_AFTER_HELP: &str = "\
check reads the package of a DOCX file, the XML of its parts against the schemas of ECMA-376,
and the references between and inside its parts, and prints each fault that it finds: its severity, its kind, its part, the path of its element in
the part when it has one, and what fixes it. It lays out nothing and needs no fonts.

The package: each part has a content type, by a Default for its extension or an Override for its
name; the target of each relationship in the package is a part that the package holds, of a
content type that fits the relationship's type; no two relationships of one part share an ID;
and the package names its main document.

The schemas, in each XML part whose root element ECMA-376 Transitional declares: the order and
the number of each element's children, the elements and attributes of the schemas' namespaces
that an element does not allow, the attributes that it needs, and the values of attributes and
of text. An element or attribute of a namespace that mc:Ignorable names, or of Word's own
extensions (http://schemas.microsoft.com/office/...), is passed over; mc:AlternateContent counts
as the content of its mc:Fallback; any other namespace is a fault.

The references, in the main document and its headers, footers, notes, comments, styles and
numbering: each r:id, r:embed and r:link names a relationship of its part, of a type that fits
its element; each comment range start, end and reference names a comment of the comments part,
and each range has a start and an end; each w:numId other than 0 names a w:num; each w:pStyle,
w:rStyle and w:tblStyle names a style that the styles part defines; and no two drawings
(wp:docPr) or bookmarks (w:bookmarkStart) share an ID. The content of an mc:Fallback counts for
its relationships only.

A finding is a warning when the target's Word opens a file that has it, such as a style that
the styles part does not define, and an error when Word refuses such a file or when its outcome
is not known, such as a part that is not XML. The path of a finding is the one that foffice
read FILE --part PART --at PATH takes.

The exit code is 0 when no finding is an error and 1 when one is; errors of the command have
their own codes from 2.

Examples:
  foffice check report.docx
  foffice check report.docx --format json
  foffice check report.docx --format quiet";

/// The text after the help of `foffice diff`.
const DIFF_AFTER_HELP: &str = "\
diff lays out both files for one target with the same fonts and pairs their pages by number. A
page changed when its display list differs; the pages past the last page of the shorter file
were added or removed. --pages takes the pages by their numbers in both files.

For each changed page, both pages are drawn at --dpi, and every pixel whose color differs is a
change. A region holds the changes less than 1/6 in apart, with a margin of 1/12 in; regions
whose margins meet are joined. Its box is in points from the page's top left corner. Each
region has an image at twice --dpi, NAME-diff-pN-rM.png with the name of the second file: the
region of the first file on the left and of the second on the right, with the ink that only the
first file draws in red and the ink that only the second draws in green. A run draws at most
--max-regions images and lists the regions past it without one, with the next command for
their pages. An insert moves the lines after it, so its region goes on to the end of the page.

The exit code is 0 when no compared page differs and 1 when one does, as diff(1) gives it;
errors have their own codes from 2.

Examples:
  foffice diff report.docx report-2.docx
  foffice diff report.docx report-2.docx --pages 3 --outdir diff --dpi 150
  foffice diff report.docx report-2.docx --format quiet --max-regions 0";

/// The text after the help of `foffice config`.
const CONFIG_AFTER_HELP: &str = "\
The keys:
  target                  the target whose pages to reproduce, one of those that --target takes
  printer.dots_per_inch   the resolution of the printer that Word lays out for, the same across
                          and down: Word's places move onto that printer's grid; --dpi is the
                          resolution of page images only
  printer.page_offset     the PDF writer's page offset on that printer: none; without it, the
                          target's printer has the target's offset, and another printer none
  zone_minutes            the time zone of Word's machine, in minutes east of UTC, such as 480
                          for UTC+8 or -300 for UTC-5
  number_separators       the decimal and the group separator of the machine's numbers, such
                          as .,
  format_balloons         false to print tracked changes of formatting without balloons, as
                          Word does with \"Show All Revisions Inline\"; without it, the target
                          decides
  format_words            the language and the unit of those balloons' words: en-GB with
                          centimetres or en-US with inches
  format_unit             the unit of the lengths in those balloons: cm or in; without it, the
                          words' language decides
  deletion_balloons       true to show deleted text in balloons, as Word does with \"Show
                          Revisions in Balloons\"
  region                  the region that Windows is set to on the machine, en-US or en-SG, for
                          the month names and the short date of charts
  fonts.installed.FAMILY  true when Word's machine has the family, as Word has the family of a
                          face that a document carries; false when it lacks the family
  fonts.use.FAMILY        the family that draws FAMILY where this computer has no face of
                          FAMILY, before the fonts that can replace FAMILY

Each value comes from the target's profile, then --target, then the --config file, then each
--set in order: a later one wins, key by key. A --config file is TOML with these keys, such as
printer.dots_per_inch = 1200 or [fonts.installed] with \"Comic Sans MS\" = true, and holds at
most 64 KiB. The VALUE of --set reads as a TOML value, else as a text; a family with a space
takes quotes in the key, such as --set 'fonts.installed.\"Comic Sans MS\"=true'.

Each line shows the key, the value and where the value comes from, and, for a value that
another layer changed, the target profile's value.

Examples:
  foffice config
  foffice config --set printer.dots_per_inch=1200 --set zone_minutes=-300
  foffice config --config my-office.toml --format json";

/// The text after the help of `foffice skill`.
const SKILL_AFTER_HELP: &str = "\
The skill is a SKILL.md file for agents that load skills from a folder, made from the commands
of this foffice: a compact command index and common workflows, followed by each command with its
usage, arguments, options, notes and examples, then addresses, output, fonts and exit codes. It
always agrees with the binary that prints it, so run it again (or pass --refresh-skill to
foffice update) after an update.

Examples:
  foffice skill
  foffice skill --outdir .agents/skills
  foffice skill --global --force
  foffice skill --claude --overwrite";

/// The text after the help of `foffice report`.
const REPORT_AFTER_HELP: &str = "\
Uploads FILE to Fidelity Check (https://f-office.org/check) to compare its rendered pages against
Microsoft Word. Files stay private by default (--access private) and auto-delete after 30 days
with instant deletion via the returned manage URL or token. Agents must ask the user for explicit
approval before calling this command.

Examples:
  foffice report contract.docx --pages 2-3 --note \"Table wraps one line early\"
  foffice report contract.docx --access public-link --wait
  foffice report contract.docx --reference-pdf word-export.pdf --format json";

/// The text after the help of `foffice update`.
const UPDATE_AFTER_HELP: &str = "\
Checks https://f-office.org/releases/latest.json (falling back to GitHub Releases SHA256SUMS.txt),
verifies SHA-256 and runs the staged binary's --version check before replacing the live executable
under a sibling lockfile. Standalone release installs also check in the background every 12 hours;
set FOFFICE_NO_AUTO_UPDATE=1 (or CI=true) to disable automatic background updates. Package-manager
installations (Homebrew, Cargo, mise, Nix, Scoop, Winget) are never modified in place.

Examples:
  foffice update --check
  foffice update
  foffice update --tag v0.4.0 --refresh-skill";

/// The text after the help of `foffice desktop`.
const DESKTOP_AFTER_HELP: &str = "\
Launches the F-Office desktop app (f-office-desktop) detached in the background and returns
immediately. Running bare `foffice` (when the desktop app is installed) or passing .docx/.doc
files directly (`foffice report.docx`, `foffice a.docx b.doc`) is shorthand for `foffice desktop`.

Examples:
  foffice
  foffice desktop
  foffice desktop report.docx
  foffice report.docx
  foffice a.docx b.doc";

/// The text after the help of `foffice mcp`.
#[cfg(feature = "mcp")]
const MCP_AFTER_HELP: &str = "\
The server speaks MCP on stdin and stdout, one JSON-RPC message on each line, and writes its start
errors and the warnings of its fonts to stderr. Its tools are new, read, edit, check, diff,
convert and report, the commands of foffice with the same names and arguments; diff and convert
give their images in their results when a call names no output folder. The global options apply to
every call: the target, the configuration, the fonts and the --allow folders, which limit the files
that the calls read and write. --format does not apply.

Examples:
  foffice mcp
  foffice mcp --allow ~/documents --fonts ~/fonts
  claude mcp add foffice -- foffice mcp --allow .";

/// The text after the help of `foffice serve`.
#[cfg(feature = "serve")]
const SERVE_AFTER_HELP: &str = "\
Starts the local live F-Office workspace and Streamable HTTP MCP server on 127.0.0.1 (port 4190,
falling back to an ephemeral port). Renders DOCX pages natively with local OS fonts, streams live
updates to browsers via SSE (RFC 6902 JSON Patch), and exposes /mcp protected by the session's
0600 bearer token. Binding to a non-loopback address requires at least one --allow directory.

Examples:
  foffice serve
  foffice serve contract.docx ./docs
  foffice serve --port 4190 --no-open
  foffice serve --session work --idle-exit 30m";

/// The text after the help of `foffice open`.
#[cfg(feature = "serve")]
const OPEN_AFTER_HELP: &str = "\
Opens one or more DOCX files or folders in the live F-Office workspace. Reuses an already running
foffice serve for the same --session (default \"default\"), or spawns one in the background with
--idle-exit 30m, then launches the workspace in your default browser.

Examples:
  foffice open report.docx
  foffice open report.docx appendix.docx ./contracts
  foffice open report.docx --no-browser --format json";

/// The text after the help of `foffice link`.
#[cfg(feature = "serve")]
const LINK_AFTER_HELP: &str = "\
Mints and prints a single-use browser pairing URL (#bootstrap=...) for an already-running
foffice serve session. Once opened, the browser receives a durable HttpOnly session cookie that
survives server restarts and reboots (until expired or revoked via --reset-sessions).

Examples:
  foffice link
  foffice link --session work
  foffice link --format json";

/// `foffice`: the Swiss Army knife for DOCX files.
#[derive(Debug, Parser)]
#[command(
    name = "foffice",
    version = env!("F_OFFICE_BUILD_VERSION"),
    styles = clap_styles(),
    about = "The Swiss Army knife for DOCX files — a fast, Word-accurate drop-in replacement for \
             converting, reading, editing, checking, and visually diffing Word documents.",
    after_help = MAIN_AFTER_SHORT_HELP,
    after_long_help = MAIN_AFTER_LONG_HELP,
    propagate_version = true
)]
pub(crate) struct Cli {
    /// The command.
    #[command(subcommand)]
    pub(crate) command: Command,
    /// The output: human, agent, json or quiet.
    ///
    /// Without it, agent when the environment shows an agent, and human otherwise.
    #[arg(long, value_enum, global = true)]
    format: Option<Format>,
    /// When to use ANSI color: auto, always or never.
    ///
    /// Defaults to auto (interactive terminals only), honoring `NO_COLOR`, `CLICOLOR`, and
    /// `CLICOLOR_FORCE`. Machine formats (`--format agent`, `json`, `quiet`) and `foffice skill`
    /// never emit ANSI escape sequences.
    #[arg(
        long,
        value_enum,
        global = true,
        default_value_t = ColorChoice::Auto,
        value_name = "WHEN"
    )]
    pub(crate) color: ColorChoice,
    /// Word target profile whose pages to reproduce.
    ///
    /// Used when the --config file and --set name none; without any of them, uses the default
    /// target.
    #[arg(long, global = true, value_name = "ID", value_parser = target_parser())]
    pub(crate) target: Option<Target>,
    /// Configuration file in TOML (`foffice config --help` lists keys).
    ///
    /// Its values override the target's profile and --target.
    #[arg(long = "config", global = true, value_name = "FILE")]
    pub(crate) config: Option<PathBuf>,
    /// Override one configuration key (`KEY=VALUE`, repeatable).
    ///
    /// Applies over the target's profile, --target, and --config (such as
    /// `printer.dots_per_inch=1200`). Give it more than once for more keys; a later one wins.
    #[arg(long = "set", global = true, value_name = "KEY=VALUE")]
    pub(crate) set: Vec<String>,
    /// Font folder to search before system fonts (repeatable).
    ///
    /// Adds the font files of each folder and its subfolders in order before the system's font
    /// folders.
    #[arg(long = "fonts", global = true, value_name = "DIR")]
    pub(crate) fonts: Vec<PathBuf>,
    /// Use only `--fonts` folders and bundled open fonts, skipping system fonts.
    #[arg(long, global = true)]
    pub(crate) no_system_fonts: bool,
    /// Restrict file reads and writes to this folder (repeatable).
    ///
    /// Give it more than once for more folders. Without it, any path that the user can reach is
    /// allowed.
    #[arg(long, global = true, value_name = "DIR")]
    pub(crate) allow: Vec<PathBuf>,
}

impl Cli {
    /// Whether `--format` was given.
    pub(crate) const fn has_format(&self) -> bool {
        self.format.is_some()
    }

    /// The global options, which the command context takes.
    pub(crate) fn global_options(&self) -> GlobalOptions {
        GlobalOptions {
            target: self.target,
            config: self.config.clone(),
            set: self.set.clone(),
            fonts: self.fonts.clone(),
            no_system_fonts: self.no_system_fonts,
            allow: self.allow.clone(),
        }
    }

    /// The output format: the one that `--format` chooses, else agent output when an agent runs
    /// the command, else human output.
    pub(crate) fn format(&self, environment: &Environment) -> Format {
        // The MCP server writes its start output for a person, whatever runs it.
        #[cfg(feature = "mcp")]
        if matches!(self.command, Command::Mcp(_)) {
            return Format::Human;
        }
        #[cfg(feature = "macros")]
        if let Command::Macros(MacrosArgs {
            command: MacrosCommand::Inspect(MacrosInspectArgs { json: true, .. }),
        }) = &self.command
        {
            return Format::Json;
        }
        self.format.unwrap_or(if environment.agent {
            Format::Agent
        } else {
            Format::Human
        })
    }
}

/// A command of `foffice`.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Create a blank DOCX file
    ///
    /// Makes a blank DOCX file: one empty paragraph on a page of the size and margins that it is
    /// given, with the styles, the lists and the settings that a new document starts from.
    #[command(after_help = NEW_AFTER_HELP)]
    New(NewArgs),
    /// Convert DOCX files to PDF or PNG page images
    ///
    /// Converts one or more DOCX files to PDF files, or to a PNG image for each page, with
    /// Word-accurate layout.
    #[command(after_help = CONVERT_AFTER_HELP)]
    Convert(ConvertArgs),
    /// Read document paragraphs, tables, addresses, or raw XML
    ///
    /// Prints the paragraphs and tables of the body, the headers and the footers with their
    /// addresses, pages, styles, text and formatting, or the XML of one element of a part.
    #[command(after_help = READ_AFTER_HELP)]
    Read(ReadArgs),
    /// Apply atomic JSON patch edits to a DOCX file
    ///
    /// Makes the edits of an edit list, all or none, and prints the pages that changed.
    #[command(after_help = EDIT_AFTER_HELP)]
    Edit(EditArgs),
    /// Generate a tracked-change redline comparing two DOCX files
    ///
    /// Computes a deterministic tracked-change redline DOCX comparing two DOCX files.
    #[command(after_help = REDLINE_AFTER_HELP)]
    Redline(RedlineArgs),
    /// Validate a DOCX package, OOXML schemas, and references
    ///
    /// Prints the faults of the package of a DOCX file, of the XML of its parts against the
    /// schemas and of the references between and inside its parts, each with its part, the path
    /// of its element and its fix.
    #[command(after_help = CHECK_AFTER_HELP)]
    Check(CheckArgs),
    /// Show the macros of a Word or Excel file, or run one on a Word document
    ///
    /// Reads the macro project of a Word or Excel file, or runs one macro of a Word document in a
    /// sandbox. A macro runs only when it is named.
    #[cfg(feature = "macros")]
    Macros(MacrosArgs),
    /// Visually diff two DOCX files and render changed regions
    ///
    /// Prints the pages that differ between two DOCX files, and draws an image of each changed
    /// region of a changed page.
    #[command(after_help = DIFF_AFTER_HELP)]
    Diff(DiffArgs),
    /// Show active layout configuration and layer overrides
    ///
    /// Prints each value of the configuration, with where it comes from: the target's profile,
    /// --target, the --config file or a --set.
    #[command(after_help = CONFIG_AFTER_HELP)]
    Config,
    /// Print or install the agent SKILL.md for foffice
    ///
    /// Prints the skill of foffice for agents, made from its commands, or writes it into a folder
    /// of skills.
    #[command(after_help = SKILL_AFTER_HELP)]
    Skill(SkillArgs),
    /// Submit a Word layout comparison report
    ///
    /// Uploads a DOCX file to Fidelity Check to compare its pages against Microsoft Word.
    #[command(after_help = REPORT_AFTER_HELP)]
    Report(ReportArgs),
    /// Check for or install foffice updates
    ///
    /// Updates the local foffice binary from official SHA-256 verified GitHub Releases.
    #[command(after_help = UPDATE_AFTER_HELP)]
    Update(UpdateArgs),
    /// Open the F-Office desktop app (shorthand: `foffice <file.docx>...`)
    ///
    /// Launches the F-Office desktop app detached in the background, optionally opening one or
    /// more Word documents (`.docx` or `.doc`).
    #[command(after_help = DESKTOP_AFTER_HELP)]
    Desktop(DesktopArgs),
    /// Start the stdio MCP server for coding agents
    ///
    /// Serves the commands as tools of the Model Context Protocol (MCP) on stdin and stdout,
    /// until stdin ends. When a compatible `foffice serve` is running for the session, bridges
    /// transparently to its live `/mcp` endpoint unless `--standalone` is passed.
    #[cfg(feature = "mcp")]
    #[command(after_help = MCP_AFTER_HELP)]
    Mcp(McpArgs),
    /// Start the live browser workspace and HTTP MCP server
    ///
    /// Runs the local live F-Office workspace server with native rendering, SSE live sync, and
    /// Streamable HTTP MCP.
    #[cfg(feature = "serve")]
    #[command(after_help = SERVE_AFTER_HELP)]
    Serve(ServeArgs),
    /// Open DOCX files or folders in the live browser workspace
    ///
    /// Opens DOCX files or folders in the live F-Office workspace, reusing or starting a session
    /// server automatically.
    #[cfg(feature = "serve")]
    #[command(after_help = OPEN_AFTER_HELP)]
    Open(OpenArgs),
    /// Print a single-use browser pairing URL for a live session
    ///
    /// Prints a single-use browser pairing link for an already-running `foffice serve` session.
    #[cfg(feature = "serve")]
    #[command(after_help = LINK_AFTER_HELP)]
    Link(LinkArgs),
}

/// The arguments of `foffice desktop`.
#[derive(Debug, Default, Args)]
pub(crate) struct DesktopArgs {
    /// Optional Word documents (`.docx` or `.doc`) to open in the desktop app.
    #[arg(value_name = "FILE")]
    pub(crate) files: Vec<PathBuf>,
}

/// The arguments of `foffice mcp`.
#[cfg(feature = "mcp")]
#[derive(Debug, Default, Args)]
pub(crate) struct McpArgs {
    /// Named session to bridge to when a live `foffice serve` is running (default `"default"`).
    #[arg(long, value_name = "NAME")]
    pub(crate) session: Option<String>,
    /// Always run standalone on stdin/stdout instead of bridging to a running `foffice serve`.
    #[arg(long)]
    pub(crate) standalone: bool,
}

/// The arguments of `foffice serve`.
#[cfg(feature = "serve")]
#[derive(Debug, Args)]
pub(crate) struct ServeArgs {
    /// Optional DOCX files to open as tabs or directories to mount in the workspace rail.
    pub(crate) targets: Vec<PathBuf>,
    /// IP address to bind (default `127.0.0.1`). Non-loopback binds require `--allow`.
    #[arg(long, value_name = "IP", default_value = "127.0.0.1")]
    pub(crate) bind: String,
    /// TCP port to listen on (defaults to 4190, falling back to an ephemeral port).
    #[arg(long, value_name = "PORT")]
    pub(crate) port: Option<u16>,
    /// Named session for server discovery (overrides `FOFFICE_SESSION`; default `"default"`).
    #[arg(long, value_name = "NAME")]
    pub(crate) session: Option<String>,
    /// Do not open the workspace URL in the default browser on startup.
    #[arg(long)]
    pub(crate) no_open: bool,
    /// Automatically exit after this idle duration with zero active browsers (e.g. `30m`, `0` disables).
    #[arg(long, value_name = "DURATION", default_value = "0")]
    pub(crate) idle_exit: String,
    /// Revoke all previously authorized browser sessions for this named session on startup.
    #[arg(long)]
    pub(crate) reset_sessions: bool,
    /// Keep browser sessions in memory only (do not persist across restarts or reboots).
    #[arg(long)]
    pub(crate) ephemeral: bool,
}

/// The arguments of `foffice link`.
#[cfg(feature = "serve")]
#[derive(Debug, Default, Args)]
pub(crate) struct LinkArgs {
    /// Named session to mint a browser pairing link for (overrides `FOFFICE_SESSION`; default `"default"`).
    #[arg(long, value_name = "NAME")]
    pub(crate) session: Option<String>,
}

/// The arguments of `foffice open`.
#[cfg(feature = "serve")]
#[derive(Debug, Args)]
pub(crate) struct OpenArgs {
    /// DOCX files to open as tabs or directories to mount in the workspace rail.
    pub(crate) targets: Vec<PathBuf>,
    /// Named session to reuse or spawn (overrides `FOFFICE_SESSION`; default `"default"`).
    #[arg(long, value_name = "NAME")]
    pub(crate) session: Option<String>,
    /// Preferred TCP port when starting a new server.
    #[arg(long, value_name = "PORT")]
    pub(crate) port: Option<u16>,
    /// Do not launch the default browser (useful for scripts or headless verification).
    #[arg(long)]
    pub(crate) no_browser: bool,
}

/// The arguments of `foffice new`.
#[derive(Debug, Args)]
pub(crate) struct NewArgs {
    /// The DOCX file to make, in a folder that is made when it does not exist.
    pub(crate) file: PathBuf,
    /// The size of the paper.
    #[arg(long, value_enum, default_value_t = PageSize::A4)]
    pub(crate) page: PageSize,
    /// Turn the page on its side, wider than it is tall.
    #[arg(long)]
    pub(crate) landscape: bool,
    /// The margin on each side of the page, a length such as 2.5cm, 1in or 72pt.
    #[arg(long, value_name = "LENGTH", default_value = "1in")]
    pub(crate) margins: Length,
    /// Overwrite FILE when it exists.
    #[arg(long)]
    pub(crate) overwrite: bool,
}

/// The size of the paper of a blank document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) enum PageSize {
    /// A4, 210 by 297 mm.
    #[default]
    A4,
    /// US Letter, 8.5 by 11 in.
    Letter,
}

impl From<PageSize> for f_office::PageSize {
    fn from(page: PageSize) -> Self {
        match page {
            PageSize::A4 => Self::A4,
            PageSize::Letter => Self::Letter,
        }
    }
}

/// The arguments of `foffice skill`.
#[derive(Debug, Args)]
pub(crate) struct SkillArgs {
    /// The folder of skills, such as .agents/skills or .claude/skills, to write foffice/SKILL.md
    /// into. Without --outdir, --global, or --claude, the skill goes to stdout.
    #[arg(long, value_name = "DIR", conflicts_with_all = ["global", "claude"])]
    pub(crate) outdir: Option<PathBuf>,
    /// Install into the user's global skills folder (~/.agents/skills, or ~/.claude/skills with
    /// --claude).
    #[arg(long)]
    pub(crate) global: bool,
    /// Install into the Claude Code skills folder (.claude/skills, or ~/.claude/skills with
    /// --global).
    #[arg(long)]
    pub(crate) claude: bool,
    /// Overwrite foffice/SKILL.md when it exists.
    #[arg(long, visible_alias = "force")]
    pub(crate) overwrite: bool,
}

/// Visibility mode for `foffice report`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) enum ReportAccess {
    /// Private check accessible only with the returned manage token.
    #[default]
    Private,
    /// Public shareable link showing rendered page images (never the .docx file).
    PublicLink,
}

impl ReportAccess {
    /// The value sent in the `access_mode` field of `POST /api/checks`.
    #[must_use]
    pub(crate) const fn api_value(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::PublicLink => "public_link",
        }
    }
}

/// The arguments of `foffice report`.
#[derive(Debug, Args)]
pub(crate) struct ReportArgs {
    /// The DOCX file to upload to Fidelity Check.
    pub(crate) file: PathBuf,
    /// Pages where the layout looks different, such as `2` or `2-4`.
    #[arg(long, value_name = "PAGES")]
    pub(crate) pages: Option<String>,
    /// Short note describing what differs from Microsoft Word.
    #[arg(long, value_name = "TEXT")]
    pub(crate) note: Option<String>,
    /// Visibility of the created check (`private` by default, or `public-link`).
    #[arg(long, value_enum, default_value_t = ReportAccess::Private)]
    pub(crate) access: ReportAccess,
    /// Optional Word-exported PDF to use as the reference instead of waiting for the Word worker.
    #[arg(long, value_name = "PDF")]
    pub(crate) reference_pdf: Option<PathBuf>,
    /// Poll Fidelity Check until Microsoft Word finishes rendering or times out.
    #[arg(long)]
    pub(crate) wait: bool,
    /// Fidelity Check base URL (default `https://f-office.org`).
    #[arg(long, value_name = "URL", default_value = crate::report::DEFAULT_ENDPOINT)]
    pub(crate) endpoint: String,
}

/// The arguments of `foffice update`.
#[derive(Debug, Args)]
pub(crate) struct UpdateArgs {
    /// Check whether a newer release is available without modifying the binary.
    #[arg(long)]
    pub(crate) check: bool,
    /// Install a specific release tag (such as `v0.4.0`) instead of the latest release.
    #[arg(long, value_name = "TAG")]
    pub(crate) tag: Option<String>,
    /// Overwrite any existing installed foffice SKILL.md files after updating.
    #[arg(long)]
    pub(crate) refresh_skill: bool,
    /// Allow downgrades or crossing a release protocol generation boundary.
    #[arg(long)]
    pub(crate) force: bool,
    /// Internal hidden options used by detached background auto-updates.
    #[command(flatten)]
    pub(crate) hidden: UpdateHiddenArgs,
}

/// Internal hidden options of `foffice update`.
#[derive(Debug, Default, Args)]
pub(crate) struct UpdateHiddenArgs {
    /// Internal silent mode used by detached background auto-updates.
    #[arg(long, hide = true)]
    pub(crate) background: bool,
}

/// The arguments of `foffice check`.
#[derive(Debug, Args)]
pub(crate) struct CheckArgs {
    /// The DOCX file.
    pub(crate) file: PathBuf,
}

/// The arguments of `foffice macros`.
#[cfg(feature = "macros")]
#[derive(Debug, Args)]
pub(crate) struct MacrosArgs {
    /// What to do with the macros.
    #[command(subcommand)]
    pub(crate) command: MacrosCommand,
}

/// A command of `foffice macros`.
#[cfg(feature = "macros")]
#[derive(Debug, Subcommand)]
pub(crate) enum MacrosCommand {
    /// Print the modules, macros and events of a file
    ///
    /// Prints what the macros of a Word or Excel file are. It runs none.
    #[command(after_help = MACROS_INSPECT_AFTER_HELP)]
    Inspect(MacrosInspectArgs),
    /// Run one macro of a Word document in a sandbox
    ///
    /// Runs one macro of a Word document in a sandbox, and writes the document that it leaves.
    #[command(after_help = MACROS_RUN_AFTER_HELP)]
    Run(MacrosRunArgs),
}

/// The arguments of `foffice macros inspect`.
#[cfg(feature = "macros")]
#[derive(Debug, Args)]
pub(crate) struct MacrosInspectArgs {
    /// The Word or Excel file (.docm, .dotm, .xlsm or .xlam), or its part vbaProject.bin.
    pub(crate) file: PathBuf,
    /// The macro engine's file, in place of visualblood.wasm beside foffice.
    #[arg(long, value_name = "FILE")]
    pub(crate) engine: Option<PathBuf>,
    /// Print JSON with the source of each module, as --format json does.
    #[arg(long, conflicts_with = "format")]
    pub(crate) json: bool,
}

/// The arguments of `foffice macros run`.
#[cfg(feature = "macros")]
#[derive(Debug, Args)]
pub(crate) struct MacrosRunArgs {
    /// The Word file with the macro (.docm or .dotm).
    pub(crate) file: PathBuf,
    /// The public Sub or Function to run, as Name or Module.Name.
    #[arg(long, value_name = "NAME")]
    pub(crate) entry: String,
    /// The Word file to write (.docm or .dotm), in a folder that is made when it does not exist.
    #[arg(long, value_name = "OUT", required_unless_present = "dry_run")]
    pub(crate) out: Option<PathBuf>,
    /// Run the macro and write no file.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Overwrite --out when it exists.
    #[arg(long)]
    pub(crate) overwrite: bool,
    /// An argument of the macro, as a text. Give it once for each argument, in their order.
    #[arg(long = "arg", value_name = "TEXT", allow_hyphen_values = true)]
    pub(crate) arguments: Vec<String>,
    /// What the macro may do.
    #[arg(long, value_enum, value_name = "POLICY", default_value_t = RunPolicy::DocumentOnly)]
    pub(crate) policy: RunPolicy,
    /// The most seconds that the macro engine may compute.
    #[arg(long, value_name = "N", default_value_t = f_office_macros::Limits::default().engine_time.as_secs(), value_parser = clap::value_parser!(u64).range(1..))]
    pub(crate) max_seconds: u64,
    /// The most VBA instructions that the macro may run.
    #[arg(long, value_name = "N", default_value_t = f_office_macros::Limits::default().instructions, value_parser = clap::value_parser!(u64).range(1..))]
    pub(crate) max_instructions: u64,
    /// The most uses of Word's objects that the macro may make.
    #[arg(long, value_name = "N", default_value_t = f_office_macros::Limits::default().host_requests, value_parser = clap::value_parser!(u64).range(1..))]
    pub(crate) max_requests: u64,
    /// The macro engine's file, in place of visualblood.wasm beside foffice.
    #[arg(long, value_name = "FILE")]
    pub(crate) engine: Option<PathBuf>,
}

/// What a macro of `foffice macros run` may do.
#[cfg(feature = "macros")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum RunPolicy {
    /// Read and change this document.
    DocumentOnly,
    /// Only read this document.
    SafeReadOnly,
}

/// The arguments of `foffice diff`.
#[derive(Debug, Args)]
pub(crate) struct DiffArgs {
    /// The DOCX file before.
    pub(crate) before: PathBuf,
    /// The DOCX file after.
    pub(crate) after: PathBuf,
    /// The pages to compare, one page or a range from 1, such as 3 or 2-4, by their numbers in
    /// both files. Without it, every page.
    #[arg(long, value_name = "PAGES")]
    pub(crate) pages: Option<PageRange>,
    /// The folder of the region images, which is made when it does not exist.
    #[arg(long, value_name = "DIR", default_value = ".")]
    pub(crate) outdir: PathBuf,
    /// The resolution at which the pages are compared, in pixels per inch, at most 300. The
    /// region images have twice it.
    #[arg(long, value_name = "DPI", default_value = "96")]
    pub(crate) dpi: NonZeroU32,
    /// The most region images that one run draws; the regions past it are listed without an
    /// image. 0 draws none.
    #[arg(long, value_name = "N", default_value_t = crate::diff::DEFAULT_MAX_REGIONS)]
    pub(crate) max_regions: usize,
    /// Overwrite region images that exist.
    #[arg(long)]
    pub(crate) overwrite: bool,
}

/// The arguments of `foffice edit`.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean corresponds to an independent CLI flag"
)]
pub(crate) struct EditArgs {
    /// The DOCX file.
    pub(crate) file: PathBuf,
    /// The edit list: a JSON file, or - for stdin.
    pub(crate) edits: PathBuf,
    /// The edited DOCX file to write, in a folder that is made when it does not exist.
    #[arg(long, value_name = "OUT", required_unless_present = "dry_run")]
    pub(crate) out: Option<PathBuf>,
    /// Make the operations and the checks, and write nothing.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Overwrite --out when it exists.
    #[arg(long)]
    pub(crate) overwrite: bool,
    /// The author of tracked changes and of each comment of the list that names none.
    #[arg(long, value_name = "NAME")]
    pub(crate) author: Option<String>,
    /// Record content edits as tracked revisions (w:ins / w:del). Requires --author (or
    /// `track_changes.author` in the edit list).
    #[arg(long)]
    pub(crate) track_changes: bool,
    /// ISO 8601 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ) of tracked revisions and of each comment of
    /// the list that names none. The time of the call when not given.
    #[arg(long, value_name = "ISO")]
    pub(crate) date: Option<String>,
    /// Ensure `<w:trackRevisions/>` is enabled in `word/settings.xml`.
    #[arg(long)]
    pub(crate) enable_track_revisions: bool,
    /// Recalculate cached `=` formula and `SEQ` field results after applying edits.
    #[arg(long)]
    pub(crate) refresh_fields: bool,
}

/// The arguments of `foffice redline`.
#[derive(Debug, Args)]
pub(crate) struct RedlineArgs {
    /// Original baseline DOCX file.
    pub(crate) original: PathBuf,
    /// Revised target DOCX file.
    pub(crate) revised: PathBuf,
    /// Output redlined DOCX file, in a folder that is made when it does not exist.
    #[arg(long, value_name = "OUT")]
    pub(crate) out: PathBuf,
    /// Author attributed to the generated tracked changes.
    #[arg(long, value_name = "NAME")]
    pub(crate) author: String,
    /// Optional ISO 8601 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ) for generated tracked changes.
    #[arg(long, value_name = "ISO")]
    pub(crate) date: Option<String>,
    /// Ensure `<w:trackRevisions/>` is enabled in `word/settings.xml`.
    #[arg(long)]
    pub(crate) enable_track_revisions: bool,
    /// Overwrite --out when it exists.
    #[arg(long)]
    pub(crate) overwrite: bool,
}

/// Markup display mode for `foffice convert`. The default is all markup, as Word's Save as PDF
/// and print give a document that holds tracked changes or comments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) enum MarkupArg {
    /// Accepted final text without revision ink, change bars, or comment balloons.
    #[value(alias = "none")]
    NoMarkup,
    /// Accepted final text with vertical margin change bars on edited lines.
    #[value(alias = "simple")]
    SimpleMarkup,
    /// Inline tracked insertions and deletions with author colors, change bars, and balloons.
    #[default]
    #[value(alias = "all")]
    AllMarkup,
    /// Original document text before tracked changes.
    Original,
}

impl From<MarkupArg> for f_office::MarkupMode {
    fn from(mode: MarkupArg) -> Self {
        match mode {
            MarkupArg::NoMarkup => Self::NoMarkup,
            MarkupArg::SimpleMarkup => Self::SimpleMarkup,
            MarkupArg::AllMarkup => Self::AllMarkup,
            MarkupArg::Original => Self::Original,
        }
    }
}

/// The arguments of `foffice convert`.
#[derive(Debug, Args)]
pub(crate) struct ConvertArgs {
    /// One or more Word files (.docx, .doc, .dotx, .docm) or folders containing them.
    #[arg(required = true, num_args = 1.., value_name = "FILE")]
    pub(crate) file: Vec<PathBuf>,
    /// What to write: a PDF file, PNG page images, or an upgraded OOXML DOCX file.
    #[arg(long, value_enum)]
    pub(crate) to: OutputKind,
    /// The folder of the output files, which is made when it does not exist.
    #[arg(long, value_name = "DIR", default_value = ".")]
    pub(crate) outdir: PathBuf,
    /// The single output file to write directly, instead of NAME.pdf or NAME.docx in --outdir.
    /// Valid only with a single input file and --to pdf or --to docx.
    #[arg(long, value_name = "FILE", conflicts_with = "outdir")]
    pub(crate) out: Option<PathBuf>,
    /// Maximum number of files to convert in parallel for batch inputs. Defaults to available CPU
    /// parallelism when converting multiple files or a folder.
    #[arg(short = 'j', long, value_name = "N")]
    pub(crate) jobs: Option<NonZeroUsize>,
    /// The pages of the page images, one page or a range from 1, such as 3 or 2-4. Without it,
    /// every page.
    #[arg(long, value_name = "PAGES")]
    pub(crate) pages: Option<PageRange>,
    /// The resolution of the page images, in pixels per inch, at most 600; 96 when not given.
    /// Valid only with --to png.
    #[arg(long, value_name = "DPI")]
    pub(crate) dpi: Option<NonZeroU32>,
    /// Draw only this part of one page: a box in points from the page's top left corner, as
    /// LEFT,TOP,WIDTH,HEIGHT, such as 72,90,300,120, in the units of the boxes that `foffice
    /// read` gives. Valid only with --to png and --pages of one page; the image has at most
    /// 1,700 × 2,200 pixels.
    #[arg(long, value_name = "LEFT,TOP,WIDTH,HEIGHT")]
    pub(crate) region: Option<PageRegion>,
    /// Markup display mode: no-markup (none), simple-markup (simple), all-markup (all), or
    /// original. The default, all-markup, is what Word's Save as PDF gives: the document showing
    /// its markup.
    #[arg(long = "markup-mode", visible_alias = "markup", value_enum, default_value_t = MarkupArg::default())]
    pub(crate) markup_mode: MarkupArg,
    /// Overwrite output files that exist.
    #[arg(long)]
    pub(crate) overwrite: bool,
}

/// What `foffice convert` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputKind {
    /// One PDF file of every page.
    Pdf,
    /// One PNG image for each page.
    Png,
    /// One OOXML DOCX file (upgrading a legacy Word 97-2003 `.doc` input to `.docx`).
    Docx,
}

/// The arguments of `foffice read`.
#[derive(Debug, Args)]
pub(crate) struct ReadArgs {
    /// The DOCX file.
    pub(crate) file: PathBuf,
    /// Print only the block at this address and the blocks in it, such as p12, t2, t2/r4 or
    /// h1/p1 (the first paragraph of the first header).
    /// With --part, a path in that part from its root element, such as
    /// w:document/w:body/w:tbl/w:tr or w:document/w:body/w:p/w:pPr/w:jc/@w:val, which may
    /// match several nodes, such as w:document//w:drawing at any depth.
    #[arg(long, value_name = "ADDRESS")]
    pub(crate) at: Option<String>,
    /// Print each node that the path of --at matches in this part, such as word/styles.xml,
    /// as an operation's expect takes it, with its own path.
    #[arg(long, value_name = "PART", requires = "at")]
    pub(crate) part: Option<String>,
    /// Print only the blocks with a line on these pages, one page or a range from 1, such as 3
    /// or 2-4. Not with --part.
    #[arg(long, value_name = "PAGES")]
    pub(crate) pages: Option<PageRange>,
    /// Print tracked revisions of the document (with IDs, kinds, authors, dates, addresses, text,
    /// and page boxes). Not with --part.
    #[arg(long)]
    pub(crate) revisions: bool,
    /// Print threaded comments of the document (with IDs, parent links, authors, resolved state,
    /// anchor text, and page boxes). Not with --part.
    #[arg(long)]
    pub(crate) comments: bool,
}

/// What `foffice read --at` names: a block of the body, or, with `--part`, the nodes of a part
/// that a path matches.
#[derive(Debug)]
pub(crate) enum ReadAt {
    /// The block at an address and the blocks in it.
    Block(Address),
    /// The nodes of a part that a path matches.
    Nodes {
        /// The part.
        part: String,
        /// The path.
        path: f_office::edit::Path,
    },
}

impl ReadArgs {
    /// What `--at` and `--part` name, read once.
    ///
    /// # Errors
    ///
    /// A usage failure when `--at` is not an address, or with `--part` not a path.
    pub(crate) fn at(&self) -> Result<Option<ReadAt>, Failure> {
        let Some(at) = &self.at else {
            return Ok(None);
        };
        let usage = |error: &dyn fmt::Display| {
            Failure::new(ErrorKind::Usage, format!("--at {at}: {error}"))
        };
        Ok(Some(match &self.part {
            Some(part) => ReadAt::Nodes {
                part: part.clone(),
                path: at.parse().map_err(|error| usage(&error))?,
            },
            None => ReadAt::Block(at.parse().map_err(|error| usage(&error))?),
        }))
    }
}

/// The parser of `--target`: the ID of one of the targets, which the help lists.
fn target_parser() -> impl clap::builder::TypedValueParser<Value = Target> {
    PossibleValuesParser::new(Target::all().map(|target| target.to_string()))
        .try_map(|id| Target::from_str(&id))
}

/// The pages from `first` to `last`, each counted from 1, as `--pages` names them: `3` or
/// `2-4`. A reply writes it as `{"first": N, "last": M}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct PageRange {
    first: NonZeroUsize,
    last: NonZeroUsize,
}

impl PageRange {
    /// The pages from `first` to `last`, each from 1, or none when `first` is 0 or past `last`.
    pub(crate) fn new(first: usize, last: usize) -> Option<Self> {
        let (first, last) = (NonZeroUsize::new(first)?, NonZeroUsize::new(last)?);
        (first <= last).then_some(Self { first, last })
    }

    /// The pages of the page indices `indices`, which count from 0.
    pub(crate) fn of_indices(indices: &RangeInclusive<usize>) -> Option<Self> {
        Self::new(
            indices.start().checked_add(1)?,
            indices.end().checked_add(1)?,
        )
    }

    /// The first page, from 1.
    pub(crate) const fn first(self) -> NonZeroUsize {
        self.first
    }

    /// The last page, from 1.
    pub(crate) const fn last(self) -> NonZeroUsize {
        self.last
    }
}

/// Why a text does not read as a page range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageRangeError(String);

impl fmt::Display for PageRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` is not a page range: write one page or the first and the last page from 1, \
             such as 3 or 2-4",
            self.0
        )
    }
}

impl std::error::Error for PageRangeError {}

impl FromStr for PageRange {
    type Err = PageRangeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || PageRangeError(text.to_owned());
        let page = |part: &str| {
            if part.starts_with('0') || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            part.parse::<NonZeroUsize>().map_err(|_| bad())
        };
        let (first, last) = text.split_once('-').unwrap_or((text, text));
        let (first, last) = (page(first)?, page(last)?);
        if first > last {
            return Err(bad());
        }
        Ok(Self { first, last })
    }
}

impl fmt::Display for PageRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.first == self.last {
            write!(f, "{}", self.first)
        } else {
            write!(f, "{}-{}", self.first, self.last)
        }
    }
}

/// A part of one page (**Page region**): a box in points from the page's top left corner, with
/// the fields of the boxes that `read` gives, as `--region` names it: `LEFT,TOP,WIDTH,HEIGHT`,
/// such as `72,90,300,120`. `convert` checks that the box is finite, not empty and on the page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[expect(
    clippy::struct_field_names,
    reason = "the fields have the names and the unit of the boxes that read gives"
)]
pub(crate) struct PageRegion {
    /// The left edge, in points from the page's left edge.
    pub(crate) left_pt: f64,
    /// The top edge, in points from the page's top edge.
    pub(crate) top_pt: f64,
    /// The width, in points.
    pub(crate) width_pt: f64,
    /// The height, in points.
    pub(crate) height_pt: f64,
}

/// Why a text does not read as a page region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageRegionError(String);

impl fmt::Display for PageRegionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` is not a region: write the left edge, the top edge, the width and the height \
             in points, such as 72,90,300,120",
            self.0
        )
    }
}

impl std::error::Error for PageRegionError {}

impl FromStr for PageRegion {
    type Err = PageRegionError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || PageRegionError(text.to_owned());
        let numbers = (text.split(','))
            .map(|part| part.trim().parse::<f64>().map_err(|_| bad()))
            .collect::<Result<Vec<f64>, _>>()?;
        let &[left_pt, top_pt, width_pt, height_pt] = numbers.as_slice() else {
            return Err(bad());
        };
        Ok(Self {
            left_pt,
            top_pt,
            width_pt,
            height_pt,
        })
    }
}

/// Writes the help, the version or the usage error of a parse that did not give arguments, and
/// returns the exit code: 0 for the help and the version, which go to `stdout`, and the code of
/// [`ErrorKind::Usage`] for an error, which goes to `stderr`. When `--format json` is set, a
/// usage error is written as a JSON line matching [`crate::output::Out::error`].
pub(crate) fn report_parse_error(
    error: &clap::Error,
    args: &[std::ffi::OsString],
    environment: &Environment,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    let format = requested_format(args).unwrap_or(if environment.agent {
        Format::Agent
    } else {
        Format::Human
    });
    let color = requested_color(args).unwrap_or(ColorChoice::Auto);
    let render = |is_tty: bool| {
        if format == Format::Human && color.enabled(is_tty, environment.color_override) {
            error.render().ansi().to_string()
        } else {
            error.render().to_string()
        }
    };
    if error.use_stderr() {
        if format == Format::Json {
            let plain = error.render().to_string();
            let line = serde_json::json!({
                "error": ErrorKind::Usage.name(),
                "code": ErrorKind::Usage.code(),
                "message": plain.trim_end(),
            });
            let _ = writeln!(stderr, "{line}");
        } else {
            let text = render(environment.stderr_is_tty);
            // A failed write to stderr leaves nothing else to tell.
            let _ = stderr.write_all(text.as_bytes());
        }
        ErrorKind::Usage.code()
    } else {
        let text = render(environment.stdout_is_tty);
        let _ = stdout.write_all(text.as_bytes());
        0
    }
}

/// Scans raw command-line arguments for the last value of `--<flag>` before `--`.
fn raw_flag_value<'a>(args: &'a [std::ffi::OsString], flag: &str) -> Option<&'a str> {
    let prefix = format!("{flag}=");
    let mut found = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.to_str() else {
            continue;
        };
        if text == "--" {
            break;
        }
        if let Some(value) = text.strip_prefix(&prefix) {
            found = Some(value);
        } else if text == flag {
            found = iter.next().and_then(|next| next.to_str());
        }
    }
    found
}

/// Parses `--format <VALUE>` from raw command-line arguments before clap finishes parsing.
fn requested_format(args: &[std::ffi::OsString]) -> Option<Format> {
    match raw_flag_value(args, "--format")? {
        "human" => Some(Format::Human),
        "agent" => Some(Format::Agent),
        "json" => Some(Format::Json),
        "quiet" => Some(Format::Quiet),
        _ => None,
    }
}

/// Parses `--color <WHEN>` from raw command-line arguments before clap finishes parsing.
fn requested_color(args: &[std::ffi::OsString]) -> Option<ColorChoice> {
    match raw_flag_value(args, "--color")? {
        "auto" => Some(ColorChoice::Auto),
        "always" => Some(ColorChoice::Always),
        "never" => Some(ColorChoice::Never),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
