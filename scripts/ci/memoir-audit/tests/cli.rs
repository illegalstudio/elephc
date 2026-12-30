//! Purpose: exercise the command boundary including failed archive inspections.
//! Called from: the standalone audit test job.
//! Key details: archives containing only a marker have no registry, so both should have findings.

use std::{fs, process::Command};

/// Archive-only mode must reject a missing archive argument.
#[test]
fn require_archive() {
    let output = Command::new(env!("CARGO_BIN_EXE_memoir-audit"))
        .arg("--archive-only")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires --magician-archive"));
}

/// Check both archives even after the first failure, without consulting the checkout.
#[test]
fn report_both_archives() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("marker"), "no runtime").unwrap();
    for variant in ["plain.a", "curl.a"] {
        assert!(Command::new("ar")
            .current_dir(dir.path())
            .args(["rc", variant, "marker"])
            .status()
            .unwrap()
            .success());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_memoir-audit"))
        .current_dir(dir.path())
        .args([
            "--root",
            "absent",
            "--archive-only",
            "--magician-archive",
            "plain.a",
            "--magician-archive",
            "curl.a",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    for variant in ["plain.a", "curl.a"] {
        assert!(
            stderr.contains(&format!("{variant}: [archive-runtime]")),
            "{stderr}"
        );
    }
}

/// Passing an archive alone must still require a usable checkout.
#[test]
fn combined_mode_checks_root() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_memoir-audit"))
        .current_dir(dir.path())
        .args(["--root", ".", "--magician-archive", "missing.a"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("metadata"));
}
