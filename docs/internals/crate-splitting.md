---
title: "Splitting the main crate"
description: "Proposed decomposition of the `elephc` lib crate (src/, ~465k lines) into layered workspace crates."
sidebar:
  order: 30
---

## Why split

The `elephc` library crate (`src/`, 4313 files, ~465k lines) is a single crate because
its modules are densely interconnected. A dependency scan (`crate::X` references)
shows the hubs: `ir` (referenced by 1722 modules), `types` (1375), `codegen_support`
(1312), `builtins` (1116), `codegen` (840), `parser` (760), `errors` (542), `span` (435).
That density is real, not accidental — but it can still be layered. The goal is not a
clean DAG; it is **compile-time** improvement (today `cargo build` of the lib alone
exceeds several minutes) and clearer ownership, while keeping one binary.

## Size map (top-level modules of src/)

| Module | Lines | Files | Role |
|---|---|---|---|
| `codegen_support/` | 324 857 | 1093 | target/ABI/runtime-asm emission helpers (incl. 297k in `runtime/`) |
| `codegen/` | 225 595 | 541 | EIR → assembly backend (`lower_inst/` alone is 169k) |
| `ir_lower/` | 145 950 | 422 | AST → EIR lowering |
| `types/` | 121 522 | 278 | type checker / inference (106k in `checker/`) |
| `ir_passes/` | 57 833 | 182 | EIR passes |
| `optimize/` | 49 380 | 152 | IR optimization |
| `builtins/` | 40 580 | 1076 | builtin registry/semantics |
| `linker/` | 34 946 | 17 | linking, bridges, native packages |
| `monitor/` | 20 074 | 39 | APM/monitoring server |
| `ir/` | 16 610 | 31 | EIR data structures |
| preludes (`*_prelude`) | ~90k total | ~200 | injected PHP preludes per extension |
| `cli`, `pipeline`, `entry`, `api`, … | ~30k | ~60 | CLI + orchestration |

## Proposed layers (bottom → top)

1. **`elephc-core` (new)** — leaf foundations with no compiler deps:
   `span`, `source`, `errors`, `names`, `fast_hash`, `php_version`, `terminal_style`,
   `date_time_zone`. Today `parser`, `names`, `span`, `errors` already have ~no
   big-module deps; they just need to leave `src/`.

2. **`elephc-ir` (new)** — `ir/` (EIR structures) + `ir_passes/` + `optimize/`.
   Depends only on layer 1 + `types` traits it actually needs. `ir` is the most
   referenced module, so giving it a crate boundary is the highest-leverage move.

3. **`elephc-types` (new)** — `types/` checker/inference. Depends on `ir`, `errors`,
   `name_resolver`, `generics`.

4. **`elephc-frontend` (new)** — `parser` (chopper already exists as a crate for the
   lexer; the AST/parser part of `src/parser` stays here), `ir_lower/`, `resolver/`,
   `autoload/`, `name_resolver/`, preludes (`*_prelude`, `prelude_prune`,
   `synthetic_class`). Depends on 1–3 + `builtins`.

5. **`elephc-builtins` (new)** — `builtins/` registry + semantics. Depends on `ir`,
   `types`, `codegen_support` (for prelude emission).

6. **`elephc-codegen` (new)** — `codegen_support/` + `codegen/`. The biggest split;
   depends on `ir`, `builtins`, `types`. `codegen_support/runtime/` (297k of asm
   emission) could later become its own `elephc-runtime-emit` crate.

7. **`elephc-driver` (new, thin)** — `cli`, `pipeline`, `entry`, `api`, `linker`,
   `native_deps`, `phpext`, `monitor`, `doctor`, `opcache`, `repl`. This becomes the
   `elephc` binary's lib; everything above is a workspace dependency.

## Dependency direction (enforced by crate boundaries)

```
elephc-driver ─▶ elephc-codegen ─▶ elephc-builtins ─▶ elephc-ir ─▶ elephc-core
                  │                    │                  │
                  │                    ▼                  ▼
                  │               elephc-types ◀──── elephc-frontend
                  └──────────────▶ elephc-frontend
```

Note: the real graph is denser than this (e.g. `types` references `ir_lower`,
`codegen_support` references `types`), so the split must be done **incrementally**,
moving leaf-most modules first and turning the remaining `crate::` paths into
`elephc_x::` paths as each crate lands. Do not attempt a big-bang move.

## Suggested order of extraction (lowest risk first)

> Corrected after the first extractions: `span`/`names`/`parser`/`lexer` already live in
> `elephc-chopper`, and `ir` ↔ `types` are mutually recursive (ir references `types` 25×,
> `types` references `ir`), so `ir` cannot be extracted before `types` is decoupled.
> Extraction therefore starts from the true leaves, measured by `crate::` reference scan.

1. ✅ **Done** — `errors`, `progress`, `terminal_style`, `fast_hash`, `php_version`,
   `date_time_zone`, `bridge_sources`, `project_ini`, `native_deps/{error,project}` →
   **`elephc-core`** (re-exported from the root, so all `crate::errors::…` paths keep working).
2. ✅ **Done** — `brand`, `call_graph`, `otlp`, `pprof_encode` (+ the `view/` assets they
   embed) → **`elephc-monitor`**, then `monitor/` + `project_monitoring` discovery
   (step 5) once the `native_deps` edge moved to core. Only `apply_to_build` stays in
   the root (it mutates `cli::CliConfig`).
3. Next candidates (small, few internal deps): the `*_prelude` family + `prelude_prune`
   → `elephc-preludes`, once `web_prelude`'s edge is cut. Note: `synthetic_class` looks
   like a leaf (only chopper in real code) but its `#[cfg(test)]` oracle test references
   `pdo_prelude`/`image_prelude`/`zip_prelude`, so it cannot move until that test is
   relocated to the root crate — attempted and reverted for that reason.
4. ✅ **Done** — `types/model.rs` (`PhpType`, `TypeEnv`) → `elephc_core::value_model`,
   plus `ExternAbiType`/`ScalarWidth` → `elephc_core::ffi_types` and the null-repr state
   → `elephc_core::null_repr`. This is the shared leaf that breaks the `ir` ↔ `types`
   cycle at its root: both can now depend on `elephc-core` for `PhpType`.
5. ✅ **Unlocked** — `BuiltinResultOwnership`, `BuiltinRequirement*`, `FunctionSig` are
   now in `elephc_core::builtin_semantics` (step 8). The remaining real edges from `ir`
   are `codegen::platform::{Arch, Platform, Target}` (used by `emit.rs` and
   `ir/module.rs`) and `codegen::RuntimeFeatures`. **Next big unlock:** split
   `codegen_support/platform/target.rs` into pure types (`Arch`/`Platform`/`Target`/
   `AppleVariant` + their pure methods → `elephc_core::platform`) vs the
   toolchain-dependent assembler/linker command methods (stay in root). That makes
   `codegen_support/emit.rs` (the `Emitter` hub, 928 lines) movable, which in turn
   unlocks the whole `codegen_support/runtime/` (297k lines) as `elephc-runtime-emit`.
6. `ir` + `ir_passes` + `optimize` → `elephc-ir` (after the platform split).
6. `types` → `elephc-types`.
7. `builtins` → `elephc-builtins`.
8. `codegen_support` + `codegen` → `elephc-codegen` (largest; do last, possibly in two steps).
9. remainder (`cli`/`pipeline`/`linker`/`native_deps`/…) → `elephc-driver`.
10. ✅ **Done** — pure value types cut out of the giant SCC into `elephc-core`:
    `RuntimeFeatures` + `LinkRequirement` → `elephc_core::runtime_features`,
    the hidden-argument ABI consts + signature predicates → `elephc_core::func_args`,
    and the `--ini` override thread-local + `ini_bool`/`ini_truthy` →
    `elephc_core::ini_overrides`. These were the last cheap edges out of `ir`
    besides `builtins::registry::lookup` (which is entangled with `ir`'s
    `RuntimeFnId`/`Effects` — cutting it needs the `elephc-ir` move itself).
11. ✅ **Done** — the `abi` + `emit` cluster (~6.6k lines) moved to **`elephc-abi`**
    (split step 16). Supporting pure items went to `elephc-core` (`abi_consts`,
    `ir_ops::MixedNumericOp`, `NULL_SENTINEL`, inherent `Target::transform_assembly`);
    `emit_linux_syscall` moved with the `Emitter` as `elephc_abi::emit::TargetSyscallEmit`.
    The root's `TargetToolchain` keeps only the host-toolchain command methods.
12. ✅ **Done** — `src/ir/` (16.6k lines) moved to **`elephc-ir`** (split step 17); the
    root does `pub use elephc_ir as ir`. Class-schema structs went to
    `elephc_core::class_schema`; the two `ir` → `builtins::registry` edges were cut with
    `elephc_core::builtin_names` (name set registered by the root registry) and a
    `set_runtime_fn_arity_hook` installed the same way.
14. ✅ **Done** — more pure items cut into `elephc-core`/`elephc-ir` with root re-exports:
    `regular_param_count`/`required_param_count`/`variadic_param_index`/
    `variadic_storage_accepts_named_entries` → `elephc_core::builtin_semantics`;
    `OBJECT_INTERFACE`/`DEBUG_INFO_METHOD`/`HANDLE_PROPERTY` → `elephc_core::builtin_names`;
    `REFLECTION_CLASS_NAMES` → `elephc_core::class_schema`;
    `CallableSourceFn`/`BuiltinCallablePolicy`/`ArrayPointerOp` → `elephc_ir::builtin_policy`
    (they need `RuntimeFnId`, which already lives in `elephc-ir`, so `elephc-core` was not an option).
15. ✅ **Done** — `sapi_name` → new `elephc_core::sapi`; `is_string_return_signature` →
    `elephc_core::builtin_semantics`; `spl_storage_write_fetch_owner`/`has_native_dimensions`/
    `native_dimension_method` → `elephc_core::class_schema` (they only touch `ClassInfo` fields).
