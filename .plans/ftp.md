# PHP ftp

- [x] Add the `elephc-ftp` bridge crate: php-src's `ftp.c` protocol engine in Rust (control connection, passive and active data connections, explicit FTPS with session reuse, blocking and non-blocking transfers, listings), with crate tests against an in-process port of php-src's `server.inc`.
- [x] Catalogue the 36 functions, `FTP\Connection` and the 11 constants in the shared builtin contract.
- [x] Declare the PHP surface in an injected prelude over `extern "elephc_ftp"` and wire detection, the pipeline, `--with-ftp`, the autoload probe and the linker bridge table.
- [x] Forward the 36 functions from `eval()` through Magician.
- [x] Port php-src's `ext/ftp/tests` and add codegen, error and eval tests.
- [x] Add the example and the handwritten and generated documentation.
- [x] Add the bridge to every CI build, archive, release and iOS list.

## Implementation

`crates/elephc-ftp` is a pure-Rust staticlib (std sockets, `libc` for `poll`,
`getaddrinfo`, `mktime` and `strerror_r`, rustls with the ring provider for
TLS). It needs no managed native package. `Session` mirrors php-src's
`ftpbuf_t`, including the fixed 4096-byte reply buffer and its C-string
semantics, so warnings, cached values and edge cases match byte for byte.

The bridge never sees a PHP stream. Every transfer is exposed as steps
(`*_open`, a read or send per chunk, `*_close`), and the prelude does the
`fread()` / `fwrite()` calls between them. User stream wrappers,
filters and `php://memory` therefore work, and a wrapper can re-enter `ftp_*`
while `in_use` is set, which is what php-src's re-entrancy tests exercise.

Warnings php-src raises inside `ftp.c` are queued per thread by the bridge and
replayed by the prelude under the calling function's name.

`ftp_ssl_connect()` does not verify the server certificate, because php-src
does not either. Data connections resume the control connection's TLS session,
and a server that issues no session is refused with php-src's warning.

## Profiles

`FTP\Connection` is an object on every profile, as `finfo` is; the PHP 8.0
`resource` form is not modelled. PHP 8.6 differences are profile-gated: the
blocking ASCII download keeps a bare carriage return, and starting a
non-blocking transfer inside another transfer throws `Error` instead of
warning.

## Tests

`tests/codegen/support/ftp_server.rs` is a Rust port of php-src's `server.inc`
with the same scenario flags. The bridge crate mounts the same file by path.

`tests/codegen/ftp_php_src_cases.rs` carries all 64 cases of php-src 8.5.10 and
five cases of 8.6.0 (compiled with the PHP 8.6 profile); the adaptations are
listed in `tests/codegen/ftp_php_src/README.md`. `tests/codegen/ftp.rs` covers
what the php-src corpus does not: introspection, callable forms, object
semantics, passive mode, TLS session reuse, IPv6, `eval()` and `--with-ftp`.
Its expected outputs come from PHP 8.5.10 (PHP 8.6.0 for the 8.6 profile)
running the same programs against the same server.

## Prelude

`src/ftp_prelude/fragments.rs` holds the PHP form and `src/ftp_prelude/build/`
the transcribed builders; `ftp_prelude::oracle_tests` compares the two node by
node. `FTP\Connection` keeps its bridge handle in a separate
`__elephc_ftp_session` object, because a refused `clone` leaves a shallow copy
behind and the session must be closed exactly once. The class contract marks it
not cloneable and hides its members, and the runtime's not-serializable list
refuses serialization.

Compiler gaps found on the way are recorded as Code Journal tasks: an untyped
by-reference parameter with a default (73d3e529), a null local assigned only in
a catch block (eb0eb683), streams opened inside `eval()` (e06e4008), stream
parity details including the `fopen()` warning text (d52988e1), and the `?>`
closing tag (e7ddd43e). The prelude works around the first two and the
`fopen()` text; the eval stream gap is documented in `docs/php/ftp.md`.
