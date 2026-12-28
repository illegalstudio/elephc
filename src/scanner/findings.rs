//! Purpose:
//! Turns scanner session findings into stable package, blocker and stub rows, and filters
//! declared native packages against manifest/lock/artifact readiness.
//!
//! Called from:
//! - The compiler pipeline scan hooks and the scanner terminal.
//!
//! Key details:
//! - Pushes are deduplicated by package/forced state; reconciliation follows the final link plan.

use std::collections::HashSet;
use std::path::Path;

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

use super::{shell_quote, sweep, Finding, Remediation, Tier, ACTIVE};

/// Collects the catalog sweep over the pre-prelude program, from the pipeline right
/// after the autoload prelude probe.
pub(crate) fn collect_sweep(
    program: &[Stmt],
    autoloaded: &crate::autoload::prelude_probe::AutoloadedPreludes,
) {
    let findings = sweep::sweep(program, autoloaded);
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    active.findings.extend(findings);
}

/// Adds the managed packages a forced `--with-*` flag activates, using the same
/// force-runtime-features and bridge tables the capability report uses. Flags are sorted
/// so shared-package ownership (and the report) is deterministic, and the forced set is
/// kept independently so dead-code reconciliation cannot drop it.
pub(crate) fn collect_forced_packages(forced: &HashSet<String>) {
    let mut flags: Vec<&String> = forced.iter().collect();
    flags.sort();
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    for flag in flags {
        let packages = crate::cli::native_packages_for_flag(flag);
        if packages.is_empty() {
            continue;
        }
        let symbol = format!("--with-{flag}");
        if active.findings.iter().any(|finding| finding.symbol == symbol) {
            continue;
        }
        active.findings.push(Finding {
            tier: Tier::Package,
            site: None,
            symbol,
            message: format!(
                "the build links the managed package(s): {}",
                packages.join(", ")
            ),
            remediation: Remediation::Package { packages, flag: None },
            vendor_only: false,
        });
    }
}

/// Drops package findings attributed to a withheld file span so a checker-error terminal
/// does not report capabilities from code the scan explicitly withheld.
pub(crate) fn drop_held_package_findings() {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    let mut findings = std::mem::take(&mut active.findings);
    findings.retain(|finding| {
        if !matches!(finding.tier, Tier::Package) {
            return true;
        }
        !finding.site.is_some_and(|span| active.is_held_span(span))
    });
    active.findings = findings;
}

/// Rebuilds stub findings from the post-reachability program: a stub call in dead code
/// must not fail `--fail-on=stub` when the final build never reaches it. When reachability
/// is available, declaration-only probe bodies are stripped before the sweep so retained
/// `function_exists`/`method_exists` shells cannot contribute executable stub calls.
pub(crate) fn refresh_stub_findings(
    program: &[Stmt],
    autoloaded: &crate::autoload::prelude_probe::AutoloadedPreludes,
    reachability: Option<&crate::optimize::reachability::graph::Reachability>,
) {
    let mut filtered = program.to_vec();
    if let Some(reach) = reachability {
        strip_dead_declaration_bodies(&mut filtered, reach);
    }
    // Enum backing values are constant expressions evaluated with their declaration, never a
    // call site the stub sweep can reach; clearing them also covers checker-error terminals,
    // where no reachability sets are available to prune declaration-only shells first.
    strip_enum_case_initializers(&mut filtered);
    super::stub_prepass::prepare_stub_program(&mut filtered);
    let findings = sweep::sweep(&filtered, autoloaded);
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    active.findings.retain(|finding| finding.tier != Tier::Stub);
    active
        .findings
        .extend(findings.into_iter().filter(|finding| finding.tier == Tier::Stub));
}

