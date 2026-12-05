---
title: "readline_info()"
description: "Gets or sets the line editor's internal variables."
---

## readline_info()

```php
function readline_info(?string $var_name = null, $value = null): mixed
```

Gets or sets the line editor's internal variables.

**Parameters**:
- `$var_name` (`?string`), default `null`, optional
- `$value`, default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readline_info` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readline_info.md).
