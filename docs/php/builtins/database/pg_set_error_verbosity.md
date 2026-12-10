---
title: "pg_set_error_verbosity()"
description: "Changes the detail level of libpq error messages."
---

## pg_set_error_verbosity()

```php
function pg_set_error_verbosity($connection, int $verbosity = UNKNOWN): int|false
```

Changes the detail level of libpq error messages.

**Parameters**:
- `$connection`
- `$verbosity` (`int`), default `UNKNOWN`, optional

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_set_error_verbosity` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_set_error_verbosity.md).
