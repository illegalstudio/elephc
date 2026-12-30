---
title: "Architecture"
description: "Module map, calling conventions, and pipeline diagram."
sidebar:
  order: 11
---

## Compilation pipeline

```
Source (.php or .lfc)
    │
    ▼
┌─────────┐
│  Lexer   │  crates/elephc-chopper/src/syntax/lexer/
│          │  scan.rs, literals.rs, cursor.rs, token.rs
│          │  Source text -> Vec<SpannedToken> (Token + TokenMetadata)
└────┬─────┘
     │
     ▼
┌─────────┐
│  Parser  │  crates/elephc-chopper/src/syntax/parser/
│          │  expr/, stmt/, control.rs, ast/
│          │  Tokens → Program (Vec<Stmt>)
└────┬─────┘
     │
     ▼
┌────────────────┐
│ MagicConstants │  src/magic_constants.rs
│                │  Lowers PHP magic constants per source file before
│                │  include inlining and semantic passes.
└────┬───────────┘
     │
     ▼
┌─────────────┐
│ Conditional │  src/conditional/
│             │  Applies CLI `--define` symbols to `ifdef` branches.
│             │  Removes inactive AST branches before include resolution.
└────┬────────┘
     │
     ▼
┌───────────────┐
│ goto lowering │  src/goto_lowering.rs + src/goto_lowering/
│               │  Validates each file's `goto` jumps and rewrites them into
│               │  dispatch loops (`while` + `continue N`), so no later pass
│               │  sees a `goto` statement.
└────┬──────────┘
     │
     ▼
┌──────────┐
│ Autoload │  src/autoload/
│ (build)  │  Reads Composer autoload metadata and extracts supported
│          │  top-level `spl_autoload_register()` rules.
└────┬─────┘
     │
     ▼
┌─────────┐
│ Resolver │  src/resolver/
│          │  Pre-scans statically resolvable include declarations,
│          │  inlines executable include bodies, and lowers *_once guards.
└────┬─────┘
     │
     ▼
┌──────────────┐
│   Preludes   │  src/*_prelude* + src/php_ext/prelude.rs
│              │  Injects only the compiler-owned PHP surfaces required by
│              │  resolved source usage, forced bridge flags, or --web. Before
│              │  injection, src/autoload/prelude_probe.rs scans an autoloaded
│              │  copy for PDO/mysqli/tz/image/hash/tokenizer/curl/xml/
│              │  fileinfo/ftp/readline/var_export/WeakMap/WeakReference usage,
│              │  and for Random, BcMath, GMP, DateTimeZone::listIdentifiers,
│              │  and preg_grep.
│              │  Includes finfo declarations and wrappers for hosted extensions.
│              │  The same probe retains per-request web environment copies for
│              │  autoloaded observers in both request and application lifecycles.
│              │  The per-function OPcache/INI and version preludes are probed
│              │  by name (ini_get, ini_set, opcache_*, ini_restore, ...).
└─────┬────────┘
      │
      ▼
┌──────────────┐
│ NameResolver │  src/name_resolver/
│              │  Flattens namespace/use scopes and rewrites names to
│              │  canonical fully-qualified names before semantic passes.
└─────┬────────┘
      │
      ▼
┌──────────┐
│ Autoload │  src/autoload/
│  (run)   │  Inserts Composer/SPL-resolved class files before the first
│          │  reference that needs each class-like symbol.
└────┬─────┘
     │
     ▼
┌──────────────┐
│ DOM autoload │  src/dom_html_prelude.rs
│              │  Rechecks newly loaded classes for DOM HTML usage.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│ Object casts │  src/object_cast_prelude*
│              │  Injects stdClass declarations for object casts after autoload.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│ Function args│  src/func_args/
│  desugaring  │  Rewrites func_num_args/get_args/get_arg into a hidden
│              │  variadic parameter before optimization and checking.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│ OPcache bake │  src/opcache_prelude/
│              │  Completes the resolved/autoloaded script manifest and
│              │  replaces the injected placeholder bodies with baked data.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│  Optimizer   │  src/optimize/
│   (fold)     │  Folds scalar constants and simplifies pure expressions
│              │  before type checking.
└─────┬────────┘
      │
      ▼
┌─────────┐
│  Type    │  src/types/ + src/generics.rs
│  Checker │  traits.rs, checker/mod.rs, checker/builtins/, checker/functions/, warnings/
│          │  Specializes reachable templates to a fixed point, validates types,
│          │  computes packed layouts, collects warnings, returns CheckResult
└────┬─────┘
     │
     ▼
┌──────────────┐
│   Exports    │  src/exports.rs
│    Scan      │  Collects #[Export]-marked functions, classes and constants;
│              │  validates native-library or PHP-extension signatures and post-lowering
│              │  safety graph (warns and
│              │  ignores them only in normal executable emission).
└─────┬────────┘
      │
      ▼
┌──────────────┐
│  Optimizer   │  src/optimize/
│ (propagate)  │  Propagates scalar locals conservatively after
│              │  successful checking.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│  Optimizer   │  src/optimize/
│  (prune)     │  Removes constant-dead control flow after successful
│              │  checking.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│  Optimizer   │  src/optimize/
│ (normalize)  │  Canonicalizes equivalent control-flow shells into
│              │  simpler AST shapes.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│  Optimizer   │  src/optimize/
│   (DCE)      │  Drops leftover unreachable or non-observable
│              │  statements from the normalized AST.
└─────┬────────┘
      │
      ▼
┌──────────────┐
│  Optimizer   │  src/optimize/reachability/
│ (decl-reach) │  Prunes unreachable functions, classes, methods, and
│              │  prelude declarations, then reconciles checked metadata.
└─────┬────────┘
      │
      ▼
┌─────────────┐
│ EIR Lowerer │  src/ir_lower/ + src/ir/
│             │  Lowers the checked optimized AST into validated EIR.
└──────┬──────┘
       │
       ▼
┌─────────────┐
│ EIR passes  │  src/ir_passes/
│             │  Module-level fixed-point pipeline: a cross-function
│             │  small-function inliner interleaved with the per-function
│             │  pass driver (identity folding, peephole rewrites, scalar
│             │  local promotion, immutable local classification, checked-
│             │  integer sinking, bounded mixed-counter promotion,
│             │  integer range analysis (IntegerRange),
│             │  boxed numeric-chain fusion, constant folding,
│             │  common-subexpression elimination, loop-invariant code motion,
│             │  dead-instruction elimination, dead-store elimination, branch
│             │  simplification) plus dominance and loop analysis and linear-
│             │  scan register allocation (liveness, intervals, pools).
│             │  After the optional passes, and also with --no-ir-opt,
│             │  guard_array_operator_operands prepares the operands of a
│             │  Mixed `+`, `-` or `*` that may throw for an array operand.
└──────┬──────┘
       │
       ▼
┌─────────────┐
│ EIR Codegen │  src/codegen/ + shared src/codegen_support/abi/
│             │  Emits target assembly text from EIR.
└──────┬──────┘
     │
     ▼
┌───────────────┐
│ Tooling glue  │  runtime_cache.rs, native_deps/, link_plan.rs, link_planning.rs
│               │  Reuses cached runtime objects, resolves required managed
│               │  artifacts read-only for final links, and builds a typed
│               │  link plan. Source maps/timings remain optional outputs.
└─────┬─────────┘
      │
      ▼
┌─────────┐
│ as + ld  │  System assembler and linker
│          │  .s → .o → target-native binary
│          │  On macOS AArch64 the object is assembled in process
│          │  (src/linker/inhouse/); a listing outside its subset
│          │  falls back to the system `as`.
└─────────┘
```

Web environment demand runs before namespace resolution. Its declaration closure
excludes unreferenced opaque calls while preserving whole-program direct ENV,
eval and variable-table observers. `src/prelude_prune/environment_parameters.rs`
also checks every syntactic caller of a source helper. Only simple literal
callable inputs certify a parameter; escaped identities, implicit entries,
by-reference parameters and named/spread calls prevent that proof. Method calls
through untyped receivers are unioned by method spelling; statically named
receivers follow source alias and inheritance edges. Binding
facts are isolated per callable, with explicit by-value closure captures carrying
proven identities into the child scope. This analysis only selects prelude
population and never rewrites user calls or their argument evaluation.

Invoked captures retain dependencies on the enclosing binding summary, so an
opaque write across a loop back edge cannot leave a stale simple capture.
Unknown captures enter the child as opaque even if a later assignment is simple.
Reachable global declarations also invalidate top-level bindings after the
complete walk. Dimension writes, reference aliases, lvalue arguments and
by-reference iteration invalidate the owning array; by-value iteration keeps its
independent element bindings.

During EIR lowering, `src/eval_aot.rs` classifies literal `eval()` fragments.
Eligible fragments become native EIR and use core runtime helpers when they
need a materialized scope. Fragments that require runtime evaluation select
the `elephc-magician` static library at final linking. Magician executes those
fragments and exchanges values with native code through the runtime ABI. See
[Eval Runtime Architecture](eval-runtime.md).

