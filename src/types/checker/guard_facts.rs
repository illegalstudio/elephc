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
//! - A program no level makes pass reports each body at the level that left it the fewest errors.

use std::collections::{HashMap, HashSet};

use super::Checker;
use crate::errors::CompileError;
use crate::parser::ast::Expr;
use crate::span::Span;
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

/// The distinct errors one pass reported in each body it refused. A body can be walked several
/// times in a pass, so an error counts once per place and message.
pub(crate) type RefusedBodies = HashMap<BodyKey, HashSet<(Span, String)>>;

/// The levels one checker pass uses.
#[derive(Clone, Default)]
pub(crate) struct GuardFactLevels {
    /// Level of every body that has no entry of its own.
    base: GuardFacts,
    /// Bodies raised above `base`.
    bodies: HashMap<BodyKey, GuardFacts>,
}

impl GuardFactLevels {
    /// Returns the level of one body.
    fn of(&self, body: &BodyKey) -> GuardFacts {
        self.bodies.get(body).copied().unwrap_or_default().max(self.base)
    }

    /// Raises the refused bodies, or every body when none of them can be raised.
    ///
    /// The second case covers an error reported outside a body. Returns `false` when all
    /// facts were in use already, so the error stands.
    fn raise(&mut self, refused: &RefusedBodies) -> bool {
        let mut raised = false;
        for key in refused.keys() {
            if let Some(next) = self.of(key).raised() {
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

/// What the driver does after a refused pass.
pub(crate) enum NextPass {
    /// Check again with the levels of the search.
    Again,
    /// Report this error.
    Refuse(CompileError),
}

/// The search for levels that make a program pass, and its earlier refused passes.
#[derive(Default)]
pub(crate) struct GuardFactSearch {
    /// Levels of the next pass.
    pub(crate) levels: GuardFactLevels,
    /// Every refused pass: its levels, the errors in its bodies and the error it reported.
    refused: Vec<(GuardFactLevels, RefusedBodies, CompileError)>,
    /// Whether the next pass only collects the errors to report.
    reporting: bool,
}

impl GuardFactSearch {
    /// Takes a refused pass and chooses the next one.
    ///
    /// `can_raise` says the pass withheld an optional fact. Once no level is left to try, the
    /// program is refused with every body at the level that left it the fewest errors, the
    /// lowest one on a tie: a body that passes at some level is not blamed for an error it only
    /// has at the level tried last for the sake of another body.
    pub(crate) fn after_refusal(
        &mut self, error: CompileError, bodies: &RefusedBodies, can_raise: bool,
    ) -> NextPass {
        if self.reporting {
            // Bodies share inferred types, so the combination is only kept when it is not worse.
            let best = self.refused.drain(..).map(|(_, _, error)| error)
                .min_by_key(|error| error.flatten().len());
            return NextPass::Refuse(match best {
                Some(best) if best.flatten().len() < error.flatten().len() => best,
                _ => error,
            });
        }
        self.refused.push((self.levels.clone(), bodies.clone(), error));
        if can_raise && self.levels.raise(bodies) {
            return NextPass::Again;
        }
        self.levels = self.least_refused_levels();
        let same = |levels: &GuardFactLevels| levels.base == self.levels.base
            && self.levels.bodies.keys().chain(levels.bodies.keys())
                .all(|body| levels.of(body) == self.levels.of(body));
        if let Some(index) = self.refused.iter().position(|(levels, ..)| same(levels)) {
            return NextPass::Refuse(self.refused.swap_remove(index).2);
        }
        self.reporting = true;
        NextPass::Again
    }

    /// Returns the level with the fewest errors for every body some pass refused.
    fn least_refused_levels(&self) -> GuardFactLevels {
        let bodies: HashSet<&BodyKey> = self.refused.iter().flat_map(|(_, bodies, _)| bodies.keys()).collect();
        let bodies = bodies.into_iter().filter_map(|body| {
            let level = self.refused.iter().map(|(levels, refused, _)| {
                (refused.get(body).map_or(0, HashSet::len), levels.of(body))
            }).min()?.1;
            Some((body.clone(), level))
        }).collect();
        GuardFactLevels { base: GuardFacts::Declared, bodies }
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
        levels.of(&self.guard_body())
    }

    /// Returns whether the body may use the optional facts, and remembers that one was asked for.
    pub(crate) fn uses_optional_guard_facts(&mut self) -> bool {
        self.saw_optional_guard = true;
        self.guard_facts() != GuardFacts::Declared
    }

    /// Records that a return of `body` with type `ty` was refused, which is only known after the
    /// body was left.
    pub(crate) fn record_refused_return(&mut self, body: BodyKey, ty: &PhpType) {
        self.refusals += 1;
        self.refused_bodies.entry(body).or_default().insert((Span::dummy(), ty.to_string()));
    }

    /// Records that `error` refused the body being checked.
    pub(crate) fn record_refused_body(&mut self, error: &CompileError) {
        self.refusals += 1;
        let errors = error.flatten().into_iter().map(|error| (error.span, error.message));
        self.refused_bodies.entry(self.guard_body()).or_default().extend(errors);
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
