//! Artifact kind produced by the compiler (`--emit` target), shared by the
//! root `codegen` module and the extracted runtime-cache builder.

/// already yields PIE binaries.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Emit {
    Executable,
    Cdylib,
    Staticlib,
    /// A real PHP module with host-owned Zend registration and request snapshots.
    Phpext,
}

impl Emit {
    /// Returns whether this artifact is a library exposing `#[Export]`
    /// trampolines and lifecycle symbols rather than a process entry point.
    pub fn is_library(self) -> bool {
        matches!(self, Emit::Cdylib | Emit::Staticlib | Emit::Phpext)
    }
}
