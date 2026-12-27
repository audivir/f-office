//! The macro engine: its module, checked and loaded once.

use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};
use wasmi::{Config, Module};

use crate::error::MacroError;
use crate::inspection::{Inspection, SCHEMA_VERSION};
use crate::instance::{Answer, Instance};
use crate::limits::{CancelToken, Limits};

/// The commit of Visual Blood that the engine is built from.
pub const ENGINE_COMMIT: &str = "733c55cd6271b96ad8bd78fdcb31966a979952bc";

/// The checksum of the engine's module, SHA-256 in hexadecimal digits.
pub const ENGINE_SHA256: &str = "b53eab217f8034b7f23aa7a7a0fdbb1903ca302d9e6a91bf3f12de372ab9c94d";

/// The version of the engine's interface.
pub const ENGINE_INTERFACE: u32 = 6;

/// The statuses of the engine's answers.
pub(crate) mod status {
    /// The call did what it is for.
    pub(crate) const OK: u32 = 0;
    /// The input or a name is wrong.
    pub(crate) const INVALID: u32 = 3;
    /// The macro ended with a VBA error.
    pub(crate) const VBA_ERROR: u32 = 4;
    /// The policy, a cancel or a limit stopped the macro.
    pub(crate) const STOPPED: u32 = 5;
    /// The macro uses what the engine does not know.
    pub(crate) const UNSUPPORTED: u32 = 6;
    /// The macro waits for the host.
    pub(crate) const NEEDS_HOST: u32 = 100;
}

/// The engine's word for a package without the part that holds the macros.
const NO_PROJECT: &str = "PackageError.MissingRelationship";

/// The object models that the engine knows the names of when it compiles a project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TypeLibraries {
    /// VBA's own names only.
    None,
    /// Word's.
    Word,
    /// Excel's.
    Excel,
    /// Word's and Excel's.
    #[default]
    WordAndExcel,
}

impl TypeLibraries {
    /// The switches of the engine's interface.
    pub(crate) const fn flags(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Word => 1,
            Self::Excel => 2,
            Self::WordAndExcel => 3,
        }
    }
}

/// The macro engine. Each inspection and each session runs in a copy of its own, so that one
/// file's macros never share memory with another's.
#[derive(Clone, Debug)]
pub struct Engine {
    module: Module,
}

impl Engine {
    /// Loads the engine's module from `wasm`.
    ///
    /// # Errors
    ///
    /// When the checksum of the bytes is not [`ENGINE_SHA256`], or the module does not load.
    pub fn load(wasm: &[u8]) -> Result<Self, MacroError> {
        let found = Sha256::digest(wasm)
            .iter()
            .fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            });
        if found != ENGINE_SHA256 {
            return Err(MacroError::EngineChecksum { found });
        }
        Self::of_module(wasm)
    }

    /// Loads the module `wasm` without a look at its checksum.
    pub(crate) fn of_module(wasm: &[u8]) -> Result<Self, MacroError> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let module = Module::new(&wasmi::Engine::new(&config), wasm)
            .map_err(|error| MacroError::EngineModule(error.to_string()))?;
        if module.imports().next().is_some() {
            return Err(MacroError::EngineModule("it has imports".to_owned()));
        }
        Ok(Self { module })
    }

    /// Starts a copy of the engine for `input` bytes of input.
    pub(crate) fn start(
        &self,
        input: usize,
        limits: &Limits,
        cancel: CancelToken,
    ) -> Result<Instance, MacroError> {
        Instance::start(&self.module, input, limits, cancel)
    }

    /// What the macros of the Office file `file` are: a Word or Excel file with macros, or the
    /// macro project alone (`vbaProject.bin`). It compiles them and runs none.
    ///
    /// # Errors
    ///
    /// When the file holds no macros, or the engine cannot read it within `limits`.
    pub fn inspect_office(
        &self,
        file: &[u8],
        libraries: TypeLibraries,
        limits: &Limits,
    ) -> Result<Inspection, MacroError> {
        let mut instance = self.start(file.len(), limits, CancelToken::default())?;
        let answer = instance.ask("vb_wasm_inspect_office", [file], |[file]| {
            (file.address, file.length, libraries.flags())
        })?;
        let answer = accepted(answer)?;
        let inspection: Inspection = serde_json::from_slice(&answer.out)
            .map_err(|error| MacroError::EngineFault(format!("its report: {error}")))?;
        if inspection.schema_version == SCHEMA_VERSION {
            Ok(inspection)
        } else {
            let version = inspection.schema_version;
            Err(MacroError::EngineFault(format!(
                "its report has form {version}, and {SCHEMA_VERSION} is needed"
            )))
        }
    }
}

/// The answer `answer` when the engine took its input, else why it did not.
pub(crate) fn accepted(answer: Answer) -> Result<Answer, MacroError> {
    match answer.status {
        status::OK => Ok(answer),
        status::INVALID if answer.diagnostics.contains(NO_PROJECT) => Err(MacroError::NoMacros),
        status::INVALID | status::STOPPED | status::UNSUPPORTED => Err(MacroError::Refused {
            diagnostics: answer.diagnostics,
        }),
        _ => Err(MacroError::EngineFault(answer.diagnostics)),
    }
}
