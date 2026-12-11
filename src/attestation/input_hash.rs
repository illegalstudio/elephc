//! Purpose:
//! Reads source and config inputs through one loader and records their exact
//! read-time SHA-256, so a build record cannot describe bytes that were never
//! compiled.
//!
//! Called from:
//! - `crate::pipeline` (entry), `crate::resolver` (includes),
//!   `crate::autoload` (autoloaded/classmap files), and the project/config
//!   readers (`project_ini`, `php_profile`, `autoload`).
//!
//! Key details:
//! - Collection is active only for `build --emit-record`; normal builds are a
//!   pure passthrough and pay no hashing cost.
//! - A canonical path read twice with different bytes is a hard conflict.
//! - `verify_unchanged` re-reads every input at record emission; divergence
//!   fails the record build instead of publishing stale hashes.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use sha2::{Digest, Sha256, Sha384};

/// One input file as it was read, with its canonical absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Input {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) sha384: String,
    pub(crate) size: u64,
}

/// The complete read-time snapshot for one compilation.
#[derive(Debug, Clone, Default)]
pub(crate) struct Snapshot {
    pub(crate) sources: BTreeMap<String, Input>,
    pub(crate) config: BTreeMap<String, Input>,
}

#[derive(Default)]
struct Collector {
    sources: BTreeMap<String, Input>,
    config: BTreeMap<String, Input>,
    issues: Vec<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Source,
    Config,
}

thread_local! {
    static ACTIVE: RefCell<Option<Collector>> = const { RefCell::new(None) };
}

/// Starts a fresh collector for the current thread.
pub(crate) fn begin() {
    ACTIVE.with(|slot| *slot.borrow_mut() = Some(Collector::default()));
}

/// Starts a collector only when one is not already active.
pub(crate) fn ensure_started() {
    if ACTIVE.with(|slot| slot.borrow().is_none()) {
        begin();
    }
}

/// Drops any active collector, used by tests.
#[cfg(test)]
pub(crate) fn reset() {
    ACTIVE.with(|slot| *slot.borrow_mut() = None);
}

/// Reads a PHP/LFC source and records its exact bytes when collection is active.
pub(crate) fn read_source_to_string(path: &Path) -> io::Result<String> {
    let text = fs::read_to_string(path)?;
    record(Kind::Source, path, text.as_bytes());
    Ok(text)
}

/// Reads a non-PHP build input and records its exact bytes when collection is active.
pub(crate) fn read_config_to_string(path: &Path) -> io::Result<String> {
    let text = fs::read_to_string(path)?;
    record(Kind::Config, path, text.as_bytes());
    Ok(text)
}

/// Records one read without reading the file again.
fn record(kind: Kind, path: &Path, bytes: &[u8]) {
    ACTIVE.with(|slot| {
        let mut borrowed = slot.borrow_mut();
        let Some(collector) = borrowed.as_mut() else {
            return;
        };
        let canonical = match fs::canonicalize(path) {
            Ok(path) => path,
            Err(error) => {
                collector.issues.push(format!(
                    "cannot canonicalize input '{}': {error}",
                    path.display()
                ));
                return;
            }
        };
        let Some(path_text) = canonical.to_str().map(str::to_owned) else {
            collector.issues.push(format!(
                "input '{}' has a non-UTF-8 path; refusing to emit a build record",
                canonical.display()
            ));
            return;
        };
        let input = Input {
            path: path_text.clone(),
            sha256: sha256_hex(bytes),
            sha384: sha384_hex(bytes),
            size: bytes.len() as u64,
        };
        let map = match kind {
            Kind::Source => &mut collector.sources,
            Kind::Config => &mut collector.config,
        };
        if let Some(previous) = map.get(&path_text) {
            if previous.sha256 != input.sha256
                || previous.sha384 != input.sha384
                || previous.size != input.size
            {
                collector.issues.push(format!(
                    "input '{}' was read with different bytes during the build",
                    path_text
                ));
            }
        } else {
            map.insert(path_text, input);
        }
    });
}

/// Finishes collection and returns the sorted snapshot, or every conflict.
pub(crate) fn finish() -> Result<Snapshot, String> {
    ACTIVE.with(|slot| {
        let Some(collector) = slot.borrow_mut().take() else {
            return Ok(Snapshot::default());
        };
        if !collector.issues.is_empty() {
            return Err(collector.issues.join("\n"));
        }
        Ok(Snapshot {
            sources: collector.sources,
            config: collector.config,
        })
    })
}

