---
title: "pg_exec()"
description: "Alias of pg_query()."
---

## pg_exec()

```php
function pg_exec($connection, string $query = UNKNOWN): PgSql\Result|false
```

Alias of pg_query().

**Parameters**:
- `$connection`
- `$query` (`string`), default `UNKNOWN`, optional

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_exec` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_exec.md).
