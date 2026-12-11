# PHP `ext/intl` fixture assets

The php-src `ext/intl/tests` corpus is ported to inline Rust `#[test]` cases in
`tests/codegen/intl_php_src_cases.rs`. Those cases are canonical; no `.phpt` file is
committed or parsed by the test process.

This directory keeps only the shared assets the inline fixtures reference:

- `ut_common.inc` and `resourcebundle.inc` are adapted by
  `tests/codegen/intl_php_src.rs` when fixtures are materialized.
- `_files/` holds the ResourceBundle binaries.
- `resourcebundle.build` documents how those binaries are produced.

Tests that php-src skips on this platform remain ignored in the Rust module with the
upstream skip reason.

## Test-only adaptations

These preserve the fixture's observable intent while fitting elephc's current language
surface:

- `ut_common.inc` is a shared test harness, not a php-src fixture. Its `$GLOBALS['oo-mode']`
  switch is replaced by a static `__ElephcIntlMode::$oo` property.
- The wrapper parameters and returns are annotated. PHP's untyped wrapper parameters are
  dynamic `mixed`; elephc's checker resolves them eagerly, so the migration spells the
  concrete `Collator`, `NumberFormatter`, `IntlDateFormatter`, string, and array types the
  fixtures pass.
- `ini_set`/`ini_restore`/`ini_get` for `intl.default_locale` are rewritten to
  `locale_set_default`/`locale_get_default`, which is the API those directives control.
- `--INI-- error_reporting`, `intl.default_locale`, and `date.timezone` are applied at
  fixture startup because the compiled runtime bakes its defaults.
