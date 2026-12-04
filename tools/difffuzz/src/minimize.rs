//! Purpose:
//! Delta-debugging minimiser (ddmin) used to shrink a failing case to the statements that matter.
//!
//! Called from:
//! - `engine.rs` after a mismatch or crash is confirmed alone.
//!
//! Key details:
//! - `ddmin` is generic over the item type and takes a monotone "still fails" predicate plus a probe budget,
//!   so it can be unit-tested on synthetic failures without php or elephc.
//! - `minimize_case` shrinks the statement list first, then the declaration list, then the statements again;
//!   a candidate that is invalid PHP simply fails the predicate and is rejected.

use crate::gen::Case;
use std::collections::BTreeSet;

/// Collects the errors a php output shows: every caught `!<Name>Error:<message>` entry the program printed (class
/// names ending in `Error`: `Error`, `TypeError`, `ArgumentCountError`, `ValueError`...) and every line carrying a
/// php diagnostic (`Warning:`, `Deprecated:`, `Notice:`, `Fatal error:`...), with the file position cut off.
pub fn php_errors(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find('!') {
        rest = &rest[at + 1..];
        let name_len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '\\')).unwrap_or(rest.len());
        if name_len > 0 && rest[..name_len].ends_with("Error") && rest[name_len..].starts_with(':') {
            let message_end = rest.find(';').unwrap_or(rest.len());
            found.insert(format!("!{}", &rest[..message_end]));
        }
    }
    for line in text.lines() {
        if ["Warning:", "Deprecated:", "Notice:", "Fatal error:", "Parse error:"].iter().any(|k| line.contains(k)) {
            found.insert(line.split(" in /").next().unwrap_or(line).trim().to_string());
        }
    }
    found
}

/// True when the php output of a reduced program shows an error the original php output did not show: the reduction
/// then differs for another reason (a lost declaration, an uninitialised property, a wrong argument count...).
pub fn introduces_error(original: &str, candidate: &str) -> bool {
    !php_errors(candidate).is_subset(&php_errors(original))
}

/// Reduces `items` to a locally minimal sublist for which `test` still returns true.
/// `budget` bounds the number of `test` calls and is decremented in place.
pub fn ddmin<T: Clone>(items: Vec<T>, budget: &mut usize, test: &mut dyn FnMut(&[T]) -> bool) -> Vec<T> {
    let mut items = items;
    let mut n = 2usize;
    while items.len() >= 2 && *budget > 0 {
        let chunk = items.len().div_ceil(n);
        let mut reduced = false;
        let mut start = 0;
        while start < items.len() {
            if *budget == 0 {
                break;
            }
            let end = (start + chunk).min(items.len());
            let mut complement: Vec<T> = items[..start].to_vec();
            complement.extend_from_slice(&items[end..]);
            *budget -= 1;
            if !complement.is_empty() && test(&complement) {
                items = complement;
                n = n.saturating_sub(1).max(2);
                reduced = true;
                break;
            }
            start = end;
        }
        if !reduced {
            if n >= items.len() {
                break;
            }
            n = (n * 2).min(items.len());
        }
    }
    if items.len() == 1 && *budget > 0 {
        // Try the empty list too: some failures need no statement at all.
        *budget -= 1;
        if test(&[]) {
            items.clear();
        }
    }
    items
}

/// Shrinks a case while `fails` keeps returning true; `budget` bounds the number of predicate calls.
pub fn minimize_case(case: &Case, budget: usize, fails: &mut dyn FnMut(&Case) -> bool) -> Case {
    let mut budget = budget;
    let mut best = case.clone();
    for pass in 0..3 {
        if pass == 1 {
            let base = best.clone();
            let decls = ddmin(base.decls.clone(), &mut budget, &mut |ds: &[String]| {
                let mut c = base.clone();
                c.decls = ds.to_vec();
                fails(&c)
            });
            best.decls = decls;
        } else {
            let base = best.clone();
            let stmts = ddmin(base.stmts.clone(), &mut budget, &mut |ss: &[String]| {
                let mut c = base.clone();
                c.stmts = ss.to_vec();
                fails(&c)
            });
            best.stmts = stmts;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Caught errors and php diagnostics are collected; exceptions and ordinary values are not.
    #[test]
    fn php_errors_collects_errors_and_diagnostics() {
        let out = "== args= exit=Some(0)\ncase 1: !TypeError:bad type;integer=1;!RuntimeException:fine;!Error:Class \"X\" not found;\n-- stderr:\nWarning: Undefined variable $a in /tmp/x/prog.php on line 4\n";
        let e = php_errors(out);
        assert!(e.contains("!TypeError:bad type") && e.contains("!Error:Class \"X\" not found"));
        assert!(e.contains("Warning: Undefined variable $a"));
        assert_eq!(e.len(), 3, "{e:?}");
    }

    /// Only an error absent from the original counts; the original's own errors may stay.
    #[test]
    fn introduces_error_ignores_the_originals_errors() {
        let original = "case 1: !DivisionByZeroError:Division by zero;";
        assert!(!introduces_error(original, "case 1: !DivisionByZeroError:Division by zero;"));
        assert!(!introduces_error(original, "case 1: integer=1;"));
        assert!(introduces_error(original, "case 1: !ArgumentCountError:Too few arguments;"));
        assert!(introduces_error(original, "case 1: !DivisionByZeroError:Division by zero;!ValueError:x;"));
    }

    /// A failure needing exactly two items must reduce to those two items.
    #[test]
    fn ddmin_finds_the_two_needed_items() {
        let items: Vec<u32> = (0..30).collect();
        let mut budget = 1000;
        let out = ddmin(items, &mut budget, &mut |s: &[u32]| s.contains(&3) && s.contains(&17));
        assert_eq!(out, vec![3, 17]);
    }

    /// The probe budget must bound the work done.
    #[test]
    fn ddmin_respects_budget() {
        let items: Vec<u32> = (0..64).collect();
        let mut budget = 5;
        let mut calls = 0;
        let _ = ddmin(items, &mut budget, &mut |_s: &[u32]| {
            calls += 1;
            true
        });
        assert!(calls <= 6);
    }

    /// A synthetic mismatch (statement `X` is the cause) must minimise to that statement.
    #[test]
    fn minimize_case_keeps_the_culprit() {
        let case = Case {
            index: 1,
            dropped: 0,
            hash: 0,
            generator: "t".into(),
            decls: vec!["function a() {}".into(), "function b() {}".into()],
            stmts: (0..12).map(|i| if i == 7 { "CULPRIT;".to_string() } else { format!("s{i};") }).collect(),
        };
        let m = minimize_case(&case, 500, &mut |c: &Case| c.stmts.iter().any(|s| s == "CULPRIT;"));
        assert_eq!(m.stmts, vec!["CULPRIT;".to_string()]);
        assert!(m.decls.is_empty());
    }
}
