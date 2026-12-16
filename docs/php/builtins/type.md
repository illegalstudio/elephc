---
title: "Type builtins"
description: "Builtins in the Type category."
sidebar:
  order: 104
---

## Type builtins

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`boolval()`](./type/boolval.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`ctype_alnum()`](./type/ctype_alnum.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_alpha()`](./type/ctype_alpha.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_cntrl()`](./type/ctype_cntrl.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_digit()`](./type/ctype_digit.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_graph()`](./type/ctype_graph.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_lower()`](./type/ctype_lower.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_print()`](./type/ctype_print.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_punct()`](./type/ctype_punct.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_space()`](./type/ctype_space.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_upper()`](./type/ctype_upper.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_xdigit()`](./type/ctype_xdigit.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`doubleval()`](./type/doubleval.md) | `(mixed $value): float` | `float` | ✓ | ✓ |
| [`floatval()`](./type/floatval.md) | `(mixed $value): float` | `float` | ✓ | ✓ |
| [`get_debug_type()`](./type/get_debug_type.md) | `(mixed $value): string` | `string` | ✓ | - |
| [`get_resource_id()`](./type/get_resource_id.md) | `(resource $resource): int` | `int` | ✓ | ✓ |
| [`get_resource_type()`](./type/get_resource_type.md) | `(resource $resource): string` | `string` | ✓ | ✓ |
| [`gettype()`](./type/gettype.md) | `(mixed $value): string` | `string` | ✓ | ✓ |
| [`intval()`](./type/intval.md) | `(mixed $value, int $base = 10): int` | `int` | ✓ | ✓ |
| [`is_array()`](./type/is_array.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_bool()`](./type/is_bool.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_callable()`](./type/is_callable.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_countable()`](./type/is_countable.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_double()`](./type/is_double.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_float()`](./type/is_float.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_int()`](./type/is_int.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_integer()`](./type/is_integer.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_iterable()`](./type/is_iterable.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_long()`](./type/is_long.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_null()`](./type/is_null.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_numeric()`](./type/is_numeric.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_object()`](./type/is_object.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_real()`](./type/is_real.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_resource()`](./type/is_resource.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_scalar()`](./type/is_scalar.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_string()`](./type/is_string.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`settype()`](./type/settype.md) | `(mixed &$var, string $type): bool` | `bool` | ✓ | ✓ |
| [`strval()`](./type/strval.md) | `(mixed $value): string` | `string` | ✓ | ✓ |
| [`var_export()`](./type/var_export.md) | `(mixed $value, bool $return = false): mixed` | `mixed` | ✓ | - |
