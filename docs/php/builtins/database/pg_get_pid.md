---
title: "pg_get_pid()"
description: "Returns the process ID of the server connection."
---

## pg_get_pid()

```php
function pg_get_pid(PgSql\Connection $connection): int
```

Returns the process ID of the server connection.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_get_pid` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_get_pid.md).
