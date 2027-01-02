//! Purpose:
//! Marks locals bound to one another with `$t = &$s` as boxed `Mixed` storage when the values
//! stored through any of those names do not share one type.
//!
//! Called from:
//! - `crate::types::checker::Checker::run_mixed_storage_scan`.
//!
//! Key details:
//! - Aliased names share one cell, so they are judged as one binding and marked all together:
//!   marking a single member would box a value the other names still read unboxed.
//! - A value the scan cannot type exactly is not evidence, but its store is still recorded when
//!   the group is marked, because a boxed cell holds any value.
//! - A group is marked only when no binding moves a name that an earlier binding already
//!   involved: a re-pointed name leaves its cell, and the two cells it joins never hold each
//!   other's values.
//! - A group is marked only when every one of its bindings is an unconditional statement of the
//!   body. Lowering releases the value a binding replaces as a plain value, so a binding that a
//!   loop runs again must not turn a scalar slot into a boxed one.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::span::Span;
use crate::types::PhpType;

use super::{Checker, Facts, NameFacts};

/// One `$target = &$source` statement between two plain locals.
pub(super) struct AliasBind {
    /// The name being rebound.
    pub(super) target: String,
    /// The name it starts sharing a cell with.
    pub(super) source: String,
    /// Position of the statement in the walk, comparable with [`super::AssignSite::seq`].
    pub(super) seq: usize,
    /// Conditional nesting depth of the statement.
    pub(super) depth: u32,
}

/// One alias group that needs boxed storage.
pub(super) struct AliasMark {
    /// Every name sharing the cell.
    pub(super) members: BTreeSet<String>,
    /// The name and store the warning is filed against.
    pub(super) warn_name: String,
    pub(super) warn_span: Span,
    /// The two types that cannot share unboxed storage.
    pub(super) types: (PhpType, PhpType),
}

/// Groups the names connected by reference bindings.
fn groups(aliases: &[AliasBind]) -> Vec<BTreeSet<String>> {
    let mut groups: Vec<BTreeSet<String>> = Vec::new();
    for alias in aliases {
        let mut joined: BTreeSet<String> =
            [alias.target.clone(), alias.source.clone()].into_iter().collect();
        groups.retain(|group| {
            if group.is_disjoint(&joined) {
                return true;
            }
            joined.extend(group.iter().cloned());
            false
        });
        groups.push(joined);
    }
    groups
}

/// Returns whether one unboxed cell can hold both types without converting either value.
///
/// A store through a plain name may coerce a scalar to the local's type, but a shared cell has
/// to hand every alias the value that was stored.
fn same_layout(existing: &PhpType, new: &PhpType) -> bool {
    let scalar = |ty: &PhpType| {
        matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::Void)
    };
    // `false` and `bool` share one layout.
    let plain = |ty: &PhpType| match ty {
        PhpType::False => PhpType::Bool,
        other => other.clone(),
    };
    let (existing, new) = (plain(existing), plain(new));
    existing == new || !(scalar(&existing) && scalar(&new))
}

impl Checker {
    /// Returns the alias groups of this body whose stores disagree on a type, and takes every
    /// grouped name out of the per-name marking.
    pub(super) fn alias_group_marks(
        &self,
        facts: &mut Facts,
        pre_bound_own_storage: &HashMap<String, PhpType>,
    ) -> Vec<AliasMark> {
        let mut marks = Vec::new();
        for members in groups(&facts.aliases) {
            let fixed_cells = facts.aliases.iter()
                .filter(|alias| members.contains(&alias.target))
                .all(|alias| {
                    alias.depth == 0 && !facts.aliases.iter().any(|earlier| {
                        earlier.seq < alias.seq
                            && (earlier.target == alias.target || earlier.source == alias.target)
                    })
                });
            if fixed_cells
                && members.iter().all(|name| {
                    // A by-value capture or a parameter arrives with its own storage.
                    !pre_bound_own_storage.contains_key(name)
                        && self.alias_member_is_markable(name, &facts.names)
                })
            {
                if let Some(mark) = self.alias_conflict(&members, facts) {
                    marks.push(mark);
                }
            }
            for name in &members {
                facts.names.entry(name.clone()).or_default().disqualified = true;
            }
        }
        marks
    }