Before EIR validation, `src/ir_lower/boxed_array_appends.rs` reconciles single-use append
receivers with their final local storage. A later reference call can widen a local from a
native array to boxed `Mixed`; earlier appends then use `MixedArrayAppend` and a borrowed
boxed read when no consumer observes a concrete native element layout. Typed consumers such as
string-array sorting keep native append; codegen retires the old box before mutation so the
unboxed lease becomes the mutator's owner without forcing a copy. A borrowed reference-cell
read on an unpromoted raw path first retakes that lease before a consuming mutation, then
transfers it through mutation writeback; a later explicit release makes writeback retain its
own owner. Indexed writes, hash mutations, nested writes and reference iteration share this
protocol. Iterator conversion reloads the SSA source after retiring its previous box because
cleanup may clobber result registers. Append lowering evaluates the RHS before loading the current local, so a reference
write on the RHS also selects the ordinary scalar/string parent guards. The final storage read
stays after RHS evaluation, while the shared runtime keeps copy-on-write and reference aliases intact.
Rejected append branches release an owned string RHS before raising the catchable parent error.
Ordinary local loads unboxed from final `Mixed` storage own a lease that the consumer releases,
including on paths that never promote. Reference-cell reads preserve their alias payload shape
and remain borrowed. Indexed writes still detach a shared cell; only append bypasses that copy.

### Generated-artifact write policy

**Source:** `src/pipeline/artifact_io.rs`

Every output path is derived from the **source filename** (`pipeline/output.rs`'s
`output_paths`), so a checked-out tree someone else controls — an untrusted pull
request, a shared build directory — chooses them. A symlink named `main.s`,
`main.map`, `libmain.h` or `main.key` next to `main.php` used to make the
compiler truncate and overwrite that symlink's target with the compiling user's
permissions. One module now owns the policy for all of them.

**Preflight, before any work runs.** `reject_unsafe_destinations` inspects each
destination with `symlink_metadata` — which does not follow the final component,
unlike `metadata`, whose answer would describe the *target* — and refuses a
symbolic link or an existing non-regular file (a directory, a FIFO, a device
node). An existing **regular** file is accepted: recompiling over yesterday's
`main.s` is the normal case. Only `ErrorKind::NotFound` counts as absence; any
other inspection failure is refused rather than assumed benign, because a path
whose kind could not be read is exactly the one that cannot be vouched for.

The check is **scoped to the run about to happen**. `ArtifactPlan::for_run`
derives the destination set from the flags that decide where `compile()` returns:
`--check` and `--emit-ir` return before the backend stage and produce none of
these files, `--emit-asm` stops after the assembly, and the probe-key sidecar is
a destination only under `--with-monitoring`. Validating a path the command will
never write would turn an unrelated symlink at that name into a refusal of a
valid command.

**Staged replacement, for what this process writes.** `write_artifact` creates a
private file in the destination's own directory with `O_CREAT | O_EXCL`, writes
and syncs it, then renames it over the destination. `rename(2)` **replaces** a
symlink rather than following it, so for the assembly, the source map, the
generated header and the probe key the window between the preflight and the write
is closed rather than merely narrowed. `write_private_artifact` is the same path
with `mode(0o600)` applied at creation — used for the probe key, whose bytes are
the monitoring HMAC credential and must never exist at their well-known `.key`
name under a permissive umask, not even for the instant before a `chmod`.

**What the preflight does *not* close.** The object file and the final binary are
written by an external assembler and linker, which this process never opens
itself — refusing before the tool runs is the only place to cover them, and it
covers the threat above completely, because a symlink that arrives in a checkout
is present before the compile starts. It does not cover an attacker running
*concurrently* with write access to the build directory, who can plant one in the
interval between the check and the invocation. Staging those two would close it,
at the cost of reworking the debug-info path: the linker's debug map records the
object path **as handed to it** (`keep_obj_for_debug` in `pipeline/backend.rs`
deliberately keeps the object at that path for debuggers to follow), and
`dsymutil` names its bundle after the binary it is given.

The compiler re-exports its lexer, parser, AST, source profiles, spans, and names
from `elephc_chopper::syntax`. The `elephc_chopper::scanner` module runs the
same byte scanner for the compiler, the PHP tokenizer APIs, and Magician. The
scanner keeps the token boundary rules for each source profile. The compiler
projects recognized lexemes to syntax tokens, attaches source spans, and decodes
literals with its existing diagnostics. The PHP tokenizer keeps trivia and the
original byte ranges. The compiler's double-quote and heredoc decoders consume
their literal bodies and return the offset where the shared scanner resumes.

For dynamic eval fragments, the Chopper scanner starts in PHP code mode and
preserves offsets in the original string. It starts in HTML mode for included
files and scans across opening and closing tags in one pass. Magician decodes
runtime literal values, lowers the Chopper AST to EvalIR, and derives
caller-scope metadata from the token stream. The tagless parser entry point retains implicit array keys and
reference elements, the strict-types directive, and declaration source ranges.
Magician resolves namespace aliases during lowering and attaches anonymous class
declarations to their construction expressions. The AST retains unary plus and
the operands of computed member access and writes so Magician controls numeric
coercion, call argument binding, nullsafe evaluation, and write semantics.
Declaration lowering retains attributes and property hook metadata for reflection.
The runtime parser entry point also accepts assembled script tokens and concrete
generic declarations with their original namespace and strict-types mode.
For generic declarations, Chopper records the header and the token positions
bound to each type parameter. Magician uses those positions to build the
specialization template alongside the EvalIR prototype. The file adapter
validates UTF-8 in code and retains the original bytes of inline HTML.

The tokenizer bridge and Magician share the Rust API in
`elephc_chopper::syntax::php_tokenizer`. It uses the scanner for every call. With
`TOKEN_PARSE`, supported native scanner tokens are projected directly into
source-spanned compiler tokens by the token view, which then enters a scoped mode
on the shared parser. Normalization-sensitive constructs still use the text
parser view and its second scanner as the automatic fallback; the token view is
never a second grammar. The scoped mode discards each parsed statement and
collects PHP diagnostics and semi-reserved-word feedback. `ELEPHC_TOKEN_VIEW`
accepts `text`, `off`, or `0` to force the legacy text view while rolling out or
comparing the two paths. `scripts/bench/token_view.py` alternates both views on
generated fixtures and reports median nanoseconds per validation.

The full parser-enabled engine can be measured with
`scripts/measure-tokenizer-engine-size.sh size` or `fast`. Both profiles use
`panic = "immediate-abort"` through `-Z build-std=std,panic_abort`, which removes
the std panic/backtrace formatter from the executable. `size` uses opt-level z
and `fast` uses opt-level 3.

