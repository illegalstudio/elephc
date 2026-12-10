---
title: "pg_loexport()"
description: "Deprecated alias. Use pg_lo_export() instead."
---

## pg_loexport()

```php
function pg_loexport($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool
```

Deprecated alias. Use pg_lo_export() instead.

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

For how `pg_loexport` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_loexport.md).
