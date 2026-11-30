---
title: "set_time_limit()"
description: "Limits the maximum execution time."
---

## set_time_limit()

```php
function set_time_limit(int $seconds): bool
```

Limits the maximum execution time.

**Parameters**:
- `$seconds` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `set_time_limit` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/set_time_limit.md).
