//! Purpose:
//! Finds the names of one body whose `=&` bindings can reach a program global, and lowers the
//! bindings that share or replace a global's reference storage.
//!
//! Called from:
//! - `crate::ir_lower::function` once per body, before the first statement is lowered.
//! - `LoweringContext::alias_local_ref_cell()`, `foreach` by reference and `lower_global()`.
//!
//! Key details:
//! - A global lives in a boxed `_eir_global_*` symbol. It joins a reference set through a
//!   persistent wrapper that the symbol and every alias own together, so any body that writes
//!   the symbol, or unsets it, treats the remaining aliases as PHP does.
//! - Another body can store any type through the symbol. Every name linked to a global by `=&`
//!   therefore needs a `mixed` cell; a cell already created with a typed payload is refused.
//! - `global $x; $x = &$y;` in a function rebinds only that function's name. Such a name is
//!   lowered as an ordinary local that starts out aliasing the global.

use std::collections::HashSet;

use crate::ir::{Immediate, LocalKind, Op};
use crate::ir_lower::context::LoweringContext;
use crate::parser::ast::{ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::checker::visit_nested_stmts;
use crate::types::PhpType;

/// The reference facts of one body that lowering needs before it reaches the bindings.
#[derive(Default)]
pub(crate) struct GlobalReferenceNames {
    /// Names connected to a program global through a chain of `=&` bindings, either way.
    linked: HashSet<String>,
    /// Names a function declares `global` and also rebinds, or unsets while they are aliased.
    rebound: HashSet<String>,
}

impl GlobalReferenceNames {
    /// Scans one body; nested functions and closures are bodies of their own.
    ///
    /// `main_globals` holds the program-global names when the body is the top level, where the
    /// variable itself is the global, and is `None` in every other body.
    pub(crate) fn collect(body: &[Stmt], main_globals: Option<&HashSet<String>>) -> Self {
        let mut declared = HashSet::new();
        let mut edges: Vec<(&str, &str)> = Vec::new();
        let mut targets: HashSet<&str> = HashSet::new();
        let mut unset: HashSet<&str> = HashSet::new();
        let mut linked: HashSet<String> = HashSet::new();
        visit_nested_stmts(body, &mut |stmt| match &stmt.kind {
            StmtKind::Global { vars } => declared.extend(vars.iter().map(String::as_str)),
            StmtKind::RefAssign { target, source } => {
                targets.insert(target);
                match &source.kind {
                    ExprKind::Variable(source) => edges.push((target, source)),
                    ExprKind::ArrayAccess { array, .. }
                        if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") =>
                    {
                        linked.insert(target.clone());
                    }
                    _ => {}
                }
            }
            StmtKind::Foreach { value_var, value_by_ref: true, .. } => {
                targets.insert(value_var);
            }
            StmtKind::ExprStmt(expr) => {
                if let ExprKind::FunctionCall { name, args } = &expr.kind {
                    if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("unset") {
                        unset.extend(args.iter().filter_map(|arg| match &arg.kind {
                            ExprKind::Variable(name) => Some(name.as_str()),
                            _ => None,
                        }));
                    }
                }
            }
            _ => {}
        });
        let is_global = |name: &str| {
            declared.contains(name)
                || crate::superglobals::is_superglobal(name)
                || main_globals.is_some_and(|globals| globals.contains(name))
        };
        for name in edges.iter().flat_map(|(target, source)| [*target, *source]).chain(targets.iter().copied()) {
            if is_global(name) { linked.insert(name.to_string()); }
        }
        loop {
            let before = linked.len();
            for (target, source) in &edges {
                if linked.contains(*target) || linked.contains(*source) {
                    linked.insert(target.to_string());
                    linked.insert(source.to_string());
                }
            }
            if linked.len() == before { break; }
        }
        let rebound = if main_globals.is_some() {
            HashSet::new()
        } else {
            declared.iter()
                .filter(|name| !crate::superglobals::is_superglobal(name))
                .filter(|name| targets.contains(*name)
                    || (unset.contains(*name) && edges.iter().any(|(_, source)| source == *name)))
                .map(|name| name.to_string())
                .collect()
        };
        Self { linked, rebound }
    }

    /// Returns whether a reference binding of `name` must use a `mixed` cell.
    pub(crate) fn is_linked(&self, name: &str) -> bool {
        self.linked.contains(name)
    }

    /// Returns whether PHP source text may use one of the linked variables.
    ///
    /// This over-approximates: a longer variable name sharing the prefix counts as well.
    pub(crate) fn linked_name_occurs_in(&self, source: &str) -> bool {
        self.linked.iter().any(|name| source.contains(&format!("${name}")))
    }

    /// Returns whether `global $name` must create a rebindable local alias in this body.
    pub(crate) fn is_rebound(&self, name: &str) -> bool {
        self.rebound.contains(name)
    }
}

impl LoweringContext<'_, '_> {
    /// Gives `name` a `mixed` reference cell, or refuses the program when its cell is typed.
    ///
    /// `shown` is the variable a refusal names. Returns whether the name now has such a cell.
    pub(crate) fn require_mixed_ref_cell(
        &mut self, name: &str, shown: &str, span: Option<Span>,
    ) -> bool {
        let storage = self.local_slots.get(name)
            .map_or_else(|| self.local_type(name), |slot| self.builder.local_php_type(*slot));
        if self.is_ref_bound_local(name) {
            if storage.codegen_repr() == PhpType::Mixed {
                return true;
            }
            refuse_typed_cell(shown, &storage, span);
            return false;
        }
        self.promote_local_mixed_ref_cell(name, span);
        true
    }

    /// Declares `global $name` as a local that aliases the global until the body rebinds it.
    ///
    /// Returns `false` when the name already has storage that cannot be rebound this way, so
    /// the caller falls back to the ordinary symbol alias.
    pub(crate) fn declare_rebindable_global(&mut self, name: &str, span: Span) -> bool {
        if self.builder.function().params.iter().any(|param| param.name == name)
            || self.local_kinds.get(name).is_some_and(|kind| *kind != LocalKind::PhpLocal)
            || self.global_alias_type(name) != PhpType::Mixed
        {
            return false;
        }
        let staged = self.share_global_reference(name, Some(span));
        self.alias_adopted_ref_cell(name, &staged, Some(span));
        self.release_ref_cell_owner(&staged, Some(span));
        true
    }

    /// Replaces the reference set of the global `target` with the one `source` belongs to.
    pub(crate) fn bind_global_reference(&mut self, target: &str, source: &str, span: Option<Span>) {
        if !self.global_symbol_is_rebindable(target, span) {
            return;
        }
        let staged = if self.local_uses_global_storage(source) {
            let Some(staged) = self.stage_global_reference_alias(source, span) else {
                refuse_unboxed_global(source, span);
                return;
            };
            Some(staged)
        } else {
            if !self.require_mixed_ref_cell(source, target, span) {
                return;
            }
            // The marker above is a MAY fact across branches; this promotion is idempotent.
            self.promote_local_ref_cell(source, span);
            None
        };
        let slot = self.declare_local(staged.as_deref().unwrap_or(source), PhpType::Mixed);
        let cell = self.emit_value(
            Op::LoadLocalRefCellPtr, Vec::new(), Some(Immediate::LocalSlot(slot)),
            PhpType::Pointer(None), Op::LoadLocalRefCellPtr.default_effects(), span,
        );
        self.publish_global_reference(target, cell.value, span);
        if let Some(staged) = staged {
            self.release_ref_cell_owner(&staged, span);
        }
    }

    /// Stores a share of the reference held by a `mixed` cell into the global's symbol.
    pub(crate) fn publish_global_reference(
        &mut self, target: &str, cell: crate::ir::ValueId, span: Option<Span>,
    ) {
        self.forget_local_binding_facts(target);
        let global = self.intern_global_name(target);
        self.emit_void(
            Op::BindGlobalRefCell, vec![cell], Some(Immediate::GlobalName(global)),
            Op::BindGlobalRefCell.default_effects(), span,
        );
        // The binding defines the variable, so later reads must not take the undefined path.
        self.declare_local(target, PhpType::Mixed);
        self.mark_local_initialized(target);
    }

    /// Returns whether a binding of `target` replaces the symbol's reference, refusing the rest.
    pub(crate) fn global_symbol_is_rebindable(&self, target: &str, span: Option<Span>) -> bool {
        if self.global_alias_type(target) != PhpType::Mixed {
            refuse_unboxed_global(target, span);
            return false;
        }
        if !self.in_main && !crate::superglobals::is_superglobal(target) {
            // `=&` on a `global` name rebinds the function's own name and leaves the global
            // alone. `declare_rebindable_global` could not give this one a slot of its own.
            crate::ir_lower::diagnostics::refuse(
                span.unwrap_or_else(Span::dummy),
                &format!(
                    "Unsupported reference assignment: ${target} is declared `global` in this \
                     function, and this binding cannot be separated from the global variable. \
                     Bind the reference to a different variable"
                ),
            );
            return false;
        }
        true
    }
}

/// Refuses a binding that would store any PHP type through a cell with a typed payload.
pub(crate) fn refuse_typed_cell(name: &str, ty: &PhpType, span: Option<Span>) {
    crate::ir_lower::diagnostics::refuse(
        span.unwrap_or_else(Span::dummy),
        &format!(
            "Unsupported reference assignment: ${name} would share storage with a global \
             variable, which can hold any type, but the reference is stored as {ty}. Use an \
             untyped (`mixed`) reference"
        ),
    );
}

/// Refuses a binding to a superglobal that `--web` keeps in an unboxed array slot.
pub(crate) fn refuse_unboxed_global(name: &str, span: Option<Span>) {
    crate::ir_lower::diagnostics::refuse(
        span.unwrap_or_else(Span::dummy),
        &format!(
            "Unsupported reference assignment: ${name} is a request superglobal with fixed \
             array storage under --web and cannot join a reference. Copy it to a variable first"
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scans a snippet as the top level (`globals` names its program globals) or as a function.
    fn scan(source: &str, globals: Option<&[&str]>) -> GlobalReferenceNames {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let globals = globals.map(|names| names.iter().map(|name| name.to_string()).collect());
        GlobalReferenceNames::collect(&program, globals.as_ref())
    }

    /// Links are transitive and undirected, reach nested statements, and skip unrelated names.
    #[test]
    fn links_follow_reference_chains_to_a_global() {
        let names = scan(
            "<?php $z = 1; if ($argc) { $a = &$z; } $b = &$a; $c = 1; $d = &$c; $e = &$GLOBALS['q'];",
            Some(&["z"]),
        );
        for name in ["z", "a", "b", "e"] { assert!(names.is_linked(name), "{name}"); }
        for name in ["c", "d", "q"] { assert!(!names.is_linked(name), "{name}"); }
        assert!(names.linked_name_occurs_in("echo $a;"));
        assert!(!names.linked_name_occurs_in("echo $c, a;"));
        assert!(!names.is_rebound("z"), "the top-level name is the global itself");
    }

    /// Only a declared name that the body rebinds, or unsets under an alias, needs its own slot.
    #[test]
    fn rebound_names_are_declared_and_rebound_in_the_same_body() {
        let names = scan(
            "<?php global $a, $b, $c, $d, $e; $a = &$x; foreach ($r as &$b) {} $y = &$c; unset($c); $w = &$d; unset($e);",
            None,
        );
        for name in ["a", "b", "c"] { assert!(names.is_rebound(name), "{name}"); }
        for name in ["d", "e", "x", "y"] { assert!(!names.is_rebound(name), "{name}"); }
    }
}
