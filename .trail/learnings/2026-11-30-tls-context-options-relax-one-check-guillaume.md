---
title: TLS context options relax one check each; PDO MySQL escapes by connection charset
author: Guillaume
date: 2026-11-30
branch: fix/security-audit-hardening
cost: { minutes: 114, tokens: 340673 }
touches:
  - crates/elephc-pdo/src/my.rs
  - docs/php/pdo.md
  - src/pdo_prelude.rs
  - src/pdo_prelude/build.rs
  - tests/codegen/pdo_mysql.rs
  - crates/elephc-tls/src/lib.rs
  - crates/elephc-tls/src/verifier.rs
  - docs/internals/memory-model.md
  - docs/php/streams.md
  - src/codegen_support/runtime/data/fixed.rs
---

## Decided
- The TLS bridge has no accept-everything verifier any more. `elephc_tls_connect_relaxed` takes a `RelaxedOptions` descriptor (peer_name, cafile, capath, flag word) and `RelaxedVerifier` (crates/elephc-tls/src/verifier.rs) runs the chain check and the name check as two independent calls; handshake signatures are always verified. Flags: 1 skip chain (`verify_peer` false), 2 skip name (`verify_peer_name` false), 4 allow a depth-zero self-signed leaf.
- php applies each ssl context option on its own, checked against php 8.5.10 with a local server: `verify_peer=false` still matches the host name; `allow_self_signed` still enforces the validity window and the name; `cafile`/`capath` combine with every relaxation; a self-signed certificate named as `cafile` is trusted; a certificate without SAN is matched on its CN.
- Context option values are read through `__rt_get_bool_context_option` with php's boolean conversion. Presence of an option means nothing.
- The four-argument `stream_context_set_option()` persists the value string (`__rt_str_persist`): an int or float value used to stay in the scratch concat buffer and read back as another string.
- PDO MySQL `quote()` and emulated binds go through `my_real_escape` with the connection charset and the live NO_BACKSLASH_ESCAPES state, the same routine mysqli uses. Text that is not valid UTF-8 after escaping becomes a hex literal.

## Tried and ruled out
- Tests driven by `openssl s_server`: CI images do not install openssl, so the tests would have skipped silently. They use an in-process rustls server.
- Letting `cafile` take precedence over the relaxations: stricter than php, and it breaks the common "internal CA, access by IP, verify_peer_name=false" setup.

## Watch out
- elephc refuses a certificate whose SAN lists only other names even when its CN matches; php accepts it. The guard is `has_san_dns_or_ip` in verifier.rs.
- `ssl://` and `tls://` sockets have no TLS in compiled code, and the eval interpreter strips the scheme to plain TCP.
- The MySQL e2e tests are `#[ignore]` and need `ELEPHC_MY_DSN`. Against MariaDB 11.8 six of them fail for server reasons (default collation `utf8mb4_uca1400_ai_ci`, packet sizes, no server TLS, connect timeout): they fail the same without the escape fix.
- `test_simplexml_http_document_factories` gives its fixture server 120 s; on a loaded machine the compile takes longer and the test fails with zero requests.
