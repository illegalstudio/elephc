# php-src `ext/fileinfo/tests` migrated cases

This directory keeps the binary/text assets used by the 62 PHP 8.5.10
`ext/fileinfo/tests` cases. The test code and expected output live as ordinary Rust
`#[test]` functions in `tests/codegen/fileinfo_php_src_cases.rs`; the original
`.phpt` sources are no longer committed. `tests/codegen/fileinfo_php_src.rs`
provides the shared asset-aware compile/run helper. No php-src checkout or host PHP
is needed at test time, and the test process never parses a `.phpt` file.

Source: https://github.com/php/php-src/tree/PHP-8.5.10/ext/fileinfo/tests
License: PHP License 3.01 (`LICENSE`). The `magic` database and `upstream/`
fixtures originate from libmagic; see `crates/elephc-fileinfo/NOTICE.md`.

To add or refresh a case, edit the Rust test directly and place any binary/text
asset it needs in this directory. To compare a newer php-src checkout against the
compiler without changing the committed Rust tests, run
`scripts/php-src-fileinfo.py --php-src /path/to/php-src`; it reads that checkout's
`.phpt` files and replays them through the compiler.
