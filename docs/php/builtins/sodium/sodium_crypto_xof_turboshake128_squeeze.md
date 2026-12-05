---
title: "sodium_crypto_xof_turboshake128_squeeze()"
description: "Squeezes output from an incremental turboSHAKE128 state."
---

## sodium_crypto_xof_turboshake128_squeeze()

```php
function sodium_crypto_xof_turboshake128_squeeze(SodiumCryptoXofTurboshake128State $state, int $length): string
```

Squeezes output from an incremental turboSHAKE128 state.

**Parameters**:
- `$state` (`SodiumCryptoXofTurboshake128State`)
- `$length` (`int`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_turboshake128_squeeze` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_turboshake128_squeeze.md).
