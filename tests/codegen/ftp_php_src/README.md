# php-src ext/ftp case provenance

The php-src `ext/ftp/tests` cases are migrated into ordinary Rust tests:

- `tests/codegen/ftp_php_src_cases.rs` carries each PHP source and its
  EXPECT/EXPECTF section inline. No `.phpt` file is stored or parsed.
- `tests/codegen/ftp_php_src.rs` compiles and runs each case against the
  in-process fake server in `tests/codegen/support/ftp_server.rs`, a Rust port of
  php-src's `ext/ftp/tests/server.inc` that keeps its scripted replies and
  scenario flags.

Sources:

- All 64 cases of PHP 8.5.10:
  <https://github.com/php/php-src/tree/php-8.5.10/ext/ftp/tests>. They run on the
  default PHP 8.5 profile.
- Five cases of PHP 8.6.0:
  <https://github.com/php/php-src/tree/php-8.6.0/ext/ftp/tests>. Three are new in
  8.6 (`ftp_get_ascii_bare_cr`, `ftp_get_data_accept_timeout`,
  `ftp_nb_transfer_during_transfer`) and two changed behavior
  (`ftp_nb_get_during_nb_transfer`, `ftp_nb_get_during_transfer`: starting a
  transfer during another one throws instead of warning). They are compiled with
  the PHP 8.6 profile and their test names end in `_php86`.
- License: PHP License 3.01 (`LICENSE`).
- Versions: `VERSION`.

## Test-only adaptations

The PHP sources are php-src's, with these changes:

- `require 'server.inc';` is kept in the stored source. The harness replaces it
  with `$port = <port of the fake server>;`, so line numbers stay php-src's. The
  `server.inc` flags a case assigns before the `require` (`$ssl`, `$bogus`,
  `$bug27809`, ...) are passed to the harness, which configures the server.
- The closing `?>` tag is removed: elephc does not parse it.
- The fixture pipeline names every program `test.php`, so an expectation that
  names the case file (`in %sbug37799.php on line 8`) names `test.php` instead.
- The user stream wrappers of the five re-entrancy cases declare parameter and
  return types (`stream_write(string $data): int`), and their `public static
  $call;` property is `public static mixed $call = null;`. elephc infers an
  untyped parameter from its call sites, and nothing calls a stream wrapper's
  methods statically.
- `--SKIPIF--` sections are dropped: they skip 32-bit builds, Windows and builds
  without `ftp_ssl_connect()`, none of which is an elephc target. `--CLEAN--`
  sections are dropped because each case runs in its own directory, which the
  harness removes.

The fake server serves TLS with the self-signed test certificate of
`tests/codegen/io/streams.rs` in place of php-src's `cert.pem`. As in PHP,
`ftp_ssl_connect()` does not verify the certificate.
