---
title: "getmyinode()"
description: "Gets the inode of the running program's executable."
---

## getmyinode()

```php
function getmyinode(): int|false
```

Gets the inode of the running program's executable.

**Parameters**: none.

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `getmyinode` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/getmyinode.md).
