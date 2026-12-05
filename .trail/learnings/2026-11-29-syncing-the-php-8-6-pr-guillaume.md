---
title: "Syncing the PHP 8.6 PR with main's libzip zip engine"
author: Guillaume
date: 2026-11-29
branch: feat/php-8.6-support
touches:
  - src/zip_prelude/build.rs
  - tests/php_src/zip/prelude.php
  - src/synthetic_class/transcribe.rs
  - docs/php/php-8.6.md
  - tests/codegen/zip.rs
---

## Decided
- Merge `origin/main` into `feat/php-8.6-support` instead of replaying 195 commits: the long-lived PR had 35 conflicts, and a rebase conflicted on the very first 8.6 commit (generated docs and prelude files changed on both sides). The merge commit makes the PR MERGEABLE again; push it to BOTH `origin` and `fork` because PR #2240's head is the fork branch.
- Take main's managed-libzip `elephc-zip`/`zip_prelude` wholesale, then port the 8.6 surface onto it. The old pure-Rust `openString`/`closeString` bridge API does not exist in libzip; implement them in the prelude with a private temp file (`tempnam` + `file_put_contents`) so `open()`/`close()` keep using the same libzip path. `close()` reads the temp file after `elephc_zip_close` commits, then unlinks it; `closeString()` returns the original bytes when libzip left them unchanged (it does for an unmodified archive).
- Keep `FD_TABLE_SLOTS` (our capacity fix) for the per-fd side tables while adding main's zip stream tables at their 256-slot sizes; the zip slot is `fd - 0x40000000` and bounded separately.
- The zip provenance oracle (`tests/php_src/zip/prelude.php`) must carry the newest surface: make `zip_prelude_matches_its_php_source` set the thread-local profile to 8.6 for the build and restore it afterwards, and mirror the builder's concat grouping exactly (the `__elephc_check_glob_options` TypeError uses `(method . prefix) . (get_debug_type(...) . suffix)`; PHP's default left associativity produces a different AST).

## Tried and ruled out
- Taking our pure-Rust zip implementation: main's PR #2193 replaced it with managed libzip in `crates/elephc-zip/src/{abi,archive,ffi,...}.rs`; keeping the old crate would break main's catalog/linker/docs and revert shipped work.
- Leaving the 8.6 zip tests as written against the old engine: PHP/libzip keeps deleted entries in `numFiles`, `extractTo()` returns false after a delete/rename, `addGlob()` returns the matched source paths, `$zip->status` stays 0 after a failed `open()`, and `getFromName()` on a closed archive throws `ValueError`. The tests now assert php-src behavior.
- Declaring the string-backing properties only on 8.6: `close()` references them on every profile, which produced "Cannot write read-only property" on 8.5. Declare the two private properties unconditionally; only the methods are 8.6-gated.

## Watch out
- `__elephc_check_glob_options` must exist on every profile (it returns immediately before 8.6) because `addGlob()`/`addPattern()` call it unconditionally; a call inside `if (false)` still fails the checker when the method is undeclared.
- The zip oracle now runs on 8.6. Any builder change must update `tests/php_src/zip/prelude.php` in the same commit or `cargo test -p elephc --lib zip_prelude` fails.
