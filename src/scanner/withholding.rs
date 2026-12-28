//! Purpose:
//! Tracks scanner sources discovered, broken or withheld, and prunes executable withheld
//! statements while preserving parsed declarations and structural context.
//!
//! Called from:
//! - Resolver include loading (`record_broken_file`).
//! - Autoload and include resolution (`record_discovered_source`).
//! - Pipeline scan passes (`drop_withheld`) and scanner terminal counts.
//!
//! Key details:
//! - Filesystem identities collapse hardlinks and aliases; discovered paths are recorded
//!   before a loader can fail and discard its local include list.

use std::collections::HashSet;
use std::path::Path;

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};

use super::{file_identity, Active, FileIdentity, ACTIVE};

/// Whether a scan session is running: resolver hooks gate their scan-only behavior on
/// this answer so a build behaves exactly as before. A poisoned lock cannot be a scan
/// session, so the fallback is deliberately `false`: a build must never take a scan path.
pub(crate) fn session_active() -> bool {
    ACTIVE.lock().map(|guard| guard.is_some()).unwrap_or(false)
}

/// Records a source path reached by include or autoload resolution as soon as it is
/// resolved, so report destinations cannot overwrite it even when loading the enclosing
/// file fails later (a name-resolution error inside an autoloaded file, for example).
pub(crate) fn record_discovered_source(path: &std::path::Path) {
    let canonical = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf());
    let display = canonical.display().to_string();
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    if active.recording_suppression > 0 {
        return;
    }
    let identity = canonical_source_path(&display);
    if !active
        .discovered_sources
        .iter()
        .any(|known| canonical_source_path(known) == identity)
    {
        active.discovered_sources.push(display.clone());
    }
    if let Some(owner) = active.load_stack.last().cloned() {
        if !active.discovered_owners.iter().any(|(known, _)| {
            canonical_source_path(known) == identity
        }) {
            active.discovered_owners.push((display, owner));
        }
    }
}

/// Records an existing source path reached by an include while its enclosing chain is already
/// withheld, so report destinations cannot overwrite it. This does not add the file to the
/// analyzed closure or emit a withheld finding of its own.
pub(crate) fn record_protected_source(path: &std::path::Path) {
    let canonical = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf());
    let display = canonical.display().to_string();
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    if active.recording_suppression > 0 {
        return;
    }
    let identity = canonical_source_path(&display);
    if !active
        .protected_sources
        .iter()
        .any(|known| canonical_source_path(known) == identity)
    {
        active.protected_sources.push(display);
    }
}

/// Marks the start of loading one autoload file so sources resolved during it record
/// their failing owner for accurate withheld attribution.
pub(crate) fn begin_source_load(path: &Path) {
    let canonical = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf());
    let display = canonical.display().to_string();
    let mut session = ACTIVE.lock().expect("scan session lock");
    if let Some(active) = session.as_mut() {
        if active.recording_suppression == 0 {
            active.load_stack.push(display);
        }
    }
}

/// Ends the current autoload loading scope.
pub(crate) fn end_source_load() {
    let mut session = ACTIVE.lock().expect("scan session lock");
    if let Some(active) = session.as_mut() {
        if active.recording_suppression == 0 {
            active.load_stack.pop();
        }
    }
}

/// Starts suppressing scanner-state recording while a probe reruns autoload on a clone.
pub(crate) fn begin_recording_suppression() {
    let mut session = ACTIVE.lock().expect("scan session lock");
    if let Some(active) = session.as_mut() {
        active.recording_suppression += 1;
    }
}

/// Ends recording suppression opened by [`begin_recording_suppression`] and returns the
/// broken/withheld paths observed during the probe so callers can strip their statements.
pub(crate) fn end_recording_suppression() -> Vec<String> {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return Vec::new();
    };
    active.recording_suppression = active.recording_suppression.saturating_sub(1);
    if active.recording_suppression == 0 {
        std::mem::take(&mut active.suppressed_held_paths)
    } else {
        Vec::new()
    }
}

