---
title: "pg_last_notice()"
description: "Reads or clears notices received on a connection."
---

## pg_last_notice()

```php
function pg_last_notice(PgSql\Connection $connection, int $mode = PGSQL_NOTICE_LAST): array|string|bool
```

Reads or clears notices received on a connection.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$mode` (`int`), default `PGSQL_NOTICE_LAST`, optional

**Returns**: `array|string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_last_notice` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_last_notice.md).
