//! The tools of the MCP server (**MCP tool**): each tool's name, title, hints and output schema,
//! and its call, which runs the base tool of `crate::tools` on a thread of its own.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, model::CallToolResult, tool, tool_router};

use super::{Server, output_schema};
use crate::check::CheckReply;
use crate::convert::ConvertReply;
use crate::diff::DiffReply;
use crate::edit::EditReply;
use crate::new::NewReply;
use crate::read::ReadReply;
use crate::redline::RedlineReply;
use crate::report::ReportReply;
use crate::tools::{
    self, CheckArguments, ConvertArguments, DiffArguments, EditArguments, NewArguments,
    ReadArguments, RedlineArguments, ReportArguments,
};

#[tool_router(vis = "pub(super)")]
impl Server {
    /// Makes a blank DOCX file: one empty paragraph on a page of the size and margins that it
    /// is given, with 11 pt Arial text, the styles `Normal`, `Title`, `Heading1` to `Heading3`,
    /// `Caption`, `ListParagraph` and `TableGrid`, a bullet list (`w:numId` 1) and a numbered
    /// list (`w:numId` 2).
    #[tool(
        name = "new",
        title = "Make a blank DOCX file",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = output_schema::<NewReply>()
    )]
    async fn new_file(
        &self,
        Parameters(arguments): Parameters<NewArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("new", path, request, move |context, notes| {
            tools::new(&arguments, context, notes)
        })
        .await
    }

    /// Lists the paragraphs and tables of the body, the headers and the footers of a DOCX file
    /// with their addresses, the parts and paths of their elements, kinds, pages, styles, text
    /// and formatting as Word's formatting panes report it (alignment, indents, spacing,
    /// breaks, fonts, runs, list labels, table styles, borders, merges and fills), each only
    /// where it differs from the document's defaults, which the reply gives in full; or gives
    /// each node of a part that a path matches, with its own path.
    #[tool(
        name = "read",
        title = "Read a DOCX file",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = output_schema::<ReadReply>()
    )]
    async fn read(
        &self,
        Parameters(arguments): Parameters<ReadArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("read", path, request, move |context, notes| {
            tools::read(arguments, context, notes)
        })
        .await
    }

    /// Makes an edit list of patch operations on a DOCX file, all or none, checks the new file
    /// and writes it to out.
    #[tool(
        name = "edit",
        title = "Edit a DOCX file",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        ),
        output_schema = output_schema::<EditReply>()
    )]
    async fn edit(
        &self,
        Parameters(arguments): Parameters<EditArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("edit", path, request, move |context, notes| {
            tools::edit(arguments, context, notes)
        })
        .await
    }

    /// Computes a deterministic tracked-change redline DOCX comparing an original DOCX file to a
    /// revised DOCX file, preserving untouched parts of the original file byte-for-byte.
    #[tool(
        name = "redline",
        title = "Redline two DOCX files",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = output_schema::<RedlineReply>()
    )]
    async fn redline(
        &self,
        Parameters(arguments): Parameters<RedlineArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("redline", path, request, move |context, notes| {
            tools::redline(arguments, context, notes)
        })
        .await
    }

    /// Lists the faults of the package of a DOCX file, of the XML of its parts against the
    /// schemas and of the references between and inside its parts, each with its severity, kind,
    /// part, the path of its element and its fix. A
    /// finding's part and path are those that read takes as part and at.
    #[tool(
        name = "check",
        title = "Check a DOCX file",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = output_schema::<CheckReply>()
    )]
    async fn check(
        &self,
        Parameters(arguments): Parameters<CheckArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("check", path, request, move |context, _notes| {
            tools::check(&arguments, context)
        })
        .await
    }

    /// Finds the pages that differ between two DOCX files and gives an image of each changed
    /// region: the region before on the left and after on the right, with the ink that differs
    /// red on the left and green on the right. A region's box is in points from the page's top
    /// left corner. Without outdir, the result carries the images, and its images field gives
    /// the page and region of each; with outdir, the images are files there, and each region's
    /// image field names its file.
    #[tool(
        name = "diff",
        title = "Compare two DOCX files",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = output_schema::<DiffReply>()
    )]
    async fn diff(
        &self,
        Parameters(arguments): Parameters<DiffArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("diff", path, request, move |context, notes| {
            tools::diff(&arguments, context, notes)
        })
        .await
    }

    /// Writes a PDF file of every page of a DOCX file, or a PNG file of each page; or, without
    /// out and outdir, draws pages as PNG images and returns them in the result, with no file
    /// written. With a folder for file, it writes the files of each Word file under the folder
    /// into the same folder under outdir, and each warning names the Word file that it is about
    /// in its file field, once for each file.
    #[tool(
        name = "convert",
        title = "Convert a DOCX file",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = output_schema::<ConvertReply>()
    )]
    async fn convert(
        &self,
        Parameters(arguments): Parameters<ConvertArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("convert", path, request, move |context, notes| {
            tools::convert(&arguments, context, notes)
        })
        .await
    }

    /// Submits a DOCX file to Fidelity Check as a bug report comparing its rendered pages with
    /// Microsoft Word. Intended for explicit user requests to file a Fidelity Check report, not
    /// general document verification. Defaults to private visibility (auto-deletes after 30 days
    /// with instant erase).
    #[tool(
        name = "report",
        title = "Submit a Fidelity Check bug report",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        ),
        output_schema = output_schema::<ReportReply>()
    )]
    async fn report_fidelity(
        &self,
        Parameters(arguments): Parameters<ReportArguments>,
        request: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = Some(arguments.observed_path());
        self.call("report", path, request, move |context, notes| {
            tools::report(&arguments, context, notes)
        })
        .await
    }
}
