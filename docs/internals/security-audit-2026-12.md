# Security & performance audit — December 2026

Scope: full pass over the root crate plus the `elephc-web` HTTP/IPC surface. Performed
alongside the crate-splitting work (see `crate-splitting.md`).

## Findings

### Fixed (on `vibe/security-audit-9f4634`)
- HTTP response status was written with an unclamped `as u16` cast in
  `crates/elephc-web/src/request_state.rs` — clamped.
- `murmur3` was a production dependency of `elephc-crypto` though only tests use it —
  moved to dev-dependencies.

### Reviewed, no exploitable issue
- **Broker IPC** (`crates/elephc-web/src/handler_ipc.rs`): every frame is length-prefixed
  and checked against per-kind byte limits (`MAX_REQUEST_BODY_BYTES` 64 MiB,
  `MAX_REQUEST_METADATA_BYTES` 4 MiB, `MAX_RESPONSE_HEADER_BYTES` 1 MiB, `MAX_HEADER_COUNT`
  1024, `MAX_RESPONSE_CHUNK_BYTES` 64 KiB) with running totals — no unbounded allocation.
- **HTTP worker** (`crates/elephc-web/src/worker.rs`): body collection is size-capped
  (`max_body`, 413 on overflow) and under a single read deadline (408 on expiry, issue #887);
  hyper `header_read_timeout` 30s; requests without Content-Length/Transfer-Encoding are
  treated as bodiless (RFC 9112 §6.3).
- **Input parsing** (`input.rs`): `max_input_vars` (default 1000) and nesting depth
  (default 64) enforced.
- **Uploads/multipart** (`uploads.rs`, `multipart.rs`): `MAX_PART_HEADER_BYTES` is checked
  before allocation; `DEFAULT_MAX_FILE_UPLOADS` enforced; per-file size cap refused with
  `MAX_FILE_SIZE` before the handler runs.
- **Sessions** (`session/id.rs`): IDs come only from `/dev/urandom` (fail-closed),
  validated against `[a-zA-Z0-9,-]` with a 256-byte cap — no path traversal, no predictable
  fallback. `session_regenerate_id` uses the same primitive.
- **Probe route auth** (`probe_route.rs`): `x-elephc-query` is HMAC-signed over the build key
  with a timestamp, so captured headers expire and forged ones never verify.
- **Forwarded headers** (`forwarded.rs`): applied only for explicitly trusted proxies.
- **`fast_hash`** (`elephc-core`): FxHasher-style, used for internal hash tables only, not a
  security boundary — same trade-off as php-src's own tables.

## Performance notes
- Hot string runtime paths (`codegen_support/runtime/strings/*`) are hand-written emitters
  with flow-checked size accounting (`__rt_concat_reserve`, wrapped totals) — no quadratic
  concat; nothing actionable found.
- Header materialization in the web worker was already allocation-conscious (single
  `CString` per value, lazy cookie/traceparent reads).

## Structural conclusion
The remaining ~370k lines of `src/` form a single SCC (`codegen` ↔ `codegen_support`
mutually recursive; `builtins/registry.rs` stores `&mut Checker`-typed callbacks). Further
splitting requires hook indirection (pattern: `elephc_core::builtin_names` +
`set_runtime_fn_arity_hook`), not file moves.
