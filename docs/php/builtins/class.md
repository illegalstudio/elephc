---
title: "Class builtins"
description: "Builtins in the Class category."
sidebar:
  order: 115
---

## Class builtins

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`class_alias()`](./class/class_alias.md) | `(string $class, string $alias, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`class_attribute_args()`](./class/class_attribute_args.md) | `(string $class_name, string $attribute_name): array` | `array` | ✓ | ✓ |
| [`class_attribute_names()`](./class/class_attribute_names.md) | `(string $class_name): array` | `array` | ✓ | ✓ |
| [`class_exists()`](./class/class_exists.md) | `(string $class, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`class_get_attributes()`](./class/class_get_attributes.md) | `(string $class_name): array` | `array` | ✓ | ✓ |
| [`class_implements()`](./class/class_implements.md) | `(mixed $object_or_class, bool $autoload = true): mixed` | `mixed` | ✓ | ✓ |
| [`class_parents()`](./class/class_parents.md) | `(mixed $object_or_class, bool $autoload = true): mixed` | `mixed` | ✓ | ✓ |
| [`class_uses()`](./class/class_uses.md) | `(mixed $object_or_class, bool $autoload = true): mixed` | `mixed` | ✓ | ✓ |
| [`enum_exists()`](./class/enum_exists.md) | `(string $enum, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`function_exists()`](./class/function_exists.md) | `(string $function): bool` | `bool` | ✓ | ✓ |
| [`get_called_class()`](./class/get_called_class.md) | `(): string` | `string` | ✓ | ✓ |
| [`get_class()`](./class/get_class.md) | `(object $object = null): string` | `string` | ✓ | ✓ |
| [`get_class_methods()`](./class/get_class_methods.md) | `(mixed $object_or_class): array` | `array` | ✓ | ✓ |
| [`get_class_vars()`](./class/get_class_vars.md) | `(mixed $class): array` | `array` | ✓ | ✓ |
| [`get_declared_classes()`](./class/get_declared_classes.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_declared_interfaces()`](./class/get_declared_interfaces.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_declared_traits()`](./class/get_declared_traits.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_object_vars()`](./class/get_object_vars.md) | `(mixed $object): array` | `array` | ✓ | ✓ |
| [`get_parent_class()`](./class/get_parent_class.md) | `(mixed $object_or_class = null): string|false` | `string|false` | ✓ | ✓ |
| [`interface_exists()`](./class/interface_exists.md) | `(string $interface, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`is_a()`](./class/is_a.md) | `(object $object_or_class, string $class, bool $allow_string = false): bool` | `bool` | ✓ | ✓ |
| [`is_subclass_of()`](./class/is_subclass_of.md) | `(mixed $object_or_class, string $class, bool $allow_string = true): bool` | `bool` | ✓ | ✓ |
| [`method_exists()`](./class/method_exists.md) | `(mixed $object_or_class, string $method): bool` | `bool` | ✓ | ✓ |
| [`property_exists()`](./class/property_exists.md) | `(mixed $object_or_class, string $property): bool` | `bool` | ✓ | ✓ |
| [`trait_exists()`](./class/trait_exists.md) | `(string $trait, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
