//! Purpose:
//! Computes compilation artifact paths and post-link capability warnings.
//!
//! Called from:
//! - `crate::pipeline::compile()` and its backend stage.
//!
//! Key details:
//! - Library names follow each target platform's conventional prefix and suffix.

use std::path::{Path, PathBuf};

use crate::codegen::platform::{Platform, Target};
use crate::codegen::{Emit, RuntimeFeatures};

/// Holds the paths for all compilation output files (assembly, object, binary, source map).
pub(super) struct OutputPaths {
    pub(super) asm: PathBuf,
    /// The native object file; `None` for WASM, which assembles in-process and never writes one.
    pub(super) obj: Option<PathBuf>,
    pub(super) bin: PathBuf,
    pub(super) source_map: PathBuf,
    pub(super) header: Option<PathBuf>,
    /// The generated package directory for `--emit npm` (WASM only).
    pub(super) package_dir: Option<PathBuf>,
}

/// Returns the post-link reminder for dynamic eval without optional regex support.
///
/// `runs_interpreted_code` separates a program that EXECUTES code through the interpreter from
/// one that links it only for an OPcache operation — see
/// `crate::ir_lower::module_runs_interpreted_code`. The note is about evaluated code, so it is
/// printed for the first only.
pub(super) fn dynamic_eval_capability_warning(
    runtime_features: RuntimeFeatures,
    runs_interpreted_code: bool,
) -> Option<&'static str> {
    (runtime_features.eval_bridge && runs_interpreted_code && !runtime_features.regex).then_some(concat!(
        "warning: dynamic eval was compiled without optional regex support\n",
        "evaluated code that uses preg_* will fail at runtime; enable it with:\n",
        "  elephc native add pcre2\n",
        "  elephc build --with-regex <source-file>",
    ))
}

/// Computes output paths for .s (assembly), .o (object), binary, and .map (source map) files
/// derived from the input filename, with an optional exact final-artifact path.
///
/// Executable mode produces `<stem>` (no extension). Cdylib mode produces
/// `lib<stem>.so` (Linux) or `lib<stem>.dylib` (macOS), matching the conventional
/// shared-library naming that `dlopen(3)` and linker `-l` flags expect.
pub(super) fn output_paths(
    filename: &str,
    target: Target,
    emit: Emit,
    output: Option<&Path>,
) -> OutputPaths {
    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let parent = path.parent().unwrap_or(Path::new("."));

    // The WebAssembly target emits a `.wat` text module (the readable form, the
    // analogue of `.s`) and a `.wasm` binary (the artifact). It never produces a
    // `.o` object or runs the native linker. NPM packaging writes into a
    // `<stem>-npm/` directory to avoid colliding with the ordinary binary path.
    if target.is_wasm() {
        let package_dir =
            matches!(emit, Emit::NpmPackage).then(|| parent.join(format!("{}-npm", stem)));
        let bin = output.map(Path::to_path_buf).unwrap_or_else(|| {
            package_dir
                .as_ref()
                .map(|dir| dir.join("module.wasm"))
                .unwrap_or_else(|| parent.join(format!("{}.wasm", stem)))
        });
        return OutputPaths {
            asm: parent.join(format!("{}.wat", stem)),
            obj: None,
            bin,
            source_map: parent.join(format!("{}.map", stem)),
            header: None,
            package_dir,
        };
    }

    let bin_name = match emit {
        // NpmPackage is wasm-only; for any native build it never occurs, but keep
        // the match exhaustive by treating it like an executable.
        Emit::Executable | Emit::NpmPackage => stem.to_string(),
        Emit::Cdylib => match target.platform {
            Platform::MacOS => format!("lib{}.dylib", stem),
            Platform::Linux => format!("lib{}.so", stem),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        },
        Emit::Staticlib => format!("lib{}.a", stem),
        Emit::Phpext => format!("{}.so", stem),
    };
    let header_base = output.unwrap_or(path);
    let header_parent = header_base.parent().unwrap_or(Path::new("."));
    let header_stem = header_base
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    OutputPaths {
        asm: parent.join(format!("{}.s", stem)),
        obj: Some(parent.join(format!("{}.o", stem))),
        bin: output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| parent.join(bin_name)),
        source_map: parent.join(format!("{}.map", stem)),
        header: (emit.is_library() && emit != Emit::Phpext).then(|| {
            let name = if output.is_some() && header_stem.starts_with("lib") {
                format!("{header_stem}.h")
            } else {
                format!("lib{header_stem}.h")
            };
            header_parent.join(name)
        }),
        package_dir: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A custom library output that already carries `lib` does not double the header prefix.
    #[test]
    fn library_header_does_not_double_the_lib_prefix() {
        let target = Target::detect_host();
        let paths = output_paths(
            "app.php",
            target,
            Emit::Cdylib,
            Some(Path::new("build/libapp.so")),
        );
        assert_eq!(paths.header.as_deref(), Some(Path::new("build/libapp.h")));
    }

    /// A bare custom library stem still receives the conventional `lib` header prefix.
    #[test]
    fn library_header_prefixes_a_bare_custom_stem() {
        let target = Target::detect_host();
        let paths = output_paths(
            "app.php",
            target,
            Emit::Cdylib,
            Some(Path::new("build/app.so")),
        );
        assert_eq!(paths.header.as_deref(), Some(Path::new("build/libapp.h")));
    }
}
