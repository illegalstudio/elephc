//! Purpose:
//! Keeps every `=&` alias of an array on one storage representation, by boxing the shared cell
//! when a write through one name would change what the other names still read.
//!
//! Called from:
//! - `stmt_check::assignments::locals::check_ref_assign`, for each `$target = &<source>`.
//! - `Checker::check_stmt`, before and after every statement.
//! - Closure inference, after a body that captures by reference.
//! - `driver::check_types_to_guard_fixpoint`, which checks the program again with the requested
//!   bindings boxed.
//!
//! Key details:
//! - `$a = &$x` gives both names one cell, but the environment types each name on its own. A
//!   write such as `$a[] = "x"` turns an `array<int>` cell into `array<mixed>`, and `$x` would
//!   keep reading boxed slots as raw integers.
//! - The first pass keeps typed storage and only records the conflict. The next pass gives the
//!   cell the boxed PHP `array` contract at the `=&` itself, on every path that reaches a write.
//!   Programs without a conflict are checked once and keep their typed storage.
//! - Groups are a MAY-alias fact: joining a group in a branch or a loop never leaves the old one.
//!   An extra member can only box a cell that could have stayed typed.
//! - Only a cell this frame creates can be boxed. A parameter, capture, global, static or
//!   declared local has a storage contract other code reads, so the write is refused instead.
//! - Each visit of a statement decides it again, so a conflict seen only in an early walk with
//!   incomplete types does not box anything.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::array_element_growth::boxes_array_elements;
use super::Checker;

/// One `$target = &$source` binding: the storage scope, the source's span and its name.
pub(crate) type ReferenceArraySite = (String, Span, String);

/// The names of one body that may share an array cell, and the bindings that created the cell.
#[derive(Clone, Debug, Default)]
struct ReferenceArrayGroup {
    names: BTreeSet<String>,
    sites: Vec<ReferenceArraySite>,
}

/// Every reference group of the body being checked.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReferenceArrayGroups {
    groups: Vec<ReferenceArrayGroup>,
    /// Names bound by `=&` to a property that holds a typed list, whose type the class owns.
    properties: BTreeSet<String>,
    /// A by-reference variadic (`&...$items`) and its aliases. The container holds the callers'
    /// reference cells, already in boxed elements, and a boxed copy of it would lose them.
    reference_lists: BTreeSet<String>,
}

impl ReferenceArrayGroups {
    /// Reports whether `name` already shares a cell with another name.
    fn contains(&self, name: &str) -> bool {
        self.groups.iter().any(|group| group.names.contains(name))
    }

    /// Ends `name`'s membership after an unconditional `unset` or rebinding.
    pub(crate) fn detach(&mut self, name: &str) {
        for group in &mut self.groups {
            group.names.remove(name);
        }
        self.groups.retain(|group| group.names.len() > 1);
        self.properties.remove(name);
        self.reference_lists.remove(name);
    }

    /// Joins `target` and `source`, with every group either one is already in.
    fn join(&mut self, target: &str, source: &str, site: Option<ReferenceArraySite>) {
        let mut joined = ReferenceArrayGroup {
            names: BTreeSet::from([target.to_string(), source.to_string()]),
            sites: site.into_iter().collect(),
        };
        self.groups.retain(|group| {
            let shares = group.names.contains(target) || group.names.contains(source);
            if shares {
                joined.names.extend(group.names.iter().cloned());
                joined.sites.extend(group.sites.iter().cloned());
            }
            !shares
        });
        self.groups.push(joined);
    }
}

/// The bindings a checker pass boxes, and the ones it found it still has to box.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReferenceArrayBoxing {
    /// Bindings whose cell this pass boxes, decided by the earlier passes.
    pub boxed_sites: HashSet<ReferenceArraySite>,
    /// Conflicting statements and the bindings each one needs boxed, as of their last visit.
    requests: HashMap<(String, Span), Vec<ReferenceArraySite>>,
}

impl ReferenceArrayBoxing {
    /// Returns the bindings the finished pass needs boxed, all of them typed in that pass.
    pub(crate) fn requested_sites(&self) -> impl Iterator<Item = &ReferenceArraySite> {
        self.requests.values().flatten()
    }
}

impl Checker {
    /// Ends the target's previous binding, for every `$target = &<source>`.
    ///
    /// A binding in a branch or a loop may be skipped, so it keeps the previous one as well.
    pub(crate) fn rebind_reference_array(&mut self, target: &str, source: &Expr) {
        let rebinds_itself = matches!(&source.kind, ExprKind::Variable(name) if name == target);
        if !rebinds_itself && self.local_conditional_depth == 0 {
            self.reference_array_groups.detach(target);
        }
    }

    /// Notes that `$target = &<property>` was bound, once `env` holds the property's type.
    ///
    /// Only a list with known raw elements can go stale. An empty list is read by its runtime
    /// layout, and boxed elements already hold any value.
    pub(crate) fn bind_reference_property_array(&mut self, target: &str, env: &TypeEnv) {
        if let Some(PhpType::Array(element)) = env.get(target) {
            if !matches!(element.codegen_repr(), PhpType::Mixed | PhpType::Never | PhpType::Void) {
                self.reference_array_groups.properties.insert(target.to_string());
            }
        }
    }

    /// Notes the by-reference variadic parameter of the body about to be checked.
    pub(crate) fn seed_by_ref_variadic_array(&mut self, variadic: Option<&String>, by_ref: bool) {
        if by_ref {
            self.reference_array_groups.reference_lists.extend(variadic.cloned());
        }
    }

