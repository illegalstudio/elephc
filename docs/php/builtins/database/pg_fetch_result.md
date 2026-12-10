---
title: "pg_fetch_result()"
description: "Reads one field of a result row."
---

## pg_fetch_result()

```php
function pg_fetch_result(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null
```

Reads one field of a result row.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row`
- `$field` (`string|int`), default `UNKNOWN`, optional

**Returns**: `string|false|null`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_result` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_result.md).
