---
title: "pg_put_copy_end()"
description: "Signals the end of COPY input, optionally reporting an error."
---

## pg_put_copy_end()

```php
function pg_put_copy_end(PgSql\Connection $connection, ?string $error = null): int
```

Signals the end of COPY input, optionally reporting an error.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$error` (`?string`), default `null`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_put_copy_end` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_put_copy_end.md).
