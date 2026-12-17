---
title: "Reproducible builds"
description: "Follow-up plan for byte-identical elephc artifacts across checkout paths, build times and environments."
---

# Reproducible builds

Status: **planned follow-up**, tracked by `elephc-gp01.11`. This is deliberately
outside PR #2651 (`feat/signed-build-attestations`): the attestation record is
deterministic, but the compiled artifact is not yet byte-identical across
different source roots.

## Goal

For the same source bytes, non-PHP inputs, target, options and managed
dependencies, two builds must produce byte-identical output regardless of:

- the absolute checkout path;
- the wall-clock build time;
- the host locale, timezone and umask;
- temporary directory names used by the assembler or linker.

The definition covers the compiler-produced artifact **before** `strip`,
`codesign`, notarization or any other post-processing. Detached attestations
already sign the final post-processed bytes; this plan is about the build side.

## Why it is separate

- `__FILE__` (and the paths surfaced by PHP diagnostics) currently bake the
  canonical absolute source path. Two checkouts at different absolute paths
  therefore produce different binaries even with identical source bytes.
- The macOS link command does not pass `-no_uuid`, so `ld` writes a random
  `LC_UUID`.
- The Linux link command does not pass `--build-id=none`; `ld` may add a
  content-derived or random build-id note.
- `SOURCE_DATE_EPOCH` currently pins the APM build time only; it does not pin
  linker or archive metadata.
- `tests/compiler_determinism_tests.rs` proves identical **assembly** for
  repeated builds in the same directory. It does not prove a byte-identical
  final binary across directories, targets or toolchain invocations.

The attestation record already captures the inputs, options, compiler identity,
target and dependency digests needed to describe a rebuild attempt. It does not
claim that source implies a bit-identical binary; see
[`signed-binaries-attestation.md`](signed-binaries-attestation.md).

## Design

### CLI

Add an opt-in build mode:

```bash
elephc build app.php --reproducible
```

`--reproducible` implies:

- `SOURCE_DATE_EPOCH` defaults to `0` unless the caller sets it explicitly;
- `ELEPHC_BUILD_ID`, when absent, is derived from the source/content manifest
  rather than from the current git checkout;
- a fixed virtual source root (default `/elephc-build`, override with
  `--reproducible-root <path>`);
- deterministic assembler/linker flags selected per target.

The effective values are recorded in the existing `options` list, so the build
record remains inputs-only and no schema bump is required.

### Virtual source root

Introduce one path-mapping layer used by every consumer of a source path:

- magic constants (`__FILE__`, `__DIR__`);
- debug info and source maps;
- compiler diagnostics that embed a path;
- generated assembly comments and string constants that name a file.

For `--reproducible`, map the canonical source root to the virtual root and
emit `/elephc-build/<relative-path>` everywhere. The mapping is lexical and
never touches the filesystem. `__FILE__` still looks like an absolute PHP path,
but it is stable across checkouts. This is an intentional, documented semantic
change for reproducible release builds; normal builds keep canonical absolute
paths.

### Deterministic toolchain invocation

- macOS: add `-Wl,-no_uuid` (or `-no_uuid` to the direct `ld` invocation) and
  verify with `otool -l` that no `LC_UUID` load command remains.
- Linux: add `-Wl,--build-id=none` and verify with `readelf -n` that no
  build-id note remains.
- Archives: export `ZERO_AR_DATE=1` before `ar rcs` and normalize archive member
  order (already deterministic in the current pipeline).
- External tools: pin `TZ=UTC` and `LC_ALL=C` in the assembler/linker/archive
  environment; do not inherit locale-dependent formatting.
- Runtime object cache: make the cache key include the reproducibility mode and
  reuse only objects produced with the same mode.

### Toolchain identity

`--reproducible` requires the compiler to be the same build for both artifacts.
The record already carries `compiler.sha256`/`sha384` (diagnostic, not a trust
anchor) and the native package lock. A rebuild helper should:

1. refuse when the running compiler digests differ from the record;
2. refuse when the target or managed dependency lock differs;
3. report a clear diagnostic instead of silently comparing mismatched builds.

## Phases

1. **Record and CLI plumbing** — add `--reproducible` /
   `--reproducible-root`, record the effective options, document the semantic
   change. No output change yet.
2. **Path mapping** — route magic constants, debug info, source maps and
   diagnostics through the virtual root; add unit tests for `__FILE__` and
   `__DIR__`.
3. **Linker determinism** — add the per-target flags and verify the object
   formats; cover executables, cdylibs and static libraries.
4. **Cross-root proof** — build the same fixture from two different absolute
   checkouts with `--reproducible` and assert byte-identical SHA-256/SHA-384.
5. **Rebuild helper** — optional `elephc attest verify --rebuild` or a dedicated
   `elephc reproduce` command that rebuilds from the record and compares the
   pre-post-processing artifact. Keep it separate from the existing offline
   verification, which must stay cheap and never recompile.

## Tests

- `tests/compiler_determinism_tests.rs`: extend from assembly to final binaries,
  same directory and two different directories.
- A PHP fixture printing `__FILE__`/`__DIR__`: both reproducible builds print
  the virtual path; a normal build still prints the canonical absolute path.
- macOS: `otool -l` contains no `LC_UUID` for `--reproducible`; Linux:
  `readelf -n` contains no build-id note.
- `SOURCE_DATE_EPOCH` variation (unset, `0`, arbitrary future value) does not
  change the reproducible artifact.
- Different `TZ`, `LC_ALL`, `TMPDIR` and umask values do not change the
  reproducible artifact.
- Debug-info and source-map builds are either bit-identical or explicitly
  rejected with `--reproducible` until their path/debug metadata is normalized.
- The build record's options reflect the reproducibility mode and stay
  deterministic.

## Non-goals

- Reproducing across different OSes, CPU architectures or compiler versions.
- Bit-identical output after `codesign`, notarization or other signing steps.
- Replacing the detached attestation: the record still proves inputs, not
  source-to-binary derivation.
- Third-party `--link` archives that are not managed by elephc.
- Changing `__FILE__` semantics for normal builds.

## Tracking

- Bead: `elephc-gp01.11`.
- Existing determinism coverage: `tests/compiler_determinism_tests.rs`.
- Attestation context: [Signed build attestation](signed-binaries-attestation.md)
  and [Post-quantum attestation migration](post-quantum-attestations.md).
