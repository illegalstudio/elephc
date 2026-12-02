//! Purpose:
//! Tracks which PHP locals share one reference cell along one path of a body, and which of
//! those sets are known exactly.
//!
//! Called from:
//! - `crate::types::checker::array_layout_changes::alias_scan`, which walks a body before the
//!   checker decides where a key-preserving sort may turn a packed local into a hash.
//!
//! Key details:
//! - A set is a must-alias fact. A join keeps a set only when every edge has the same members.
//! - A name is imprecise when some path may share its cell with a name outside its set: a set
//!   dropped at a join, a by-reference capture or parameter, or an interior or global binding.
//!   A sort must not change the layout of such a cell, because a name it cannot retype would
//!   still read the old layout.

use std::collections::{BTreeSet, HashMap};

/// PHP reference sets along one path of a body.
///
/// `$r = &$a` puts both names in one group. Rebinding `$r` moves only `$r`. A later
/// key-preserving sort through either name retypes every current member, so the shared
/// cell is not left with one alias still reading the old packed layout.
#[derive(Clone, Debug, Default)]
pub(crate) struct RefAliasGroups {
    next: u32,
    group_of: HashMap<String, u32>,
    /// Names whose cell may also be reached through a name this tracking does not list.
    imprecise: BTreeSet<String>,
}

impl RefAliasGroups {
    /// Puts `target` in `source`'s reference set, creating the set when `source` has none.
    ///
    /// The target shares the source's cell from now on, so it is exact only when the source is.
    pub(crate) fn join(&mut self, target: &str, source: &str) {
        if target == source {
            return;
        }
        let group = if let Some(group) = self.group_of.get(source).copied() {
            group
        } else {
            self.next = self.next.saturating_add(1);
            let group = self.next;
            self.group_of.insert(source.to_string(), group);
            group
        };
        self.group_of.insert(target.to_string(), group);
        if self.imprecise.contains(source) {
            self.imprecise.insert(target.to_string());
        } else {
            self.imprecise.remove(target);
        }
    }

    /// Removes `name` from whatever set it belongs to, leaving the other members together.
    pub(crate) fn detach(&mut self, name: &str) {
        self.group_of.remove(name);
    }

    /// Ends every alias of `name` after `unset`, so a later plain assignment starts exact.
    pub(crate) fn forget(&mut self, name: &str) {
        self.group_of.remove(name);
        self.imprecise.remove(name);
    }

    /// Records that `name` and its current set may share a cell with untracked names.
    pub(crate) fn mark_imprecise(&mut self, name: &str) {
        for member in self.members(name) {
            self.imprecise.insert(member);
        }
    }

    /// Reports whether every name sharing `name`'s cell is listed in its set.
    pub(crate) fn is_exact(&self, name: &str) -> bool {
        self.members(name)
            .iter()
            .all(|member| !self.imprecise.contains(member))
    }

    /// Returns the names that currently share `name`'s cell, including `name`.
    pub(crate) fn members(&self, name: &str) -> Vec<String> {
        let Some(group) = self.group_of.get(name).copied() else {
            return vec![name.to_string()];
        };
        let mut names = self
            .group_of
            .iter()
            .filter(|(_, candidate)| **candidate == group)
            .map(|(member, _)| member.clone())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// Returns the member set of `name`, empty when `name` is not in a reference set.
    fn member_set(&self, name: &str) -> BTreeSet<String> {
        let Some(group) = self.group_of.get(name).copied() else {
            return BTreeSet::new();
        };
        self.group_of
            .iter()
            .filter(|(_, candidate)| **candidate == group)
            .map(|(member, _)| member.clone())
            .collect()
    }

    /// Keeps the names that share a reference cell on every edge.
    ///
    /// A name added on only one edge drops out. Names that stay together on every edge,
    /// such as `$a` and `$r` when one edge also aliases `$s`, remain one set. Every name
    /// whose set differs on some edge becomes imprecise, together with that edge's members:
    /// after `if ($c) { $r = &$b; }` the name `$b` may still share `$r`'s cell.
    pub(crate) fn intersect(edges: &[&Self]) -> Self {
        let Some(first) = edges.first() else {
            return Self::default();
        };
        if edges.len() == 1 {
            return (*first).clone();
        }
        let mut result = Self::default();
        for edge in edges {
            result.imprecise.extend(edge.imprecise.iter().cloned());
        }
        let mut canon: HashMap<BTreeSet<String>, u32> = HashMap::new();
        let mut names = first.group_of.keys().cloned().collect::<Vec<_>>();
        names.sort();
        let mut seen = BTreeSet::new();
        for name in names {
            if !seen.insert(name.clone()) {
                continue;
            }
            let mut common = first.member_set(&name);
            if common.len() < 2 {
                continue;
            }
            let mut absent = false;
            for edge in edges.iter().skip(1) {
                let members = edge.member_set(&name);
                if members.len() < 2 {
                    absent = true;
                    break;
                }
                common = common.intersection(&members).cloned().collect();
            }
            if absent || common.len() < 2 {
                continue;
            }
            let group = if let Some(group) = canon.get(&common).copied() {
                group
            } else {
                result.next = result.next.saturating_add(1);
                let group = result.next;
                canon.insert(common.clone(), group);
                group
            };
            for member in &common {
                seen.insert(member.clone());
                result.group_of.insert(member.clone(), group);
            }
        }
        for edge in edges {
            for name in edge.group_of.keys() {
                let kept = result.member_set(name);
                let edge_members = edge.member_set(name);
                if kept != edge_members {
                    result.imprecise.extend(edge_members);
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::RefAliasGroups;

    /// A set rebuilt on only one edge leaves every name it touched imprecise.
    #[test]
    fn join_drops_and_taints_a_one_sided_rebinding() {
        let mut entry = RefAliasGroups::default();
        entry.join("r", "a");
        let mut rebound = entry.clone();
        rebound.detach("r");
        rebound.join("r", "b");
        let joined = RefAliasGroups::intersect(&[&rebound, &entry]);
        assert_eq!(joined.members("r"), vec!["r".to_string()]);
        assert!(!joined.is_exact("r"));
        assert!(!joined.is_exact("a"));
        assert!(!joined.is_exact("b"));
    }

    /// A set present unchanged on every edge stays exact.
    #[test]
    fn join_keeps_an_unchanged_set_exact() {
        let mut entry = RefAliasGroups::default();
        entry.join("r", "a");
        let joined = RefAliasGroups::intersect(&[&entry, &entry.clone()]);
        assert_eq!(joined.members("a"), vec!["a".to_string(), "r".to_string()]);
        assert!(joined.is_exact("a"));
    }

    /// Rebinding an imprecise name to an exact cell makes that name exact again.
    #[test]
    fn rebinding_takes_the_source_precision() {
        let mut groups = RefAliasGroups::default();
        groups.join("r", "a");
        groups.mark_imprecise("r");
        assert!(!groups.is_exact("a"));
        groups.detach("r");
        groups.join("r", "c");
        assert!(groups.is_exact("r"));
        assert!(groups.is_exact("c"));
        assert!(!groups.is_exact("a"));
    }
}
