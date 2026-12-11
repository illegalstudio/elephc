---
title: "hash_hmac_file()"
description: "Generates a keyed HMAC digest of a file's contents."
---

## hash_hmac_file()

```php
function hash_hmac_file(string $algo, string $filename, string $key, bool $binary = false): string|false
```

Generates a keyed HMAC digest of a file's contents.

**Parameters**:
- `$algo` (`string`)
- `$filename` (`string`)
- `$key` (`string`)
- `$binary` (`bool`), default `false`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_hmac_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/hash_hmac_file.md).