/// Replaces package rows from the pre-prune sweep with rows derived from the live
/// (behavioral) name-resolved program on pruned terminals, preserving only forced
/// `--with-*` rows.
pub(crate) fn refresh_package_findings(
    program: &[Stmt],
    autoloaded: &crate::autoload::prelude_probe::AutoloadedPreludes,
    check_result: &crate::types::CheckResult,
    eval_forced: bool,
    exported_functions: &HashSet<String>,
) {
    // The saved scan snapshot predates namespace/use rewriting; resolving it lets the
    // refresh attribute live requirements through the same names the build resolves.
    let resolved = match crate::name_resolver::resolve(program.to_vec()) {
        Ok(resolved) => resolved,
        Err(_) => program.to_vec(),
    };
    // Compute reachability over the user program alone. Whole-program reachability
    // includes compiler preludes whose dynamic callables widen every user function into
    // the behavioral set, which would keep dead package rows alive.
    let inventory = crate::optimize::reachability::PreludeInventory::new();
    let no_groups = HashSet::new();
    let options = crate::optimize::reachability::PruneOptions {
        inventory: &inventory,
        forced_groups: &no_groups,
        exported_functions,
        eval_forced,
    };
    let reachability = crate::optimize::reachability::graph::compute(
        &resolved,
        check_result,
        &options,
    );
    let mut filtered = resolved;
    strip_dead_declaration_bodies_for_packages(&mut filtered, &reachability);
    let findings = sweep::sweep(&filtered, autoloaded);
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    active.findings.retain(|finding| {
        finding.tier != Tier::Package || finding.symbol.starts_with("--with-")
    });
    active
        .findings
        .extend(findings.into_iter().filter(|finding| finding.tier == Tier::Package));
    dedupe_forced_package_rows(&mut active.findings);
}

