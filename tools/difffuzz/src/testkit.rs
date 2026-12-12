//! Purpose:
//! Test support: fake `php` and `elephc` shell scripts in a per-test temporary directory, and helpers that run
//! the engine against them, so the verdict logic can be tested without the real compiler.
//!
//! Called from:
//! - the `#[cfg(test)]` modules of the engine tests.
//!
//! Key details:
//! - The fake compiler imitates the real command line: `elephc build --check FILE` and `elephc build FILE`, the
//!   latter writing an executable next to the source with the extension removed. The check hook still sees the
//!   legacy `check FILE` argument shape (`$2` is the file), so the tests keep one convention. The produced
//!   "binary" runs the real php on the source, with optional shell text before and after, so a test shapes its
//!   output exactly.
//! - The real php is required: `require_php` panics when it is missing instead of skipping the test.
//! - The directory is removed when the `Fake` is dropped, also when the test fails.

use crate::engine::{Config, Counts, Shared};
use crate::gen::Case;
use crate::runner::Tools;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Counter making every fake directory unique inside the test process.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// Counter making every pending script name unique inside the test process.
static NEXT_SCRIPT: AtomicU64 = AtomicU64::new(0);

/// Returns the path of the real php, panicking when there is none: the tests need it, a skip would hide a gap.
pub fn require_php() -> String {
    let out = Command::new("sh").args(["-c", "command -v php"]).output().expect("run sh");
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(out.status.success() && !path.is_empty(), "these tests need a real php on PATH (php 8.5 in CI)");
    path
}

/// Shell text of the fake tools, filled in by each test.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    /// Runs before the real php inside the fake php; `"$@"` holds its arguments.
    pub php_hook: String,
    /// Runs when the fake compiler is called with `build --check`; `$2` holds the file. Default accepts everything.
    pub check: String,
    /// Runs when the fake compiler is called with `build`, before the binary is written (may `exit`).
    pub build: String,
    /// Runs at the start of the produced binary, before the php run (`"$@"` are its arguments).
    pub bin_pre: String,
    /// Runs after the php run inside the produced binary; `$rc` is the php exit status.
    pub bin_post: String,
    /// Overrides the whole produced binary when set (the text is written as is).
    pub bin_all: String,
}

/// A unique temporary directory, removed on drop (also when the test fails).
pub struct TempDir(pub PathBuf);

