---
title: "set_time_limit()"
description: "Sets max_execution_time and restarts the CPU timer that ends the script with a fatal error when it expires; 0 removes the limit."
---

## set_time_limit()

```php
function set_time_limit(int $seconds): bool
```

Sets max_execution_time and restarts the CPU timer that ends the script with a fatal error when it expires; 0 removes the limit.

**Parameters**:
- `$seconds` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `set_time_limit` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/set_time_limit.md).
