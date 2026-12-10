---
title: "pg_num_fields()"
description: "Returns the field count."
---

## pg_num_fields()

```php
function pg_num_fields(PgSql\Result $result): int
```

Returns the field count.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_num_fields` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_num_fields.md).
