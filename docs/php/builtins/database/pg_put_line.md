---
title: "pg_put_line()"
description: "Sends a line to a COPY operation."
---

## pg_put_line()

```php
function pg_put_line($connection, string $query = UNKNOWN): bool
```

Sends a line to a COPY operation.

**Parameters**:
- `$connection`
- `$query` (`string`), default `UNKNOWN`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_put_line` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_put_line.md).