/// Records an included file that failed to parse, plus every file on the include
/// chain above it (the path from the entry to the broken file) as withheld from
/// analysis. Called from the resolver's include processing in scan mode.
pub(crate) fn record_broken_file(path: &std::path::Path, error: &CompileError, chain: &[std::path::PathBuf]) {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    let display = path.display().to_string();
    let canonical = path
        .canonicalize()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| display.clone());
    if active.recording_suppression > 0 {
        for key in [display, canonical] {
            if !active.suppressed_held_paths.contains(&key) {
                active.suppressed_held_paths.push(key);
            }
        }
        for ancestor in chain {
            let ancestor_display = ancestor.display().to_string();
            let ancestor_canonical = ancestor
                .canonicalize()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| ancestor_display.clone());
            for key in [ancestor_display, ancestor_canonical] {
                if !active.suppressed_held_paths.contains(&key) {
                    active.suppressed_held_paths.push(key);
                }
            }
        }
        return;
    }
    // The broken row is recorded once, but every parse failure still contributes its
    // ancestor chain: a later independent subtree that includes the same broken file
    // must name its own chain as withheld. Compare canonical identities so two spellings
    // of one file do not duplicate the finding.
    let broken_identity = file_identity(Path::new(&display));
    if !active
        .broken
        .iter()
        .any(|(existing, _, _)| file_identity(Path::new(existing)) == broken_identity)
    {
        let diagnostic = error.message.clone();
        active.broken.push((display.clone(), error.span, diagnostic));
    }
    active
        .withheld
        .retain(|(path, _)| file_identity(Path::new(path)) != broken_identity);
    for key in [&display, &canonical] {
        if !active.held_keys.contains(key) {
            active.held_keys.push(key.clone());
        }
    }
    for ancestor in chain {
        let ancestor_display = ancestor.display().to_string();
        let ancestor_canonical = ancestor
            .canonicalize()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| ancestor_display.clone());
        for key in [&ancestor_display, &ancestor_canonical] {
            if !active.held_keys.contains(key) {
                active.held_keys.push(key.clone());
            }
        }
        let ancestor_identity = file_identity(Path::new(&ancestor_display));
        if active
            .broken
            .iter()
            .any(|(path, _, _)| file_identity(Path::new(path)) == ancestor_identity)
        {
            continue;
        }
        if active
            .withheld
            .iter()
            .any(|(path, _)| file_identity(Path::new(path)) == ancestor_identity)
        {
            continue;
        }
        active.withheld.push((ancestor_display, display.clone()));
    }
}

/// Marks every ancestor in `chain` withheld when an include resolves to an already-held
/// target (broken file or withheld ancestor), without recording a second broken row.
pub(crate) fn record_held_include_target(
    target: &std::path::Path,
    chain: &[std::path::PathBuf],
) {
    if chain.is_empty() {
        return;
    }
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    if active.recording_suppression > 0 {
        let target_display = target.display().to_string();
        let target_canonical = target
            .canonicalize()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| target_display.clone());
        for key in [target_display, target_canonical] {
            if !active.suppressed_held_paths.contains(&key) {
                active.suppressed_held_paths.push(key);
            }
        }
        for ancestor in chain {
            let ancestor_display = ancestor.display().to_string();
            let ancestor_canonical = ancestor
                .canonicalize()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| ancestor_display.clone());
            for key in [ancestor_display, ancestor_canonical] {
                if !active.suppressed_held_paths.contains(&key) {
                    active.suppressed_held_paths.push(key);
                }
            }
        }
        return;
    }
    let target_identity = file_identity(target);
    let root = active
        .broken
        .iter()
        .find(|(path, _, _)| file_identity(std::path::Path::new(path)) == target_identity)
        .map(|(path, _, _)| path.clone())
        .or_else(|| {
            active
                .withheld
                .iter()
                .find(|(path, _)| file_identity(std::path::Path::new(path)) == target_identity)
                .map(|(_, root)| root.clone())
        })
        .unwrap_or_else(|| target.display().to_string());
    for ancestor in chain {
        let ancestor_display = ancestor.display().to_string();
        let ancestor_canonical = ancestor
            .canonicalize()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| ancestor_display.clone());
        for key in [&ancestor_display, &ancestor_canonical] {
            if !active.held_keys.contains(key) {
                active.held_keys.push(key.clone());
            }
        }
        let ancestor_identity = file_identity(std::path::Path::new(&ancestor_display));
        if active
            .broken
            .iter()
            .any(|(path, _, _)| file_identity(std::path::Path::new(path)) == ancestor_identity)
        {
            continue;
        }
        if active
            .withheld
            .iter()
            .any(|(path, _)| file_identity(std::path::Path::new(path)) == ancestor_identity)
        {
            continue;
        }
        active.withheld.push((ancestor_display, root.clone()));
    }
}

