---
title: "pg_set_error_context_visibility()"
description: "Sets when libpq includes context in error messages."
---

## pg_set_error_context_visibility()

```php
function pg_set_error_context_visibility(PgSql\Connection $connection, int $visibility): int
```

Sets when libpq includes context in error messages.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$visibility` (`int`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_set_error_context_visibility` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_set_error_context_visibility.md).
