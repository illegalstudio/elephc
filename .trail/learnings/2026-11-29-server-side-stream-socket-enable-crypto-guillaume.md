---
title: Server-side stream_socket_enable_crypto on the rustls bridge
author: Guillaume
date: 2026-11-29
branch: feat/php-8.6-support
touches:
  - crates/elephc-tls/src/lib.rs
  - crates/elephc-tls-openssl/src/lib.rs
  - src/codegen/lower_inst/builtins/io/close_crypto_arch.rs
  - src/codegen/lower_inst/builtins/io/stream_sockets.rs
  - src/codegen_support/tls.rs
  - tests/codegen/io/streams.rs
  - docs/php/streams.md
  - docs/php/php-8.6.md
---

## Decided
- Add server TLS to the rustls `elephc-tls` bridge, not the libssl backend: `HandleEntry` now carries a `TlsConnection::{Client,Server}` enum (read/write/close dispatch through `rustls::Stream`), and `elephc_tls_attach_fd_server(fd, cert_path, key_path)` builds a `ServerConfig` from the PEM files and a `ServerConnection` on a dup'd fd. This keeps server mode on the default TLS backend and out of the managed OpenSSL package.
- `stream_socket_enable_crypto($stream, true, STREAM_CRYPTO_METHOD_TLS_SERVER)` selects the server path only when the crypto method is a compile-time `ConstI64` with bit 0 clear; a dynamic method keeps the client path for now. The server attach reads `ssl.local_cert` and `ssl.local_pk` from the active stream context and fails the enable call when either is missing, instead of silently falling back to a client handshake.
- The libssl bridge gets a fail-closed `elephc_tls_attach_fd_server` stub. The six PHP 8.6 OpenSSL server options (`session_get_cb`, `session_remove_cb`, `session_id_context`, `max_early_data`, `early_data_cb`, `psk_server_cb`) remain deferred: rustls has no OpenSSL session ID, server PSK find callback, or 0-RTT receive hook.
- Test: a compiled PHP server binds an ephemeral port, accepts a TCP socket, reads cert/key from the context, enables server crypto, reads `ping`, and writes `pong`; a rustls client with an accept-any verifier retries the connect during compilation and asserts the reply.

## Tried and ruled out
- Implementing server TLS only in `elephc-tls-openssl`: the default `stream_socket_enable_crypto` path links rustls, and forcing libssl would require the managed openssl-crypto package for every server-TLS program. The handshake itself is protocol-standard, so rustls is the smaller first step; the OpenSSL-only options stay a libssl follow-up.
- `stream_socket_server()` context argument: the builtin currently accepts one argument and context options are global (`_stream_context_options`), so the test uses `stream_context_create()` before `enable_crypto`, which matches how the client-cert path already reads `ssl.local_cert`/`local_pk`.

## Watch out
- `elephc_tls_attach_fd_server` completes the handshake lazily on the first encrypted read/write, like the client attach; `stream_socket_enable_crypto` returns true before a bad certificate is discovered. The loopback test reads immediately, which forces the handshake.
- `tests/codegen/io/streams.rs::test_fopen_over_https_local_server_php86` fails on the pre-server-TLS commit too (8.6 `fopen("https://...")` path), so it is not caused by the new server attach; keep it separate from this work.
