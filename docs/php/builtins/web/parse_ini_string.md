---
title: "parse_ini_string()"
description: "Parses an ini configuration string with PHP's scanner and grammar: sections, constants, ${name} references, bitwise expressions and the raw and typed scanner modes."
---

## parse_ini_string()

```php
function parse_ini_string(string $ini_string, bool $process_sections = false, int $scanner_mode = INI_SCANNER_NORMAL): array|false
```

Parses an ini configuration string with PHP's scanner and grammar: sections, constants, ${name} references, bitwise expressions and the raw and typed scanner modes.

**Parameters**:
- `$ini_string` (`string`)
- `$process_sections` (`bool`), default `false`, optional
- `$scanner_mode` (`int`), default `INI_SCANNER_NORMAL`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `parse_ini_string` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/parse_ini_string.md).
