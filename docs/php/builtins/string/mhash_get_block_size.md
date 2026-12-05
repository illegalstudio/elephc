---
title: "mhash_get_block_size()"
description: "Returns the digest size of an mhash algorithm id."
---

## mhash_get_block_size()

```php
function mhash_get_block_size(int $algo): int|false
```

Returns the digest size of an mhash algorithm id.

**Parameters**:
- `$algo` (`int`)

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `mhash_get_block_size` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/mhash_get_block_size.md).