/// Re-reads every input and fails if any byte or size changed since read time.
pub(crate) fn verify_unchanged(snapshot: &Snapshot) -> Result<(), String> {
    let mut errors = Vec::new();
    for input in snapshot.sources.values().chain(snapshot.config.values()) {
        match fs::read(&input.path) {
            Ok(bytes) => {
                let hash256 = sha256_hex(&bytes);
                let hash384 = sha384_hex(&bytes);
                if hash256 != input.sha256
                    || hash384 != input.sha384
                    || bytes.len() as u64 != input.size
                {
                    errors.push(format!(
                        "input '{}' changed after it was read (expected {} bytes / {} / {}, found {} bytes / {} / {})",
                        input.path,
                        input.size,
                        input.sha256,
                        input.sha384,
                        bytes.len(),
                        hash256,
                        hash384
                    ));
                }
            }
            Err(error) => errors.push(format!(
                "input '{}' cannot be re-read at record emission: {error}",
                input.path
            )),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// Hashes bytes as lowercase hexadecimal SHA-256.
fn sha256_hex(bytes: &[u8]) -> String {
    hex_digest(Sha256::digest(bytes).as_slice())
}

/// Hashes bytes as lowercase hexadecimal SHA-384.
fn sha384_hex(bytes: &[u8]) -> String {
    hex_digest(Sha384::digest(bytes).as_slice())
}

/// Formats one digest as lowercase hexadecimal.
fn hex_digest(digest: &[u8]) -> String {
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins read-time recording, conflict detection, and emission re-hashing.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Every test owns its thread-local collector and scratch directory.

    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_input_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Verifies source reads are recorded with exact bytes and size.
    #[test]
    fn source_reads_are_recorded() {
        reset();
        begin();
        let dir = scratch("source");
        let file = dir.join("app.php");
        fs::write(&file, "<?php echo 1;").expect("write source");
        let text = read_source_to_string(&file).expect("read source");
        assert_eq!(text, "<?php echo 1;");
        let snapshot = finish().expect("finish");
        let input = snapshot
            .sources
            .get(&fs::canonicalize(&file).expect("canonical").to_string_lossy().into_owned())
            .expect("source recorded");
        assert_eq!(input.size, 13);
        assert_eq!(input.sha256, sha256_hex(b"<?php echo 1;"));
        assert_eq!(input.sha384, sha384_hex(b"<?php echo 1;"));
        assert!(snapshot.config.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies config reads land in their own map.
    #[test]
    fn config_reads_are_recorded_separately() {
        reset();
        begin();
        let dir = scratch("config");
        let file = dir.join("composer.json");
        fs::write(&file, "{}").expect("write config");
        read_config_to_string(&file).expect("read config");
        let snapshot = finish().expect("finish");
        assert!(snapshot.sources.is_empty());
        assert_eq!(snapshot.config.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies an inactive loader is a passthrough and records nothing.
    #[test]
    fn inactive_loader_is_a_passthrough() {
        reset();
        let dir = scratch("inactive");
        let file = dir.join("app.php");
        fs::write(&file, "<?php echo 1;").expect("write source");
        assert_eq!(read_source_to_string(&file).expect("read"), "<?php echo 1;");
        assert!(finish().expect("finish").sources.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a second read with different bytes is a hard conflict.
    #[test]
    fn second_read_with_different_bytes_conflicts() {
        reset();
        begin();
        let dir = scratch("conflict");
        let file = dir.join("app.php");
        fs::write(&file, "<?php echo 1;").expect("write first");
        read_source_to_string(&file).expect("first read");
        fs::write(&file, "<?php echo 2;").expect("write second");
        read_source_to_string(&file).expect("second read");
        let error = finish().expect_err("conflict must fail");
        assert!(error.contains("different bytes"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies emission re-hashing detects a post-read modification.
    #[test]
    fn emission_rehash_detects_modification() {
        reset();
        begin();
        let dir = scratch("changed");
        let file = dir.join("app.php");
        fs::write(&file, "<?php echo 1;").expect("write source");
        read_source_to_string(&file).expect("read");
        let snapshot = finish().expect("finish");
        fs::write(&file, "<?php echo 2;").expect("modify source");
        let error = verify_unchanged(&snapshot).expect_err("modification must fail");
        assert!(error.contains("changed after it was read"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies an unchanged snapshot re-hashes cleanly.
    #[test]
    fn emission_rehash_accepts_unchanged_inputs() {
        reset();
        begin();
        let dir = scratch("unchanged");
        let file = dir.join("app.php");
        fs::write(&file, "<?php echo 1;").expect("write source");
        read_source_to_string(&file).expect("read");
        let snapshot = finish().expect("finish");
        verify_unchanged(&snapshot).expect("unchanged snapshot");
        let _ = fs::remove_dir_all(&dir);
    }
}
