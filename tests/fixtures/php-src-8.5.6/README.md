# php-src GMP test corpus

The GMP implementation is judged against the same fixtures as PHP itself. The cases are
ported to inline Rust fixtures in `tests/codegen/gmp_php_src_cases.rs`; that module is
canonical and no `.phpt` file is committed or parsed at run time.

- Source: `php-src`, branch `PHP-8.5`, commit
  `5d3b85c1ee475c978236120007935daa63f9668a` (`PHP_VERSION` 8.5.6).
- Path: `ext/gmp/tests` (99 cases).
- Licence: PHP License 3.01, reproduced in `./LICENSE`.

The runner lives in `tests/codegen/gmp_php_src.rs`. Do not edit a fixture to make a run
pass: a divergence belongs in the runner's explicit exclusion table or in the compiler.
Refresh procedure: re-port the chosen upstream cases into the inline module from a
php-src checkout of the commit above, then update the commit in this file. Do not commit
the upstream `.phpt` files.
