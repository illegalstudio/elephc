---
title: "pg_fieldname()"
description: "Deprecated alias. Use pg_field_name() instead."
---

## pg_fieldname()

```php
function pg_fieldname(PgSql\Result $result, int $field): string
```

Deprecated alias. Use pg_field_name() instead.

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

For how `pg_fieldname` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fieldname.md).
