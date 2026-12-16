---
title: "pg_fetch_array()"
description: "Reads one result row using the requested key mode."
---

## pg_fetch_array()

```php
function pg_fetch_array(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_BOTH): array|false
```

Reads one result row using the requested key mode.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row` (`?int`), default `null`, optional
- `$mode` (`int`), default `PGSQL_BOTH`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_array` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_array.md).
