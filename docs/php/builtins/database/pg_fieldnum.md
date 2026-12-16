---
title: "pg_fieldnum()"
description: "Deprecated alias. Use pg_field_num() instead."
---

## pg_fieldnum()

```php
function pg_fieldnum(PgSql\Result $result, string $field): int
```

Deprecated alias. Use pg_field_num() instead.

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

For how `pg_fieldnum` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fieldnum.md).
