//! Purpose:
//! Handles a suspected difference: records its class in the statistics, confirms it by running the case alone,
//! minimises it and hands the finding to `store.rs`.
//!
//! Called from:
//! - `engine.rs` after a batch comparison and `prescreen.rs` for whole-case refusals.
//!
//! Key details:
//! - A case that differs in the batch but not alone is reported as BATCH-ONLY (cross-case state or
//!   whole-program inference leaking between cases).
//! - `--min-budget 0` is statistics mode: suspects are counted and saved without solo confirmation.

use crate::engine::{Class, Config, Shared};
use crate::gen::Case;
use crate::minimize::{introduces_error, minimize_case};
use crate::program::render;
use crate::baseline::{self, Entry};
use crate::store::{save, save_php_invalid, Finding, Scope};
use crate::verdict::{solo_eval, Evidence, Solo};

/// Records a class for a case in the statistics.
pub fn record(sh: &Shared, generator: &str, class: &Class, batch_only: bool) {
    let mut st = sh.stats();
    let c = st.by_gen.entry(generator.to_string()).or_default();
    match class {
        Class::Identical => c.identical += 1,
        Class::Mismatch if batch_only => c.batch_only += 1,
        Class::Mismatch => c.mismatch += 1,
        Class::Crash if batch_only => c.batch_only += 1,
        Class::Timeout if batch_only => c.batch_only += 1,
        Class::Stderr if batch_only => c.batch_only += 1,
        Class::CompilerCrash(_) | Class::CompilerTimeout(_) if batch_only => c.batch_only += 1,
        Class::Crash => c.crash += 1,
        Class::Timeout => c.timeout += 1,
        Class::Stderr => c.stderr += 1,
        Class::CompilerCrash(_) => c.compiler_crash += 1,
        Class::CompilerTimeout(_) => c.compiler_timeout += 1,
        Class::Refused(_) => c.refused += 1,
        Class::PhpInvalid(_) => c.php_invalid += 1,
    }
    match class {
        Class::Refused(m) => *st.refusals.entry(m.clone()).or_default() += 1,
        Class::PhpInvalid(m) => *st.invalid.entry(m.clone()).or_default() += 1,
        _ => {}
    }
}

/// Registers a case that differs from php (or is refused or php-invalid) under its baseline key and returns true when
/// the run's baseline already holds that key, in which case it is counted as known and nothing more is spent on it.
/// `class` is the class assigned before any solo confirmation. Without a baseline nothing is known.
pub fn note_entry(cfg: &Config, sh: &Shared, case: &Case, class: &Class) -> bool {
    let name = class.key_name();
    let key = baseline::key(&name, case.hash);
    let known = cfg.baseline.as_ref().is_some_and(|b| b.contains_key(&key));
    let mut st = sh.stats();
    let entry = Entry { seed: cfg.seed, case: case.index, generator: case.generator.clone(), known };
    if st.entries.insert(key, entry).is_none() && known {
        let c = st.by_gen.entry(case.generator.clone()).or_default();
        c.known += 1;
        if !matches!(class, Class::Refused(_) | Class::PhpInvalid(_)) {
            c.known_judged += 1;
        }
    }
    known
}

/// Handles a case the compiler refused whole: it is counted and keyed. With a baseline, a new one is also saved
/// (`refused-<seed>-<case>/`) so it can be read; without one it stays a histogram entry only.
pub fn refuse_case(cfg: &Config, sh: &Shared, case: &Case, msg: &str) {
    let class = Class::Refused(msg.to_string());
    record(sh, &case.generator, &class, false);
    if !note_entry(cfg, sh, case, &class) && cfg.baseline.is_some() {
        let solo = Solo { class, php_out: String::new(), el_out: format!("{msg}\n") };
        let extra = "the compiler refused the whole case with an ordinary diagnostic (elephc.out holds the first one); it is saved because it is not in the baseline\n";
        save(cfg, sh, &Finding { kind: "REFUSED", case, program: &render(std::slice::from_ref(case)), solo: &solo, extra, scope: Scope::Solo });
    }
}

/// Handles a case php rejects: it is counted and keyed; `save` says whether a new one is written to disk
/// (a known one never is).
pub fn invalid_case(cfg: &Config, sh: &Shared, case: &Case, msg: &str, save: bool) {
    let class = Class::PhpInvalid(msg.to_string());
    record(sh, &case.generator, &class, false);
    if !note_entry(cfg, sh, case, &class) && save {
        save_php_invalid(cfg, sh, case, msg);
    }
}

/// Counts a suspect that was not confirmed alone (statistics mode) in its own column.
fn record_unconfirmed(sh: &Shared, generator: &str) {
    sh.stats().by_gen.entry(generator.to_string()).or_default().unconfirmed += 1;
}

/// Joins what a solo run and the batch run printed, each under a heading, for a BATCH-ONLY finding.
fn joined(alone: &str, batch: &str) -> String {
    format!("-- alone:\n{alone}-- in the batch run:\n{batch}")
}

