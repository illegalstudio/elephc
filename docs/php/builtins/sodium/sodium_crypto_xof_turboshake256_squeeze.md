---
title: "sodium_crypto_xof_turboshake256_squeeze()"
description: "Squeezes output from an incremental turboSHAKE256 state."
---

## sodium_crypto_xof_turboshake256_squeeze()

```php
function sodium_crypto_xof_turboshake256_squeeze(SodiumCryptoXofTurboshake256State $state, int $length): string
```

Squeezes output from an incremental turboSHAKE256 state.

**Parameters**:
- `$state` (`SodiumCryptoXofTurboshake256State`)
- `$length` (`int`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_turboshake256_squeeze` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_turboshake256_squeeze.md).
