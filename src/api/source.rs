//! Purpose:
//! The PHP program a library compilation reads: a file on disk, or source text held in memory
//! under a logical path.
//!
//! Called from:
//! - `crate::api::Compiler`, which turns a source into the pipeline's entry.
//!
//! Key details:
//! - The logical path of in-memory code decides what a file on disk would: relative
//!   `include`/`require` targets, `__FILE__`/`__DIR__`, the project manifest (`elephc.toml`,
//!   `composer.json`) and, without an output directory, where the outputs are written.

use std::path::{Path, PathBuf};

/// The logical path of in-memory code that was given none.
const DEFAULT_CODE_PATH: &str = "main.php";

/// A PHP program to compile.
///
/// ```
/// use elephc::Source;
///
/// let file = Source::file("app/main.php");
/// // In-memory code resolves includes, `__FILE__` and `__DIR__` against the path it is given.
/// let code = Source::code_at("<?php require __DIR__ . '/lib.php';", "app/main.php");
/// assert_eq!(file.path(), code.path());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    kind: SourceKind,
}

/// Where the program text comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SourceKind {
    /// A PHP file read from disk.
    File(PathBuf),
    /// PHP text held in memory, compiled as if it were the file at `path`.
    Code { code: String, path: PathBuf },
}

impl Source {
    /// A PHP file on disk; its includes, project manifest and default outputs are resolved
    /// beside it, exactly as `elephc build FILE` does.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self { kind: SourceKind::File(path.into()) }
    }

    /// PHP source text, compiled as if it were `main.php` in the current directory. The text
    /// starts like a PHP file, normally with `<?php`.
    pub fn code(code: impl Into<String>) -> Self {
        Self::code_at(code, DEFAULT_CODE_PATH)
    }

    /// PHP source text, compiled as if it were the file at `path`: relative includes,
    /// `__FILE__`, the project manifest and the default output location follow that path,
    /// which does not need to exist (its directory should, for includes to resolve).
    pub fn code_at(code: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self { kind: SourceKind::Code { code: code.into(), path: path.into() } }
    }

    /// The path the compiler reports and resolves against: the file, or the logical path of
    /// in-memory code.
    pub fn path(&self) -> &Path {
        match &self.kind {
            SourceKind::File(path) | SourceKind::Code { path, .. } => path,
        }
    }

    /// The in-memory text, `None` for a file read from disk.
    pub fn code_text(&self) -> Option<&str> {
        match &self.kind {
            SourceKind::File(_) => None,
            SourceKind::Code { code, .. } => Some(code),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory code without a path gets `main.php`, and an explicit path is kept.
    #[test]
    fn code_sources_carry_a_logical_path() {
        let default = Source::code("<?php echo 1;");
        assert_eq!(default.path(), Path::new("main.php"));
        assert_eq!(default.code_text(), Some("<?php echo 1;"));
        let placed = Source::code_at("<?php", "/srv/app/index.php");
        assert_eq!(placed.path(), Path::new("/srv/app/index.php"));
        assert_eq!(Source::file("a.php").code_text(), None);
    }
}
