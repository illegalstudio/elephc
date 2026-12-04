---
title: "pg_result_error()"
description: "Returns a result's error message."
---

## pg_result_error()

```php
function pg_result_error(PgSql\Result $result): string|false
```

Returns a result's error message.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_result_error` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_result_error.md).
