---
title: "pg_connect_poll()"
description: "Advances an asynchronous connection attempt."
---

## pg_connect_poll()

```php
function pg_connect_poll(PgSql\Connection $connection): int
```

Advances an asynchronous connection attempt.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_connect_poll` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_connect_poll.md).
