---
title: "pg_field_size()"
description: "Returns the fixed storage size of a column type, or -1 for variable size."
---

## pg_field_size()

```php
function pg_field_size(PgSql\Result $result, int $field): int
```

Returns the fixed storage size of a column type, or -1 for variable size.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field` (`int`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_field_size` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_size.md).