/// Removes executable statements from withheld closure files, so the checker does not
/// refuse names the broken include owned. Parsed ancestors keep their DECLARATIONS: a healthy
/// file calling one must still resolve. Their bodies are checked and any blocker whose span
/// belongs to a withheld file is filtered by [`push_blocker`].
pub(crate) fn drop_withheld(program: &mut Vec<Stmt>) {
    let session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_ref() else {
        return;
    };
    if active.held_keys.is_empty() {
        return;
    }
    drop_held_statements(program, active);
}

/// Recursively drops withheld executable statements while keeping source declarations and
/// structural wrappers (include guards, namespace blocks and synthetic groups).
fn drop_held_statements(statements: &mut Vec<Stmt>, active: &Active) {
    statements.retain_mut(|statement| prune_held_statement(statement, active));
}

/// Prunes one statement, descending into every control-flow and declaration body unless the
/// statement itself is a withheld declaration whose parsed body stays for the checker.
fn prune_held_statement(statement: &mut Stmt, active: &Active) -> bool {
    let held = statement
        .span
        .source_path()
        .is_some_and(|path| active.is_held_path(&path));
    if held && is_control_wrapper(&statement.kind) {
        let mut kept = Vec::new();
        take_retained_children(statement, active, &mut kept);
        if kept.is_empty() {
            return false;
        }
        statement.kind = StmtKind::Synthetic(kept);
        return true;
    }
    match &mut statement.kind {
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            drop_held_statements(then_body, active);
            for (_, body) in elseif_clauses {
                drop_held_statements(body, active);
            }
            if let Some(body) = else_body {
                drop_held_statements(body, active);
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            drop_held_statements(then_body, active);
            if let Some(body) = else_body {
                drop_held_statements(body, active);
            }
        }
        StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } => {
            drop_held_statements(body, active);
        }
        StmtKind::For { init, update, body, .. } => {
            let drop_init = init
                .as_deref_mut()
                .is_some_and(|stmt| !prune_held_statement(stmt, active));
            if drop_init {
                *init = None;
            }
            let drop_update = update
                .as_deref_mut()
                .is_some_and(|stmt| !prune_held_statement(stmt, active));
            if drop_update {
                *update = None;
            }
            drop_held_statements(body, active);
        }
        StmtKind::Foreach { body, .. } => drop_held_statements(body, active),
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                drop_held_statements(body, active);
            }
            if let Some(body) = default {
                drop_held_statements(body, active);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            drop_held_statements(try_body, active);
            for catch in catches {
                drop_held_statements(&mut catch.body, active);
            }
            if let Some(body) = finally_body {
                drop_held_statements(body, active);
            }
        }
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => drop_held_statements(body, active),
        StmtKind::FunctionDecl { body, .. } => drop_held_statements(body, active),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. } => {
            for method in methods {
                drop_held_statements(&mut method.body, active);
            }
        }
        _ => {}
    }
    if held {
        if is_structural(&statement.kind) {
            return true;
        }
        if is_declaration(&statement.kind) {
            neutralize_held_declaration(statement);
            return true;
        }
        return statement_has_retained_body(statement);
    }
    true
}

/// Whether a statement is an executable control-flow wrapper whose body carries declarations
/// that must survive withholding without keeping its header expressions.
fn is_control_wrapper(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::If { .. }
            | StmtKind::IfDef { .. }
            | StmtKind::While { .. }
            | StmtKind::DoWhile { .. }
            | StmtKind::For { .. }
            | StmtKind::Foreach { .. }
            | StmtKind::Switch { .. }
            | StmtKind::Try { .. }
    )
}

