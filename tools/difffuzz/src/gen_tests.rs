//! Purpose:
//! Tests of the generators: determinism, seed sensitivity and php validity of what they produce.
//!
//! Called from:
//! - `main.rs` under `cfg(test)`.
//!
//! Key details:
//! - Real php is required (see `testkit::require_php`); nothing here needs the compiler.

use crate::gen::{generate_case, GENERATORS};
use crate::program;
use crate::runner::{run_php, Tools};
use crate::testkit::{require_php, TempDir};
use std::process::Command;
use std::time::Duration;

/// The same seed and case must always generate the same program.
#[test]
fn generation_is_deterministic() {
    for g in GENERATORS {
        let a = program::render(&[generate_case(5, 3, g.name)]);
        let b = program::render(&[generate_case(5, 3, g.name)]);
        assert_eq!(a, b, "generator {} is not deterministic", g.name);
    }
}

/// Different seeds must give different programs for every generator.
#[test]
fn seeds_differ() {
    for g in GENERATORS {
        let a = program::render(&[generate_case(1, 0, g.name)]);
        let b = program::render(&[generate_case(2, 0, g.name)]);
        assert_ne!(a, b, "generator {} ignores the seed", g.name);
    }
}

/// Every generator must produce programs that lint and run under php without warnings.
#[test]
fn generators_are_php_valid() {
    require_php();
    let dir = TempDir::new("generators");
    let tools = Tools { elephc: "elephc".into(), php: "php".into(), timeout: Duration::from_secs(30), compile_timeout: Duration::from_secs(30) };
    for g in GENERATORS {
        for seed in 1..=4u64 {
            let cases: Vec<_> = (0..5).map(|i| generate_case(seed, i, g.name)).collect();
            let f = dir.0.join(format!("{}-{seed}.php", g.name));
            std::fs::write(&f, program::render(&cases)).unwrap();
            let lint = Command::new("php").args(["-n", "-l"]).arg(&f).output().unwrap();
            assert!(lint.status.success(), "php -l failed for {} seed {seed}: {}", g.name, String::from_utf8_lossy(&lint.stdout));
            for args in [&[][..], &["x", "y"][..]] {
                let r = run_php(&tools, &f, args, &dir.0);
                assert!(
                    r.code == Some(0) && r.stderr.is_empty(),
                    "php rejected {} seed {seed}: code {:?} stderr {}",
                    g.name,
                    r.code,
                    String::from_utf8_lossy(&r.stderr)
                );
                assert_eq!(program::parse_lines(&r.stdout).len(), 5);
            }
        }
    }
}
