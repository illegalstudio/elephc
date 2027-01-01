//! Purpose:
//! A lazily generated runtime assembly with a build-identity cache key, so a fixture that finds
//! its runtime object on disk never regenerates the 2.8 MB assembly text.
//!
//! Called from:
//! - `compiler.rs` (the in-process compile returns one instead of a `String`).
//! - `runner.rs::runtime_obj_for_asm`, which resolves it to an assembled object.
//!
//! Key details:
//! - Hashing the generated assembly to find its object meant generating it on every test: 22-30 ms
//!   of CPU per fixture to look up a file that was already on disk. The emitted runtime is a pure
//!   function of `(heap size, target, runtime features)` per the compiler's own cache design
//!   (`src/runtime_cache/identity.rs`), so the identity below names the request instead of the
//!   output, and a small alias file maps it to the content-named object.
//! - The identity also carries what the compiler itself keys on (`ELEPHC_RUNTIME_BUILD_ID`, a hash
//!   of `src/`) plus the size and mtime of the running test executable. The build id does not see
//!   edits under `crates/`, which the runtime emitters also read; the executable is relinked
//!   whenever any crate changes, so a stale alias can never name another build's runtime.
//! - Paths that hand a runtime string produced elsewhere (a `String` or `&str`, the instrumented
//!   and custom runtimes) have no identity and keep the content hash: dereferencing a
//!   `RuntimeAsm` or passing a plain string is always sound, only the lookup shortcut is absent.
//!   `ELEPHC_TEST_RUNTIME_KEY=content` forces the content hash everywhere.

use std::ops::Deref;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use super::fixture_phase_timing;
use super::target;

thread_local! {
    /// How many runtime assemblies this thread generated; per thread so parallel tests of the
    /// same process cannot disturb a counter test.
    static GENERATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Returns how many runtime assemblies the calling thread has generated through [`RuntimeAsm`].
pub(crate) fn runtime_asm_generations() -> u64 {
    GENERATIONS.with(std::cell::Cell::get)
}

/// One runtime request, generated on first dereference.
pub(crate) struct RuntimeAsm {
    heap_size: usize,
    features: elephc::codegen::RuntimeFeatures,
    null_repr: elephc::codegen::NullRepr,
    php_version: elephc::php_version::PhpVersion,
    /// The `--ini` overrides of the compile that asked, captured at construction because the
    /// runtime reads `memory_limit` from them.
    ini: Vec<(String, String)>,
    asm: OnceLock<String>,
}

impl RuntimeAsm {
    /// Records a runtime request without generating it.
    pub(crate) fn new(
        heap_size: usize,
        features: elephc::codegen::RuntimeFeatures,
        null_repr: elephc::codegen::NullRepr,
        php_version: elephc::php_version::PhpVersion,
    ) -> Self {
        Self {
            heap_size,
            features,
            null_repr,
            php_version,
            ini: elephc::codegen_support::ini_overrides(),
            asm: OnceLock::new(),
        }
    }

    /// Returns whether the assembly text has been generated yet.
    pub(crate) fn is_generated(&self) -> bool {
        self.asm.get().is_some()
    }

    /// Hashes the build identity, target, heap, features and the globals the runtime reads.
    ///
    /// This is the identity itself, independent of `ELEPHC_TEST_RUNTIME_KEY`; the switch is
    /// applied by [`RuntimeSource::identity`].
    fn build_identity(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(env!("ELEPHC_RUNTIME_BUILD_ID").as_bytes());
        hasher.update(b"|");
        hasher.update(executable_stamp().as_bytes());
        hasher.update(
            format!(
                "|{}|{}|{}|{}|{:?}|{:?}|{:?}",
                super::asm_mode_tag(),
                target().as_str(),
                self.heap_size,
                self.features.cache_key_bits(),
                self.null_repr,
                self.php_version,
                self.ini,
            )
            .as_bytes(),
        );
        hex_prefix(&hasher.finalize())
    }
}

impl Deref for RuntimeAsm {
    type Target = str;

    /// Generates the assembly on first use so `contains`-style assertions keep working.
    fn deref(&self) -> &str {
        self.asm.get_or_init(|| {
            let _phase = fixture_phase_timing("runtime-asm");
            GENERATIONS.with(|count| count.set(count.get() + 1));
            // The compile that asked may have been followed by another one on this thread
            // (the `without_ir_opt` pairs do that); the runtime reads these thread-locals, so
            // restore the values the request was keyed with for the duration of the call.
            let current_ini = elephc::codegen_support::ini_overrides();
            elephc::codegen::set_ini_overrides(self.ini.clone());
            elephc::codegen::set_null_repr(self.null_repr);
            elephc::codegen::set_compile_profile(self.php_version, false);
            let asm = elephc::codegen::generate_runtime_with_features(
                self.heap_size,
                target(),
                self.features,
            );
            elephc::codegen::set_ini_overrides(current_ini);
            asm
        })
    }
}

impl std::fmt::Display for RuntimeAsm {
    /// Prints the runtime assembly text, generating it first when no assertion read it yet,
    /// so failure messages that embed the runtime keep showing it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
}

/// Anything the harness can turn into a runtime object.
pub(crate) trait RuntimeSource {
    /// Returns the request identity, or `None` when only the content hash is trustworthy.
    fn identity(&self) -> Option<String>;
    /// Returns the assembly text, generating it when it is lazy.
    fn asm(&self) -> &str;
}

impl RuntimeSource for str {
    /// Plain text has no request identity: its content is the identity.
    fn identity(&self) -> Option<String> {
        None
    }

    /// Returns the text itself.
    fn asm(&self) -> &str {
        self
    }
}

impl RuntimeSource for String {
    /// Plain text has no request identity: its content is the identity.
    fn identity(&self) -> Option<String> {
        None
    }

    /// Returns the text itself.
    fn asm(&self) -> &str {
        self
    }
}

impl RuntimeSource for RuntimeAsm {
    /// Names the request by its build identity, or by nothing under
    /// `ELEPHC_TEST_RUNTIME_KEY=content`, which sends every request to the content hash.
    fn identity(&self) -> Option<String> {
        if std::env::var("ELEPHC_TEST_RUNTIME_KEY").is_ok_and(|mode| mode == "content") {
            return None;
        }
        Some(self.build_identity())
    }

    /// Generates (once) and returns the assembly.
    fn asm(&self) -> &str {
        self
    }
}

/// Returns the size and modification time of the running test executable.
///
/// Any relink of the test binary changes it, which covers edits under `crates/` that the compiler's
/// source-derived build id does not see.
fn executable_stamp() -> &'static str {
    static STAMP: OnceLock<String> = OnceLock::new();
    STAMP.get_or_init(|| {
        let Ok(path) = std::env::current_exe() else { return "unknown-exe".to_string() };
        match std::fs::metadata(&path) {
            Ok(meta) => {
                let nanos = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |elapsed| elapsed.as_nanos());
                format!("{}:{}:{nanos}", path.display(), meta.len())
            }
            Err(_) => "unknown-exe".to_string(),
        }
    })
}