16. ✅ **Done** — whole `src/types/` leaf files `diagnostic_names.rs`, `return_boundary.rs`,
    `object_boundary.rs`, `reflection_properties.rs` → top-level `elephc-core` modules; root does
    `pub(crate) use elephc_core::<mod>;` so `crate::types::<mod>::…` paths keep resolving.
    Note: `src/opcache/directives.rs` must NOT be touched — it is shared verbatim into
    `elephc-magician` via `#[path]` and has to stay dependency-free.
17. ✅ **Done** — `src/termination.rs` (707 l, AST-only) and `src/phpcredits_text.rs`
    (314 l, dep-free) → `elephc-core`; root re-exports keep `crate::termination::…` and
    `crate::phpcredits_text::…` working. Top-level `src/*.rs` is now fully mapped: every
    remaining file has real edges into the SCC.
18. ✅ **Done** — more leaf predicates/tables into `elephc-core`: new `superglobals`
    module (SUPERGLOBALS, CLI_POPULATED_SUPERGLOBALS, is_superglobal, superglobal_type,
    compiling_for_web flag); `class_schema`: ftp class predicates + `is_internal_uri_class`;
    `builtin_names`: OBJECT_TABLE, web application lifecycle consts (READY/REQUEST/SHUTDOWN/
    CONTEXT_OPTION), PRELOAD_STARTUP_FN, DATE_PROCEDURAL_ALIASES + `is_date_procedural_alias` +
    `date_procedural_alias_names`, `fileinfo_reflection_return_type`; new `exports` module
    (`ExportedFunction`). Root keeps re-exporting at the old paths.
    Assessed for the `elephc-codegen` mega-move (codegen+codegen_support, ~540k lines):
    hard prod edges are `ir_lower` (54 refs), `builtins` (76), `types::checker` (187),
    `ir_passes` (15), `intrinsics::IntrinsicCall` (11) — each with complex root types, so the
    move needs type-level hooks, not just fn hooks. Deferred; leaf-edge reduction continues.
19. ✅ **Done** — more pure helpers into `elephc-core`: `class_schema::constructor_owner`,
    `value_model::php_float_array_key`, `builtin_semantics::callable_wrapper_sig`.
    Assessed and deferred: `opcache::runtime_cache` and the preg-capture predicates cascade
    into `#[path]`-shared magician files (`opcache/directives.rs`, `state.rs`) or
    `types::call_args` spread helpers — they need type-level hooks, part of the deferred
    `elephc-codegen` mega-move.
20. ✅ **Done** — `src/intrinsics.rs` (571 l, only dep `names::php_symbol_key`) moved into
    `elephc-core::intrinsics`; removed dead duplicate `src/termination.rs` left by an earlier
    copy-style move. Assessed and reverted: `simplexml_prelude` (generated AST uses
    `synthetic_class`) and `phpinfo_table` (uses `codegen_support` globals) — both cascade.
21. ✅ **Done** — new crate `elephc-preludes`: all `*_prelude` modules, `synthetic_class`,
    `source`, `prelude_prune`, plus `opcache_prelude::{detect,build}` (as `prelude_detect` /
    `prelude_build`). Root re-exports every module. Cross-crate edges go through a new
    `elephc_core::hooks` slot module (~30 fn-pointer hooks installed by root
    `prelude_hooks::install_prelude_hooks()` from `registry()` and `pipeline::compile`).
    Moved to core along the way: `compile_context` (profile/target state + ini directive
    consts), `prelude_inventory` (PreludeInventory/PruneOptions), `AutoloadedFunctions`,
    `include_once_label`, `has_named_args`/`expand_planned_positional_spreads` (+helpers).
    Hook-dependent integration tests relocated to root `preludes_oracle_tests.rs`.
    `opcache_prelude` itself stays in root (its `env_ini`/`cli_ini` use the magician-shared
    `DirectiveValue` type). elephc-preludes: 74 tests green locally.
13. **Blocked** — `codegen_support/runtime/` (297k) still references `codegen` (16 files),
    `types` (25), `ir` (5), `ir_lower` (5) and ~15 `codegen_support` siblings
    (`callable_descriptor`, `cdylib`, `fd_tables`, `sentinels`, `try_handlers`,
    `value_boxing`, …). Moving it as `elephc-runtime-emit` means moving most of
    `codegen_support` first — do that only after `elephc-ir`/`elephc-types` exist.

## What to keep in one crate for now

- `codegen_support/runtime/` (297k lines of target-specific asm emission) is internally
  cohesive and shares private emitter state; splitting it further only pays off once
  `elephc-codegen` exists as a crate.
- The 44 `crates/elephc-*` bridge crates are already separate and should stay as-is.

## Verification per step

After each extraction: `cargo check -p <new>`, `cargo test -p <new>`, then a full
`cargo build` + the repo's integration tests (`tests/`). The `include = [...]` list in
the root `Cargo.toml` must be updated so `cargo package` still ships `src/**` for
each moved crate (move the relevant glob to the new crate's manifest).

Caveat observed while doing steps 1–3: the 465k-line root lib exceeds a ~9-minute
single-crate compile budget in constrained sandboxes, so verify the root on a real
CI machine. The re-export pattern (`pub use elephc_core::…` at the root) keeps every
`crate::<moved>::…` path resolving, which is what makes each step independently safe;
the new crates themselves compile and test in seconds.

## Step 22 — elephc-codegen-support (emit-side leaves of codegen_support)

New crate `elephc-codegen-support` takes the extractable leaves of
`src/codegen_support/`: `wrappers/`, `stream_filters/`, `program_usage/`,
`callable_descriptor/` and the files `arrays`, `bcmath`, `callable_invoker_args`,
`callable_descriptor`, `fd_tables`, `mbstring_query`, `program_usage`, `random`,
`sentinels`, `value_boxing`. Root keeps `driver_support`/`visibility` (real edges
into `runtime/`) and `platform/` (core re-export layer).

- Path rewrites: `codegen_support::abi|emit` → `elephc_abi::…`,
  `codegen_support::platform|data_section|compile_php_version` → `elephc_core::…`,
  `types::PhpType|mixed_box_php_type|is_nullable_pointer_type` →
  `elephc_core::value_model::…`, `types::call_args::regular|required_param_count` →
  `elephc_core::builtin_semantics::…`, `func_args::` → `elephc_core::func_args::`,
  `parser|names|span|lexer` → `elephc_chopper::syntax::…`, moved self-refs → `crate::`.
- `wrappers/fiber.rs` needed 3 fiber-offset consts + `exception_guards::{guard,unguard}`
  from the non-moved `runtime/`: 5 fn-pointer hooks in
  `elephc_codegen_support::runtime_hooks`, installed by root `prelude_hooks.rs`.
- `sentinels.rs` moved; its repo-lint tests (scan root `src/`) relocated to root
  `src/codegen_support/sentinels_lint_tests.rs`.
- Root `codegen_support/mod.rs` re-exports all moved modules
  (`pub use elephc_codegen_support::…`), so `crate::codegen_support::…` paths keep
  resolving. Crate registered in root `Cargo.toml` (members, default-members,
  workspace dep `=0.27.13`, `registered`).

## Step 23 — codegen_support leaf emitters into `elephc-codegen-support`

Moved from `src/codegen_support/` into `crates/elephc-codegen-support/src/`:
`apm_init.rs`, `curl.rs`, `hash_crypto.rs`, `iconv_bridge.rs`, `phar_stream.rs`,
`tls.rs`, `try_handlers.rs`. Root `codegen_support/mod.rs` re-exports them
(`pub use elephc_codegen_support::…`).

- Real code edges were tiny: only `abi`/`emit` (→ `elephc_abi`), `platform::Arch`
  (→ `elephc_core`), self-refs `sentinels`/`hash_crypto` (→ `crate::`), plus ONE
  runtime edge: `curl.rs` walked `runtime::curl_abi_slots()`.
- That edge is covered by a 6th fn-pointer hook,
  `runtime_hooks::curl_abi_slots: fn() -> &'static [(&'static str, &'static str)]`,
  installed in root `prelude_hooks.rs` with
  `crate::codegen_support::runtime::curl_abi_slots` (the `CURL_ABI_SLOTS` table
  itself stays in `runtime/curl/slots.rs` because ~10 `runtime/curl/*` emitters
  import it via `super::slots::…`).
- `phar_stream.rs` pulls `elephc_phar`, `flate2`, `bzip2-rs` (compile-time phar://
  reads) — added to the crate's `[dependencies]`.
- `pub(crate)` → `pub` sweep in the moved files. Crate tests: 16 (was 14).

## Step 24 — source_method_adapters, declaration_order, interface_wrappers, throwable_layout

Moved into `crates/elephc-codegen-support/src/` (1.9k lines total). Rewrites:
`parser::` → `elephc_chopper::syntax::parser::`, `names::` → chopper,
`types::{ClassInfo,InterfaceInfo}` → `elephc_core::class_schema`, `PhpType`/
`mixed_box_php_type` → `elephc_core::value_model`, `func_args::` →
`elephc_core::func_args`, cross-refs `super::program_usage|dynamic_new|
value_boxing|source_method_adapters` → `crate::…`.
- `sig_collects_optional_arg_count` moved from root `func_args` into
  `elephc_core::func_args` (root re-exports it; needs
  `builtin_semantics::regular_param_count`, already in core).
- `throwable_layout.rs`'s test (needs `types::check`) relocated to root
  `src/codegen_support/throwable_layout_tests.rs` (oracle pattern).
- Crate tests: 25 -> 40.

## Step 25 — constant catalogs + prescan

`types/{predefined,pcntl,iconv}_constants.rs` (213 lines, pure catalogs) moved to
`elephc-core`; root `types/mod.rs` re-exports (`pub(crate) use elephc_core::…`;
`iconv_constants` re-export dropped — no root users left). `elephc-core` gains
`elephc-pcntl` dep (pcntl catalog tables).
`codegen_support/prescan.rs` moved to `elephc-codegen-support` (web_prelude →
`elephc_preludes::web_prelude`, new crate dep; compile_php_version /
compile_is_web_sapi → `elephc_core::compile_context`); its tests (need
`synthetic_class`, `types::pcntl_constants`) relocated to root
`src/codegen_support/prescan_tests.rs`.

## Step 26 — ini helpers + compilation_context into `elephc-core`

`is_ini_space`, `ini_digit_value`, `ini_scanner_value`, `parse_ini_quantity`
extracted from root `src/opcache/directives.rs` into `elephc_core::ini_overrides`
(directives.rs re-exports them — NOTE: directives.rs is `#[path]`-included
verbatim by `elephc-magician`, which therefore gained an `elephc-core` dep).
`MAX_TIMEOUT_SECONDS` moved to `elephc_core::abi_consts` (runtime time_limit.rs
re-exports). `codegen_support/compilation_context.rs` (812 lines, compile-state)
moved to `elephc-core` as `compilation_context`; root `codegen_support/mod.rs`
does `pub use elephc_core::compilation_context;` so all
`codegen_support::compilation_context::*` / `codegen_support::compile_*` paths
keep resolving. Core tests: 75 -> 87.

## Step 27 — reflection, emitted_classes, runtime_features

Moved into `elephc-codegen-support` (2.3k lines). Rewrites: `ir::` →
`elephc_ir`, `names|parser|lexer|span` → `elephc_chopper::syntax::…`,
`types::{AttrKey,AttrArgValue,AttrArgEntry,ClassInfo,collect_attribute_*}` →
`elephc_core::class_schema`, `FunctionSig` → `elephc_core::builtin_semantics`,
`types::checker::core_attributes::flags` → `elephc_builtin_contract::core_attribute_flags`,
`synthetic_class`/`filter_prelude` → `elephc_preludes::…`, cross-refs
`super::program_usage|dynamic_new|reflection|collect_emitted_class_names` → `crate::…`.
- ONE new runtime hook: `runtime_hooks::eval_runtime_bridge_libraries`
  (7th), installed with `builtins::registry::eval_runtime_bridge_libraries`.
- `runtime_features.rs`'s 24 tests (need `name_resolver::resolve` +
  `types::check_with_target`) relocated to root
  `src/codegen_support/runtime_features_tests.rs`; the `#[cfg(test)]` helper
  `runtime_features_for_program` now calls the public
  `runtime_features_for_program_and_classes_opt(.., None)` from the root test.
