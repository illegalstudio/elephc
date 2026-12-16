---
title: "pg_loopen()"
description: "Deprecated alias. Use pg_lo_open() instead."
---

## pg_loopen()

```php
function pg_loopen($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false
```

Deprecated alias. Use pg_lo_open() instead.

**Parameters**:
- `$connection`
- `$oid`, default `UNKNOWN`, optional
- `$mode` (`string`), default `UNKNOWN`, optional

**Returns**: `PgSql\Lob|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_loopen` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_loopen.md).
