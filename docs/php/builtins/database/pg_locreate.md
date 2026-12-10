---
title: "pg_locreate()"
description: "Deprecated alias. Use pg_lo_create() instead."
---

## pg_locreate()

```php
function pg_locreate($connection = UNKNOWN, $oid = UNKNOWN): string|int|false
```

Deprecated alias. Use pg_lo_create() instead.

**Parameters**:
- `$connection`, default `UNKNOWN`, optional
- `$oid`, default `UNKNOWN`, optional

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_locreate` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_locreate.md).
