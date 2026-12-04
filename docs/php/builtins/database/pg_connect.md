---
title: "pg_connect()"
description: "Opens a PostgreSQL connection."
---

## pg_connect()

```php
function pg_connect(string $connection_string, int $flags = 0): PgSql\Connection|false
```

Opens a PostgreSQL connection.

**Parameters**:
- `$connection_string` (`string`)
- `$flags` (`int`), default `0`, optional

**Returns**: `PgSql\Connection|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_connect` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_connect.md).
