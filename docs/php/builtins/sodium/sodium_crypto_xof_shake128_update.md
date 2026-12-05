---
title: "sodium_crypto_xof_shake128_update()"
description: "Absorbs bytes into an incremental SHAKE128 state."
---

## sodium_crypto_xof_shake128_update()

```php
function sodium_crypto_xof_shake128_update(SodiumCryptoXofShake128State $state, string $message): void
```

Absorbs bytes into an incremental SHAKE128 state.

**Parameters**:
- `$state` (`SodiumCryptoXofShake128State`)
- `$message` (`string`)

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_shake128_update` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_shake128_update.md).
