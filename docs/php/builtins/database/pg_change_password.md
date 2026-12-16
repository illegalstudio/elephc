---
title: "pg_change_password()"
description: "Changes the password of a PostgreSQL role."
---

## pg_change_password()

```php
function pg_change_password(PgSql\Connection $connection, string $user, string $password): bool
```

Changes the password of a PostgreSQL role.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$user` (`string`)
- `$password` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_change_password` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_change_password.md).
