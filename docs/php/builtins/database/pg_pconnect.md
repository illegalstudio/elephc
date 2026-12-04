---
title: "pg_pconnect()"
description: "Opens a persistent PostgreSQL connection."
---

## pg_pconnect()

```php
function pg_pconnect(string $connection_string, int $flags = 0): PgSql\Connection|false
```

Opens a persistent PostgreSQL connection.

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

For how `pg_pconnect` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_pconnect.md).
