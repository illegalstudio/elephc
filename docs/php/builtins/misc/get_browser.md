---
title: "get_browser()"
description: "Describes a browser from the browscap file loaded at startup, as an object or an array."
---

## get_browser()

```php
function get_browser(?string $user_agent = null, bool $return_array = false): object|array|false
```

Describes a browser from the browscap file loaded at startup, as an object or an array.

**Parameters**:
- `$user_agent` (`?string`), default `null`, optional
- `$return_array` (`bool`), default `false`, optional

**Returns**: `object|array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `get_browser` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/get_browser.md).
