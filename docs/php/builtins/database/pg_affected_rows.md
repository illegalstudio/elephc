---
title: "pg_affected_rows()"
description: "Returns the number of rows changed by the command."
---

## pg_affected_rows()

```php
function pg_affected_rows(PgSql\Result $result): int
```

Returns the number of rows changed by the command.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_affected_rows` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_affected_rows.md).
