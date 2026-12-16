---
title: "pg_set_chunked_rows_size()"
description: "Sets the maximum number of rows per asynchronous result chunk."
---

## pg_set_chunked_rows_size()

```php
function pg_set_chunked_rows_size(PgSql\Connection $connection, int $size): bool
```

Sets the maximum number of rows per asynchronous result chunk.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$size` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_set_chunked_rows_size` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_set_chunked_rows_size.md).
