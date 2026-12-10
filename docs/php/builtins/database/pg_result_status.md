---
title: "pg_result_status()"
description: "Returns the result status code or command tag."
---

## pg_result_status()

```php
function pg_result_status(PgSql\Result $result, int $mode = PGSQL_STATUS_LONG): string|int
```

Returns the result status code or command tag.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$mode` (`int`), default `PGSQL_STATUS_LONG`, optional

**Returns**: `string|int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_result_status` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_result_status.md).
