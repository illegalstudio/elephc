---
title: "pg_socket_poll()"
description: "Waits for socket readability or writability."
---

## pg_socket_poll()

```php
function pg_socket_poll($socket, int $read, int $write, int $timeout = -1): int
```

Waits for socket readability or writability.

**Parameters**:
- `$socket`
- `$read` (`int`)
- `$write` (`int`)
- `$timeout` (`int`), default `-1`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_socket_poll` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_socket_poll.md).
