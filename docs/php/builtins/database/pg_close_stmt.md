---
title: "pg_close_stmt()"
description: "Closes a named prepared statement."
---

## pg_close_stmt()

```php
function pg_close_stmt(Pgsql\Connection $connection, string $statement_name): PgSql\Result|false
```

Closes a named prepared statement.

**Parameters**:
- `$connection` (`Pgsql\Connection`)
- `$statement_name` (`string`)

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_close_stmt` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_close_stmt.md).