- Crate tests: 40 -> 43.

## Step 28 — callable_dispatch (8th hook)

`codegen_support/callable_dispatch.rs` moved to `elephc-codegen-support`.
`builtins::registry::lookup` + `BuiltinCallablePolicy` matching stayed root-side:
new hook `runtime_hooks::builtin_wrapper_supported_at_arity` (8th), installed in
`prelude_hooks.rs` with a local `builtin_wrapper_supported_at_arity_impl`.
Other rewrites: `types::{callable_wrapper_sig,FunctionSig}` → core
builtin_semantics, `PhpType` → value_model,
`types::signatures::variadic_storage_accepts_named_entries` → core,
`runtime_features` → `crate::`, abi/emit/platform/data_section mapped.

## Step 29 — cdylib module (176K) into elephc-codegen-support

`codegen_support/cdylib.rs` + `cdylib/{apm,boundary,lifecycle,owned_string,phpext}.rs`
moved. `ELEPHC_ABI_VERSION` const moved to `elephc_core::exports` (root
`exports/header.rs` re-exports). `ExportedFunction`/`is_string_return_signature`
already in core. Two new hooks (9th/10th): `emit_lazy_stack_limit_init`,
`emit_stack_limit_init_call` (from `codegen::stack_guard`), installed in
`prelude_hooks.rs`. The inline test mod and `c_entry_tests.rs` (need
`codegen::generate_runtime_with_features`, `runtime::emit_runtime_data_fixed`)
relocated to root `src/codegen_support/{cdylib_tests,c_entry_tests}.rs`.

## Step 30 — magic_constants -> elephc-core, php_profile -> elephc-preludes

- `src/magic_constants/` (2.2k) moved to `elephc-core`; root `lib.rs` does
  `pub use elephc_core::magic_constants;`. Rewrites: parser/names/lexer/span ->
  `elephc_chopper::syntax::…`, `compiler_stack` -> chopper, `compile_php_version`
  -> `crate::compile_context::…`. Two root fns moved to `elephc_core::exports`:
  `is_export_attribute_segment`, `attributes_mark_export`. ONE new core hook:
  `elephc_core::hooks::split_written_instantiation` (installed in
  `prelude_hooks.rs` with `crate::generics::split_written_instantiation`).
- `src/php_profile/` (1.9k) moved to `elephc-preludes` (new dep serde_json);
  `opcache_prelude::detect` -> `prelude_detect as detect`; errors ->
  `elephc_core::errors`. Root: `pub use elephc_preludes::php_profile;`.
- Core tests: 87 -> 92; preludes: 74 -> 133.

## Step 31 — new crate `elephc-resolver`

`src/resolver/` (5.4k, the name-resolution pass) moved to
`crates/elephc-resolver/src/resolver/`; root `lib.rs` does
`pub use elephc_resolver::resolver;` (inner module, so `crate::resolver::…`
paths keep resolving). Deps: elephc-core, elephc-chopper, elephc-preludes
(`source::finalize_physical_program` lives in preludes, not chopper).
Registered in root Cargo.toml (members, default-members,
`[workspace.dependencies]` `=0.27.13`, `registered`, root `[dependencies]`).

## Step 32 — opcache module -> elephc-core

`src/opcache/` (3.5k, zero `crate::` code edges) moved to
`crates/elephc-core/src/opcache/`; root `lib.rs` does `pub use elephc_core::opcache;`.
- `directives.rs`'s ini re-export became `pub use elephc_core::ini_overrides::…`;
  core lib.rs gained `extern crate self as elephc_core;` so the SAME file compiles
  both inside core and inside `elephc-magician`, which `#[path]`-includes
  `opcache/{directives,state,rt_status_keys}.rs` (4 files, magician already deps
  on elephc-core since step 26; #[path] prefixes updated, incl. the depth-4 one
  under `src/ffi/`).
- Core tests: 92 -> 143.

## Step 33 — intl extension surface -> elephc-preludes

`src/intl/` (9.2k) moved to `crates/elephc-preludes/src/intl/`; root
`pub use elephc_preludes::intl;`. Rewrites: synthetic_class/prelude_prune stay
local (crate::), parser/names/lexer/span -> chopper, codegen_support::platform /
compile_target / set_compile_target -> `elephc_core::{platform,compile_context}`,
`optimize::reachability::PreludeInventory` -> `elephc_core::prelude_inventory`,
`runtime::data::NOT_SERIALIZABLE_INTL_CLASSES` const moved to
`elephc_core::prelude_inventory` (runtime re-exports). Three intl tests hit
`elephc_core::hooks` (previously satisfied process-wide by the root test binary);
preludes gained `#[cfg(test)] install_test_hooks()` (contract-based stubs) called
at the top of those tests. Preludes tests: 133 -> 139.

## Step 34 — strict_php -> elephc-core; name_resolver -> elephc-resolver

- `src/strict_php/` (201 lines) moved to `elephc-core` (only `SourceMode` from
  chopper needed); root `pub use elephc_core::strict_php;`. Core tests 143 -> 147.
- `src/name_resolver/` (3.8k) moved to `crates/elephc-resolver/src/name_resolver/`
  (new dep elephc-builtin-contract); root `pub use elephc_resolver::name_resolver;`.
  Two new core hooks installed in `prelude_hooks.rs`:
  `canonical_builtin_function_name`, `strict_php_hidden_builtin_for_profile`
  (from `types::checker::builtins`); root's `is_supported_builtin_function` became
  cfg(test)-only in catalog.rs, resolver spells `Bindings` locally.
  `shared/tz` embed declared in resolver's `[package.metadata.elephc]` inputs.
  name_resolver's 3 tests (need `optimize::fold_constants_for_target`) relocated to
  root `src/name_resolver_oracle_tests.rs`.

## Step 35 — opcache_prelude + autoload -> elephc-resolver

`src/opcache_prelude/` (4.1k) and `src/autoload/` moved to `elephc-resolver`
(new deps: elephc-builtin-contract, serde_json); root re-exports both modules.
All cross-crate edges mapped to elephc_core / elephc_chopper / elephc_preludes;
`builtin_class_like_names()` became `elephc_builtin_contract::classes().iter().map(|c| c.name)`
and the root fn is now cfg(test)-only. Hook-dependent tests relocated to root
(`src/opcache_prelude_tests.rs` + `src/opcache_prelude_tests/`,
`src/autoload_prelude_probe_tests.rs`, inline mods in `src/resolver_oracle_tests.rs`);
crate submodules made `pub` so the root oracle facade can glob-import them.

## Step 36 — Emit enum -> elephc-core; runtime_cache -> elephc-codegen-support

- `Emit` (4-variant artifact enum) moved from `src/codegen/mod.rs` to
  `elephc_core::emit`; codegen re-exports it (`pub use elephc_core::emit::Emit`).
- `src/runtime_cache/` (1.8k) moved to `elephc-codegen-support`; root
  `pub use elephc_codegen_support::runtime_cache;`. Two new runtime_hooks:
  `assemble_runtime_file` (linker) and `generate_runtime_with_features_mode`
  (codegen_support::driver_support), installed in `prelude_hooks.rs`.
  New deps fs2/libc; new build.rs provides ELEPHC_RUNTIME_BUILD_ID from a src hash.
  Tests relocated to root `src/runtime_cache_tests.rs`; helper fns made pub.

## Step 37 — native_deps -> elephc-core

