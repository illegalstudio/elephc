//! Purpose:
//! Resolves static Composer autoload mappings and supported SPL registration patterns.
//! Prefixes Composer `autoload.files` and inlines class files discovered by the AOT autoload registry.
//!
//! Called from:
//! - `crate::pipeline::compile()`
//!
//! Key details:
//! - Runtime autoload callbacks cannot run in native binaries; supported rules are interpreted at compile time.
//! - Composer files execute before the entry program while class-triggered files splice before first use.
//! - `run_collecting_included` additionally surfaces the canonical path of every file the pass
//!   loaded, which `crate::opcache_prelude` bakes into the OPcache script manifest.
//! - Every loaded file is lexed with a fresh source identity that continues the compile's
//!   counter (its includes too), so its spans never equal another file's in span-keyed maps.

mod alias;
mod dev_packages;
pub mod prelude_probe;
mod index;
mod interpret;
mod registry;
mod rule;
mod walk;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub use dev_packages::phpunit_closure;
pub use registry::Registry;

use crate::errors::CompileError;
use crate::parser::ast::Program;
use crate::parser::ast::Stmt;
use crate::span::Span;

use walk::{collect_declared_fqns, collect_declared_functions, collect_reference_points};


/// Run the autoload pass over a fully resolver+name_resolver-processed
/// program. For every canonical class reference that isn't declared in
/// the program, look it up first in the composer.json PSR-4 index and
/// then in the user-registered closure rules; parse the referenced file,
/// run resolver+name_resolver on it, and append. Iterate until stable.
///
/// This is the loaded-set-discarding wrapper over [`run_collecting_included`], kept for the
/// call sites that do not bake the OPcache script manifest (the `ir_lower` and
/// `tests/codegen/support` harnesses); only `crate::pipeline` takes the longer form.
#[allow(dead_code)] // Consumed by the test harnesses; `crate::pipeline` uses the collecting form.
pub fn run(
    program: Program,
    base_dir: &Path,
    registry: &Registry,
) -> Result<Program, CompileError> {
    run_collecting_included(program, base_dir, registry).map(|(program, _)| program)
}

/// Same as [`run`], but also returns the CANONICAL path of every source file this pass
/// pulled into the program, each exactly once:
/// - Composer `autoload.files` (the always-included list),
/// - every PSR-4 / SPL-rule class file resolved by the fixpoint below,
/// - every `include`/`require` target those files themselves pull in (an autoloaded class
///   file that `require`s a helper compiles that helper into the binary too, so it is just
///   as much a cached script).
///
/// The first two come from the pass's own `included` set, which is already canonicalized
/// with `Path::canonicalize` — the SAME normalization `__FILE__` bakes
/// (`crate::magic_constants::file_pass`) — so the paths are directly comparable with
/// `crate::opcache_prelude::ScriptEntry::path`. The third comes from
/// `resolver::resolve_collecting_includes`, canonicalized identically.
///
/// Nested include paths are accumulated SEPARATELY from `included` rather than being
/// folded into it: `included` doubles as the "already autoloaded" guard, and seeding it
/// with include targets would change which files the fixpoint loads. Keeping them apart
/// makes this function's autoload behavior byte-identical to [`run`]'s.
///
/// The vector is SORTED so a build is byte-reproducible.
pub fn run_collecting_included(
    program: Program,
    base_dir: &Path,
    registry: &Registry,
) -> Result<(Program, Vec<PathBuf>), CompileError> {
    let (program, autoload_files, _included) = run_collecting_included_with_defines(program, base_dir, registry, &HashSet::new())?;
    Ok((program, autoload_files))
}

/// Runs autoload expansion while applying conditional symbols to every physical file loaded.
pub fn run_collecting_included_with_defines(
    program: Program,
    base_dir: &Path,
    registry: &Registry,
    defines: &HashSet<String>,
) -> Result<(Program, Vec<PathBuf>, Vec<PathBuf>), CompileError> {
    let (program, autoload_files, included) =
        crate::compiler_stack::with_compiler_stack(|| {
            run_collecting_included_on_compiler_stack(program, base_dir, registry, defines)
        })?;
    Ok((program, autoload_files, included))
}

