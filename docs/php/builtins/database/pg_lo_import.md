---
title: "pg_lo_import()"
description: "Creates a large object from a local file."
---

## pg_lo_import()

```php
function pg_lo_import($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false
```

Creates a large object from a local file.

**Parameters**:
- `$connection`
- `$filename`, default `UNKNOWN`, optional
- `$oid`, default `UNKNOWN`, optional

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_import` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_import.md).
