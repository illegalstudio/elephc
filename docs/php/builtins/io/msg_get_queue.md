---
title: "msg_get_queue()"
description: "Opens or creates a message queue."
---

## msg_get_queue()

```php
function msg_get_queue(int $key, int $permissions = 438): SysvMessageQueue|false
```

Opens or creates a message queue.

**Parameters**:
- `$key` (`int`)
- `$permissions` (`int`), default `438`, optional

**Returns**: `SysvMessageQueue|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_get_queue` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_get_queue.md).
