---
title: "cli_set_process_title()"
description: "Sets the process title that ps and top show."
---

## cli_set_process_title()

```php
function cli_set_process_title(string $title): bool
```

Sets the process title that ps and top show.

**Parameters**:
- `$title` (`string`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `cli_set_process_title` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/cli_set_process_title.md).
