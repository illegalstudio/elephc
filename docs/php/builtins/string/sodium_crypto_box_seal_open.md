---
title: "sodium_crypto_box_seal_open()"
description: "Opens a sealed box with a keypair, returning false when it does not authenticate."
---

## sodium_crypto_box_seal_open()

```php
function sodium_crypto_box_seal_open(string $ciphertext, string $key_pair): mixed
```

Opens a sealed box with a keypair, returning false when it does not authenticate.

**Parameters**:
- `$ciphertext` (`string`)
- `$key_pair` (`string`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sodium_crypto_box_seal_open` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/sodium_crypto_box_seal_open.md).
