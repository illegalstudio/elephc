---
title: "msg_remove_queue()"
description: "Removes a message queue."
---

## msg_remove_queue()

```php
function msg_remove_queue(SysvMessageQueue $queue): bool
```

Removes a message queue.

**Parameters**:
- `$queue` (`SysvMessageQueue`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_remove_queue` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_remove_queue.md).
