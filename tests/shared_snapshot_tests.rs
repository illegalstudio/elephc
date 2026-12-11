//! Purpose:
//! Keeps the generated files under `shared/zend/` equal to what the elephc-zend crate generates
//! from its sources: the extension ABI header and the value-layout facts the compiler embeds.
//!
//! Called from:
//! - `cargo test --test integration shared_snapshot_tests::`.
//!
//! Key details:
//! - The compiler embeds the committed copies so its published crate builds without the
//!   elephc-zend sources. After an ABI change, rerun with `ELEPHC_UPDATE_SNAPSHOTS=1` to
//!   rewrite them, then commit the result.

use std::path::{Path, PathBuf};

/// The checkout's `shared/zend/` directory.
fn shared_zend() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("shared/zend")
}

/// Compares `file` with `generated`, rewriting it instead when `ELEPHC_UPDATE_SNAPSHOTS` is set.
fn check_snapshot(file: &str, generated: &str) {
    let path = shared_zend().join(file);
    if std::env::var_os("ELEPHC_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, generated).unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    assert!(
        committed == generated,
        "{} is stale: elephc-zend now generates something else. Rerun this test with \
         ELEPHC_UPDATE_SNAPSHOTS=1 and commit the result.",
        path.display()
    );
}

/// The committed ABI header is the one elephc-zend's build script generates.
#[test]
fn the_extension_abi_header_matches_elephc_zend() {
    check_snapshot("elephc_zend_abi.h", elephc_zend::ABI_HEADER);
}

/// The committed value-layout facts are the ones elephc-zend computes from its own types.
#[test]
fn the_value_layout_facts_match_elephc_zend() {
    let facts = elephc_zend::abi::values::value_layout_facts();
    check_snapshot("value_layout_facts.in", &format!("{facts:?}\n"));
}
