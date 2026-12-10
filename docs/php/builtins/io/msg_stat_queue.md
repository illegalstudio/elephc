---
title: "msg_stat_queue()"
description: "Reads queue ownership, limits and activity counters."
---

## msg_stat_queue()

```php
function msg_stat_queue(SysvMessageQueue $queue): array|false
```

Reads queue ownership, limits and activity counters.

**Parameters**:
- `$queue` (`SysvMessageQueue`)

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_stat_queue` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_stat_queue.md).
