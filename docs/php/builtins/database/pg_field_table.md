---
title: "pg_field_table()"
description: "Returns the name or OID of a column's source table."
---

## pg_field_table()

```php
function pg_field_table(PgSql\Result $result, int $field, bool $oid_only = false): string|int|false
```

Returns the name or OID of a column's source table.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field` (`int`)
- `$oid_only` (`bool`), default `false`, optional

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_field_table` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_table.md).
