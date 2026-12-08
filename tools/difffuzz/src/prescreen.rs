//! Purpose:
//! Type-checks a batch with `elephc build --check` and removes the statements elephc refuses, so one unsupported
//! construct does not cost the whole case.
//!
//! Called from:
//! - `engine.rs` before every batch is run.
//!
//! Key details:
//! - Cases whose refusal cannot be located to a statement are bisected like a refused build; a single such
//!   case is counted as refused.
//! - A case left with no statement is counted as refused.

use crate::engine::{Class, Config, Shared};
use crate::findings::{confirm, refuse_case};
use crate::gen::Case;
use crate::program::render;
use crate::runner::{check, CheckError};
use crate::verdict::{class_of, fresh_dir, Evidence};

/// Type-checks the batch with `elephc build --check` and removes the statements elephc refuses, so one
/// unsupported construct does not cost the whole case. Cases whose refusal cannot be located to a
/// statement are bisected like a refused build; a single such case is counted as refused.
pub fn prescreen(cfg: &Config, sh: &Shared, cases: Vec<Case>) -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    let mut stack: Vec<Vec<Case>> = vec![cases];
    while let Some(mut g) = stack.pop() {
        let mut rounds = 0;
        while !g.is_empty() {
            let dir = fresh_dir(cfg, sh);
            let (text, spans) = crate::program::render_map(&g);
            let file = dir.join("prog.php");
            if let Err(e) = std::fs::write(&file, text) {
                sh.fail(format!("cannot write {}: {e}", file.display()));
                return out;
            }
            let res = check(&cfg.tools, &file, &dir);
            let _ = std::fs::remove_dir_all(&dir);
            let diags = match res {
                Ok(()) => {
                    out.extend(g);
                    break;
                }
                Err(CheckError::Refused(diags)) => diags,
                Err(CheckError::Fault(fault)) => {
                    // A crash or hang of `elephc build --check` is a finding, not a refusal: isolate the case, then confirm it.
                    if g.len() > 1 {
                        let right = g.split_off(g.len() / 2);
                        stack.push(right);
                        rounds = 0;
                        continue;
                    }
                    let (class, output) = class_of(sh, fault);
                    if let Class::Refused(msg) = &class {
                        refuse_case(cfg, sh, &g[0], msg);
                    } else {
                        let program = render(&g);
                        confirm(cfg, sh, &g[0], &program, &class, Evidence { php_out: String::new(), el_out: output });
                    }
                    break;
                }
            };
            let mut kill: Vec<(usize, usize, String)> = Vec::new();
            for d in &diags {
                if let Some(l) = d.line {
                    if let Some(s) = spans.iter().find(|s| l >= s.first_line && l < s.first_line + s.count) {
                        kill.push((s.case_pos, l - s.first_line, d.msg.clone()));
                    }
                }
            }
            kill.sort();
            kill.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
            if kill.is_empty() || rounds >= 10 {
                if g.len() > 1 {
                    let mid = g.len() / 2;
                    let right = g.split_off(mid);
                    stack.push(right);
                    rounds = 0;
                    continue;
                }
                let msg = diags[0].msg.clone();
                eprintln!("  refused case {} ({}): {msg}", g[0].index, g[0].generator);
                refuse_case(cfg, sh, &g[0], &msg);
                break;
            }
            for (pos, idx, msg) in kill.into_iter().rev() {
                eprintln!("  refused stmt in case {} ({}): {msg}", g[pos].index, g[pos].generator);
                {
                    let mut st = sh.stats();
                    *st.refusals.entry(msg).or_default() += 1;
                    st.by_gen.entry(g[pos].generator.clone()).or_default().refused_stmts += 1;
                }
                g[pos].stmts.remove(idx);
                g[pos].dropped += 1;
            }
            let mut kept = Vec::new();
            for c in g {
                if c.stmts.is_empty() {
                    refuse_case(cfg, sh, &c, "every statement refused");
                } else {
                    kept.push(c);
                }
            }
            g = kept;
            rounds += 1;
        }
    }
    out.sort_by_key(|c| c.index);
    for c in &out {
        if c.dropped > 0 {
            sh.stats().by_gen.entry(c.generator.clone()).or_default().salvaged += 1;
        }
    }
    out
}