/// Expands autoloads after the public entry point has established the recursive stack budget.
fn run_collecting_included_on_compiler_stack(
    mut program: Program,
    base_dir: &Path,
    registry: &Registry,
    defines: &HashSet<String>,
) -> Result<(Program, Vec<PathBuf>, Vec<PathBuf>), CompileError> {
    if registry.is_empty() {
        return Ok((program, Vec::new(), Vec::new()));
    }
    let mut included: HashSet<PathBuf> = HashSet::new();
    let mut nested_includes: HashSet<PathBuf> = HashSet::new();
    const MAX_ITERATIONS: usize = 64;

    // -- prefix always-included files first --
    // composer.json's `autoload.files` declares files that must always be
    // included. Prefix them in Composer order so their top-level statements
    // execute before the entry program.
    let mut prefix: Program = Vec::new();
    for path in registry.always_included_files() {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if included.insert(canonical.clone()) {
            // Earlier `files` entries and the entry program are already part of the program.
            let known = collect_declared_functions(&prefix).into_iter()
                .chain(collect_declared_functions(&program)).collect::<Vec<_>>();
            let (loaded, loaded_includes) =
                match load_autoloaded_file(&canonical, base_dir, defines, &known) {
                    Ok(loaded) => loaded,
                    Err(error) if crate::scanner::session_active() => {
                        crate::scanner::record_broken_file(&canonical, &error, &[]);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
            nested_includes.extend(loaded_includes);
            prefix.extend(loaded);
        }
    }
    if !prefix.is_empty() {
        prefix.extend(program);
        program = prefix;
    }

    for _ in 0..MAX_ITERATIONS {
        let mut declared = collect_declared_fqns(&program);
        seed_builtin_declared_fqns(&mut declared);
        let known_functions = collect_declared_functions(&program);
        let reference_points = collect_reference_points(&program);
        let mut insertions: Vec<(usize, Program)> = Vec::new();
        for (stmt_idx, fqn) in reference_points {
            if declared.contains(&fqn) {
                continue;
            }
            if let Some(path) = resolve_class(&fqn, registry) {
                let canonical = path.canonicalize().unwrap_or(path);
                if included.insert(canonical.clone()) {
                    let (loaded, loaded_includes) =
                        match load_autoloaded_file(&canonical, base_dir, defines, &known_functions) {
                            Ok(loaded) => loaded,
                            Err(error) if crate::scanner::session_active() => {
                                crate::scanner::record_broken_file(&canonical, &error, &[]);
                                continue;
                            }
                            Err(error) => return Err(error),
                        };
                    nested_includes.extend(loaded_includes);
                    insertions.push((stmt_idx, loaded));
                }
            }
        }
        if insertions.is_empty() {
            break;
        }
        let mut offset = 0usize;
        for (stmt_idx, loaded) in insertions {
            let insert_at = stmt_idx + offset;
            offset += loaded.len();
            program.splice(insert_at..insert_at, loaded);
        }
    }

    // Autoload provenance covers every file this pass loaded: the always-included
    // `files` entries, every PSR-4 or user-rule class file resolved on demand, and every
    // include those files pulled in; the entry source is not in `included`.
    let mut autoload_files: Vec<PathBuf> =
        included.iter().cloned().chain(nested_includes.iter().cloned()).collect();
    included.extend(nested_includes);
    autoload_files.sort();
    autoload_files.dedup();
    let mut loaded_files: Vec<PathBuf> = included.into_iter().collect();
    loaded_files.sort();
    Ok((program, autoload_files, loaded_files))
}

/// Lower any top-level literal `class_alias()` calls left after another
/// expansion pass, such as resolver includes or autoloaded files.
/// Rejects explicitly disabled autoload on eligible source forms before constant folding.
pub fn collect_aliases(program: Program) -> Result<Program, CompileError> {
    alias::validate_alias_autoload(&program)?;
    Ok(alias::collect_aliases(program))
}

/// Inserts PHP's built-in class-like names into `declared` so that references
/// to types like `Exception`, `stdClass`, and `Iterator` are never treated as
/// autoload demands. Called at the start of each autoload iteration.
fn seed_builtin_declared_fqns(declared: &mut HashSet<String>) {
    // Every catalogued builtin class-like (`Exception`, `stdClass`, `Iterator`, `PDO`, ...)
    // is seeded into the declared FQN set so references to it are never autoload demands.
    for name in crate::types::builtin_classes::builtin_class_like_names() {
        declared.insert((*name).to_string());
    }
}

/// Try the resolution chain in order: composer.json PSR-4 first, then each
/// user-registered closure rule. Returns the first rule that produces a
/// path matching an existing file on disk.
fn resolve_class(fqn: &str, registry: &Registry) -> Option<PathBuf> {
    if let Some(path) = registry.psr4().lookup(fqn) {
        return Some(path.to_path_buf());
    }
    for rule in registry.rules() {
        if let Some(path) = interpret::resolve(rule, fqn) {
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Load, parse, and resolve a single autoloaded PHP file — with `known_functions`, the functions
/// the program already declares, as fallbacks for its unqualified calls — returning its statements plus the
/// canonical paths of every `include`/`require` target the file itself pulled in (surfaced for
/// the OPcache script manifest — see [`run_collecting_included`]).
fn load_autoloaded_file(
    path: &Path,
    base_dir: &Path,
    defines: &HashSet<String>,
    known_functions: &[String],
) -> Result<(Program, Vec<PathBuf>), CompileError> {
    crate::scanner::begin_source_load(path);
    let result = load_autoloaded_file_inner(path, base_dir, defines, known_functions);
    crate::scanner::end_source_load();
    result
}

/// Loads one autoloaded source inside the scanner owner scope opened by its caller.
fn load_autoloaded_file_inner(
    path: &Path,
    base_dir: &Path,
    defines: &HashSet<String>,
    known_functions: &[String],
) -> Result<(Program, Vec<PathBuf>), CompileError> {
    // Record the path before reading or resolving so report destinations cannot
    // overwrite it when loading this file fails before returning its includes.
    crate::scanner::record_discovered_source(path);
    let content = std::fs::read_to_string(path).map_err(|e| {
        CompileError::new(
            Span::dummy(),
            &format!("Autoload: cannot read '{}': {}", path.display(), e),
        )
    })?;
    let file_label = path.display().to_string();
    let source_mode = crate::source::SourceMode::from_path(path);
    // Its own source identity, continuing the compile's counter. Lexed with the entry file's
    // identity 0, a statement here shared its span with the statement at the same line and
    // column of the entry and of every other autoloaded file, so span-keyed checker results (a
    // readonly write guard, a builtin call type, a binding decision) leaked between them: one
    // class got another class's readonly guard (issue #1445).
    let source_id = Span::fresh_source_id();
    Span::register_source_path(source_id, file_label.clone());
    let tokens =
        crate::lexer::tokenize_with_mode_and_source_id(&content, source_mode, source_id)
            .map_err(|e| e.with_file(file_label.clone()))?;
    let parsed = crate::parser::parse_with_mode(&tokens, source_mode)
        .map_err(|e| e.with_file(file_label.clone()))?;
    let parsed =
        crate::source::finalize_physical_program(parsed, &content, path, source_mode, defines)?;
    // `continuing`, not the root entry: the root one rewinds the source identities, which handed
    // this file's includes the identities of the entry program's includes.
    let (resolved, nested_includes) =
        crate::resolver::resolve_collecting_includes_continuing_from(
            parsed,
            path.parent().unwrap_or(base_dir),
            defines,
            path,
        )?;
    // A file withheld behind a broken include is not executable; strip its statements before
    // alias validation so a dead `class_alias(..., false)` cannot turn it into a broken load.
    let resolved = if crate::scanner::session_active() {
        let mut resolved = resolved;
        crate::scanner::drop_withheld(&mut resolved);
        resolved
    } else {
        resolved
    };
    let resolved = collect_aliases(resolved).map_err(|e| e.with_file(file_label.clone()))?;
    let canonicalized: Vec<Stmt> =
        crate::name_resolver::resolve_with_declared_functions(resolved, known_functions)?;
    // name_resolver has already flattened namespace nodes and canonicalized
    // declarations, so we splice the statements directly into the top-level
    // program.
    Ok((canonicalized, nested_includes))
}