`src/native_deps/` (6.8k) moved to `crates/elephc-core/src/native_deps/`
(merged over the pre-existing error/project partial extraction from 9c531e188);
root `pub use elephc_core::native_deps;`. Only external edge was
`codegen_support::platform` -> `elephc_core::platform`. New core deps:
ureq, sha2, flate2, tar, fs2, toml_edit, lzma-rs, libc. Tests reading
`examples/` now use `../../examples` from the crate manifest dir.
Core tests: 147 -> 295.

## Step 38 — linker + link_plan + link_planning + bundles -> elephc-codegen-support

`src/linker/` (8.5k), `src/link_plan.rs`, `src/link_planning.rs`, `src/bundles/`
(2.6k) moved to `elephc-codegen-support`; root re-exports all four. Edges mapped:
errors::sink -> core, codegen/codegen_support::platform -> core::platform,
codegen::Emit -> core::emit, native_deps -> core::native_deps, runtime_cache ->
crate-local, fast_hash -> core. `TargetToolchain` trait moved to core::platform
(impl stays in root behind the new `host_has_native_aarch64_toolchain` hook).
New crate deps: object, elephc-monitoring-contract, sha2, serde, serde_json, tar,
ureq, memchr, toml; dev-deps rustls/rustls-pemfile; build.rs also mirrors
release/bridge-bundles.json into OUT_DIR. Repo-integration tests (CI workflow
reads, fixtures, thread-locals) relocated to root `src/codegen_support_oracle_tests.rs`;
many linker helpers/consts made pub or un-gated from cfg(test).

## Step 39 — conditional + docblock + goto_lowering + func_args -> elephc-core

`src/conditional/` (798), `src/docblock.rs` + `src/docblock/` (722) and
`src/goto_lowering.rs` + `src/goto_lowering/` (1559) moved to
`crates/elephc-core/src/` as top-level mods (placed in core rather than chopper
because core already depends on chopper — the reverse would be a cycle).
`src/func_args/` (1653) merged into core's pre-existing `func_args.rs`, now
`crates/elephc-core/src/func_args/{mod,build,walk}.rs`; the 8 ABI items of the
old core func_args.rs (HIDDEN_ARGS_PARAM & co, sig_* predicates,
static_assoc_spread_*) are re-defined in the merged mod.rs. Root re-exports:
`pub use elephc_core::{conditional, docblock, goto_lowering, func_args};`.
Rewrites: `crate::syntax::*` -> `elephc_chopper::syntax::*`,
`crate::{errors,magic_constants,termination}` -> `crate::*` inside core,
`crate::{parser,names,span,source,lexer,compiler_stack}` in func_args ->
`elephc_chopper::syntax::*`. New core dep: elephc-generics (docblock delegates
`strip_comment_markers`/`strip_template_tag`). Core tests: 295 -> 353.

## Step 40 — timings + source_map -> elephc-core

