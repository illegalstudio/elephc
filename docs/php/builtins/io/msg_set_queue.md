---
title: "msg_set_queue()"
description: "Changes queue permissions, ownership or byte limits."
---

## msg_set_queue()

```php
function msg_set_queue(SysvMessageQueue $queue, array $data): bool
```

Changes queue permissions, ownership or byte limits.

**Parameters**:
- `$queue` (`SysvMessageQueue`)
- `$data` (`array`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_set_queue` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_set_queue.md).