/// Clears enum backing-case initializer expressions before the executable stub sweep.
fn strip_enum_case_initializers(statements: &mut [Stmt]) {
    for statement in statements {
        match &mut statement.kind {
            StmtKind::EnumDecl { cases, .. } => {
                for case in cases {
                    case.value = None;
                }
            }
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                strip_enum_case_initializers(then_body);
                for (_, body) in elseif_clauses {
                    strip_enum_case_initializers(body);
                }
                if let Some(body) = else_body {
                    strip_enum_case_initializers(body);
                }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                strip_enum_case_initializers(then_body);
                if let Some(body) = else_body {
                    strip_enum_case_initializers(body);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::Synthetic(body) => strip_enum_case_initializers(body),
            StmtKind::For { body, init, update, .. } => {
                if let Some(init) = init {
                    strip_enum_case_initializers(std::slice::from_mut(init.as_mut()));
                }
                if let Some(update) = update {
                    strip_enum_case_initializers(std::slice::from_mut(update.as_mut()));
                }
                strip_enum_case_initializers(body);
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    strip_enum_case_initializers(body);
                }
                if let Some(body) = default {
                    strip_enum_case_initializers(body);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                strip_enum_case_initializers(try_body);
                for catch in catches {
                    strip_enum_case_initializers(&mut catch.body);
                }
                if let Some(body) = finally_body {
                    strip_enum_case_initializers(body);
                }
            }
            _ => {}
        }
    }
}

/// Clears invocation-time parameter defaults on a declaration-only callable shell.
fn clear_param_defaults(
    params: &mut [(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
) {
    for (_, _, default, _) in params {
        *default = None;
    }
}

/// Clears bodies of declarations reachable only structurally (retained shells for
/// existence probes), recursing through every nested statement container.
fn strip_dead_declaration_bodies(statements: &mut [Stmt], reach: &crate::optimize::reachability::graph::Reachability) {
    strip_dead_declaration_bodies_with_policy(statements, reach, false);
}

/// Strips declaration-only bodies while preserving emission-required interface methods for
/// package call-site attribution, since the build still emits their bodies.
fn strip_dead_declaration_bodies_for_packages(
    statements: &mut [Stmt],
    reach: &crate::optimize::reachability::graph::Reachability,
) {
    strip_dead_declaration_bodies_with_policy(statements, reach, true);
}

/// Shared recursion for dead-declaration body stripping with the package-attribution policy.
fn strip_dead_declaration_bodies_with_policy(
    statements: &mut [Stmt],
    reach: &crate::optimize::reachability::graph::Reachability,
    keep_emission_required: bool,
) {
    for statement in statements {
        strip_dead_declaration_statement(statement, reach, keep_emission_required);
    }
}

/// Strips one statement's declaration-only bodies and descends into nested statement lists.
fn strip_dead_declaration_statement(
    statement: &mut Stmt,
    reach: &crate::optimize::reachability::graph::Reachability,
    keep_emission_required: bool,
) {
    let keep_method = |key: &(String, String, bool)| {
        reach.behavioral_methods.contains(key)
            || (keep_emission_required && reach.emission_required_methods.contains(key))
    };
    use crate::parser::ast::StmtKind;
    match &mut statement.kind {
        StmtKind::FunctionDecl { name, params, body, .. } => {
            let key = crate::names::php_symbol_key(name);
            if reach.behavioral_functions.contains(&key)
                || (keep_emission_required
                    && reach.emission_required_functions.contains(&key))
            {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            } else {
                body.clear();
                clear_param_defaults(params);
            }
        }
        StmtKind::ClassDecl {
            name,
            methods,
            properties,
            constants,
            ..
        } => {
            let class = crate::names::php_symbol_key(name);
            for method in methods {
                let key = (
                    class.clone(),
                    crate::names::php_symbol_key(&method.name),
                    method.is_static,
                );
                if keep_method(&key) {
                    strip_dead_declaration_bodies_with_policy(&mut method.body, reach, keep_emission_required);
                } else {
                    method.body.clear();
                    method.has_body = false;
                    clear_param_defaults(&mut method.params);
                }
            }
            if !reach.preserves_class_defaults(&class) {
                for property in properties {
                    property.default = None;
                }
                for constant in constants {
                    constant.value = Expr::new(ExprKind::Null, constant.value.span);
                }
            }
        }
        StmtKind::EnumDecl { name, methods, cases, constants, .. } => {
            let class = crate::names::php_symbol_key(name);
            for method in methods {
                let key = (
                    class.clone(),
                    crate::names::php_symbol_key(&method.name),
                    method.is_static,
                );
                if keep_method(&key) {
                    strip_dead_declaration_bodies_with_policy(&mut method.body, reach, keep_emission_required);
                } else {
                    method.body.clear();
                    method.has_body = false;
                    clear_param_defaults(&mut method.params);
                }
            }
            if !reach.preserves_class_defaults(&class) {
                for case in cases {
                    if let Some(value) = &case.value {
                        case.value = Some(Expr::new(ExprKind::Null, value.span));
                    }
                }
                for constant in constants {
                    constant.value = Expr::new(ExprKind::Null, constant.value.span);
                }
            }
        }
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            strip_dead_declaration_bodies_with_policy(then_body, reach, keep_emission_required);
            for (_, body) in elseif_clauses {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            }
            if let Some(body) = else_body {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            strip_dead_declaration_bodies_with_policy(then_body, reach, keep_emission_required);
            if let Some(body) = else_body {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required),
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                strip_dead_declaration_statement(init, reach, keep_emission_required);
            }
            if let Some(update) = update {
                strip_dead_declaration_statement(update, reach, keep_emission_required);
            }
            strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            }
            if let Some(body) = default {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            strip_dead_declaration_bodies_with_policy(try_body, reach, keep_emission_required);
            for catch in catches {
                strip_dead_declaration_bodies_with_policy(&mut catch.body, reach, keep_emission_required);
            }
            if let Some(body) = finally_body {
                strip_dead_declaration_bodies_with_policy(body, reach, keep_emission_required);
            }
        }
        StmtKind::InterfaceDecl { name, methods, properties, constants, .. } => {
            let class = crate::names::php_symbol_key(name);
            for method in methods {
                strip_dead_declaration_bodies_with_policy(&mut method.body, reach, keep_emission_required);
            }
            if !reach.preserves_class_defaults(&class) {
                for property in properties {
                    property.default = None;
                }
                for constant in constants {
                    constant.value = Expr::new(ExprKind::Null, constant.value.span);
                }
            }
        }
        StmtKind::TraitDecl {
            name,
            methods,
            properties,
            constants,
            ..
        } => {
            let trait_key = crate::names::php_symbol_key(name);
            let users: Vec<String> = reach
                .trait_users
                .get(&trait_key)
                .map(|users| users.iter().cloned().collect())
                .unwrap_or_default();
            let method_live = |method_name: &str, is_static: bool| {
                let method_name = crate::names::php_symbol_key(method_name);
                let owned = (trait_key.clone(), method_name.clone(), is_static);
                keep_method(&owned)
                    || users.iter().any(|user| {
                        let key = (user.clone(), method_name.clone(), is_static);
                        // An overridden method resolves to the user's own declaration, not to the
                        // trait body: only keep the trait method when the checker says the user
                        // actually inherits this trait implementation.
                        if reach
                            .method_implementations
                            .get(&key)
                            .is_some_and(|owner| *owner != trait_key)
                        {
                            return false;
                        }
                        reach.behavioral_methods.contains(&key)
                            || (keep_emission_required
                                && reach.emission_required_methods.contains(&key))
                    })
            };
            for method in methods {
                if method_live(&method.name, method.is_static) {
                    strip_dead_declaration_bodies_with_policy(&mut method.body, reach, keep_emission_required);
                } else {
                    method.body.clear();
                    method.has_body = false;
                    clear_param_defaults(&mut method.params);
                }
            }
            let trait_live = reach.preserves_class_defaults(&trait_key)
                || users
                    .iter()
                    .any(|user| reach.preserves_class_defaults(user));
            if !trait_live {
                for property in properties {
                    property.default = None;
                }
                for constant in constants {
                    constant.value = Expr::new(ExprKind::Null, constant.value.span);
                }
            }
        }
        _ => {}
    }
}

/// Rewrites a package finding's message from its current package list using forced-row or
/// source-row wording.
fn rewrite_package_message(finding: &mut Finding) {
    let Remediation::Package { packages, .. } = &finding.remediation else {
        return;
    };
    let joined = packages.join(", ");
    finding.message = if finding.symbol.starts_with("--with-")
        || finding.symbol == "required libraries"
        || finding.symbol == "runtime features"
    {
        format!("the build links the managed package(s): {joined}")
    } else {
        format!("{} requires the managed package(s): {joined}", finding.symbol)
    };
}

/// Removes packages already covered by another non-forced row from each forced `--with-*`
/// row, preserving forced rows as separate findings and dropping them when fully covered.
pub(crate) fn dedupe_forced_package_rows(active: &mut Vec<Finding>) {
    let covered: HashSet<&'static str> = active
        .iter()
        .filter(|finding| !finding.symbol.starts_with("--with-"))
        .filter_map(|finding| match &finding.remediation {
            Remediation::Package { packages, .. } => Some(packages.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    // Forced rows are ordered by flag name so overlapping packages are retained by the
    // earliest spelled flag deterministically rather than by discovery order.
    let mut forced_order: Vec<(String, usize)> = active
        .iter()
        .enumerate()
        .filter(|(_, finding)| finding.symbol.starts_with("--with-"))
        .map(|(index, finding)| (finding.symbol.clone(), index))
        .collect();
    forced_order.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let mut emitted: HashSet<&'static str> = HashSet::new();
    for (_, index) in forced_order {
        let finding = &mut active[index];
        let Remediation::Package { packages, .. } = &mut finding.remediation else {
            continue;
        };
        let before = packages.len();
        packages.retain(|package| !covered.contains(package) && emitted.insert(package));
        if packages.len() != before {
            rewrite_package_message(finding);
        }
    }
    active.retain(|finding| {
        if !finding.symbol.starts_with("--with-") {
            return true;
        }
        matches!(&finding.remediation,
            Remediation::Package { packages, .. } if !packages.is_empty())
    });
}

/// Replaces source-derived package rows with ones derived from the name-resolved user
/// program on failure terminals where no `CheckResult` exists, so aliased builtin references
/// and aliases named like builtins resolve exactly as the build resolves them.
pub(crate) fn collect_resolved_package_findings(program: &[Stmt]) {
    let resolved: Vec<Finding> = sweep::sweep(
        program,
        &crate::autoload::prelude_probe::AutoloadedPreludes::default(),
    )
    .into_iter()
    .filter(|finding| finding.tier == Tier::Package)
    .collect();
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    // Source-site rows from the pre-resolution sweep are stale once the resolved program is
    // available; keep forced rows and autoload vendor-only rows (subtracting packages the
    // resolved source covers), then append the resolved source rows.
    active.findings.retain(|finding| {
        if finding.tier != Tier::Package {
            return true;
        }
        finding.symbol.starts_with("--with-") || finding.vendor_only
    });
    let resolved_packages: HashSet<&'static str> = resolved
        .iter()
        .filter_map(|finding| match &finding.remediation {
            Remediation::Package { packages, .. } => Some(packages.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    active.findings.retain_mut(|finding| {
        if !finding.vendor_only {
            return true;
        }
        let Remediation::Package { packages, .. } = &mut finding.remediation else {
            return true;
        };
        let before = packages.len();
        packages.retain(|package| !resolved_packages.contains(package));
        if packages.is_empty() {
            return false;
        }
        if packages.len() != before {
            rewrite_package_message(finding);
        }
        true
    });
    active.findings.extend(resolved);
    dedupe_forced_package_rows(&mut active.findings);
}

/// Merges vendor/autoload-attributed package rows into active findings, keeping only packages
/// not already covered by an existing row and preserving the plain source row's provenance.
pub(crate) fn merge_vendor_package_findings(active: &mut Vec<Finding>, additions: Vec<Finding>) {
    for mut addition in additions {
        let Remediation::Package { packages, .. } = &addition.remediation else {
            continue;
        };
        let covered: HashSet<&'static str> = active
            .iter()
            .filter_map(|finding| match &finding.remediation {
                Remediation::Package { packages, .. } => Some(packages.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        let original_len = packages.len();
        let addition_packages: Vec<&'static str> = packages.iter().copied().collect();
        let missing: Vec<&'static str> = addition_packages
            .iter()
            .copied()
            .filter(|package| !covered.contains(package))
            .collect();
        if missing.is_empty() {
            // A build-plan row (`runtime features` / `required libraries`) may be derived from
            // a vendor bridge that is only reached through this autoloaded file. Replace that
            // site-less generic row with the vendor-attributed row so the report names the
            // autoload provenance; source-specific sweep rows keep their own attribution.
            let mut replaced = false;
            active.retain(|finding| {
                if finding.tier != Tier::Package || finding.vendor_only || finding.site.is_some() {
                    return true;
                }
                if !matches!(finding.symbol.as_str(), "runtime features" | "required libraries") {
                    return true;
                }
                let Remediation::Package { packages, .. } = &finding.remediation else {
                    return true;
                };
                if packages.iter().all(|package| addition_packages.contains(package)) {
                    replaced = true;
                    return false;
                }
                true
            });
            if replaced {
                addition.site = None;
                addition.vendor_only = true;
                active.push(addition);
            }
            continue;
        }
        let changed = missing.len() != original_len;
        if let Remediation::Package { packages, .. } = &mut addition.remediation {
            *packages = missing;
        }
        if changed {
            addition.message = if addition.symbol == "required libraries"
                || addition.symbol == "runtime features"
            {
                format!(
                    "the build links the managed package(s): {}",
                    match &addition.remediation {
                        Remediation::Package { packages, .. } => packages.join(", "),
                        _ => String::new(),
                    }
                )
            } else {
                format!(
                    "{} requires the managed package(s): {}",
                    addition.symbol,
                    match &addition.remediation {
                        Remediation::Package { packages, .. } => packages.join(", "),
                        _ => String::new(),
                    }
                )
            };
        }
        active.push(addition);
    }
}

/// Extracts the statements contributed by composer-autoloaded source files, keyed by their
/// registered source paths so provenance can be attributed without compiler preludes.
pub(crate) fn collect_autoloaded_statements(
    program: &[Stmt],
    autoloaded_paths: &[std::path::PathBuf],
) -> Vec<Stmt> {
    // Compare by registered source identity first: an autoloaded file's spans carry the source
    // id it was parsed with, which survives canonicalization differences. Fall back to the
    // canonical path so callers that only know the path list still match.
    let registered = crate::span::Span::registered_source_paths();
    let ids: HashSet<u32> = autoloaded_paths
        .iter()
        .filter_map(|path| {
            let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            let display = path.display().to_string();
            let direct = std::path::PathBuf::from(path.as_os_str());
            registered
                .iter()
                .find(|(_, registered)| {
                    if registered == &display {
                        return true;
                    }
                    let registered_path = std::path::PathBuf::from(registered.as_str());
                    if registered_path == direct || registered_path == canonical {
                        return true;
                    }
                    let registered_canonical = std::fs::canonicalize(&registered_path)
                        .unwrap_or(registered_path);
                    registered_canonical == canonical
                })
                .map(|(id, _)| *id)
        })
        .collect();
    let paths: HashSet<String> = autoloaded_paths
        .iter()
        .map(|path| {
            std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.clone())
                .display()
                .to_string()
        })
        .collect();
    if paths.is_empty() && ids.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    collect_autoloaded_in(program, &paths, &ids, &mut out);
    if out.is_empty() {
        // The probe calls this on a freshly loaded closure whose entry statements still carry the
        // default source identity (0); fall back to every statement that is not the entry source.
        return program
            .iter()
            .filter(|stmt| stmt.span.source_id() != 0)
            .cloned()
            .collect();
    }
    out
}

/// Recursively collects statements whose registered source is one of `paths`.
fn collect_autoloaded_in(
    statements: &[Stmt],
    paths: &HashSet<String>,
    ids: &HashSet<u32>,
    out: &mut Vec<Stmt>,
) {
    for statement in statements {
        let span = statement.span;
        let matched = ids.contains(&span.source_id())
            || span.source_path().is_some_and(|path| {
                let key = std::fs::canonicalize(&path)
                    .map(|path| path.display().to_string())
                    .unwrap_or(path);
                paths.contains(&key)
            });
        if matched {
            out.push(statement.clone());
            continue;
        }
        match &statement.kind {
            crate::parser::ast::StmtKind::NamespaceBlock { body, .. }
            | crate::parser::ast::StmtKind::IncludeOnceGuard { body, .. }
            | crate::parser::ast::StmtKind::Synthetic(body) => {
                collect_autoloaded_in(body, paths, ids, out);
            }
            crate::parser::ast::StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                collect_autoloaded_in(then_body, paths, ids, out);
                for (_, body) in elseif_clauses {
                    collect_autoloaded_in(body, paths, ids, out);
                }
                if let Some(body) = else_body {
                    collect_autoloaded_in(body, paths, ids, out);
                }
            }
            crate::parser::ast::StmtKind::IfDef { then_body, else_body, .. } => {
                collect_autoloaded_in(then_body, paths, ids, out);
                if let Some(body) = else_body {
                    collect_autoloaded_in(body, paths, ids, out);
                }
            }
            crate::parser::ast::StmtKind::While { body, .. }
            | crate::parser::ast::StmtKind::DoWhile { body, .. }
            | crate::parser::ast::StmtKind::For { body, .. }
            | crate::parser::ast::StmtKind::Foreach { body, .. } => {
                collect_autoloaded_in(body, paths, ids, out);
            }
            crate::parser::ast::StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    collect_autoloaded_in(body, paths, ids, out);
                }
                if let Some(body) = default {
                    collect_autoloaded_in(body, paths, ids, out);
                }
            }
            crate::parser::ast::StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                collect_autoloaded_in(try_body, paths, ids, out);
                for catch in catches {
                    collect_autoloaded_in(&catch.body, paths, ids, out);
                }
                if let Some(body) = finally_body {
                    collect_autoloaded_in(body, paths, ids, out);
                }
            }
            _ => {}
        }
    }
}

/// Sweeps composer-autoloaded statements for package requirements and stores them as
/// vendor-attributed rows for both success and failure terminals.
pub(crate) fn collect_autoload_package_findings(program: &[Stmt]) {
    // Sweep only the autoloaded statements themselves: a capability referenced solely by dead
    // entry code must not become a vendor row just because a composer.json exists.
    let findings: Vec<Finding> = sweep::sweep(
        program,
        &crate::autoload::prelude_probe::AutoloadedPreludes::default(),
    )
        .into_iter()
        .filter(|finding| finding.tier == Tier::Package)
        .collect();
    let mut findings = findings;
    for finding in &mut findings {
        finding.site = None;
        finding.vendor_only = true;
    }
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    active.autoload_findings = findings;
}

/// Adds one package finding per linked package the typed program requires. A package the
/// sweep already attributed is left alone; the sweep's site is better than a generic row.
pub(crate) fn push_required_packages(packages: &[&'static str], symbol: &str) {
    if packages.is_empty() {
        return;
    }
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    for package in packages {
        let known = active.findings.iter().any(|finding| match &finding.remediation {
            Remediation::Package { packages, .. } => packages.iter().any(|known| known == package),
            Remediation::Flag { .. } | Remediation::Manual { .. } => false,
        });
        if known {
            continue;
        }
        active.findings.push(Finding {
            tier: Tier::Package,
            site: None,
            symbol: symbol.to_string(),
            message: format!("the build links the managed package(s): {package}"),
            remediation: Remediation::Package {
                packages: vec![*package],
                flag: None,
            },
            vendor_only: false,
        });
    }
}

/// Drops package findings the final link plan does not require. The capability sweep and
/// the checker run before reachability pruning, so a package used only by dead code must
/// not become a `Declare first:` prerequisite. Forced `--with-*` packages stay: the user
/// explicitly requested them even when no live code reaches the capability.
pub(crate) fn reconcile_packages(final_packages: &[&'static str]) {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    retain_final_package_rows(&mut active.findings, final_packages, true);
    retain_final_package_rows(&mut active.autoload_findings, final_packages, false);
    dedupe_forced_package_rows(&mut active.findings);
}

/// Filters package rows against the final link plan, optionally preserving forced `--with-*`
/// rows and rewriting the message after a partial package filter.
fn retain_final_package_rows(
    findings: &mut Vec<Finding>,
    final_packages: &[&'static str],
    preserve_forced: bool,
) {
    findings.retain_mut(|finding| {
        let Remediation::Package { packages, .. } = &mut finding.remediation else {
            return true;
        };
        if preserve_forced && finding.symbol.starts_with("--with-") {
            return true;
        }
        packages.retain(|package| final_packages.contains(package));
        if packages.is_empty() {
            return false;
        }
        finding.message = if finding.symbol == "required libraries"
            || finding.symbol == "runtime features"
        {
            format!(
                "the build links the managed package(s): {}",
                packages.join(", ")
            )
        } else {
            format!(
                "{} requires the managed package(s): {}",
                finding.symbol,
                packages.join(", ")
            )
        };
        true
    });
}

/// Adds one blocker finding from a pipeline refusal (the PHP profile floor, or one
/// checker refusal of the bundled set).
pub(crate) fn push_blocker(error: &CompileError, symbol: &str) {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    if active.is_held_span(error.span) {
        return;
    }
    // A broken file may have declared the very name the checker could not resolve. Since
    // that file has no declaration list, the missing name is not proof that a healthy file
    // fails to build: downgrade undefined/unknown name errors to unscannable while any
    // broken include exists.
    let exact_root = error.span.source_path().and_then(|file| {
        active
            .broken
            .iter()
            .find(|(path, _, _)| path == &file)
            .map(|(path, _, _)| path.clone())
            .or_else(|| {
                active
                    .withheld
                    .iter()
                    .find(|(path, _)| path == &file)
                    .map(|(_, root)| root.clone())
            })
    });
    let mut broken_roots: Vec<String> = active
        .broken
        .iter()
        .map(|(path, _, _)| path.clone())
        .collect();
    broken_roots.sort();
    broken_roots.dedup();
    let root_description = if let Some(root) = exact_root {
        Some(format!("the broken include {root}"))
    } else if broken_roots.len() == 1 {
        Some(format!("the broken include {}", broken_roots[0]))
    } else if broken_roots.is_empty() {
        None
    } else {
        Some(format!(
            "one of the broken includes {}",
            broken_roots.join(", ")
        ))
    };
    let downgraded = root_description.is_some() && names_may_be_missing(&error.message);
    let (tier, message, hint) = if let (true, Some(root)) = (downgraded, root_description) {
        (
            Tier::Unscannable,
            format!("{} (possibly caused by {root})", error.message),
            "fix the broken include first; this name may be declared there".to_string(),
        )
    } else {
        (
            Tier::Blocking,
            error.message.clone(),
            "fix the reported refusal; the scan continues with the remaining findings"
                .to_string(),
        )
    };
    active.findings.push(Finding {
        tier,
        site: if error.span.line > 0 { Some(error.span) } else { None },
        symbol: symbol.to_string(),
        message,
        remediation: Remediation::Manual { hint },
        vendor_only: false,
    });
}

/// The `--manifest-path` suffix for native commands when the scanned entry belongs to a
/// project, so a remediation run from another directory still targets that project.
pub(crate) fn native_manifest_suffix(entry: &str) -> String {
    crate::native_deps::discover_for_source(Path::new(entry))
        .ok()
        .flatten()
        .filter(|project| project.manifest.exists())
        .map(|project| {
            format!(
                " --manifest-path {}",
                shell_quote(&project.manifest.display().to_string())
            )
        })
        .unwrap_or_default()
}

/// The manifest path of the project owning `entry`, for the JSON payload and HTML commands.
pub(crate) fn native_manifest_path(entry: &str) -> Option<String> {
    crate::native_deps::discover_for_source(Path::new(entry))
        .ok()
        .flatten()
        .filter(|project| project.manifest.exists())
        .map(|project| project.manifest.display().to_string())
}

/// Removes packages the manifest already declares (once their target artifact verifies),
/// and turns a declared-but-stale lock into the one command that repairs it instead of
/// another `native add`.
pub(super) fn filter_declared_packages(
    findings: &mut Vec<Finding>,
    declared: &crate::native_deps::DeclaredPackages,
    target: &str,
    entry: &str,
) {
    let manifest_suffix = native_manifest_suffix(entry);
    let had_package_findings = findings
        .iter()
        .any(|finding| matches!(finding.remediation, Remediation::Package { .. }));
    let mut missing: Vec<(Option<Span>, String)> = Vec::new();
    findings.retain_mut(|finding| {
        let Remediation::Package { packages, .. } = &mut finding.remediation else {
            return true;
        };
        let mut keep = Vec::new();
        for package in packages.iter().copied() {
            if declared.packages.contains(package) {
                // A declared package is only removed when its target artifact really
                // verifies; a stale lock is covered by the single native-lock finding.
                if declared.ready.contains(package) || !declared.lock_fresh {
                    continue;
                }
                let failing = declared
                    .failed_packages
                    .get(package)
                    .cloned()
                    .unwrap_or_else(|| package.to_string());
                if !missing.iter().any(|(_, known)| known.as_str() == failing) {
                    missing.push((finding.site, failing));
                }
                continue;
            }
            keep.push(package);
        }
        *packages = keep;
        if packages.is_empty() {
            return false;
        }
        rewrite_package_message(finding);
        true
    });
    for (site, package) in missing {
        findings.push(Finding {
            tier: Tier::Package,
            site,
            symbol: "native artifact".to_string(),
            message: format!(
                "the build requires the declared package {package} but its {target} artifact is missing; run `elephc native install --locked --target {target}{manifest_suffix}`"
            ),
            remediation: Remediation::Manual {
                hint: format!("run `elephc native install --locked --target {target}{manifest_suffix}`"),
            },
            vendor_only: false,
        });
    }
    // A stale lock blocks the build whatever the declared set says, so report it
    // whenever a package finding exists, not only when a declared package was removed.
    if had_package_findings && !declared.lock_fresh && !declared.packages.is_empty() {
        findings.push(Finding {
            tier: Tier::Package,
            site: None,
            symbol: "native lock".to_string(),
            message: format!(
                "the project's native lock is stale; run `elephc native install --target {target}{manifest_suffix}`"
            ),
            remediation: Remediation::Manual {
                hint: format!("run `elephc native install --target {target}{manifest_suffix}`"),
            },
            vendor_only: false,
        });
    }
}


/// Whether a checker message names a declaration the checker could not find. Such a
/// name may live in the broken file, whose declarations cannot be listed.
pub(super) fn names_may_be_missing(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "undefined class",
        "unknown class",
        "undefined function",
        "unknown function",
        "undefined constant",
        "unknown constant",
        "undefined type",
        "unknown type",
        "undefined method",
        "unknown method",
        "undefined trait",
        "unknown trait",
        "undefined enum",
        "unknown enum",
        "undefined interface",
        "unknown interface",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}
