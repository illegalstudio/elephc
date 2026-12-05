---
title: "sodium_crypto_xof_turboshake128_update()"
description: "Absorbs bytes into an incremental turboSHAKE128 state."
---

## sodium_crypto_xof_turboshake128_update()

```php
function sodium_crypto_xof_turboshake128_update(SodiumCryptoXofTurboshake128State $state, string $message): void
```

Absorbs bytes into an incremental turboSHAKE128 state.

**Parameters**:
- `$state` (`SodiumCryptoXofTurboshake128State`)
- `$message` (`string`)

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_turboshake128_update` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_turboshake128_update.md).
