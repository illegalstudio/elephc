---
title: "Password"
description: "PHP's core password_* API: bcrypt without libsodium, sodium-gated Argon2i/Argon2id, password_get_info, password_needs_rehash and password_algos."
sidebar:
  order: 27
---

elephc implements PHP's core `password_*` API as synthetic PHP declarations
backed by the pure-Rust `elephc_password` bridge. Bcrypt never requires
libsodium: a program that only uses `PASSWORD_DEFAULT`, `PASSWORD_BCRYPT` or an
explicit `"2y"` algorithm links only that core bridge and reports
`password_algos() === ["2y"]`.

## Functions

```php
function password_hash(string $password, string|int|null $algo, array $options = []): string
function password_verify(string $password, string $hash): bool
function password_get_info(string $hash): array
function password_needs_rehash(string $hash, string|int|null $algo, array $options = []): bool
function password_algos(): array
```

- `$algo` accepts `"2y"`, `"argon2i"`, `"argon2id"`, the matching integer
  selectors, or `null` (bcrypt).
- `password_hash()` returns a `$2y$` bcrypt hash or an `$argon2i$`/`$argon2id$`
  PHC hash. `password_verify()` accepts hashes produced by either provider.
- `password_get_info()` returns `algo`, `algoName` and the algorithm's
  `options` (`cost` for bcrypt, `memory_cost`/`time_cost`/`threads` for Argon2).
- `password_needs_rehash()` compares the hash's algorithm and options with the
  requested selector.
- `password_algos()` lists bcrypt, plus Argon2 when the Sodium surface is
  loaded.

## Bcrypt

Bcrypt cost defaults to 12 and accepts 4 through 31. The implementation rejects
NUL bytes in the password and produces `$2y$` hashes compatible with PHP and
libsodium. PHP 8.5 removed custom salts: supplying the legacy `salt` option emits
`The "salt" option has been ignored, since providing a custom salt is no longer
supported` and hashes with a freshly generated salt.

```php
$hash = password_hash('secret', PASSWORD_BCRYPT, ['cost' => 12]);
var_dump(password_verify('secret', $hash)); // bool(true)
var_dump(password_algos());                 // ["2y"] without Sodium
```

## Argon2 and Sodium

PHP exposes `PASSWORD_ARGON2I`, `PASSWORD_ARGON2ID` and
`PASSWORD_ARGON2_PROVIDER` only when an Argon2 provider is built in. In elephc
those constants are declared by the Sodium prelude, so using them links the
Sodium surface and requires the managed `libsodium` package:

```bash
elephc native add libsodium
```

The implementation accepts `time_cost` 1 and above, including the low values
PHP's libargon2 accepts. `threads` accepts 1 through 16,777,215
(`ARGON2_MAX_LANES`) and becomes the PHC `p` parameter reported by
`password_get_info()`. `memory_cost`, `time_cost` and `threads` use PHP's
`ValueError` messages. The PHP-visible `sodium_crypto_pwhash_str()` functions
remain libsodium's own API and keep libsodium's stricter Argon2i limits; the
core password API is the PHP-compatible provider.

## Availability and eval

The core password prelude is injected by detection when a program names a
`password_*` function or a `PASSWORD_*` constant. `--with-password` force-links
the bcrypt bridge for opaque dynamic calls. The Argon2 constants and
`--with-sodium` force the Sodium surface. The sodium prelude's hidden Argon2
helpers are not separate registry bindings, so eval resolves the same compiled
declarations.

## Known limitation

The compiler's fast-path builtins (`strlen()` and similar) still perform weak scalar
coercion for a runtime-unknown value under `strict_types=1`; that is a compiler-wide
runtime-coercion gap, not specific to the password API. The password and Sodium prelude
helpers validate their own arguments, so their runtime `TypeError`s reach the caller,
including through a user function.
