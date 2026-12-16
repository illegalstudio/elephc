---
title: "pg_fieldisnull()"
description: "Deprecated alias. Use pg_field_is_null() instead."
---

## pg_fieldisnull()

```php
function pg_fieldisnull(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false
```

Deprecated alias. Use pg_field_is_null() instead.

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

For how `pg_fieldisnull` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fieldisnull.md).
