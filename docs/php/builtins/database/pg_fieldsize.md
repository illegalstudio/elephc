---
title: "pg_fieldsize()"
description: "Deprecated alias. Use pg_field_size() instead."
---

## pg_fieldsize()

```php
function pg_fieldsize(PgSql\Result $result, int $field): int
```

Deprecated alias. Use pg_field_size() instead.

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

For how `pg_fieldsize` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fieldsize.md).
