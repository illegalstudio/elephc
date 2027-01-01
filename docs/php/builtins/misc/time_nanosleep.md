---
title: "time_nanosleep()"
description: "Sleeps for a number of seconds and nanoseconds; a signal handler that interrupts it makes it answer the time left."
---

## time_nanosleep()

```php
function time_nanosleep(int $seconds, int $nanoseconds): array|bool
```

Sleeps for a number of seconds and nanoseconds; a signal handler that interrupts it makes it answer the time left.

**Parameters**:
- `$seconds` (`int`)
- `$nanoseconds` (`int`)

**Returns**: `array|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `time_nanosleep` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/time_nanosleep.md).
