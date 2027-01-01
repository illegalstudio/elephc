---
title: "time_sleep_until()"
description: "Sleeps until a Unix timestamp, given with a fraction of a second."
---

## time_sleep_until()

```php
function time_sleep_until(float $timestamp): bool
```

Sleeps until a Unix timestamp, given with a fraction of a second.

**Parameters**:
- `$timestamp` (`float`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `time_sleep_until` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/time_sleep_until.md).
