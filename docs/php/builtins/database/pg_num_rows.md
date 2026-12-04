---
title: "pg_num_rows()"
description: "Returns the tuple count."
---

## pg_num_rows()

```php
function pg_num_rows(PgSql\Result $result): int
```

Returns the tuple count.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_num_rows` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_num_rows.md).
