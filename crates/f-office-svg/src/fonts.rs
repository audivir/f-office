//! In-memory `fontdb` font store shared across SVG parses for one session.
//!
//! `usvg` is compiled with `features = ["text"]` and with `system-fonts` and `memmap-fonts`
//! disabled, so no OS font loader, filesystem scan, or memory mapping runs. Callers populate
//! [`SvgFontsBuilder`] once per session from already-loaded font buffers (`Arc`-shared, zero
//! copied bytes), register Office family aliases via `fontdb`'s own `push_face_info` API, and
//! configure CSS generic fallback families.

use std::fmt;
use std::sync::{Arc, LazyLock};

use usvg::fontdb::{self, Database, Language, Source};

/// Empty fallback database shared by [`crate::inspect`] and [`crate::play`] calls without fonts.
pub(crate) static EMPTY_DB: LazyLock<Arc<Database>> = LazyLock::new(|| Arc::new(Database::new()));

/// Font families and characters referenced by `<text>` / `<tspan>` elements in one SVG,
/// passed to [`crate::play_with_fonts`] so lazy font stores can load only the needed faces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SvgTextNeeds {
    /// Distinct font family names named by `font-family` attributes or CSS declarations
    /// (in appearance order, unquoted, trimmed, excluding CSS generic keywords).
    pub families: Vec<String>,
    /// Distinct non-whitespace characters appearing inside `<text>` / `<tspan>` / `<textPath>`
    /// elements.
    pub chars: Vec<char>,
}

/// Shared in-memory font database passed to [`crate::play_with_fonts`] when shaping SVG `<text>`.
#[derive(Clone, Default)]
pub struct SvgFonts {
    db: Arc<Database>,
}

impl SvgFonts {
    /// Returns the empty font database.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            db: Arc::clone(&EMPTY_DB),
        }
    }

    /// Returns the number of face entries (including alias entries) in this database.
    #[must_use]
    pub fn len(&self) -> usize {
        self.db.len()
    }

    /// Returns `true` when no font faces have been registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.db.is_empty()
    }

    pub(crate) fn shared_db(&self) -> Arc<Database> {
        Arc::clone(&self.db)
    }
}

impl fmt::Debug for SvgFonts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SvgFonts")
            .field("faces", &self.db.len())
            .finish()
    }
}

/// Builder for a session-scoped [`SvgFonts`] database.
#[derive(Default)]
pub struct SvgFontsBuilder {
    db: Database,
}

impl SvgFontsBuilder {
    /// Creates an empty builder with no system fonts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            db: Database::new(),
        }
    }

    /// Registers an already-loaded font or font-collection buffer without copying its bytes.
    pub fn add_font_data<T: AsRef<[u8]> + Send + Sync + 'static>(&mut self, data: Arc<T>) {
        self.db.load_font_source(Source::Binary(data));
    }

    /// Registers a static font buffer without copying its bytes.
    pub fn add_static_font(&mut self, data: &'static [u8]) {
        self.db.load_font_source(Source::Binary(Arc::new(data)));
    }

    /// Returns whether any face in the database already advertises `family` (ASCII
    /// case-insensitive).
    #[must_use]
    pub fn has_family(&self, family: &str) -> bool {
        self.db.faces().any(|face| {
            face.families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
    }

    /// Registers `alias` as another family name for every face currently advertising `target`,
    /// sharing the same underlying font buffer with zero copied bytes. Does nothing if `alias` is
    /// already present or `target` is absent.
    pub fn add_alias(&mut self, alias: &str, target: &str) {
        if alias.is_empty() || alias.eq_ignore_ascii_case(target) || self.has_family(alias) {
            return;
        }
        let cloned: Vec<fontdb::FaceInfo> = self
            .db
            .faces()
            .filter(|face| {
                face.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(target))
            })
            .cloned()
            .collect();
        for mut info in cloned {
            info.families = vec![(alias.to_owned(), Language::English_UnitedStates)];
            self.db.push_face_info(info);
        }
    }

    /// Sets the generic `serif` fallback family name.
    pub fn set_serif_family(&mut self, family: impl Into<String>) {
        self.db.set_serif_family(family);
    }

    /// Sets the generic `sans-serif` fallback family name.
    pub fn set_sans_serif_family(&mut self, family: impl Into<String>) {
        self.db.set_sans_serif_family(family);
    }

    /// Sets the generic `monospace` fallback family name.
    pub fn set_monospace_family(&mut self, family: impl Into<String>) {
        self.db.set_monospace_family(family);
    }

    /// Sets the generic `cursive` fallback family name.
    pub fn set_cursive_family(&mut self, family: impl Into<String>) {
        self.db.set_cursive_family(family);
    }

    /// Sets the generic `fantasy` fallback family name.
    pub fn set_fantasy_family(&mut self, family: impl Into<String>) {
        self.db.set_fantasy_family(family);
    }

    /// Finalizes the builder into an immutable, `Arc`-shared [`SvgFonts`].
    #[must_use]
    pub fn finish(self) -> SvgFonts {
        SvgFonts {
            db: Arc::new(self.db),
        }
    }
}
