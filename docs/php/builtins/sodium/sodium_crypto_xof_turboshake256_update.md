---
title: "sodium_crypto_xof_turboshake256_update()"
description: "Absorbs bytes into an incremental turboSHAKE256 state."
---

## sodium_crypto_xof_turboshake256_update()

```php
function sodium_crypto_xof_turboshake256_update(SodiumCryptoXofTurboshake256State $state, string $message): void
```

Absorbs bytes into an incremental turboSHAKE256 state.

**Parameters**:
- `$state` (`SodiumCryptoXofTurboshake256State`)
- `$message` (`string`)

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_turboshake256_update` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_turboshake256_update.md).
