---
title: "sodium_crypto_xof_turboshake256()"
description: "Computes a one-shot turboSHAKE256 digest."
---

## sodium_crypto_xof_turboshake256()

```php
function sodium_crypto_xof_turboshake256(int $length, string $message): string
```

Computes a one-shot turboSHAKE256 digest.

**Parameters**:
- `$length` (`int`)
- `$message` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_turboshake256` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_turboshake256.md).
