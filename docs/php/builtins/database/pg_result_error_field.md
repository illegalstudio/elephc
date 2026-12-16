---
title: "pg_result_error_field()"
description: "Reads a specific PostgreSQL diagnostic field."
---

## pg_result_error_field()

```php
function pg_result_error_field(PgSql\Result $result, int $field_code): string|false|null
```

Reads a specific PostgreSQL diagnostic field.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field_code` (`int`)

**Returns**: `string|false|null`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_result_error_field` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_result_error_field.md).
