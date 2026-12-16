//! Purpose:
//! Writes findings to disk: one directory per finding (`case.php`, `php.out`, `elephc.out`, `note.txt`) and one
//! file per php-invalid case, and reports what could not be written.
//!
//! Called from:
//! - `findings.rs` and `engine.rs`.
//!
//! Key details:
//! - A finding directory is named after its class, seed and case and is created exclusively: when the name
//!   exists (an earlier run, another `--gen`) a numeric suffix is added, so a finding never overwrites another.
//! - Every write is checked. A failed save is reported on stderr and recorded in the statistics (the run then
//!   exits 3); no "FINDING" line is printed for something that was not written.

use crate::engine::{Config, Shared};
use crate::gen::Case;
use crate::program::render;
use crate::verdict::Solo;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// How many numeric suffixes are tried before a name is given up on.
const MAX_SUFFIX: u32 = 100;

/// What the saved `case.php` holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The case on its own (possibly minimised): the program that ran alone.
    Solo,
    /// The whole batch program that both sides ran when the difference showed.
    Batch,
}

/// Writes the note of a finding: what `case.php` is, how to reproduce it and how the original was generated.
fn note_text(cfg: &Config, kind: &str, case: &Case, scope: Scope, extra: &str) -> String {
    let gen_flag = cfg.gen_arg.as_ref().map(|g| format!(" --gen {g}")).unwrap_or_default();
    let held = match scope {
        Scope::Solo => "the program this case ran as alone (minimised when a minimisation is reported below); both sides ran exactly this text",
        Scope::Batch => "the whole batch program that both php and the compiled binary ran when the difference showed; it holds more cases than this one",
    };
    let dropped = if case.dropped > 0 {
        format!("\n{} statement(s) of this case were dropped before it ran because elephc refused them, so --emit prints a program elephc may refuse", case.dropped)
    } else {
        String::new()
    };
    format!(
        "kind: {kind}\nseed: {}\ncase: {}\ngenerator: {}\ncase.php: {held}\nreproduce what was saved: php case.php; php case.php x y; elephc build case.php && ./case; ./case x y\noriginal program as generated: difffuzz --seed {} --case {}{gen_flag} --emit (printed before the prescreen dropped refused statements, so it is not necessarily what case.php holds){dropped}\nvariants: argv=[] ($n=1) and argv=[x y] ($n=3)\n{extra}\n",
        cfg.seed, case.index, case.generator, cfg.seed, case.index
    )
}

/// Creates the directory `base`, or `base-2`, `base-3`... when the name is taken; never reuses an existing one.
fn create_exclusive_dir(out: &Path, base: &str) -> std::io::Result<PathBuf> {
    for n in 1..=MAX_SUFFIX {
        let name = if n == 1 { base.to_string() } else { format!("{base}-{n}") };
        let dir = out.join(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{base} and its {MAX_SUFFIX} numbered variants already exist")))
}

/// Creates the file `base.php`, or `base-2.php`... when taken, and writes `text` into it.
fn write_exclusive_php(out: &Path, base: &str, text: &str) -> std::io::Result<PathBuf> {
    for n in 1..=MAX_SUFFIX {
        let name = if n == 1 { format!("{base}.php") } else { format!("{base}-{n}.php") };
        let path = out.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{base}.php and its {MAX_SUFFIX} numbered variants already exist")))
}

/// Reports a save that failed: on stderr and in the statistics, which makes the run exit 3.
fn save_failed(sh: &Shared, what: &str, err: &std::io::Error) {
    let msg = format!("cannot save {what}: {err}");
    eprintln!("  SAVE FAILED {msg}");
    sh.stats().save_errors.push(msg);
}

/// Writes the four files of a finding into `dir`.
fn write_files(dir: &Path, program: &str, solo: &Solo, note: &str) -> std::io::Result<()> {
    std::fs::write(dir.join("case.php"), program)?;
    std::fs::write(dir.join("php.out"), &solo.php_out)?;
    std::fs::write(dir.join("elephc.out"), &solo.el_out)?;
    std::fs::write(dir.join("note.txt"), note)
}

/// Everything written for one finding.
pub struct Finding<'a> {
    /// Class name (`MISMATCH`, `BATCH-ONLY`, `UNCONFIRMED-CRASH`...).
    pub kind: &'a str,
    /// The case the finding is about.
    pub case: &'a Case,
    /// Text of `case.php`.
    pub program: &'a str,
    /// Outputs saved as `php.out` and `elephc.out`.
    pub solo: &'a Solo,
    /// Free text appended to the note.
    pub extra: &'a str,
    /// What `program` is.
    pub scope: Scope,
}

/// Writes a finding directory named `<kind>-<seed>-<case>` (suffixed when it exists) and records it.
pub fn save(cfg: &Config, sh: &Shared, f: &Finding) {
    let Finding { kind, case, program, solo, extra, scope } = *f;
    let base = format!("{}-{}-{}", kind.to_lowercase(), cfg.seed, case.index);
    let note = note_text(cfg, kind, case, scope, extra);
    let dir = match create_exclusive_dir(&cfg.out, &base) {
        Ok(d) => d,
        Err(e) => return save_failed(sh, &format!("{kind} case {}", case.index), &e),
    };
    if let Err(e) = write_files(&dir, program, solo, &note) {
        let _ = std::fs::remove_dir_all(&dir);
        return save_failed(sh, &format!("{kind} case {} into {}", case.index, dir.display()), &e);
    }
    eprintln!("  FINDING {kind} case {} ({}) -> {}", case.index, case.generator, dir.display());
    {
        let mut st = sh.stats();
        st.saved.push(format!("{} [{kind}] {}", dir.display(), case.generator));
        st.saved_for.entry(case.index).or_default().push(dir.display().to_string());
    }
    if !cfg.keep_going {
        sh.stop.store(true, Ordering::SeqCst);
    }
}

/// Writes a php-invalid case as `php-invalid-<seed>-<case>.php` (suffixed when it exists) and records it.
pub fn save_php_invalid(cfg: &Config, sh: &Shared, case: &Case, reason: &str) {
    let base = format!("php-invalid-{}-{}", cfg.seed, case.index);
    match write_exclusive_php(&cfg.out, &base, &render(std::slice::from_ref(case))) {
        Ok(path) => {
            eprintln!("  FINDING PHP-INVALID case {} ({}): {reason} -> {}", case.index, case.generator, path.display());
            let mut st = sh.stats();
            st.saved.push(format!("{} [PHP-INVALID] {}", path.display(), case.generator));
            st.saved_for.entry(case.index).or_default().push(path.display().to_string());
        }
        Err(e) => save_failed(sh, &format!("PHP-INVALID case {}", case.index), &e),
    }
}
