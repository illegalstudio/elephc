//! Repo-lint tests for `elephc_codegen_support::sentinels` (they scan this crate's `src/`).
#![allow(unused_imports, dead_code)]

use elephc_codegen_support::sentinels::*;


    use super::*;

    /// Locks the canonical null sentinel bit pattern shared by every producer and consumer.
    #[test]
    fn null_sentinel_constant_value() {
        assert_eq!(NULL_SENTINEL, 0x7fff_ffff_ffff_fffe_u64 as i64);
        assert_eq!(NULL_SENTINEL, i64::MAX - 1);
    }

    /// Locks the float reading of the null sentinel: it must be a quiet NaN (so no ordinary
    /// arithmetic result collides with it) and it must differ from PHP's `NAN` constant (so a
    /// genuinely stored `NAN` element is never mistaken for a missing key).
    #[test]
    fn null_sentinel_reads_as_a_distinct_quiet_nan() {
        let sentinel = f64::from_bits(NULL_SENTINEL as u64);
        assert!(sentinel.is_nan(), "float miss marker must be a NaN");
        // Quiet NaN: mantissa MSB set.
        assert_ne!(NULL_SENTINEL as u64 & (1 << 51), 0, "must be a quiet NaN");
        assert_ne!(
            NULL_SENTINEL as u64,
            f64::NAN.to_bits(),
            "must not collide with the canonical NAN a PHP program can store"
        );
    }

    /// Locks the uninitialized-typed-property sentinel bit pattern used in property metadata.
    #[test]
    fn uninitialized_property_sentinel_constant_value() {
        assert_eq!(
            UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
            0x7fff_ffff_ffff_fffd_u64 as i64
        );
        assert_eq!(UNINITIALIZED_TYPED_PROPERTY_SENTINEL, i64::MAX - 2);
    }

    /// Verifies the x86_64 heap kind word carries the canonical magic ("ELPH") in the
    /// high word and arbitrary low bits — including wide COW/kind encodings.
    #[test]
    fn test_x86_64_heap_kind_word_layout() {
        assert_eq!(x86_64_heap_kind_word(6), 0x454C_5048_0000_0006);
        assert_eq!(x86_64_heap_kind_word(4), 0x454C_5048_0000_0004);
        assert_eq!(x86_64_heap_kind_word(0), 0x454C_5048_0000_0000);
        assert_eq!(x86_64_heap_kind_word(0x8003), 0x454C_5048_0000_8003);
        assert_eq!(x86_64_heap_kind_word(0x8702), 0x454C_5048_0000_8702);
        // Transposed "EHPL" built from bytes so this test source never embeds that hex.
        let transposed_hi =
            u64::from(u32::from_be_bytes([b'E', b'H', b'P', b'L']));
        assert_ne!(x86_64_heap_kind_word(6) >> 32, transposed_hi, "transposed magic");
    }

    /// Repo lint: no emitter may hand-type the transposed heap magic again.
    #[test]
    fn test_no_transposed_heap_magic_in_source() {
        let needle = ["0x4548", "504c"].concat();
        let hits = scan_src_for_normalized_needle(&needle);
        assert!(
            hits.is_empty(),
            "transposed x86_64 heap magic found in: {hits:?}"
        );
    }

    /// Repo lint: the canonical heap magic lives only in this module — no local copies,
    /// and no hand-typed canonical-magic immediates outside documentation comments.
    #[test]
    fn test_heap_magic_only_defined_in_sentinels() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut local_consts = Vec::new();
        let mut hardcoded_immediates = Vec::new();
        scan_heap_magic_policy(&src, &mut local_consts, &mut hardcoded_immediates);
        assert!(
            local_consts.is_empty(),
            "local X86_64_HEAP_MAGIC_HI32 copies found in: {local_consts:?}"
        );
        assert!(
            hardcoded_immediates.is_empty(),
            "hand-typed canonical heap-magic immediates found in: {hardcoded_immediates:?}"
        );
    }

    /// Walks `src/` looking for a normalized hex needle; returns matching file paths.
    fn scan_src_for_normalized_needle(needle: &str) -> Vec<String> {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut hits = Vec::new();
        scan_normalized(&src, needle, &mut hits);
        hits
    }

    /// Recursively scans Rust sources for a normalized (lowercase, underscore-stripped) needle.
    fn scan_normalized(dir: &std::path::Path, needle: &str, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("readable src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                scan_normalized(&path, needle, hits);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let body = std::fs::read_to_string(&path).expect("readable source");
                let normalized = body.to_lowercase().replace('_', "");
                if normalized.contains(needle) {
                    hits.push(path.display().to_string());
                }
            }
        }
    }

    /// Recursively enforces the single-source heap-magic policy outside this module.
    fn scan_heap_magic_policy(
        dir: &std::path::Path,
        local_consts: &mut Vec<String>,
        hardcoded_immediates: &mut Vec<String>,
    ) {
        for entry in std::fs::read_dir(dir).expect("readable src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                scan_heap_magic_policy(&path, local_consts, hardcoded_immediates);
                continue;
            }
            if !path.extension().is_some_and(|e| e == "rs") {
                continue;
            }
            if path.ends_with("crates/elephc-codegen-support/src/sentinels.rs")
                || path.ends_with("sentinels_lint_tests.rs")
            {
                continue;
            }
            let body = std::fs::read_to_string(&path).expect("readable source");
            if body.contains("const X86_64_HEAP_MAGIC_HI32") {
                local_consts.push(path.display().to_string());
            }
            for (idx, line) in body.lines().enumerate() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("//") || trimmed.starts_with("///") {
                    continue;
                }
                let code = match line.find("//") {
                    Some(pos) => &line[..pos],
                    None => line,
                };
                let normalized = code.to_lowercase().replace('_', "");
                let magic = ["0x454c", "5048"].concat();
                if normalized.contains(&magic) {
                    hardcoded_immediates
                        .push(format!("{}:{}", path.display(), idx + 1));
                }
            }
        }
    }
