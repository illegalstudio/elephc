---
title: "pg_fetch_object()"
description: "Hydrates an object from a result row and invokes its constructor."
---

## pg_fetch_object()

```php
function pg_fetch_object(PgSql\Result $result, ?int $row = null, string $class = 'stdClass', array $constructor_args = []): object|false
```

Hydrates an object from a result row and invokes its constructor.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row` (`?int`), default `null`, optional
- `$class` (`string`), default `'stdClass'`, optional
- `$constructor_args` (`array`), default `[]`, optional

**Returns**: `object|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_object` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_object.md).
