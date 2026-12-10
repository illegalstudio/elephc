---
title: "pg_put_copy_data()"
description: "Sends a data block during COPY FROM STDIN."
---

## pg_put_copy_data()

```php
function pg_put_copy_data(PgSql\Connection $connection, string $cmd): int
```

Sends a data block during COPY FROM STDIN.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$cmd` (`string`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_put_copy_data` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_put_copy_data.md).
