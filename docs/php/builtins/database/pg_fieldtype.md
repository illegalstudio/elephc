---
title: "pg_fieldtype()"
description: "Deprecated alias. Use pg_field_type() instead."
---

## pg_fieldtype()

```php
function pg_fieldtype(PgSql\Result $result, int $field): string
```

Deprecated alias. Use pg_field_type() instead.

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

For how `pg_fieldtype` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fieldtype.md).
