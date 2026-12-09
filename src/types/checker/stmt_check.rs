//! Purpose:
//! Type-checks statements and updates block-local type environments.
//! Handles control flow, assignments, declarations, loops, branches, and statement-level diagnostics.
//!
//! Called from:
//! - `crate::types::checker::driver::top_level`
//! - `crate::types::checker::driver::functions`
//!
//! Key details:
//! - Statement environments must merge conservatively across branches, loops, throws, returns, and unreachable paths.

mod assignments;
mod chain_join;
mod control_flow;
mod foreach_bindings;
mod loop_entry;
mod loop_catches;
mod switch_storage;
mod narrowing;
pub(super) use narrowing::type_is_definitely_non_null;

pub(super) use assignments::expr_is_string_offset_target;
pub(super) use control_flow::widen_property_for_element_reference;

use crate::fast_hash::FastSet as HashSet;

use crate::errors::CompileError;
use crate::parser::ast::{ExprKind, Stmt, StmtKind};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// Statement-level type checking for the Checker context.
impl Checker {
    /// Dispatches to assignment or control-flow checking based on statement kind.
    ///
    /// Synthetic, include-once-mark, and variant-mark statements are no-ops.
    /// Unresolved ifdef, namespace, use, and include statements produce errors.
    /// Echo and expression statements run inference with assignment effects.
    /// All class/function/enum/interface/trait/extern declarations are no-ops.
    ///
    /// # Errors
    /// Returns an error for unresolved conditionals, namespace/use directives,
    /// includes, or invalid break/continue levels.
    pub fn check_stmt(&mut self, stmt: &Stmt, env: &mut TypeEnv) -> Result<(), CompileError> {
        // `declare(strict_types=1)` is scoped to the physical file the statement was written in,
        // and the checker only ever sees the merged program, so the file's answer travels on the
        // statement. Save/restore rather than assign: a strict file's `include` of a coercive one
        // must not leave the includer's setting behind, and vice versa.
        let retirement = match &stmt.kind {
            StmtKind::Assign { name, .. } | StmtKind::TypedAssign { name, .. }
            | StmtKind::RefAssign { target: name, .. } if !self.finally_flow_frames.is_empty() =>
                Some(if self.local_flow_read_is_stable(name) {
                    env.get(name).cloned().unwrap_or(PhpType::Void)
                } else { PhpType::Mixed }),
            _ => None,
        };
        let before_write = (!self.finally_flow_frames.is_empty() && matches!(stmt.kind,
            StmtKind::ArrayAssign { .. } | StmtKind::NestedArrayAssign { .. }
            | StmtKind::ArrayPush { .. } | StmtKind::PropertyAssign { .. }
            | StmtKind::PropertyArrayPush { .. } | StmtKind::PropertyArrayAssign { .. }
            | StmtKind::StaticPropertyAssign { .. } | StmtKind::StaticPropertyArrayPush { .. }
            | StmtKind::StaticPropertyArrayAssign { .. })).then(|| self.snapshot_flow_exit(env));
        let outer_strict_types = self.strict_types;
        self.strict_types = stmt.strict_types;
        let is_loop = matches!(
            stmt.kind,
            StmtKind::While { .. } | StmtKind::DoWhile { .. } | StmtKind::For { .. } | StmtKind::Foreach { .. }
        );
        self.loop_stmt_depth += usize::from(is_loop);
        let result = crate::strict_php::with_source_mode(stmt.source_mode, || {
            self.check_stmt_in_current_source_mode(stmt, env)
        });
        self.loop_stmt_depth -= usize::from(is_loop);
        // Global bindings record retirement separately before each source-order alias change.
        if result.is_ok() && !matches!(stmt.kind, StmtKind::Foreach { .. } | StmtKind::Global { .. }) {
            self.record_statement_exception_flow(stmt, env, retirement.as_ref(), before_write);
        }
        self.strict_types = outer_strict_types;
        result
    }