impl TempDir {
    /// Creates `difffuzz-tmp-<pid>-<tag>-<n>` under the system temporary directory.
    pub fn new(tag: &str) -> TempDir {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("difffuzz-tmp-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    /// Removes the directory, ignoring errors.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A temporary directory holding fake tools, removed on drop.
pub struct Fake {
    /// Root of the directory.
    pub dir: PathBuf,
    /// Path of the real php.
    real_php: String,
}

impl Fake {
    /// Creates the directory with well-behaved fake tools (the binary is the real php run on the source).
    pub fn new(tag: &str) -> Fake {
        let real_php = require_php();
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("difffuzz-fake-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("out")).expect("create fake dir");
        let f = Fake { dir, real_php };
        f.install(&Spec::default());
        f
    }

    /// Rewrites the fake `php` and `elephc` scripts from `spec`.
    pub fn install(&self, spec: &Spec) {
        let php = format!("#!/bin/bash\n{}\nexec {} \"$@\"\n", spec.php_hook, self.real_php);
        let bin_body = if spec.bin_all.is_empty() {
            format!(
                "#!/bin/bash\n{}\n{} -n -d display_errors=stderr -d error_reporting=-1 \"$0.php\" \"$@\"\nrc=$?\n{}\nexit $rc\n",
                spec.bin_pre, self.real_php, spec.bin_post
            )
        } else {
            spec.bin_all.clone()
        };
        let check = if spec.check.is_empty() { "exit 0" } else { spec.check.as_str() };
        let el = format!(
            "#!/bin/bash\nif [ \"$1\" = build ] && [ \"$2\" = --check ]; then\nset -- check \"$3\"\nfi\nif [ \"$1\" = check ]; then\n{check}\nexit 0\nfi\nif [ \"$1\" != build ]; then exit 64; fi\nf=\"$2\"\nb=\"${{f%.php}}\"\n{}\ncat > \"$b\" <<'ELEPHC_FAKE_BINARY'\n{bin_body}ELEPHC_FAKE_BINARY\nchmod +x \"$b\"\n",
            spec.build
        );
        self.write_exec("php", &php);
        self.write_exec("elephc", &el);
    }

    /// Writes an executable script into the directory from a short-lived `sh` helper.
    ///
    /// The test process must never hold a writable descriptor to a script path: a concurrent `fork`
    /// in another test thread copies it into its child, and the child's `execve` of that path fails
    /// with `ETXTBSY` until the copy closes. Renaming a locally written temporary file is not enough,
    /// because the inherited descriptor now names the inode reachable at the script path. Keeping the
    /// write in a helper process leaves only a pipe in the test process; the helper stages a hidden
    /// temporary file and renames it into place, so the path is always a complete script.
    fn write_exec(&self, name: &str, text: &str) {
        let p = self.dir.join(name);
        let n = NEXT_SCRIPT.fetch_add(1, Ordering::SeqCst);
        let tmp = self.dir.join(format!(".{name}.{n}.tmp"));
        let mut child = Command::new("sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\" && mv \"$1\" \"$2\"", "sh"])
            .arg(&tmp)
            .arg(&p)
            .stdin(Stdio::piped())
            .spawn()
            .expect("start fake script writer");
        child
            .stdin
            .take()
            .expect("piped fake script writer stdin")
            .write_all(text.as_bytes())
            .expect("write fake script");
        let status = child.wait().expect("wait for fake script writer");
        assert!(status.success(), "install fake script {}: {status}", p.display());
    }

    /// Configuration running the engine against the fake tools: confirmation with a small minimisation budget,
    /// keep going, generous timeouts (a test lowers the one it exercises).
    pub fn config(&self) -> Config {
        Config {
            seed: 1,
            gens: vec!["t".to_string()],
            tools: Tools {
                elephc: self.dir.join("elephc"),
                php: self.dir.join("php"),
                timeout: Duration::from_secs(20),
                compile_timeout: Duration::from_secs(20),
            },
            out: self.dir.join("out"),
            min_budget: 4,
            keep_going: true,
            gen_arg: None,
            baseline: None,
        }
    }
}

impl Drop for Fake {
    /// Removes the directory, ignoring errors.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Fresh shared state for a test run.
pub fn shared() -> Shared {
    Shared::new()
}

/// Builds the test case `index` whose body is `stmts` (each statement on its own line).
pub fn case(index: u64, stmts: &[&str]) -> Case {
    let mut c = Case { index, generator: "t".into(), decls: vec![], stmts: stmts.iter().map(|s| s.to_string()).collect(), dropped: 0, hash: 0 };
    c.hash = crate::baseline::fnv1a(&crate::program::render(std::slice::from_ref(&c)));
    c
}

/// The saved findings of a run as `(directory, kind)`, read from the statistics.
pub fn saved(sh: &Shared) -> Vec<(PathBuf, String)> {
    let st = sh.stats();
    st.saved
        .iter()
        .map(|s| {
            let (dir, rest) = s.split_once(" [").expect("saved entry has a kind");
            (PathBuf::from(dir), rest.split(']').next().unwrap_or("").to_string())
        })
        .collect()
}

/// Sums the counters of every generator.
pub fn totals(sh: &Shared) -> Counts {
    let st = sh.stats();
    let mut t = Counts::default();
    for c in st.by_gen.values() {
        t.identical += c.identical;
        t.mismatch += c.mismatch;
        t.batch_only += c.batch_only;
        t.crash += c.crash;
        t.timeout += c.timeout;
        t.stderr += c.stderr;
        t.unconfirmed += c.unconfirmed;
        t.compiler_crash += c.compiler_crash;
        t.compiler_timeout += c.compiler_timeout;
        t.refused += c.refused;
        t.php_invalid += c.php_invalid;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Installs scripts from eight threads while every thread starts its fake `php` right away.
    ///
    /// A process that writes a script itself leaves a writable descriptor that another thread's
    /// `fork` copies into its child; the child's `execve` then fails with `ETXTBSY`. Writing through
    /// a child process keeps that descriptor out of the test process, so no start may fail. Linux
    /// enforces this race; the suite's stress keeps eight threads and 200 rounds so CI runners with
    /// few cores still hit it when the harness regresses.
    #[cfg(target_os = "linux")]
    #[test]
    fn concurrent_installs_never_make_exec_fail_with_etxtbsy() {
        std::thread::scope(|scope| {
            for t in 0..8 {
                scope.spawn(move || {
                    let dir = TempDir::new(&format!("kit-exec-{t}"));
                    let fake = Fake { dir: dir.0.clone(), real_php: "/bin/true".into() };
                    fake.install(&Spec::default());
                    for round in 0..200 {
                        fake.install(&Spec::default());
                        let out = Command::new(fake.dir.join("php")).output().unwrap_or_else(|e| {
                            panic!("fake php start failed on thread {t} round {round}: {e}")
                        });
                        assert!(out.status.success(), "fake php failed on thread {t} round {round}: {out:?}");
                    }
                });
            }
        });
    }
}