    /// Records `$target = &$source` and boxes the new cell when an earlier pass asked for it.
    ///
    /// Runs before the target takes the source's type, so both names get the boxed one.
    pub(crate) fn bind_reference_array(
        &mut self,
        target: &str,
        source: &str,
        source_span: Span,
        source_was_aliased: bool,
        env: &mut TypeEnv,
    ) {
        if self.reference_array_groups.reference_lists.contains(source) {
            self.reference_array_groups.reference_lists.insert(target.to_string());
            return;
        }
        if !matches!(env.get(source), Some(PhpType::Array(_) | PhpType::AssocArray { .. })) {
            // A boxed or scalar source has one representation, but its group still grows.
            if self.reference_array_groups.contains(source) {
                self.reference_array_groups.join(target, source, None);
            }
            return;
        }
        let site = (!source_was_aliased
            && source_span.identifies_a_node()
            && self.reference_array_cell_is_frame_owned(source))
        .then(|| (self.current_loop_storage_scope.clone(), source_span, source.to_string()));
        if let Some(site) = site.as_ref().filter(|site| self.reference_array_boxing.boxed_sites.contains(site)) {
            self.boxed_reference_promotion_sites
                .entry((site.0.clone(), site.1))
                .or_default()
                .insert(source.to_string());
            let boxed = PhpType::php_array();
            self.record_local_storage_effect(source, &boxed);
            env.insert(source.to_string(), boxed);
        }
        self.reference_array_groups.join(target, source, site);
    }

    /// Reports whether `$x =& ...` creates a cell only this body reads with its checked type.
    fn reference_array_cell_is_frame_owned(&self, name: &str) -> bool {
        !self.active_globals.contains(name)
            && !self.active_statics.contains(name)
            && !self.static_local_names.contains(name)
            && !self.active_external_ref_bindings.contains(name)
            && !self.typed_local_names.contains_key(name)
            && !self.name_is_seeded_program_storage(name)
    }

    /// Returns the current types of all names that share an array cell with another name or with
    /// a property.
    pub(crate) fn reference_array_types(&self, env: &TypeEnv) -> Vec<(String, PhpType)> {
        self.reference_array_groups
            .groups
            .iter()
            .flat_map(|group| &group.names)
            .chain(&self.reference_array_groups.properties)
            .filter_map(|name| Some((name.clone(), env.get(name)?.clone())))
            .collect()
    }

    /// Compares every reference group with its types before `stmt` and settles a disagreement.
    pub(crate) fn check_reference_array_storage(
        &mut self,
        stmt: &Stmt,
        before: &[(String, PhpType)],
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let rebound = match &stmt.kind {
            StmtKind::RefAssign { target, .. } => Some(target.as_str()),
            _ => None,
        };
        let changed = before
            .iter()
            .filter(|(name, _)| rebound != Some(name.as_str()))
            .filter_map(|(name, previous)| Some((name.clone(), previous.clone(), env.get(name)?.clone())))
            .collect::<Vec<_>>();
        self.settle_reference_array_changes(stmt.span, &changed, env)
    }

    /// Settles what a closure body did to the arrays it captured by reference.
    ///
    /// `body_env` holds the captures' types at the end of the body. The body may run at any later
    /// point, so a storage change there conflicts with every other name of the cell from here on.
    pub(crate) fn check_captured_reference_arrays(
        &mut self,
        closure_span: Span,
        captures: &[String],
        env: &TypeEnv,
        body_env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let changed = captures
            .iter()
            .filter_map(|name| Some((name.clone(), env.get(name)?.clone(), body_env.get(name)?.clone())))
            .collect::<Vec<_>>();
        self.settle_reference_array_changes(closure_span, &changed, env)
    }

    /// Settles array storage changes made at `span`, given as name, previous and current type.
    ///
    /// Another name of the same cell that did not follow the change needs the cell boxed, so its
    /// bindings are requested for the next pass. When none is left to box, or a property owns the
    /// storage, the program is refused.
    fn settle_reference_array_changes(
        &mut self,
        span: Span,
        changed: &[(String, PhpType, PhpType)],
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let key = (self.current_loop_storage_scope.clone(), span);
        if span.identifies_a_node() {
            self.reference_array_boxing.requests.remove(&key);
        }
        let mut conflicts = Vec::new();
        for (name, previous, current) in changed {
            // A declared local writes back into its declared layout, whatever this read view says.
            if self.typed_local_names.contains_key(name) {
                continue;
            }
            if !matches!(previous, PhpType::Array(_) | PhpType::AssocArray { .. })
                || current.codegen_repr() == previous.codegen_repr()
            {
                continue;
            }
            if self.reference_array_groups.properties.contains(name)
                && boxes_array_elements(previous, current)
            {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "cannot change the array storage of ${name} while it refers to a property: \
                         the new values do not fit the property's element type; declare the \
                         property as `array`"
                    ),
                ));
            }
            for group in &self.reference_array_groups.groups {
                if !group.names.contains(name) {
                    continue;
                }
                let stale = group.names.iter().find(|other| {
                    *other != name
                        && env.get(*other).is_some_and(|ty| ty.codegen_repr() != current.codegen_repr())
                });
                if let Some(stale) = stale {
                    conflicts.push((name.clone(), stale.clone(), group.sites.clone()));
                }
            }
        }
        for (name, stale, sites) in conflicts {
            let boxed = &self.reference_array_boxing.boxed_sites;
            let pending = sites.into_iter().filter(|site| !boxed.contains(site)).collect::<Vec<_>>();
            if pending.is_empty() || !span.identifies_a_node() {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "cannot change the array storage of ${name} while ${stale} may refer to \
                         the same array: the new values do not fit the shared element type"
                    ),
                ));
            }
            self.reference_array_boxing.requests.entry(key.clone()).or_default().extend(pending);
        }
        Ok(())
    }
}
