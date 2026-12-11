---
title: "Link step on macOS arm64: real ld called directly and a cached flat libSystem.tbd"
author: Guillaume
date: 2026-12-13
branch: perf/link-step
touches:
  - src/linker/libsystem_stub.rs
  - src/linker/sdk.rs
  - src/linker/command.rs
  - src/linker/mod.rs
  - tests/codegen/support/runner.rs
  - tests/codegen/support/platform.rs
  - docs/compiling/compilation-pipeline.md
  - docs/compiling/cli-reference.md
  - CONTRIBUTING.md
---

## Decided
- After the in-tree assembler, the linker child was about 65% of test CPU (median 91 ms per link on the 254-test `codegen::arrays::indexed` module). A link of a typical program has no archive, no `-force_load` and no `-L`: two objects (user, cached runtime) plus `-lSystem`. So the cost is not the inputs.
- Measured floor: a 3-instruction object linked against the real SDK costs about 60 ms CPU, and about 24 ms against a stub libSystem. Resolving the SDK's `libSystem.tbd` umbrella plus its ~40 re-exported tbd files is about a third of the link. Parsing the 675 KB runtime object is not the bottleneck.
- Changes made (be1553ca31, 6e233307e7): the SDK version comes from `<sdk>/SDKSettings.json` (`xcrun --show-sdk-version` is the fallback, it costs ~20 ms per spawn); the toolchain's real `ld` is exec'd directly instead of the `/usr/bin/ld` selector stub (6-12 ms wall, 10-14 ms CPU; `DEVELOPER_DIR`/`TOOLCHAINS` keep the stub); macOS arm64 executables whose plan needs no SDK library besides libSystem and no framework link against a flat `libSystem.tbd` cached under `<runtime cache dir>/libsystem-stub/<key>/`.
- The stub output was byte-identical to the real-SDK link for hello, an array program, a `hash()` bridge program and a `--web` hello (`cmp`, `otool -l`, `dyld_info -imports`). The CLI and the harness share one function (`elephc::libsystem::link_with_stub`), so no harness-only linking exists. Every error falls back to the real SDK; `ELEPHC_LIBSYSTEM=sdk`, `ELEPHC_LIBSYSTEM_VERIFY=1`, `ELEPHC_LIBSYSTEM_TRACE` mirror the `ELEPHC_ASM*` switches.
- Result on the module: link child CPU 19.81 s (median 73.9 ms) to 17.21 s after the real-ld and SDK-version change, to 11.97 s (median 39.1 ms) with the stub; 229 of 254 links used it, 0 fallbacks.

## Tried and ruled out
- Linker flags: `-no_dead_strip`, `-no_function_starts`, `-no_data_in_code_info`, `-no_deduplicate`, `-no_fixup_chains`, `-no_implicit_dylibs`, `-S`, `-x`, `-no_compact_unwind`, `-w`, `-dead_strip_dylibs`, `-no_exported_symbols`, `-no_eh_labels` all stayed within measurement noise (about 5 ms at best for `-no_data_in_code_info`, not worth it). `-ld_classic` is ignored by this ld ("no longer supported").
- `-no_adhoc_codesign`: the binary is killed on launch (exit 137, "code object is not signed at all"). `-no_uuid`: dyld refuses the binary ("missing LC_UUID load command"). Neither is usable.
- The `cc` driver instead of `ld`: slower (about 74 ms wall, 79 ms CPU against 55 and 68). Homebrew `ld64.lld` showed no clear gain and is not a dependency we can assume.
- Caching the `xcrun --show-sdk-path` result by honouring `SDKROOT`: not behaviour-identical, because `xcrun --sdk macosx --show-sdk-path` ignores `SDKROOT` when `--sdk` is given. An in-process memo only helps iOS builds (two calls). A disk cache keyed on `xcode-select` state could serve a stale SDK after a Command Line Tools update.
- A stub holding only the symbols one program needs (279) is faster still (28 ms CPU against 37 ms for the flat full-export stub) but needs the undefined set of every input, archives and bridges included; a missing symbol would fail the link. The full-export flat stub was chosen as the safe variant.
- Using the stub with `-liconv`, frameworks or other `-l` libraries: `-syslibroot` also roots those lookups, so those links keep the real SDK.

## Watch out
- First exec of a freshly linked ad-hoc signed binary costs about 45 ms wall (about 5 ms CPU) against 7-10 ms for the second run. It is not in `ELEPHC_TEST_CPU_LOG` (child CPU) and no linker flag changes it: a 1 s delay before the first exec does not help, re-signing with `codesign` is worse, a copy of `/bin/echo` is fast. Every test pays it once.
- The ad-hoc signature embeds the output file name, so a link written under another name is not byte-comparable to a direct link (the verify mode keeps the file name inside a probe directory for that reason).
- `ELEPHC_TEST_CPU_LOG` child time is `RUSAGE_CHILDREN`, process-wide: attribute it per test only with `--test-threads=1`.
- Only macOS arm64 was run. Linux, iOS and the Xcode (non-CLT) SDK layout were read, not executed; the stub is gated on macOS, macOS variant and arm64 and falls back otherwise.
- An in-process static linker is feasible for the common case (two objects, libSystem imports only, ~3,000 lines of Rust, estimated 5-10 ms CPU per link) but is not started; if done, make it harness-first behind a verify mode.