/// Confirms a suspect case alone, minimises it and saves the finding. `evidence` is what the batch run printed
/// for the case: it is what an unconfirmed finding (statistics mode) saves, and it accompanies a BATCH-ONLY one.
pub fn confirm(cfg: &Config, sh: &Shared, case: &Case, batch_program: &str, suspected: &Class, evidence: Evidence) {
    if note_entry(cfg, sh, case, suspected) {
        // In the baseline: known, so no solo confirmation, no minimisation and nothing saved.
        return;
    }
    if cfg.min_budget == 0 && !batch_program.is_empty() {
        // Statistics mode: count the suspect without spending compiles on confirmation or minimisation.
        record_unconfirmed(sh, &case.generator);
        let solo = Solo { class: suspected.clone(), php_out: evidence.php_out, el_out: evidence.el_out };
        let kind = format!("UNCONFIRMED-{}", suspected.kind());
        let extra = "unconfirmed: --min-budget 0 skips the solo confirmation, so the difference was seen in the batch run only; php.out and elephc.out are that run's output for this case\n";
        save(cfg, sh, &Finding { kind: &kind, case, program: batch_program, solo: &solo, extra, scope: Scope::Batch });
        return;
    }
    let solo = solo_eval(cfg, sh, case);
    if sh.failed() {
        return;
    }
    match &solo.class {
        Class::Identical => {
            record(sh, &case.generator, suspected, true);
            let extra = format!("BATCH-ONLY: differs ({suspected:?}) inside the batch but not alone: cross-case state or whole-program inference.\nphp.out and elephc.out hold the alone run, then the batch run.\n");
            let both = Solo { class: solo.class.clone(), php_out: joined(&solo.php_out, &evidence.php_out), el_out: joined(&solo.el_out, &evidence.el_out) };
            save(cfg, sh, &Finding { kind: "BATCH-ONLY", case, program: batch_program, solo: &both, extra: &extra, scope: Scope::Batch });
        }
        Class::Mismatch | Class::Crash | Class::Stderr | Class::CompilerCrash(_) => {
            record(sh, &case.generator, &solo.class, false);
            let target = solo.class.clone();
            let mut probes = 0usize;
            let min = minimize_case(case, cfg.min_budget, &mut |c: &Case| {
                probes += 1;
                let s = solo_eval(cfg, sh, c);
                if sh.failed() {
                    return false;
                }
                // A reduction is accepted only when it shows the same class of difference and php prints no
                // error the original php output did not (a lost declaration, a wrong argument count...): that
                // would be another difference, not the one being minimised.
                !introduces_error(&solo.php_out, &s.php_out) && std::mem::discriminant(&s.class) == std::mem::discriminant(&target)
            });
            let final_solo = solo_eval(cfg, sh, &min);
            let (use_case, use_solo) =
                if std::mem::discriminant(&final_solo.class) == std::mem::discriminant(&target) { (&min, final_solo) } else { (case, solo.clone()) };
            let prog = render(std::slice::from_ref(use_case));
            let kind = use_solo.class.kind();
            let extra = format!(
                "minimised with {probes} probes: {} -> {} statements, {} -> {} declarations\ndifferent alone: yes\n",
                case.stmts.len(),
                use_case.stmts.len(),
                case.decls.len(),
                use_case.decls.len()
            );
            save(cfg, sh, &Finding { kind, case: use_case, program: &prog, solo: &use_solo, extra: &extra, scope: Scope::Solo });
        }
        Class::Timeout | Class::CompilerTimeout(_) => {
            record(sh, &case.generator, &solo.class, false);
            let prog = render(std::slice::from_ref(case));
            let extra = "different alone: yes (not minimised: timeouts are slow to probe)\n";
            save(cfg, sh, &Finding { kind: solo.class.kind(), case, program: &prog, solo: &solo, extra, scope: Scope::Solo });
        }
        other => {
            // Refused or php-invalid alone but judged in the batch: the suspect cannot be confirmed, so it is
            // saved as BATCH-ONLY with the reason instead of being dropped.
            record(sh, &case.generator, suspected, true);
            let reason = match other {
                Class::Refused(m) => format!("alone the compiler refuses it: {m}"),
                Class::PhpInvalid(m) => format!("alone php rejects it (generator bug or cross-case php state): {m}"),
                _ => format!("alone it is {}", other.kind()),
            };
            let extra = format!("BATCH-ONLY: differs ({suspected:?}) inside the batch and cannot be confirmed: {reason}.\nphp.out and elephc.out hold the alone run, then the batch run.\n");
            let both = Solo { class: other.clone(), php_out: joined(&solo.php_out, &evidence.php_out), el_out: joined(&solo.el_out, &evidence.el_out) };
            save(cfg, sh, &Finding { kind: "BATCH-ONLY", case, program: batch_program, solo: &both, extra: &extra, scope: Scope::Batch });
        }
    }
}
