---
title: "pg_freeresult()"
description: "Deprecated alias. Use pg_free_result() instead."
---

## pg_freeresult()

```php
function pg_freeresult(PgSql\Result $result): bool
```

Deprecated alias. Use pg_free_result() instead.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_freeresult` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_freeresult.md).
