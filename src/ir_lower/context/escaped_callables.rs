//! Purpose:
//! Finds tracked callable generations whose storage is reachable outside this activation.
//!
//! Called from:
//! - `LoweringContext::invalidate_escaped_callable_locals` at opaque PHP call boundaries.
//!
//! Key details:
//! - Reference cells and main-scope globals are the only invalidation candidates.
//! - Synthetic temporaries grow the generation map without growing the candidate set.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

/// Intersects tracked generations with escaped names, returning each name exactly once.
///
/// Each intersection is walked from its smaller side: the generation map only grows (every
/// cleared local keeps an entry), so filtering all of it on every opaque instruction cost 1,585
/// samples of a Symfony demo build's lowering. `ESCAPED_LOCAL_PROBES` counts the names walked in
/// tests, which is what pins that bound.
pub(super) fn names(
    epochs: &HashMap<String, u64>, references: &HashSet<String>,
    globals: &HashSet<String>, in_main: bool,
) -> Vec<String> {
    if epochs.is_empty() {
        return Vec::new();
    }
    let mut escaped: Vec<String> = Vec::new();
    // Names visited, for the regression test's counter.
    let visited = std::cell::Cell::new(0usize);
    let visit = |_: &&String| visited.set(visited.get() + 1);
    if references.len() < epochs.len() {
        escaped.extend(references.iter().inspect(visit).filter(|name| epochs.contains_key(*name)).cloned());
    } else {
        escaped.extend(epochs.keys().inspect(visit).filter(|name| references.contains(*name)).cloned());
    }
    if in_main {
        let fresh = |name: &&String| !references.contains(*name);
        if globals.len() < epochs.len() {
            escaped.extend(
                globals.iter().inspect(visit).filter(|name| epochs.contains_key(*name)).filter(fresh).cloned(),
            );
        } else {
            escaped.extend(
                epochs.keys().inspect(visit).filter(|name| globals.contains(*name)).filter(fresh).cloned(),
            );
        }
    }
    #[cfg(test)]
    super::ESCAPED_LOCAL_PROBES.with(|probes| {
        let (walked, full_scan) = probes.get();
        probes.set((walked + visited.get(), full_scan + epochs.len()));
    });
    #[cfg(not(test))]
    let _ = visited;
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks the semantic set formula for every tracked/reference/global combination.
    #[test]
    fn every_small_membership_combination_preserves_scope_rules() {
        for tracked in 0..8 {
            let epochs: HashMap<_, _> = (0..3).filter(|index| tracked & (1 << index) != 0)
                .map(|index| (format!("local{index}"), 7)).collect();
            for referenced in 0..8 {
                let references = (0..3).filter(|index| referenced & (1 << index) != 0)
                    .map(|index| format!("local{index}")).collect();
                for global in 0..8 {
                    let globals = (0..3).filter(|index| global & (1 << index) != 0)
                        .map(|index| format!("local{index}")).collect();
                    for in_main in [false, true] {
                        let mask = tracked & (referenced | if in_main { global } else { 0 });
                        let expected: HashSet<_> = (0..3).filter(|index| mask & (1 << index) != 0)
                            .map(|index| format!("local{index}")).collect();
                        let actual = names(&epochs, &references, &globals, in_main);
                        assert_eq!(actual.len(), expected.len());
                        assert_eq!(actual.into_iter().collect::<HashSet<_>>(), expected);
                    }
                }
            }
        }
    }

    /// Overlapping reference and global membership never advances one generation twice.
    #[test]
    fn overlapping_and_untracked_cells_remain_distinct() {
        let epochs = [("shared".to_string(), u64::MAX)].into_iter().collect();
        let references: HashSet<_> = ["shared".to_string(), "absent".to_string()].into_iter().collect();
        let globals = references.clone();
        assert_eq!(names(&epochs, &references, &globals, true), vec!["shared"]);
        assert_eq!(epochs["shared"], u64::MAX);
    }

    /// A large temporary inventory does not add escaped cells in either activation kind.
    #[test]
    fn many_temporaries_keep_only_the_sparse_escaped_set() {
        let epochs = (0..20000).map(|index| (format!("tmp{index}"), 0)).collect();
        let references = ["tmp7".to_string()].into_iter().collect();
        let globals = ["tmp9".to_string(), "missing".to_string()].into_iter().collect();
        assert_eq!(names(&epochs, &references, &globals, false), vec!["tmp7"]);
        assert_eq!(names(&epochs, &references, &globals, true).into_iter()
            .collect::<HashSet<_>>(), ["tmp7".to_string(), "tmp9".to_string()].into_iter().collect());
    }
}
