---
title: "pg_field_type_oid()"
description: "Returns the PostgreSQL type OID of a column."
---

## pg_field_type_oid()

```php
function pg_field_type_oid(PgSql\Result $result, int $field): string|int
```

Returns the PostgreSQL type OID of a column.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field` (`int`)

**Returns**: `string|int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_field_type_oid` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_type_oid.md).
