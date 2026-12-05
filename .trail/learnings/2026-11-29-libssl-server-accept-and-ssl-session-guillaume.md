---
title: libssl server accept and ssl.session_id_context
author: Guillaume
date: 2026-11-29
branch: feat/php-8.6-support
touches:
  - crates/elephc-tls-openssl/src/lib.rs
  - crates/elephc-tls/src/lib.rs
  - src/codegen/lower_inst/builtins/io/close_crypto_arch.rs
  - src/codegen_support/tls.rs
  - src/codegen_support/runtime/data/fixed.rs
  - src/pipeline.rs
  - tests/codegen/support/compiler.rs
  - tests/codegen/io/streams.rs
  - docs/php/streams.md
---

## Decided
- Add a real libssl server path in `elephc-tls-openssl`: `elephc_tls_attach_fd_server`/`_ctx` create a `TLS_server_method` context, load cert/key, enable `SSL_SESS_CACHE_SERVER`, optionally call `SSL_CTX_set_session_id_context`, `SSL_accept` on a dup'd fd, and publish the normal `Entry`; read/write/close stay on the shared `SSL_*` path. This replaces the previous fail-closed stubs.
- `ssl.session_id_context` is read by the server codegen path and dispatched through `_elephc_tls_attach_fd_server_ctx_fn`; naming the option in the source forces the managed `openssl-crypto` bridge through `program_uses_libssl_tls`. OpenSSL caps the context at 32 bytes, so a longer value fails the enable call.
- The rustls bridge exposes a fail-closed `elephc_tls_attach_fd_server_ctx` so the ABI stays linkable; the default server handshake remains rustls, and the libssl path is selected only when the program names a libssl-only option.
- `session_get_cb`/`session_remove_cb` are NOT yet claimed: they are removed from the libssl detection list so naming them does not silently link a backend that ignores them. They stay deferred with the early-data/PSK server options.

## Tried and ruled out
- Applying `session_id_context` in rustls: rustls has no OpenSSL session-id derivation, so the option would be a fake no-op. The libssl context is the honest home.
- Keeping `session_id_context` in the rustls server attach: the codegen needs a separate entry to carry the extra string, and the libssl attach is the only backend that can consume it.
- Passing `ssl.local_cert`/`local_pk` via `stream_socket_server()`'s context argument: that builtin is one-arg today; the same global `_stream_context_options` hash the client-cert path reads works for the server.

## Watch out
- The test harness mirrors the production libssl detection in `tests/codegen/support/compiler.rs` (source-contains check); add a new option to both places or the fixture links the wrong TLS bridge.
- `SSL_CTX_ctrl(SSL_CTRL_SET_SESS_CACHE_MODE, ...)` returns the previous mode, not the new one; do not compare it to `SSL_SESS_CACHE_SERVER` for success.
- The loopback server test needs the managed `openssl-crypto` package; it skips via `skip_without_openssl_native`. Manual probes need an `elephc.toml`/`elephc.lock` pair declaring `openssl-crypto = "3.6.4"`.
