---
title: "pg_prepare()"
description: "Prepares a named statement."
---

## pg_prepare()

```php
function pg_prepare($connection, string $statement_name, string $query = UNKNOWN): PgSql\Result|false
```

Prepares a named statement.

**Parameters**:
- `$connection`
- `$statement_name` (`string`)
- `$query` (`string`), default `UNKNOWN`, optional

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_prepare` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_prepare.md).
