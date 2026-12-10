---
title: "pg_query_params()"
description: "Executes SQL with positional parameters."
---

## pg_query_params()

```php
function pg_query_params($connection, $query, array $params = UNKNOWN): PgSql\Result|false
```

Executes SQL with positional parameters.

**Parameters**:
- `$connection`
- `$query`
- `$params` (`array`), default `UNKNOWN`, optional

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_query_params` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_query_params.md).
