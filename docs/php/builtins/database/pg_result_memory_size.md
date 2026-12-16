---
title: "pg_result_memory_size()"
description: "Returns the memory occupied by a buffered result."
---

## pg_result_memory_size()

```php
function pg_result_memory_size(PgSql\Result $result): int
```

Returns the memory occupied by a buffered result.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_result_memory_size` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_result_memory_size.md).
