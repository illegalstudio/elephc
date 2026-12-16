---
title: "pg_lo_export()"
description: "Copies a large object into a local file."
---

## pg_lo_export()

```php
function pg_lo_export($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool
```

Copies a large object into a local file.

**Parameters**:
- `$connection`
- `$oid`, default `UNKNOWN`, optional
- `$filename`, default `UNKNOWN`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_export` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_export.md).
