---
title: "pg_parameter_status()"
description: "Reads a server parameter reported by libpq."
---

## pg_parameter_status()

```php
function pg_parameter_status($connection, string $name = UNKNOWN): string|false
```

Reads a server parameter reported by libpq.

**Parameters**:
- `$connection`
- `$name` (`string`), default `UNKNOWN`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_parameter_status` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_parameter_status.md).
