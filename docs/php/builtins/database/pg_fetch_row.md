---
title: "pg_fetch_row()"
description: "Reads one result row using numeric field keys by default."
---

## pg_fetch_row()

```php
function pg_fetch_row(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_NUM): array|false
```

Reads one result row using numeric field keys by default.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row` (`?int`), default `null`, optional
- `$mode` (`int`), default `PGSQL_NUM`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_row` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_row.md).
