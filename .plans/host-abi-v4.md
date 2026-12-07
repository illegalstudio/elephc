# Host ABI v4 — rich values and contexts for native C/Rust hosts

Status: **design locked after external review (2026-12-07); Phase 0, v4 contract, handle table and string bridge delivered in single PR #2682; arrays and real runtime hooks next.**
Scope: in-process embedding (Rust/Tauri hosts) and distribution (third-party C/Rust
hosts), with rich values and, later, multiple host threads.

This plan supersedes the ABI-v4 sketch reviewed by GLM 5.3-flash, MiniMax M3.1-flash,
Mistral Large 4 and GLM 5.4. All four accepted the direction with changes; this file
records the accepted changes.

## Implementation status (2026-12-07)

- Phase 0 delivered: `--emit staticlib`/`cdylib` write a generated `lib<stem>.rs`
  for ABI v3, with a `Runtime` guard, `Result` wrappers and binary-safe strings
  (PR #2682).
- v4.0 scaffolding delivered: `crates/elephc-host-abi` owns the frozen 16-byte
  value layout, public tags, statuses, feature bits and layout hash.
  `src/exports/abi.rs` renders the v4 C and Rust scaffolding; both generated
  artifacts are compiled in unit tests.
- v4.0 handle encoding and generation table delivered in `elephc-host-abi`:
  16/24/24-bit packing, context-zero rejection, stale-handle rejection after slot
  reuse, wrong-context rejection, fixed-capacity free list.
- v4.0 string bridge slice delivered: `elephc-host-abi` owns the versioned
  `RuntimeHooks` contract, and `elephc-host-abi-runtime` (staticlib) exports
  `elephc_string_new/view` plus `elephc_value_type/retain/release` over the
  handle table. Mock-backed tests cover binary/empty strings, refcounts, stale
  releases and hook-version rejection.
- v4.0 runtime hook shims and bootstrap delivered: C-ABI shims for boxing,
  unboxing, string views, retain and release, a stack-built hook table and
  `elephc_host_abi_bootstrap`. The full runtime with the feature enabled
  assembles on all five supported targets.
- v4.0 bridge wiring delivered: `--with-host-abi` force-links
  `elephc-host-abi-runtime`, sets `RuntimeFeatures::host_abi`, and `elephc_init`
  calls `elephc_host_abi_bootstrap`; repeated initialization keeps live handles.
  A cdylib E2E creates, views, retains and releases a binary string from a Rust
  host.
- v4.0 `--emit-abi 4` delivered: the library reports ABI 4, emits the v4 C header
  and Rust module (export prototypes plus `elephc_value_*`/`elephc_string_*`),
  exposes the layout hash/capability flags/default context, and links the host ABI
  bridge automatically. Generated Rust is built as `quote!` token streams, parsed
  by `syn::File` and formatted by `prettyplease`; no Rust source is assembled with
  `writeln!`. An E2E uses the generated module to call an export and the value API.
  Export prototypes keep the scalar/string v3 shape until v4 handles cross the
  export boundary.
- Next: add `elephc_array_*`, then context-first export entries, the cdylib
  host-root table and `take_exception`.

## Locked decisions

- **Context-first API, honest capabilities.** v4.0 ships one default context. No
  `elephc_context_new`/`free`, no transfer, no threads. v4.1 adds real contexts
  additively. The header advertises capability bits, not just an ABI number.
- **Opaque handles, never raw pointers.** `elephc_value` carries a 64-bit handle:
  16-bit context id, 24-bit slot index, 24-bit generation. All rich values live in a
  context-owned handle table. No host-writable ownership flags, no pointer payloads.
- **Stable public tag enum.** The ABI tag values are a public, dense enum, distinct
  from the internal runtime tags. A mapping layer lives in the wrapper. Internal tags
  (including `Mixed`, tagged scalars and pointer arrays) never appear in the ABI.
- **Explicit retention.** `elephc_value_retain` pins a handle; a retained handle is a
  GC root. `release` may run `__destruct`; release-time exceptions are recorded as
  pending and never propagated through the host.
- **v3 is untouched.** Existing symbols and prototypes keep their exact spelling and
  semantics. v4 entry points use new names and a new header. `--emit-abi 3` remains
  supported for compatibility; v3 hosts are not drop-in for v4 libraries.
- **Values pass by pointer only.** No struct-by-value in prototypes. 64-bit targets
  only. `uint64_t` fields, `#pragma pack`/`_Static_assert`-friendly layout.
- **Arrays keep PHP semantics.** Insertion order, int/string keys, COW on mutation.
  Accessors never expose an inner pointer; mutation goes through the ensure-unique
  helpers.
- **Objects are same-context handles.** Generic entry points first
  (`class_find`, `object_new`, `method_call`, `prop_get`, `prop_set`); generated
  per-class wrappers are a later, additive layer. Object identity is the handle.
- **Enums, resources, callables, references and iterables are deferred.** Their tags
  and statuses are reserved, their symbols absent.
- **Threads are v4.1.** Contexts will be rebuilt on `main`; the stale
  `feat/runtime-context-zts` branch is not merged. See "Contexts on main".
- **One staticlib per final binary.** Multiple PHP modules use multiple cdylibs.
  A layout-hash handshake detects mismatches; the link-time duplicate-symbol error is
  not a contract.
- **Process-global PHP state is a documented policy**, not a footnote:
  `putenv`, `setlocale`, `chdir`, `umask`, `TZ`, signal handlers and `localtime`
  are either rejected in concurrent mode or made context-scoped before v4.1
  promises thread safety.

## Verified constraints

These were checked against the current tree; they drive the design.

- `elephc_free` tail-calls `__rt_heap_free_safe`
  (`src/codegen_support/cdylib/lifecycle.rs:126`), which frees any recognized runtime
  pointer. A host-supplied `OWNED` flag cannot be trusted.
- Boxed `Mixed` cells are 24-byte allocations (tag plus two payload words,
  `src/codegen_support/value_boxing.rs:351`). Tag `Mixed` is an internal,
  self-referential representation that must not leak into the ABI.
- The internal tag table (`src/codegen_support/value_boxing.rs:39-59`) already uses
  values 0..10 plus internal tags 11..13 in `src/codegen_support/sentinels.rs`.
  It is not an ABI.
- v3 lifecycle symbols are `void`-parameterized: `elephc_last_error(void)`,
  `elephc_last_status(void)` (`src/codegen_support/cdylib/lifecycle.rs`).
  Adding a context parameter in place would break every v3 host.
- Boundary status, error buffer and nesting depth are process-global cells
  (`_elephc_boundary_status`, `_elephc_last_error_buffer`, `_elephc_boundary_active`,
  `src/codegen_support/cdylib.rs`). Per-context error state requires moving them into
  the context core.
- The escaping `Throwable` is decref'd at the boundary; only its message is copied
  (`src/codegen_support/cdylib/boundary.rs:543-550`). `take_exception` must retain the
  object instead.
- Host-root scanning exists only for `phpext`
  (`src/codegen_support/runtime/arrays/gc_host_roots.rs`): `if !emitter.phpext_output
  { return; }`. The cdylib profile needs its own root table.
- `src/exports.rs` validates types but not defaults. A defaulted export currently
  produces a C prototype requiring every argument; the generic-call path must have an
  explicit defaults policy.
- `src/exports/safety.rs` rejects `exit`/`die`, fatals and `eval` reachable from any
  export, including destructors. An unrestricted `elephc_call` would make every
  compiled function/method a root and break this proof.
- The context register is `x28` on AArch64 and `r15` on x86_64 in the ZTS plan; both
  are callee-saved, and `main` still uses them as scratch
  (`src/codegen_support/runtime/strings/wordwrap.rs:70`,
  `src/codegen/lower_inst/exceptions.rs:538`). Any context entry shim must save and
  restore the host value.
- `feat/runtime-context-zts` is 27 commits on a 2026-07-31 fork, **6,963 commits behind
  `origin/main`**; its `src/codegen_support/cdylib.rs` is a 113-line stub predating the
  current ABI-v3 layer. It is a design spike, not a merge candidate.
- The branch's context owner cookie is the stack pointer (`mov x9, sp`), not a thread
  identity (`src/codegen_support/runtime/context.rs`). It does not prevent concurrent
  entry.
- `localtime` (not `localtime_r`) is used in `getdate.rs`; `date_default_timezone_set`
  writes a process-global `TZ` and calls `tzset`. Both are process-global races today.

## ABI v4.0 — one context, rich values

### Value layout

```c
typedef struct {
    uint64_t handle;  /* scalars inline, or 16-bit context | 24-bit slot | 24-bit generation */
    uint32_t tag;     /* stable public tag, see below */
    uint32_t flags;   /* reserved, must be zero */
} elephc_value;       /* 16 bytes, 8-byte alignment */
```

Rules:

- Always passed as `const elephc_value *` (input) or `elephc_value *` (output).
- Scalars inline their bits in `handle`; `flags` is zero.
- Rich tags carry a handle. The context id must match the receiving context; a
  mismatched or stale handle returns `ELEPHC_STATUS_WRONG_CONTEXT` or
  `ELEPHC_STATUS_INVALID_HANDLE`.
- `tag` and `flags` are zero-initialized by the host before any constructor call.
- Floats keep their exact bits, including `NaN` payloads and `-0.0`; bools are 0/1.
- The layout is frozen for ABI v4. Additive capabilities use new tags and functions.

### Public tags

| Tag | Meaning |
|---|---|
| `ELEPHC_TAG_NULL = 0` | PHP null |
| `ELEPHC_TAG_BOOL` | 0 or 1 |
| `ELEPHC_TAG_INT` | signed 64-bit |
| `ELEPHC_TAG_FLOAT` | IEEE-754 double bits |
| `ELEPHC_TAG_STRING` | handle to a byte string |
| `ELEPHC_TAG_ARRAY` | handle to an ordered PHP array |
| `ELEPHC_TAG_OBJECT` | handle to a PHP object |
| `ELEPHC_TAG_EXCEPTION_DETAIL` | handle to a captured Throwable (internal use) |
| `ELEPHC_TAG_CALLABLE` | reserved for v4.1 |
| `ELEPHC_TAG_RESOURCE` | reserved |
| `ELEPHC_TAG_REFERENCE` | reserved |
| `ELEPHC_TAG_ITERABLE` | reserved |

### Status codes

Keep v3 values 0..4 unchanged. Add:

| Value | Name |
|---:|---|
| 5 | `ELEPHC_STATUS_INVALID_HANDLE` |
| 6 | `ELEPHC_STATUS_WRONG_CONTEXT` |
| 7 | `ELEPHC_STATUS_UNSUPPORTED_TYPE` |
| 8 | `ELEPHC_STATUS_BUSY` |
| 9 | `ELEPHC_STATUS_CANCELLED` |
| 10 | `ELEPHC_STATUS_CONTEXT_DESTROYED` |
| 11 | `ELEPHC_STATUS_HOST_CALLBACK_FAILED` |

### v4.0 symbols

```c
/* Capability discovery */
uint32_t elephc_abi_version(void);           /* 4 */
uint64_t elephc_abi_layout_hash(void);       /* value-layout hash */
uint64_t elephc_feature_flags(void);         /* bit 0: contexts, bit 1: threads, ... */

/* Default context (v4.0: the only context) */
elephc_context *elephc_context_default(void);
int32_t elephc_context_last_error(elephc_context *, const char **ptr, uint64_t *len);
int32_t elephc_context_take_exception(elephc_context *, elephc_value *out);
int32_t elephc_context_heap_stats(elephc_context *, elephc_heap_stats *out);

/* Value lifetime and inspection */
int32_t elephc_value_retain(elephc_context *, const elephc_value *);
int32_t elephc_value_release(elephc_context *, const elephc_value *);
int32_t elephc_value_type(elephc_context *, const elephc_value *, uint32_t *tag);
int32_t elephc_value_clone(elephc_context *, const elephc_value *, elephc_value *out);

/* Scalars and strings */
int32_t elephc_int_get(elephc_context *, const elephc_value *, int64_t *out);
int32_t elephc_float_get(elephc_context *, const elephc_value *, double *out);
int32_t elephc_bool_get(elephc_context *, const elephc_value *, uint32_t *out);
int32_t elephc_string_view(elephc_context *, const elephc_value *,
                           const char **ptr, uint64_t *len);
int32_t elephc_string_new(elephc_context *, const char *ptr, uint64_t len,
                          elephc_value *out);

/* Arrays */
int32_t elephc_array_new(elephc_context *, elephc_value *out);
int32_t elephc_array_len(elephc_context *, const elephc_value *, uint64_t *len);
int32_t elephc_array_key_at(elephc_context *, const elephc_value *, uint64_t index,
                            elephc_value *out);
int32_t elephc_array_get(elephc_context *, const elephc_value *,
                         const elephc_value *key, elephc_value *out);
int32_t elephc_array_set(elephc_context *, const elephc_value *,
                         const elephc_value *key, const elephc_value *value);
int32_t elephc_array_push(elephc_context *, const elephc_value *,
                          const elephc_value *value);

/* Objects (generic entry points) */
int32_t elephc_class_find(elephc_context *, const char *name, uint64_t len,
                          uint64_t *class_id);
int32_t elephc_object_new(elephc_context *, uint64_t class_id,
                          const elephc_value *args, uint64_t argc,
                          elephc_value *out);
int32_t elephc_method_call(elephc_context *, const elephc_value *object,
                           const char *method, uint64_t len,
                           const elephc_value *args, uint64_t argc,
                           elephc_value *out);
int32_t elephc_prop_get(elephc_context *, const elephc_value *object,
                        const char *name, uint64_t len, elephc_value *out);
int32_t elephc_prop_set(elephc_context *, const elephc_value *object,
                        const char *name, uint64_t len,
                        const elephc_value *value);
```

Not in v4.0: `elephc_context_new`/`free`, transfer, callbacks, cancellation,
resources, references, callables, iterables, `elephc_call` (see open questions).

### Ownership rules

- Every handle returned through an out-parameter is owned by the caller: one
  `elephc_value_release` per owned handle.
- Input handles are borrowed for the duration of the call. The callee must not retain
  them beyond the call unless it explicitly calls `retain`.
- A retained handle becomes a GC root and survives collection until released.
- `elephc_value_release` may run `__destruct`; it must run with the context entered.
  Exceptions raised during release are recorded on the context and returned by
  `take_exception`; they are never propagated through the C frame.
- `elephc_context_take_exception` transfers ownership of the Throwable value.
  If never taken, the exception is dropped at context teardown.
- Freeing a context with outstanding handles is refused with
  `ELEPHC_STATUS_INVALID_HANDLE` while any handle is live; a debug build may report
  the allocation site.
- COW: `elephc_array_set`/`push` call the existing ensure-unique helpers; two handles
  to the same array behave like two PHP variables.

### Errors and diagnostics

- `elephc_context_last_error` returns a borrowed UTF-8 diagnostic valid until the next
  entry in that context. The host copies it if it needs it longer.
- `elephc_context_take_exception` returns an owned `ELEPHC_TAG_EXCEPTION_DETAIL`
  value; class name and message are available through the object accessors.
- Host callbacks (v4.1) return a status; non-OK maps to a PHP exception of a
  documented class, never to a process abort.

### Objects

- Class lookup uses the fully qualified PHP name (`Demo\Point`).
- `object_new` runs the constructor and returns an owned handle.
- `method_call` resolves the method at runtime using an emitted name-to-slot table,
  respecting visibility, `__call`, `__get` and property hooks.
- Object identity is the handle; `===` is handle equality inside one context.
- Enum cases are object handles; their identity is per-context.
- Cross-context transfer of objects is always rejected.

### Static libraries and shared libraries

- v4.0 targets `macos-aarch64`, `linux-aarch64`, `linux-x86_64` for the full value
  layer. iOS v4 support follows the same ABI but requires a dedicated host/device
  qualification; `staticlib` remains the iOS delivery form.
- One Elephc staticlib per final binary. Two staticlibs would duplicate the runtime;
  the ABI layout hash and a link-time magic must reject the pair at startup.
- Multiple PHP modules in one host use multiple cdylibs, each with its own context and
  hidden internal symbols.

## v4.1 — contexts and threads

Additive; no change to the v4.0 value layout.

- `elephc_context_new(const elephc_config *)` / `elephc_context_free`; config carries
  `struct_size`, heap size, scratch sizes, process-global policy and host opaque.
- Context core owns heap, GC, globals, statics, exception chain, Fiber state, resource
  tables, boundary depth, status and error buffer, host-root table and output sink.
- `elephc_context` is `Send + Sync` in Rust; every entry uses an atomic owner token
  (`try_enter` returns `ELEPHC_STATUS_BUSY`). The SP cookie is replaced.
- Foreign threads attach through an explicit `elephc_context_attach` /
  `detach`; reentrant host callbacks use a nesting counter, not a second enter.
- `elephc_value_transfer(src, dst, value, out)` deep-copies scalars and recursively
  transferable arrays; objects, resources, references and callables return
  `UNSUPPORTED_TYPE`. The transfer is acyclic by construction (references are
  rejected), and the destination owns the result.
- Cancellation: `elephc_context_request_cancel(ctx, reason)`; cooperative safepoints
  in every EIR block, including the PIC cdylib profile. Blocked syscalls are documented
  as best-effort.
- Host callbacks: `elephc_host_callable_new(ctx, fn, user_data, out)`; the callback
  receives the context, arguments and out-value, and runs on the calling thread.
- Output: `elephc_context_set_output(ctx, write_fn, user_data)` redirects `echo` and
  runtime warnings; otherwise contexts interleave on fd 1.
- Process-global policy: default is to reject `putenv`, `chdir`, `setlocale`, `umask`
  and signal mutation in multi-context mode; timezone state becomes context-scoped;
  `localtime`/`gmtime` move to the `_r` variants before threads ship.

## Contexts on main

The ZTS spike will not be merged. The work is replayed on `main` in this order:

1. Reserve `x28`/`r15`, remove every scratch use, update the regalloc pools and the
   Fiber switch. Gate: zero regressions, 2%/5% performance envelope.
2. Port the current cdylib boundary, lifecycle, export and SysV callee-saved shim into
   the context model. Gate: `tests/cdylib_tests.rs` green on both architectures.
3. Move heap, GC, boundary status/error, exception chain, host roots, globals/statics
   and scratch into the context core. Gate: audited state inventory.
4. Add context create/enter/leave/reset/destroy, atomic owner token and the
   per-context error API; keep a guarded default-context path for v3.
5. Only then expose v4.1 contexts, threads, transfer and callbacks.

Every stage lands on `main` independently.

## Type matrix

| PHP value | v4.0 tag | Same-context | Cross-context (v4.1) |
|---|---|---|---|
| null | NULL | yes | copy |
| bool | BOOL | yes | copy |
| int | INT | yes | copy |
| float | FLOAT | yes | copy (bits preserved) |
| string | STRING | yes | copy |
| array | ARRAY | yes | deep copy if every element is transferable |
| object | OBJECT | yes | reject |
| enum case | OBJECT | yes | reject |
| callable/closure | CALLABLE (reserved) | v4.1 | reject |
| resource | RESOURCE (reserved) | v4.1 | reject |
| reference | REFERENCE (reserved) | v4.1 | reject |
| iterable/generator | ITERABLE (reserved) | v4.1 | reject |

## v3 compatibility

- v3 header and symbols stay byte-identical.
- `--emit-abi 3` produces the current v3 library; `--emit-abi 4` produces the v4
  header and module. The default flips to 4 only when v4.0 is complete.
- A v4 library may also expose v3 symbols for scalar/string exports under their v3
  names, delegating to the default context, so an existing host can migrate without
  recompiling. This is optional and gated by `--emit-abi 4 --v3-compat`.
- `ELEPHC_ABI_VERSION` mismatch is a hard load-time error; hosts must check it.
- The generated header and Rust module share the layout hash so a stale binding is
  rejected at runtime.

## Generated bindings

C:

- Opaque `elephc_context`, `elephc_class`.
- `elephc_value` with the frozen 16-byte layout.
- Inline constructors: `elephc_null()`, `elephc_bool()`, `elephc_int()`,
  `elephc_float()`, `elephc_string_borrowed()`.
- Accessors and array/object functions above.
- `_Static_assert(sizeof(elephc_value) == 16, ...)` for C11 and a C++ `static_assert`.
- No varargs anywhere.

Rust:

- `Context` (`Send + Sync` in v4.1; `!Send` values), `Value<'ctx>` (`!Send`),
  `Error { status, message, exception }`, `Array<'ctx>`, `Object<'ctx>`.
- Generated typed wrappers for scalar/string exports; rich signatures use
  `Value<'ctx>`.
- `Drop` releases owned handles; context destruction invalidates handles through the
  generation check.
- The module is self-contained (no crate dependency) and does not hardcode a link
  style; the host's `build.rs` selects static or dynamic linking.

## Tests

- C host: scalars, binary strings, arrays (indexed/assoc/nested), objects
  (construct/method/property), null, errors, exception capture.
- Rust host: same matrix plus `Value`/`Array`/`Object` ergonomics and `Drop`.
- Ownership: retain/release, context destroy with live handles, double release,
  stale generation, wrong context.
- GC: host-retained cyclic array collected only after release; `take_exception`
  retains the Throwable; destructor during release records pending exceptions.
- COW: two handles to one array, mutation isolation, nested arrays.
- ABI: symbol allowlist, layout hash, static asserts, PIC/GOT, hidden visibility.
- Threads (v4.1): N contexts × M threads, barrier start, per-context heap isolation,
  transfer rejection matrix, cancellation, teardown, RSS stability.
- Process-global policy: `putenv`/`setlocale`/`chdir`/`TZ` behavior in multi-context
  mode.
- Performance: scalar call overhead versus v3; array iteration; context-relative
  access within the 2%/5% envelope.

## Phases

| Phase | Content | Gate |
|---|---|---|
| 0 | Generated Rust bindings for ABI v3, Rust example, docs | `rustc` host links and runs on macOS/Linux |
| 1 | v4.0 value layer: handle table, tags, retain/release, strings, arrays, errors | C/Rust host matrix green |
| 2 | v4.0 objects: class lookup, new, method, property | object matrix green |
| 3 | v4.1 contexts, threads, transfer, callbacks, cancellation | N-context concurrency proof |
| 4 | Distribution: pkg-config, examples, docs, CI matrix | release artifact probe |

## Open questions

1. **`elephc_call`**: restrict to declared exports, or defer to v4.1? Recommendation:
   defer. A closed-world project should not expose name-based dispatch before the
   allowlist and exit-free proof are extended.
2. **Defaults and named arguments**: all parameters required positionally, or an
   omitted-parameter bitmask? Recommendation: all required in v4.0; add a bitmask in
   v4.1.
3. **v3/v4 coexistence**: separate `--emit-abi` modes (recommended) or one library
   exposing both symbol sets?
4. **`Context` Sync**: `Send + Sync` with `try_enter` (recommended) or `Send + !Sync`?
5. **First consumer**: Rust/Tauri host or third-party C host? Drives Phase 0's example
   and the first E2E test.