/// Moves every retained declaration/structural statement out of a held control wrapper,
/// discarding its condition, header, patterns and executable non-declaration bodies.
fn take_retained_children(statement: &mut Stmt, active: &Active, out: &mut Vec<Stmt>) {
    let mut take = |body: &mut Vec<Stmt>| {
        drop_held_statements(body, active);
        let retained = std::mem::take(body);
        extract_retained_declarations(retained, out);
    };
    match &mut statement.kind {
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            take(then_body);
            for (_, body) in elseif_clauses {
                take(body);
            }
            if let Some(body) = else_body {
                take(body);
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            take(then_body);
            if let Some(body) = else_body {
                take(body);
            }
        }
        StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } => take(body),
        StmtKind::For { body, .. } => take(body),
        StmtKind::Foreach { body, .. } => take(body),
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                take(body);
            }
            if let Some(body) = default {
                take(body);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            take(try_body);
            for catch in catches {
                take(&mut catch.body);
            }
            if let Some(body) = finally_body {
                take(body);
            }
        }
        _ => {}
    }
}

/// Extracts only declaration shells and namespace/import context from a discarded
/// executable branch, dropping includes/statements that were never reachable through a
/// withheld wrapper.
fn extract_retained_declarations(statements: Vec<Stmt>, out: &mut Vec<Stmt>) {
    for mut statement in statements {
        if is_declaration(&statement.kind) {
            neutralize_held_declaration(&mut statement);
            clear_declaration_bodies(&mut statement);
            out.push(statement);
            continue;
        }
        if is_structural(&statement.kind) {
            match &mut statement.kind {
                StmtKind::NamespaceBlock { body, .. }
                | StmtKind::IncludeOnceGuard { body, .. }
                | StmtKind::Synthetic(body) => {
                    let nested = std::mem::take(body);
                    extract_retained_declarations(nested, out);
                }
                StmtKind::NamespaceDecl { .. } | StmtKind::UseDecl { .. } => {
                    out.push(statement);
                }
                _ => {}
            }
            continue;
        }
        if is_control_wrapper(&statement.kind) {
            match &mut statement.kind {
                StmtKind::If {
                    then_body,
                    elseif_clauses,
                    else_body,
                    ..
                } => {
                    extract_retained_declarations(std::mem::take(then_body), out);
                    for (_, body) in elseif_clauses {
                        extract_retained_declarations(std::mem::take(body), out);
                    }
                    if let Some(body) = else_body {
                        extract_retained_declarations(std::mem::take(body), out);
                    }
                }
                StmtKind::IfDef { then_body, else_body, .. } => {
                    extract_retained_declarations(std::mem::take(then_body), out);
                    if let Some(body) = else_body {
                        extract_retained_declarations(std::mem::take(body), out);
                    }
                }
                StmtKind::While { body, .. }
                | StmtKind::DoWhile { body, .. }
                | StmtKind::For { body, .. }
                | StmtKind::Foreach { body, .. } => {
                    extract_retained_declarations(std::mem::take(body), out);
                }
                StmtKind::Switch { cases, default, .. } => {
                    for (_, body) in cases {
                        extract_retained_declarations(std::mem::take(body), out);
                    }
                    if let Some(body) = default {
                        extract_retained_declarations(std::mem::take(body), out);
                    }
                }
                StmtKind::Try {
                    try_body,
                    catches,
                    finally_body,
                } => {
                    extract_retained_declarations(std::mem::take(try_body), out);
                    for catch in catches {
                        extract_retained_declarations(std::mem::take(&mut catch.body), out);
                    }
                    if let Some(body) = finally_body {
                        extract_retained_declarations(std::mem::take(body), out);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Clears executable declaration bodies on a declaration shell extracted from unreachable
/// withheld code while leaving its signature and declared names visible.
fn clear_declaration_bodies(statement: &mut Stmt) {
    match &mut statement.kind {
        StmtKind::FunctionDecl { body, .. } => body.clear(),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. } => {
            for method in methods {
                method.body.clear();
                method.has_body = false;
            }
        }
        _ => {}
    }
}

/// Replaces executable initializers/defaults on a withheld declaration with neutral values
/// while keeping its signature and declared names visible to healthy callers.
fn neutralize_held_declaration(statement: &mut Stmt) {
    let span = statement.span;
    match &mut statement.kind {
        StmtKind::FunctionDecl { params, .. } => {
            for (_, _, default, _) in params {
                if default.is_some() {
                    *default = Some(Expr::new(ExprKind::Null, span));
                }
            }
        }
        StmtKind::ClassDecl {
            properties,
            constants,
            methods,
            ..
        }
        | StmtKind::InterfaceDecl {
            properties,
            constants,
            methods,
            ..
        }
        | StmtKind::TraitDecl {
            properties,
            constants,
            methods,
            ..
        } => {
            for property in properties {
                if property.default.is_some() {
                    property.default = Some(Expr::new(ExprKind::Null, span));
                }
            }
            for constant in constants {
                constant.value = Expr::new(ExprKind::Null, span);
            }
            for method in methods {
                for (_, _, default, _) in &mut method.params {
                    if default.is_some() {
                        *default = Some(Expr::new(ExprKind::Null, span));
                    }
                }
            }
        }
        StmtKind::EnumDecl {
            cases,
            constants,
            methods,
            ..
        } => {
            for case in cases {
                if case.value.is_some() {
                    case.value = Some(Expr::new(ExprKind::Null, span));
                }
            }
            for constant in constants {
                constant.value = Expr::new(ExprKind::Null, span);
            }
            for method in methods {
                for (_, _, default, _) in &mut method.params {
                    if default.is_some() {
                        *default = Some(Expr::new(ExprKind::Null, span));
                    }
                }
            }
        }
        StmtKind::ConstDecl { value, .. } => {
            *value = Expr::new(ExprKind::Null, span);
        }
        _ => {}
    }
}

/// Whether a control-flow statement still carries a retained body after filtering (a withheld
/// wrapper that only held executable code is dropped; one carrying a declaration survives).
fn statement_has_retained_body(statement: &Stmt) -> bool {
    match &statement.kind {
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            !then_body.is_empty()
                || elseif_clauses.iter().any(|(_, body)| !body.is_empty())
                || else_body.as_ref().is_some_and(|body| !body.is_empty())
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            !then_body.is_empty() || else_body.as_ref().is_some_and(|body| !body.is_empty())
        }
        StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } => !body.is_empty(),
        StmtKind::For { body, .. } => !body.is_empty(),
        StmtKind::Foreach { body, .. } => !body.is_empty(),
        StmtKind::Switch { cases, default, .. } => {
            cases.iter().any(|(_, body)| !body.is_empty())
                || default.as_ref().is_some_and(|body| !body.is_empty())
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            !try_body.is_empty()
                || catches.iter().any(|catch| !catch.body.is_empty())
                || finally_body.as_ref().is_some_and(|body| !body.is_empty())
        }
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => !body.is_empty(),
        _ => false,
    }
}

/// Whether a statement declares a symbol a healthy file may still reference.
fn is_declaration(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::FunctionDecl { .. }
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::FunctionVariantMark { .. }
            | StmtKind::ConstDecl { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ExternGlobalDecl { .. }
    )
}

/// Whether a statement only carries other statements and must be traversed even when its
/// borrowed span points at a withheld file.
fn is_structural(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::IncludeOnceGuard { .. }
            | StmtKind::NamespaceBlock { .. }
            | StmtKind::Synthetic(_)
            // Namespace/import context markers are not executable code; dropping them
            // would re-scope the kept declarations of a withheld file.
            | StmtKind::NamespaceDecl { .. }
            | StmtKind::UseDecl { .. }
    )
}

/// Removes statements originating in probe-withheld source paths from a cloned autoload
/// closure before the prelude detectors inspect it, so a broken include's executable code
/// cannot contribute capability groups while healthy autoload files still do.
pub(crate) fn strip_probe_held_statements(statements: &mut Vec<Stmt>, held: &[String]) {
    statements.retain_mut(|statement| {
        if statement
            .span
            .source_path()
            .is_some_and(|path| probe_path_is_held(&path, held))
        {
            return false;
        }
        strip_nested_probe_statements(statement, held);
        true
    });
}

/// Recurses into every nested statement container after the statement itself was kept.
fn strip_nested_probe_statements(statement: &mut Stmt, held: &[String]) {
    match &mut statement.kind {
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            strip_probe_held_statements(then_body, held);
            for (_, body) in elseif_clauses {
                strip_probe_held_statements(body, held);
            }
            if let Some(body) = else_body {
                strip_probe_held_statements(body, held);
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            strip_probe_held_statements(then_body, held);
            if let Some(body) = else_body {
                strip_probe_held_statements(body, held);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => strip_probe_held_statements(body, held),
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                if probe_path_is_held_stmt(init, held) {
                    *init = Box::new(Stmt::new(StmtKind::Synthetic(Vec::new()), init.span));
                } else {
                    strip_nested_probe_statements(init, held);
                }
            }
            if let Some(update) = update {
                if probe_path_is_held_stmt(update, held) {
                    *update = Box::new(Stmt::new(StmtKind::Synthetic(Vec::new()), update.span));
                } else {
                    strip_nested_probe_statements(update, held);
                }
            }
            strip_probe_held_statements(body, held);
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                strip_probe_held_statements(body, held);
            }
            if let Some(body) = default {
                strip_probe_held_statements(body, held);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            strip_probe_held_statements(try_body, held);
            for catch in catches {
                strip_probe_held_statements(&mut catch.body, held);
            }
            if let Some(body) = finally_body {
                strip_probe_held_statements(body, held);
            }
        }
        StmtKind::FunctionDecl { body, .. } => strip_probe_held_statements(body, held),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. } => {
            for method in methods {
                strip_probe_held_statements(&mut method.body, held);
            }
        }
        _ => {}
    }
}

/// Whether one statement's source path was observed as withheld during the probe.
fn probe_path_is_held_stmt(statement: &Stmt, held: &[String]) -> bool {
    statement
        .span
        .source_path()
        .is_some_and(|path| probe_path_is_held(&path, held))
}

/// Compares a source path against probe-withheld spellings and canonical paths.
fn probe_path_is_held(path: &str, held: &[String]) -> bool {
    if held.iter().any(|known| known == path) {
        return true;
    }
    std::fs::canonicalize(path)
        .ok()
        .is_some_and(|canonical| {
            let canonical = canonical.display().to_string();
            held.iter().any(|known| known == &canonical)
        })
}

impl Active {
    /// Whether a source path belongs to a broken or withheld file. Canonicalizing the
    /// span spelling makes `lib/a.php`, `./lib/a.php` and the resolver's absolute path agree.
    pub(super) fn is_held_path(&self, path: &str) -> bool {
        if self.held_keys.iter().any(|key| key == path)
            || self.suppressed_held_paths.iter().any(|key| key == path)
        {
            return true;
        }
        std::fs::canonicalize(path)
            .ok()
            .is_some_and(|canonical| {
                let canonical = canonical.display().to_string();
                self.held_keys.iter().any(|key| key == &canonical)
                    || self.suppressed_held_paths.iter().any(|key| key == &canonical)
            })
    }

    /// Whether one diagnostic span points into a withheld file.
    pub(super) fn is_held_span(&self, span: crate::span::Span) -> bool {
        span.source_path()
            .is_some_and(|path| self.is_held_path(&path))
    }

    /// Counts the distinct unscannable files by physical identity, so a file that is both
    /// broken and an ancestor of another broken file (or a hardlink spelling) is counted once.
    pub(super) fn unscannable_files(&self) -> usize {
        let mut files: HashSet<FileIdentity> = HashSet::new();
        for (path, _, _) in &self.broken {
            files.insert(file_identity(Path::new(path)));
        }
        for (path, _) in &self.withheld {
            files.insert(file_identity(Path::new(path)));
        }
        files.len()
    }
}

/// Canonical identity of a source path for counting and withholding checks.
fn canonical_source_path(path: &str) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| std::path::PathBuf::from(path))
}
