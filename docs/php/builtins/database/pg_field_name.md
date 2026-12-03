---
title: "pg_field_name()"
description: "Returns a column name by position."
---

## pg_field_name()

```php
function pg_field_name(PgSql\Result $result, int $field): string
```

Returns a column name by position.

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

For how `pg_field_name` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_name.md).
