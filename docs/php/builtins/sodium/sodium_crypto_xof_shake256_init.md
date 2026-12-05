---
title: "sodium_crypto_xof_shake256_init()"
description: "Starts an incremental SHAKE256 state."
---

## sodium_crypto_xof_shake256_init()

```php
function sodium_crypto_xof_shake256_init(?int $domain = null): SodiumCryptoXofShake256State
```

Starts an incremental SHAKE256 state.

**Parameters**:
- `$domain` (`?int`), default `null`, optional

**Returns**: `SodiumCryptoXofShake256State`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_xof_shake256_init` is implemented in the compiler, see [the internals page](../../../internals/builtins/sodium/sodium_crypto_xof_shake256_init.md).
