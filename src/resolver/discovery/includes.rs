//! Purpose:
//! Discovers declarations exposed by a single statically resolvable include.
//! Parses and resolves included files enough to expose declarations and function variants.
//!
//! Called from:
//! - `crate::resolver::discovery::stmts::discover_stmts()`.
//!
//! Key details:
//! - Include discovery uses the caller's constants and base path but records declarations by included file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::errors::CompileError;
use crate::parser::ast::Expr;

use super::output::{DiscoveryOutput, FunctionVariantRegistry};
use super::stmts::discover_stmts;
use super::super::declarations::extract_discoverable_declarations;
use super::super::engine::resolve_stmts;
use super::super::files::{parse_file, resolve_path};
use super::super::include_path::fold_include_path;
use super::super::state::ResolveState;

/// Processes a statically resolvable `include`/`require` statement.
///
/// Parses the included file, discovers declarations and function variants within it,
/// and registers them with `output`. Handles `include_once`/`require_once` semantics
/// by tracking `loaded_paths`. Detects circular includes and reports them as errors
/// unless the include is `once`-guarded (in which case it returns early silently).
///
/// Inputs:
/// - `path`: path expression evaluated via `fold_include_path`
/// - `once`: if true, the file is included at most once per program
/// - `required`: if true, missing files cause a compile error
/// - `base_dir`: directory used to resolve relative paths
/// - `loaded_paths`: canonical paths already included (accumulator)
/// - `include_chain`: current inclusion stack for circular include detection
/// - `state`: resolver state passed through (namespace/imports saved and restored)
/// - `output`: discovery output accumulator
///
/// Side effects:
/// - Pushes to/pops from `include_chain`
/// - Inserts into `loaded_paths`
/// - Saves and restores `state.namespace` and `state.const_imports`
pub(super) fn discover_include(
    path: &Expr,
    once: bool,
    required: bool,
    span: crate::span::Span,
    base_dir: &Path,
    loaded_paths: &mut HashSet<PathBuf>,
    include_chain: &mut Vec<PathBuf>,
    state: &mut ResolveState,
    output: &mut DiscoveryOutput,
) -> Result<(), CompileError> {
    if include_chain.len() >= super::super::MAX_INCLUDE_DEPTH {
        return Err(CompileError::new(
            span,
            "maximum include depth exceeded",
        ));
    }
    if crate::scanner::session_active()
        && include_chain
            .iter()
            .any(|held| crate::scanner::path_is_held(held))
    {
        // A statically resolvable target still exists as user source even though the
        // enclosing withheld chain prevents loading it: protect it from report destinations
        // without parsing, recursing or reporting load errors.
        if let Ok(path_str) = fold_include_path(path, state) {
            let resolved = resolve_path(&path_str, base_dir);
            if resolved.exists() {
                crate::scanner::record_protected_source(&resolved);
            }
        }
        return Ok(());
    }
    let path_str = fold_include_path(path, state).map_err(|msg| CompileError::new(span, &msg))?;
    let resolved = resolve_path(&path_str, base_dir);
    let canonical = resolved.canonicalize().unwrap_or_else(|_| resolved.clone());
    if crate::scanner::session_active() && crate::scanner::path_is_held(&resolved) {
        crate::scanner::record_held_include_target(&resolved, include_chain);
        return Ok(());
    }

    if !resolved.exists() {
        if required {
            return Err(CompileError::new(
                span,
                &format!("Required file not found: '{}'", path_str),
            ));
        }
        return Ok(());
    }

    // Record discovery-time sources before parsing: a later failure in this file or its
    // enclosing autoloaded file must not make a report destination look safe.
    crate::scanner::record_discovered_source(&resolved);

    if once && loaded_paths.contains(&canonical) {
        return Ok(());
    }

    if include_chain.contains(&canonical) {
        if once {
            return Ok(());
        }
        return Err(CompileError::new(
            span,
            &format!("Circular include detected: '{}'", path_str),
        ));
    }

    let included_stmts = match parse_file(&resolved, span, &state.conditional_defines) {
        Ok(stmts) => stmts,
        Err(error) => {
            // Only a scan tolerates a broken include here: it records the file (its
            // ancestors recorded by the engine's own include processing) and skips the
            // discovery of its contents, letting healthy files keep their analysis.
            if !crate::scanner::session_active() {
                return Err(error);
            }
            crate::scanner::record_broken_file(&resolved, &error, include_chain);
            return Ok(());
        }
    };

    let included_dir = resolved.parent().unwrap_or(base_dir);
    let mut declaration_state = state.clone();
    declaration_state.namespace = None;
    declaration_state.const_imports = HashMap::new();
    include_chain.push(canonical.clone());

    let saved_namespace = state.namespace.clone();
    let saved_imports = state.const_imports.clone();
    state.namespace = None;
    state.const_imports = HashMap::new();
    let mut nested_output = DiscoveryOutput::default();
    discover_stmts(
        &included_stmts,
        included_dir,
        loaded_paths,
        include_chain,
        state,
        &mut nested_output,
    )?;
    state.namespace = saved_namespace;
    state.const_imports = saved_imports;

    let entry_declaration_state = declaration_state.clone();
    let entry_include_chain = include_chain.clone();
    let mut declaration_declared_once = HashSet::new();
    let mut declaration_include_chain = entry_include_chain.clone();
    let mut declaration_state_for_resolution = declaration_state.clone();
    let declaration_function_variants = FunctionVariantRegistry::default();
    let resolved_declarations = resolve_stmts(
        included_stmts.clone(),
        included_dir,
        &mut declaration_declared_once,
        &mut declaration_include_chain,
        &mut declaration_state_for_resolution,
        &declaration_function_variants,
    )?;

    include_chain.pop();
    loaded_paths.insert(canonical.clone());
    if once {
        output.extend_once_guarded(nested_output);
    } else {
        output.extend(nested_output);
    }

    let file_declarations = extract_discoverable_declarations(&resolved_declarations);
    output.push(
        canonical,
        span,
        file_declarations,
        included_stmts,
        included_dir.to_path_buf(),
        entry_declaration_state,
        entry_include_chain,
        !once,
    );

    Ok(())
}