    /// Returns whether one grouped name has storage this body owns and can box.
    fn alias_member_is_markable(&self, name: &str, names: &BTreeMap<String, NameFacts>) -> bool {
        // A name that is only the source of a binding has no stores, and is still subject to
        // every exclusion.
        let unused = NameFacts::default();
        let facts = names.get(name).unwrap_or(&unused);
        !facts.disqualified
            && !facts.passed_by_ref
            && !self.active_ref_params.contains(name)
            && !self.local_binding_depth.contains_key(name)
            && !self.name_is_seeded_program_storage(name)
            // `global` and `$GLOBALS` reach a top-level name through program storage, which a
            // boxed frame cell would split from the alias.
            && !self.top_level_binding_is_program_global(name)
            && facts
                .assigns
                .iter()
                .map(|site| site.span)
                .chain(facts.inexact_spans.iter().copied())
                .all(|span| span.identifies_a_node())
    }

    /// Replays a group's exact stores and returns the first pair of types it cannot merge.
    ///
    /// Before its first reference binding a name is still on its own, so a straight-line retype
    /// re-binds it there as usual, and a value that an unconditional `$t = &$s` then discards
    /// never reaches the cell. From that binding on the cell is shared and every store has to
    /// merge with what any member holds.
    fn alias_conflict(&self, members: &BTreeSet<String>, facts: &Facts) -> Option<AliasMark> {
        // The first binding involving each name: from there on its stores reach the cell.
        let mut bound_at: BTreeMap<&str, usize> = BTreeMap::new();
        for alias in facts.aliases.iter().filter(|alias| members.contains(&alias.target)) {
            for name in [&alias.target, &alias.source] {
                bound_at.entry(name.as_str()).or_insert(alias.seq);
            }
        }
        let mut sites: Vec<(usize, &str, PhpType, u32, Span)> = members
            .iter()
            .filter_map(|name| facts.names.get(name).map(|entry| (name, entry)))
            .flat_map(|(name, entry)| {
                entry.assigns.iter().map(move |site| {
                    (site.seq, name.as_str(), site.ty.clone(), site.depth, site.span)
                })
            })
            .collect();
        sites.sort_by_key(|site| site.0);
        let mut before: BTreeMap<&str, (PhpType, u32, Span)> = BTreeMap::new();
        let mut shared: Vec<(&str, PhpType, Span)> = Vec::new();
        for (seq, name, ty, depth, span) in sites {
            if bound_at.get(name).is_some_and(|bound| seq > *bound) {
                shared.push((name, ty, span));
                continue;
            }
            let next = match before.get(name) {
                None => (ty, depth, span),
                Some((existing, bound, _)) => match self.merged_assignment_type(existing, &ty) {
                    Some(merged) => (merged, *bound, span),
                    None if depth == 0 && *bound == 0 => (ty, 0, span),
                    None => return Some(self.alias_mark(members, name, span, existing, &ty)),
                },
            };
            before.insert(name, next);
        }
        // A binding discards what its target held before.
        for alias in facts.aliases.iter().filter(|alias| members.contains(&alias.target)) {
            before.remove(alias.target.as_str());
        }
        let mut entries: Vec<(&str, PhpType, Span)> = before
            .into_iter()
            .map(|(name, (ty, _, span))| (name, ty, span))
            .collect();
        entries.extend(shared);
        // `str_replace()` writes an int through its `$count` argument, and a shared cell takes
        // that int only if it already holds nothing else.
        let counted = members
            .iter()
            .find(|name| facts.names.get(*name).is_some_and(|entry| entry.count_write));
        if let Some(name) = counted {
            if let Some((_, ty, span)) = entries.iter().find(|entry| entry.1 != PhpType::Int) {
                return Some(self.alias_mark(members, name, *span, ty, &PhpType::Int));
            }
        }
        let mut current: Option<PhpType> = None;
        for (name, ty, span) in entries {
            let Some(existing) = current else {
                current = Some(ty);
                continue;
            };
            match self.merged_assignment_type(&existing, &ty) {
                Some(merged) if same_layout(&existing, &ty) => current = Some(merged),
                _ => return Some(self.alias_mark(members, name, span, &existing, &ty)),
            }
        }
        None
    }

    /// Builds the mark for a group whose `existing` and `new` types conflict at `span`.
    fn alias_mark(
        &self,
        members: &BTreeSet<String>,
        name: &str,
        span: Span,
        existing: &PhpType,
        new: &PhpType,
    ) -> AliasMark {
        AliasMark {
            members: members.clone(),
            warn_name: name.to_string(),
            warn_span: span,
            types: (existing.clone(), new.clone()),
        }
    }
}