`src/timings.rs` (544) and `src/source_map.rs` (726) moved to
`crates/elephc-core/src/`; root `pub(crate) use elephc_core::{timings, source_map};`.
timings only touched core-internal mods (errors/progress/terminal_style), so its
`pub(crate)` items became `pub`. source_map's single root edge
`pipeline::write_artifact` (the staged symlink-safe write, issue #888) became the
new `elephc_core::hooks::write_artifact` fn-pointer hook, installed in
`prelude_hooks.rs` from `crate::pipeline::write_artifact`; the one
hook-dependent unit test installs a plain `fs::write` locally. Core tests:
353 -> 377.

## Step 41 — assertions -> elephc-resolver, phpinfo_table -> elephc-codegen-support, pgsql_legacy_names -> elephc-preludes

`src/assertions.rs` (140) moved to `crates/elephc-resolver/src/assertions.rs`
(new resolver dep: elephc-codegen-support; no cycle — nothing else depends on
resolver). Root `pub use elephc_resolver::assertions;`. Rewrites:
`crate::{names,parser,span,lexer}` -> `elephc_chopper::syntax::*`,
`crate::magic_constants` -> `elephc_core::magic_constants`,
`crate::codegen_support::startup_assertion_values` ->
`elephc_core::compilation_context::startup_assertion_values`,
`AssertionGuard` made pub. Its 3 hook-dependent tests (name_resolver needs
`split_written_instantiation`) relocated to root `src/assertions_oracle_tests.rs`.
`src/phpinfo_table.rs` (162) moved to elephc-codegen-support (root
`pub(crate) use elephc_codegen_support::phpinfo_table;`); its
`crate::compile_*`/`crate::loaded_extension_names`/etc. calls now point at
`elephc_core::{compile_context, compilation_context, ini_overrides}`.
`src/pgsql_legacy_names.rs` (49) moved to elephc-preludes (it needs
`pgsql_prelude::legacy`); root `pub(crate) use elephc_preludes::pgsql_legacy_names;`.
Orphaned `src/string_bytes.rs` (re-export shadowed by
`pub use elephc_chopper::syntax::string_bytes;`) deleted. Two imports dropped
from root `codegen_support/mod.rs` after the phpinfo_table move.

## Step 42 — numeric_string -> elephc-core

`src/numeric_string.rs` (171) moved to `crates/elephc-core/src/numeric_string.rs`;
root `pub(crate) use elephc_core::numeric_string;`. Pure leaf (std-only, no
`crate::` edges); `pub(crate)` items made `pub` so root `types`/`optimize`/
`ir_lower` callers keep resolving. Core tests: 377 -> 380.

## Step 43 — global_decls -> elephc-core

`src/global_decls.rs` (533) moved to `crates/elephc-core/src/global_decls.rs`;
root `pub(crate) use elephc_core::global_decls;`. Only chopper edges
(`parser::ast`, `span`), rewritten to `elephc_chopper::syntax::*`; the
`ir_lower`/`types` mentions were doc comments. `pub(crate)` fns made `pub`.

## Step 44 — escaped_bytes + debug_info -> elephc-core

The pure assembler-string escaper `escaped_bytes` moved to
`crates/elephc-core/src/asm_escape.rs` (root runtime re-exports it from
`codegen_support::runtime::data::instanceof`). `src/debug_info.rs` (438)
moved to `crates/elephc-core/src/debug_info.rs`; root
`pub(crate) use elephc_core::debug_info;`. Its two root edges became
core-local: `codegen::platform::Platform` -> `crate::platform::Platform`,
the instanceof escaper -> `crate::asm_escape::escaped_bytes`.
Core tests: 380 -> 387.

## Step 45 — codegen_support::platform toolchain -> elephc-core::platform

`platform.rs` became `platform/mod.rs` in elephc-core with a new
`platform::toolchain` submodule hosting `host_has_native_aarch64_toolchain`
(made pub). Root `src/codegen_support/platform/` is now a re-export shim
(`elephc_core::platform::{…}`, `linux_transform`, `toolchain::*`); target.rs
was a pure re-export and was deleted. Core tests: 387.

## Step 46 — probe_key -> elephc-core

`src/probe_key.rs` (127) moved to `crates/elephc-core/src/probe_key.rs`; root
`pub(crate) use elephc_core::probe_key;`. Only real edge was
`errors::sink` (already core); it needs `elephc_probe::handshake::KEY_LEN`, so
core gained an elephc-probe dep (probe depends only on libc — no cycle).
Core tests: 387 -> 390.

## Step 47 — static_spread + width types + scope names -> elephc-core (generics prereqs)

Prereqs for moving `generics` out of the root SCC, all pure moves into
elephc-core with root re-exports keeping `crate::…` paths:
- `types/call_args/static_spread.rs` (346) -> `core::func_args::static_spread`
  (only chopper + core::func_args edges); `types::call_args` re-exports the
  three items from there.
- `width_type_from_name` / `width_spelling_hint` / `width_type_from_type_expr`
  -> `core::ffi_types`; `types/mod.rs` re-exports them from there.
- New `core::scope_names` hosting `TOP_LEVEL_SCOPE`, `CLOSURE_SCOPE_SEPARATOR`,
  `nested_loop_storage_scope`, `loop_storage_scope_is_within` (were in
  `types/mod.rs`); root `types` re-exports. Core tests: 390 -> 399.

## Step 48 — generics -> elephc-resolver (trait-based CheckResult boundary)

`src/generics.rs` + `src/generics/` (5.9k) moved to `crates/elephc-resolver/src/generics*`;
root `pub use elephc_resolver::generics;`. The `types::CheckResult`/`ClassInfo`
boundary became traits: `elephc_resolver::generics::GenericCheckResult`
(implemented for `types::CheckResult` in root `types/result.rs`) and
`elephc_core::class_schema::GenericClassInfo` (implemented for `ClassInfo` in
core). `monomorphize` is now generic over `R: GenericCheckResult`.
Pure edges moved to core instead of hooks: `expand_static_assoc_spread_args`
(step 47 static_spread), `width_type_from_type_expr`, scope spelling. Core
walker `walk_*` fns relaxed to `P: Pass + ?Sized` for `&mut dyn Pass`.
Resolver gained elephc-generics dep. Root-dependent tests (checker/optimizer
calls) relocated to root `src/generics_oracle_tests.rs`.

## Step 48b — drop two hooks made redundant by co-location

After step 48/45, two core hooks had in-crate implementations available:
`name_resolver::generic_calls` now calls `crate::generics::split_written_instantiation`
directly (both live in elephc-resolver; the core hook stays for
`core::magic_constants::walker`), and `core::platform`'s `TargetToolchain`
calls `core::platform::toolchain::host_has_native_aarch64_toolchain` directly,
so the hook and its `prelude_hooks` install were removed. Fixes the
aarch64 integration tests that panicked with "hook used before installed".

## Step 48c — integration tests install root hooks via #[ctor]

The sharded aarch64 nextest jobs run `tests/integration.rs` in-process, and its
suites call extracted crates (`name_resolver`, preludes, core walker) that read
fn-pointer hooks — panicking with "hook used before installed". The single
integration target now installs them once per process via a `#[ctor]`
(`ctor` dev-dep) calling `elephc::prelude_hooks::install_prelude_hooks()`;
`prelude_hooks` is now `#[doc(hidden)] pub`.

## Step 48d — split_written_instantiation -> elephc-generics (hook removed)

`instantiated_type` / `decode_instantiated_type` / the memo /
`split_written_instantiation` moved from resolver's `generics` to
`elephc-generics` (new chopper dep; no cycle), so `elephc-core`'s
magic-constants walker calls `elephc_generics::split_written_instantiation`
directly and the `split_written_instantiation` hook is gone entirely
(resolver re-exports the fns, so `crate::generics::…` paths are unchanged).
This removes the last hook an in-process integration test could hit without
the root crate installed.

## Step 48e — #[ctor] hook install in every [[test]] target

The aarch64 nextest shards run the `codegen_tests_*` / `phpext_tests` / …
archives, whose in-process suites call extracted crates that read fn-pointer
hooks. `tests/support/hooks_ctor.rs` (a `#[ctor::ctor]` calling
`elephc::prelude_hooks::install_prelude_hooks()`) is now mounted at the root of
every `[[test]]` target, so hooks are installed once per test process.

## Step 48f — substitute_file_and_scope_constants hook removed + ctor in the lib tests

`substitute_file_and_scope_constants` lives in core's `magic_constants`, so the
two preludes call sites now call it directly and the hook is gone. The
Non-Codegen shards run the root *lib* test binary, so `src/lib.rs` also got a
`#[cfg(test)] #[ctor::ctor]` installing the hooks.

## Step 49 — shard-environment fixes: source-tree locator + validator counter

- `linker::locator::compiler_source_tree()` now walks up from
  `CARGO_MANIFEST_DIR` to the workspace root (the crate moved under `crates/`,
  so the manifest dir is no longer the root). Fixes the oracle tests and the
  published-bundle fallback in the aarch64 shard runners.
- `elephc-ir`'s `validate_function` call counter is no longer `#[cfg(test)]`:
  as a dependency the crate is never compiled with cfg(test), so the root's
  driver tests saw 0 validations.

## Step 50 — uri_prelude_reflection moves to elephc-resolver

`src/uri_prelude_reflection.rs` → `crates/elephc-resolver/src/uri_prelude_reflection.rs`,
generic over `R: GenericCheckResult + ?Sized` (uses `crate::generics::GenericCheckResult`
and `elephc_preludes::synthetic_class::*`). Root re-exports it via
`pub use elephc_resolver::uri_prelude_reflection;`.

## Step 51 — eval_aot moves to elephc-resolver

`src/eval_aot.rs` + `src/eval_aot/` → `crates/elephc-resolver/src/eval_aot{,.rs}`
(4 890 lines). Root re-exports it via `pub use elephc_resolver::eval_aot;`.

Root-type edges resolved:

- `parser`/`span`/`names`/`lexer`/`source` → `elephc_chopper::syntax::*`;
  `goto_lowering`, `magic_constants`, `strict_php`, `func_args` → `elephc_core::*`.
- `types::call_args::has_named_args` → `elephc_core::func_args::has_named_args`;
  `regular_param_count` → `elephc_core::builtin_semantics::regular_param_count`.
- `types::call_args::plan_call_args` → new hook
  `elephc_core::hooks::plan_call_args_projected` returning a core-defined
  `PlannedCallArgs { normalized, has_spread }` projection (installed in
  `prelude_hooks.rs`); the three call sites only needed those two fields.
- `types::builtin_call_sig` moved to `elephc_core::builtin_semantics`
  (registry lookup via the existing `builtin_function_sig` hook + the
  compiler-resident construct table, with new `sig_fixed`/`sig_optional`/
  `sig_variadic`/`sig_make`/`sig_int_lit` constructors). Root's
  `types::signatures::builtin_call_sig` now delegates to core.
- `strict_php_hidden_builtin_for_profile` call sites → existing hook.

## Step 52 — builtin_type_bodies moves to elephc-preludes

`types/checker/builtin_types/calendar/bodies.rs`, `datetime/bodies.rs` and
`timezone_ids.rs` → `crates/elephc-preludes/src/builtin_type_bodies/` (calendar_bodies,
datetime_bodies, timezone_ids; ~6 900 lines). They only depend on the parser (chopper)
and `synthetic_class` (preludes). Root keeps the paths alive through private `use`
re-exports in `builtin_types/mod.rs`, `calendar.rs` and `datetime.rs`. The two
`#[cfg(test)]` items used by root tests (`TIMEZONE_IDENTIFIERS_ARRAY`,
`datetime_bodies::list_identifiers`) are no longer cfg-gated.

## Step 53 — codegen_support::runtime moves to elephc-codegen-support

`src/codegen_support/runtime/` (~296k lines, 1010 files) →
`crates/elephc-codegen-support/src/runtime/`. Root re-exports it via
`pub use elephc_codegen_support::runtime;`.

Path rewrites: `codegen_support::runtime::` → `crate::runtime::`, other
`codegen_support::` self-refs → `crate::`, `codegen_support::{abi,emit}` →
`elephc_abi::{abi,emit}` (also re-exported at the crate root), `platform` →
`elephc_core::platform`, `types::{ClassInfo,EnumInfo,InterfaceInfo,AttrArgValue,
builtin_classes::*,checker::REFLECTION_CLASS_NAMES}` → `elephc_core::class_schema`,
`types::{PhpType,is_nullable_pointer_type,param_binding::PROPERTY_REF_TYPE_*}` →
`elephc_core::value_model` (the PROPERTY_REF_TYPE_* consts moved to core),
`php_ext::prelude::{OBJECT_INTERFACE,DEBUG_INFO_METHOD,HANDLE_PROPERTY}` →
`elephc_core::builtin_names`.

New fn-pointer hooks in `runtime_hooks.rs` (installed by `prelude_hooks.rs`):
`eval_runtime_builtin_ids`, `runtime_builtin_spec_id`,
`all_supported_builtin_function_names`, `supported_builtin_function_names_for_profile`,
`generate_user_asm_from_ir`, `lower_source_at_for_target` (cfg(test)),
`enable_native_reference_validation`, `fixture_library_asm` (cfg(test)), plus
`generate_runtime_with_features{,_pic}` wrappers over the existing
`generate_runtime_with_features_mode` slot.

The 64 hook-dependent tests moved to root
`src/codegen_support/runtime_hook_oracle_tests.rs` (the crate's own test binary
never installs the root hooks); `data/throwable_previous`'s checker-dependent test
moved to `runtime_throwable_previous_tests.rs`. `elephc-reference` added as a
dependency, `elephc-mbstring` as a dev-dependency of the crate.

## Step 54 — driver_support moves to elephc-codegen-support

`src/codegen_support/driver_support.rs` → `crates/elephc-codegen-support/src/driver_support.rs`.
Its only root edges were codegen_support self-refs (abi/emit/platform/compile_php_version/
visibility/runtime_cache), all covered. Root re-exports it via
`pub use elephc_codegen_support::driver_support;` and keeps the `generate_runtime*`
re-exports pointing at it.

## Step 55 — types::traits moves to elephc-resolver

`src/types/traits.rs` + `src/types/traits/` (1 746 lines) →
`crates/elephc-resolver/src/types_traits{,.rs}`. Root keeps the path via
`pub use elephc_resolver::types_traits as traits;` in `types/mod.rs`.
The single SCC edge (`optimize::fold_constant_expression`, 2 call sites in
`types_traits/merge.rs`) became a new `elephc_core::hooks::fold_constant_expression`
fn-pointer slot installed by root `prelude_hooks`.

## Step 56 — types::checker::builtin_spl_classes moves to elephc-resolver

`src/types/checker/builtin_spl_classes/` (~10.5k lines) →
`crates/elephc-resolver/src/builtin_spl_classes/`. Root keeps the path via
`pub use elephc_resolver::builtin_spl_classes;` in `checker/mod.rs`.

Edges: `types::traits::` → `crate::types_traits` (step 55), `types::PhpType` →
core value_model, `InterfaceDeclInfo` moved to `elephc_core::class_schema`.
`patch.rs` stays in root (`types/checker/builtin_spl_classes_patch.rs`) because it
drives the root `Checker`; the 5 registry tests that call the
`fold_constant_expression` hook moved to root
`types/checker/builtin_spl_classes_oracle_tests.rs`.

### CI fix (post step 56)

`linker::bridges::TEST_ARCHIVE_SEARCH_DIRS` / `test_archive_search_dirs` were
`#[cfg(test)]` inside elephc-codegen-support, so the root oracle tests (which run
in the root binary, where the crate is not `cfg(test)`) silently lost their
installed search dirs. The slot is now always compiled, with a public
`set_test_archive_search_dirs()` setter used by `codegen_support_oracle_tests.rs`.

### CI fix (post step 56, repl host)

The REPL session host is built by re-invoking the `elephc` binary, whose hooks were
only installed lazily via the builtin registry or in `cfg(test)` ctors — the host
hit `check_file_with_mode` before any install. `main.rs` now calls
`prelude_hooks::install_prelude_hooks()` at startup.

### CI fixes (post step 56, shard fallout)

- `linker::inhouse::INSTRUCTIONS_PARSED` increment was `#[cfg(test)]` in
  elephc-codegen-support — un-gated (root oracle tests drive it cross-crate).
- `linker::bridges` test search-dirs slot: see above; plus
  `gmp_prelude::extern_declarations` made `pub` and the gmp oracle test now imports
  it from `gmp_prelude` (was `proc_prelude`, wrong count).
- `sentinels_lint_tests` now scans `crates/` as well as `src/` and skips the
  canonical `crates/elephc-codegen-support/src/sentinels.rs` plus itself.

## Step 57 — types::deferred_defaults + types::hydration move to elephc-resolver

`src/types/deferred_defaults.rs` and `src/types/hydration.rs` →
`crates/elephc-resolver/src/{deferred_defaults,hydration}.rs`. Root keeps the paths
via `pub use elephc_resolver::…` in `types/mod.rs`. Edges resolved:
`types::is_php_integer_array_key` → `elephc_chopper::syntax::call_args`,
`optimize::fold::float_key_is_silent` → new `elephc_core::hooks::float_key_is_silent`
slot. Also removed the orphaned `src/types/checker/builtin_spl_classes.rs`
(superseded by the resolver re-export in step 56).

## Step 58 — `optimize::fold` + `types::array_literals` → elephc-resolver
- Moved `src/optimize/fold.rs` + `src/optimize/fold/` (3060 lines) and `src/types/array_literals.rs` to `crates/elephc-resolver/src/{fold.rs,fold/,array_literals.rs}`; root re-exports via `pub(crate) use elephc_resolver::fold;` / `pub(crate) use elephc_resolver::array_literals;`.
- 12 new core hooks: `fold_block`, `try_prune_match_expr`, `fold_callable_body`, `builtin_registry_lookup_exists`, `fold_stmt`, `namespace_fallback_resolve_call`, `namespace_fallback_resolve_name`, `active_fold_target`, `active_fold_user_function_exists`, `active_target_guard_condition` (+ earlier `strict_php_hidden_builtin`, `is_php_visible_builtin_function_for_profile/target`); installed in `prelude_hooks.rs`; root `optimize::{control, namespace_fallbacks, target_guards}` modules and `control::{fold, switch}` made `pub(crate)`.
- Resolver gains a `#[cfg(test)] #[ctor::ctor]` installing stub defaults for all 17 hooks it can reach, so its own unit tests run standalone (`ctor` added to its dev-deps).

## Step 59 — `codegen::callable_reachability` → elephc-ir
- Moved `src/codegen/callable_reachability.rs` + `local_state.rs` + `sparse_tests.rs` (493 lines) to `crates/elephc-ir/src/callable_reachability*`; `crate::ir::` → `crate::`, `crate::names::` → `elephc_chopper::syntax::names::`; root `codegen/mod.rs` re-exports `pub(crate) use elephc_ir::callable_reachability;`; struct/methods made `pub`.

## Step 60 — `exports` → elephc-codegen-support
- Moved `src/exports.rs` + `src/exports/{header,safety}.rs` (1774 lines) to `crates/elephc-codegen-support/src/exports*`; root `pub use elephc_codegen_support::exports;`.
- `FunctionSig`/`PhpType` now imported from `elephc_core::builtin_semantics`/`value_model`; `crate::ir` → `elephc_ir`; `codegen::callable_reachability` → `elephc_ir::callable_reachability`.
- 4 new hooks: `phpext_signature_validate` (core hooks), `phpext_signature_runtime_supported`, `phpext_is_exported_class`, `phpext_is_allocation_helper` (codegen-support `runtime_hooks`, ir-typed); installed in `prelude_hooks.rs`.

## Step 61 — `superglobals` → elephc-preludes
- Moved `src/superglobals.rs` (280 lines) to `crates/elephc-preludes/src/superglobals.rs`; root `pub use elephc_preludes::superglobals;`.
- `crate::parser/lexer/span` → `elephc_chopper::syntax::*`; `crate::synthetic_class`/`crate::prelude_prune` resolve within preludes; `codegen_support::ini_overrides()` → `elephc_core::compilation_context::ini_overrides()`.

## Step 62 — `php_ext` → elephc-codegen-support
- Moved `src/php_ext/` (8639 lines) to `crates/elephc-codegen-support/src/php_ext/`; root `pub use elephc_codegen_support::php_ext;`.
- `crate::synthetic_class` → `elephc_preludes::synthetic_class`; `crate::native_deps` → `elephc_core::native_deps`; `crate::codegen_support::platform` → `crate::platform`; chopper/core rewrites; submodules made `pub`; `include_str!` paths in `headers.rs` adjusted (`../../shared` → `../../../../shared`); `toml_edit` added to codegen-support deps.
- `php_ext::prelude::sample_declarations` and its `tests` module un-gated (`#[doc(hidden)] pub`) so root parity tests still see them.
- CI hygiene: dropped unused `[workspace.dependencies]` entries (elephc-sysv/fileinfo/pgsql/proc) and switched root's direct `elephc-tidy` path dep to `workspace = true` — removes 5 "unused workspace dependency" warnings.

## Step 63 — `ir_passes` + `codegen::stack_numeric` → new crate elephc-ir-passes
- New workspace crate `crates/elephc-ir-passes` (deps: ir, core, chopper, abi, codegen-support, resolver, preludes, sha2). Moved `src/ir_passes/` (57833 lines) → `src/ir_passes/` and `src/codegen/stack_numeric{.rs,/}` (842+ lines) → `src/stack_numeric{.rs,/}`; root re-exports `pub use elephc_ir_passes::ir_passes;` and `codegen/mod.rs` does `pub(crate) use elephc_ir_passes::stack_numeric;`.
- Rewrites: `crate::ir::` → `elephc_ir::`, `crate::codegen::platform` → `elephc_core::platform`, `crate::codegen::stack_numeric` → `crate::stack_numeric`, `crate::codegen_support::` → `elephc_codegen_support::`, `crate::types::{PhpType,FunctionSig}` → core, `crate::eval_aot/optimize::fold/generics` → `elephc_resolver::…`, `crate::ftp_prelude` → `elephc_preludes::`, chopper/core path rewrites; visibility widened (`pub(crate)`/`pub(super)`/`pub(in …)` → `pub`).
- 12 hook/lowering-dependent test files relocated to root `src/ir_passes_oracle_tests/` (`#[cfg(test)] mod ir_passes_oracle_tests;`); `include_str!` paths adjusted; `codegen::{frame,context,shared_state}` items widened to `pub(crate)` for them.
- ir-passes gets a `#[cfg(test)] #[ctor::ctor]` installing a variadic `set_runtime_fn_arity_hook` stub; `FrameCells::contains_local` un-gated (`#[doc(hidden)]`).
- codegen-support declares `[package.metadata.elephc] inputs = ["../../shared/zend"]` (php_ext headers embed it since step 62).
- Fixed 13 new `private_interfaces` warnings by making `Plan`, `CallTargetResolver`, `Rewrites`, `TailSite`, `Proof`, `HtmlQuotePolicy`, `LocalSlotAnalysis`, `ReturnOwnershipStatus` pub/pub(crate).

## Step 63b — CI warning-gate fixes
- `php_ext::prelude::tests` module gets `#[allow(dead_code)]` (its helpers are only called from `#[test]` fns, stripped in non-test builds).
- `optimize::Effect` made `pub(crate)` (fixes `private_interfaces` on `callable_target_effect`).
- `php_ext/headers.rs` `include_str!` switched to `concat!(env!("CARGO_MANIFEST_DIR"), "/../../shared/zend/…")` so the packaged-crate dry run resolves (fixes "Crate package dry run").

## Step 64 — `types::{call_args, warnings, param_binding, object_operators, dynamic_params}` → elephc-core
- Moved 5 leaf modules (~4.5k lines) to `crates/elephc-core/src/`; root `types/mod.rs` re-exports them (`pub(crate) use elephc_core::…`).
- `crate::types::{FunctionSig,PhpType,ClassInfo}` → `crate::builtin_semantics/value_model/class_schema`; chopper path rewrites; `pub(crate)`/`pub(super)`/`pub(in …)` → `pub`.
- 1 new core hook `builtin_classes_has_native_dimensions` (installed in `prelude_hooks.rs`) for the `types::builtin_classes` edge in `param_binding::native_selections`.

## Step 65 — more `types` leaves → elephc-core
- Moved `defined`, `ffi`, `array_storage`, `array_keys`, `builtin_classes`, `method_order`, `signatures`, `schema`, `return_alias` (~4.7k lines) to `crates/elephc-core/src/`; root `types/mod.rs` re-exports them. `result.rs` STAYS in root (it holds the `check*` entry points calling the checker — the SCC keystone).
- core now re-exports `pub use elephc_generics as generics;`; 5 new core hooks: `compiler_only_builtin`, `builtin_registry_first_class_callable_sig`, `builtin_registry_function_sig`, `builtin_result_is_proven_independent`, `builtin_lookup_or_callback_param` (installed in `prelude_hooks.rs`).
- Hook/checker-dependent test modules relocated to root: `src/builtin_classes_oracle_tests.rs`, `src/signatures_oracle_tests.rs`, `src/return_alias_oracle_tests.rs`.

## Step 66 — `init` + `doctor` → elephc-codegen-support
- Moved `src/init.rs` + `src/doctor.rs` to codegen-support (only terminal_style/platform deps); root re-exports `pub(crate) use elephc_codegen_support::{init, doctor};`. `entry` stays in root (CLI dispatcher coupled to cli/pipeline/repl).

## Step 66b — CI gates: warning cleanup + packaged-crate embed fix
- `entry.rs` restored untouched after the reverted move; its 4 ini/monitoring helpers made `pub(crate)` (fixes `private_interfaces` vs `CliConfig`); dropped the now-unused `assertion_startup_diagnostics` shim re-export.
- `php_ext/headers.rs` no longer `include_str!`s `../../shared/zend` (a packaged sub-crate can't embed outside its dir — broke "Crate package dry run"): 3 new core hooks `phpext_abi_header`/`phpext_macros_header`/`phpext_header_names`, with the `include_str!` consts moved to root `src/phpext/embedded_headers.rs` (root package includes `/shared/zend/**`), installed in `prelude_hooks.rs`; header tests moved to `src/php_ext_headers_oracle_tests.rs`; `inputs` metadata removed from codegen-support.

## Step 66c — docs/audit scripts follow `signatures.rs` into elephc-core
- `scripts/docs/elephc_builtins/render.py` default `sig_file` and `scripts/audit_builtin_eir_boundary.py` required-absence path updated to `crates/elephc-core/src/signatures.rs` (fixes the "Builtins docs generation" gate).

## Step 66d — preludes test-hook stubs
- elephc-preludes gains a `#[cfg(test)] #[ctor::ctor]` installing default stubs for all 33 core hooks its sources can reach (fixes aarch64 shard panics in `superglobals::tests` hitting unset `builtin_function_sig` under the archive's feature set).

## Step 66e — codegen-support test-hook stubs
- elephc-codegen-support gains a `#[cfg(test)] #[ctor::ctor]` installing default stubs for the 18 core/runtime hooks its sources can reach (same archive-feature shard risk as preludes).

## Step 67 — `types::result` scindé : `CheckResult` & co → elephc-core
- `src/types/result.rs` split: data structs (`CheckResult`, `PromotableArrays`, `ThrowAccessInfo`, `ArrayPushPropertyPlan`, …) moved to `crates/elephc-core/src/check_result.rs`; the `check*` entry fns stay in root (they call `checker`). Root re-exports via `pub use elephc_core::check_result::*`.
- `PromotableCloneRequest` moved to elephc-generics (plain data struct) so core can name it; resolver re-exports it. `impl GenericCheckResult for CheckResult` moved to resolver (orphan rule). Local `Bindings` alias in core (resolver's `Bindings = Vec<(String, TypeExpr)>` differs from elephc-generics').

## Step 68 — `CheckerAccess` trait (checker reachable as `&mut dyn`)

- `FnDecl` moved to `elephc-core` (`crates/elephc-core/src/fn_decl.rs`), re-exported `pub(crate)` from `types::checker`.
- New trait `elephc_resolver::checker_access::CheckerAccess` (~95 members: field getters incl. `*_mut` variants, ~70 checker methods, plus `null_probe_env`, `record_property_unset_destination`, `mutation_targets_scope_dynamic_name`, `record_scope_dynamic_mutation`, `record_clone_override_destination`, `set_strict_types`, `set_internal_callback_binding`, `with_callback_binding`).
- `impl CheckerAccess for Checker` generated in `src/types/checker/mod.rs`; all `checker: &mut Checker` params under `types/checker/builtins/**`, `types/checker/spl.rs` and `src/builtins/**` (incl. `BuiltinCheckCtx.checker`) converted to `&mut dyn CheckerAccess`; field accesses routed through the trait getters. Inherent `with_internal_callback_binding`/`with_weak_param_binding` removed (superseded by `with_callback_binding`).

## Step 69 — new crate `elephc-builtins` (builtins hub + checker builtin dispatch)

- `src/builtins/` → `crates/elephc-builtins/src/` (registry, spec, semantics, docs, convert, requirements, macros, all area leaves); `src/types/checker/builtins/` → `crates/elephc-builtins/src/checker_builtins/`. Root shims: `src/builtins.rs` = `pub use elephc_builtins::*;`, `types::checker::builtins` = re-export alias.
- `parity_tests.rs` → root `src/builtins_parity_oracle_tests.rs` (oracle pattern).
- Path rewrites to crate paths (core/chopper/ir/preludes/resolver/codegen-support); `crate::prelude_hooks::install_prelude_hooks()` → new core hook slot `elephc_core::hooks::install_prelude_hooks` (installed by root `prelude_hooks`).
- Pure helpers moved to `elephc-core`: `normalize_union_members`, `single_object_class_name`, `is_generic_array_hint`, `specialize_generic_array_param_hint` (value_model), `is_stdclass`, `visibility_label`, `declared_method_param_flags`, `callable_sig_for_declared_params` (class_schema), `deprecated_constant_message` (predefined_constants), `format_fixed_or_range_arity` (errors), `expr_contains_nullsafe_member`/`reference_receiver_uses_nullsafe` (value_model). Root keeps thin `impl Checker` wrappers where `Self::` call sites remain; the inherent `impl Checker` block (require_builtin_library…) moved back to root.
- `builtin!`/`eir_runtime_lowering!`/`core_builtin_home` are `#[macro_export]` in the new crate (`$crate::ir` via `pub use elephc_ir as ir`). Two `#[cfg(test)]`-gated catalog fns made unconditional for cross-crate test use. New crate has a `#[ctor::ctor]` stub for the prelude-hooks slot.

## Step 70 — pure AST probes → `elephc-core::ast_probe`

- New `crates/elephc-core/src/ast_probe.rs` hosts the root-independent probes: `visit_constant_reads`, `visit_direct_children`, `expand_static_call_spread_args`, `expand_static_indexed_spread_args`, `body_contains_eval_call`, `stmt_contains_eval_call`, `expr_contains_eval_call` (+`is_eval_call_name`, `instance_of_target_contains_eval_call`, `callable_target_contains_eval_call`), `body_contains_yield`, `stmt_contains_yield`, `expr_contains_yield`, `type_expr_declares_callable`, `SPL_EXCEPTION_HIERARCHY`. Root re-exports them at their old paths.

## Step 71 — new crate `elephc-optimize` (46k-line optimizer)

- `src/optimize.rs` + `src/optimize/` → `crates/elephc-optimize/src/`; root shim `src/optimize.rs` = `pub use elephc_optimize::*;`.
- `program_may_reference_{generator,fiber,user_filter}` + `program_names` moved to `elephc_preludes::builtin_class_probe` (they need `prelude_prune::usage`); root re-exports.
- Path rewrites to core/chopper/preludes/resolver/builtins/ir/codegen-support; AST probes now from `elephc_core::ast_probe`.
- 7 test files that call the root checker (`crate::types::check*`) relocated to root `src/optimize_oracle_*.rs`; `tests/performance.rs` include_str! retargeted to `../lib.rs`.
- New crate `#[ctor::ctor]` installs hook stubs (real `eval_aot::parse_literal_fragment` and `control::switch::try_prune_match_expr` where tests need real behavior); `mod tests` carries an allow block for dead test helpers.

### CI fix (steps 67–71 fallout)

- `elephc-generics/src/lib.rs` gained `PromotableCloneRequest` (step 67), which is part of `IR_SOURCES` in the magician script-cache guard: bumped `FORMAT_VERSION` 39→40 and `RECORDED_FINGERPRINT` → 14616356042161590293 (recomputed with the FNV-1a `stable_hash`, verified against the old tree).

### CI fix (step 71)

- `PropagatedValue` made `pub` in `elephc-optimize` (CI rustc 1.98 `private_interfaces` lint fires on the newly-pub propagate fns).

### CI fix (step 71, tools)

- `install_prelude_hooks` hook slot now defaults to a no-op instead of panicking, so examples/tools (`gen_builtins`) that link the library crates without the root binary's `main` no longer crash in `builtins::registry` init.

### CI fix (step 69 fallout, docs tooling)

- `scripts/docs/elephc_builtins/extract.py` + `test_contract_pipeline.py` + `builtin_registry.json` retargeted from `src/builtins/` to `crates/elephc-builtins/src/` (home-file map, boundary file, check-body scan, generated registry paths).

## Step 72 — new crate `elephc-types` (85k-line type system / checker)

- `src/types/` → `crates/elephc-types/src/` (lib.rs = former `types/mod.rs`); root shim `src/types.rs` = `pub use elephc_types::*;`.
- Path rewrites: chopper (span/parser/names/lexer/compiler_stack), core (errors, func_args, termination, strict_php, global_decls, numeric_string, date_time_zone, null_repr), preludes, resolver (name_resolver, `generics`), builtins, optimize, ir, codegen-support (platform, exports). `crate::codegen::sentinels::null_repr_is_tagged` → `elephc_core::null_repr`.
- `pub(crate)`/`pub(super)`/`pub(in …)` → `pub`; private items behind `pub use` made pub. New crate `#[ctor::ctor]` installs hook stubs, with the real builtin-registry hooks (`registry::lookup`, `function_sig`, `first_class_callable_sig`, catalog fns) so checker tests see the real registry.

## Step 73 — new crate `elephc-ir-lower` (146k-line AST→EIR lowering)

- `src/ir_lower/` → `crates/elephc-ir-lower/src/` (lib.rs = former mod.rs, all `mod` → `pub mod`); root shim `src/ir_lower.rs` = `pub use elephc_ir_lower::*;`.
- `src/ir_lower/tests/` (35k, calls real codegen) → root `src/ir_lower_oracle_tests/`; codegen's own test refs `crate::ir_lower::tests::` retargeted; `include_str!` depth fixed; `super::`→oracle-local paths repaired.
- New `elephc-ir` hook `reference_arg_is_boxed` (installed by root from `codegen::ReferenceArgumentStorage::is_boxed`) cuts the last non-test `ir_lower` → `codegen` edge.
- Remaining codegen refs were all mapped to crates (platform/reflection/prescan/runtime_features → codegen-support, RuntimeFeatures → core, compile_context/ini_overrides → core, ast_probe → core).

## Step 74 — new crate `elephc-codegen` (222k-line EIR→asm backend)

- `src/codegen/` → `crates/elephc-codegen/src/` (lib.rs = former mod.rs, all `mod` → `pub mod`); root shim `src/codegen.rs` = `pub use elephc_codegen::*;`.
- Path rewrites: chopper/core/preludes/resolver/types/builtins/optimize/ir/ir-lower/ir-passes/codegen-support/abi/pcntl/magician; `codegen_support::` items re-mapped via the root shim table (data_section, wrappers, driver_support, compilation_context, value_boxing → their real crates). New deps: `elephc-pcntl` (workspace dep entry added), `elephc-magician` (path dep, v0.1.0).
- ~40 codegen tests that call the root pipeline oracle (`ir_lower_oracle_tests::lower_source_at_for_target`) moved to root `src/codegen_eval_oracle_tests.rs` (plus their cfg(test) helpers); affected items made `pub`; `#[cfg(test)]`-gated counter fns in `runtime_metadata/classes.rs` un-gated for oracle access.
- New crate `#[ctor::ctor]` installs hook stubs incl. the real builtin-registry hooks; root shim `src/codegen_support/mod.rs` `pub(crate) use` → `pub use` to avoid unused-import warnings.

### Step 74 fixup — drop `elephc-magician` from the publish graph

- The two `elephc_magician::parser::parse_fragment` round-trip tests moved to the root oracle (magician stays a root-only dep), so `elephc-codegen` no longer depends on it; `check_published_crates.py` passes again.

### Step 74 CI fixups

- Oracle test modules are now `#[cfg(test)]`-gated in `src/lib.rs` so `cargo package` of the root no longer compiles their `include_str!` fixtures outside `src/`.
- `scripts/audit_builtin_eir_boundary.py` path table updated for `ir_lower` → `crates/elephc-ir-lower`, `codegen` → `crates/elephc-codegen`.
- `ci.yml` focused-test filters retargeted: `builtins::parity_tests` → `builtins_parity_oracle_tests`, `ir_lower::tests::*` → `ir_lower_oracle_tests::*`, `autoload::prelude_probe::tests::*` → `autoload_prelude_probe_tests::*`.
- `scripts/docs/builtin_registry.json` restored from `origin/main` (generated file, must not be committed by a PR).

### Step 74 CI fixup 2 — audit script scans `crates/` too

- `scripts/audit_builtin_eir_boundary.py` now rglobs `crates/**/*.rs` in addition to `src/` and its hardcoded backend paths point at `crates/elephc-codegen/...`.

### Step 74 CI fixup 3 — docs extractor paths

- `scripts/docs/elephc_builtins/extract.py`: backend dispatcher/lowering dir now under `crates/elephc-codegen/src/lower_inst/`, name-resolver rewriter under `crates/elephc-resolver/src/name_resolver/`.

### Step 74 CI fixup 4 — package-contents test recognizes oracle dirs

- `tests/package_contents_tests.rs::is_test_file` now treats any path component ending in `_oracle_tests` as test code, so relocated oracle fixtures (`include_str!` into `tests/`) are excluded from the published-crate scan.

### Step 74 CI fixup 5 — cross-crate scan counters ungated

- `runtime_metadata/classes.rs` counter statics, getters, and increment sites are no longer `#[cfg(test)]`-gated so the relocated `class_scans_run_once_per_module` oracle test can observe them from the root test binary.

## Step 75 — compiler runtime perf: one shared scan per AST version for prelude detection

Measured on a 24k-line synthetic program (3000 functions) with the release binary:
`check` went from ~2.7–3.0s to ~2.44–2.6s, `build --emit-asm` from ~4.2s to ~3.4s.

- `crates/elephc-preludes/src/prelude_prune/usage.rs`: `usage::collect` is now memoized per AST
  version while the pipeline runs (`begin_program_scan` enables it and resets it). 34 full AST
  scans per compile collapsed to 2 (the pipeline re-scans the unchanged AST dozens of times
  between prelude injections; keyed by slice address+length, unambiguous while the pipeline
  holds the `Vec`). Off outside the pipeline, so unit tests keep exact per-call behavior.
- New `crates/elephc-preludes/src/resolve_memo.rs`: the curl/zip/tidy/fileinfo/xml/dom-html
  detects each ran a full `resolve_with_additional_global_symbols` (AST clone + resolution,
  ~75ms each on the benchmark) per AST version. They now share ONE union-seeded resolution per
  version (`surface()`), sound because seeding a name only binds that name to the
  prelude-fallback namespace, so each detect's own surface resolves identically under the
  union. The DOM-walker detect keeps its own list (it deliberately leaves `DOMException`
  unseeded, and its matcher fires on fallback-bound names) via `dom_walker()`.
- `src/pipeline.rs` calls `prelude_prune::usage::begin_program_scan()` and
  `resolve_memo::begin_program_scan()` before the prelude section.
- Verified: `check` output byte-identical (modulo warning order) on all 437 tests/examples
  PHP files vs the pre-change binary; `--emit-ir` identical on a 60-file sample; preludes/core/
  resolver test suites green.
- Considered and rejected: `lto = "thin"` + `codegen-units = 1` in `[profile.release]` to
  recover cross-crate inlining (~2–5% runtime, measured) — not worth +55% release build time.

## Step 76 — compiler runtime perf: one shared walk for all program-global facts

Measured on the same 24k-line synthetic program (3000 functions) with the release binary:
`check` ~2.0–2.1s, `build --emit-asm` ~2.8–3.0s (from ~2.44–2.6s / ~3.4s after step 75).

- `crates/elephc-core/src/global_decls.rs`: the private `GlobalScan` is now `pub` and the new
  `pub fn scan_globals(&[Stmt]) -> GlobalScan` runs the single walk once, exposing `names`,
  `writes` and `dynamic_key`. The three existing entry points (`collect_global_var_names`,
  `collect_global_write_names`, `find_dynamic_globals_key`) are now thin wrappers over it, so
  per-body callers keep their exact semantics.
- `crates/elephc-ir/src/module.rs`: new `Module::program_global_var_names` field, initialized
  empty in `Module::new`, mirroring the existing `program_global_write_names`.
- `crates/elephc-ir-lower/src/program.rs`: `lower_on_compiler_stack` runs ONE `scan_globals`
  for the whole program instead of two walks — the dynamic-`$GLOBALS` refusal reads
  `scan.dynamic_key`, and the module's `program_global_write_names`/`program_global_var_names`
  are moved straight out of the same scan.
- `crates/elephc-ir-lower/src/function.rs`: `lower_main` no longer re-walks the program twice
  (`collect_global_var_names(program)` + `collect_global_write_names(program)`); it clones the
  two module fields filled by the program pass. The per-body walks (one per function/closure
  body) are unchanged — their per-function semantics are load-bearing.
- Net effect: lowering went from 4 full program walks per compile to 1 (the checker's own
  single walk in `check_types_impl` is untouched).
- Verified: `check` output byte-identical (modulo warning order) on all 437 tests/examples
  PHP files vs the pre-change binary; `--emit-ir` identical on a 60-file sample;
  elephc-core/ir/ir-lower/preludes/resolver test suites green (758 tests).

## Step 77 — sub-profiling of the "Checking types" phase (temporary instrumentation, removed)

Instrumented `check_types_pass` (and one level below, into the body walk, `check_stmt` and
`infer_type`) behind `ELEPHC_TYPE_TIMING=1`, measured on the 24k-line synthetic program
(3000 functions, release binary), then removed all instrumentation (tree back to step 76).

"Checking types" = ~1.0s of the ~2.1s `check`, decomposed as:

- `resolve_unchecked_functions` ~600ms (60%): the loop over 3002 function declarations is
  1.5ms of param typing, the rest is `resolve_function_signature` = 570-590ms, i.e. the
  per-body walk itself. Inside one walk: `check_stmt` over the body ~524ms,
  `ReturnBoundaryFacts::new` ~15ms, the three per-statement `collect_return_*` ~3ms.
  `check_stmt` accumulates to ~670ms program-wide; `record_statement_exception_flow`
  (exception queries per statement) is only ~1ms — NOT a hotspot.
  `infer_type` is called 411k times for ~550-600ms (~1.4µs/call): 318k "basic" exprs cost
  ~220ms (0.7µs each), ~93k call/object/op exprs cost ~320ms (~3.4µs each) via
  `infer_call_or_object_expr_type`; `observe_callable_value_call` ~3.5ms. No redundant
  per-expression re-walk found: exception queries are only taken from `finally_flow`.
- `CheckerExceptionAnalysis::new` ~180ms (18%): three program-wide constructions —
  `ExceptionFlowAnalysis::from_program_with_registered_parents` ~143ms,
  `CallableEffectAnalysis::from_program` ~41ms, `collect_by_ref_signatures` ~0.7ms.
  `catch_query`'s full-analysis clone is never taken on programs without try/catch
  (0 calls on the corpus).
- validate+decls+flatten ~20ms; schema+builtins ~5ms; `widen_dynamic_only_passthrough_returns`
  ~19ms; both `check_top_level_program` passes ~1.5ms each; methods/recheck ~2ms.

Conclusion: no single redundant walk remains in the checker; the remaining time is core
per-expression inference (~600ms) and the two exception-analysis program walks (~180ms,
the next candidate for a shared-walk merge).

## Step 78 — compiler runtime perf: skip the exception analysis when the program has no `try`

Step 77's profile showed `CheckerExceptionAnalysis::new` costs ~180ms per compile on the
24k-line synthetic program (fixpoint `summarize_bodies` ~130ms over 2 rounds, collectors
~16ms, `CallableEffectAnalysis` ~41ms, plus a duplicated `collect_return_boundaries` ~9ms),
yet every checker consumer of `checker.exception_analysis` (`finally_flow` recording,
`loop_catches` catch reachability, `foreach_bindings` entry flow) is active only inside a
`try` — all guard on `finally_flow_frames`/`has_catches` and handle `None`.

- New `elephc_core::ast_probe::body_contains_try` (exhaustive, short-circuiting Stmt+Expr
  walk, same style as the other probes) answers "does any body contain a `try`".
- `crates/elephc-types/src/checker/driver/mod.rs`: the analysis is now built only when
  `errors.is_empty() && body_contains_try(program)`. Programs without try/catch/finally
  skip the whole construction; programs with a `try` are unchanged.

Measured on the 24k-line synthetic program (release binary): "Checking types" ~1.0s →
~0.75-0.77s, `check` total ~2.1s → ~2.0s, `build --emit-asm` ~2.8-3.0s → ~2.6-2.7s.

Verified: `check` output byte-identical (modulo warning order) on all 437 tests/examples
PHP files vs the pre-change binary; `--emit-ir` identical on a 60-file sample;
elephc-core/types/optimize test suites green (972 tests).
