---
title: "hash_hkdf()"
description: "Derives a key with HKDF (RFC 5869) from the supplied key material."
---

## hash_hkdf()

```php
function hash_hkdf(string $algo, string $key, int $length = 0, string $info = '', string $salt = ''): string
```

Derives a key with HKDF (RFC 5869) from the supplied key material.

**Parameters**:
- `$algo` (`string`)
- `$key` (`string`)
- `$length` (`int`), default `0`, optional
- `$info` (`string`), default `''`, optional
- `$salt` (`string`), default `''`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_hkdf` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/hash_hkdf.md).
