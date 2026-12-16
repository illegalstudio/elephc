---
title: "pg_free_result()"
description: "Releases a buffered query result."
---

## pg_free_result()

```php
function pg_free_result(PgSql\Result $result): bool
```

Releases a buffered query result.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_free_result` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_free_result.md).
