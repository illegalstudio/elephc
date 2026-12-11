---
title: "In-tree assembler on main: what was brought from the Symfony branch and what differs"
author: Guillaume
date: 2026-12-02
branch: perf/in-tree-assembler
cost: { minutes: 1103, tokens: 6834040 }
touches:
  - src/linker/in_tree.rs
  - src/linker/inhouse/mod.rs
  - src/linker/inhouse/tests.rs
  - tests/asm_in_tree_tests.rs
  - docs/compiling/cli-reference.md
  - docs/compiling/compilation-pipeline.md
  - src/linker/inhouse/encode.rs
  - src/linker/inhouse/encode_cases.rs
  - tests/integration.rs
  - src/linker/object_compare.rs
---

## Decided
- The in-tree AArch64 Mach-O assembler (`src/linker/inhouse/`) was extracted from the Symfony branch (`merge-main` at bebbf5965b) onto main as a self-contained change. macOS AArch64 assembles in process by default; `ELEPHC_ASM=system` is the escape hatch; anything unsupported returns `Unsupported(reason)` and falls back to `as`. Other targets keep their exact path, including main's `chunked_assembly`.
- Brought: `src/linker/inhouse/{mod,encode,encode_cases,tests}.rs`, `src/fast_hash.rs` (verbatim), new `src/linker/in_tree.rs` (modes, counters, trace, verify, `assemble_file`, `assemble_text`), new `src/linker/object_compare.rs`, `assemble_runtime_file` in `src/linker/mod.rs`, the runtime cache goes through it, `elephc::asm_driver` (doc-hidden) for the test harness, `tests/asm_in_tree_tests.rs`, harness switch `ELEPHC_TEST_ASM=system|both`.
- Not brought, on purpose: `listing.rs`, `asm_split.rs`, `asm_cache.rs`, `aarch64_encode*.rs`, `assemble_parallel`, `aarch64_relax.rs` (only `asm_split` needs it; main emits out-of-line thunks for far conditional branches), `mapped_file.rs`, `compile_thread_context.rs`, `mimalloc`, `xxhash-rust`. Main has its own `chunked_assembly`.
- Dependencies added (all already in the lock as transitive deps): `memchr`, `object` (features `write_std`, `macho`; the branch also had `elf`, not needed), `rustc-hash`.
- Deviations from the branch files, each with its reason:
  - `inhouse/mod.rs`: removed `pub(crate) mod listing;` (file not brought). Added `strip_trailing_comment` in `lines()` because main's emitter writes trailing `; comment` and `// comment` on instruction and label lines; directive lines and any line with a double quote before the marker are left whole, so a marker inside a string is never cut. Reworked `write_object` so objects match `as`: `ltmpN` section symbols; locals in address order, exported symbols sorted by name, undefined symbols sorted by name; `.comm` written as an undefined external (`N_UNDF|N_EXT`, value = size, n_desc = align<<8) instead of a `__common` section; a relocation against an assembler-local `L` label becomes the nearest preceding non-L symbol (or the section `ltmp`) plus an addend.
  - `inhouse/encode.rs`: character-literal immediates (`cmp w11, #'0'`, `#'\n'`) in `imm()`.
  - `inhouse/encode_cases.rs`: 23 appended oracle cases whose words come from Apple `as` (via `otool -t`).
  - `inhouse/tests.rs`: dropped `inhouse_bench` (needs `asm_split`); `object_writer_skips_local_labels_and_repeated_pair_targets` now asserts `ltmp1` present and `Ltable` absent; added tests for comment stripping (including quotes) and `.comm`.
  - `linker/mod.rs`: `#[allow(dead_code)] mod inhouse;` so the branch files stay unmodified for helpers only the split path uses.
- At the Symfony merge: take main's `write_object` (the one that matches `as`) and the `strip_trailing_comment` rule, then re-apply `listing`, `asm_split`, `asm_cache` on top of it. Do not take the branch's `write_object`: its objects differ from `as` in symbol table and relocation targets.
- Switches: `ELEPHC_ASM=system`, `ELEPHC_ASM_VERIFY=1` (compare with `as`, fail loudly on a difference), `ELEPHC_ASM_VERIFY_KEEP=1` (keep both objects of a normalized pair), `ELEPHC_ASM_TRACE=1|<file>` (lines `ok`, `fallback`, `verified-exact`, `verified-normalized`, `MISMATCH`), `ELEPHC_TEST_ASM=system|both` for the harness.
- Measured on macOS AArch64: user listings 0 fallbacks over 293 examples and a 4,159-listing data suite; verify found 0 mismatches (178 exact, 115 normalized on the examples). Normalized means only the local symbol order differs (`as` uses first-mention order).

## Tried and ruled out
- Making the symbol order exact needs per-label first-mention indices; left as follow-up.
- Using the `object` crate's own common-symbol support: it creates a `__common` zero-fill section, which `as` does not.
- Stripping comments on every line without regard to quotes: a string holding `;` or `//` on a non-directive line would be cut and assembled silently wrong.

## Watch out
- The runtime object still falls back to `as` on `.alt_entry` (and `.subsections_via_symbols`, `.balign` atom semantics). It is assembled once per runtime shape and cached, but it is not verified.
- `#','` is not supported as a character literal and falls back.
- The in-tree assembler refuses an out-of-range branch ("branch out of range"); the listing then goes to `as`.
- Only macOS AArch64 was run; iOS, Linux aarch64 and Linux x86_64 keep the system path and were not run here.
- `ELEPHC_TEST_ASM` changes the runtime cache file name (`_sys`, `_both`), so a mode switch never reuses an object built the other way.
- A label and a directive on one line (`Lstr: .ascii "a;b"`) is classified as an instruction and refused, so the listing falls back to `as`.
