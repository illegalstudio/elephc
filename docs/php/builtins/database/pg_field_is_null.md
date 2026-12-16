---
title: "pg_field_is_null()"
description: "Checks whether a result field contains SQL NULL."
---

## pg_field_is_null()

```php
function pg_field_is_null(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false
```

Checks whether a result field contains SQL NULL.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row`
- `$field` (`string|int`), default `UNKNOWN`, optional

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_field_is_null` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_is_null.md).
