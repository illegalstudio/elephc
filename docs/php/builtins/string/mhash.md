---
title: "mhash()"
description: "Computes a raw hash, or an HMAC when a key is given, by mhash algorithm id."
---

## mhash()

```php
function mhash(int $algo, string $data, ?string $key = null): string|false
```

Computes a raw hash, or an HMAC when a key is given, by mhash algorithm id.

**Parameters**:
- `$algo` (`int`)
- `$data` (`string`)
- `$key` (`?string`), default `null`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `mhash` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/mhash.md).
