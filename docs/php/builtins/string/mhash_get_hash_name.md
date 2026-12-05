---
title: "mhash_get_hash_name()"
description: "Returns the name of an mhash algorithm id."
---

## mhash_get_hash_name()

```php
function mhash_get_hash_name(int $algo): string|false
```

Returns the name of an mhash algorithm id.

**Parameters**:
- `$algo` (`int`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `mhash_get_hash_name` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/mhash_get_hash_name.md).