    /// Checks one statement after its physical source profile has been installed.
    fn check_stmt_in_current_source_mode(
        &mut self,
        stmt: &Stmt,
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        // Adopt the by-ref capture types the PREVIOUS statement's inline closures widened.
        // A `use (&$cap)` capture is aliased, so a body write is observable outside; the
        // same widening guard as the recorder keeps an unrelated outer binding untouched.
        let writeback = self.byref_capture_writeback.drain().collect::<Vec<_>>();
        for (capture, widened) in writeback {
            let is_widening = match env.get(&capture) {
                Some(crate::types::PhpType::Array(inner)) => **inner == crate::types::PhpType::Never,
                Some(crate::types::PhpType::Void) | None => true,
                _ => false,
            };
            if is_widening {
                env.insert(capture, widened);
            }
        }
        match &stmt.kind {
            StmtKind::Synthetic(stmts) => {
                if self.check_empty_indexed_nested_append(stmts, env)? {
                    return Ok(());
                }
                for stmt in stmts {
                    self.check_stmt(stmt, env)?;
                }
                Ok(())
            }
            StmtKind::IncludeOnceMark { .. } => Ok(()),
            StmtKind::FunctionVariantGroup { .. } => Ok(()),
            StmtKind::FunctionVariantMark { .. } => Ok(()),
            StmtKind::IncludeOnceGuard { body, .. } => {
                // The guard lowers to a real runtime branch (`Op::IncludeOnceGuard`), so its
                // body is conditional exactly like an `if` body.
                let entry = self.definitely_bound_locals.clone();
                let entry_storage = self.guarded_union_types.clone();
                let result = self.in_conditional_scope(env, |checker, env| {
                    // A file already included skips the body, so its proofs stay inside it.
                    let entry_proofs = checker.begin_proof_scope();
                    let checked = body.iter().try_for_each(|stmt| checker.check_stmt(stmt, env));
                    let _ = checker.end_proof_scope(entry_proofs);
                    checked
                });
                self.definitely_bound_locals.retain(|name| entry.contains(name));
                self.retain_raw_entry_proofs(&entry_storage);
                self.publish_binding_read_views(env);
                result
            }
            StmtKind::IfDef { .. } => {
                Err(CompileError::new(stmt.span, "Unresolved ifdef statement"))
            }
            StmtKind::NamespaceDecl { .. }
            | StmtKind::NamespaceBlock { .. }
            | StmtKind::UseDecl { .. } => Err(CompileError::new(
                stmt.span,
                "Unresolved namespace/use statement",
            )),
            StmtKind::Echo(expr) => {
                self.infer_type_with_assignment_effects(expr, env)?;
                Ok(())
            }
            StmtKind::Assign { .. }
            | StmtKind::RefAssign { .. }
            | StmtKind::ArrayAssign { .. }
            | StmtKind::NestedArrayAssign { .. }
            | StmtKind::ArrayPush { .. }
            | StmtKind::TypedAssign { .. }
            | StmtKind::ConstDecl { .. }
            | StmtKind::ListUnpack { .. }
            | StmtKind::Global { .. }
            | StmtKind::StaticVar { .. }
            | StmtKind::PropertyAssign { .. }
            | StmtKind::PropertyRefAssign { .. }
            | StmtKind::StaticPropertyAssign { .. }
            | StmtKind::StaticPropertyArrayPush { .. }
            | StmtKind::StaticPropertyArrayAssign { .. }
            | StmtKind::StaticPropertyElementRefAssign { .. }
            | StmtKind::DynamicStaticPropertyWrite { .. }
            | StmtKind::PropertyArrayPush { .. }
            | StmtKind::PropertyArrayAssign { .. } => self.check_assignment_like_stmt(stmt, env),
            StmtKind::Foreach { .. }
            | StmtKind::Switch { .. }
            | StmtKind::If { .. }
            | StmtKind::DoWhile { .. }
            | StmtKind::While { .. }
            | StmtKind::For { .. }
            | StmtKind::Throw(..)
            | StmtKind::Try { .. } => {
                self.in_conditional_scope(env, |checker, env| {
                    checker.check_control_flow_stmt(stmt, env)
                })
            }
            StmtKind::Include { path, .. } => {
                self.infer_type(path, env)?;
                Ok(())
            }
            StmtKind::PackedClassDecl { .. } => Ok(()),
            // An included file's `return`, rewritten into a `break` to the include's wrapper,
            // may leave a `finally` as the `return` could. Its depth still has to hold.
            StmtKind::Break(levels) if stmt.is_include_return_break() => {
                if *levels <= self.break_continue_depth {
                    self.record_loop_control_exit(*levels, false, env);
                    Ok(())
                } else {
                    self.check_loop_exit(stmt.span, "break", *levels)
                }
            }
            StmtKind::Break(levels) => {
                self.check_loop_exit(stmt.span, "break", *levels)?;
                self.record_loop_control_exit(*levels, false, env);
                Ok(())
            }
            // A `continue` goes back to the loop's condition, which can end the loop: what the
            // skipped iteration left in its locals reaches the code after the loop exactly as
            // a `break`'s does (`record_loop_control_exit` files it as a back edge the loop flow
            // publishes). Dropping it typed Doctrine's `InsertBatch::batchByEntityType()`
            // result as an empty array -- its only push sits in a branch that `continue`s.
            StmtKind::Continue(levels) => {
                self.check_loop_exit(stmt.span, "continue", *levels)?;
                self.record_loop_control_exit(*levels, true, env);
                Ok(())
            }
            // The checker reads control flow from the statement tree and has no way to type a
            // jump. `crate::goto_lowering` rewrites every `goto` of a parsed file before this
            // pass, so one that arrives here came through a path that skipped it.
            StmtKind::Goto(_) => Err(CompileError::new(
                stmt.span,
                "Internal compiler error: 'goto' reached the type checker without being lowered",
            )),
            // A label that survives lowering belongs to a file without any `goto`: nothing can
            // jump to it, so it is an inert statement.
            StmtKind::GotoLabel(_) => Ok(()),
            StmtKind::ExprStmt(expr) => {
                // The one position an `unset(...)` may end a local binding from. elephc's parser
                // accepts `unset` as an expression (PHP's grammar does not), so the kill has to
                // be told where it is: from a `?:`/`??`/`&&` operand it would record decisions
                // for an operand that may never run, and its checker-side effects outlive the
                // discarded branch env. Saved and restored so a nested statement (a prelude
                // block, say) cannot leave this pointing at a finished node.
                let saved_statement_position = self
                    .statement_position_expr
                    .replace(expr as *const crate::parser::ast::Expr as usize);
                let result = self.infer_type_with_assignment_effects(expr, env);
                self.statement_position_expr = saved_statement_position;
                result?;
                super::core_attributes::check_discarded(self, expr, env);
                // elephc's `assert()` always runs and throws `AssertionError` on a false
                // assertion, so the statements after it see the asserted class, exactly as after
                // `if (!$x instanceof C) { throw ...; }`. Doctrine's `Parser::getAST()` reads
                // `$AST->selectClause` after `assert($AST instanceof AST\SelectStatement)`, on a
                // union with `DeleteStatement`. Lowering applies the same narrowing.
                if let Some(condition) = crate::types::asserted_instanceof_condition(expr) {
                    if let Some(narrowing) = self.guard_narrowing(condition, env)? {
                        env.insert(narrowing.var, narrowing.then_ty);
                    }
                }
                Ok(())
            }
            StmtKind::FunctionDecl { .. } => Ok(()),
            StmtKind::Return(expr) => {
                if let Some(e) = expr {
                    self.prepare_promotable_return(e, env);
                    let returned = self.infer_type_with_assignment_effects(e, env)?;
                    self.confirm_promotable_return(e, env);
                    self.record_return_boundary_exception_flow(&returned, env);
                    if self.current_return_declares_callable {
                        self.record_declared_callable_literal_name(e, env);
                    }
                    // EIR lowering checks a runtime-typed value returned from a declared
                    // `string`/`float`/`bool` return type only where recorded here, and the
                    // optimizer's exception summaries read the same record (the recorded
                    // site set holds these return spans next to the guarded arguments).
                    if crate::optimize::active_scalar_return_needs_guard(&returned, self.strict_types) {
                        self.record_scalar_guard_arg_site(e.span);
                    }
                    // Record the type as observed HERE, in flow order, so the later
                    // flow-insensitive return-coverage pass does not apply a narrowing that
                    // only holds further down the body to this return. See
                    // `Checker::flow_typed_returns`.
                    self.flow_typed_returns.insert(
                        (
                            self.current_loop_storage_scope.clone(),
                            stmt as *const Stmt as usize,
                        ),
                        (stmt.span, returned),
                    );
                    // `function &f() { return $obj->prop; }` returns a reference to the
                    // property, so promote it to a reference property program-wide.
                    // So does `return $obj->prop[$k]` (doctrine/orm's `UnitOfWork::&getEntityChangeSet()`
                    // returns `$this->entityChangeSets[$oid]`): the element is promoted in place
                    // inside the property's array, which needs the property itself as a cell.
                    let mut returned_place = e;
                    while let ExprKind::ArrayAccess { array, .. } = &returned_place.kind {
                        returned_place = array;
                    }
                    if self.current_by_ref_return {
                        if let ExprKind::PropertyAccess { object, property } = &returned_place.kind {
                            let object_ty = self.infer_type(object, env)?;
                            // A CLOSURE's `$this` is never settled by the scope it was written
                            // in: `Closure::bind`/`bindTo` can hand it any receiver, and the
                            // enclosing class is only the default. Inferring it as that class
                            // and promoting only there left a bound receiver of another class
                            // with an ordinary (non-cell) slot, which the runtime class dispatch
                            // then could not match at all.
                            let rebindable_this =
                                self.closure_depth > 0 && matches!(object.kind, ExprKind::This);
                            // `Closure::bind($closure, $object)` with an object of one known class
                            // settles the receiver of a literal closure for good.
                            let bound_class = rebindable_this
                                .then(|| self.closure_bound_this_class.clone())
                                .flatten();
                            let declared_class = if bound_class.is_some() {
                                bound_class
                            } else if rebindable_this {
                                None
                            } else {
                                crate::types::checker::single_object_class_name(&object_ty)
                            };
                            if let Some(class) = declared_class {
                                self.reference_property_promotions
                                    .insert((class, property.clone()));
                            } else {
                                // A by-reference closure returning `$this->prop` has a receiver
                                // that is only known at run time, so the class is unknown here.
                                // Promote the property on every class that declares it so the
                                // reference resolves at runtime through class-id dispatch.
                                let owners: Vec<String> = self
                                    .classes
                                    .iter()
                                    .filter(|(_, info)| {
                                        info.properties.iter().any(|(n, _)| n == property)
                                    })
                                    .map(|(name, _)| name.clone())
                                    .collect();
                                for owner in owners {
                                    self.reference_property_promotions
                                        .insert((owner, property.clone()));
                                }
                            }
                        }
                    }
                }
                self.record_finally_return(env);
                Ok(())
            }
            StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. } => Ok(()),
            StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ClassLikeActivate { .. }
            | StmtKind::ExternGlobalDecl { .. } => Ok(()),
        }
    }

    /// Checks a statement group whose body may not run, keeping the local-binding eligibility
    /// state honest about it.
    ///
    /// `local_conditional_depth` is raised for the whole group (the loop/branch CONDITION included,
    /// which is conservative and accepted), so no `unset` or retype inside it is eligible — the
    /// checker shares one mutable `TypeEnv` across branches, so a kill in one arm would otherwise
    /// leak into its siblings and into the code after the join.
    ///
    /// Names the group INTRODUCED — `foreach` and `list()` targets, `catch` variables, builtin
    /// out-parameters, array auto-vivification — are deliberately NOT swept into
    /// `local_binding_depth` afterwards. The sweep this replaced cloned every key of `env` on entry
    /// and re-walked them on exit, roughly quadrupling the cost of type-checking a 400-local scope,
    /// and it bought nothing: a MISSING depth entry and a depth of 1 or more are the same answer to
    /// [`Checker::local_binding_is_killable`], which is the only killable-relevant reader, and the
    /// pre-scan's `contains_key` probe runs at body entry, before any group has been walked.
    fn in_conditional_scope<F>(&mut self, env: &mut TypeEnv, f: F) -> Result<(), CompileError>
    where
        F: FnOnce(&mut Self, &mut TypeEnv) -> Result<(), CompileError>,
    {
        let mut boxed_ref_aliased = self.boxed_ref_aliased_locals.clone();
        self.conditional_boxed_ref_invalidations.push(HashSet::default());
        self.local_conditional_depth += 1;
        let result = f(self, env);
        self.local_conditional_depth -= 1;
        // Provenance is an affirmative storage proof for the current binding. A conditional
        // body may not execute, so new facts cannot escape. Conversely, invalidating an entry
        // fact on any path makes it unsafe at the join, even when another path preserves it.
        let invalidated = self
            .conditional_boxed_ref_invalidations
            .pop()
            .expect("conditional provenance scope must be balanced");
        boxed_ref_aliased.retain(|name| !invalidated.contains(name));
        self.boxed_ref_aliased_locals = boxed_ref_aliased;
        result
    }

    /// Validates a `break` or `continue` statement against the current loop depth.
    ///
    /// `keyword` is either `"break"` or `"continue"`. `levels` is the number of
    /// enclosing loops to exit. Errors if `levels` exceeds the available loop
    /// nesting depth or if the jump would escape a `finally` block.
    fn check_loop_exit(
        &self,
        span: crate::span::Span,
        keyword: &str,
        levels: usize,
    ) -> Result<(), CompileError> {
        if levels <= self.break_continue_depth {
            if self.loop_exit_stays_inside_finally(levels) {
                Ok(())
            } else {
                Err(CompileError::new(
                    span,
                    "Cannot jump out of a finally block",
                ))
            }
        } else {
            Err(CompileError::new(
                span,
                &format!("Cannot '{}' {} levels", keyword, levels),
            ))
        }
    }

    /// Returns `true` if a loop exit of `levels` enclosing loops stays inside all
    /// `finally` blocks that enclose the target.
    ///
    /// If no `finally` block applies to the target depth, returns `true` (safe).
    /// Otherwise computes whether `levels` stays within the innermost `finally`
    /// block's range.
    fn loop_exit_stays_inside_finally(&self, levels: usize) -> bool {
        let Some(finally_base_depth) = self.finally_break_continue_bases.last() else {
            return true;
        };
        let local_target_depth = self.break_continue_depth - finally_base_depth;
        levels <= local_target_depth
    }
}
