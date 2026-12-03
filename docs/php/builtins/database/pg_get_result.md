---
title: "pg_get_result()"
description: "Retrieves the next result from an asynchronous query."
---

## pg_get_result()

```php
function pg_get_result(PgSql\Connection $connection): PgSql\Result|false
```

Retrieves the next result from an asynchronous query.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_get_result` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_get_result.md).
