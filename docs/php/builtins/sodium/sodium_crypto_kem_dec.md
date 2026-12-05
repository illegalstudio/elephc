---
title: "sodium_crypto_kem_dec()"
description: "Decapsulates an X-Wing shared secret."
---

## sodium_crypto_kem_dec()

```php
function sodium_crypto_kem_dec(string $ciphertext, string $secret_key): string
```

Decapsulates an X-Wing shared secret.

**Parameters**:
- `$ciphertext` (`string`)
- `$secret_key` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_kem_dec` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_kem_dec.md).