The macOS ARM64 results below are a historical baseline from the `66a5ad66d8`
revision of [PR #2180](https://github.com/illegalstudio/elephc/pull/2180), before
the move to Chopper. Its fast profile used separate optimization levels for
the scanner and parser. Sizes are in bytes.

| Profile | #2180 snapshot | Mago 1.51 |
| --- | ---: | ---: |
| `size` | 501,184 | 367,504 with matching immediate-abort profile, 634,352 with `size-z` |
| `fast` | 533,856 | 498,736 with matching immediate-abort profile, 798,784 with `release-lto` |
| Plain Cargo release, 16 codegen units, unwind, no LTO or stripping | 1,741,168 | |
| Fat LTO, one codegen unit, stripped, abort | 1,014,000 | |
| Fat LTO, one codegen unit, stripped, unwind | 1,113,344 | |
| Fat LTO, one codegen unit, stripped, immediate-abort | 763,808 | |

## Target Model

The compiler now distinguishes the operating-system side of a target from the instruction set:

- `Platform` describes OS / binary format / libc concerns such as macOS vs Linux.
- `Arch` describes the instruction set and calling convention such as `AArch64` vs `X86_64`.
- `Target` combines both and is threaded from the CLI into codegen and the test harness.

All five supported targets are first-class: `macos-aarch64`, `ios-arm64`,
`ios-sim-arm64`, `linux-aarch64`, and `linux-x86_64`. AArch64 snippets in the
internals documentation are examples only. The explicit `Target` split keeps OS,
binary-format, SDK, ABI, and instruction-set decisions separate across macOS,
iOS device and Simulator, and Linux.

## Module map

```
src/
├── lib.rs                     Module tree: the compiler API, plus the crate-private CLI modules
├── main.rs                    CLI binary entry point: calls `entry::run`, declares no modules
├── entry.rs                   Top-level command dispatch (build/run/check, help, repl, native, extension, monitor/apm/trace, test, doctor, init)
├── cli.rs                     Command-line option parsing
├── terminal_style.rs          CLI styling: the Ember palette, color capability detection, help rendering, and the Unicode/ASCII glyph set
├── init.rs                    `elephc init`: writes a documented `elephc.toml` template
├── repl/                      Interactive `elephc repl` session: parsing, cached native host, and history
├── cli/                       Unit tests for `cli.rs`
├── api/                       Stable library interface: `Compiler`, options, sources, diagnostics, toolchain preflight, and bridge-bundle fetch
├── bundles/                   Bridge bundles (`elephc bridges`): manifest, release index, pack, fetch, verify, extract, and transport
├── doctor.rs                  `elephc doctor`: read-only check of the host toolchain and the nearest project manifest
├── test_command.rs            `elephc test`: virtual entry synthesis, compile with the testing prelude, run, and verdict
├── test_command/              `elephc test` argument parsing and test-file discovery
├── progress.rs                Terminal progress/decoration state: per-phase spinner and the decorated-vs-plain switch
├── brand.rs                   The elephc mark as a `data:` URI for self-contained generated pages
├── project_ini.rs             `[ini]` table of the project's `elephc.toml`
├── project_monitoring.rs      Monitoring tables (`[monitoring]`, `[apm]`, `[budgets]`) of the project's `elephc.toml`
├── source.rs                  Source-profile re-exports and per-file finalization (magic constants, strict audit, docblock generics, `ifdef`, `goto` lowering)
├── pipeline.rs                Frontend/backend compilation pipeline
├── pipeline/                  Pipeline stages and outputs
│   ├── frontend.rs            Reads, tokenizes, parses, and finalizes the physical source program
│   ├── backend.rs             Runtime/codegen outputs plus native assembly and linking
│   ├── eir_output.rs          Textual EIR for the `--emit-ir` terminal path
│   ├── output.rs              Artifact paths and post-link capability warnings
│   ├── outcome.rs             Values one pipeline run returns (what it produced, or the failure) instead of printing and exiting
│   └── artifact_io.rs         Generated-artifact write policy: preflight destination
│                              validation and O_EXCL-staged atomic replacement
├── exports.rs                 #[Export] collection and boundary validation for library outputs
├── exports/                   Generated C header rendering and export safety validation
├── phpext/                    PHP 8.5 SDK discovery, Zend adapter, registration, transport, and linking
├── php_ext/                   Hosted PHP extension commands, project declarations, builds, and wrapper injection
├── link_plan.rs               Ordered typed archives, libraries, paths, frameworks, and Linux link mode
├── link_planning.rs           Compile/runtime/user/managed inputs to one final ordered link plan
├── linker/                    Link-plan rendering, bridge discovery and bundle contents, SDK lookup, archive handling, the in-tree AArch64 Mach-O assembler (`inhouse/`, driven by `in_tree.rs`), and the cached flat `libSystem.tbd` for macOS links
├── bridge_sources.rs          Checks bridge archives against their local transitive Cargo source inputs
├── bridge_sources/            Unit tests for the stale-archive check
├── native_deps/               Curated native package subsystem
│   ├── orchestration.rs       Slim native-command state-transition coordinator
│   ├── materialize.rs         Locked download/extract/build/receipt/publication path
│   ├── download.rs            Bounded HTTPS downloads, transport retries, and same-checksum GNU mirrors
│   ├── catalog.rs             Exact trusted source, dependency, and recipe metadata for all curated packages
│   ├── cache.rs               Cache keys, advisory locks, and atomic publication
│   ├── doctor.rs              Read-only project/artifact/cache-size diagnostics
│   ├── prune.rs               Explicit stale-fingerprint and abandoned-staging cleanup
│   ├── resolver.rs            Read-only compile requirement to exact archive resolution
│   └── recipes/               Reviewed PCRE2, zlib, bzip2, xz, OpenSSL, nghttp2, libssh2, curl, Oniguruma, libxml2, GMP, libmagic, libpq, libtidy, libzip, libsodium, and ICU source-build recipes, plus their C/C++ shims
├── timings.rs                 Phase timing collection/reporting
├── fast_hash.rs               Hash-map and hash-set aliases with a fast non-cryptographic hasher for the compiler's internal keying
├── otlp.rs                    OTLP/HTTP export of profiled request slices (spans) and transaction counters (metrics)
├── intrinsics.rs              Compiler-recognized intrinsic method calls for runtime-managed core objects
├── builtins/                  AOT `builtin!` bindings: checker/EIR semantics joined to `elephc-builtin-contract`
├── builtin_metadata.rs        Public builtin metadata snapshots for parity tests and external audits
├── string_bytes.rs            Parser string-literal payload → PHP runtime bytes conversion
├── numeric_string.rs          Compile-time implementation of PHP's numeric-string grammar shared by every pass
├── date_time_zone.rs          Trailing-timezone parsing for date builtins and the abbreviation table of the synthetic `DateTime` helpers
├── global_decls.rs            One walk collecting the variable names function-like bodies declare with `global`
├── assertions.rs              Applies `zend.assertions` to `assert()` calls: `-1` compiles each call to `true`, other values guard it at run time
├── func_args/                 `func_num_args()` / `func_get_args()` / `func_get_arg()` desugaring into ordinary PHP
├── docblock.rs                Per-file generic PHPDoc annotation application
├── docblock/                  Declaration binding and generic member annotations
├── generics.rs                Type-checking and specialization fixed point
├── generics/                  Class/method/constructor specialization, scope keys, variance
├── magic_constants.rs         Per-file lowering for PHP magic constants
├── magic_constants/           File/scope/trait magic-constant walkers
├── conditional/               Build-time `ifdef` pass
├── goto_lowering.rs           Per-file `goto`/label validation and rewrite into structured loops and `continue N`
├── goto_lowering/             Jump analysis, dispatch-loop planning, rewriting, and unit tests
├── strict_php.rs              `--strict-php` mode state and audit entry point
├── strict_php/                Strict-mode AST audit pass rejecting elephc-only syntax extensions
├── autoload/                  Composer/SPL AOT autoload indexing, rule interpretation, and file insertion
├── resolver/                  Include/require resolution, declaration discovery, once guards
├── eval_aot.rs                Target-independent literal eval planning and fallback classification
├── eval_aot/                  Fragment planning, scope access, constraints, folds, and safety classification
├── php_version.rs             Accepted and automatically maintained PHP compatibility profiles
├── php_profile/               Project-profile discovery, constraints, minimums, and sensitivity
├── curl_prelude.rs            Curl PHP surface injection entry point
├── curl_prelude/              Curl usage detection, classes, constants, and function bodies
├── monitor/                   Exact, sampled, local, remote, service, and export profiling
├── call_graph.rs              Profiling call-graph aggregation and DOT/HTML rendering
├── pprof_encode.rs            Profiling export in pprof protobuf form
├── probe_key.rs               Monitoring build-key creation and validation
├── optimize.rs                Public optimizer entry points and effect context
├── optimize/                  Constant folding, constant propagation, control-flow pruning, normalization, dead-code elimination, declaration reachability pruning
├── ir/                        EIR types, builder, validator, printer, effects, and tests
├── ir_lower/                  Active checked-AST to EIR lowering
├── ir_passes/                 EIR optimization pass driver, identity folding, peephole patterns, scalar local promotion, immutable integer-local loads, checked-integer sinking, canonical loop optimization, integer range and induction-variable analysis, numeric-chain fusion, constant folding, common-subexpression elimination, loop-invariant code motion, dead-instruction elimination, dead-store elimination, branch simplification, concat scratch-state optimization, fresh numeric ownership finalization, direct self/mutual tail-recursion lowering, the cross-function small-function inliner (run to a module-level fixed point), array-operator operand guards that run with or without the optimizer, dominance analysis, loop analysis, and linear-scan register allocation with cost-aware constant rematerialization
├── codegen/                   Active EIR to target assembly backend
├── codegen_support/           Shared ABI, runtime, platform, metadata, and callable support
├── runtime_cache.rs           Cached shared runtime object preparation
├── runtime_cache/             Cache identity, lease/publication protocol, and pruning internals
├── synthetic_class.rs         Rust builders for compiler-injected synthetic PHP declarations
├── synthetic_class/           Built class bodies (date/time, calendar, …) with parse-parity oracles against the replaced PHP
├── prelude_prune.rs           Pre-name-resolution usage scan feeding the class gates and superglobal seeding
├── prelude_prune/             Shared exhaustive AST walk over expressions, statements, and declarations
├── source_map.rs              Assembly comment markers → JSON sidecar map
├── debug_info.rs              DWARF debug-info injection for `--debug-info` (lldb/gdb source mapping)
├── termination.rs             Structured terminal-effect analysis shared by checker and optimizer
├── name_resolver/             Namespace/use resolution to canonical names
├── pdo_prelude.rs             PDO standard-library prelude injection entry point
├── pdo_prelude/               PDO driver detection from the DSN prefix
├── pgsql_prelude.rs           PostgreSQL procedural function injection over the managed libpq bridge
├── pgsql_prelude/             Procedural PostgreSQL declarations, profile gates, and detection
├── mysqli_prelude.rs          mysqli prelude injection entry point (over the shared elephc_pdo bridge)
├── mysqli_prelude/            mysqli connection, statement, result, procedural, and detection surfaces
├── tz_prelude.rs              Timezone-introspection prelude injection entry point
├── tz_prelude/                Timezone-introspection prelude usage detection
├── list_id_prelude.rs         DateTimeZone identifier-list prelude injection entry point
├── list_id_prelude/           Identifier-list prelude detection and baked table data
├── var_export_prelude.rs      var_export prelude injection entry point
├── var_export_prelude/        var_export prelude usage detection
├── xml_prelude.rs             Usage-gated XMLParser, XMLWriter, and SimpleXML declaration injection
├── xml_prelude/               XML usage detection and parser/writer prelude declarations
├── tidy_prelude.rs            Usage-gated `tidy`/`tidyNode` and `tidy_*` declaration injection over the elephc_tidy bridge
├── tidy_prelude/              Tidy usage detection, built class/function declarations, and fragments
├── uri_prelude/               `Uri\Rfc3986\Uri`, `Uri\WhatWg\Url`, and related declarations over the elephc_uri bridge
├── locale_prelude.rs          libc-backed `setlocale()` and `nl_langinfo()` declarations when referenced
├── pcre_prelude.rs            `preg_grep()` declaration backed by reusable PCRE2 pattern handles
├── filter_prelude.rs          Usage-gated `filter_*` declarations and request-input initialization
├── filter_prelude/            Filter declaration builders, input snapshots, and configuration
├── ftp_prelude.rs             Usage-gated `FTP\Connection` and `ftp_*` declaration injection over the elephc_ftp bridge
├── ftp_prelude/               FTP usage detection, built class/function declarations, and fragments
├── readline_prelude.rs        Usage-gated `readline*` declaration injection over the elephc_readline bridge
├── readline_prelude/          Readline usage detection, built function declarations, and fragments
├── hash_prelude.rs            `HashContext`, incremental hashing, HMAC files, `hash_pbkdf2`/`hash_hkdf`, `mhash*`, and `$options` helpers over the elephc_crypto bridge
├── hash_prelude/              Hash usage detection, built declarations, and parity fragments
├── ffi_prelude.rs             Usage-gated `FFI`, `FFI\CData`, `FFI\CType`, and FFI exception declarations over the elephc_ffi bridge
├── ffi_prelude/               FFI usage detection, built declarations, and test-only parity fragments
├── intl/                      Managed ICU `ext/intl` surface built as synthetic AST: functions, classes, class constants, and UConverter callbacks
├── proc_prelude.rs            `__elephc_proc_*` helpers behind `proc_open()` and its family over the elephc_proc bridge
├── proc_prelude/              proc_* usage detection and built declarations
├── sysv_prelude.rs            System V message queue, semaphore, and shared-memory classes and host functions over the elephc_sysv bridge
├── sysv_prelude/              System V surface declarations
├── apm_prelude.rs             Transaction boundaries for `--apm-transaction` and Symfony Messenger in transaction-monitoring builds
├── simplexml_prelude.rs       Cached synthetic AST declarations for the SimpleXML surface
├── simplexml_prelude/         Built SimpleXML classes, functions, and native bridge declarations
├── dom_html_prelude.rs        Pay-for-use DOM HTML injection before name resolution and after autoload
├── dom_html_prelude/          Built AST declarations, HTML entity builders, and DOM usage detection
├── image_prelude.rs           Image (GD, Exif/IPTC, Imagick, Gmagick, Cairo) prelude injection entry point
├── image_prelude/             Image prelude usage detection
├── web_prelude.rs             --web request superglobals and session prelude injection (flag-gated, not usage-detected)
├── web_prelude/               Web declarations and conservative environment-copy demand detection
├── superglobals.rs            Canonical --web request-superglobal set shared by checker, IR lowering, and runtime reset
├── core_prelude.rs            Core attributes, Throwable constructors, sensitive-value wrappers, and weak collections
├── core_prelude/              WeakMap collection behavior and its live iterator
├── bcmath_prelude.rs          Immutable `BcMath\Number` class declaration
├── bcmath_prelude/            Number arithmetic, comparison, boolean, and rounding adapters
├── gmp_prelude.rs             `ext/gmp` surface (the `GMP` class and procedural wrappers) over the elephc_gmp bridge
├── gmp_prelude/               GMP class, functions, validators, and usage detection
├── fileinfo_prelude.rs        fileinfo functions and the `finfo` class over the optional native bridge
├── fileinfo_prelude/          fileinfo signatures, wrappers, stream handling, and usage detection
├── random_prelude.rs          `ext/random` surface: engines, `Random\Randomizer`, exceptions, and the procedural functions
├── random_prelude/            Engine, Randomizer, and type declarations
├── sodium_prelude.rs          `ext/sodium` surface over the elephc_sodium bridge and the managed libsodium package
├── sodium_prelude/            Sodium constants, functions, validators, and usage detection
├── password_prelude.rs        Core `password_*` API over the elephc_password bridge
├── password_prelude/          password surface usage detection
├── zip_prelude.rs             `ext/zip` surface: `ZipArchive` and the procedural `zip_*` functions over the elephc_zip bridge
├── zip_prelude/               Zip declaration builders and usage detection
├── testing_prelude.rs         Native test runtime prelude: `Elephc\Testing\TestCase`, `Runner`, and the PHPUnit `TestCase` alias
├── testing_prelude/           Testing prelude builders, usage detection, and compile-time test discovery
├── opcache/                   Compile-time OPcache data: directive matrix, cache-enabled state, and runtime script-cache configuration
├── opcache_prelude.rs         `opcache_*` function injection
├── opcache_prelude/           OPcache declaration builders, INI sources, manifest baking, and preload
├── object_cast_prelude.rs     `__elephc_cast_object*` helpers behind the `(object)` cast
├── pack_prelude.rs            `pack()` built from synthetic AST when referenced
├── parse_str_prelude.rs       `parse_str` as a native call plus the configured `filter.default` post-pass
├── tokenizer_prelude.rs       Tokenizer usage detection and injection
├── tokenizer_prelude/         Tokenizer functions and `PhpToken` declarations, built as AST
├── version_prelude.rs         PHP version/environment functions and the shared INI restore wrapper
├── shared_ini_prelude.rs      Shared Core/mbstring INI routing for the CLI and web compatibility wrappers
├── mbstring_startup.rs        mbstring startup defaults and supplied settings for the native shared engine
├── phpinfo_table.rs           Compile-time `phpinfo()` table from the selected profile and native catalog
├── phpcredits_text.rs         Text of `phpcredits()` as the PHP 8.5 CLI prints it
│
├── types/
│   ├── mod.rs                 Public checker entry point and type exports
│   ├── model.rs               PhpType enum and TypeEnv
│   ├── result.rs              CheckResult and semantic metadata returned by the checker
│   ├── schema.rs              Class/interface/enum/trait metadata models
│   ├── signatures.rs          Built-in call signatures and first-class callable wrappers
│   ├── call_args/             Shared named/spread call-argument planner
│   ├── array_keys.rs          PHP array-key normalization helpers
│   ├── ffi.rs                 C-facing extern type models
│   ├── fibers.rs              Fiber callback validation helpers
│   ├── traits.rs              Trait flattening and conflict-resolution helpers
│   ├── traits/                Trait expansion, merge, and validation helpers
│   ├── warnings/              Non-fatal diagnostics (unused vars, unreachable code)
│   └── checker/
│       ├── mod.rs             Type-checker orchestration boundary
│       ├── driver/            Main checker driver and program passes
│       ├── builtin_interfaces.rs Built-in SPL/core interface injection
│       ├── builtin_iterators.rs Built-in Iterator / IteratorAggregate metadata
│       ├── builtin_json.rs    JsonException / JsonSerializable metadata
│       ├── builtin_spl_classes.rs SPL class metadata orchestration
│       ├── builtin_spl_classes/ Focused SPL container and iterator metadata builders
│       ├── builtin_spl_exceptions.rs SPL exception hierarchy metadata
│       ├── builtin_stdclass.rs stdClass dynamic-property metadata
│       ├── builtin_types/     Shared builtin class/type helper predicates
│       ├── builtins/          Registry integration plus compiler-resident language-construct checks
│       ├── callables/         Closure, extern-callable, and first-class callable signature resolution
│       ├── extern_decl.rs     Extern declaration validation
│       ├── functions.rs       Function-checking module root / orchestration
│       ├── functions/         Call validation, signature resolution, return collection
│       ├── inference/         Focused expression and object inference helpers
│       ├── method_pass.rs     Method pre-declaration and override checking
│       ├── schema/            Class, interface, enum, and declaration validation
│       ├── stmt_check.rs      Statement-checking module root
│       ├── stmt_check/        Assignment and control-flow statement checks
│       ├── type_compat.rs     Type-compatibility module root
│       ├── type_compat/       Declaration, object, pointer, and union compatibility helpers
│       ├── yield_validation/  Generator return coercion and yield-scope validation
│       └── ...
│
├── codegen/
│   ├── mod.rs                 Active EIR → target assembly entry point
│   ├── context.rs             Per-function lowering state and value placement
│   ├── shared_state.rs        Module-wide artifacts shared across function contexts (callable descriptor/wrapper/invoker dedup)
│   ├── local_analysis.rs      Precomputed local-slot facts (explicit stores, ref-cell representation, owned parameters)
│   ├── frame.rs               EIR frame layout and local/temporary slots
│   ├── frame/                 Frame-layout unit tests
│   ├── stack_numeric.rs       Escape/lifetime proofs for frame-local checked numeric cells
│   ├── stack_numeric/         Numeric frame-cell lifetime proofs, retirement analysis, and unit tests
│   ├── block_emit.rs          Basic-block scheduling and emission
│   ├── block_layout.rs        Hot/cold block order and compare-and-branch fusion
│   ├── parallel_moves.rs      Direct scalar moves for integer, boolean, and float block arguments
│   ├── machine_peephole.rs    Late cleanup of redundant moves, reloads, and jumps to the next label
│   ├── lower_inst.rs          EIR instruction lowering dispatcher
│   ├── lower_inst/            Target-aware instruction, typed runtime-target, callable, object, ownership, conversion, and constant-multiply strength-reduction lowerers
│   ├── lower_inst/runtime_calls.rs Typed RuntimeCallTarget dispatcher with no PHP-name lookup
│   ├── lower_inst/runtime_functions/ Bounded RuntimeFnId backend implementation groups
│   ├── lower_term.rs          EIR terminator lowering
│   ├── value_placement.rs     Linear-scan register and stack value placement
│   ├── runtime_callable_invoker.rs Runtime callable-descriptor invocation lowering
│   ├── function_variants.rs   Include-loaded function-variant dispatcher emission
│   ├── literal_defaults.rs    Literal property defaults → backend-native values
│   ├── eval_*_helpers.rs      Eval-to-native bridge helpers: arguments, callables, class constants, constructors, error handlers, methods, properties, ref args, reflection (+ owners), static properties, and values (13 files)
│   ├── shared_*.rs            Shared once-per-program helper frames: the count() TypeError guard, mbstring callable dispatch, the boxed-mixed __toString ladder, the shared property-read ladder, the literal-name property read and write frames for boxed receivers, their common helper-frame plumbing, and the module-wide state that dedupes callable descriptors and owns the label counter (8 files)
│   ├── fibers.rs              Fiber-aware EIR codegen integration
│   └── web.rs                 `--web` program-entry lowering
│
├── codegen_support/
│   ├── mod.rs                 Shared codegen metadata registries and support re-exports
│   ├── driver_support.rs      Runtime object, deferred callable, boxing, and hash-key helpers
│   ├── arrays.rs              Shared array value-type metadata stamping helpers
│   ├── callable_descriptor.rs Callable descriptor metadata and materialization
│   ├── callable_dispatch.rs   Runtime callable dispatch-table emission
│   ├── callable_invoker_args.rs Descriptor-invoker argument cloning and Mixed boxing helpers
│   ├── compilation_context.rs Compile-scoped target, data, runtime-feature, and metadata state
│   ├── declaration_order.rs   Stable declaration ordering shared by metadata emitters
│   ├── emitted_classes.rs     Emitted-class selection and class-table metadata
│   ├── value_boxing.rs        Shared runtime-value and owned-value boxing into Mixed cells
│   ├── wrappers/              Shared callback and fiber wrapper emitters
│   ├── interface_wrappers.rs  Interface dispatch return-shape adapters
│   ├── dynamic_new.rs         Builtin-class allow-list metadata for dynamic object construction
│   ├── hash_crypto.rs         `hash()` / `hash_hmac()` routing through the elephc-crypto staticlib
│   ├── iconv_bridge.rs        `iconv*()` entry-point publication into runtime function-pointer slots
│   ├── bcmath.rs              BCMath bridge entry-point publication and call lowering
│   ├── curl.rs                Curl bridge entry-point publication and runtime slots
│   ├── phar_stream.rs         `phar://` URL and PHAR archive metadata parsing for I/O lowering
│   ├── runtime_features.rs    Runtime helper-family derivation keeping optional native link deps pay-for-use
│   ├── stream_filters/        zlib/bzip2/iconv stream-filter attachment helper emitters
│   ├── tls.rs                 TLS bridge entry-point publication into runtime function-pointer slots
│   ├── try_handlers.rs        Stack-layout constants for EIR exception-handler slots
│   ├── reflection.rs          Shared ReflectionAttribute materialization helpers
│   ├── prescan.rs             Constant pre-scan feeding EIR lowering
│   ├── program_usage.rs       Required-class analysis feeding metadata emission
│   ├── program_usage/         Required-class scanners
│   ├── abi/                   Target-aware calling convention helpers
│   │   ├── mod.rs             Public ABI helpers
│   │   ├── bootstrap.rs       Program entry / bootstrap helpers
│   │   ├── calls/             Call-site argument / result wiring
│   │   ├── call_operand_scope.rs Short-lived owner slots published in the exception cleanup activation chain
│   │   ├── eval_objects.rs    Eval-bridge query: does a raw object belong to an eval-declared class with `__toString()`
│   │   ├── frame.rs           Stack frame prologue / epilogue
│   │   ├── registers.rs       Register names per architecture
│   │   ├── symbols.rs         Symbol / literal address loading
│   │   ├── tests.rs           ABI unit-test module root
│   │   ├── tests/             ABI unit tests (`basics.rs`, `arguments.rs`, `frame_addresses.rs`, `symbols.rs`, `linux_x86_64.rs`)
│   │   └── values.rs          Push/pop/load/store by PhpType
│   ├── platform/              Target selection and Linux transforms
│   │   ├── mod.rs             Platform module root, re-exports Platform / Arch / Target
│   │   ├── target.rs          Platform / Arch / Target definitions and derived codegen properties
│   │   ├── linux_transform.rs Linux post-emit transforms, syscall mapping, C-symbol remapping
│   │   └── toolchain.rs       Assembler / linker invocation
│   ├── cdylib.rs              Owned-string boundary orchestration + lifecycle/status/error/memory symbols
│   ├── cdylib/boundary.rs     Recoverable scalar wrappers + nested boundary/concat state
│   ├── cdylib/owned_string.rs Caller-owned binary-string ABI helpers
│   ├── cdylib/phpext.rs       PHP-visible handler trampolines and request-boundary state exchange
│   ├── visibility.rs          ELF hidden / Mach-O private visibility for internal cdylib globals
│   ├── sentinels.rs           Null representation selection (sentinel vs tagged) and constants
│   ├── data_section.rs        String/float literal .data section
│   ├── emit.rs                Assembly text buffer plus independent PIC/cdylib-boundary modes
│   │
│   └── runtime/               Runtime routines and target-specific emission helpers
│       ├── mod.rs             Runtime module boundary; re-exports the emission entry points
│       ├── data/              Fixed, user-program, and instanceof runtime data tables (6 files)
│       ├── diagnostics.rs     Suppressible runtime-warning channel used by `@`
│       ├── eval_bridge.rs     C-ABI value, callable, class, and runtime hooks used by Magician
│       ├── eval_scope.rs      Core materialized-scope helpers usable without the interpreter
│       ├── emitters.rs        `emit_runtime()` orchestration — emits every runtime category in a fixed order
│       ├── emitters/          Managed-value and platform-facing runtime orchestration (3 files)
│       ├── numeric.rs         Shared numeric parsing and conversion emitters
│       ├── resource_ids.rs    Runtime resource-kind identifiers shared by cleanup paths
│       ├── round_mode.rs      PHP rounding-mode constants used by runtime helpers
│       ├── sysv_call_alignment.rs x86_64 SysV nested-call stack-alignment helpers
│       ├── strings/           itoa, concat, resource display, ftoa, sprintf, hashes, iconv, mbstring, parse_url, and conversion helpers (144 top-level Rust files + 70 nested Rust helpers)
│       ├── arrays/            heap_alloc, heap_free, array_free_deep, array_grow, hash_grow, hash_*, mixed boxing/freeing, mixed instanceof, sort, usort, refcount, gc/decref dispatch, ... (244 top-level Rust files + 26 nested target/debug/test helpers)
│       ├── callables/         Runtime `is_callable()` fallback, descriptor release, and Closure conversion and binding, and the shared invoker exit routines (9 files)
│       ├── compare/           Loose/strict comparison and truthiness helpers (6 top-level Rust files + 1 nested object-conversion helper)
│       ├── io/                fopen, fgets, fread, stat, streams, sockets, filters, scandir, ... (152 top-level Rust files + 2 nested response-metadata and user-filter helpers)
│       ├── buffers/           Generation-safe handle resolution, allocation/free, length, bounds/size/use-after-free diagnostics (8 files incl. mod.rs)
│       ├── bcmath/            Target-aware C-ABI marshalling for exact decimal bridge calls (3 files incl. target assembly)
│       ├── curl/              Easy, multi, share, callback, multipart, error, and version bridge adapters (14 files)
│       ├── eval_bridge/       Magician value, array, cast, reflection, clone, mbstring, output, and builtin adapters (46 top-level files + 1 nested output helper)
│       ├── exceptions.rs      Exception runtime module root / re-exports
│       ├── exceptions/        cleanup frames, handler dispatch, dynamic instanceof, matching, throwing, and Throwable helpers (28 top-level Rust files + 4 nested cleanup and uncaught-report helpers)
│       ├── pdo/               Target-aware PDO callable callback adapters (5 files)
│       ├── system/            build_argv, time, getenv, shell_exec, date/JSON/strtotime, serialize/unserialize, preg_*, getopt, ini parsing, assertions, tick functions, time limit, highlight, ... (65 top-level Rust files + 82 nested Rust files)
│       ├── pointers/          ptoa, ptr_check_nonnull, str_to_cstr, cstr_to_str, ptr_read_string, ptr_write_string, ... (7 files)
│       ├── fibers/            stack allocation/free, context switch, entry trampoline (5 top-level files) + `api/` (4 target-aware public API helper files)
│       ├── objects/           stdClass, object handles, Mixed property/index autovivification, object-vars/export, destructor dispatch, and new-by-name helpers (22 files)
│       ├── reference_cells/   Native reference bindings, validation roots, and property lifecycles (15 files)
│       ├── spl/               SplDoublyLinkedList and SplFixedArray runtime container helpers, including shared PHP offset conversion (4 files)
│       ├── generators/        Generator frame layout and fiber-backed coroutine __rt_gen_* helpers (3 files)
│       └── zval/              Zval bridge packing, unpacking, type, and lifetime helpers (12 files)
│
│
└── errors/
    ├── mod.rs                 CompileError, error trait
    ├── report.rs              Error formatting
    └── sink.rs                Routes warnings, deprecations and notes to the terminal or to the per-thread collector of the library API

crates/elephc-chopper/src/syntax/   Lexer, parser, AST, spans, and names; `src/lib.rs` re-exports them as `lexer`, `parser`, `span`, and `names`
├── span.rs                    Source position (line, col) plus source identity
├── names.rs                   Qualified/FQN name model + assembly symbol mangling
│
├── lexer/
│   ├── mod.rs                 tokenize() -> Vec<SpannedToken> (Token + TokenMetadata)
│   ├── token.rs               Token enum
│   ├── cursor.rs              Byte-level source reader
│   ├── scan.rs                Main scanning loop, operators
│   ├── qualified_names.rs     Reserved words that are segments of a qualified name become identifier tokens
│   ├── literals.rs            String, number, variable, keyword scanning entry point
│   └── literals/              Identifier, number, and string literal scanners
│
└── parser/
    ├── mod.rs                 parse() → Program
    ├── ast/                   ExprKind, StmtKind, BinOp, CastType
    ├── expr/                  Pratt parser passes and expression helpers
    ├── stmt/                  Statement parsing, assignment, functions, OOP, namespaces, FFI
    ├── ticks.rs               `declare(ticks=N)` tracking and `__elephc_tick(N)` call insertion
    └── control.rs             if, while, for, do-while, foreach, try/catch/finally

crates/
├── elephc-builtin-contract/   Dependency-neutral builtin catalog and signatures
├── elephc-bcmath/             Pure-Rust arbitrary-precision decimal bridge for PHP `bc*()` functions and immutable `BcMath\Number` objects
├── elephc-chopper/            PHP scanner, parser, AST, and tokenizer validation
├── elephc-crypto/             Pure-Rust bridge staticlib behind PHP's `ext/hash`: digests, HMAC, PBKDF2/HKDF key derivation, and mhash
├── elephc-curl/               Static libcurl easy, multi, share, callback, and multipart bridge
├── elephc-ffi/                PHP `ext/ffi` bridge: C declaration parser, CData/CType model, and dynamic C calls over bundled libffi
├── elephc-fileinfo/           Binary-safe fileinfo bridge over the managed libmagic package
├── elephc-filter/             PHP validation, sanitization, and request-input filter bridge
├── elephc-ftp/                Pure-Rust FTP and explicit-FTPS client bridge, a port of php-src's `ftp.c` protocol engine
├── elephc-generics/           Shared structural generic type terms, binding, and variance for AOT compilation and Magician
├── elephc-gmp/                Arbitrary-precision integer engine over the managed libgmp package
├── elephc-iconv/              Charset-conversion and RFC 2047 MIME bridge staticlib behind PHP `iconv*()`
├── elephc-image/              Pure-Rust image bridge staticlib (GD, Exif, Imagick, Gmagick, Cairo C ABI)
├── elephc-instr/              Exact profiling instrumentation runtime
├── elephc-intl/               `ext/intl` bridge over the managed ICU package and its C++ shim
├── elephc-magician/           Embedded PHP interpreter, EvalIR bytecode and tree-walk execution, native bridge, and REPL input
├── elephc-mbstring/           Shared mbstring engine and native bridge with managed Oniguruma-backed mbregex
├── elephc-memory-contract/    Charges bridge allocations against the program's memory_limit
├── elephc-monitoring-contract/ Typed monitoring policy shared by the compiler and every bridge
├── elephc-openssl/            Symmetric-cipher bridge over the managed openssl-crypto default provider
├── elephc-password/           Core `password_*` bcrypt provider
├── elephc-pcntl/              Unix process control, wait, exec, priority, and signal bridge staticlib
├── elephc-pdo/                Multi-driver database bridge staticlib behind the PDO prelude
├── elephc-pgsql/              Procedural PostgreSQL bridge over the managed libpq package
├── elephc-phar/               Pure-Rust PHAR/tar/zip archive bridge for `phar://` runtime paths
├── elephc-probe/              Sampled profiling and authenticated service endpoint
├── elephc-proc/               `posix_spawn`-backed `proc_open()` family bridge and C ABI
├── elephc-process-context/    Shared worker signal deferral and child-process inheritance
├── elephc-random/             Pure-Rust `ext/random` engines, CSPRNG, and global Mt19937 state bridge
├── elephc-readline/           Pure-Rust line editor bridge behind `ext/readline`: termios sessions, GNU Readline's emacs keymap, history, completion
├── elephc-reference/          Dependency-neutral native property-reference metadata and validation
├── elephc-sodium/             libsodium-backed `ext/sodium` engine and C ABI
├── elephc-sysv/               Host System V message queue, semaphore, and shared-memory bridge (Linux and macOS)
├── elephc-tidy/               ext/tidy bridge over the catalog's static libtidy 5.8.0
├── elephc-tls/                TLS bridge for the `https://` stream wrapper
├── elephc-tokenizer/          Standalone C bridge for the PHP tokenizer APIs
├── elephc-tz/                 IANA timezone-introspection bridge staticlib with baked tz tables
├── elephc-uri/                PHP 8.5 `ext/uri` bridge for RFC 3986 and WHATWG URL values
├── elephc-web/                Prefork HTTP bridge with compile-time worker/pool/request isolation
├── elephc-zend/               PHP extension ABI implementation for hosted PECL/PIE extensions
├── elephc-xml/                XML, XMLWriter, and SimpleXML bridge over the catalog's static libxml2
└── elephc-zip/                ZipArchive and procedural zip bridge over the managed libzip package

shared/                        Files the compiler embeds and a bridge crate also reads, kept outside
│                              every crate so the published compiler crate carries them
├── tz/                        Baked tz tables and their generator (elephc-tz, Magician, compiler)
└── zend/                      Extension macros, header list and value layout (elephc-zend), plus
                               committed snapshots of its generated ABI header and layout facts
```

## ARM64 calling conventions

| What | Register | Notes |
|---|---|---|
| Integer result | `x0` | After emit_expr for Int/Bool/Void/Resource |
| Float result | `d0` | After emit_expr for Float |
| String result | `x1` (ptr), `x2` (len) | After emit_expr for Str |
| Array result | `x0` (heap ptr) | After emit_expr for Array/AssocArray/Iterable |
| Mixed result | `x0` (heap ptr) | Pointer to boxed mixed cell |
| Object result | `x0` (heap ptr) | After emit_expr for Object |
| Pointer / Buffer / Packed / Callable result | `x0` | Raw address, opaque generation-safe buffer handle, packed-record pointer, or callable descriptor pointer |
| Function args (int) | `x0`-`x7` | Int/Bool/Resource/Array/AssocArray/Iterable/Mixed/Object/Pointer/Buffer/Packed/Callable/Union = 1 reg, Str = 2 regs |
| Function args (float) | `d0`-`d7` | Separate index from int regs |
| Frame pointer | `x29` | Saved in prologue |
| Link register | `x30` | Saved in prologue |
| Stack locals | `[x29, #-offset]` | Negative offsets from frame pointer |
| Null sentinel | `0x7FFFFFFFFFFFFFFE` | Distinguished from real integers |

## FFI pipeline

FFI declarations are parsed into dedicated AST nodes:

- `StmtKind::ExternFunctionDecl`
- `StmtKind::ExternClassDecl`
- `StmtKind::ExternGlobalDecl`

During type checking, extern declarations are registered in dedicated maps that are carried into codegen:

- `extern_functions`: extern signatures exposed through the C ABI
- `extern_classes`: flat C struct layout metadata
- `extern_globals`: native global symbols loaded through the linker

The checker registers extern and packed classes before the interface and class schema passes,
because class members name them too (`public buffer<Vec2> $data`, `public ptr<Point> $p`, or a
generic argument such as `Store<Vec2>`). Duplicate detection against ordinary classes therefore
reads the pre-declared class names rather than the finished class table.

Extern calls differ from ordinary elephc function calls in four important ways:

1. Codegen dispatches extern functions before built-ins, so an `extern function strlen(...)` declaration really calls C `strlen`, not the elephc builtin.
2. `string` arguments are converted with `__rt_str_to_cstr`, which allocates a null-terminated C buffer that is valid for the duration of the native call and is released immediately after the call returns. A `?string` parameter (`ExternAbiType::NullableCStr`) passes PHP null as a NULL `char *` instead, deciding a boxed `string|null` argument from its runtime tag; its cleanup slot then holds NULL, which `__rt_heap_free` ignores. A boxed array or object is a fatal error there, so no PHP code (`__toString()`, an error handler) can throw while earlier arguments' C copies exist only on the temporary stack.
3. `string` return values are converted with `__rt_cstr_to_str`, which treats the returned `char *` as borrowed and copies bytes back into an owned elephc string. A `?string` return boxes a NULL `char *` as PHP null and moves the owned copy of any other pointer into a Mixed box, because the call is typed `string|null`.
4. `extern class` layouts are available to pointer-oriented codegen too, so `ptr_sizeof("StructName")` and `ptr_cast<StructName>($p)->field` use the same checked layout metadata recorded by the type checker. The checker lays fields out with natural C alignment (`ctype_field_layout` in `src/types/ffi.rs`) and keeps each field's C shape (`ExternFieldInfo::abi`), and `src/codegen/lower_inst/objects/extern_fields.rs` turns `prop_get`/`prop_set` on a `ptr<StructName>` receiver into width-aware loads and stores, the extern sibling of the packed-class `ptr<T>` route.

`callable` FFI parameters pass a user-defined elephc function by address. The function name is provided as a string literal at the call site, and codegen loads the address of the compiled mangled function symbol before branching into C. Namespaced functions therefore still map to unique assembly labels after canonicalization.

## Namespace resolution and symbol mangling

Namespace syntax is preserved through parsing and include resolution, then normalized by `src/name_resolver/` before type checking or codegen sees the program. That pass:

- tracks the current `namespace` scope
- applies `use`, `use function`, and `use const` aliases, including group-use forms
- resolves class/interface/trait/function/constant references to canonical fully-qualified names
- rewrites supported string-literal callbacks such as `call_user_func("name", ...)` to the resolved target name; `function_exists($name)` keeps PHP's introspection semantics instead — a literal name is not namespace-resolved, and a dynamic name is matched at run time against the declared-function set baked into the binary
- flattens namespace-only AST statements so downstream passes operate on a simpler canonical AST

`crates/elephc-chopper/src/syntax/names.rs` is the shared utility layer for this work. It defines the internal `Name` representation plus common helpers for:

- canonical declaration names
- namespace qualification rules
- assembly symbol mangling for functions, methods, and static storage

Because codegen receives canonical names, namespaces do not require special cases in most later passes: mangled labels are derived centrally from the final fully-qualified name.

First-class callable syntax rides on the same canonical naming pipeline. The parser emits a dedicated callable-target node, the checker validates the target statically, and codegen lowers it to a synthesized wrapper function plus a static callable descriptor. Instance-method targets and `static::` targets use the same hidden-capture channel as closures to forward the receiver or called-class context into that wrapper; indirect call sites load the descriptor's entry slot before invoking the wrapper.

## Runtime memory layout

### Array header (heap-allocated)

```
Offset  Size  Field
  0      8    length    (current number of elements)
  8      8    capacity  (allocated slots)
 16      8    elem_size (8 for Int, 16 for Str)
 24      ...  elements  (contiguous)
```

### Buffer handle and descriptor registry (for `buffer<T>`)

```
Public 64-bit handle: [generation:u32][descriptor index:u32]

Descriptor offset  Size  Field
  0                  8    payload pointer
  8                  8    logical element count
 16                  8    element stride
 24                  8    generation slot (low u32 used)
 32                  8    active marker
 40                  8    free-list successor index
```

`buffer<T>` is deliberately separate from the PHP array/hash runtime path. The static registry has 4096 usable 48-byte descriptors plus reserved index zero. Every length, read, write, and free operation resolves the handle and requires a matching non-zero generation on an active descriptor before consulting its metadata. The payload is a separate allocation in the compiler-managed heap and contains exactly the zero-initialized `length * stride` bytes. Codegen then uses the checked static element type plus the descriptor stride to emit direct address arithmetic and scalar loads/stores, or typed packed-field access for `buffer<PackedType>`. Freeing invalidates the descriptor before releasing the detached payload; eligible slots are recycled with an incremented generation so stale aliases cannot revive.

`match` expressions stay in the normal expression pipeline. When the source omits `default`, codegen now emits a branch to a dedicated runtime fatal helper (`__rt_match_unhandled`) instead of falling through to an undefined result.

### Runtime BSS and data symbols

The runtime data emission in `src/codegen_support/runtime/data/` is split into `emit_runtime_data_fixed()` for shared heap buffers, diagnostics, and lookup tables, plus `emit_runtime_data_user()` for globals, statics, enum-case storage, metadata derived from the user's program, and dynamic `instanceof` lookup names:

| Symbol group | Symbols | Purpose |
|---|---|---|
| String scratch | `_concat_buf`, `_concat_off` | Temporary string results for expression evaluation |
| CLI globals | `_global_argc`, `_global_argv` | Saved OS argument state used to build `$argv` |
| Heap allocator | `_heap_buf`, `_heap_off`, `_heap_free_list`, `_heap_small_bins`, `_heap_bin_marks`, `_heap_debug_enabled`, `_heap_max` | Heap storage plus general/small-bin allocator metadata, the per-granule bin marks behind the O(1) double-free check, and heap-debug toggle |
| Buffer registry | `_buffer_registry`, `_buffer_registry_free`, `_buffer_registry_next` | Static generation-safe descriptors, recycled-slot free-list head, and next never-issued descriptor index |
| Runtime diagnostics | `_rt_diag_suppression`, `_rt_diag_pending_*`, `_php_diagnostic_*`, `_diag_*`, `_heap_err_msg`, `_arr_cap_err_msg`, `_ptr_null_err_msg`, `_buffer_bounds_msg`, `_buffer_uaf_msg`, `_buffer_alloc_size_msg`, `_buffer_registry_exhausted_msg`, `_match_unhandled_msg`, `_uncaught_exc_msg`, `_instanceof_target_type_msg`, `_heap_dbg_*` | Suppressible and deferred warning state/text plus source locations, runtime error messages, and heap-debug summary/failure strings |
| GC statistics and cycle state | `_gc_allocs`, `_gc_frees`, `_gc_live`, `_gc_peak`, `_gc_enabled`, `_gc_collecting`, `_gc_freeing_unreachable`, `_gc_pin_head`, `_gc_pending_throw`, `_gc_release_suppressed`, `_gc_runs`, `_gc_collected`, `_gc_application_started`, `_gc_*_started`, `_gc_*_time`, `_gc_destructor_depth` | Allocation/free/live-byte counters, collector lifecycle and timing state, pinned roots, and deferred throws |
| Exception and handler state | `_exc_handler_top`, `_exc_call_frame_top`, `_exc_value`, `_magic_set_guard_head`, `_php_error_handler_*`, `_php_exception_handler_*`, `_class_parent_ids` | Active exception and cleanup stacks, current user handlers with heap-backed restore stacks, magic-set recursion guard, and parent links used for catch matching |
| Reference and resource tracking | `_rt_unmanaged_ref_borrow_top`, `_resource_inventory_head`, `_resource_inventory_tail` | Active unmanaged array-element borrow plus the heap-backed resource-incarnation inventory used by `get_resources()` |
| Include-once guards | `_include_once_<hash>` | Per-resolved-file loaded flags used by `include_once` / `require_once` runtime guards |
| Include-loaded function variants | `_fn_variant_active_<function>` | Active hidden implementation pointer for a function loaded through an include point |
| I/O scratch | `_cstr_buf`, `_cstr_buf2`, `_eof_flags`, `_principal_lookup_buf`, `_etc_passwd_path`, `_etc_group_path`, `_principal_lookup_read_mode` | Syscall-oriented C-string scratch buffers, EOF bookkeeping, and passwd/group lookup state for `chown()` / `chgrp()` name resolution |
| String/runtime tables | `_fmt_g`, `_b64_encode_tbl`, `_b64_decode_tbl` | Formatting and lookup tables for runtime helpers |
| Monitoring and value rendering | `elephc_probe_trace_fn`, `elephc_trace_active`, `elephc_instr_live_ptr`, `_vd_ref_prefix`, `_vd_amp` | Trace handoff and propagation state, live-heap counter address, and the `var_dump()` reference marker |
| JSON/date state and tables | `_json_last_error`, `_json_active_flags`, `_json_active_depth`, `_json_indent_depth`, `_json_depth_limit`, `_json_validate_*`, `_json_decode_assoc`, `_json_error_*`, `_json_true`, `_json_false`, `_json_null`, `_json_err_msg_*`, `_json_err_msg_table`, `_json_err_loc_*`, `_json_int_max_str`, `_json_int_min_str`, `_day_names`, `_month_names`, `_strtotime_*` | Runtime JSON state, JSON literal/error lookup data, decode error-location fragments, bigint thresholds, date lookup tables, and `strtotime()` keyword/unit tables |
| User-dependent storage | `_gvar_<name>`, `_static_<func>_<name>`, `_static_<func>_<name>_init`, `_static_prop_<class>_<prop>`, enum-case `.comm` symbols via `enum_case_symbol(...)` | Global/static local storage, class static-property storage, plus singleton backing slots for enum cases |
| Class/interface metadata tables | `_instanceof_target_count`, `_instanceof_target_entries`, `_instanceof_name_*`, `_interface_count`, `_interface_method_ptrs`, `_interface_methods_<id>`, `_class_interface_ptrs`, `_class_interfaces_<id>`, `_class_interface_impl_<class>_<iface>`, `_classes_by_name`, `_classes_by_name_count`, `_generator_class_id`, `_fiber_class_id`, `_fiber_error_class_id`, `_class_gc_desc_count`, `_class_gc_desc_ptrs`, `_class_gc_desc_<id>`, `_class_destruct_ptrs`, `_class_vtable_ptrs`, `_class_vtable_<id>`, `_class_static_vtable_ptrs`, `_class_static_vtable_<id>`, `_class_tostring_count`, `_class_tostring_ptrs`, `_class_iface_method_count`, `_class_serprop_declaring_ptrs`, `_class_serprop_declaring_missing`, `_class_serprop_declaring_<id>` | Dynamic `instanceof` lookup names, case-insensitive `new $name()` class lookup table, built-in runtime-managed class ids, per-interface method-order metadata, per-class property traversal metadata, per-class `__destruct` pointers, and instance/static dispatch tables |

### Heap allocator

128MB (by default) free-list + bump hybrid allocator in BSS (`_heap_buf`). Each allocation has a uniform 16-byte header: `[size:4][refcount:4][kind:8]` — a 32-bit block size, a 32-bit reference count, and an 8-byte heap-kind tag shared by arrays, hashes, objects, boxed mixed cells, persisted strings, and raw helper buffers. The allocator keeps one exact size-class bin per 8-byte payload size up to 2048 bytes in `_heap_small_bins` ahead of the general address-ordered free list, so allocating and freeing such blocks is one push or pop whatever the number of free blocks; `__rt_heap_consolidate` merges the binned blocks in one pass over the heap when the bump end is full, before the allocator reports exhaustion. When memory is freed (via `__rt_heap_free`), tail blocks still fold directly back into `_heap_off`, non-tail blocks up to 2048 bytes are cached in their exact size class, and larger blocks remain in the ordered free list where adjacent neighbors are coalesced and any free chain that reaches the current bump tail is trimmed back into the bump pointer. New allocations pop the matching exact bin first, then the general free list (splitting oversized free blocks when needed), and only bump allocate when neither path can satisfy the request. Reference counting (`__rt_incref`, `__rt_decref_array`, `__rt_decref_hash`, `__rt_decref_mixed`, `__rt_decref_object`) still handles the common acyclic case, while arrays and hashes now add copy-on-write splitting through `__rt_array_ensure_unique` / `__rt_hash_ensure_unique` plus shallow clone helpers before mutating shared containers. The low 16 bits of the kind word are now persistent container metadata: low byte = heap kind, bits 8-14 = indexed-array `value_type`, bit 15 = copy-on-write container flag, and higher bits remain reserved for transient cycle-collector state. Heap kind tags now use `0=raw/untyped`, `1=string`, `2=indexed array`, `3=assoc/hash`, `4=object`, `5=boxed mixed`, giving the runtime a uniform discriminator regardless of payload layout. With `--heap-debug`, the runtime validates both the ordered free list and the exact size-class bin chains on allocator/free mutations, traps on double free or zero-refcount `incref`/`decref` paths, poisons freed payload bytes, and prints an end-of-process summary with alloc/free counts, live blocks, live bytes, and the peak live-byte watermark. With `--gc-stats`, generated programs also print allocation/free counters to stderr at exit without enabling the heavier heap-debug checks. Fiber execution state uses dedicated BSS slots (`_fiber_current`, `_fiber_main_saved_sp`, `_fiber_main_saved_exc`, `_fiber_main_saved_call_frame`) plus guarded per-fiber stacks allocated with `mmap`; Fiber objects release those stacks through `__rt_fiber_free_stack` during object deep-free. EIR attaches an ownership state to each SSA value in `src/ir/value.rs`: `NonHeap`, `Owned`, `Borrowed`, `MaybeOwned`, `Persistent`, or `Moved`. Lowering emits explicit acquire, release, and assignment-copy operations at PHP ownership boundaries. Owned heap values and borrowed aliases require different cleanup, including on exceptional exits. Mixed heap releases use `__rt_decref_any`, while object and container releases use runtime kind tags and per-class GC descriptors to discover nested children. Configurable via `--heap-size=BYTES` (minimum 64KB), `--gc-stats`, and `--heap-debug` for runtime verification. Bounds-checked with fatal error on overflow.

### Hash table header (heap-allocated, for associative arrays)

```
Offset  Size  Field
  0      8    count       (number of occupied entries)
  8      8    capacity    (number of slots)
 16      8    value_type  (coarse summary: 0=int, 1=str, 2=float, 3=bool, 4=array, 5=assoc, 6=object, 7=mixed, 8=null)
 24      8    head        (slot index of first inserted entry, or -1)
 32      8    tail        (slot index of last inserted entry, or -1)
 40      8    entries     (owned pointer to separate storage, each entry is 64 bytes)
 48      8    pins        (physical lifetime roots excluded from PHP copy-on-write ownership)
```

Each hash table entry:

```
Offset  Size  Field
  0      8    occupied   (0=empty, 1=occupied, 2=tombstone)
  8      8    key_ptr    (pointer to key string)
 16      8    key_len    (key string length)
 24      8    value_lo   (value or pointer)
 32      8    value_hi   (string length, or unused for single-word payloads)
 40      8    value_tag  (authoritative per-entry runtime tag)
 48      8    prev       (previous inserted slot, or -1)
 56      8    next       (next inserted slot, or -1)
```

Lookups still use FNV-1a hashing with linear probing for collision resolution, but language-visible iteration follows the `head -> next -> ... -> tail` insertion-order chain. The header `value_type` is now only a coarse summary; correctness-critical runtime paths read each entry's `value_tag` instead. For the full runtime layout and iteration contract, see [Memory Model](memory-model.md).

### Object layout (heap-allocated)

```
Offset  Size  Field
  0      8    class_id  (identifies which class this object belongs to)
  8     16    prop[0]   (first property — 16 bytes regardless of type)
 24     16    prop[1]   (second property)
 ...    ...   ...
```

Total size: `8 + (num_properties × 16)`. Properties are stored at fixed offsets determined at compile time in parent-first order across the inheritance chain. Property access is `base + resolved_property_offset`.

### Method dispatch

- Instance methods: codegen resolves a stable slot number from the static class metadata, then uses the object's `class_id` to load the concrete class vtable entry and `blr` to the implementation. The object pointer is still passed as the first argument in `x0` (as `$this`).
- Private instance methods are excluded from the vtable and emitted as direct calls within the declaring class, preserving PHP's lexical binding for parent-private helpers.
- Final methods and methods on a statically known final class call the emitted implementation directly, including inherited implementations. This also applies to generic instantiations with fixed arguments, such as `Buffer<int>`, using the shared proof in `generics::dispatch::has_fixed_instantiation`. Instantiations whose object arguments can widen retain vtable dispatch because the actual instantiation may have its own lexical body and static storage. Literal-parameter guards on final generic declarations select the actual runtime class without requiring an inheritance edge, preserving the declaring instantiation's name in `TypeError` messages. Ordinary `->` calls on overridable base-class receivers retain their hierarchy-based guards and vtable dispatch. The same rule applies to nullable receivers after their null guard and uses the target's ordinary physical or source ABI entry. A method-defined closure captures `$this` as boxed `Mixed`, so rebinding selects the actual runtime class before this rule applies.
- Interfaces and abstract classes are enforced at compile time. Runtime method calls still use the existing class vtables, while dedicated interface metadata tables are emitted alongside the class metadata for roadmap-aligned interface bookkeeping and future dispatch work.
- Static methods: `bl _static_ClassName_methodName`. No object pointer is passed.
- `self::method()` / `parent::method()`: emitted as direct lexical calls, but static targets still forward the current "called class" id for later `static::` lookups.
- `static::method()`: uses a per-class static-method table keyed by the forwarded called-class id, so late static binding works across inherited static overrides.
- Undefined property reads can fall back to `__get($name)`, and undefined property writes can fall back to `__set($name, $value)`, reusing the same instance-method dispatch path once the type checker has validated those magic methods.
- Object values used in string contexts can fall back to `__toString()`, which is enforced by the type checker and lowered through the same instance-method dispatch machinery.

Traits are flattened into the owning class before inheritance metadata is built. That means trait members participate in the same inherited property layout and vtable construction as ordinary class members after `use` / `as` / `insteadof` resolution.

### String buffer

Heap-sized scratch buffer in BSS (`_concat_buf`, sized by `--heap-size`). Used by `itoa`, `concat`, `strtolower`, and all string-producing runtime routines. Reset to offset 0 at the start of each statement. Strings that need to persist beyond the current statement are copied to the heap via `__rt_str_persist`.

### I/O buffers

Two 4KB C-string conversion buffers (`_cstr_buf`, `_cstr_buf2`) are still used by low-level I/O helpers and syscalls. FFI string calls do not use these scratch buffers anymore; they allocate per-call C strings through `__rt_str_to_cstr` so multiple string arguments remain valid across the same native call and are then released as soon as control returns from C. Memoir owns the growable per-descriptor tables, their allocation and reset protocol, and typed access to scalar bytes and words, native handles, connect-host pairs and user-filter instance pairs. The EOF table (`_eof_flags`) tracks end-of-file state for any descriptor number; `__rt_fread` sets it on a zero-byte read, and keeps reading a short plain-file read (a regular file not tagged in `_php_wrapper_fds`, which marks the standard streams at startup and `php://stdin`/`php://fd/N` duplicates; the open paths that can yield a regular file, `__rt_fopen` and `__rt_tmpfile`, reset the tag, and the close paths clear it only defensively) until the request fills or such a read occurs, as PHP's plain-file stream does. `chown()` / `chgrp()` string-name variants resolve local principals by scanning `/etc/passwd` and `/etc/group` through `_principal_lookup_buf` and fixed path/mode literals, avoiding NSS calls in static Linux binaries.
