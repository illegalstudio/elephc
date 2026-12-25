---
title: "preg_replace_callback_array()"
description: "Performs regular expression search and replace using callbacks from a map."
sidebar:
  order: 304
---

## preg_replace_callback_array()

```php
function preg_replace_callback_array(mixed $pattern, mixed $subject, int $limit = -1, mixed $count = null, int $flags = 0): mixed
```

Performs regular expression search and replace using callbacks from a map.

**Parameters**:
- `$pattern` (`mixed`)
- `$subject` (`mixed`)
- `$limit` (`int`), default `-1`, optional
- `$count` (`mixed`), passed by reference, default `null`, optional
- `$flags` (`int`), default `0`, optional

**Returns**: `mixed`

## Availability

- **Compiled (AOT)**: supported by the Elephc code generator.
- **`eval()` (magician interpreter)**: supported — declarative interpreter builtin ([`crates/elephc-magician/src/interpreter/builtins/regex/preg_replace_callback_array.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/regex/preg_replace_callback_array.rs)).

_No examples yet — check `examples/` and `showcases/` for usage patterns._







## Internals

For how `preg_replace_callback_array` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/preg_replace_callback_array.md).
