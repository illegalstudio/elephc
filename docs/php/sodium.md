---
title: "Sodium"
description: "PHP's ext/sodium cryptography surface over a pinned libsodium 1.0.22, including the PHP 8.6 XOF, IPcrypt and KEM families, 152 functions, 134 constants, by-reference state functions and the SodiumException class."
sidebar:
  order: 26
---

elephc implements PHP's **Sodium** extension by linking the same library php-src
uses: a pinned **libsodium 1.0.22** static archive managed by the native-package
catalog. The PHP-visible surface is the complete php-src 8.6 one — all 152
procedural functions, every `SODIUM_*` constant, the `SodiumException` class,
the four incremental XOF state classes, and the eight by-reference state
functions (`sodium_add`, `sodium_increment`, `sodium_memzero`,
`sodium_crypto_generichash_update`/`_final`, and the three secretstream state
functions).

PHP 8.6's additions come from the same `elephc-sodium` bridge crate but are
implemented in Rust rather than called through libsodium, because the pinned
libsodium 1.0.22 predates them: SHAKE128/256 and TurboSHAKE128/256 one-shot and
streaming states, `sodium_bin2ip()`/`sodium_ip2bin()`, the plain/ND/NDX/PFX
IPcrypt families, and the X-Wing/ML-KEM-768 key encapsulation surface. They are
byte-compatible with php-src 8.6 and covered by `tests/codegen/sodium_php86.rs`.

The extension is pay-for-use. A program that never names a `sodium_*` function
or `SodiumException` does not inject the prelude, does not link `libsodium`, and
does not require the managed package.

## Enable Sodium

Detection is automatic when the program calls a `sodium_*` function, names
`SodiumException`, or keeps a `sodium_*` name in a `callable`/string variable it
later invokes. Install the managed package once per target:

```bash
elephc native add libsodium
```

Force the whole surface for dynamic code whose calls are not visible in the
source (an interpreted string or a callable table behind `mixed`):

```bash
elephc --with-sodium program.php
```

A missing package fails closed with the `elephc native add libsodium` recovery;
there is no system `-lsodium` fallback. The iOS targets link the same static
archive and need no extra system framework.

## Example

```php
<?php
$key = sodium_crypto_secretbox_keygen();
$nonce = random_bytes(SODIUM_CRYPTO_SECRETBOX_NONCEBYTES);

$ciphertext = sodium_crypto_secretbox('hello', $nonce, $key);
echo sodium_crypto_secretbox_open($ciphertext, $nonce, $key), "\n";

$hash = sodium_crypto_pwhash_str(
    'correct horse battery staple',
    SODIUM_CRYPTO_PWHASH_OPSLIMIT_INTERACTIVE,
    SODIUM_CRYPTO_PWHASH_MEMLIMIT_INTERACTIVE,
);
var_dump(sodium_crypto_pwhash_str_verify($hash, 'correct horse battery staple'));
```

## Compatibility

- Binary strings are fully supported: every input and output crosses the bridge
  as binary data, never as a NUL-terminated C string.
- The eight by-reference functions mutate their argument exactly like php-src for
  locals, array elements, declared properties and dynamic object properties. Writing
  the mutator's `null` reset through a property whose declared type cannot hold null
  raises php-src's reference-assignment `TypeError`. A local that is itself bound by
  reference (`$r = &$v`) is refused by the compiler's general by-reference storage rule,
  which applies to user functions too; pass the underlying variable instead.
  `sodium_memzero()` wipes a uniquely owned string payload before converting the argument
  to `null`; BLAKE2b finalization wipes the keyed state before resetting it, and
  secretstream states reset their reference to `null` after use.
- Argument validation, exception classes, and messages match php-src 8.5,
  including `SodiumException` versus `TypeError` boundaries and the
  `password_hash()` Argon2 and bcrypt string formats. The PHP 8.6-only families
  follow the 8.6 diagnostics and return-value contracts.
- The 42 PHP 8.6 prelude functions (XOF states, IP conversion, IPcrypt and KEM)
  are ordinary injected PHP functions, not registry builtins; they carry the
  shared catalog contracts so reflection, docs and strict-PHP visibility stay
  coherent.
- The 102 registry-backed sodium builtins defer argument coercion to the prelude helpers, so a
  runtime-unknown value raises php-src's `TypeError` inside a user function and the
  exception reaches the caller. The eight mutators carry real `string &$...`
  declarations, so a statically known non-string operand is rejected at compile time;
  runtime-unknown values raise php-src's runtime diagnostic.
- `sodium_crypto_pwhash_str()` produces libsodium's `$argon2id$...` format, and
  `sodium_crypto_pwhash_str_verify()` also accepts the `$argon2i$...` hashes
  produced by `password_hash()`.
- The managed libsodium 1.0.22 provides the AEGIS-128L/AEGIS-256 functions and
  constants. A PHP 8.5.10 build linked against this libsodium exposes them, so the
  compatibility baseline counts them as part of the 8.5 surface.
- Uncaught sodium errors hide the generated bridge helpers, so secret operands do
  not reach stderr. The two php-src backtrace fixtures assert the complete stack
  trace, including the internal builtin frame and the user-function frames.

The core `password` API is documented in [Password](password.md). Bcrypt
(`2y`, `PASSWORD_DEFAULT`, `PASSWORD_BCRYPT`) is a core provider and never
requires libsodium. The Argon2i/Argon2id constants and their availability marker
are contributed by the Sodium prelude, so an Argon2 program links the Sodium
surface; its implementation accepts PHP's `time_cost` values from 1 upward.
`PASSWORD_ARGON2_PROVIDER` reports `"standard"`, matching the PHP reference
build; the Argon2 surface itself is gated by this extension.

The full 31-case php-src Sodium corpus now runs, including the three
`password_hash()` interoperability fixtures and `bug78516`.

## Inside `eval()`

A host program that linked Sodium registers the compiled prelude helpers in its
eval context, so `eval()` code can call the non-mutating `sodium_*` functions
exactly as compiled code can. The eight by-reference mutators (`sodium_add`,
`sodium_increment`, `sodium_memzero`, the incremental BLAKE2b pair, and the
three secretstream state functions) are ordinary PHP functions with `&$`
parameters. Eval therefore mutates the same local, array element, or property
the AOT call mutates, including through named and dynamic calls. A program that never linked Sodium keeps PHP's catchable
`Error: Call to undefined function sodium_*()` for the whole surface.
