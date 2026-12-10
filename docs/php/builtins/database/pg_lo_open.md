---
title: "pg_lo_open()"
description: "Opens a large object for reading or writing."
---

## pg_lo_open()

```php
function pg_lo_open($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false
```

Opens a large object for reading or writing.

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

For how `pg_lo_open` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_open.md).