/// Formats the first eight bytes of a digest as 16 lowercase hex digits.
fn hex_prefix(digest: &[u8]) -> String {
    digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::super::{forget_identity_memo_for_tests, runtime_obj_for_asm};
    use super::*;

    /// The feature set every shared fixture runtime uses.
    fn base_features() -> elephc::codegen::RuntimeFeatures {
        elephc::codegen::RuntimeFeatures {
            handler_state: true,
            object_clone: true,
            ..elephc::codegen::RuntimeFeatures::none()
        }
    }

    /// Builds the request the shared fixture runtime uses, with a chosen heap size.
    fn request(heap_size: usize) -> RuntimeAsm {
        RuntimeAsm::new(
            heap_size,
            base_features(),
            elephc::codegen::NullRepr::Tagged,
            elephc::php_version::PhpVersion::Php85,
        )
    }

    /// Equal requests share an identity; any input the runtime depends on separates them.
    /// Reads the identity itself, so the result does not depend on `ELEPHC_TEST_RUNTIME_KEY`.
    #[test]
    fn identity_separates_every_runtime_input() {
        let base = request(8_388_608).build_identity();
        assert_eq!(base, request(8_388_608).build_identity());
        assert_ne!(base, request(16_777_216).build_identity());
        let sentinel = RuntimeAsm::new(
            8_388_608,
            base_features(),
            elephc::codegen::NullRepr::Sentinel,
            elephc::php_version::PhpVersion::Php85,
        );
        assert_ne!(base, sentinel.build_identity());
        let older_php = RuntimeAsm::new(
            8_388_608,
            base_features(),
            elephc::codegen::NullRepr::Tagged,
            elephc::php_version::PhpVersion::Php84,
        );
        assert_ne!(base, older_php.build_identity());
        let more_features = RuntimeAsm::new(
            8_388_608,
            elephc::codegen::RuntimeFeatures { fiber: true, ..base_features() },
            elephc::codegen::NullRepr::Tagged,
            elephc::php_version::PhpVersion::Php85,
        );
        assert_ne!(base, more_features.build_identity());
    }

    /// The alias file and the object it names both carry the assembler-mode tag, so an alias
    /// written under `system` or `both` can never resolve to the default mode's object.
    #[test]
    fn alias_and_object_names_carry_the_assembler_mode() {
        let obj = runtime_obj_for_asm(&request(8_388_608));
        let tag = super::super::asm_mode_tag();
        let name = obj.file_name().and_then(|n| n.to_str()).expect("object name");
        assert!(name.ends_with(&format!("{tag}.o")), "{name} lacks mode tag {tag:?}");
        let alias = super::super::runtime_alias_path(&request(8_388_608).build_identity());
        let alias_name = alias.file_name().and_then(|n| n.to_str()).expect("alias name");
        assert!(alias_name.ends_with(tag), "{alias_name} lacks mode tag {tag:?}");
    }

    /// Plain strings carry no identity, so they always take the content-hash path.
    #[test]
    fn plain_runtime_text_has_no_identity() {
        assert_eq!("runtime".identity(), None);
        assert_eq!(String::from("runtime").identity(), None);
    }

    /// A request already published on disk resolves through its alias without generating the
    /// assembly, which is what a fresh process (one per nextest test) relies on.
    /// Skipped under `ELEPHC_TEST_RUNTIME_KEY=content`, where no request has an alias.
    #[test]
    fn alias_hit_does_not_generate_the_runtime_assembly() {
        let first = request(8_388_608);
        if first.identity().is_none() {
            // `ELEPHC_TEST_RUNTIME_KEY=content` bypasses aliases: there is no alias hit to observe.
            return;
        }
        let first_obj = runtime_obj_for_asm(&first);
        let generated_before = runtime_asm_generations();
        forget_identity_memo_for_tests();
        let second = request(8_388_608);
        let second_obj = runtime_obj_for_asm(&second);
        assert_eq!(first_obj, second_obj);
        assert_eq!(
            runtime_asm_generations(),
            generated_before,
            "a published runtime must not be regenerated"
        );
        assert!(!second.is_generated());
    }
}
