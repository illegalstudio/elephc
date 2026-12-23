//! Purpose:
//! Decides how much a guard may tell the checker about the local it tests.
//!
//! Called from:
//! - `driver::check_types_impl`, which raises the level of a refused body and checks again.
//! - `stmt_check::narrowing` and `stmt_check::control_flow` before publishing an optional fact.
//!
//! Key details:
//! - The truthiness of a local, `is_object()`, the alternatives of an `||` over `mixed` and a
//!   false `do`-`while` or `for` condition are optional facts. So is the type of a local that a
//!   later `&&` or `||` operand binds, which is `mixed` without it. A narrower type is not only
//!   accepted in more places: every type derived from it is narrower too, and a later store that
//!   the wider type allowed no longer fits. So a body is first checked without them, and uses
//!   them only when it is refused.
//! - A pass starts from a fresh checker, so a refused attempt leaves nothing behind.

use std::collections::{HashMap, HashSet};

use super::Checker;
use crate::parser::ast::Expr;
use crate::types::{PhpType, TypeEnv};

/// The optional guard facts a body is checked with, from none to all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GuardFacts {
    /// A guard only publishes the facts that every body relies on.
    #[default]
    Declared,
    /// Reads of the guarded local see the optional facts, but a copy keeps its wider type.
    Reads,
    /// A copy takes the narrowed type too.
    Copies,
}

impl GuardFacts {
    /// Returns the next level, or `None` when every fact is already in use.
    fn raised(self) -> Option<Self> {
        match self {
            Self::Declared => Some(Self::Reads),
            Self::Reads => Some(Self::Copies),
            Self::Copies => None,
        }
    }
}

/// The function-like body a statement belongs to: its class, method and function names. A closure
/// belongs to the body that declares it, and the top level has none of the three.
pub(crate) type BodyKey = (Option<String>, Option<String>, Option<String>);

/// The levels one checker pass uses.
#[derive(Clone, Default)]
pub(crate) struct GuardFactLevels {
    /// Level of every body that has no entry of its own.
    base: GuardFacts,
    /// Bodies raised above `base`.
    bodies: HashMap<BodyKey, GuardFacts>,
}

impl GuardFactLevels {
    /// Raises the refused bodies, or every body when none of them can be raised.
    ///
    /// The second case covers an error reported outside a body. Returns `false` when all
    /// facts were in use already, so the error stands.
    pub(crate) fn raise(&mut self, refused: &HashSet<BodyKey>) -> bool {
        let mut raised = false;
        for key in refused {
            let level = self.bodies.get(key).copied().unwrap_or_default().max(self.base);
            if let Some(next) = level.raised() {
                self.bodies.insert(key.clone(), next);
                raised = true;
            }
        }
        if raised {
            return true;
        }
        let Some(next) = self.base.raised() else { return false };
        self.base = next;
        true
    }
}

impl Checker {
    /// Names the body being checked. A function is named alone: it is walked again, possibly from
    /// inside a method, when a callee's return type changes, and must keep its level there.
    pub(crate) fn guard_body(&self) -> BodyKey {
        if let Some(function) = self.current_function.as_ref().filter(|name| self.fn_decls.contains_key(*name)) {
            return (None, None, Some(function.clone()));
        }
        (self.current_class.clone(), self.current_method.clone(), self.current_function.clone())
    }

    /// Returns which optional guard facts the body being checked may use.
    pub(crate) fn guard_facts(&self) -> GuardFacts {
        let levels = &self.guard_fact_levels;
        if levels.bodies.is_empty() {
            return levels.base;
        }
        levels.bodies.get(&self.guard_body()).copied().unwrap_or_default().max(levels.base)
    }

    /// Returns whether the body may use the optional facts, and remembers that one was asked for.
    pub(crate) fn uses_optional_guard_facts(&mut self) -> bool {
        self.saw_optional_guard = true;
        self.guard_facts() != GuardFacts::Declared
    }

    /// Records that a return of `body` was refused, which is only known after the body was left.
    pub(crate) fn record_refused_return(&mut self, body: BodyKey) {
        self.refusals += 1;
        self.refused_bodies.insert(body);
    }

    /// Records that the body being checked was refused.
    pub(crate) fn record_refused_body(&mut self) {
        self.refusals += 1;
        self.refused_bodies.insert(self.guard_body());
    }

    /// Remembers what a guarded local was before an optional fact narrowed it to `views`.
    pub(crate) fn record_guard_view_input(&mut self, name: &str, input: &PhpType, views: [&PhpType; 2]) {
        let known = self.guard_view_inputs.entry(name.to_string()).or_default();
        for view in views.into_iter().filter(|view| *view != input) {
            known.retain(|(earlier, _)| earlier != view);
            known.push((view.clone(), input.clone()));
        }
    }

    /// Gives the guarded locals a copied value forwards their type from before the guard.
    ///
    /// `$copy = $t` inside `if ($t)` is a second local of its own: `$copy = false` may follow.
    /// Returns the replaced entries for [`Checker::restore_copied_views`].
    pub(crate) fn widen_copied_views(&mut self, value: &Expr, env: &mut TypeEnv) -> Vec<(String, PhpType, PhpType)> {
        if self.guard_facts() != GuardFacts::Reads || self.guard_view_inputs.is_empty() {
            return Vec::new();
        }
        let mut names = HashSet::new();
        super::stmt_check::collect_forwarded_locals(value, &mut names);
        let widened: Vec<_> = names.into_iter().filter_map(|name| {
            let view = env.get(&name)?.clone();
            let mut input = view.clone();
            // Nested guards narrow step by step, and each step recorded its own input.
            for _ in 0..8 {
                match self.guard_view_inputs.get(&name)?.iter().find(|(known, _)| *known == input) {
                    Some((_, wider)) => input = wider.clone(),
                    None => break,
                }
            }
            if input == view {
                return None;
            }
            env.insert(name.clone(), input.clone());
            Some((name, view, input))
        }).collect();
        self.saw_optional_guard |= !widened.is_empty();
        widened
    }

    /// Restores the views `widen_copied_views` replaced, unless the value stored the local.
    pub(crate) fn restore_copied_views(&self, widened: Vec<(String, PhpType, PhpType)>, env: &mut TypeEnv) {
        for (name, view, input) in widened {
            if env.get(&name) == Some(&input) {
                env.insert(name, view);
            }
        }
    }
}
