---
title: "pg_field_type()"
description: "Returns the PostgreSQL type name of a column."
---

## pg_field_type()

```php
function pg_field_type(PgSql\Result $result, int $field): string
```

Returns the PostgreSQL type name of a column.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field` (`int`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_field_type` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_type.md).
