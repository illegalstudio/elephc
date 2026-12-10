---
title: "pg_field_num()"
description: "Looks up a column position by name."
---

## pg_field_num()

```php
function pg_field_num(PgSql\Result $result, string $field): int
```

Looks up a column position by name.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field` (`string`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_field_num` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_field_num.md).
