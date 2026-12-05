---
title: "Builtins"
description: "Index of all PHP builtins supported by Elephc."
sidebar:
  order: 0
---

## Builtins

Browse by category: [Array](./builtins/array.md) · [Buffer](./builtins/buffer.md) · [Class](./builtins/class.md) · [Database](./builtins/database.md) · [Date](./builtins/date.md) · [Filesystem](./builtins/filesystem.md) · [Filter](./builtins/filter.md) · [IO](./builtins/io.md) · [Image](./builtins/image.md) · [Intl](./builtins/intl.md) · [JSON](./builtins/json.md) · [Math](./builtins/math.md) · [Misc](./builtins/misc.md) · [Network](./builtins/network.md) · [Password](./builtins/password.md) · [Pointer](./builtins/pointer.md) · [Process](./builtins/process.md) · [Regex](./builtins/regex.md) · [SPL](./builtins/spl.md) · [Sodium](./builtins/sodium.md) · [Streams](./builtins/streams.md) · [String](./builtins/string.md) · [Tidy](./builtins/tidy.md) · [Type](./builtins/type.md) · [Uri](./builtins/uri.md) · [Web](./builtins/web.md) · [XML](./builtins/xml.md)

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`array_all()`](./builtins/array/array_all.md) | `(mixed $array, mixed $callback): bool` | `bool` | ✓ | - |
| [`array_any()`](./builtins/array/array_any.md) | `(mixed $array, mixed $callback): bool` | `bool` | ✓ | - |
| [`array_change_key_case()`](./builtins/array/array_change_key_case.md) | `(mixed $array, int $case = 0): array` | `array` | ✓ | ✓ |
| [`array_chunk()`](./builtins/array/array_chunk.md) | `(array $array, int $length, bool $preserve_keys = false): array` | `array` | ✓ | ✓ |
| [`array_column()`](./builtins/array/array_column.md) | `(array $array, string $column_key): array` | `array` | ✓ | ✓ |
| [`array_combine()`](./builtins/array/array_combine.md) | `(array $keys, array $values): array` | `array` | ✓ | ✓ |
| [`array_count_values()`](./builtins/array/array_count_values.md) | `(array $array): array` | `array` | ✓ | ✓ |
| [`array_diff()`](./builtins/array/array_diff.md) | `(array $array, ...$arrays): array` | `array` | ✓ | ✓ |
| [`array_diff_assoc()`](./builtins/array/array_diff_assoc.md) | `(array $array, ...$arrays): mixed` | `mixed` | ✓ | - |
| [`array_diff_key()`](./builtins/array/array_diff_key.md) | `(array $array, ...$arrays): array` | `array` | ✓ | ✓ |
| [`array_diff_uassoc()`](./builtins/array/array_diff_uassoc.md) | `(mixed $array, mixed $array2, mixed $key_compare_func): array` | `array` | ✓ | ✓ |
| [`array_diff_ukey()`](./builtins/array/array_diff_ukey.md) | `(mixed $array, mixed $array2, mixed $key_compare_func): array` | `array` | ✓ | ✓ |
| [`array_fill()`](./builtins/array/array_fill.md) | `(int $start_index, int $count, mixed $value): array` | `array` | ✓ | ✓ |
| [`array_fill_keys()`](./builtins/array/array_fill_keys.md) | `(array $keys, mixed $value): array` | `array` | ✓ | ✓ |
| [`array_filter()`](./builtins/array/array_filter.md) | `(array $array, ?callable $callback = null, int $mode = 0): array` | `array` | ✓ | ✓ |
| [`array_find()`](./builtins/array/array_find.md) | `(mixed $array, mixed $callback): mixed` | `mixed` | ✓ | - |
| [`array_find_key()`](./builtins/array/array_find_key.md) | `(mixed $array, mixed $callback): mixed` | `mixed` | ✓ | ✓ |
| [`array_first()`](./builtins/array/array_first.md) | `(array $array): mixed` | `mixed` | ✓ | - |
| [`array_flip()`](./builtins/array/array_flip.md) | `(array $array): array` | `array` | ✓ | ✓ |
| [`array_intersect()`](./builtins/array/array_intersect.md) | `(array $array, ...$arrays): array` | `array` | ✓ | ✓ |
| [`array_intersect_assoc()`](./builtins/array/array_intersect_assoc.md) | `(array $array, ...$arrays): mixed` | `mixed` | ✓ | - |
| [`array_intersect_key()`](./builtins/array/array_intersect_key.md) | `(array $array, ...$arrays): array` | `array` | ✓ | ✓ |
| [`array_intersect_uassoc()`](./builtins/array/array_intersect_uassoc.md) | `(mixed $array, mixed $array2, mixed $key_compare_func): array` | `array` | ✓ | ✓ |
| [`array_intersect_ukey()`](./builtins/array/array_intersect_ukey.md) | `(mixed $array, mixed $array2, mixed $key_compare_func): array` | `array` | ✓ | ✓ |
| [`array_is_list()`](./builtins/array/array_is_list.md) | `(mixed $array): bool` | `bool` | ✓ | - |
| [`array_key_exists()`](./builtins/array/array_key_exists.md) | `(string $key, array $array): bool` | `bool` | ✓ | ✓ |
| [`array_key_first()`](./builtins/array/array_key_first.md) | `(array $array): mixed` | `mixed` | ✓ | - |
| [`array_key_last()`](./builtins/array/array_key_last.md) | `(array $array): mixed` | `mixed` | ✓ | - |
| [`array_keys()`](./builtins/array/array_keys.md) | `(array $array): array` | `array` | ✓ | ✓ |
| [`array_last()`](./builtins/array/array_last.md) | `(array $array): mixed` | `mixed` | ✓ | - |
| [`array_map()`](./builtins/array/array_map.md) | `(?callable $callback, array $array, ...$arrays): array` | `array` | ✓ | ✓ |
| [`array_merge()`](./builtins/array/array_merge.md) | `(...$arrays): array` | `array` | ✓ | ✓ |
| [`array_merge_recursive()`](./builtins/array/array_merge_recursive.md) | `(...$arrays): array` | `array` | ✓ | - |
| [`array_multisort()`](./builtins/array/array_multisort.md) | `(array &$array1, array &$array2): bool` | `bool` | ✓ | - |
| [`array_pad()`](./builtins/array/array_pad.md) | `(array $array, int $length, mixed $value): array` | `array` | ✓ | ✓ |
| [`array_pop()`](./builtins/array/array_pop.md) | `(array &$array): mixed` | `mixed` | ✓ | ✓ |
| [`array_product()`](./builtins/array/array_product.md) | `(array $array): int|float` | `int|float` | ✓ | ✓ |
| [`array_push()`](./builtins/array/array_push.md) | `(array &$array, ...$values): int` | `int` | ✓ | ✓ |
| [`array_rand()`](./builtins/array/array_rand.md) | `(array $array, int $num = 1): int|string|array` | `int|string|array` | ✓ | ✓ |
| [`array_reduce()`](./builtins/array/array_reduce.md) | `(array $array, callable $callback, mixed $initial = null): mixed` | `mixed` | ✓ | ✓ |
| [`array_replace()`](./builtins/array/array_replace.md) | `(array $array, array $replacements): mixed` | `mixed` | ✓ | - |
| [`array_replace_recursive()`](./builtins/array/array_replace_recursive.md) | `(array $array, array $replacements): mixed` | `mixed` | ✓ | - |
| [`array_reverse()`](./builtins/array/array_reverse.md) | `(array $array, bool $preserve_keys = false): array` | `array` | ✓ | ✓ |
| [`array_search()`](./builtins/array/array_search.md) | `(mixed $needle, array $haystack, bool $strict = false): mixed` | `mixed` | ✓ | ✓ |
| [`array_shift()`](./builtins/array/array_shift.md) | `(array &$array): mixed` | `mixed` | ✓ | ✓ |
| [`array_slice()`](./builtins/array/array_slice.md) | `(array $array, int $offset, int $length = null, bool $preserve_keys = false): array` | `array` | ✓ | ✓ |
| [`array_splice()`](./builtins/array/array_splice.md) | `(array &$array, int $offset, int $length = null, array $replacement = []): array` | `array` | ✓ | ✓ |
| [`array_sum()`](./builtins/array/array_sum.md) | `(array $array): int|float` | `int|float` | ✓ | ✓ |
| [`array_udiff()`](./builtins/array/array_udiff.md) | `(array $array1, array $array2, callable $callback): array` | `array` | ✓ | - |
| [`array_udiff_assoc()`](./builtins/array/array_udiff_assoc.md) | `(mixed $array, mixed $array2, mixed $value_compare_func): array` | `array` | ✓ | ✓ |
| [`array_udiff_uassoc()`](./builtins/array/array_udiff_uassoc.md) | `(mixed $array, mixed $array2, mixed $value_compare_func, mixed $key_compare_func): array` | `array` | ✓ | ✓ |
| [`array_uintersect()`](./builtins/array/array_uintersect.md) | `(array $array1, array $array2, callable $callback): array` | `array` | ✓ | - |
| [`array_uintersect_assoc()`](./builtins/array/array_uintersect_assoc.md) | `(mixed $array, mixed $array2, mixed $value_compare_func): array` | `array` | ✓ | ✓ |
| [`array_uintersect_uassoc()`](./builtins/array/array_uintersect_uassoc.md) | `(mixed $array, mixed $array2, mixed $value_compare_func, mixed $key_compare_func): array` | `array` | ✓ | ✓ |
| [`array_unique()`](./builtins/array/array_unique.md) | `(array $array): array` | `array` | ✓ | ✓ |
| [`array_unshift()`](./builtins/array/array_unshift.md) | `(array &$array, ...$values): int` | `int` | ✓ | ✓ |
| [`array_values()`](./builtins/array/array_values.md) | `(array $array): array` | `array` | ✓ | ✓ |
| [`array_walk()`](./builtins/array/array_walk.md) | `(array &$array, callable $callback): bool` | `bool` | ✓ | ✓ |
| [`array_walk_recursive()`](./builtins/array/array_walk_recursive.md) | `(array &$array, callable $callback): bool` | `bool` | ✓ | - |
| [`arsort()`](./builtins/array/arsort.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`asort()`](./builtins/array/asort.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`call_user_func()`](./builtins/array/call_user_func.md) | `(callable $callback, ...$args): mixed` | `mixed` | ✓ | ✓ |
| [`call_user_func_array()`](./builtins/array/call_user_func_array.md) | `(callable $callback, array $args): mixed` | `mixed` | ✓ | ✓ |
| [`count()`](./builtins/array/count.md) | `(array $value, int $mode = 0): int` | `int` | ✓ | ✓ |
| [`current()`](./builtins/array/current.md) | `(array $array): mixed` | `mixed` | ✓ | ✓ |
| [`end()`](./builtins/array/end.md) | `(array &$array): mixed` | `mixed` | ✓ | ✓ |
| [`in_array()`](./builtins/array/in_array.md) | `(mixed $needle, array $haystack, bool $strict = false): bool` | `bool` | ✓ | ✓ |
| [`key()`](./builtins/array/key.md) | `(array $array): mixed` | `mixed` | ✓ | ✓ |
| [`key_exists()`](./builtins/array/key_exists.md) | `(mixed $key, mixed $array): bool` | `bool` | ✓ | ✓ |
| [`krsort()`](./builtins/array/krsort.md) | `(array &$array, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`ksort()`](./builtins/array/ksort.md) | `(array &$array, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`natcasesort()`](./builtins/array/natcasesort.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`natsort()`](./builtins/array/natsort.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`next()`](./builtins/array/next.md) | `(array &$array): mixed` | `mixed` | ✓ | ✓ |
| [`pos()`](./builtins/array/pos.md) | `(mixed $array): mixed` | `mixed` | ✓ | ✓ |
| [`prev()`](./builtins/array/prev.md) | `(array &$array): mixed` | `mixed` | ✓ | ✓ |
| [`range()`](./builtins/array/range.md) | `(mixed $start, mixed $end, int $step = 1): array` | `array` | ✓ | ✓ |
| [`reset()`](./builtins/array/reset.md) | `(array &$array): mixed` | `mixed` | ✓ | ✓ |
| [`rsort()`](./builtins/array/rsort.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`shuffle()`](./builtins/array/shuffle.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`sizeof()`](./builtins/array/sizeof.md) | `(mixed $value, int $mode = 0): int` | `int` | ✓ | ✓ |
| [`sort()`](./builtins/array/sort.md) | `(array &$array): bool` | `bool` | ✓ | ✓ |
| [`uasort()`](./builtins/array/uasort.md) | `(array &$array, callable $callback): bool` | `bool` | ✓ | ✓ |
| [`uksort()`](./builtins/array/uksort.md) | `(array &$array, callable $callback): bool` | `bool` | ✓ | ✓ |
| [`usort()`](./builtins/array/usort.md) | `(array &$array, callable $callback): bool` | `bool` | ✓ | ✓ |
| [`buffer_free()`](./builtins/buffer/buffer_free.md) | `(buffer $buffer): void` | `void` | ✓ | ✓ |
| [`buffer_len()`](./builtins/buffer/buffer_len.md) | `(buffer $buffer): int` | `int` | ✓ | ✓ |
| [`buffer_ptr()`](./builtins/buffer/buffer_ptr.md) | `(buffer $buffer): pointer` | `pointer` | ✓ | ✓ |
| [`class_alias()`](./builtins/class/class_alias.md) | `(string $class, string $alias, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`class_attribute_args()`](./builtins/class/class_attribute_args.md) | `(string $class_name, string $attribute_name): array` | `array` | ✓ | ✓ |
| [`class_attribute_names()`](./builtins/class/class_attribute_names.md) | `(string $class_name): array` | `array` | ✓ | ✓ |
| [`class_exists()`](./builtins/class/class_exists.md) | `(string $class, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`class_get_attributes()`](./builtins/class/class_get_attributes.md) | `(string $class_name): array` | `array` | ✓ | ✓ |
| [`class_implements()`](./builtins/class/class_implements.md) | `(mixed $object_or_class, bool $autoload = true): mixed` | `mixed` | ✓ | ✓ |
| [`class_parents()`](./builtins/class/class_parents.md) | `(mixed $object_or_class, bool $autoload = true): mixed` | `mixed` | ✓ | ✓ |
| [`class_uses()`](./builtins/class/class_uses.md) | `(mixed $object_or_class, bool $autoload = true): mixed` | `mixed` | ✓ | ✓ |
| [`enum_exists()`](./builtins/class/enum_exists.md) | `(string $enum, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`function_exists()`](./builtins/class/function_exists.md) | `(string $function): bool` | `bool` | ✓ | ✓ |
| [`get_called_class()`](./builtins/class/get_called_class.md) | `(): string` | `string` | ✓ | ✓ |
| [`get_class()`](./builtins/class/get_class.md) | `(object $object = null): string` | `string` | ✓ | ✓ |
| [`get_class_methods()`](./builtins/class/get_class_methods.md) | `(mixed $object_or_class): array` | `array` | ✓ | ✓ |
| [`get_class_vars()`](./builtins/class/get_class_vars.md) | `(mixed $class): array` | `array` | ✓ | ✓ |
| [`get_declared_classes()`](./builtins/class/get_declared_classes.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_declared_interfaces()`](./builtins/class/get_declared_interfaces.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_declared_traits()`](./builtins/class/get_declared_traits.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_object_vars()`](./builtins/class/get_object_vars.md) | `(mixed $object): array` | `array` | ✓ | ✓ |
| [`get_parent_class()`](./builtins/class/get_parent_class.md) | `(mixed $object_or_class = null): string` | `string` | ✓ | ✓ |
| [`interface_exists()`](./builtins/class/interface_exists.md) | `(string $interface, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`is_a()`](./builtins/class/is_a.md) | `(object $object_or_class, string $class, bool $allow_string = false): bool` | `bool` | ✓ | ✓ |
| [`is_subclass_of()`](./builtins/class/is_subclass_of.md) | `(mixed $object_or_class, string $class, bool $allow_string = true): bool` | `bool` | ✓ | ✓ |
| [`method_exists()`](./builtins/class/method_exists.md) | `(mixed $object_or_class, string $method): bool` | `bool` | ✓ | ✓ |
| [`property_exists()`](./builtins/class/property_exists.md) | `(mixed $object_or_class, string $property): bool` | `bool` | ✓ | ✓ |
| [`trait_exists()`](./builtins/class/trait_exists.md) | `(string $trait, bool $autoload = true): bool` | `bool` | ✓ | ✓ |
| [`mysqli_affected_rows()`](./builtins/database/mysqli_affected_rows.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_autocommit()`](./builtins/database/mysqli_autocommit.md) | `(mixed $mysql, bool $enable): bool` | `bool` | ✓ | - |
| [`mysqli_begin_transaction()`](./builtins/database/mysqli_begin_transaction.md) | `(mixed $mysql, int $flags = 0, ?string $name = null): bool` | `bool` | ✓ | - |
| [`mysqli_change_user()`](./builtins/database/mysqli_change_user.md) | `(mixed $mysql, string $username, string $password, ?string $database): bool` | `bool` | ✓ | - |
| [`mysqli_character_set_name()`](./builtins/database/mysqli_character_set_name.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_close()`](./builtins/database/mysqli_close.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_commit()`](./builtins/database/mysqli_commit.md) | `(mixed $mysql, int $flags = 0, ?string $name = null): bool` | `bool` | ✓ | - |
| [`mysqli_connect()`](./builtins/database/mysqli_connect.md) | `(?string $hostname = null, ?string $username = null, ?string $password = null, ?string $database = null, ?int $port = null, ?string $socket = null): mixed` | `mixed` | ✓ | - |
| [`mysqli_connect_errno()`](./builtins/database/mysqli_connect_errno.md) | `(): int` | `int` | ✓ | - |
| [`mysqli_connect_error()`](./builtins/database/mysqli_connect_error.md) | `(): ?string` | `?string` | ✓ | - |
| [`mysqli_data_seek()`](./builtins/database/mysqli_data_seek.md) | `(mixed $result, int $offset): bool` | `bool` | ✓ | - |
| [`mysqli_debug()`](./builtins/database/mysqli_debug.md) | `(string $options): bool` | `bool` | ✓ | - |
| [`mysqli_dump_debug_info()`](./builtins/database/mysqli_dump_debug_info.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_errno()`](./builtins/database/mysqli_errno.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_error()`](./builtins/database/mysqli_error.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_error_list()`](./builtins/database/mysqli_error_list.md) | `(mixed $mysql): array` | `array` | ✓ | - |
| [`mysqli_escape_string()`](./builtins/database/mysqli_escape_string.md) | `(mixed $mysql, string $string): string` | `string` | ✓ | - |
| [`mysqli_execute()`](./builtins/database/mysqli_execute.md) | `(mixed $statement, ?array $params = null): bool` | `bool` | ✓ | - |
| [`mysqli_execute_query()`](./builtins/database/mysqli_execute_query.md) | `(mixed $mysql, string $query, ?array $params = null): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_all()`](./builtins/database/mysqli_fetch_all.md) | `(mixed $result, int $mode = 2): array` | `array` | ✓ | - |
| [`mysqli_fetch_array()`](./builtins/database/mysqli_fetch_array.md) | `(mixed $result, int $mode = 3): ?array` | `?array` | ✓ | - |
| [`mysqli_fetch_assoc()`](./builtins/database/mysqli_fetch_assoc.md) | `(mixed $result): ?array` | `?array` | ✓ | - |
| [`mysqli_fetch_column()`](./builtins/database/mysqli_fetch_column.md) | `(mixed $result, int $column = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_field()`](./builtins/database/mysqli_fetch_field.md) | `(mixed $result): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_field_direct()`](./builtins/database/mysqli_fetch_field_direct.md) | `(mixed $result, int $index): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_fields()`](./builtins/database/mysqli_fetch_fields.md) | `(mixed $result): array` | `array` | ✓ | - |
| [`mysqli_fetch_lengths()`](./builtins/database/mysqli_fetch_lengths.md) | `(mixed $result): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_object()`](./builtins/database/mysqli_fetch_object.md) | `(mixed $result, string $class = 'stdClass', array $constructor_args = []): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_row()`](./builtins/database/mysqli_fetch_row.md) | `(mixed $result): ?array` | `?array` | ✓ | - |
| [`mysqli_field_count()`](./builtins/database/mysqli_field_count.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_field_seek()`](./builtins/database/mysqli_field_seek.md) | `(mixed $result, int $index): bool` | `bool` | ✓ | - |
| [`mysqli_field_tell()`](./builtins/database/mysqli_field_tell.md) | `(mixed $result): int` | `int` | ✓ | - |
| [`mysqli_free_result()`](./builtins/database/mysqli_free_result.md) | `(mixed $result): void` | `void` | ✓ | - |
| [`mysqli_get_charset()`](./builtins/database/mysqli_get_charset.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_get_client_info()`](./builtins/database/mysqli_get_client_info.md) | `(mixed $mysql = null): string` | `string` | ✓ | - |
| [`mysqli_get_client_stats()`](./builtins/database/mysqli_get_client_stats.md) | `(): array` | `array` | ✓ | - |
| [`mysqli_get_client_version()`](./builtins/database/mysqli_get_client_version.md) | `(): int` | `int` | ✓ | - |
| [`mysqli_get_connection_stats()`](./builtins/database/mysqli_get_connection_stats.md) | `(mixed $mysql): array` | `array` | ✓ | - |
| [`mysqli_get_host_info()`](./builtins/database/mysqli_get_host_info.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_get_links_stats()`](./builtins/database/mysqli_get_links_stats.md) | `(): array` | `array` | ✓ | - |
| [`mysqli_get_proto_info()`](./builtins/database/mysqli_get_proto_info.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_get_server_info()`](./builtins/database/mysqli_get_server_info.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_get_server_version()`](./builtins/database/mysqli_get_server_version.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_get_warnings()`](./builtins/database/mysqli_get_warnings.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_info()`](./builtins/database/mysqli_info.md) | `(mixed $mysql): ?string` | `?string` | ✓ | - |
| [`mysqli_init()`](./builtins/database/mysqli_init.md) | `(): mixed` | `mixed` | ✓ | - |
| [`mysqli_insert_id()`](./builtins/database/mysqli_insert_id.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_kill()`](./builtins/database/mysqli_kill.md) | `(mixed $mysql, int $process_id): bool` | `bool` | ✓ | - |
| [`mysqli_more_results()`](./builtins/database/mysqli_more_results.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_multi_query()`](./builtins/database/mysqli_multi_query.md) | `(mixed $mysql, string $query): bool` | `bool` | ✓ | - |
| [`mysqli_next_result()`](./builtins/database/mysqli_next_result.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_num_fields()`](./builtins/database/mysqli_num_fields.md) | `(mixed $result): int` | `int` | ✓ | - |
| [`mysqli_num_rows()`](./builtins/database/mysqli_num_rows.md) | `(mixed $result): mixed` | `mixed` | ✓ | - |
| [`mysqli_options()`](./builtins/database/mysqli_options.md) | `(mixed $mysql, int $option, mixed $value): bool` | `bool` | ✓ | - |
| [`mysqli_ping()`](./builtins/database/mysqli_ping.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_poll()`](./builtins/database/mysqli_poll.md) | `(?array &$read, ?array &$error, array &$reject, int $seconds, int $microseconds = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_prepare()`](./builtins/database/mysqli_prepare.md) | `(mixed $mysql, string $query): mixed` | `mixed` | ✓ | - |
| [`mysqli_query()`](./builtins/database/mysqli_query.md) | `(mixed $mysql, string $query, int $result_mode = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_quote_string()`](./builtins/database/mysqli_quote_string.md) | `(mixed $mysql, string $string): string` | `string` | ✓ | - |
| [`mysqli_real_connect()`](./builtins/database/mysqli_real_connect.md) | `(mixed $mysql, ?string $hostname = null, ?string $username = null, ?string $password = null, ?string $database = null, ?int $port = null, ?string $socket = null, int $flags = 0): bool` | `bool` | ✓ | - |
| [`mysqli_real_escape_string()`](./builtins/database/mysqli_real_escape_string.md) | `(mixed $mysql, string $string): string` | `string` | ✓ | - |
| [`mysqli_real_query()`](./builtins/database/mysqli_real_query.md) | `(mixed $mysql, string $query): bool` | `bool` | ✓ | - |
| [`mysqli_reap_async_query()`](./builtins/database/mysqli_reap_async_query.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_refresh()`](./builtins/database/mysqli_refresh.md) | `(mixed $mysql, int $flags): bool` | `bool` | ✓ | - |
| [`mysqli_release_savepoint()`](./builtins/database/mysqli_release_savepoint.md) | `(mixed $mysql, string $name): bool` | `bool` | ✓ | - |
| [`mysqli_report()`](./builtins/database/mysqli_report.md) | `(int $flags): bool` | `bool` | ✓ | - |
| [`mysqli_rollback()`](./builtins/database/mysqli_rollback.md) | `(mixed $mysql, int $flags = 0, ?string $name = null): bool` | `bool` | ✓ | - |
| [`mysqli_savepoint()`](./builtins/database/mysqli_savepoint.md) | `(mixed $mysql, string $name): bool` | `bool` | ✓ | - |
| [`mysqli_select_db()`](./builtins/database/mysqli_select_db.md) | `(mixed $mysql, string $database): bool` | `bool` | ✓ | - |
| [`mysqli_set_charset()`](./builtins/database/mysqli_set_charset.md) | `(mixed $mysql, string $charset): bool` | `bool` | ✓ | - |
| [`mysqli_set_opt()`](./builtins/database/mysqli_set_opt.md) | `(mixed $mysql, int $option, mixed $value): bool` | `bool` | ✓ | - |
| [`mysqli_sqlstate()`](./builtins/database/mysqli_sqlstate.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_ssl_set()`](./builtins/database/mysqli_ssl_set.md) | `(mixed $mysql, ?string $key, ?string $certificate, ?string $ca_certificate, ?string $ca_path, ?string $cipher_algos): bool` | `bool` | ✓ | - |
| [`mysqli_stat()`](./builtins/database/mysqli_stat.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_affected_rows()`](./builtins/database/mysqli_stmt_affected_rows.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_attr_get()`](./builtins/database/mysqli_stmt_attr_get.md) | `(mixed $statement, int $attribute): int` | `int` | ✓ | - |
| [`mysqli_stmt_attr_set()`](./builtins/database/mysqli_stmt_attr_set.md) | `(mixed $statement, int $attribute, int $value): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_bind_param()`](./builtins/database/mysqli_stmt_bind_param.md) | `(mixed $statement, string $types, ...$vars): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_bind_result()`](./builtins/database/mysqli_stmt_bind_result.md) | `(mixed $statement, ...$vars): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_close()`](./builtins/database/mysqli_stmt_close.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_data_seek()`](./builtins/database/mysqli_stmt_data_seek.md) | `(mixed $statement, int $offset): void` | `void` | ✓ | - |
| [`mysqli_stmt_errno()`](./builtins/database/mysqli_stmt_errno.md) | `(mixed $statement): int` | `int` | ✓ | - |
| [`mysqli_stmt_error()`](./builtins/database/mysqli_stmt_error.md) | `(mixed $statement): string` | `string` | ✓ | - |
| [`mysqli_stmt_error_list()`](./builtins/database/mysqli_stmt_error_list.md) | `(mixed $statement): array` | `array` | ✓ | - |
| [`mysqli_stmt_execute()`](./builtins/database/mysqli_stmt_execute.md) | `(mixed $statement, ?array $params = null): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_fetch()`](./builtins/database/mysqli_stmt_fetch.md) | `(mixed $statement): ?bool` | `?bool` | ✓ | - |
| [`mysqli_stmt_field_count()`](./builtins/database/mysqli_stmt_field_count.md) | `(mixed $statement): int` | `int` | ✓ | - |
| [`mysqli_stmt_free_result()`](./builtins/database/mysqli_stmt_free_result.md) | `(mixed $statement): void` | `void` | ✓ | - |
| [`mysqli_stmt_get_result()`](./builtins/database/mysqli_stmt_get_result.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_get_warnings()`](./builtins/database/mysqli_stmt_get_warnings.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_init()`](./builtins/database/mysqli_stmt_init.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_insert_id()`](./builtins/database/mysqli_stmt_insert_id.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_more_results()`](./builtins/database/mysqli_stmt_more_results.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_next_result()`](./builtins/database/mysqli_stmt_next_result.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_num_rows()`](./builtins/database/mysqli_stmt_num_rows.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_param_count()`](./builtins/database/mysqli_stmt_param_count.md) | `(mixed $statement): int` | `int` | ✓ | - |
| [`mysqli_stmt_prepare()`](./builtins/database/mysqli_stmt_prepare.md) | `(mixed $statement, string $query): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_reset()`](./builtins/database/mysqli_stmt_reset.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_result_metadata()`](./builtins/database/mysqli_stmt_result_metadata.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_send_long_data()`](./builtins/database/mysqli_stmt_send_long_data.md) | `(mixed $statement, int $param_num, string $data): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_sqlstate()`](./builtins/database/mysqli_stmt_sqlstate.md) | `(mixed $statement): string` | `string` | ✓ | - |
| [`mysqli_stmt_store_result()`](./builtins/database/mysqli_stmt_store_result.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_store_result()`](./builtins/database/mysqli_store_result.md) | `(mixed $mysql, int $mode = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_thread_id()`](./builtins/database/mysqli_thread_id.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_thread_safe()`](./builtins/database/mysqli_thread_safe.md) | `(): bool` | `bool` | ✓ | - |
| [`mysqli_use_result()`](./builtins/database/mysqli_use_result.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_warning_count()`](./builtins/database/mysqli_warning_count.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`pdo_drivers()`](./builtins/database/pdo_drivers.md) | `(): array` | `array` | ✓ | - |
| [`pg_affected_rows()`](./builtins/database/pg_affected_rows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_cancel_query()`](./builtins/database/pg_cancel_query.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_change_password()`](./builtins/database/pg_change_password.md) | `(PgSql\Connection $connection, string $user, string $password): bool` | `bool` | ✓ | ✓ |
| [`pg_client_encoding()`](./builtins/database/pg_client_encoding.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_clientencoding()`](./builtins/database/pg_clientencoding.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_close()`](./builtins/database/pg_close.md) | `(?PgSql\Connection $connection = null): true` | `true` | ✓ | ✓ |
| [`pg_close_stmt()`](./builtins/database/pg_close_stmt.md) | `(Pgsql\Connection $connection, string $statement_name): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_cmdtuples()`](./builtins/database/pg_cmdtuples.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_connect()`](./builtins/database/pg_connect.md) | `(string $connection_string, int $flags = 0): PgSql\Connection|false` | `PgSql\Connection|false` | ✓ | ✓ |
| [`pg_connect_poll()`](./builtins/database/pg_connect_poll.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_connection_busy()`](./builtins/database/pg_connection_busy.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_connection_reset()`](./builtins/database/pg_connection_reset.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_connection_status()`](./builtins/database/pg_connection_status.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_consume_input()`](./builtins/database/pg_consume_input.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_convert()`](./builtins/database/pg_convert.md) | `(PgSql\Connection $connection, string $table_name, array $values, int $flags = 0): array|false` | `array|false` | ✓ | ✓ |
| [`pg_copy_from()`](./builtins/database/pg_copy_from.md) | `(PgSql\Connection $connection, string $table_name, Traversable|array $rows, string $separator = "\t", string $null_as = '\\\\N'): bool` | `bool` | ✓ | ✓ |
| [`pg_copy_to()`](./builtins/database/pg_copy_to.md) | `(PgSql\Connection $connection, string $table_name, string $separator = "\t", string $null_as = '\\\\N'): array|false` | `array|false` | ✓ | ✓ |
| [`pg_dbname()`](./builtins/database/pg_dbname.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_delete()`](./builtins/database/pg_delete.md) | `(PgSql\Connection $connection, string $table_name, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool` | `string|bool` | ✓ | ✓ |
| [`pg_end_copy()`](./builtins/database/pg_end_copy.md) | `(?PgSql\Connection $connection = null): bool` | `bool` | ✓ | ✓ |
| [`pg_errormessage()`](./builtins/database/pg_errormessage.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_escape_bytea()`](./builtins/database/pg_escape_bytea.md) | `($connection, string $string = UNKNOWN): string` | `string` | ✓ | ✓ |
| [`pg_escape_identifier()`](./builtins/database/pg_escape_identifier.md) | `($connection, string $string = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_escape_literal()`](./builtins/database/pg_escape_literal.md) | `($connection, string $string = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_escape_string()`](./builtins/database/pg_escape_string.md) | `($connection, string $string = UNKNOWN): string` | `string` | ✓ | ✓ |
| [`pg_exec()`](./builtins/database/pg_exec.md) | `($connection, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_execute()`](./builtins/database/pg_execute.md) | `($connection, $statement_name, array $params = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_fetch_all()`](./builtins/database/pg_fetch_all.md) | `(PgSql\Result $result, int $mode = PGSQL_ASSOC): array` | `array` | ✓ | ✓ |
| [`pg_fetch_all_columns()`](./builtins/database/pg_fetch_all_columns.md) | `(PgSql\Result $result, int $field = 0): array` | `array` | ✓ | ✓ |
| [`pg_fetch_array()`](./builtins/database/pg_fetch_array.md) | `(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_BOTH): array|false` | `array|false` | ✓ | ✓ |
| [`pg_fetch_assoc()`](./builtins/database/pg_fetch_assoc.md) | `(PgSql\Result $result, ?int $row = null): array|false` | `array|false` | ✓ | ✓ |
| [`pg_fetch_object()`](./builtins/database/pg_fetch_object.md) | `(PgSql\Result $result, ?int $row = null, string $class = 'stdClass', array $constructor_args = []): object|false` | `object|false` | ✓ | ✓ |
| [`pg_fetch_result()`](./builtins/database/pg_fetch_result.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_fetch_row()`](./builtins/database/pg_fetch_row.md) | `(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_NUM): array|false` | `array|false` | ✓ | ✓ |
| [`pg_field_is_null()`](./builtins/database/pg_field_is_null.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_field_name()`](./builtins/database/pg_field_name.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_field_num()`](./builtins/database/pg_field_num.md) | `(PgSql\Result $result, string $field): int` | `int` | ✓ | ✓ |
| [`pg_field_prtlen()`](./builtins/database/pg_field_prtlen.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_field_size()`](./builtins/database/pg_field_size.md) | `(PgSql\Result $result, int $field): int` | `int` | ✓ | ✓ |
| [`pg_field_table()`](./builtins/database/pg_field_table.md) | `(PgSql\Result $result, int $field, bool $oid_only = false): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_field_type()`](./builtins/database/pg_field_type.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_field_type_oid()`](./builtins/database/pg_field_type_oid.md) | `(PgSql\Result $result, int $field): string|int` | `string|int` | ✓ | ✓ |
| [`pg_fieldisnull()`](./builtins/database/pg_fieldisnull.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_fieldname()`](./builtins/database/pg_fieldname.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_fieldnum()`](./builtins/database/pg_fieldnum.md) | `(PgSql\Result $result, string $field): int` | `int` | ✓ | ✓ |
| [`pg_fieldprtlen()`](./builtins/database/pg_fieldprtlen.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_fieldsize()`](./builtins/database/pg_fieldsize.md) | `(PgSql\Result $result, int $field): int` | `int` | ✓ | ✓ |
| [`pg_fieldtype()`](./builtins/database/pg_fieldtype.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_flush()`](./builtins/database/pg_flush.md) | `(PgSql\Connection $connection): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_free_result()`](./builtins/database/pg_free_result.md) | `(PgSql\Result $result): bool` | `bool` | ✓ | ✓ |
| [`pg_freeresult()`](./builtins/database/pg_freeresult.md) | `(PgSql\Result $result): bool` | `bool` | ✓ | ✓ |
| [`pg_get_notify()`](./builtins/database/pg_get_notify.md) | `(PgSql\Connection $connection, int $mode = PGSQL_ASSOC): array|false` | `array|false` | ✓ | ✓ |
| [`pg_get_pid()`](./builtins/database/pg_get_pid.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_get_result()`](./builtins/database/pg_get_result.md) | `(PgSql\Connection $connection): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_getlastoid()`](./builtins/database/pg_getlastoid.md) | `(PgSql\Result $result): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_host()`](./builtins/database/pg_host.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_insert()`](./builtins/database/pg_insert.md) | `(PgSql\Connection $connection, string $table_name, array $values, int $flags = PGSQL_DML_EXEC): PgSql\Result|string|bool` | `PgSql\Result|string|bool` | ✓ | ✓ |
| [`pg_jit()`](./builtins/database/pg_jit.md) | `(?PgSql\Connection $connection = null): array` | `array` | ✓ | ✓ |
| [`pg_last_error()`](./builtins/database/pg_last_error.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_last_notice()`](./builtins/database/pg_last_notice.md) | `(PgSql\Connection $connection, int $mode = PGSQL_NOTICE_LAST): array|string|bool` | `array|string|bool` | ✓ | ✓ |
| [`pg_last_oid()`](./builtins/database/pg_last_oid.md) | `(PgSql\Result $result): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_close()`](./builtins/database/pg_lo_close.md) | `(PgSql\Lob $lob): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_create()`](./builtins/database/pg_lo_create.md) | `($connection = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_export()`](./builtins/database/pg_lo_export.md) | `($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_import()`](./builtins/database/pg_lo_import.md) | `($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_open()`](./builtins/database/pg_lo_open.md) | `($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false` | `PgSql\Lob|false` | ✓ | ✓ |
| [`pg_lo_read()`](./builtins/database/pg_lo_read.md) | `(PgSql\Lob $lob, int $length = 8192): string|false` | `string|false` | ✓ | ✓ |
| [`pg_lo_read_all()`](./builtins/database/pg_lo_read_all.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lo_seek()`](./builtins/database/pg_lo_seek.md) | `(PgSql\Lob $lob, int $offset, int $whence = SEEK_CUR): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_tell()`](./builtins/database/pg_lo_tell.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lo_truncate()`](./builtins/database/pg_lo_truncate.md) | `(PgSql\Lob $lob, int $size): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_unlink()`](./builtins/database/pg_lo_unlink.md) | `($connection, $oid = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_write()`](./builtins/database/pg_lo_write.md) | `(PgSql\Lob $lob, string $data, ?int $length = null): int|false` | `int|false` | ✓ | ✓ |
| [`pg_loclose()`](./builtins/database/pg_loclose.md) | `(PgSql\Lob $lob): bool` | `bool` | ✓ | ✓ |
| [`pg_locreate()`](./builtins/database/pg_locreate.md) | `($connection = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_loexport()`](./builtins/database/pg_loexport.md) | `($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_loimport()`](./builtins/database/pg_loimport.md) | `($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_loopen()`](./builtins/database/pg_loopen.md) | `($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false` | `PgSql\Lob|false` | ✓ | ✓ |
| [`pg_loread()`](./builtins/database/pg_loread.md) | `(PgSql\Lob $lob, int $length = 8192): string|false` | `string|false` | ✓ | ✓ |
| [`pg_loreadall()`](./builtins/database/pg_loreadall.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lounlink()`](./builtins/database/pg_lounlink.md) | `($connection, $oid = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lowrite()`](./builtins/database/pg_lowrite.md) | `(PgSql\Lob $lob, string $data, ?int $length = null): int|false` | `int|false` | ✓ | ✓ |
| [`pg_meta_data()`](./builtins/database/pg_meta_data.md) | `(PgSql\Connection $connection, string $table_name, bool $extended = false): array|false` | `array|false` | ✓ | ✓ |
| [`pg_num_fields()`](./builtins/database/pg_num_fields.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_num_rows()`](./builtins/database/pg_num_rows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_numfields()`](./builtins/database/pg_numfields.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_numrows()`](./builtins/database/pg_numrows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_options()`](./builtins/database/pg_options.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_parameter_status()`](./builtins/database/pg_parameter_status.md) | `($connection, string $name = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_pconnect()`](./builtins/database/pg_pconnect.md) | `(string $connection_string, int $flags = 0): PgSql\Connection|false` | `PgSql\Connection|false` | ✓ | ✓ |
| [`pg_ping()`](./builtins/database/pg_ping.md) | `(?PgSql\Connection $connection = null): bool` | `bool` | ✓ | ✓ |
| [`pg_port()`](./builtins/database/pg_port.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_prepare()`](./builtins/database/pg_prepare.md) | `($connection, string $statement_name, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_put_copy_data()`](./builtins/database/pg_put_copy_data.md) | `(PgSql\Connection $connection, string $cmd): int` | `int` | ✓ | ✓ |
| [`pg_put_copy_end()`](./builtins/database/pg_put_copy_end.md) | `(PgSql\Connection $connection, ?string $error = null): int` | `int` | ✓ | ✓ |
| [`pg_put_line()`](./builtins/database/pg_put_line.md) | `($connection, string $query = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_query()`](./builtins/database/pg_query.md) | `($connection, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_query_params()`](./builtins/database/pg_query_params.md) | `($connection, $query, array $params = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_result()`](./builtins/database/pg_result.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_result_error()`](./builtins/database/pg_result_error.md) | `(PgSql\Result $result): string|false` | `string|false` | ✓ | ✓ |
| [`pg_result_error_field()`](./builtins/database/pg_result_error_field.md) | `(PgSql\Result $result, int $field_code): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_result_memory_size()`](./builtins/database/pg_result_memory_size.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_result_seek()`](./builtins/database/pg_result_seek.md) | `(PgSql\Result $result, int $row): bool` | `bool` | ✓ | ✓ |
| [`pg_result_status()`](./builtins/database/pg_result_status.md) | `(PgSql\Result $result, int $mode = PGSQL_STATUS_LONG): string|int` | `string|int` | ✓ | ✓ |
| [`pg_select()`](./builtins/database/pg_select.md) | `(PgSql\Connection $connection, string $table_name, array $conditions = [], int $flags = PGSQL_DML_EXEC, int $mode = PGSQL_ASSOC): array|string|false` | `array|string|false` | ✓ | ✓ |
| [`pg_send_execute()`](./builtins/database/pg_send_execute.md) | `(PgSql\Connection $connection, string $statement_name, array $params): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_prepare()`](./builtins/database/pg_send_prepare.md) | `(PgSql\Connection $connection, string $statement_name, string $query): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_query()`](./builtins/database/pg_send_query.md) | `(PgSql\Connection $connection, string $query): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_query_params()`](./builtins/database/pg_send_query_params.md) | `(PgSql\Connection $connection, string $query, array $params): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_set_chunked_rows_size()`](./builtins/database/pg_set_chunked_rows_size.md) | `(PgSql\Connection $connection, int $size): bool` | `bool` | ✓ | ✓ |
| [`pg_set_client_encoding()`](./builtins/database/pg_set_client_encoding.md) | `($connection, string $encoding = UNKNOWN): int` | `int` | ✓ | ✓ |
| [`pg_set_error_context_visibility()`](./builtins/database/pg_set_error_context_visibility.md) | `(PgSql\Connection $connection, int $visibility): int` | `int` | ✓ | ✓ |
| [`pg_set_error_verbosity()`](./builtins/database/pg_set_error_verbosity.md) | `($connection, int $verbosity = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_setclientencoding()`](./builtins/database/pg_setclientencoding.md) | `($connection, string $encoding = UNKNOWN): int` | `int` | ✓ | ✓ |
| [`pg_socket()`](./builtins/database/pg_socket.md) | `(PgSql\Connection $connection)` | undeclared | ✓ | ✓ |
| [`pg_socket_poll()`](./builtins/database/pg_socket_poll.md) | `($socket, int $read, int $write, int $timeout = -1): int` | `int` | ✓ | ✓ |
| [`pg_trace()`](./builtins/database/pg_trace.md) | `(string $filename, string $mode = 'w', ?PgSql\Connection $connection = null, int $trace_mode = 0): bool` | `bool` | ✓ | ✓ |
| [`pg_transaction_status()`](./builtins/database/pg_transaction_status.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_tty()`](./builtins/database/pg_tty.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_unescape_bytea()`](./builtins/database/pg_unescape_bytea.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`pg_untrace()`](./builtins/database/pg_untrace.md) | `(?PgSql\Connection $connection = null): true` | `true` | ✓ | ✓ |
| [`pg_update()`](./builtins/database/pg_update.md) | `(PgSql\Connection $connection, string $table_name, array $values, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool` | `string|bool` | ✓ | ✓ |
| [`pg_version()`](./builtins/database/pg_version.md) | `(?PgSql\Connection $connection = null): array` | `array` | ✓ | ✓ |
| [`cal_days_in_month()`](./builtins/date/cal_days_in_month.md) | `(int $calendar, int $month, int $year): int` | `int` | ✓ | ✓ |
| [`cal_from_jd()`](./builtins/date/cal_from_jd.md) | `(int $julian_day, int $calendar): array` | `array` | ✓ | ✓ |
| [`cal_info()`](./builtins/date/cal_info.md) | `(int $calendar = -1): array` | `array` | ✓ | ✓ |
| [`cal_to_jd()`](./builtins/date/cal_to_jd.md) | `(int $calendar, int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`checkdate()`](./builtins/date/checkdate.md) | `(int $month, int $day, int $year): bool` | `bool` | ✓ | ✓ |
| [`date()`](./builtins/date/date.md) | `(string $format, ?int $timestamp = null): string` | `string` | ✓ | ✓ |
| [`date_add()`](./builtins/date/date_add.md) | `(mixed $object, mixed $interval): mixed` | `mixed` | ✓ | ✓ |
| [`date_create()`](./builtins/date/date_create.md) | `(string $datetime = 'now', mixed $timezone = null): mixed` | `mixed` | ✓ | ✓ |
| [`date_create_from_format()`](./builtins/date/date_create_from_format.md) | `(string $format, string $datetime, mixed $timezone = null): mixed` | `mixed` | ✓ | ✓ |
| [`date_create_immutable()`](./builtins/date/date_create_immutable.md) | `(string $datetime = 'now', mixed $timezone = null): mixed` | `mixed` | ✓ | ✓ |
| [`date_create_immutable_from_format()`](./builtins/date/date_create_immutable_from_format.md) | `(string $format, string $datetime, mixed $timezone = null): mixed` | `mixed` | ✓ | ✓ |
| [`date_date_set()`](./builtins/date/date_date_set.md) | `(mixed $object, int $year, int $month, int $day): mixed` | `mixed` | ✓ | ✓ |
| [`date_default_timezone_get()`](./builtins/date/date_default_timezone_get.md) | `(): string` | `string` | ✓ | ✓ |
| [`date_default_timezone_set()`](./builtins/date/date_default_timezone_set.md) | `(string $timezoneId): bool` | `bool` | ✓ | ✓ |
| [`date_diff()`](./builtins/date/date_diff.md) | `(mixed $baseObject, mixed $targetObject, bool $absolute = false): mixed` | `mixed` | ✓ | ✓ |
| [`date_format()`](./builtins/date/date_format.md) | `(mixed $object, string $format): string` | `string` | ✓ | ✓ |
| [`date_get_last_errors()`](./builtins/date/date_get_last_errors.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`date_interval_create_from_date_string()`](./builtins/date/date_interval_create_from_date_string.md) | `(string $datetime): mixed` | `mixed` | ✓ | ✓ |
| [`date_interval_format()`](./builtins/date/date_interval_format.md) | `(mixed $object, string $format): string` | `string` | ✓ | ✓ |
| [`date_isodate_set()`](./builtins/date/date_isodate_set.md) | `(mixed $object, int $year, int $week, int $dayOfWeek = 1): mixed` | `mixed` | ✓ | ✓ |
| [`date_modify()`](./builtins/date/date_modify.md) | `(mixed $object, string $modifier): mixed` | `mixed` | ✓ | ✓ |
| [`date_offset_get()`](./builtins/date/date_offset_get.md) | `(mixed $object): int` | `int` | ✓ | ✓ |
| [`date_parse()`](./builtins/date/date_parse.md) | `(string $datetime): array` | `array` | ✓ | ✓ |
| [`date_parse_from_format()`](./builtins/date/date_parse_from_format.md) | `(string $format, string $datetime): array` | `array` | ✓ | ✓ |
| [`date_sub()`](./builtins/date/date_sub.md) | `(mixed $object, mixed $interval): mixed` | `mixed` | ✓ | ✓ |
| [`date_sun_info()`](./builtins/date/date_sun_info.md) | `(int $timestamp, float $latitude, float $longitude): array` | `array` | ✓ | ✓ |
| [`date_sunrise()`](./builtins/date/date_sunrise.md) | `(int $timestamp, int $returnFormat = SUNFUNCS_RET_STRING, ?float $latitude = null, ?float $longitude = null, ?float $zenith = null, ?float $utcOffset = null): mixed` | `mixed` | ✓ | ✓ |
| [`date_sunset()`](./builtins/date/date_sunset.md) | `(int $timestamp, int $returnFormat = SUNFUNCS_RET_STRING, ?float $latitude = null, ?float $longitude = null, ?float $zenith = null, ?float $utcOffset = null): mixed` | `mixed` | ✓ | ✓ |
| [`date_time_set()`](./builtins/date/date_time_set.md) | `(mixed $object, int $hour, int $minute, int $second = 0, int $microsecond = 0): mixed` | `mixed` | ✓ | ✓ |
| [`date_timestamp_get()`](./builtins/date/date_timestamp_get.md) | `(mixed $object): int` | `int` | ✓ | ✓ |
| [`date_timestamp_set()`](./builtins/date/date_timestamp_set.md) | `(mixed $object, int $timestamp): mixed` | `mixed` | ✓ | ✓ |
| [`date_timezone_get()`](./builtins/date/date_timezone_get.md) | `(mixed $object): mixed` | `mixed` | ✓ | ✓ |
| [`date_timezone_set()`](./builtins/date/date_timezone_set.md) | `(mixed $object, mixed $timezone): mixed` | `mixed` | ✓ | ✓ |
| [`easter_date()`](./builtins/date/easter_date.md) | `(?int $year = null, int $mode = CAL_EASTER_DEFAULT): int` | `int` | ✓ | ✓ |
| [`easter_days()`](./builtins/date/easter_days.md) | `(?int $year = null, int $mode = CAL_EASTER_DEFAULT): int` | `int` | ✓ | ✓ |
| [`frenchtojd()`](./builtins/date/frenchtojd.md) | `(int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`getdate()`](./builtins/date/getdate.md) | `(?int $timestamp = null): array` | `array` | ✓ | ✓ |
| [`gettimeofday()`](./builtins/date/gettimeofday.md) | `(bool $as_float = false): mixed` | `mixed` | ✓ | ✓ |
| [`gmdate()`](./builtins/date/gmdate.md) | `(string $format, ?int $timestamp = null): string` | `string` | ✓ | ✓ |
| [`gmmktime()`](./builtins/date/gmmktime.md) | `(int $hour, int $minute, int $second, int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`gmstrftime()`](./builtins/date/gmstrftime.md) | `(string $format, ?int $timestamp = null): mixed` | `mixed` | ✓ | ✓ |
| [`gregoriantojd()`](./builtins/date/gregoriantojd.md) | `(int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`hrtime()`](./builtins/date/hrtime.md) | `(bool $as_number = false): mixed` | `mixed` | ✓ | ✓ |
| [`idate()`](./builtins/date/idate.md) | `(string $format, ?int $timestamp = null): mixed` | `mixed` | ✓ | ✓ |
| [`jddayofweek()`](./builtins/date/jddayofweek.md) | `(int $julian_day, int $mode = CAL_DOW_DAYNO): mixed` | `mixed` | ✓ | ✓ |
| [`jdmonthname()`](./builtins/date/jdmonthname.md) | `(int $julian_day, int $mode): string` | `string` | ✓ | ✓ |
| [`jdtofrench()`](./builtins/date/jdtofrench.md) | `(int $julian_day): string` | `string` | ✓ | ✓ |
| [`jdtogregorian()`](./builtins/date/jdtogregorian.md) | `(int $julian_day): string` | `string` | ✓ | ✓ |
| [`jdtojewish()`](./builtins/date/jdtojewish.md) | `(int $julian_day, bool $hebrew = false, int $flags = 0): string` | `string` | ✓ | ✓ |
| [`jdtojulian()`](./builtins/date/jdtojulian.md) | `(int $julian_day): string` | `string` | ✓ | ✓ |
| [`jdtounix()`](./builtins/date/jdtounix.md) | `(int $julian_day): int` | `int` | ✓ | ✓ |
| [`jewishtojd()`](./builtins/date/jewishtojd.md) | `(int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`juliantojd()`](./builtins/date/juliantojd.md) | `(int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`localtime()`](./builtins/date/localtime.md) | `(int $timestamp = -1, bool $associative = false): array` | `array` | ✓ | ✓ |
| [`microtime()`](./builtins/date/microtime.md) | `(bool $as_float = false): mixed` | `mixed` | ✓ | ✓ |
| [`mktime()`](./builtins/date/mktime.md) | `(int $hour, int $minute, int $second, int $month, int $day, int $year): int` | `int` | ✓ | ✓ |
| [`strftime()`](./builtins/date/strftime.md) | `(string $format, ?int $timestamp = null): mixed` | `mixed` | ✓ | ✓ |
| [`strptime()`](./builtins/date/strptime.md) | `(string $timestamp, string $format): mixed` | `mixed` | ✓ | ✓ |
| [`strtotime()`](./builtins/date/strtotime.md) | `(string $datetime, ?int $baseTimestamp = null): mixed` | `mixed` | ✓ | ✓ |
| [`time()`](./builtins/date/time.md) | `(): int` | `int` | ✓ | ✓ |
| [`timezone_abbreviations_list()`](./builtins/date/timezone_abbreviations_list.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`timezone_identifiers_list()`](./builtins/date/timezone_identifiers_list.md) | `(int $timezoneGroup = DateTimeZone::ALL, ?string $countryCode = null): array` | `array` | ✓ | ✓ |
| [`timezone_location_get()`](./builtins/date/timezone_location_get.md) | `(mixed $object): mixed` | `mixed` | ✓ | ✓ |
| [`timezone_name_from_abbr()`](./builtins/date/timezone_name_from_abbr.md) | `(string $abbr, int $utcOffset = -1, int $isDST = -1): mixed` | `mixed` | ✓ | ✓ |
| [`timezone_name_get()`](./builtins/date/timezone_name_get.md) | `(mixed $object): string` | `string` | ✓ | ✓ |
| [`timezone_offset_get()`](./builtins/date/timezone_offset_get.md) | `(mixed $object, mixed $datetime): int` | `int` | ✓ | ✓ |
| [`timezone_open()`](./builtins/date/timezone_open.md) | `(string $timezone): mixed` | `mixed` | ✓ | ✓ |
| [`timezone_transitions_get()`](./builtins/date/timezone_transitions_get.md) | `(mixed $object, int $timestampBegin = PHP_INT_MIN, int $timestampEnd = PHP_INT_MAX): mixed` | `mixed` | ✓ | ✓ |
| [`timezone_version_get()`](./builtins/date/timezone_version_get.md) | `(): string` | `string` | ✓ | ✓ |
| [`unixtojd()`](./builtins/date/unixtojd.md) | `(?int $timestamp = null): mixed` | `mixed` | ✓ | ✓ |
| [`basename()`](./builtins/filesystem/basename.md) | `(string $path, string $suffix = ''): string` | `string` | ✓ | ✓ |
| [`chdir()`](./builtins/filesystem/chdir.md) | `(string $directory): bool` | `bool` | ✓ | ✓ |
| [`chgrp()`](./builtins/filesystem/chgrp.md) | `(string $filename, string $group): bool` | `bool` | ✓ | ✓ |
| [`chmod()`](./builtins/filesystem/chmod.md) | `(string $filename, int $permissions): bool` | `bool` | ✓ | ✓ |
| [`chown()`](./builtins/filesystem/chown.md) | `(string $filename, string $user): bool` | `bool` | ✓ | ✓ |
| [`clearstatcache()`](./builtins/filesystem/clearstatcache.md) | `(bool $clear_realpath_cache = false, string $filename = ''): void` | `void` | ✓ | ✓ |
| [`copy()`](./builtins/filesystem/copy.md) | `(string $from, string $to): bool` | `bool` | ✓ | ✓ |
| [`dirname()`](./builtins/filesystem/dirname.md) | `(string $path, int $levels = 1): string` | `string` | ✓ | ✓ |
| [`disk_free_space()`](./builtins/filesystem/disk_free_space.md) | `(string $directory): mixed` | `mixed` | ✓ | ✓ |
| [`disk_total_space()`](./builtins/filesystem/disk_total_space.md) | `(string $directory): mixed` | `mixed` | ✓ | ✓ |
| [`file_exists()`](./builtins/filesystem/file_exists.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`fileatime()`](./builtins/filesystem/fileatime.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`filectime()`](./builtins/filesystem/filectime.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`filegroup()`](./builtins/filesystem/filegroup.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`fileinode()`](./builtins/filesystem/fileinode.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`filemtime()`](./builtins/filesystem/filemtime.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`fileowner()`](./builtins/filesystem/fileowner.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`fileperms()`](./builtins/filesystem/fileperms.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`filesize()`](./builtins/filesystem/filesize.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`filetype()`](./builtins/filesystem/filetype.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`fnmatch()`](./builtins/filesystem/fnmatch.md) | `(string $pattern, string $filename, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`getcwd()`](./builtins/filesystem/getcwd.md) | `(): string` | `string` | ✓ | ✓ |
| [`getenv()`](./builtins/filesystem/getenv.md) | `(?string $name = null, bool $local_only = false): string|array|false` | `string|array|false` | ✓ | ✓ |
| [`glob()`](./builtins/filesystem/glob.md) | `(string $pattern): array` | `array` | ✓ | ✓ |
| [`is_dir()`](./builtins/filesystem/is_dir.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`is_executable()`](./builtins/filesystem/is_executable.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`is_file()`](./builtins/filesystem/is_file.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`is_link()`](./builtins/filesystem/is_link.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`is_readable()`](./builtins/filesystem/is_readable.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`is_writable()`](./builtins/filesystem/is_writable.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`is_writeable()`](./builtins/filesystem/is_writeable.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`lchgrp()`](./builtins/filesystem/lchgrp.md) | `(string $filename, string $group): bool` | `bool` | ✓ | ✓ |
| [`lchown()`](./builtins/filesystem/lchown.md) | `(string $filename, string $user): bool` | `bool` | ✓ | ✓ |
| [`link()`](./builtins/filesystem/link.md) | `(string $target, string $link): bool` | `bool` | ✓ | ✓ |
| [`linkinfo()`](./builtins/filesystem/linkinfo.md) | `(string $path): int` | `int` | ✓ | ✓ |
| [`lstat()`](./builtins/filesystem/lstat.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`mkdir()`](./builtins/filesystem/mkdir.md) | `(string $directory, int $permissions = 511, bool $recursive = false): bool` | `bool` | ✓ | ✓ |
| [`pathinfo()`](./builtins/filesystem/pathinfo.md) | `(string $path, int $flags = 15): array` | `array` | ✓ | ✓ |
| [`putenv()`](./builtins/filesystem/putenv.md) | `(string $assignment): bool` | `bool` | ✓ | ✓ |
| [`readfile()`](./builtins/filesystem/readfile.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`readlink()`](./builtins/filesystem/readlink.md) | `(string $path): mixed` | `mixed` | ✓ | ✓ |
| [`realpath()`](./builtins/filesystem/realpath.md) | `(string $path): mixed` | `mixed` | ✓ | ✓ |
| [`realpath_cache_get()`](./builtins/filesystem/realpath_cache_get.md) | `(): array` | `array` | ✓ | ✓ |
| [`realpath_cache_size()`](./builtins/filesystem/realpath_cache_size.md) | `(): int` | `int` | ✓ | ✓ |
| [`rename()`](./builtins/filesystem/rename.md) | `(string $from, string $to): bool` | `bool` | ✓ | ✓ |
| [`rmdir()`](./builtins/filesystem/rmdir.md) | `(string $directory): bool` | `bool` | ✓ | ✓ |
| [`scandir()`](./builtins/filesystem/scandir.md) | `(string $directory, int $sorting_order = 0, mixed $context = null): array` | `array` | ✓ | ✓ |
| [`stat()`](./builtins/filesystem/stat.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`symlink()`](./builtins/filesystem/symlink.md) | `(string $target, string $link): bool` | `bool` | ✓ | ✓ |
| [`sys_get_temp_dir()`](./builtins/filesystem/sys_get_temp_dir.md) | `(): string` | `string` | ✓ | ✓ |
| [`tempnam()`](./builtins/filesystem/tempnam.md) | `(string $directory, string $prefix): string` | `string` | ✓ | ✓ |
| [`tmpfile()`](./builtins/filesystem/tmpfile.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`touch()`](./builtins/filesystem/touch.md) | `(string $filename, ?int $mtime = null, ?int $atime = null): bool` | `bool` | ✓ | ✓ |
| [`umask()`](./builtins/filesystem/umask.md) | `(?int $mask = null): int` | `int` | ✓ | ✓ |
| [`unlink()`](./builtins/filesystem/unlink.md) | `(string $filename): bool` | `bool` | ✓ | ✓ |
| [`filter_has_var()`](./builtins/filter/filter_has_var.md) | `(int $input_type, string $var_name): bool` | `bool` | ✓ | ✓ |
| [`filter_id()`](./builtins/filter/filter_id.md) | `(string $name): int|false` | `int|false` | ✓ | ✓ |
| [`filter_input()`](./builtins/filter/filter_input.md) | `(int $type, string $var_name, int $filter = FILTER_DEFAULT, array|int $options = 0): mixed` | `mixed` | ✓ | ✓ |
| [`filter_input_array()`](./builtins/filter/filter_input_array.md) | `(int $type, array|int $options = FILTER_DEFAULT, bool $add_empty = true): array|false|null` | `array|false|null` | ✓ | ✓ |
| [`filter_list()`](./builtins/filter/filter_list.md) | `(): array` | `array` | ✓ | ✓ |
| [`filter_var()`](./builtins/filter/filter_var.md) | `(mixed $value, int $filter = FILTER_DEFAULT, array|int $options = 0): mixed` | `mixed` | ✓ | ✓ |
| [`filter_var_array()`](./builtins/filter/filter_var_array.md) | `(array $array, array|int $options = FILTER_DEFAULT, bool $add_empty = true): array|false|null` | `array|false|null` | ✓ | ✓ |
| [`closedir()`](./builtins/io/closedir.md) | `(resource $dir_handle): void` | `void` | ✓ | ✓ |
| [`diskfreespace()`](./builtins/io/diskfreespace.md) | `(string $directory): mixed` | `mixed` | ✓ | ✓ |
| [`fclose()`](./builtins/io/fclose.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`fdatasync()`](./builtins/io/fdatasync.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`feof()`](./builtins/io/feof.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`fflush()`](./builtins/io/fflush.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`fgetc()`](./builtins/io/fgetc.md) | `(resource $stream): mixed` | `mixed` | ✓ | ✓ |
| [`fgetcsv()`](./builtins/io/fgetcsv.md) | `(resource $stream, ?int $length = null, string $separator = ',', string $enclosure = '"', string $escape = '\\'): mixed` | `mixed` | ✓ | ✓ |
| [`fgets()`](./builtins/io/fgets.md) | `(resource $stream): mixed` | `mixed` | ✓ | ✓ |
| [`file()`](./builtins/io/file.md) | `(string $filename, int $flags = 0): mixed` | `mixed` | ✓ | ✓ |
| [`file_get_contents()`](./builtins/io/file_get_contents.md) | `(string $filename, bool $use_include_path = false, mixed $context = null, int $offset = 0, int $length = null): mixed` | `mixed` | ✓ | ✓ |
| [`file_put_contents()`](./builtins/io/file_put_contents.md) | `(string $filename, string $data, int $flags = 0): int` | `int` | ✓ | ✓ |
| [`finfo_buffer()`](./builtins/io/finfo_buffer.md) | `(finfo $finfo, string $string, int $flags = 0, ?resource $context = null): string|false` | `string|false` | ✓ | ✓ |
| [`finfo_close()`](./builtins/io/finfo_close.md) | `(finfo $finfo): bool` | `bool` | ✓ | ✓ |
| [`finfo_file()`](./builtins/io/finfo_file.md) | `(finfo $finfo, string $filename, int $flags = 0, ?resource $context = null): string|false` | `string|false` | ✓ | ✓ |
| [`finfo_open()`](./builtins/io/finfo_open.md) | `(int $flags = 0, ?string $magic_database = null): finfo|false` | `finfo|false` | ✓ | ✓ |
| [`finfo_set_flags()`](./builtins/io/finfo_set_flags.md) | `(finfo $finfo, int $flags): bool` | `bool` | ✓ | ✓ |
| [`flock()`](./builtins/io/flock.md) | `(resource $stream, int $operation, bool &$would_block = null): bool` | `bool` | ✓ | ✓ |
| [`fopen()`](./builtins/io/fopen.md) | `(string $filename, string $mode, bool $use_include_path = false, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`fpassthru()`](./builtins/io/fpassthru.md) | `(resource $stream): int` | `int` | ✓ | ✓ |
| [`fprintf()`](./builtins/io/fprintf.md) | `(resource $stream, string $format, ...$values): int` | `int` | ✓ | ✓ |
| [`fputcsv()`](./builtins/io/fputcsv.md) | `(resource $stream, array $fields, string $separator = ',', string $enclosure = '"', string $escape = '\\', string $eol = "\n"): int` | `int` | ✓ | ✓ |
| [`fputs()`](./builtins/io/fputs.md) | `(mixed $stream, string $data): mixed` | `mixed` | ✓ | ✓ |
| [`fread()`](./builtins/io/fread.md) | `(resource $stream, int $length): string` | `string` | ✓ | ✓ |
| [`fscanf()`](./builtins/io/fscanf.md) | `(resource $stream, string $format, ...$vars): array` | `array` | ✓ | ✓ |
| [`fseek()`](./builtins/io/fseek.md) | `(resource $stream, int $offset, int $whence = 0): int` | `int` | ✓ | ✓ |
| [`fstat()`](./builtins/io/fstat.md) | `(resource $stream): mixed` | `mixed` | ✓ | ✓ |
| [`fsync()`](./builtins/io/fsync.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`ftell()`](./builtins/io/ftell.md) | `(resource $stream): int` | `int` | ✓ | ✓ |
| [`ftok()`](./builtins/io/ftok.md) | `(string $filename, string $project_id): int` | `int` | ✓ | ✓ |
| [`ftruncate()`](./builtins/io/ftruncate.md) | `(resource $stream, int $size): bool` | `bool` | ✓ | ✓ |
| [`fwrite()`](./builtins/io/fwrite.md) | `(resource $stream, string $data): mixed` | `mixed` | ✓ | ✓ |
| [`gethostbyaddr()`](./builtins/io/gethostbyaddr.md) | `(string $ip): mixed` | `mixed` | ✓ | ✓ |
| [`gethostbyname()`](./builtins/io/gethostbyname.md) | `(string $hostname): string` | `string` | ✓ | ✓ |
| [`gethostname()`](./builtins/io/gethostname.md) | `(): string` | `string` | ✓ | ✓ |
| [`getprotobyname()`](./builtins/io/getprotobyname.md) | `(string $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`getprotobynumber()`](./builtins/io/getprotobynumber.md) | `(int $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`getservbyname()`](./builtins/io/getservbyname.md) | `(string $service, string $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`getservbyport()`](./builtins/io/getservbyport.md) | `(int $port, string $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`hash_file()`](./builtins/io/hash_file.md) | `(string $algo, string $filename, bool $binary = false, array $options = []): mixed` | `mixed` | ✓ | ✓ |
| [`hash_hmac_file()`](./builtins/io/hash_hmac_file.md) | `(string $algo, string $filename, string $key, bool $binary = false): string|false` | `string|false` | ✓ | ✓ |
| [`hash_update_file()`](./builtins/io/hash_update_file.md) | `(HashContext $context, string $filename, $stream_context = null): bool` | `bool` | ✓ | ✓ |
| [`hash_update_stream()`](./builtins/io/hash_update_stream.md) | `(HashContext $context, $stream, int $length = -1): int` | `int` | ✓ | ✓ |
| [`md5_file()`](./builtins/io/md5_file.md) | `(string $filename, bool $binary = false): string|false` | `string|false` | ✓ | ✓ |
| [`mime_content_type()`](./builtins/io/mime_content_type.md) | `(string|resource $filename): string|false` | `string|false` | ✓ | ✓ |
| [`msg_get_queue()`](./builtins/io/msg_get_queue.md) | `(int $key, int $permissions = 438): SysvMessageQueue|false` | `SysvMessageQueue|false` | ✓ | ✓ |
| [`msg_queue_exists()`](./builtins/io/msg_queue_exists.md) | `(int $key): bool` | `bool` | ✓ | ✓ |
| [`msg_receive()`](./builtins/io/msg_receive.md) | `(SysvMessageQueue $queue, int $desired_message_type, &$received_message_type, int $max_message_size, mixed &$message, bool $unserialize = true, int $flags = 0, &$error_code = null): bool` | `bool` | ✓ | ✓ |
| [`msg_remove_queue()`](./builtins/io/msg_remove_queue.md) | `(SysvMessageQueue $queue): bool` | `bool` | ✓ | ✓ |
| [`msg_send()`](./builtins/io/msg_send.md) | `(SysvMessageQueue $queue, int $message_type, mixed $message, bool $serialize = true, bool $blocking = true, &$error_code = null): bool` | `bool` | ✓ | ✓ |
| [`msg_set_queue()`](./builtins/io/msg_set_queue.md) | `(SysvMessageQueue $queue, array $data): bool` | `bool` | ✓ | ✓ |
| [`msg_stat_queue()`](./builtins/io/msg_stat_queue.md) | `(SysvMessageQueue $queue): array|false` | `array|false` | ✓ | ✓ |
| [`ob_clean()`](./builtins/io/ob_clean.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_end_clean()`](./builtins/io/ob_end_clean.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_end_flush()`](./builtins/io/ob_end_flush.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_flush()`](./builtins/io/ob_flush.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_get_clean()`](./builtins/io/ob_get_clean.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_contents()`](./builtins/io/ob_get_contents.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_flush()`](./builtins/io/ob_get_flush.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_length()`](./builtins/io/ob_get_length.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_level()`](./builtins/io/ob_get_level.md) | `(): int` | `int` | ✓ | ✓ |
| [`ob_get_status()`](./builtins/io/ob_get_status.md) | `(bool $full_status = false): array` | `array` | ✓ | ✓ |
| [`ob_implicit_flush()`](./builtins/io/ob_implicit_flush.md) | `(bool $enable = true): bool` | `bool` | ✓ | ✓ |
| [`ob_list_handlers()`](./builtins/io/ob_list_handlers.md) | `(): array` | `array` | ✓ | ✓ |
| [`ob_start()`](./builtins/io/ob_start.md) | `(mixed $callback = null, int $chunk_size = 0, int $flags = 112): bool` | `bool` | ✓ | ✓ |
| [`opendir()`](./builtins/io/opendir.md) | `(string $directory): mixed` | `mixed` | ✓ | ✓ |
| [`readdir()`](./builtins/io/readdir.md) | `(resource $dir_handle): mixed` | `mixed` | ✓ | ✓ |
| [`readline()`](./builtins/io/readline.md) | `(?string $prompt = null): string|false` | `string|false` | ✓ | ✓ |
| [`readline_add_history()`](./builtins/io/readline_add_history.md) | `(string $prompt): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_handler_install()`](./builtins/io/readline_callback_handler_install.md) | `(string $prompt, mixed $callback): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_handler_remove()`](./builtins/io/readline_callback_handler_remove.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_read_char()`](./builtins/io/readline_callback_read_char.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_clear_history()`](./builtins/io/readline_clear_history.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`readline_completion_function()`](./builtins/io/readline_completion_function.md) | `(mixed $callback): bool` | `bool` | ✓ | ✓ |
| [`readline_info()`](./builtins/io/readline_info.md) | `(?string $var_name = null, $value = null): mixed` | `mixed` | ✓ | ✓ |
| [`readline_list_history()`](./builtins/io/readline_list_history.md) | `(): array` | `array` | ✓ | ✓ |
| [`readline_on_new_line()`](./builtins/io/readline_on_new_line.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_read_history()`](./builtins/io/readline_read_history.md) | `(?string $filename = null): bool` | `bool` | ✓ | ✓ |
| [`readline_redisplay()`](./builtins/io/readline_redisplay.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_write_history()`](./builtins/io/readline_write_history.md) | `(?string $filename = null): bool` | `bool` | ✓ | ✓ |
| [`rewind()`](./builtins/io/rewind.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`rewinddir()`](./builtins/io/rewinddir.md) | `(resource $dir_handle): void` | `void` | ✓ | ✓ |
| [`sem_acquire()`](./builtins/io/sem_acquire.md) | `(SysvSemaphore $semaphore, bool $non_blocking = false): bool` | `bool` | ✓ | ✓ |
| [`sem_get()`](./builtins/io/sem_get.md) | `(int $key, int $max_acquire = 1, int $permissions = 438, bool $auto_release = true): SysvSemaphore|false` | `SysvSemaphore|false` | ✓ | ✓ |
| [`sem_release()`](./builtins/io/sem_release.md) | `(SysvSemaphore $semaphore): bool` | `bool` | ✓ | ✓ |
| [`sem_remove()`](./builtins/io/sem_remove.md) | `(SysvSemaphore $semaphore): bool` | `bool` | ✓ | ✓ |
| [`set_file_buffer()`](./builtins/io/set_file_buffer.md) | `(mixed $stream, int $size): int` | `int` | ✓ | ✓ |
| [`sha1_file()`](./builtins/io/sha1_file.md) | `(string $filename, bool $binary = false): string|false` | `string|false` | ✓ | ✓ |
| [`shm_attach()`](./builtins/io/shm_attach.md) | `(int $key, ?int $size = null, int $permissions = 438): SysvSharedMemory|false` | `SysvSharedMemory|false` | ✓ | ✓ |
| [`shm_detach()`](./builtins/io/shm_detach.md) | `(SysvSharedMemory $shm): bool` | `bool` | ✓ | ✓ |
| [`shm_get_var()`](./builtins/io/shm_get_var.md) | `(SysvSharedMemory $shm, int $key): mixed` | `mixed` | ✓ | ✓ |
| [`shm_has_var()`](./builtins/io/shm_has_var.md) | `(SysvSharedMemory $shm, int $key): bool` | `bool` | ✓ | ✓ |
| [`shm_put_var()`](./builtins/io/shm_put_var.md) | `(SysvSharedMemory $shm, int $key, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`shm_remove()`](./builtins/io/shm_remove.md) | `(SysvSharedMemory $shm): bool` | `bool` | ✓ | ✓ |
| [`shm_remove_var()`](./builtins/io/shm_remove_var.md) | `(SysvSharedMemory $shm, int $key): bool` | `bool` | ✓ | ✓ |
| [`socket_get_status()`](./builtins/io/socket_get_status.md) | `(mixed $stream): mixed` | `mixed` | ✓ | ✓ |
| [`socket_set_blocking()`](./builtins/io/socket_set_blocking.md) | `(mixed $stream, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`socket_set_timeout()`](./builtins/io/socket_set_timeout.md) | `(mixed $stream, int $seconds, int $microseconds = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_bucket_make_writeable()`](./builtins/io/stream_bucket_make_writeable.md) | `(mixed $brigade): mixed` | `mixed` | ✓ | ✓ |
| [`stream_bucket_new()`](./builtins/io/stream_bucket_new.md) | `(resource $stream, string $buffer): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_create()`](./builtins/io/stream_context_create.md) | `(array $options = null, array $params = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_get_default()`](./builtins/io/stream_context_get_default.md) | `(array $options = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_get_options()`](./builtins/io/stream_context_get_options.md) | `(resource $context): array` | `array` | ✓ | ✓ |
| [`stream_context_get_params()`](./builtins/io/stream_context_get_params.md) | `(resource $context): array` | `array` | ✓ | ✓ |
| [`stream_context_set_default()`](./builtins/io/stream_context_set_default.md) | `(array $options): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_set_option()`](./builtins/io/stream_context_set_option.md) | `(resource $context, string $wrapper_or_options, ?string $option_name = null, mixed $value = null): bool` | `bool` | ✓ | ✓ |
| [`stream_context_set_options()`](./builtins/io/stream_context_set_options.md) | `(mixed $context, mixed $options): bool` | `bool` | ✓ | ✓ |
| [`stream_context_set_params()`](./builtins/io/stream_context_set_params.md) | `(resource $context, array $params): bool` | `bool` | ✓ | ✓ |
| [`stream_copy_to_stream()`](./builtins/io/stream_copy_to_stream.md) | `(resource $from, resource $to, ?int $length = null, int $offset = -1, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_filter_register()`](./builtins/io/stream_filter_register.md) | `(string $filter_name, string $class): bool` | `bool` | ✓ | ✓ |
| [`stream_filter_remove()`](./builtins/io/stream_filter_remove.md) | `(resource $stream_filter): bool` | `bool` | ✓ | ✓ |
| [`stream_get_contents()`](./builtins/io/stream_get_contents.md) | `(resource $stream, ?int $length = null, int $offset = -1): mixed` | `mixed` | ✓ | ✓ |
| [`stream_get_filters()`](./builtins/io/stream_get_filters.md) | `(): array` | `array` | ✓ | ✓ |
| [`stream_get_line()`](./builtins/io/stream_get_line.md) | `(resource $stream, int $length, string $ending = ''): string` | `string` | ✓ | ✓ |
| [`stream_get_meta_data()`](./builtins/io/stream_get_meta_data.md) | `(resource $stream): array` | `array` | ✓ | ✓ |
| [`stream_get_transports()`](./builtins/io/stream_get_transports.md) | `(): array` | `array` | ✓ | ✓ |
| [`stream_get_wrappers()`](./builtins/io/stream_get_wrappers.md) | `(): array` | `array` | ✓ | ✓ |
| [`stream_is_local()`](./builtins/io/stream_is_local.md) | `(resource $stream, mixed $context = null): bool` | `bool` | ✓ | ✓ |
| [`stream_isatty()`](./builtins/io/stream_isatty.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`stream_register_wrapper()`](./builtins/io/stream_register_wrapper.md) | `(string $protocol, string $class, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_resolve_include_path()`](./builtins/io/stream_resolve_include_path.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`stream_select()`](./builtins/io/stream_select.md) | `(array &$read, array &$write, array &$except, int $seconds, int $microseconds = 0, mixed $context = null): int|false` | `int|false` | ✓ | ✓ |
| [`stream_set_blocking()`](./builtins/io/stream_set_blocking.md) | `(resource $stream, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`stream_set_chunk_size()`](./builtins/io/stream_set_chunk_size.md) | `(resource $stream, int $size): int` | `int` | ✓ | ✓ |
| [`stream_set_read_buffer()`](./builtins/io/stream_set_read_buffer.md) | `(resource $stream, int $size): int` | `int` | ✓ | ✓ |
| [`stream_set_timeout()`](./builtins/io/stream_set_timeout.md) | `(resource $stream, int $seconds, int $microseconds = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_set_write_buffer()`](./builtins/io/stream_set_write_buffer.md) | `(resource $stream, int $size): int` | `int` | ✓ | ✓ |
| [`stream_socket_accept()`](./builtins/io/stream_socket_accept.md) | `(resource $socket, float $timeout = null, string &$peer_name = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_client()`](./builtins/io/stream_socket_client.md) | `(string $address): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_enable_crypto()`](./builtins/io/stream_socket_enable_crypto.md) | `(resource $stream, bool $enable, int $crypto_method = null, resource $session_stream = null): bool` | `bool` | ✓ | ✓ |
| [`stream_socket_get_crypto_status()`](./builtins/io/stream_socket_get_crypto_status.md) | `(mixed $stream): int` | `int` | ✓ | ✓ |
| [`stream_socket_get_name()`](./builtins/io/stream_socket_get_name.md) | `(resource $socket, bool $remote): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_pair()`](./builtins/io/stream_socket_pair.md) | `(int $domain, int $type, int $protocol, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_recvfrom()`](./builtins/io/stream_socket_recvfrom.md) | `(resource $socket, int $length, int $flags = 0, string &$address = ''): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_sendto()`](./builtins/io/stream_socket_sendto.md) | `(resource $socket, string $data, int $flags = 0, string $address = ''): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_server()`](./builtins/io/stream_socket_server.md) | `(string $address, mixed &$error_code = null, mixed &$error_message = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_shutdown()`](./builtins/io/stream_socket_shutdown.md) | `(resource $stream, int $mode): bool` | `bool` | ✓ | ✓ |
| [`stream_supports_lock()`](./builtins/io/stream_supports_lock.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`stream_wrapper_register()`](./builtins/io/stream_wrapper_register.md) | `(string $protocol, string $class, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_wrapper_restore()`](./builtins/io/stream_wrapper_restore.md) | `(string $protocol): bool` | `bool` | ✓ | ✓ |
| [`stream_wrapper_unregister()`](./builtins/io/stream_wrapper_unregister.md) | `(string $protocol): bool` | `bool` | ✓ | ✓ |
| [`vfprintf()`](./builtins/io/vfprintf.md) | `(resource $stream, string $format, array $values): int` | `int` | ✓ | ✓ |
| [`zip_close()`](./builtins/io/zip_close.md) | `(mixed $zip): void` | `void` | ✓ | - |
| [`zip_entry_close()`](./builtins/io/zip_entry_close.md) | `(mixed $zip_entry): bool` | `bool` | ✓ | - |
| [`zip_entry_compressedsize()`](./builtins/io/zip_entry_compressedsize.md) | `(mixed $zip_entry): int|false` | `int|false` | ✓ | - |
| [`zip_entry_compressionmethod()`](./builtins/io/zip_entry_compressionmethod.md) | `(mixed $zip_entry): string|false` | `string|false` | ✓ | - |
| [`zip_entry_filesize()`](./builtins/io/zip_entry_filesize.md) | `(mixed $zip_entry): int|false` | `int|false` | ✓ | - |
| [`zip_entry_name()`](./builtins/io/zip_entry_name.md) | `(mixed $zip_entry): string|false` | `string|false` | ✓ | - |
| [`zip_entry_open()`](./builtins/io/zip_entry_open.md) | `(mixed $zip_dp, mixed $zip_entry, string $mode = 'rb'): bool` | `bool` | ✓ | - |
| [`zip_entry_read()`](./builtins/io/zip_entry_read.md) | `(mixed $zip_entry, int $len = 1024): string|false` | `string|false` | ✓ | - |
| [`zip_open()`](./builtins/io/zip_open.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`zip_read()`](./builtins/io/zip_read.md) | `(mixed $zip): mixed` | `mixed` | ✓ | - |
| [`cairo_arc()`](./builtins/image/cairo_arc.md) | `(mixed $context, float $xc, float $yc, float $radius, float $angle1, float $angle2): void` | `void` | ✓ | - |
| [`cairo_arc_negative()`](./builtins/image/cairo_arc_negative.md) | `(mixed $context, float $xc, float $yc, float $radius, float $angle1, float $angle2): void` | `void` | ✓ | - |
| [`cairo_close_path()`](./builtins/image/cairo_close_path.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_create()`](./builtins/image/cairo_create.md) | `(mixed $surface): mixed` | `mixed` | ✓ | - |
| [`cairo_curve_to()`](./builtins/image/cairo_curve_to.md) | `(mixed $context, float $x1, float $y1, float $x2, float $y2, float $x3, float $y3): void` | `void` | ✓ | - |
| [`cairo_fill()`](./builtins/image/cairo_fill.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_fill_preserve()`](./builtins/image/cairo_fill_preserve.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_get_current_point()`](./builtins/image/cairo_get_current_point.md) | `(mixed $context): array` | `array` | ✓ | - |
| [`cairo_identity_matrix()`](./builtins/image/cairo_identity_matrix.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_image_surface_create()`](./builtins/image/cairo_image_surface_create.md) | `(int $format, int $width, int $height): mixed` | `mixed` | ✓ | - |
| [`cairo_image_surface_create_from_png()`](./builtins/image/cairo_image_surface_create_from_png.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`cairo_image_surface_get_height()`](./builtins/image/cairo_image_surface_get_height.md) | `(mixed $surface): int` | `int` | ✓ | - |
| [`cairo_image_surface_get_width()`](./builtins/image/cairo_image_surface_get_width.md) | `(mixed $surface): int` | `int` | ✓ | - |
| [`cairo_line_to()`](./builtins/image/cairo_line_to.md) | `(mixed $context, float $x, float $y): void` | `void` | ✓ | - |
| [`cairo_matrix_init_identity()`](./builtins/image/cairo_matrix_init_identity.md) | `(): mixed` | `mixed` | ✓ | - |
| [`cairo_matrix_init_rotate()`](./builtins/image/cairo_matrix_init_rotate.md) | `(float $radians): mixed` | `mixed` | ✓ | - |
| [`cairo_matrix_init_scale()`](./builtins/image/cairo_matrix_init_scale.md) | `(float $sx, float $sy): mixed` | `mixed` | ✓ | - |
| [`cairo_matrix_init_translate()`](./builtins/image/cairo_matrix_init_translate.md) | `(float $tx, float $ty): mixed` | `mixed` | ✓ | - |
| [`cairo_matrix_multiply()`](./builtins/image/cairo_matrix_multiply.md) | `(mixed $m1, mixed $m2): mixed` | `mixed` | ✓ | - |
| [`cairo_matrix_transform_point()`](./builtins/image/cairo_matrix_transform_point.md) | `(mixed $matrix, float $x, float $y): array` | `array` | ✓ | - |
| [`cairo_move_to()`](./builtins/image/cairo_move_to.md) | `(mixed $context, float $x, float $y): void` | `void` | ✓ | - |
| [`cairo_new_path()`](./builtins/image/cairo_new_path.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_new_sub_path()`](./builtins/image/cairo_new_sub_path.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_paint()`](./builtins/image/cairo_paint.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_pattern_add_color_stop_rgb()`](./builtins/image/cairo_pattern_add_color_stop_rgb.md) | `(mixed $pattern, float $offset, float $red, float $green, float $blue): void` | `void` | ✓ | - |
| [`cairo_pattern_add_color_stop_rgba()`](./builtins/image/cairo_pattern_add_color_stop_rgba.md) | `(mixed $pattern, float $offset, float $red, float $green, float $blue, float $alpha): void` | `void` | ✓ | - |
| [`cairo_pattern_create_linear()`](./builtins/image/cairo_pattern_create_linear.md) | `(float $x0, float $y0, float $x1, float $y1): mixed` | `mixed` | ✓ | - |
| [`cairo_pattern_create_radial()`](./builtins/image/cairo_pattern_create_radial.md) | `(float $cx0, float $cy0, float $radius0, float $cx1, float $cy1, float $radius1): mixed` | `mixed` | ✓ | - |
| [`cairo_pattern_create_rgb()`](./builtins/image/cairo_pattern_create_rgb.md) | `(float $red, float $green, float $blue): mixed` | `mixed` | ✓ | - |
| [`cairo_pattern_create_rgba()`](./builtins/image/cairo_pattern_create_rgba.md) | `(float $red, float $green, float $blue, float $alpha): mixed` | `mixed` | ✓ | - |
| [`cairo_rectangle()`](./builtins/image/cairo_rectangle.md) | `(mixed $context, float $x, float $y, float $width, float $height): void` | `void` | ✓ | - |
| [`cairo_restore()`](./builtins/image/cairo_restore.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_rotate()`](./builtins/image/cairo_rotate.md) | `(mixed $context, float $angle): void` | `void` | ✓ | - |
| [`cairo_save()`](./builtins/image/cairo_save.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_scale()`](./builtins/image/cairo_scale.md) | `(mixed $context, float $sx, float $sy): void` | `void` | ✓ | - |
| [`cairo_set_fill_rule()`](./builtins/image/cairo_set_fill_rule.md) | `(mixed $context, int $fillRule): void` | `void` | ✓ | - |
| [`cairo_set_line_cap()`](./builtins/image/cairo_set_line_cap.md) | `(mixed $context, int $lineCap): void` | `void` | ✓ | - |
| [`cairo_set_line_join()`](./builtins/image/cairo_set_line_join.md) | `(mixed $context, int $lineJoin): void` | `void` | ✓ | - |
| [`cairo_set_line_width()`](./builtins/image/cairo_set_line_width.md) | `(mixed $context, float $width): void` | `void` | ✓ | - |
| [`cairo_set_matrix()`](./builtins/image/cairo_set_matrix.md) | `(mixed $context, mixed $matrix): void` | `void` | ✓ | - |
| [`cairo_set_source()`](./builtins/image/cairo_set_source.md) | `(mixed $context, mixed $pattern): void` | `void` | ✓ | - |
| [`cairo_set_source_rgb()`](./builtins/image/cairo_set_source_rgb.md) | `(mixed $context, float $red, float $green, float $blue): void` | `void` | ✓ | - |
| [`cairo_set_source_rgba()`](./builtins/image/cairo_set_source_rgba.md) | `(mixed $context, float $red, float $green, float $blue, float $alpha): void` | `void` | ✓ | - |
| [`cairo_stroke()`](./builtins/image/cairo_stroke.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_stroke_preserve()`](./builtins/image/cairo_stroke_preserve.md) | `(mixed $context): void` | `void` | ✓ | - |
| [`cairo_surface_write_to_png()`](./builtins/image/cairo_surface_write_to_png.md) | `(mixed $surface, string $filename): void` | `void` | ✓ | - |
| [`cairo_transform()`](./builtins/image/cairo_transform.md) | `(mixed $context, mixed $matrix): void` | `void` | ✓ | - |
| [`cairo_translate()`](./builtins/image/cairo_translate.md) | `(mixed $context, float $tx, float $ty): void` | `void` | ✓ | - |
| [`exif_imagetype()`](./builtins/image/exif_imagetype.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`exif_read_data()`](./builtins/image/exif_read_data.md) | `(string $filename, ?string $required_sections = null, bool $as_arrays = false, bool $read_thumbnail = false): mixed` | `mixed` | ✓ | - |
| [`exif_tagname()`](./builtins/image/exif_tagname.md) | `(int $index): mixed` | `mixed` | ✓ | - |
| [`exif_thumbnail()`](./builtins/image/exif_thumbnail.md) | `(string $filename, mixed &$width = 0, mixed &$height = 0, mixed &$image_type = 0): mixed` | `mixed` | ✓ | - |
| [`gd_info()`](./builtins/image/gd_info.md) | `(): array` | `array` | ✓ | - |
| [`getimagesize()`](./builtins/image/getimagesize.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`getimagesizefromstring()`](./builtins/image/getimagesizefromstring.md) | `(string $data): mixed` | `mixed` | ✓ | - |
| [`image_type_to_extension()`](./builtins/image/image_type_to_extension.md) | `(int $image_type, bool $include_dot = true): mixed` | `mixed` | ✓ | - |
| [`image_type_to_mime_type()`](./builtins/image/image_type_to_mime_type.md) | `(int $image_type): string` | `string` | ✓ | - |
| [`imageaffine()`](./builtins/image/imageaffine.md) | `(mixed $image, array $affine, ?array $clip = null): mixed` | `mixed` | ✓ | - |
| [`imageaffinematrixconcat()`](./builtins/image/imageaffinematrixconcat.md) | `(array $matrix1, array $matrix2): array` | `array` | ✓ | - |
| [`imagealphablending()`](./builtins/image/imagealphablending.md) | `(mixed $image, bool $enable): bool` | `bool` | ✓ | - |
| [`imageantialias()`](./builtins/image/imageantialias.md) | `(mixed $image, bool $enable): bool` | `bool` | ✓ | - |
| [`imagearc()`](./builtins/image/imagearc.md) | `(mixed $image, int $center_x, int $center_y, int $width, int $height, int $start_angle, int $end_angle, int $color): bool` | `bool` | ✓ | - |
| [`imagebmp()`](./builtins/image/imagebmp.md) | `(mixed $image, ?string $file = null, bool $compressed = true): bool` | `bool` | ✓ | - |
| [`imagechar()`](./builtins/image/imagechar.md) | `(mixed $image, int $font, int $x, int $y, string $char, int $color): bool` | `bool` | ✓ | - |
| [`imagecharup()`](./builtins/image/imagecharup.md) | `(mixed $image, int $font, int $x, int $y, string $char, int $color): bool` | `bool` | ✓ | - |
| [`imagecolorallocate()`](./builtins/image/imagecolorallocate.md) | `(mixed $image, int $red, int $green, int $blue): int` | `int` | ✓ | - |
| [`imagecolorallocatealpha()`](./builtins/image/imagecolorallocatealpha.md) | `(mixed $image, int $red, int $green, int $blue, int $alpha): int` | `int` | ✓ | - |
| [`imagecolorat()`](./builtins/image/imagecolorat.md) | `(mixed $image, int $x, int $y): int` | `int` | ✓ | - |
| [`imagecolorclosest()`](./builtins/image/imagecolorclosest.md) | `(mixed $image, int $red, int $green, int $blue): int` | `int` | ✓ | - |
| [`imagecolorclosestalpha()`](./builtins/image/imagecolorclosestalpha.md) | `(mixed $image, int $red, int $green, int $blue, int $alpha): int` | `int` | ✓ | - |
| [`imagecolorclosesthwb()`](./builtins/image/imagecolorclosesthwb.md) | `(mixed $image, int $red, int $green, int $blue): int` | `int` | ✓ | - |
| [`imagecolordeallocate()`](./builtins/image/imagecolordeallocate.md) | `(mixed $image, int $color): bool` | `bool` | ✓ | - |
| [`imagecolorexact()`](./builtins/image/imagecolorexact.md) | `(mixed $image, int $red, int $green, int $blue): int` | `int` | ✓ | - |
| [`imagecolorexactalpha()`](./builtins/image/imagecolorexactalpha.md) | `(mixed $image, int $red, int $green, int $blue, int $alpha): int` | `int` | ✓ | - |
| [`imagecolormatch()`](./builtins/image/imagecolormatch.md) | `(mixed $image1, mixed $image2): bool` | `bool` | ✓ | - |
| [`imagecolorresolve()`](./builtins/image/imagecolorresolve.md) | `(mixed $image, int $red, int $green, int $blue): int` | `int` | ✓ | - |
| [`imagecolorresolvealpha()`](./builtins/image/imagecolorresolvealpha.md) | `(mixed $image, int $red, int $green, int $blue, int $alpha): int` | `int` | ✓ | - |
| [`imagecolorset()`](./builtins/image/imagecolorset.md) | `(mixed $image, int $color, int $red, int $green, int $blue, int $alpha = 0): bool` | `bool` | ✓ | - |
| [`imagecolorsforindex()`](./builtins/image/imagecolorsforindex.md) | `(mixed $image, int $color): array` | `array` | ✓ | - |
| [`imagecolorstotal()`](./builtins/image/imagecolorstotal.md) | `(mixed $image): int` | `int` | ✓ | - |
| [`imagecolortransparent()`](./builtins/image/imagecolortransparent.md) | `(mixed $image, ?int $color = null): int` | `int` | ✓ | - |
| [`imageconvolution()`](./builtins/image/imageconvolution.md) | `(mixed $image, array $matrix, float $divisor, float $offset): bool` | `bool` | ✓ | - |
| [`imagecopy()`](./builtins/image/imagecopy.md) | `(mixed $dst_image, mixed $src_image, int $dst_x, int $dst_y, int $src_x, int $src_y, int $src_width, int $src_height): bool` | `bool` | ✓ | - |
| [`imagecopymerge()`](./builtins/image/imagecopymerge.md) | `(mixed $dst_image, mixed $src_image, int $dst_x, int $dst_y, int $src_x, int $src_y, int $src_width, int $src_height, int $pct): bool` | `bool` | ✓ | - |
| [`imagecopymergegray()`](./builtins/image/imagecopymergegray.md) | `(mixed $dst_image, mixed $src_image, int $dst_x, int $dst_y, int $src_x, int $src_y, int $src_width, int $src_height, int $pct): bool` | `bool` | ✓ | - |
| [`imagecopyresampled()`](./builtins/image/imagecopyresampled.md) | `(mixed $dst_image, mixed $src_image, int $dst_x, int $dst_y, int $src_x, int $src_y, int $dst_width, int $dst_height, int $src_width, int $src_height): bool` | `bool` | ✓ | - |
| [`imagecopyresized()`](./builtins/image/imagecopyresized.md) | `(mixed $dst_image, mixed $src_image, int $dst_x, int $dst_y, int $src_x, int $src_y, int $dst_width, int $dst_height, int $src_width, int $src_height): bool` | `bool` | ✓ | - |
| [`imagecreate()`](./builtins/image/imagecreate.md) | `(int $width, int $height): mixed` | `mixed` | ✓ | - |
| [`imagecreatefrombmp()`](./builtins/image/imagecreatefrombmp.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`imagecreatefromgif()`](./builtins/image/imagecreatefromgif.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`imagecreatefromjpeg()`](./builtins/image/imagecreatefromjpeg.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`imagecreatefrompng()`](./builtins/image/imagecreatefrompng.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`imagecreatefromstring()`](./builtins/image/imagecreatefromstring.md) | `(string $data): mixed` | `mixed` | ✓ | - |
| [`imagecreatefromtga()`](./builtins/image/imagecreatefromtga.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`imagecreatefromwebp()`](./builtins/image/imagecreatefromwebp.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`imagecreatetruecolor()`](./builtins/image/imagecreatetruecolor.md) | `(int $width, int $height): mixed` | `mixed` | ✓ | - |
| [`imagecrop()`](./builtins/image/imagecrop.md) | `(mixed $image, mixed $rect = ['x' => 0, 'y' => 0, 'width' => 0, 'height' => 0]): mixed` | `mixed` | ✓ | - |
| [`imagecropauto()`](./builtins/image/imagecropauto.md) | `(mixed $image, int $mode = IMG_CROP_DEFAULT, float $threshold = 0.5, int $color = -1): mixed` | `mixed` | ✓ | - |
| [`imagedashedline()`](./builtins/image/imagedashedline.md) | `(mixed $image, int $x1, int $y1, int $x2, int $y2, int $color): bool` | `bool` | ✓ | - |
| [`imagedestroy()`](./builtins/image/imagedestroy.md) | `(mixed $image): bool` | `bool` | ✓ | - |
| [`imageellipse()`](./builtins/image/imageellipse.md) | `(mixed $image, int $center_x, int $center_y, int $width, int $height, int $color): bool` | `bool` | ✓ | - |
| [`imagefill()`](./builtins/image/imagefill.md) | `(mixed $image, int $x, int $y, int $color): bool` | `bool` | ✓ | - |
| [`imagefilledarc()`](./builtins/image/imagefilledarc.md) | `(mixed $image, int $center_x, int $center_y, int $width, int $height, int $start_angle, int $end_angle, int $color, int $style): bool` | `bool` | ✓ | - |
| [`imagefilledellipse()`](./builtins/image/imagefilledellipse.md) | `(mixed $image, int $center_x, int $center_y, int $width, int $height, int $color): bool` | `bool` | ✓ | - |
| [`imagefilledpolygon()`](./builtins/image/imagefilledpolygon.md) | `(mixed $image, array $points, int $color): bool` | `bool` | ✓ | - |
| [`imagefilledrectangle()`](./builtins/image/imagefilledrectangle.md) | `(mixed $image, int $x1, int $y1, int $x2, int $y2, int $color): bool` | `bool` | ✓ | - |
| [`imagefilltoborder()`](./builtins/image/imagefilltoborder.md) | `(mixed $image, int $x, int $y, int $border_color, int $color): bool` | `bool` | ✓ | - |
| [`imagefilter()`](./builtins/image/imagefilter.md) | `(mixed $image, int $filter, int $arg1 = 0, int $arg2 = 0, int $arg3 = 0, int $arg4 = 0): bool` | `bool` | ✓ | - |
| [`imageflip()`](./builtins/image/imageflip.md) | `(mixed $image, int $mode): bool` | `bool` | ✓ | - |
| [`imagefontheight()`](./builtins/image/imagefontheight.md) | `(int $font): int` | `int` | ✓ | - |
| [`imagefontwidth()`](./builtins/image/imagefontwidth.md) | `(int $font): int` | `int` | ✓ | - |
| [`imagegammacorrect()`](./builtins/image/imagegammacorrect.md) | `(mixed $image, float $input_gamma, float $output_gamma): bool` | `bool` | ✓ | - |
| [`imagegetinterpolation()`](./builtins/image/imagegetinterpolation.md) | `(mixed $image): int` | `int` | ✓ | - |
| [`imagegif()`](./builtins/image/imagegif.md) | `(mixed $image, ?string $file = null): bool` | `bool` | ✓ | - |
| [`imageinterlace()`](./builtins/image/imageinterlace.md) | `(mixed $image, ?bool $enable = null): int` | `int` | ✓ | - |
| [`imageistruecolor()`](./builtins/image/imageistruecolor.md) | `(mixed $image): bool` | `bool` | ✓ | - |
| [`imagejpeg()`](./builtins/image/imagejpeg.md) | `(mixed $image, ?string $file = null, int $quality = -1): bool` | `bool` | ✓ | - |
| [`imagelayereffect()`](./builtins/image/imagelayereffect.md) | `(mixed $image, int $effect): bool` | `bool` | ✓ | - |
| [`imageline()`](./builtins/image/imageline.md) | `(mixed $image, int $x1, int $y1, int $x2, int $y2, int $color): bool` | `bool` | ✓ | - |
| [`imageopenpolygon()`](./builtins/image/imageopenpolygon.md) | `(mixed $image, array $points, int $color): bool` | `bool` | ✓ | - |
| [`imagepalettecopy()`](./builtins/image/imagepalettecopy.md) | `(mixed $dst, mixed $src): bool` | `bool` | ✓ | - |
| [`imagepalettetotruecolor()`](./builtins/image/imagepalettetotruecolor.md) | `(mixed $image): bool` | `bool` | ✓ | - |
| [`imagepng()`](./builtins/image/imagepng.md) | `(mixed $image, ?string $file = null, int $quality = -1, int $filters = -1): bool` | `bool` | ✓ | - |
| [`imagepolygon()`](./builtins/image/imagepolygon.md) | `(mixed $image, array $points, int $color): bool` | `bool` | ✓ | - |
| [`imagerectangle()`](./builtins/image/imagerectangle.md) | `(mixed $image, int $x1, int $y1, int $x2, int $y2, int $color): bool` | `bool` | ✓ | - |
| [`imageresolution()`](./builtins/image/imageresolution.md) | `(mixed $image, ?int $resolution_x = null, ?int $resolution_y = null): mixed` | `mixed` | ✓ | - |
| [`imagerotate()`](./builtins/image/imagerotate.md) | `(mixed $image, float $angle, int $background_color, int $ignore_transparent = 0): mixed` | `mixed` | ✓ | - |
| [`imagesavealpha()`](./builtins/image/imagesavealpha.md) | `(mixed $image, bool $enable): bool` | `bool` | ✓ | - |
| [`imagescale()`](./builtins/image/imagescale.md) | `(mixed $image, int $width, int $height = -1, int $mode = IMG_BILINEAR_FIXED): mixed` | `mixed` | ✓ | - |
| [`imagesetinterpolation()`](./builtins/image/imagesetinterpolation.md) | `(mixed $image, int $method = IMG_BILINEAR_FIXED): bool` | `bool` | ✓ | - |
| [`imagesetpixel()`](./builtins/image/imagesetpixel.md) | `(mixed $image, int $x, int $y, int $color): bool` | `bool` | ✓ | - |
| [`imagesetthickness()`](./builtins/image/imagesetthickness.md) | `(mixed $image, int $thickness): bool` | `bool` | ✓ | - |
| [`imagestring()`](./builtins/image/imagestring.md) | `(mixed $image, int $font, int $x, int $y, string $string, int $color): bool` | `bool` | ✓ | - |
| [`imagestringup()`](./builtins/image/imagestringup.md) | `(mixed $image, int $font, int $x, int $y, string $string, int $color): bool` | `bool` | ✓ | - |
| [`imagesx()`](./builtins/image/imagesx.md) | `(mixed $image): int` | `int` | ✓ | - |
| [`imagesy()`](./builtins/image/imagesy.md) | `(mixed $image): int` | `int` | ✓ | - |
| [`imagetruecolortopalette()`](./builtins/image/imagetruecolortopalette.md) | `(mixed $image, bool $dither, int $num_colors): bool` | `bool` | ✓ | - |
| [`imagetypes()`](./builtins/image/imagetypes.md) | `(): int` | `int` | ✓ | - |
| [`imagewebp()`](./builtins/image/imagewebp.md) | `(mixed $image, ?string $file = null, int $quality = -1): bool` | `bool` | ✓ | - |
| [`iptcembed()`](./builtins/image/iptcembed.md) | `(string $iptcdata, string $jpeg_file_name, int $spool = 0): mixed` | `mixed` | ✓ | - |
| [`iptcparse()`](./builtins/image/iptcparse.md) | `(string $iptcblock): mixed` | `mixed` | ✓ | - |
| [`read_exif_data()`](./builtins/image/read_exif_data.md) | `(string $filename, ?string $required_sections = null, bool $as_arrays = false, bool $read_thumbnail = false): mixed` | `mixed` | ✓ | - |
| [`collator_asort()`](./builtins/intl/collator_asort.md) | `(object $object, array &$array, int $flags = Collator::SORT_REGULAR): bool` | `bool` | ✓ | - |
| [`collator_compare()`](./builtins/intl/collator_compare.md) | `(object $object, string $string1, string $string2): int|false` | `int|false` | ✓ | - |
| [`collator_create()`](./builtins/intl/collator_create.md) | `(string $locale): ?object` | `?object` | ✓ | - |
| [`collator_get_attribute()`](./builtins/intl/collator_get_attribute.md) | `(object $object, int $attribute): int|false` | `int|false` | ✓ | - |
| [`collator_get_error_code()`](./builtins/intl/collator_get_error_code.md) | `(object $object): int|false` | `int|false` | ✓ | - |
| [`collator_get_error_message()`](./builtins/intl/collator_get_error_message.md) | `(object $object): string|false` | `string|false` | ✓ | - |
| [`collator_get_locale()`](./builtins/intl/collator_get_locale.md) | `(object $object, int $type): string|false` | `string|false` | ✓ | - |
| [`collator_get_sort_key()`](./builtins/intl/collator_get_sort_key.md) | `(object $object, string $string): string|false` | `string|false` | ✓ | - |
| [`collator_get_strength()`](./builtins/intl/collator_get_strength.md) | `(object $object): int` | `int` | ✓ | - |
| [`collator_set_attribute()`](./builtins/intl/collator_set_attribute.md) | `(object $object, int $attribute, int $value): bool` | `bool` | ✓ | - |
| [`collator_set_strength()`](./builtins/intl/collator_set_strength.md) | `(object $object, int $strength): bool` | `bool` | ✓ | - |
| [`collator_sort()`](./builtins/intl/collator_sort.md) | `(object $object, array &$array, int $flags = Collator::SORT_REGULAR): bool` | `bool` | ✓ | - |
| [`collator_sort_with_sort_keys()`](./builtins/intl/collator_sort_with_sort_keys.md) | `(object $object, array &$array): bool` | `bool` | ✓ | - |
| [`datefmt_create()`](./builtins/intl/datefmt_create.md) | `(?string $locale, int $dateType = IntlDateFormatter::FULL, int $timeType = IntlDateFormatter::FULL, object|string|null $timezone = null, object|int|null $calendar = null, ?string $pattern = null): ?object` | `?object` | ✓ | - |
| [`datefmt_format()`](./builtins/intl/datefmt_format.md) | `(object $formatter, mixed $datetime): string|false` | `string|false` | ✓ | - |
| [`datefmt_format_object()`](./builtins/intl/datefmt_format_object.md) | `(mixed $datetime, mixed $format = null, ?string $locale = null): string|false` | `string|false` | ✓ | - |
| [`datefmt_get_calendar()`](./builtins/intl/datefmt_get_calendar.md) | `(object $formatter): int|false` | `int|false` | ✓ | - |
| [`datefmt_get_calendar_object()`](./builtins/intl/datefmt_get_calendar_object.md) | `(object $formatter): object|false|null` | `object|false|null` | ✓ | - |
| [`datefmt_get_datetype()`](./builtins/intl/datefmt_get_datetype.md) | `(object $formatter): int|false` | `int|false` | ✓ | - |
| [`datefmt_get_error_code()`](./builtins/intl/datefmt_get_error_code.md) | `(object $formatter): int` | `int` | ✓ | - |
| [`datefmt_get_error_message()`](./builtins/intl/datefmt_get_error_message.md) | `(object $formatter): string` | `string` | ✓ | - |
| [`datefmt_get_locale()`](./builtins/intl/datefmt_get_locale.md) | `(object $formatter, int $type = 0): string|false` | `string|false` | ✓ | - |
| [`datefmt_get_pattern()`](./builtins/intl/datefmt_get_pattern.md) | `(object $formatter): string|false` | `string|false` | ✓ | - |
| [`datefmt_get_timetype()`](./builtins/intl/datefmt_get_timetype.md) | `(object $formatter): int|false` | `int|false` | ✓ | - |
| [`datefmt_get_timezone()`](./builtins/intl/datefmt_get_timezone.md) | `(object $formatter): object|false` | `object|false` | ✓ | - |
| [`datefmt_get_timezone_id()`](./builtins/intl/datefmt_get_timezone_id.md) | `(object $formatter): string|false` | `string|false` | ✓ | - |
| [`datefmt_is_lenient()`](./builtins/intl/datefmt_is_lenient.md) | `(object $formatter): bool` | `bool` | ✓ | - |
| [`datefmt_localtime()`](./builtins/intl/datefmt_localtime.md) | `(object $formatter, string $string, int &$offset = null): array|false` | `array|false` | ✓ | - |
| [`datefmt_parse()`](./builtins/intl/datefmt_parse.md) | `(object $formatter, string $string, int &$offset = null): int|float|false` | `int|float|false` | ✓ | - |
| [`datefmt_set_calendar()`](./builtins/intl/datefmt_set_calendar.md) | `(object $formatter, object|int|null $calendar): bool` | `bool` | ✓ | - |
| [`datefmt_set_lenient()`](./builtins/intl/datefmt_set_lenient.md) | `(object $formatter, bool $lenient): void` | `void` | ✓ | - |
| [`datefmt_set_pattern()`](./builtins/intl/datefmt_set_pattern.md) | `(object $formatter, string $pattern): bool` | `bool` | ✓ | - |
| [`datefmt_set_timezone()`](./builtins/intl/datefmt_set_timezone.md) | `(object $formatter, object|string|null $timezone): bool` | `bool` | ✓ | - |
| [`grapheme_extract()`](./builtins/intl/grapheme_extract.md) | `(string $haystack, int $size, int $type = GRAPHEME_EXTR_COUNT, int $offset = 0, mixed &$next = null): string|false` | `string|false` | ✓ | - |
| [`grapheme_levenshtein()`](./builtins/intl/grapheme_levenshtein.md) | `(string $string1, string $string2, int $insertion_cost = 1, int $replacement_cost = 1, int $deletion_cost = 1, string $locale = ''): int|false` | `int|false` | ✓ | - |
| [`grapheme_str_split()`](./builtins/intl/grapheme_str_split.md) | `(string $string, int $length = 1): array|false` | `array|false` | ✓ | - |
| [`grapheme_stripos()`](./builtins/intl/grapheme_stripos.md) | `(string $haystack, string $needle, int $offset = 0, string $locale = ''): int|false` | `int|false` | ✓ | - |
| [`grapheme_stristr()`](./builtins/intl/grapheme_stristr.md) | `(string $haystack, string $needle, bool $beforeNeedle = false, string $locale = ''): string|false` | `string|false` | ✓ | - |
| [`grapheme_strlen()`](./builtins/intl/grapheme_strlen.md) | `(string $string): int|false|null` | `int|false|null` | ✓ | - |
| [`grapheme_strpos()`](./builtins/intl/grapheme_strpos.md) | `(string $haystack, string $needle, int $offset = 0, string $locale = ''): int|false` | `int|false` | ✓ | - |
| [`grapheme_strripos()`](./builtins/intl/grapheme_strripos.md) | `(string $haystack, string $needle, int $offset = 0, string $locale = ''): int|false` | `int|false` | ✓ | - |
| [`grapheme_strrpos()`](./builtins/intl/grapheme_strrpos.md) | `(string $haystack, string $needle, int $offset = 0, string $locale = ''): int|false` | `int|false` | ✓ | - |
| [`grapheme_strstr()`](./builtins/intl/grapheme_strstr.md) | `(string $haystack, string $needle, bool $beforeNeedle = false, string $locale = ''): string|false` | `string|false` | ✓ | - |
| [`grapheme_substr()`](./builtins/intl/grapheme_substr.md) | `(string $string, int $offset, ?int $length = null, string $locale = ''): string|false` | `string|false` | ✓ | - |
| [`idn_to_ascii()`](./builtins/intl/idn_to_ascii.md) | `(string $domain, int $flags = IDNA_DEFAULT, int $variant = INTL_IDNA_VARIANT_UTS46, mixed &$idna_info = null): string|false` | `string|false` | ✓ | - |
| [`idn_to_utf8()`](./builtins/intl/idn_to_utf8.md) | `(string $domain, int $flags = IDNA_DEFAULT, int $variant = INTL_IDNA_VARIANT_UTS46, mixed &$idna_info = null): string|false` | `string|false` | ✓ | - |
| [`intl_error_name()`](./builtins/intl/intl_error_name.md) | `(int $errorCode): string` | `string` | ✓ | - |
| [`intl_get_error_code()`](./builtins/intl/intl_get_error_code.md) | `(): int` | `int` | ✓ | - |
| [`intl_get_error_message()`](./builtins/intl/intl_get_error_message.md) | `(): string` | `string` | ✓ | - |
| [`intl_is_failure()`](./builtins/intl/intl_is_failure.md) | `(int $errorCode): bool` | `bool` | ✓ | - |
| [`intlcal_add()`](./builtins/intl/intlcal_add.md) | `(object $calendar, int $field, int $value): bool` | `bool` | ✓ | - |
| [`intlcal_after()`](./builtins/intl/intlcal_after.md) | `(object $calendar, object $other): bool` | `bool` | ✓ | - |
| [`intlcal_before()`](./builtins/intl/intlcal_before.md) | `(object $calendar, object $other): bool` | `bool` | ✓ | - |
| [`intlcal_clear()`](./builtins/intl/intlcal_clear.md) | `(object $calendar, ?int $field = null): bool` | `bool` | ✓ | - |
| [`intlcal_create_instance()`](./builtins/intl/intlcal_create_instance.md) | `(object|string|null $timezone = null, ?string $locale = null): ?object` | `?object` | ✓ | - |
| [`intlcal_equals()`](./builtins/intl/intlcal_equals.md) | `(object $calendar, object $other): bool` | `bool` | ✓ | - |
| [`intlcal_field_difference()`](./builtins/intl/intlcal_field_difference.md) | `(object $calendar, float $timestamp, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_from_date_time()`](./builtins/intl/intlcal_from_date_time.md) | `(object|string $datetime, ?string $locale = null): ?object` | `?object` | ✓ | - |
| [`intlcal_get()`](./builtins/intl/intlcal_get.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_actual_maximum()`](./builtins/intl/intlcal_get_actual_maximum.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_actual_minimum()`](./builtins/intl/intlcal_get_actual_minimum.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_available_locales()`](./builtins/intl/intlcal_get_available_locales.md) | `(): array` | `array` | ✓ | - |
| [`intlcal_get_day_of_week_type()`](./builtins/intl/intlcal_get_day_of_week_type.md) | `(object $calendar, int $dayOfWeek): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_error_code()`](./builtins/intl/intlcal_get_error_code.md) | `(object $calendar): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_error_message()`](./builtins/intl/intlcal_get_error_message.md) | `(object $calendar): string|false` | `string|false` | ✓ | - |
| [`intlcal_get_first_day_of_week()`](./builtins/intl/intlcal_get_first_day_of_week.md) | `(object $calendar): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_greatest_minimum()`](./builtins/intl/intlcal_get_greatest_minimum.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_keyword_values_for_locale()`](./builtins/intl/intlcal_get_keyword_values_for_locale.md) | `(string $keyword, string $locale, bool $onlyCommon): object|false` | `object|false` | ✓ | - |
| [`intlcal_get_least_maximum()`](./builtins/intl/intlcal_get_least_maximum.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_locale()`](./builtins/intl/intlcal_get_locale.md) | `(object $calendar, int $type): string|false` | `string|false` | ✓ | - |
| [`intlcal_get_maximum()`](./builtins/intl/intlcal_get_maximum.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_minimal_days_in_first_week()`](./builtins/intl/intlcal_get_minimal_days_in_first_week.md) | `(object $calendar): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_minimum()`](./builtins/intl/intlcal_get_minimum.md) | `(object $calendar, int $field): int|false` | `int|false` | ✓ | - |
| [`intlcal_get_now()`](./builtins/intl/intlcal_get_now.md) | `(): float` | `float` | ✓ | - |
| [`intlcal_get_repeated_wall_time_option()`](./builtins/intl/intlcal_get_repeated_wall_time_option.md) | `(object $calendar): int` | `int` | ✓ | - |
| [`intlcal_get_skipped_wall_time_option()`](./builtins/intl/intlcal_get_skipped_wall_time_option.md) | `(object $calendar): int` | `int` | ✓ | - |
| [`intlcal_get_time()`](./builtins/intl/intlcal_get_time.md) | `(object $calendar): float|false` | `float|false` | ✓ | - |
| [`intlcal_get_time_zone()`](./builtins/intl/intlcal_get_time_zone.md) | `(object $calendar): object|false` | `object|false` | ✓ | - |
| [`intlcal_get_type()`](./builtins/intl/intlcal_get_type.md) | `(object $calendar): string` | `string` | ✓ | - |
| [`intlcal_get_weekend_transition()`](./builtins/intl/intlcal_get_weekend_transition.md) | `(object $calendar, int $dayOfWeek): int|false` | `int|false` | ✓ | - |
| [`intlcal_in_daylight_time()`](./builtins/intl/intlcal_in_daylight_time.md) | `(object $calendar): bool` | `bool` | ✓ | - |
| [`intlcal_is_equivalent_to()`](./builtins/intl/intlcal_is_equivalent_to.md) | `(object $calendar, object $other): bool` | `bool` | ✓ | - |
| [`intlcal_is_lenient()`](./builtins/intl/intlcal_is_lenient.md) | `(object $calendar): bool` | `bool` | ✓ | - |
| [`intlcal_is_set()`](./builtins/intl/intlcal_is_set.md) | `(object $calendar, int $field): bool` | `bool` | ✓ | - |
| [`intlcal_is_weekend()`](./builtins/intl/intlcal_is_weekend.md) | `(object $calendar, ?float $timestamp = null): bool` | `bool` | ✓ | - |
| [`intlcal_roll()`](./builtins/intl/intlcal_roll.md) | `(object $calendar, int $field, mixed $value): bool` | `bool` | ✓ | - |
| [`intlcal_set()`](./builtins/intl/intlcal_set.md) | `(object $calendar, int $year, int $month, int $dayOfMonth = null, int $hour = null, int $minute = null, int $second = null): bool` | `bool` | ✓ | - |
| [`intlcal_set_first_day_of_week()`](./builtins/intl/intlcal_set_first_day_of_week.md) | `(object $calendar, int $dayOfWeek): bool` | `bool` | ✓ | - |
| [`intlcal_set_lenient()`](./builtins/intl/intlcal_set_lenient.md) | `(object $calendar, bool $lenient): bool` | `bool` | ✓ | - |
| [`intlcal_set_minimal_days_in_first_week()`](./builtins/intl/intlcal_set_minimal_days_in_first_week.md) | `(object $calendar, int $days): bool` | `bool` | ✓ | - |
| [`intlcal_set_repeated_wall_time_option()`](./builtins/intl/intlcal_set_repeated_wall_time_option.md) | `(object $calendar, int $option): bool` | `bool` | ✓ | - |
| [`intlcal_set_skipped_wall_time_option()`](./builtins/intl/intlcal_set_skipped_wall_time_option.md) | `(object $calendar, int $option): bool` | `bool` | ✓ | - |
| [`intlcal_set_time()`](./builtins/intl/intlcal_set_time.md) | `(object $calendar, float $timestamp): bool` | `bool` | ✓ | - |
| [`intlcal_set_time_zone()`](./builtins/intl/intlcal_set_time_zone.md) | `(object $calendar, object|string|null $timezone): bool` | `bool` | ✓ | - |
| [`intlcal_to_date_time()`](./builtins/intl/intlcal_to_date_time.md) | `(object $calendar): object|false` | `object|false` | ✓ | - |
| [`intlgregcal_create_instance()`](./builtins/intl/intlgregcal_create_instance.md) | `(mixed $timezoneOrYear = null, mixed $localeOrMonth = null, mixed $day = null, mixed $hour = null, mixed $minute = null, mixed $second = null): ?object` | `?object` | ✓ | - |
| [`intlgregcal_get_gregorian_change()`](./builtins/intl/intlgregcal_get_gregorian_change.md) | `(object $calendar): float` | `float` | ✓ | - |
| [`intlgregcal_is_leap_year()`](./builtins/intl/intlgregcal_is_leap_year.md) | `(object $calendar, int $year): bool` | `bool` | ✓ | - |
| [`intlgregcal_set_gregorian_change()`](./builtins/intl/intlgregcal_set_gregorian_change.md) | `(object $calendar, float $timestamp): bool` | `bool` | ✓ | - |
| [`intltz_count_equivalent_ids()`](./builtins/intl/intltz_count_equivalent_ids.md) | `(string $timezoneId): int|false` | `int|false` | ✓ | - |
| [`intltz_create_default()`](./builtins/intl/intltz_create_default.md) | `(): object` | `object` | ✓ | - |
| [`intltz_create_enumeration()`](./builtins/intl/intltz_create_enumeration.md) | `(string|int|null $countryOrRawOffset = null): object|false` | `object|false` | ✓ | - |
| [`intltz_create_time_zone()`](./builtins/intl/intltz_create_time_zone.md) | `(string $timezoneId): ?object` | `?object` | ✓ | - |
| [`intltz_create_time_zone_id_enumeration()`](./builtins/intl/intltz_create_time_zone_id_enumeration.md) | `(int $type, ?string $region = null, ?int $rawOffset = null): object|false` | `object|false` | ✓ | - |
| [`intltz_from_date_time_zone()`](./builtins/intl/intltz_from_date_time_zone.md) | `(object $timezone): ?object` | `?object` | ✓ | - |
| [`intltz_get_canonical_id()`](./builtins/intl/intltz_get_canonical_id.md) | `(string $timezoneId, mixed &$isSystemId = null): string|false` | `string|false` | ✓ | - |
| [`intltz_get_display_name()`](./builtins/intl/intltz_get_display_name.md) | `(object $timezone, bool $dst = false, int $style = IntlTimeZone::DISPLAY_LONG, ?string $locale = null): string|false` | `string|false` | ✓ | - |
| [`intltz_get_dst_savings()`](./builtins/intl/intltz_get_dst_savings.md) | `(object $timezone): int` | `int` | ✓ | - |
| [`intltz_get_equivalent_id()`](./builtins/intl/intltz_get_equivalent_id.md) | `(string $timezoneId, int $offset): string|false` | `string|false` | ✓ | - |
| [`intltz_get_error_code()`](./builtins/intl/intltz_get_error_code.md) | `(object $timezone): int|false` | `int|false` | ✓ | - |
| [`intltz_get_error_message()`](./builtins/intl/intltz_get_error_message.md) | `(object $timezone): string|false` | `string|false` | ✓ | - |
| [`intltz_get_gmt()`](./builtins/intl/intltz_get_gmt.md) | `(): object` | `object` | ✓ | - |
| [`intltz_get_iana_id()`](./builtins/intl/intltz_get_iana_id.md) | `(string $timezoneId): string|false` | `string|false` | ✓ | - |
| [`intltz_get_id()`](./builtins/intl/intltz_get_id.md) | `(object $timezone): string|false` | `string|false` | ✓ | - |
| [`intltz_get_id_for_windows_id()`](./builtins/intl/intltz_get_id_for_windows_id.md) | `(string $timezoneId, ?string $region = null): string|false` | `string|false` | ✓ | - |
| [`intltz_get_offset()`](./builtins/intl/intltz_get_offset.md) | `(object $timezone, float $timestamp, bool $local, mixed &$rawOffset, mixed &$dstOffset): bool` | `bool` | ✓ | - |
| [`intltz_get_raw_offset()`](./builtins/intl/intltz_get_raw_offset.md) | `(object $timezone): int` | `int` | ✓ | - |
| [`intltz_get_region()`](./builtins/intl/intltz_get_region.md) | `(string $timezoneId): string|false` | `string|false` | ✓ | - |
| [`intltz_get_tz_data_version()`](./builtins/intl/intltz_get_tz_data_version.md) | `(): string|false` | `string|false` | ✓ | - |
| [`intltz_get_unknown()`](./builtins/intl/intltz_get_unknown.md) | `(): object` | `object` | ✓ | - |
| [`intltz_get_windows_id()`](./builtins/intl/intltz_get_windows_id.md) | `(string $timezoneId): string|false` | `string|false` | ✓ | - |
| [`intltz_has_same_rules()`](./builtins/intl/intltz_has_same_rules.md) | `(object $timezone, object $other): bool` | `bool` | ✓ | - |
| [`intltz_to_date_time_zone()`](./builtins/intl/intltz_to_date_time_zone.md) | `(object $timezone): object|false` | `object|false` | ✓ | - |
| [`intltz_use_daylight_time()`](./builtins/intl/intltz_use_daylight_time.md) | `(object $timezone): bool` | `bool` | ✓ | - |
| [`locale_accept_from_http()`](./builtins/intl/locale_accept_from_http.md) | `(string $header): string|false` | `string|false` | ✓ | - |
| [`locale_add_likely_subtags()`](./builtins/intl/locale_add_likely_subtags.md) | `(string $locale): string|false` | `string|false` | ✓ | - |
| [`locale_canonicalize()`](./builtins/intl/locale_canonicalize.md) | `(string $locale): ?string` | `?string` | ✓ | - |
| [`locale_compose()`](./builtins/intl/locale_compose.md) | `(array $subtags): string|false` | `string|false` | ✓ | - |
| [`locale_filter_matches()`](./builtins/intl/locale_filter_matches.md) | `(string $languageTag, string $locale, bool $canonicalize = false): ?bool` | `?bool` | ✓ | - |
| [`locale_get_all_variants()`](./builtins/intl/locale_get_all_variants.md) | `(string $locale): ?array` | `?array` | ✓ | - |
| [`locale_get_default()`](./builtins/intl/locale_get_default.md) | `(): string` | `string` | ✓ | - |
| [`locale_get_display_language()`](./builtins/intl/locale_get_display_language.md) | `(string $locale, ?string $displayLocale = null): string|false` | `string|false` | ✓ | - |
| [`locale_get_display_name()`](./builtins/intl/locale_get_display_name.md) | `(string $locale, ?string $displayLocale = null): string|false` | `string|false` | ✓ | - |
| [`locale_get_display_region()`](./builtins/intl/locale_get_display_region.md) | `(string $locale, ?string $displayLocale = null): string|false` | `string|false` | ✓ | - |
| [`locale_get_display_script()`](./builtins/intl/locale_get_display_script.md) | `(string $locale, ?string $displayLocale = null): string|false` | `string|false` | ✓ | - |
| [`locale_get_display_variant()`](./builtins/intl/locale_get_display_variant.md) | `(string $locale, ?string $displayLocale = null): string|false` | `string|false` | ✓ | - |
| [`locale_get_keywords()`](./builtins/intl/locale_get_keywords.md) | `(string $locale): array|false|null` | `array|false|null` | ✓ | - |
| [`locale_get_primary_language()`](./builtins/intl/locale_get_primary_language.md) | `(string $locale): ?string` | `?string` | ✓ | - |
| [`locale_get_region()`](./builtins/intl/locale_get_region.md) | `(string $locale): ?string` | `?string` | ✓ | - |
| [`locale_get_script()`](./builtins/intl/locale_get_script.md) | `(string $locale): ?string` | `?string` | ✓ | - |
| [`locale_is_right_to_left()`](./builtins/intl/locale_is_right_to_left.md) | `(string $locale): bool` | `bool` | ✓ | - |
| [`locale_lookup()`](./builtins/intl/locale_lookup.md) | `(array $languageTag, string $locale, bool $canonicalize = false, ?string $defaultLocale = null): ?string` | `?string` | ✓ | - |
| [`locale_minimize_subtags()`](./builtins/intl/locale_minimize_subtags.md) | `(string $locale): string|false` | `string|false` | ✓ | - |
| [`locale_parse()`](./builtins/intl/locale_parse.md) | `(string $locale): ?array` | `?array` | ✓ | - |
| [`locale_set_default()`](./builtins/intl/locale_set_default.md) | `(string $locale): bool` | `bool` | ✓ | - |
| [`msgfmt_create()`](./builtins/intl/msgfmt_create.md) | `(string $locale, string $pattern): ?object` | `?object` | ✓ | - |
| [`msgfmt_format()`](./builtins/intl/msgfmt_format.md) | `(object $formatter, array $values): string|false` | `string|false` | ✓ | - |
| [`msgfmt_format_message()`](./builtins/intl/msgfmt_format_message.md) | `(string $locale, string $pattern, array $values): string|false` | `string|false` | ✓ | - |
| [`msgfmt_get_error_code()`](./builtins/intl/msgfmt_get_error_code.md) | `(object $formatter): int` | `int` | ✓ | - |
| [`msgfmt_get_error_message()`](./builtins/intl/msgfmt_get_error_message.md) | `(object $formatter): string` | `string` | ✓ | - |
| [`msgfmt_get_locale()`](./builtins/intl/msgfmt_get_locale.md) | `(object $formatter): string` | `string` | ✓ | - |
| [`msgfmt_get_pattern()`](./builtins/intl/msgfmt_get_pattern.md) | `(object $formatter): string|false` | `string|false` | ✓ | - |
| [`msgfmt_parse()`](./builtins/intl/msgfmt_parse.md) | `(object $formatter, string $string): array|false` | `array|false` | ✓ | - |
| [`msgfmt_parse_message()`](./builtins/intl/msgfmt_parse_message.md) | `(string $locale, string $pattern, string $message): array|false` | `array|false` | ✓ | - |
| [`msgfmt_set_pattern()`](./builtins/intl/msgfmt_set_pattern.md) | `(object $formatter, string $pattern): bool` | `bool` | ✓ | - |
| [`normalizer_get_raw_decomposition()`](./builtins/intl/normalizer_get_raw_decomposition.md) | `(string $string, int $form = Normalizer::FORM_C): ?string` | `?string` | ✓ | - |
| [`normalizer_is_normalized()`](./builtins/intl/normalizer_is_normalized.md) | `(string $string, int $form = Normalizer::FORM_C): bool` | `bool` | ✓ | - |
| [`normalizer_normalize()`](./builtins/intl/normalizer_normalize.md) | `(string $string, int $form = Normalizer::FORM_C): string|false` | `string|false` | ✓ | - |
| [`numfmt_create()`](./builtins/intl/numfmt_create.md) | `(string $locale, int $style, ?string $pattern = null): ?object` | `?object` | ✓ | - |
| [`numfmt_format()`](./builtins/intl/numfmt_format.md) | `(object $formatter, int|float $num, int $type = NumberFormatter::TYPE_DEFAULT): string|false` | `string|false` | ✓ | - |
| [`numfmt_format_currency()`](./builtins/intl/numfmt_format_currency.md) | `(object $formatter, float $amount, string $currency): string|false` | `string|false` | ✓ | - |
| [`numfmt_get_attribute()`](./builtins/intl/numfmt_get_attribute.md) | `(object $formatter, int $attribute): int|float|false` | `int|float|false` | ✓ | - |
| [`numfmt_get_error_code()`](./builtins/intl/numfmt_get_error_code.md) | `(object $formatter): int` | `int` | ✓ | - |
| [`numfmt_get_error_message()`](./builtins/intl/numfmt_get_error_message.md) | `(object $formatter): string` | `string` | ✓ | - |
| [`numfmt_get_locale()`](./builtins/intl/numfmt_get_locale.md) | `(object $formatter, int $type = 0): string|false` | `string|false` | ✓ | - |
| [`numfmt_get_pattern()`](./builtins/intl/numfmt_get_pattern.md) | `(object $formatter): string|false` | `string|false` | ✓ | - |
| [`numfmt_get_symbol()`](./builtins/intl/numfmt_get_symbol.md) | `(object $formatter, int $symbol): string|false` | `string|false` | ✓ | - |
| [`numfmt_get_text_attribute()`](./builtins/intl/numfmt_get_text_attribute.md) | `(object $formatter, int $attribute): string|false` | `string|false` | ✓ | - |
| [`numfmt_parse()`](./builtins/intl/numfmt_parse.md) | `(object $formatter, string $string, int $type = NumberFormatter::TYPE_DOUBLE, int &$offset = null): int|float|false` | `int|float|false` | ✓ | - |
| [`numfmt_parse_currency()`](./builtins/intl/numfmt_parse_currency.md) | `(object $formatter, string $string, mixed &$currency, int &$offset = null): float|false` | `float|false` | ✓ | - |
| [`numfmt_set_attribute()`](./builtins/intl/numfmt_set_attribute.md) | `(object $formatter, int $attribute, int|float $value): bool` | `bool` | ✓ | - |
| [`numfmt_set_pattern()`](./builtins/intl/numfmt_set_pattern.md) | `(object $formatter, string $pattern): bool` | `bool` | ✓ | - |
| [`numfmt_set_symbol()`](./builtins/intl/numfmt_set_symbol.md) | `(object $formatter, int $symbol, string $value): bool` | `bool` | ✓ | - |
| [`numfmt_set_text_attribute()`](./builtins/intl/numfmt_set_text_attribute.md) | `(object $formatter, int $attribute, string $value): bool` | `bool` | ✓ | - |
| [`resourcebundle_count()`](./builtins/intl/resourcebundle_count.md) | `(object $bundle): int` | `int` | ✓ | - |
| [`resourcebundle_create()`](./builtins/intl/resourcebundle_create.md) | `(?string $locale, ?string $bundle, bool $fallback = true): ?object` | `?object` | ✓ | - |
| [`resourcebundle_get()`](./builtins/intl/resourcebundle_get.md) | `(object $bundle, string|int $index, bool $fallback = true): object|array|string|int|null` | `object|array|string|int|null` | ✓ | - |
| [`resourcebundle_get_error_code()`](./builtins/intl/resourcebundle_get_error_code.md) | `(object $bundle): int` | `int` | ✓ | - |
| [`resourcebundle_get_error_message()`](./builtins/intl/resourcebundle_get_error_message.md) | `(object $bundle): string` | `string` | ✓ | - |
| [`resourcebundle_locales()`](./builtins/intl/resourcebundle_locales.md) | `(string $bundle): array|false` | `array|false` | ✓ | - |
| [`transliterator_create()`](./builtins/intl/transliterator_create.md) | `(string $id, int $direction = Transliterator::FORWARD): ?object` | `?object` | ✓ | - |
| [`transliterator_create_from_rules()`](./builtins/intl/transliterator_create_from_rules.md) | `(string $rules, int $direction = Transliterator::FORWARD): ?object` | `?object` | ✓ | - |
| [`transliterator_create_inverse()`](./builtins/intl/transliterator_create_inverse.md) | `(object $transliterator): ?object` | `?object` | ✓ | - |
| [`transliterator_get_error_code()`](./builtins/intl/transliterator_get_error_code.md) | `(object $transliterator): int` | `int` | ✓ | - |
| [`transliterator_get_error_message()`](./builtins/intl/transliterator_get_error_message.md) | `(object $transliterator): string` | `string` | ✓ | - |
| [`transliterator_list_ids()`](./builtins/intl/transliterator_list_ids.md) | `(): array|false` | `array|false` | ✓ | - |
| [`transliterator_transliterate()`](./builtins/intl/transliterator_transliterate.md) | `(mixed $transliterator, string $string, int $start = 0, int $end = -1): string|false` | `string|false` | ✓ | - |
| [`json_decode()`](./builtins/json/json_decode.md) | `(string $json, ?bool $associative = null, int $depth = 512, int $flags = 0): mixed` | `mixed` | ✓ | ✓ |
| [`json_encode()`](./builtins/json/json_encode.md) | `(mixed $value, int $flags = 0, int $depth = 512): string` | `string` | ✓ | ✓ |
| [`json_last_error()`](./builtins/json/json_last_error.md) | `(): int` | `int` | ✓ | ✓ |
| [`json_last_error_msg()`](./builtins/json/json_last_error_msg.md) | `(): string` | `string` | ✓ | ✓ |
| [`json_validate()`](./builtins/json/json_validate.md) | `(string $json, int $depth = 512, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`abs()`](./builtins/math/abs.md) | `(int $num): mixed` | `mixed` | ✓ | ✓ |
| [`acos()`](./builtins/math/acos.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`acosh()`](./builtins/math/acosh.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`asin()`](./builtins/math/asin.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`asinh()`](./builtins/math/asinh.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`atan()`](./builtins/math/atan.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`atan2()`](./builtins/math/atan2.md) | `(float $y, float $x): float` | `float` | ✓ | ✓ |
| [`atanh()`](./builtins/math/atanh.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`base_convert()`](./builtins/math/base_convert.md) | `(string $num, int $from_base, int $to_base): string` | `string` | ✓ | ✓ |
| [`bcadd()`](./builtins/math/bcadd.md) | `(string $num1, string $num2, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcceil()`](./builtins/math/bcceil.md) | `(string $num): string` | `string` | ✓ | ✓ |
| [`bccomp()`](./builtins/math/bccomp.md) | `(string $num1, string $num2, ?int $scale = null): int` | `int` | ✓ | ✓ |
| [`bcdiv()`](./builtins/math/bcdiv.md) | `(string $num1, string $num2, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcdivmod()`](./builtins/math/bcdivmod.md) | `(string $num1, string $num2, ?int $scale = null): array` | `array` | ✓ | ✓ |
| [`bcfloor()`](./builtins/math/bcfloor.md) | `(string $num): string` | `string` | ✓ | ✓ |
| [`bcmod()`](./builtins/math/bcmod.md) | `(string $num1, string $num2, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcmul()`](./builtins/math/bcmul.md) | `(string $num1, string $num2, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcpow()`](./builtins/math/bcpow.md) | `(string $num, string $exponent, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcpowmod()`](./builtins/math/bcpowmod.md) | `(string $num, string $exponent, string $modulus, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcround()`](./builtins/math/bcround.md) | `(string $num, int $precision = 0, int $mode = 1): string` | `string` | ✓ | ✓ |
| [`bcscale()`](./builtins/math/bcscale.md) | `(?int $scale = null): int` | `int` | ✓ | ✓ |
| [`bcsqrt()`](./builtins/math/bcsqrt.md) | `(string $num, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bcsub()`](./builtins/math/bcsub.md) | `(string $num1, string $num2, ?int $scale = null): string` | `string` | ✓ | ✓ |
| [`bindec()`](./builtins/math/bindec.md) | `(string $binary_string): mixed` | `mixed` | ✓ | - |
| [`ceil()`](./builtins/math/ceil.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`clamp()`](./builtins/math/clamp.md) | `(int $value, int $min, int $max): mixed` | `mixed` | ✓ | ✓ |
| [`cos()`](./builtins/math/cos.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`cosh()`](./builtins/math/cosh.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`decbin()`](./builtins/math/decbin.md) | `(int $num): string` | `string` | ✓ | - |
| [`dechex()`](./builtins/math/dechex.md) | `(int $num): string` | `string` | ✓ | - |
| [`decoct()`](./builtins/math/decoct.md) | `(int $num): string` | `string` | ✓ | - |
| [`deg2rad()`](./builtins/math/deg2rad.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`exp()`](./builtins/math/exp.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`expm1()`](./builtins/math/expm1.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`fdiv()`](./builtins/math/fdiv.md) | `(float $num1, float $num2): float` | `float` | ✓ | ✓ |
| [`floor()`](./builtins/math/floor.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`fmod()`](./builtins/math/fmod.md) | `(float $num1, float $num2): float` | `float` | ✓ | ✓ |
| [`fpow()`](./builtins/math/fpow.md) | `(float $num, float $exponent): float` | `float` | ✓ | ✓ |
| [`getrandmax()`](./builtins/math/getrandmax.md) | `(): int` | `int` | ✓ | - |
| [`gmp_abs()`](./builtins/math/gmp_abs.md) | `(object|string|int $num): object` | `object` | ✓ | ✓ |
| [`gmp_add()`](./builtins/math/gmp_add.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_and()`](./builtins/math/gmp_and.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_binomial()`](./builtins/math/gmp_binomial.md) | `(object|string|int $num, int $k): object` | `object` | ✓ | ✓ |
| [`gmp_clrbit()`](./builtins/math/gmp_clrbit.md) | `(object $num, int $index): void` | `void` | ✓ | ✓ |
| [`gmp_cmp()`](./builtins/math/gmp_cmp.md) | `(object|string|int $num1, object|string|int $num2): int` | `int` | ✓ | ✓ |
| [`gmp_com()`](./builtins/math/gmp_com.md) | `(object|string|int $num): object` | `object` | ✓ | ✓ |
| [`gmp_div()`](./builtins/math/gmp_div.md) | `(object|string|int $num1, object|string|int $num2, int $rounding_mode = 0): object` | `object` | ✓ | ✓ |
| [`gmp_div_q()`](./builtins/math/gmp_div_q.md) | `(object|string|int $num1, object|string|int $num2, int $rounding_mode = 0): object` | `object` | ✓ | ✓ |
| [`gmp_div_qr()`](./builtins/math/gmp_div_qr.md) | `(object|string|int $num1, object|string|int $num2, int $rounding_mode = 0): array` | `array` | ✓ | ✓ |
| [`gmp_div_r()`](./builtins/math/gmp_div_r.md) | `(object|string|int $num1, object|string|int $num2, int $rounding_mode = 0): object` | `object` | ✓ | ✓ |
| [`gmp_divexact()`](./builtins/math/gmp_divexact.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_export()`](./builtins/math/gmp_export.md) | `(object|string|int $num, int $word_size = 1, int $flags = 17): string` | `string` | ✓ | ✓ |
| [`gmp_fact()`](./builtins/math/gmp_fact.md) | `(object|string|int $num): object` | `object` | ✓ | ✓ |
| [`gmp_gcd()`](./builtins/math/gmp_gcd.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_gcdext()`](./builtins/math/gmp_gcdext.md) | `(object|string|int $num1, object|string|int $num2): array` | `array` | ✓ | ✓ |
| [`gmp_hamdist()`](./builtins/math/gmp_hamdist.md) | `(object|string|int $num1, object|string|int $num2): int` | `int` | ✓ | ✓ |
| [`gmp_import()`](./builtins/math/gmp_import.md) | `(string $data, int $word_size = 1, int $flags = 17): object` | `object` | ✓ | ✓ |
| [`gmp_init()`](./builtins/math/gmp_init.md) | `(string|int $num, int $base = 0): object` | `object` | ✓ | ✓ |
| [`gmp_intval()`](./builtins/math/gmp_intval.md) | `(object|string|int $num): int` | `int` | ✓ | ✓ |
| [`gmp_invert()`](./builtins/math/gmp_invert.md) | `(object|string|int $num1, object|string|int $num2): object|false` | `object|false` | ✓ | ✓ |
| [`gmp_jacobi()`](./builtins/math/gmp_jacobi.md) | `(object|string|int $num1, object|string|int $num2): int` | `int` | ✓ | ✓ |
| [`gmp_kronecker()`](./builtins/math/gmp_kronecker.md) | `(object|string|int $num1, object|string|int $num2): int` | `int` | ✓ | ✓ |
| [`gmp_lcm()`](./builtins/math/gmp_lcm.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_legendre()`](./builtins/math/gmp_legendre.md) | `(object|string|int $num1, object|string|int $num2): int` | `int` | ✓ | ✓ |
| [`gmp_mod()`](./builtins/math/gmp_mod.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_mul()`](./builtins/math/gmp_mul.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_neg()`](./builtins/math/gmp_neg.md) | `(object|string|int $num): object` | `object` | ✓ | ✓ |
| [`gmp_nextprime()`](./builtins/math/gmp_nextprime.md) | `(object|string|int $num): object` | `object` | ✓ | ✓ |
| [`gmp_or()`](./builtins/math/gmp_or.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_perfect_power()`](./builtins/math/gmp_perfect_power.md) | `(object|string|int $num): bool` | `bool` | ✓ | ✓ |
| [`gmp_perfect_square()`](./builtins/math/gmp_perfect_square.md) | `(object|string|int $num): bool` | `bool` | ✓ | ✓ |
| [`gmp_popcount()`](./builtins/math/gmp_popcount.md) | `(object|string|int $num): int` | `int` | ✓ | ✓ |
| [`gmp_pow()`](./builtins/math/gmp_pow.md) | `(object|string|int $num, int $exponent): object` | `object` | ✓ | ✓ |
| [`gmp_powm()`](./builtins/math/gmp_powm.md) | `(object|string|int $num, object|string|int $exponent, object|string|int $modulus): object` | `object` | ✓ | ✓ |
| [`gmp_powm_sec()`](./builtins/math/gmp_powm_sec.md) | `(object|string|int $num, object|string|int $exponent, object|string|int $modulus): object` | `object` | ✓ | ✓ |
| [`gmp_prevprime()`](./builtins/math/gmp_prevprime.md) | `(object|string|int $num, bool &$definitely_prime = null): object` | `object` | ✓ | ✓ |
| [`gmp_prob_prime()`](./builtins/math/gmp_prob_prime.md) | `(object|string|int $num, int $repetitions = 10): int` | `int` | ✓ | ✓ |
| [`gmp_random_bits()`](./builtins/math/gmp_random_bits.md) | `(int $bits): object` | `object` | ✓ | ✓ |
| [`gmp_random_range()`](./builtins/math/gmp_random_range.md) | `(object|string|int $min, object|string|int $max): object` | `object` | ✓ | ✓ |
| [`gmp_random_seed()`](./builtins/math/gmp_random_seed.md) | `(object|string|int $seed): void` | `void` | ✓ | ✓ |
| [`gmp_root()`](./builtins/math/gmp_root.md) | `(object|string|int $num, int $nth): object` | `object` | ✓ | ✓ |
| [`gmp_rootrem()`](./builtins/math/gmp_rootrem.md) | `(object|string|int $num, int $nth): array` | `array` | ✓ | ✓ |
| [`gmp_scan0()`](./builtins/math/gmp_scan0.md) | `(object|string|int $num1, int $start): int` | `int` | ✓ | ✓ |
| [`gmp_scan1()`](./builtins/math/gmp_scan1.md) | `(object|string|int $num1, int $start): int` | `int` | ✓ | ✓ |
| [`gmp_setbit()`](./builtins/math/gmp_setbit.md) | `(object $num, int $index, bool $value = true): void` | `void` | ✓ | ✓ |
| [`gmp_sign()`](./builtins/math/gmp_sign.md) | `(object|string|int $num): int` | `int` | ✓ | ✓ |
| [`gmp_sqrt()`](./builtins/math/gmp_sqrt.md) | `(object|string|int $num): object` | `object` | ✓ | ✓ |
| [`gmp_sqrtrem()`](./builtins/math/gmp_sqrtrem.md) | `(object|string|int $num): array` | `array` | ✓ | ✓ |
| [`gmp_strval()`](./builtins/math/gmp_strval.md) | `(object|string|int $num, int $base = 10): string` | `string` | ✓ | ✓ |
| [`gmp_sub()`](./builtins/math/gmp_sub.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`gmp_testbit()`](./builtins/math/gmp_testbit.md) | `(object|string|int $num, int $index): bool` | `bool` | ✓ | ✓ |
| [`gmp_xor()`](./builtins/math/gmp_xor.md) | `(object|string|int $num1, object|string|int $num2): object` | `object` | ✓ | ✓ |
| [`hexdec()`](./builtins/math/hexdec.md) | `(string $hex_string): mixed` | `mixed` | ✓ | - |
| [`hypot()`](./builtins/math/hypot.md) | `(float $x, float $y): float` | `float` | ✓ | ✓ |
| [`intdiv()`](./builtins/math/intdiv.md) | `(int $num1, int $num2): int` | `int` | ✓ | ✓ |
| [`is_finite()`](./builtins/math/is_finite.md) | `(float $num): bool` | `bool` | ✓ | ✓ |
| [`is_infinite()`](./builtins/math/is_infinite.md) | `(float $num): bool` | `bool` | ✓ | ✓ |
| [`is_nan()`](./builtins/math/is_nan.md) | `(float $num): bool` | `bool` | ✓ | ✓ |
| [`lcg_value()`](./builtins/math/lcg_value.md) | `(): float` | `float` | ✓ | - |
| [`log()`](./builtins/math/log.md) | `(float $num, float $base = 2.718281828459045): float` | `float` | ✓ | ✓ |
| [`log10()`](./builtins/math/log10.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`log1p()`](./builtins/math/log1p.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`log2()`](./builtins/math/log2.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`max()`](./builtins/math/max.md) | `(mixed $value, ...$values): mixed` | `mixed` | ✓ | ✓ |
| [`min()`](./builtins/math/min.md) | `(mixed $value, ...$values): mixed` | `mixed` | ✓ | ✓ |
| [`mt_getrandmax()`](./builtins/math/mt_getrandmax.md) | `(): int` | `int` | ✓ | - |
| [`mt_rand()`](./builtins/math/mt_rand.md) | `(int $min, int $max): int` | `int` | ✓ | ✓ |
| [`mt_srand()`](./builtins/math/mt_srand.md) | `(?int $seed = null, int $mode = 0): void` | `void` | ✓ | - |
| [`octdec()`](./builtins/math/octdec.md) | `(string $octal_string): mixed` | `mixed` | ✓ | - |
| [`pi()`](./builtins/math/pi.md) | `(): float` | `float` | ✓ | ✓ |
| [`pow()`](./builtins/math/pow.md) | `(float $num, float $exponent): float` | `float` | ✓ | ✓ |
| [`rad2deg()`](./builtins/math/rad2deg.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`rand()`](./builtins/math/rand.md) | `(int $min, int $max): int` | `int` | ✓ | ✓ |
| [`random_bytes()`](./builtins/math/random_bytes.md) | `(int $length): string` | `string` | ✓ | - |
| [`random_int()`](./builtins/math/random_int.md) | `(int $min, int $max): int` | `int` | ✓ | ✓ |
| [`round()`](./builtins/math/round.md) | `(float $num, int $precision = 0, int $mode = 1): float` | `float` | ✓ | ✓ |
| [`sin()`](./builtins/math/sin.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`sinh()`](./builtins/math/sinh.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`sqrt()`](./builtins/math/sqrt.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`srand()`](./builtins/math/srand.md) | `(?int $seed = null, int $mode = 0): void` | `void` | ✓ | - |
| [`tan()`](./builtins/math/tan.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`tanh()`](./builtins/math/tanh.md) | `(float $num): float` | `float` | ✓ | ✓ |
| [`clone()`](./builtins/misc/clone.md) | `(object $object, array $withProperties = []): object` | `object` | ✓ | ✓ |
| [`constant()`](./builtins/misc/constant.md) | `(string $name): mixed` | `mixed` | ✓ | ✓ |
| [`debug_backtrace()`](./builtins/misc/debug_backtrace.md) | `(int $options = 1, int $limit = 0): array` | `array` | ✓ | ✓ |
| [`debug_print_backtrace()`](./builtins/misc/debug_print_backtrace.md) | `(int $options = 0, int $limit = 0): void` | `void` | ✓ | ✓ |
| [`define()`](./builtins/misc/define.md) | `(string $constant_name, mixed $value, bool $case_insensitive = false): bool` | `bool` | ✓ | ✓ |
| [`defined()`](./builtins/misc/defined.md) | `(string $constant_name): bool` | `bool` | ✓ | ✓ |
| [`empty()`](./builtins/misc/empty.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`error_reporting()`](./builtins/misc/error_reporting.md) | `(mixed $error_level = null): int` | `int` | ✓ | ✓ |
| [`extension_loaded()`](./builtins/misc/extension_loaded.md) | `(string $extension): bool` | `bool` | ✓ | ✓ |
| [`func_get_arg()`](./builtins/misc/func_get_arg.md) | `(int $position): mixed` | `mixed` | ✓ | ✓ |
| [`func_get_args()`](./builtins/misc/func_get_args.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`func_num_args()`](./builtins/misc/func_num_args.md) | `(): int` | `int` | ✓ | ✓ |
| [`gc_collect_cycles()`](./builtins/misc/gc_collect_cycles.md) | `(): int` | `int` | ✓ | ✓ |
| [`gc_disable()`](./builtins/misc/gc_disable.md) | `(): void` | `void` | ✓ | ✓ |
| [`gc_enable()`](./builtins/misc/gc_enable.md) | `(): void` | `void` | ✓ | ✓ |
| [`gc_enabled()`](./builtins/misc/gc_enabled.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`gc_mem_caches()`](./builtins/misc/gc_mem_caches.md) | `(): int` | `int` | ✓ | ✓ |
| [`gc_status()`](./builtins/misc/gc_status.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`get_defined_constants()`](./builtins/misc/get_defined_constants.md) | `(bool $categorize = false): array` | `array` | ✓ | ✓ |
| [`get_defined_functions()`](./builtins/misc/get_defined_functions.md) | `(bool $exclude_disabled = true): array` | `array` | ✓ | ✓ |
| [`get_defined_vars()`](./builtins/misc/get_defined_vars.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_error_handler()`](./builtins/misc/get_error_handler.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`get_exception_handler()`](./builtins/misc/get_exception_handler.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`get_extension_funcs()`](./builtins/misc/get_extension_funcs.md) | `(string $extension): mixed` | `mixed` | ✓ | ✓ |
| [`get_included_files()`](./builtins/misc/get_included_files.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_loaded_extensions()`](./builtins/misc/get_loaded_extensions.md) | `(bool $zend_extensions = false): array` | `array` | ✓ | ✓ |
| [`get_mangled_object_vars()`](./builtins/misc/get_mangled_object_vars.md) | `(mixed $object): array` | `array` | ✓ | ✓ |
| [`get_required_files()`](./builtins/misc/get_required_files.md) | `(): array` | `array` | ✓ | ✓ |
| [`get_resources()`](./builtins/misc/get_resources.md) | `(mixed $type = null): array` | `array` | ✓ | ✓ |
| [`getmypid()`](./builtins/misc/getmypid.md) | `(): int` | `int` | ✓ | ✓ |
| [`header()`](./builtins/misc/header.md) | `(string $header, bool $replace = true, int $response_code = 0): void` | `void` | ✓ | ✓ |
| [`http_response_code()`](./builtins/misc/http_response_code.md) | `(int $response_code = 0): int` | `int` | ✓ | ✓ |
| [`ini_restore()`](./builtins/misc/ini_restore.md) | `(string $option): void` | `void` | ✓ | - |
| [`isset()`](./builtins/misc/isset.md) | `(mixed $var, ...$vars): bool` | `bool` | ✓ | ✓ |
| [`memory_get_allocations()`](./builtins/misc/memory_get_allocations.md) | `(): int` | `int` | ✓ | ✓ |
| [`memory_get_frees()`](./builtins/misc/memory_get_frees.md) | `(): int` | `int` | ✓ | ✓ |
| [`memory_get_peak_usage()`](./builtins/misc/memory_get_peak_usage.md) | `(bool $real_usage = false): int` | `int` | ✓ | ✓ |
| [`memory_get_usage()`](./builtins/misc/memory_get_usage.md) | `(bool $real_usage = false): int` | `int` | ✓ | ✓ |
| [`memory_reset_peak_usage()`](./builtins/misc/memory_reset_peak_usage.md) | `(): void` | `void` | ✓ | ✓ |
| [`opcache_compile_file()`](./builtins/misc/opcache_compile_file.md) | `(mixed $filename): bool` | `bool` | ✓ | ✓ |
| [`opcache_get_configuration()`](./builtins/misc/opcache_get_configuration.md) | `(): array|false` | `array|false` | ✓ | ✓ |
| [`opcache_get_status()`](./builtins/misc/opcache_get_status.md) | `(mixed $include_scripts = true): mixed` | `mixed` | ✓ | ✓ |
| [`opcache_invalidate()`](./builtins/misc/opcache_invalidate.md) | `(mixed $filename, mixed $force = false): bool` | `bool` | ✓ | ✓ |
| [`opcache_is_script_cached()`](./builtins/misc/opcache_is_script_cached.md) | `(mixed $filename): bool` | `bool` | ✓ | ✓ |
| [`opcache_is_script_cached_in_file_cache()`](./builtins/misc/opcache_is_script_cached_in_file_cache.md) | `(mixed $filename): bool` | `bool` | ✓ | ✓ |
| [`opcache_jit_blacklist()`](./builtins/misc/opcache_jit_blacklist.md) | `(mixed $closure): void` | `void` | ✓ | ✓ |
| [`opcache_reset()`](./builtins/misc/opcache_reset.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`pcntl_alarm()`](./builtins/misc/pcntl_alarm.md) | `(int $seconds): int` | `int` | ✓ | ✓ |
| [`pcntl_async_signals()`](./builtins/misc/pcntl_async_signals.md) | `(bool $enable = null): bool` | `bool` | ✓ | ✓ |
| [`pcntl_daemon()`](./builtins/misc/pcntl_daemon.md) | `(bool $no_chdir = false, bool $no_close = false): bool` | `bool` | ✓ | ✓ |
| [`pcntl_errno()`](./builtins/misc/pcntl_errno.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_exec()`](./builtins/misc/pcntl_exec.md) | `(string $path, mixed $args = [], mixed $env_vars = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_fork()`](./builtins/misc/pcntl_fork.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_get_last_error()`](./builtins/misc/pcntl_get_last_error.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_getcpu()`](./builtins/misc/pcntl_getcpu.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_getcpuaffinity()`](./builtins/misc/pcntl_getcpuaffinity.md) | `(int $process_id = null): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_getpriority()`](./builtins/misc/pcntl_getpriority.md) | `(int $process_id = null, int $mode = 0): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_getqos_class()`](./builtins/misc/pcntl_getqos_class.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_setcpuaffinity()`](./builtins/misc/pcntl_setcpuaffinity.md) | `(int $process_id = null, mixed $cpu_ids = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_setns()`](./builtins/misc/pcntl_setns.md) | `(int $process_id = null, int $nstype = 1073741824): bool` | `bool` | ✓ | ✓ |
| [`pcntl_setpriority()`](./builtins/misc/pcntl_setpriority.md) | `(int $priority, int $process_id = null, int $mode = 0): bool` | `bool` | ✓ | ✓ |
| [`pcntl_setqos_class()`](./builtins/misc/pcntl_setqos_class.md) | `(mixed $qos_class): void` | `void` | ✓ | ✓ |
| [`pcntl_signal()`](./builtins/misc/pcntl_signal.md) | `(int $signal, mixed $handler, ?bool $restart_syscalls = null): bool` | `bool` | ✓ | ✓ |
| [`pcntl_signal_dispatch()`](./builtins/misc/pcntl_signal_dispatch.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`pcntl_signal_get_handler()`](./builtins/misc/pcntl_signal_get_handler.md) | `(int $signal): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_sigprocmask()`](./builtins/misc/pcntl_sigprocmask.md) | `(int $mode, mixed $signals, mixed &$old_signals = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_sigtimedwait()`](./builtins/misc/pcntl_sigtimedwait.md) | `(mixed $signals, mixed &$info = [], int $seconds = 0, int $nanoseconds = 0): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_sigwaitinfo()`](./builtins/misc/pcntl_sigwaitinfo.md) | `(mixed $signals, mixed &$info = []): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_strerror()`](./builtins/misc/pcntl_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`pcntl_unshare()`](./builtins/misc/pcntl_unshare.md) | `(int $flags): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wait()`](./builtins/misc/pcntl_wait.md) | `(mixed &$status, int $flags = 0, mixed &$resource_usage = []): int` | `int` | ✓ | ✓ |
| [`pcntl_waitid()`](./builtins/misc/pcntl_waitid.md) | `(int $idtype = 0, int $id = null, mixed &$info = [], int $flags = 4, mixed &$resource_usage = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_waitpid()`](./builtins/misc/pcntl_waitpid.md) | `(int $process_id, mixed &$status, int $flags = 0, mixed &$resource_usage = []): int` | `int` | ✓ | ✓ |
| [`pcntl_wexitstatus()`](./builtins/misc/pcntl_wexitstatus.md) | `(int $status): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_wifcontinued()`](./builtins/misc/pcntl_wifcontinued.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wifexited()`](./builtins/misc/pcntl_wifexited.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wifsignaled()`](./builtins/misc/pcntl_wifsignaled.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wifstopped()`](./builtins/misc/pcntl_wifstopped.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wstopsig()`](./builtins/misc/pcntl_wstopsig.md) | `(int $status): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_wtermsig()`](./builtins/misc/pcntl_wtermsig.md) | `(int $status): mixed` | `mixed` | ✓ | ✓ |
| [`php_sapi_name()`](./builtins/misc/php_sapi_name.md) | `(): string` | `string` | ✓ | - |
| [`php_uname()`](./builtins/misc/php_uname.md) | `(string $mode = 'a'): string` | `string` | ✓ | ✓ |
| [`phpinfo()`](./builtins/misc/phpinfo.md) | `(int $flags = 4294967295): bool` | `bool` | ✓ | ✓ |
| [`phpversion()`](./builtins/misc/phpversion.md) | `(?string $extension = null): string|false` | `string|false` | ✓ | ✓ |
| [`posix_errno()`](./builtins/misc/posix_errno.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_get_last_error()`](./builtins/misc/posix_get_last_error.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_geteuid()`](./builtins/misc/posix_geteuid.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_getpgrp()`](./builtins/misc/posix_getpgrp.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_isatty()`](./builtins/misc/posix_isatty.md) | `(mixed $file_descriptor): bool` | `bool` | ✓ | ✓ |
| [`posix_kill()`](./builtins/misc/posix_kill.md) | `(int $process_id, int $signal): bool` | `bool` | ✓ | ✓ |
| [`posix_setpgid()`](./builtins/misc/posix_setpgid.md) | `(int $process_id, int $process_group_id): bool` | `bool` | ✓ | ✓ |
| [`posix_setsid()`](./builtins/misc/posix_setsid.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_strerror()`](./builtins/misc/posix_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`print_r()`](./builtins/misc/print_r.md) | `(mixed $value, bool $return = false): mixed` | `mixed` | ✓ | ✓ |
| [`proc_close()`](./builtins/misc/proc_close.md) | `(mixed $process): int` | `int` | ✓ | - |
| [`proc_get_status()`](./builtins/misc/proc_get_status.md) | `(mixed $process): array` | `array` | ✓ | - |
| [`proc_nice()`](./builtins/misc/proc_nice.md) | `(int $priority): bool` | `bool` | ✓ | - |
| [`proc_open()`](./builtins/misc/proc_open.md) | `(array|string $command, array $descriptor_spec, mixed &$pipes, ?string $cwd = null, ?array $env_vars = null, ?array $options = null): mixed` | `mixed` | ✓ | - |
| [`proc_terminate()`](./builtins/misc/proc_terminate.md) | `(mixed $process, int $signal = 15): bool` | `bool` | ✓ | - |
| [`restore_error_handler()`](./builtins/misc/restore_error_handler.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`restore_exception_handler()`](./builtins/misc/restore_exception_handler.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`serialize()`](./builtins/misc/serialize.md) | `(mixed $value): string` | `string` | ✓ | ✓ |
| [`set_error_handler()`](./builtins/misc/set_error_handler.md) | `(mixed $callback, int $error_levels = E_ALL): mixed` | `mixed` | ✓ | ✓ |
| [`set_exception_handler()`](./builtins/misc/set_exception_handler.md) | `(mixed $callback): mixed` | `mixed` | ✓ | ✓ |
| [`trigger_error()`](./builtins/misc/trigger_error.md) | `(string $message, int $error_level = E_USER_NOTICE): bool` | `bool` | ✓ | ✓ |
| [`uniqid()`](./builtins/misc/uniqid.md) | `(string $prefix = '', bool $more_entropy = false): string` | `string` | ✓ | - |
| [`unserialize()`](./builtins/misc/unserialize.md) | `(string $data, mixed $options = []): mixed` | `mixed` | ✓ | ✓ |
| [`unset()`](./builtins/misc/unset.md) | `(mixed $var, ...$vars): void` | `void` | ✓ | ✓ |
| [`user_error()`](./builtins/misc/user_error.md) | `(string $message, int $error_level = 1024): bool` | `bool` | ✓ | ✓ |
| [`var_dump()`](./builtins/misc/var_dump.md) | `(mixed $value, ...$values): void` | `void` | ✓ | ✓ |
| [`zend_version()`](./builtins/misc/zend_version.md) | `(): string` | `string` | ✓ | ✓ |
| [`curl_close()`](./builtins/network/curl_close.md) | `(CurlHandle $handle): void` | `void` | ✓ | ✓ |
| [`curl_copy_handle()`](./builtins/network/curl_copy_handle.md) | `(CurlHandle $handle): CurlHandle` | `CurlHandle` | ✓ | ✓ |
| [`curl_errno()`](./builtins/network/curl_errno.md) | `(CurlHandle $handle): int` | `int` | ✓ | ✓ |
| [`curl_error()`](./builtins/network/curl_error.md) | `(CurlHandle $handle): string` | `string` | ✓ | ✓ |
| [`curl_escape()`](./builtins/network/curl_escape.md) | `(CurlHandle $handle, string $string): string` | `string` | ✓ | ✓ |
| [`curl_exec()`](./builtins/network/curl_exec.md) | `(CurlHandle $handle): string|bool` | `string|bool` | ✓ | ✓ |
| [`curl_file_create()`](./builtins/network/curl_file_create.md) | `(string $filename, ?string $mime_type = null, ?string $posted_filename = null): CURLFile` | `CURLFile` | ✓ | ✓ |
| [`curl_getinfo()`](./builtins/network/curl_getinfo.md) | `(CurlHandle $handle, ?int $option = null): mixed` | `mixed` | ✓ | ✓ |
| [`curl_init()`](./builtins/network/curl_init.md) | `(?string $url = null): CurlHandle` | `CurlHandle` | ✓ | ✓ |
| [`curl_multi_add_handle()`](./builtins/network/curl_multi_add_handle.md) | `(CurlMultiHandle $multi_handle, mixed $handle): int` | `int` | ✓ | ✓ |
| [`curl_multi_close()`](./builtins/network/curl_multi_close.md) | `(CurlMultiHandle $multi_handle): void` | `void` | ✓ | ✓ |
| [`curl_multi_errno()`](./builtins/network/curl_multi_errno.md) | `(CurlMultiHandle $multi_handle): int` | `int` | ✓ | ✓ |
| [`curl_multi_exec()`](./builtins/network/curl_multi_exec.md) | `(CurlMultiHandle $multi_handle, mixed &$still_running): int` | `int` | ✓ | ✓ |
| [`curl_multi_get_handles()`](./builtins/network/curl_multi_get_handles.md) | `(CurlMultiHandle $multi_handle): array` | `array` | ✓ | ✓ |
| [`curl_multi_getcontent()`](./builtins/network/curl_multi_getcontent.md) | `(mixed $handle): ?string` | `?string` | ✓ | ✓ |
| [`curl_multi_info_read()`](./builtins/network/curl_multi_info_read.md) | `(CurlMultiHandle $multi_handle, mixed &$queued_messages = null): mixed` | `mixed` | ✓ | ✓ |
| [`curl_multi_init()`](./builtins/network/curl_multi_init.md) | `(): CurlMultiHandle` | `CurlMultiHandle` | ✓ | ✓ |
| [`curl_multi_remove_handle()`](./builtins/network/curl_multi_remove_handle.md) | `(CurlMultiHandle $multi_handle, mixed $handle): int` | `int` | ✓ | ✓ |
| [`curl_multi_select()`](./builtins/network/curl_multi_select.md) | `(CurlMultiHandle $multi_handle, float $timeout = 1.0): int` | `int` | ✓ | ✓ |
| [`curl_multi_setopt()`](./builtins/network/curl_multi_setopt.md) | `(CurlMultiHandle $multi_handle, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`curl_multi_strerror()`](./builtins/network/curl_multi_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`curl_pause()`](./builtins/network/curl_pause.md) | `(CurlHandle $handle, int $flags): int` | `int` | ✓ | ✓ |
| [`curl_reset()`](./builtins/network/curl_reset.md) | `(CurlHandle $handle): void` | `void` | ✓ | ✓ |
| [`curl_setopt()`](./builtins/network/curl_setopt.md) | `(CurlHandle $handle, mixed $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`curl_setopt_array()`](./builtins/network/curl_setopt_array.md) | `(CurlHandle $handle, array $options): bool` | `bool` | ✓ | ✓ |
| [`curl_share_close()`](./builtins/network/curl_share_close.md) | `(CurlShareHandle $share_handle): void` | `void` | ✓ | ✓ |
| [`curl_share_errno()`](./builtins/network/curl_share_errno.md) | `(CurlShareHandle $share_handle): int` | `int` | ✓ | ✓ |
| [`curl_share_init()`](./builtins/network/curl_share_init.md) | `(): CurlShareHandle` | `CurlShareHandle` | ✓ | ✓ |
| [`curl_share_init_persistent()`](./builtins/network/curl_share_init_persistent.md) | `(array $share_options): CurlSharePersistentHandle` | `CurlSharePersistentHandle` | ✓ | ✓ |
| [`curl_share_setopt()`](./builtins/network/curl_share_setopt.md) | `(CurlShareHandle $share_handle, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`curl_share_strerror()`](./builtins/network/curl_share_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`curl_strerror()`](./builtins/network/curl_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`curl_unescape()`](./builtins/network/curl_unescape.md) | `(CurlHandle $handle, string $string): string` | `string` | ✓ | ✓ |
| [`curl_upkeep()`](./builtins/network/curl_upkeep.md) | `(CurlHandle $handle): bool` | `bool` | ✓ | ✓ |
| [`curl_version()`](./builtins/network/curl_version.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_alloc()`](./builtins/network/ftp_alloc.md) | `(mixed $ftp, int $size, mixed &$response = null): bool` | `bool` | ✓ | ✓ |
| [`ftp_append()`](./builtins/network/ftp_append.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY): bool` | `bool` | ✓ | ✓ |
| [`ftp_cdup()`](./builtins/network/ftp_cdup.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_chdir()`](./builtins/network/ftp_chdir.md) | `(mixed $ftp, string $directory): bool` | `bool` | ✓ | ✓ |
| [`ftp_chmod()`](./builtins/network/ftp_chmod.md) | `(mixed $ftp, int $permissions, string $filename): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_close()`](./builtins/network/ftp_close.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_connect()`](./builtins/network/ftp_connect.md) | `(string $hostname, int $port = 21, int $timeout = 90): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_delete()`](./builtins/network/ftp_delete.md) | `(mixed $ftp, string $filename): bool` | `bool` | ✓ | ✓ |
| [`ftp_exec()`](./builtins/network/ftp_exec.md) | `(mixed $ftp, string $command): bool` | `bool` | ✓ | ✓ |
| [`ftp_fget()`](./builtins/network/ftp_fget.md) | `(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_fput()`](./builtins/network/ftp_fput.md) | `(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_get()`](./builtins/network/ftp_get.md) | `(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_get_option()`](./builtins/network/ftp_get_option.md) | `(mixed $ftp, int $option): int|bool` | `int|bool` | ✓ | ✓ |
| [`ftp_login()`](./builtins/network/ftp_login.md) | `(mixed $ftp, string $username, string $password): bool` | `bool` | ✓ | ✓ |
| [`ftp_mdtm()`](./builtins/network/ftp_mdtm.md) | `(mixed $ftp, string $filename): int` | `int` | ✓ | ✓ |
| [`ftp_mkdir()`](./builtins/network/ftp_mkdir.md) | `(mixed $ftp, string $directory): string|false` | `string|false` | ✓ | ✓ |
| [`ftp_mlsd()`](./builtins/network/ftp_mlsd.md) | `(mixed $ftp, string $directory): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_nb_continue()`](./builtins/network/ftp_nb_continue.md) | `(mixed $ftp): int` | `int` | ✓ | ✓ |
| [`ftp_nb_fget()`](./builtins/network/ftp_nb_fget.md) | `(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int` | `int` | ✓ | ✓ |
| [`ftp_nb_fput()`](./builtins/network/ftp_nb_fput.md) | `(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): int` | `int` | ✓ | ✓ |
| [`ftp_nb_get()`](./builtins/network/ftp_nb_get.md) | `(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_nb_put()`](./builtins/network/ftp_nb_put.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_nlist()`](./builtins/network/ftp_nlist.md) | `(mixed $ftp, string $directory): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_pasv()`](./builtins/network/ftp_pasv.md) | `(mixed $ftp, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`ftp_put()`](./builtins/network/ftp_put.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_pwd()`](./builtins/network/ftp_pwd.md) | `(mixed $ftp): string|false` | `string|false` | ✓ | ✓ |
| [`ftp_quit()`](./builtins/network/ftp_quit.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_raw()`](./builtins/network/ftp_raw.md) | `(mixed $ftp, string $command): ?array` | `?array` | ✓ | ✓ |
| [`ftp_rawlist()`](./builtins/network/ftp_rawlist.md) | `(mixed $ftp, string $directory, bool $recursive = false): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_rename()`](./builtins/network/ftp_rename.md) | `(mixed $ftp, string $from, string $to): bool` | `bool` | ✓ | ✓ |
| [`ftp_rmdir()`](./builtins/network/ftp_rmdir.md) | `(mixed $ftp, string $directory): bool` | `bool` | ✓ | ✓ |
| [`ftp_set_option()`](./builtins/network/ftp_set_option.md) | `(mixed $ftp, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`ftp_site()`](./builtins/network/ftp_site.md) | `(mixed $ftp, string $command): bool` | `bool` | ✓ | ✓ |
| [`ftp_size()`](./builtins/network/ftp_size.md) | `(mixed $ftp, string $filename): int` | `int` | ✓ | ✓ |
| [`ftp_ssl_connect()`](./builtins/network/ftp_ssl_connect.md) | `(string $hostname, int $port = 21, int $timeout = 90): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_systype()`](./builtins/network/ftp_systype.md) | `(mixed $ftp): string|false` | `string|false` | ✓ | ✓ |
| [`password_algos()`](./builtins/password/password_algos.md) | `(): array` | `array` | ✓ | - |
| [`password_get_info()`](./builtins/password/password_get_info.md) | `(string $hash): array` | `array` | ✓ | - |
| [`password_hash()`](./builtins/password/password_hash.md) | `(string $password, string|int|null $algo, array $options = []): string` | `string` | ✓ | - |
| [`password_needs_rehash()`](./builtins/password/password_needs_rehash.md) | `(string $hash, string|int|null $algo, array $options = []): bool` | `bool` | ✓ | - |
| [`password_verify()`](./builtins/password/password_verify.md) | `(string $password, string $hash): bool` | `bool` | ✓ | - |
| [`buffer_new()`](./builtins/pointer/buffer_new.md) | `(int $length): mixed` | `mixed` | ✓ | ✓ |
| [`ptr()`](./builtins/pointer/ptr.md) | `(mixed $value): pointer` | `pointer` | ✓ | ✓ |
| [`ptr_get()`](./builtins/pointer/ptr_get.md) | `(pointer $pointer): int` | `int` | ✓ | ✓ |
| [`ptr_is_null()`](./builtins/pointer/ptr_is_null.md) | `(pointer $pointer): bool` | `bool` | ✓ | ✓ |
| [`ptr_null()`](./builtins/pointer/ptr_null.md) | `(): pointer` | `pointer` | ✓ | ✓ |
| [`ptr_offset()`](./builtins/pointer/ptr_offset.md) | `(pointer $pointer, int $offset): pointer` | `pointer` | ✓ | ✓ |
| [`ptr_read16()`](./builtins/pointer/ptr_read16.md) | `(pointer $pointer): int` | `int` | ✓ | ✓ |
| [`ptr_read32()`](./builtins/pointer/ptr_read32.md) | `(pointer $pointer): int` | `int` | ✓ | ✓ |
| [`ptr_read8()`](./builtins/pointer/ptr_read8.md) | `(pointer $pointer): int` | `int` | ✓ | ✓ |
| [`ptr_read_f32()`](./builtins/pointer/ptr_read_f32.md) | `(pointer $pointer): float` | `float` | ✓ | ✓ |
| [`ptr_read_f64()`](./builtins/pointer/ptr_read_f64.md) | `(pointer $pointer): float` | `float` | ✓ | ✓ |
| [`ptr_read_string()`](./builtins/pointer/ptr_read_string.md) | `(pointer $pointer, int $length): string` | `string` | ✓ | ✓ |
| [`ptr_set()`](./builtins/pointer/ptr_set.md) | `(pointer $pointer, mixed $value): void` | `void` | ✓ | ✓ |
| [`ptr_sizeof()`](./builtins/pointer/ptr_sizeof.md) | `(string $type): int` | `int` | ✓ | ✓ |
| [`ptr_write16()`](./builtins/pointer/ptr_write16.md) | `(pointer $pointer, int $value): void` | `void` | ✓ | ✓ |
| [`ptr_write32()`](./builtins/pointer/ptr_write32.md) | `(pointer $pointer, int $value): void` | `void` | ✓ | ✓ |
| [`ptr_write8()`](./builtins/pointer/ptr_write8.md) | `(pointer $pointer, int $value): void` | `void` | ✓ | ✓ |
| [`ptr_write_f32()`](./builtins/pointer/ptr_write_f32.md) | `(pointer $pointer, mixed $value): void` | `void` | ✓ | ✓ |
| [`ptr_write_f64()`](./builtins/pointer/ptr_write_f64.md) | `(pointer $pointer, mixed $value): void` | `void` | ✓ | ✓ |
| [`ptr_write_string()`](./builtins/pointer/ptr_write_string.md) | `(pointer $pointer, string $string): int` | `int` | ✓ | ✓ |
| [`zval_free()`](./builtins/pointer/zval_free.md) | `(pointer $zval): void` | `void` | ✓ | - |
| [`zval_pack()`](./builtins/pointer/zval_pack.md) | `(mixed $value): pointer` | `pointer` | ✓ | - |
| [`zval_type()`](./builtins/pointer/zval_type.md) | `(pointer $zval): int` | `int` | ✓ | - |
| [`zval_unpack()`](./builtins/pointer/zval_unpack.md) | `(pointer $zval): mixed` | `mixed` | ✓ | - |
| [`die()`](./builtins/process/die.md) | `(string|int $status = 0): void` | `void` | ✓ | ✓ |
| [`exec()`](./builtins/process/exec.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`exit()`](./builtins/process/exit.md) | `(string|int $status = 0): void` | `void` | ✓ | ✓ |
| [`passthru()`](./builtins/process/passthru.md) | `(string $command): void` | `void` | ✓ | ✓ |
| [`pclose()`](./builtins/process/pclose.md) | `(resource $handle): int` | `int` | ✓ | ✓ |
| [`popen()`](./builtins/process/popen.md) | `(string $command, string $mode): mixed` | `mixed` | ✓ | ✓ |
| [`shell_exec()`](./builtins/process/shell_exec.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`sleep()`](./builtins/process/sleep.md) | `(int $seconds): int` | `int` | ✓ | ✓ |
| [`system()`](./builtins/process/system.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`usleep()`](./builtins/process/usleep.md) | `(int $microseconds): void` | `void` | ✓ | ✓ |
| [`mb_ereg_match()`](./builtins/regex/mb_ereg_match.md) | `(string $pattern, string $string, ?string $options = null): bool` | `bool` | ✓ | ✓ |
| [`preg_grep()`](./builtins/regex/preg_grep.md) | `(string $pattern, array $array, int $flags = 0): array|false` | `array|false` | ✓ | ✓ |
| [`preg_last_error()`](./builtins/regex/preg_last_error.md) | `(): int` | `int` | ✓ | ✓ |
| [`preg_last_error_msg()`](./builtins/regex/preg_last_error_msg.md) | `(): string` | `string` | ✓ | ✓ |
| [`preg_match()`](./builtins/regex/preg_match.md) | `(string $pattern, string $subject, array &$matches = null, int $flags = 0, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`preg_match_all()`](./builtins/regex/preg_match_all.md) | `(string $pattern, string $subject, mixed &$matches = null, int $flags = 0, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`preg_replace()`](./builtins/regex/preg_replace.md) | `(string $pattern, string $replacement, string $subject): mixed` | `mixed` | ✓ | ✓ |
| [`preg_replace_callback()`](./builtins/regex/preg_replace_callback.md) | `(string $pattern, callable $callback, string $subject): mixed` | `mixed` | ✓ | ✓ |
| [`preg_split()`](./builtins/regex/preg_split.md) | `(string $pattern, string $subject, int $limit = -1, int $flags = 0): array|false` | `array|false` | ✓ | ✓ |
| [`iterator_apply()`](./builtins/spl/iterator_apply.md) | `(traversable $iterator, callable $callback, array $args = null): int` | `int` | ✓ | ✓ |
| [`iterator_count()`](./builtins/spl/iterator_count.md) | `(traversable $iterator): int` | `int` | ✓ | ✓ |
| [`iterator_to_array()`](./builtins/spl/iterator_to_array.md) | `(traversable $iterator, bool $preserve_keys = true): array` | `array` | ✓ | ✓ |
| [`spl_autoload()`](./builtins/spl/spl_autoload.md) | `(string $class, string $file_extensions = null): void` | `void` | ✓ | ✓ |
| [`spl_autoload_call()`](./builtins/spl/spl_autoload_call.md) | `(string $class): void` | `void` | ✓ | ✓ |
| [`spl_autoload_extensions()`](./builtins/spl/spl_autoload_extensions.md) | `(string $file_extensions = null): string` | `string` | ✓ | ✓ |
| [`spl_autoload_functions()`](./builtins/spl/spl_autoload_functions.md) | `(): array` | `array` | ✓ | ✓ |
| [`spl_autoload_register()`](./builtins/spl/spl_autoload_register.md) | `(callable $callback = null, bool $throw = true, bool $prepend = false): bool` | `bool` | ✓ | ✓ |
| [`spl_autoload_unregister()`](./builtins/spl/spl_autoload_unregister.md) | `(callable $callback): bool` | `bool` | ✓ | ✓ |
| [`spl_classes()`](./builtins/spl/spl_classes.md) | `(): array` | `array` | ✓ | ✓ |
| [`spl_object_hash()`](./builtins/spl/spl_object_hash.md) | `(object $object): string` | `string` | ✓ | ✓ |
| [`spl_object_id()`](./builtins/spl/spl_object_id.md) | `(object $object): int` | `int` | ✓ | ✓ |
| [`sodium_add()`](./builtins/sodium/sodium_add.md) | `(string &$string1, string $string2): void` | `void` | ✓ | ✓ |
| [`sodium_base642bin()`](./builtins/sodium/sodium_base642bin.md) | `(string $string, int $id, string $ignore = ''): string` | `string` | ✓ | ✓ |
| [`sodium_bin2base64()`](./builtins/sodium/sodium_bin2base64.md) | `(string $string, int $id): string` | `string` | ✓ | ✓ |
| [`sodium_bin2hex()`](./builtins/sodium/sodium_bin2hex.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`sodium_bin2ip()`](./builtins/sodium/sodium_bin2ip.md) | `(string $bin): string` | `string` | ✓ | - |
| [`sodium_compare()`](./builtins/sodium/sodium_compare.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`sodium_crypto_aead_aegis128l_decrypt()`](./builtins/sodium/sodium_crypto_aead_aegis128l_decrypt.md) | `(string $ciphertext, string $additional_data, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_aead_aegis128l_encrypt()`](./builtins/sodium/sodium_crypto_aead_aegis128l_encrypt.md) | `(string $message, string $additional_data, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_aegis128l_keygen()`](./builtins/sodium/sodium_crypto_aead_aegis128l_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_aegis256_decrypt()`](./builtins/sodium/sodium_crypto_aead_aegis256_decrypt.md) | `(string $ciphertext, string $additional_data, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_aead_aegis256_encrypt()`](./builtins/sodium/sodium_crypto_aead_aegis256_encrypt.md) | `(string $message, string $additional_data, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_aegis256_keygen()`](./builtins/sodium/sodium_crypto_aead_aegis256_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_aes256gcm_decrypt()`](./builtins/sodium/sodium_crypto_aead_aes256gcm_decrypt.md) | `(string $ciphertext, string $additional_data, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_aead_aes256gcm_encrypt()`](./builtins/sodium/sodium_crypto_aead_aes256gcm_encrypt.md) | `(string $message, string $additional_data, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_aes256gcm_is_available()`](./builtins/sodium/sodium_crypto_aead_aes256gcm_is_available.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_aead_aes256gcm_keygen()`](./builtins/sodium/sodium_crypto_aead_aes256gcm_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_chacha20poly1305_decrypt()`](./builtins/sodium/sodium_crypto_aead_chacha20poly1305_decrypt.md) | `(string $ciphertext, string $additional_data, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_aead_chacha20poly1305_encrypt()`](./builtins/sodium/sodium_crypto_aead_chacha20poly1305_encrypt.md) | `(string $message, string $additional_data, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_chacha20poly1305_ietf_decrypt()`](./builtins/sodium/sodium_crypto_aead_chacha20poly1305_ietf_decrypt.md) | `(string $ciphertext, string $additional_data, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_aead_chacha20poly1305_ietf_encrypt()`](./builtins/sodium/sodium_crypto_aead_chacha20poly1305_ietf_encrypt.md) | `(string $message, string $additional_data, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_chacha20poly1305_ietf_keygen()`](./builtins/sodium/sodium_crypto_aead_chacha20poly1305_ietf_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_chacha20poly1305_keygen()`](./builtins/sodium/sodium_crypto_aead_chacha20poly1305_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_xchacha20poly1305_ietf_decrypt()`](./builtins/sodium/sodium_crypto_aead_xchacha20poly1305_ietf_decrypt.md) | `(string $ciphertext, string $additional_data, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_aead_xchacha20poly1305_ietf_encrypt()`](./builtins/sodium/sodium_crypto_aead_xchacha20poly1305_ietf_encrypt.md) | `(string $message, string $additional_data, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_aead_xchacha20poly1305_ietf_keygen()`](./builtins/sodium/sodium_crypto_aead_xchacha20poly1305_ietf_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_auth()`](./builtins/sodium/sodium_crypto_auth.md) | `(string $message, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_auth_keygen()`](./builtins/sodium/sodium_crypto_auth_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_auth_verify()`](./builtins/sodium/sodium_crypto_auth_verify.md) | `(string $mac, string $message, string $key): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_box()`](./builtins/sodium/sodium_crypto_box.md) | `(string $message, string $nonce, string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_keypair()`](./builtins/sodium/sodium_crypto_box_keypair.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_keypair_from_secretkey_and_publickey()`](./builtins/sodium/sodium_crypto_box_keypair_from_secretkey_and_publickey.md) | `(string $secret_key, string $public_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_open()`](./builtins/sodium/sodium_crypto_box_open.md) | `(string $ciphertext, string $nonce, string $key_pair): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_box_publickey()`](./builtins/sodium/sodium_crypto_box_publickey.md) | `(string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_publickey_from_secretkey()`](./builtins/sodium/sodium_crypto_box_publickey_from_secretkey.md) | `(string $secret_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_seal()`](./builtins/sodium/sodium_crypto_box_seal.md) | `(string $message, string $public_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_seal_open()`](./builtins/sodium/sodium_crypto_box_seal_open.md) | `(string $ciphertext, string $key_pair): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_box_secretkey()`](./builtins/sodium/sodium_crypto_box_secretkey.md) | `(string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_box_seed_keypair()`](./builtins/sodium/sodium_crypto_box_seed_keypair.md) | `(string $seed): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_add()`](./builtins/sodium/sodium_crypto_core_ristretto255_add.md) | `(string $p, string $q): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_from_hash()`](./builtins/sodium/sodium_crypto_core_ristretto255_from_hash.md) | `(string $s): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_is_valid_point()`](./builtins/sodium/sodium_crypto_core_ristretto255_is_valid_point.md) | `(string $s): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_random()`](./builtins/sodium/sodium_crypto_core_ristretto255_random.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_add()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_add.md) | `(string $x, string $y): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_complement()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_complement.md) | `(string $s): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_invert()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_invert.md) | `(string $s): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_mul()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_mul.md) | `(string $x, string $y): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_negate()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_negate.md) | `(string $s): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_random()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_random.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_reduce()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_reduce.md) | `(string $s): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_scalar_sub()`](./builtins/sodium/sodium_crypto_core_ristretto255_scalar_sub.md) | `(string $x, string $y): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_core_ristretto255_sub()`](./builtins/sodium/sodium_crypto_core_ristretto255_sub.md) | `(string $p, string $q): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_generichash()`](./builtins/sodium/sodium_crypto_generichash.md) | `(string $message, string $key = '', int $length = 32): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_generichash_final()`](./builtins/sodium/sodium_crypto_generichash_final.md) | `(string &$state, int $length = 32): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_generichash_init()`](./builtins/sodium/sodium_crypto_generichash_init.md) | `(string $key = '', int $length = 32): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_generichash_keygen()`](./builtins/sodium/sodium_crypto_generichash_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_generichash_update()`](./builtins/sodium/sodium_crypto_generichash_update.md) | `(string &$state, string $message): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_ipcrypt_decrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_decrypt.md) | `(string $encrypted_ip, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_encrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_encrypt.md) | `(string $ip, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_keygen()`](./builtins/sodium/sodium_crypto_ipcrypt_keygen.md) | `(): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_nd_decrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_nd_decrypt.md) | `(string $ciphertext_hex, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_nd_encrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_nd_encrypt.md) | `(string $ip, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_nd_keygen()`](./builtins/sodium/sodium_crypto_ipcrypt_nd_keygen.md) | `(): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_ndx_decrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_ndx_decrypt.md) | `(string $ciphertext_hex, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_ndx_encrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_ndx_encrypt.md) | `(string $ip, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_ndx_keygen()`](./builtins/sodium/sodium_crypto_ipcrypt_ndx_keygen.md) | `(): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_pfx_decrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_pfx_decrypt.md) | `(string $encrypted_ip, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_pfx_encrypt()`](./builtins/sodium/sodium_crypto_ipcrypt_pfx_encrypt.md) | `(string $ip, string $key): string` | `string` | ✓ | - |
| [`sodium_crypto_ipcrypt_pfx_keygen()`](./builtins/sodium/sodium_crypto_ipcrypt_pfx_keygen.md) | `(): string` | `string` | ✓ | - |
| [`sodium_crypto_kdf_derive_from_key()`](./builtins/sodium/sodium_crypto_kdf_derive_from_key.md) | `(int $subkey_length, int $subkey_id, string $context, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_kdf_keygen()`](./builtins/sodium/sodium_crypto_kdf_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_kem_dec()`](./builtins/sodium/sodium_crypto_kem_dec.md) | `(string $ciphertext, string $secret_key): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_enc()`](./builtins/sodium/sodium_crypto_kem_enc.md) | `(string $public_key): array` | `array` | ✓ | - |
| [`sodium_crypto_kem_keypair()`](./builtins/sodium/sodium_crypto_kem_keypair.md) | `(): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_mlkem768_dec()`](./builtins/sodium/sodium_crypto_kem_mlkem768_dec.md) | `(string $ciphertext, string $secret_key): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_mlkem768_enc()`](./builtins/sodium/sodium_crypto_kem_mlkem768_enc.md) | `(string $public_key): array` | `array` | ✓ | - |
| [`sodium_crypto_kem_mlkem768_keypair()`](./builtins/sodium/sodium_crypto_kem_mlkem768_keypair.md) | `(): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_mlkem768_publickey()`](./builtins/sodium/sodium_crypto_kem_mlkem768_publickey.md) | `(string $key_pair): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_mlkem768_secretkey()`](./builtins/sodium/sodium_crypto_kem_mlkem768_secretkey.md) | `(string $key_pair): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_mlkem768_seed_keypair()`](./builtins/sodium/sodium_crypto_kem_mlkem768_seed_keypair.md) | `(string $seed): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_publickey()`](./builtins/sodium/sodium_crypto_kem_publickey.md) | `(string $key_pair): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_secretkey()`](./builtins/sodium/sodium_crypto_kem_secretkey.md) | `(string $key_pair): string` | `string` | ✓ | - |
| [`sodium_crypto_kem_seed_keypair()`](./builtins/sodium/sodium_crypto_kem_seed_keypair.md) | `(string $seed): string` | `string` | ✓ | - |
| [`sodium_crypto_kx_client_session_keys()`](./builtins/sodium/sodium_crypto_kx_client_session_keys.md) | `(string $client_key_pair, string $server_key): array` | `array` | ✓ | ✓ |
| [`sodium_crypto_kx_keypair()`](./builtins/sodium/sodium_crypto_kx_keypair.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_kx_publickey()`](./builtins/sodium/sodium_crypto_kx_publickey.md) | `(string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_kx_secretkey()`](./builtins/sodium/sodium_crypto_kx_secretkey.md) | `(string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_kx_seed_keypair()`](./builtins/sodium/sodium_crypto_kx_seed_keypair.md) | `(string $seed): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_kx_server_session_keys()`](./builtins/sodium/sodium_crypto_kx_server_session_keys.md) | `(string $server_key_pair, string $client_key): array` | `array` | ✓ | ✓ |
| [`sodium_crypto_pwhash()`](./builtins/sodium/sodium_crypto_pwhash.md) | `(int $length, string $password, string $salt, int $opslimit, int $memlimit, int $algo = 2): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_pwhash_scryptsalsa208sha256()`](./builtins/sodium/sodium_crypto_pwhash_scryptsalsa208sha256.md) | `(int $length, string $password, string $salt, int $opslimit, int $memlimit): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_pwhash_scryptsalsa208sha256_str()`](./builtins/sodium/sodium_crypto_pwhash_scryptsalsa208sha256_str.md) | `(string $password, int $opslimit, int $memlimit): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_pwhash_scryptsalsa208sha256_str_verify()`](./builtins/sodium/sodium_crypto_pwhash_scryptsalsa208sha256_str_verify.md) | `(string $hash, string $password): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_pwhash_str()`](./builtins/sodium/sodium_crypto_pwhash_str.md) | `(string $password, int $opslimit, int $memlimit): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_pwhash_str_needs_rehash()`](./builtins/sodium/sodium_crypto_pwhash_str_needs_rehash.md) | `(string $password, int $opslimit, int $memlimit): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_pwhash_str_verify()`](./builtins/sodium/sodium_crypto_pwhash_str_verify.md) | `(string $hash, string $password): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_scalarmult()`](./builtins/sodium/sodium_crypto_scalarmult.md) | `(string $n, string $p): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_scalarmult_base()`](./builtins/sodium/sodium_crypto_scalarmult_base.md) | `(string $secret_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_scalarmult_ristretto255()`](./builtins/sodium/sodium_crypto_scalarmult_ristretto255.md) | `(string $n, string $p): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_scalarmult_ristretto255_base()`](./builtins/sodium/sodium_crypto_scalarmult_ristretto255_base.md) | `(string $n): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_secretbox()`](./builtins/sodium/sodium_crypto_secretbox.md) | `(string $message, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_secretbox_keygen()`](./builtins/sodium/sodium_crypto_secretbox_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_secretbox_open()`](./builtins/sodium/sodium_crypto_secretbox_open.md) | `(string $ciphertext, string $nonce, string $key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_secretstream_xchacha20poly1305_init_pull()`](./builtins/sodium/sodium_crypto_secretstream_xchacha20poly1305_init_pull.md) | `(string $header, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_secretstream_xchacha20poly1305_init_push()`](./builtins/sodium/sodium_crypto_secretstream_xchacha20poly1305_init_push.md) | `(string $key): array` | `array` | ✓ | ✓ |
| [`sodium_crypto_secretstream_xchacha20poly1305_keygen()`](./builtins/sodium/sodium_crypto_secretstream_xchacha20poly1305_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_secretstream_xchacha20poly1305_pull()`](./builtins/sodium/sodium_crypto_secretstream_xchacha20poly1305_pull.md) | `(string &$state, string $ciphertext, string $additional_data = ''): array|false` | `array|false` | ✓ | ✓ |
| [`sodium_crypto_secretstream_xchacha20poly1305_push()`](./builtins/sodium/sodium_crypto_secretstream_xchacha20poly1305_push.md) | `(string &$state, string $message, string $additional_data = '', int $tag = 0): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_secretstream_xchacha20poly1305_rekey()`](./builtins/sodium/sodium_crypto_secretstream_xchacha20poly1305_rekey.md) | `(string &$state): void` | `void` | ✓ | ✓ |
| [`sodium_crypto_shorthash()`](./builtins/sodium/sodium_crypto_shorthash.md) | `(string $message, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_shorthash_keygen()`](./builtins/sodium/sodium_crypto_shorthash_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign()`](./builtins/sodium/sodium_crypto_sign.md) | `(string $message, string $secret_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_detached()`](./builtins/sodium/sodium_crypto_sign_detached.md) | `(string $message, string $secret_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_ed25519_pk_to_curve25519()`](./builtins/sodium/sodium_crypto_sign_ed25519_pk_to_curve25519.md) | `(string $public_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_ed25519_sk_to_curve25519()`](./builtins/sodium/sodium_crypto_sign_ed25519_sk_to_curve25519.md) | `(string $secret_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_keypair()`](./builtins/sodium/sodium_crypto_sign_keypair.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_keypair_from_secretkey_and_publickey()`](./builtins/sodium/sodium_crypto_sign_keypair_from_secretkey_and_publickey.md) | `(string $secret_key, string $public_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_open()`](./builtins/sodium/sodium_crypto_sign_open.md) | `(string $signed_message, string $public_key): string|false` | `string|false` | ✓ | ✓ |
| [`sodium_crypto_sign_publickey()`](./builtins/sodium/sodium_crypto_sign_publickey.md) | `(string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_publickey_from_secretkey()`](./builtins/sodium/sodium_crypto_sign_publickey_from_secretkey.md) | `(string $secret_key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_secretkey()`](./builtins/sodium/sodium_crypto_sign_secretkey.md) | `(string $key_pair): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_seed_keypair()`](./builtins/sodium/sodium_crypto_sign_seed_keypair.md) | `(string $seed): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_sign_verify_detached()`](./builtins/sodium/sodium_crypto_sign_verify_detached.md) | `(string $signature, string $message, string $public_key): bool` | `bool` | ✓ | ✓ |
| [`sodium_crypto_stream()`](./builtins/sodium/sodium_crypto_stream.md) | `(int $length, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_stream_keygen()`](./builtins/sodium/sodium_crypto_stream_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_stream_xchacha20()`](./builtins/sodium/sodium_crypto_stream_xchacha20.md) | `(int $length, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_stream_xchacha20_keygen()`](./builtins/sodium/sodium_crypto_stream_xchacha20_keygen.md) | `(): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_stream_xchacha20_xor()`](./builtins/sodium/sodium_crypto_stream_xchacha20_xor.md) | `(string $message, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_stream_xchacha20_xor_ic()`](./builtins/sodium/sodium_crypto_stream_xchacha20_xor_ic.md) | `(string $message, string $nonce, int $counter, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_stream_xor()`](./builtins/sodium/sodium_crypto_stream_xor.md) | `(string $message, string $nonce, string $key): string` | `string` | ✓ | ✓ |
| [`sodium_crypto_xof_shake128()`](./builtins/sodium/sodium_crypto_xof_shake128.md) | `(int $length, string $message): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_shake128_init()`](./builtins/sodium/sodium_crypto_xof_shake128_init.md) | `(?int $domain = null): SodiumCryptoXofShake128State` | `SodiumCryptoXofShake128State` | ✓ | - |
| [`sodium_crypto_xof_shake128_squeeze()`](./builtins/sodium/sodium_crypto_xof_shake128_squeeze.md) | `(SodiumCryptoXofShake128State $state, int $length): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_shake128_update()`](./builtins/sodium/sodium_crypto_xof_shake128_update.md) | `(SodiumCryptoXofShake128State $state, string $message): void` | `void` | ✓ | - |
| [`sodium_crypto_xof_shake256()`](./builtins/sodium/sodium_crypto_xof_shake256.md) | `(int $length, string $message): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_shake256_init()`](./builtins/sodium/sodium_crypto_xof_shake256_init.md) | `(?int $domain = null): SodiumCryptoXofShake256State` | `SodiumCryptoXofShake256State` | ✓ | - |
| [`sodium_crypto_xof_shake256_squeeze()`](./builtins/sodium/sodium_crypto_xof_shake256_squeeze.md) | `(SodiumCryptoXofShake256State $state, int $length): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_shake256_update()`](./builtins/sodium/sodium_crypto_xof_shake256_update.md) | `(SodiumCryptoXofShake256State $state, string $message): void` | `void` | ✓ | - |
| [`sodium_crypto_xof_turboshake128()`](./builtins/sodium/sodium_crypto_xof_turboshake128.md) | `(int $length, string $message): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_turboshake128_init()`](./builtins/sodium/sodium_crypto_xof_turboshake128_init.md) | `(?int $domain = null): SodiumCryptoXofTurboshake128State` | `SodiumCryptoXofTurboshake128State` | ✓ | - |
| [`sodium_crypto_xof_turboshake128_squeeze()`](./builtins/sodium/sodium_crypto_xof_turboshake128_squeeze.md) | `(SodiumCryptoXofTurboshake128State $state, int $length): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_turboshake128_update()`](./builtins/sodium/sodium_crypto_xof_turboshake128_update.md) | `(SodiumCryptoXofTurboshake128State $state, string $message): void` | `void` | ✓ | - |
| [`sodium_crypto_xof_turboshake256()`](./builtins/sodium/sodium_crypto_xof_turboshake256.md) | `(int $length, string $message): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_turboshake256_init()`](./builtins/sodium/sodium_crypto_xof_turboshake256_init.md) | `(?int $domain = null): SodiumCryptoXofTurboshake256State` | `SodiumCryptoXofTurboshake256State` | ✓ | - |
| [`sodium_crypto_xof_turboshake256_squeeze()`](./builtins/sodium/sodium_crypto_xof_turboshake256_squeeze.md) | `(SodiumCryptoXofTurboshake256State $state, int $length): string` | `string` | ✓ | - |
| [`sodium_crypto_xof_turboshake256_update()`](./builtins/sodium/sodium_crypto_xof_turboshake256_update.md) | `(SodiumCryptoXofTurboshake256State $state, string $message): void` | `void` | ✓ | - |
| [`sodium_hex2bin()`](./builtins/sodium/sodium_hex2bin.md) | `(string $string, string $ignore = ''): string` | `string` | ✓ | ✓ |
| [`sodium_increment()`](./builtins/sodium/sodium_increment.md) | `(string &$string): void` | `void` | ✓ | ✓ |
| [`sodium_ip2bin()`](./builtins/sodium/sodium_ip2bin.md) | `(string $ip): string` | `string` | ✓ | - |
| [`sodium_memcmp()`](./builtins/sodium/sodium_memcmp.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`sodium_memzero()`](./builtins/sodium/sodium_memzero.md) | `(string &$string): void` | `void` | ✓ | ✓ |
| [`sodium_pad()`](./builtins/sodium/sodium_pad.md) | `(string $string, int $block_size): string` | `string` | ✓ | ✓ |
| [`sodium_unpad()`](./builtins/sodium/sodium_unpad.md) | `(string $string, int $block_size): string` | `string` | ✓ | ✓ |
| [`fsockopen()`](./builtins/streams/fsockopen.md) | `(string $hostname, int $port, int &$error_code = null, string &$error_message = null, float $timeout = null): mixed` | `mixed` | ✓ | ✓ |
| [`pfsockopen()`](./builtins/streams/pfsockopen.md) | `(string $hostname, int $port, int &$error_code = null, string &$error_message = null, float $timeout = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_bucket_append()`](./builtins/streams/stream_bucket_append.md) | `(mixed $brigade, mixed $bucket): void` | `void` | ✓ | ✓ |
| [`stream_bucket_prepend()`](./builtins/streams/stream_bucket_prepend.md) | `(mixed $brigade, mixed $bucket): void` | `void` | ✓ | ✓ |
| [`stream_filter_append()`](./builtins/streams/stream_filter_append.md) | `(resource $stream, string $filtername, int $read_write = 3, mixed $params = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_filter_prepend()`](./builtins/streams/stream_filter_prepend.md) | `(resource $stream, string $filtername, int $read_write = 3, mixed $params = null): mixed` | `mixed` | ✓ | ✓ |
| [`addcslashes()`](./builtins/string/addcslashes.md) | `(string $string, string $characters): string` | `string` | ✓ | ✓ |
| [`addslashes()`](./builtins/string/addslashes.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`base64_decode()`](./builtins/string/base64_decode.md) | `(string $string, bool $strict = false): mixed` | `mixed` | ✓ | ✓ |
| [`base64_encode()`](./builtins/string/base64_encode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`bin2hex()`](./builtins/string/bin2hex.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`chop()`](./builtins/string/chop.md) | `(string $string, string $characters = " \n\r\t\x0B\x0C\x00"): string` | `string` | ✓ | ✓ |
| [`chr()`](./builtins/string/chr.md) | `(int $codepoint): string` | `string` | ✓ | ✓ |
| [`chunk_split()`](./builtins/string/chunk_split.md) | `(string $string, int $length = 76, string $separator = "\r\n"): string` | `string` | ✓ | ✓ |
| [`convert_uudecode()`](./builtins/string/convert_uudecode.md) | `(string $string): string|false` | `string|false` | ✓ | ✓ |
| [`convert_uuencode()`](./builtins/string/convert_uuencode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`count_chars()`](./builtins/string/count_chars.md) | `(string $string, int $mode = 0): array|string` | `array|string` | ✓ | ✓ |
| [`crc32()`](./builtins/string/crc32.md) | `(string $string): int` | `int` | ✓ | ✓ |
| [`explode()`](./builtins/string/explode.md) | `(string $separator, string $string, int $limit = PHP_INT_MAX): array` | `array` | ✓ | ✓ |
| [`get_html_translation_table()`](./builtins/string/get_html_translation_table.md) | `(int $table = 0, int $flags = 11, string $encoding = 'UTF-8'): array` | `array` | ✓ | ✓ |
| [`grapheme_strrev()`](./builtins/string/grapheme_strrev.md) | `(string $string): mixed` | `mixed` | ✓ | ✓ |
| [`gzcompress()`](./builtins/string/gzcompress.md) | `(string $data, int $level = -1): string` | `string` | ✓ | ✓ |
| [`gzdeflate()`](./builtins/string/gzdeflate.md) | `(string $data, int $level = -1): string` | `string` | ✓ | ✓ |
| [`gzinflate()`](./builtins/string/gzinflate.md) | `(string $data, int $max_length = 0): mixed` | `mixed` | ✓ | ✓ |
| [`gzuncompress()`](./builtins/string/gzuncompress.md) | `(string $data, int $max_length = 0): mixed` | `mixed` | ✓ | ✓ |
| [`hash()`](./builtins/string/hash.md) | `(string $algo, string $data, bool $binary = false, array $options = []): string` | `string` | ✓ | ✓ |
| [`hash_algos()`](./builtins/string/hash_algos.md) | `(): array` | `array` | ✓ | ✓ |
| [`hash_copy()`](./builtins/string/hash_copy.md) | `(HashContext $context): HashContext` | `HashContext` | ✓ | ✓ |
| [`hash_equals()`](./builtins/string/hash_equals.md) | `(string $known_string, string $user_string): bool` | `bool` | ✓ | ✓ |
| [`hash_final()`](./builtins/string/hash_final.md) | `(HashContext $context, bool $binary = false): string` | `string` | ✓ | ✓ |
| [`hash_hkdf()`](./builtins/string/hash_hkdf.md) | `(string $algo, string $key, int $length = 0, string $info = '', string $salt = ''): string` | `string` | ✓ | ✓ |
| [`hash_hmac()`](./builtins/string/hash_hmac.md) | `(string $algo, string $data, string $key, bool $binary = false): string` | `string` | ✓ | ✓ |
| [`hash_hmac_algos()`](./builtins/string/hash_hmac_algos.md) | `(): array` | `array` | ✓ | ✓ |
| [`hash_init()`](./builtins/string/hash_init.md) | `(string $algo, int $flags = 0, string $key = '', array $options = []): HashContext` | `HashContext` | ✓ | ✓ |
| [`hash_pbkdf2()`](./builtins/string/hash_pbkdf2.md) | `(string $algo, string $password, string $salt, int $iterations, int $length = 0, bool $binary = false, array $options = []): string` | `string` | ✓ | ✓ |
| [`hash_update()`](./builtins/string/hash_update.md) | `(HashContext $context, string $data): bool` | `bool` | ✓ | ✓ |
| [`hebrev()`](./builtins/string/hebrev.md) | `(string $string, int $max_chars_per_line = 0): string` | `string` | ✓ | ✓ |
| [`hex2bin()`](./builtins/string/hex2bin.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`html_entity_decode()`](./builtins/string/html_entity_decode.md) | `(string $string, int $flags = 11, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`htmlentities()`](./builtins/string/htmlentities.md) | `(string $string, int $flags = 11, string $encoding = 'UTF-8'): string` | `string` | ✓ | ✓ |
| [`htmlspecialchars()`](./builtins/string/htmlspecialchars.md) | `(string $string, int $flags = 11, string $encoding = 'UTF-8'): string` | `string` | ✓ | ✓ |
| [`htmlspecialchars_decode()`](./builtins/string/htmlspecialchars_decode.md) | `(string $string, int $flags = 11): string` | `string` | ✓ | ✓ |
| [`http_build_query()`](./builtins/string/http_build_query.md) | `(mixed $data, string $numeric_prefix = '', ?string $arg_separator = null, int $encoding_type = PHP_QUERY_RFC1738): string` | `string` | ✓ | ✓ |
| [`iconv()`](./builtins/string/iconv.md) | `(string $from_encoding, string $to_encoding, string $string): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_get_encoding()`](./builtins/string/iconv_get_encoding.md) | `(string $type = 'all'): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_mime_decode()`](./builtins/string/iconv_mime_decode.md) | `(string $string, int $mode = 0, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_mime_decode_headers()`](./builtins/string/iconv_mime_decode_headers.md) | `(string $headers, int $mode = 0, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_mime_encode()`](./builtins/string/iconv_mime_encode.md) | `(string $field_name, string $field_value, mixed $options = []): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_set_encoding()`](./builtins/string/iconv_set_encoding.md) | `(string $type, string $encoding): bool` | `bool` | ✓ | ✓ |
| [`iconv_strlen()`](./builtins/string/iconv_strlen.md) | `(string $string, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_strpos()`](./builtins/string/iconv_strpos.md) | `(string $haystack, string $needle, int $offset = 0, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_strrpos()`](./builtins/string/iconv_strrpos.md) | `(string $haystack, string $needle, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`iconv_substr()`](./builtins/string/iconv_substr.md) | `(string $string, int $offset, ?int $length = null, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`implode()`](./builtins/string/implode.md) | `(string $separator, array $array = null): string` | `string` | ✓ | ✓ |
| [`inet_ntop()`](./builtins/string/inet_ntop.md) | `(string $ip): mixed` | `mixed` | ✓ | ✓ |
| [`inet_pton()`](./builtins/string/inet_pton.md) | `(string $ip): mixed` | `mixed` | ✓ | ✓ |
| [`ip2long()`](./builtins/string/ip2long.md) | `(string $ip): mixed` | `mixed` | ✓ | ✓ |
| [`join()`](./builtins/string/join.md) | `(mixed $separator, mixed $array = null): string` | `string` | ✓ | ✓ |
| [`lcfirst()`](./builtins/string/lcfirst.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`levenshtein()`](./builtins/string/levenshtein.md) | `(string $string1, string $string2, int $insertion_cost = 1, int $replacement_cost = 1, int $deletion_cost = 1): int` | `int` | ✓ | ✓ |
| [`long2ip()`](./builtins/string/long2ip.md) | `(int $ip): string` | `string` | ✓ | ✓ |
| [`ltrim()`](./builtins/string/ltrim.md) | `(string $string, string $characters = " \n\r\t\x0B\x0C\x00"): string` | `string` | ✓ | ✓ |
| [`mb_check_encoding()`](./builtins/string/mb_check_encoding.md) | `(array|string|null $value = null, ?string $encoding = null): bool` | `bool` | ✓ | ✓ |
| [`mb_chr()`](./builtins/string/mb_chr.md) | `(int $codepoint, ?string $encoding = null): string|false` | `string|false` | ✓ | ✓ |
| [`mb_convert_case()`](./builtins/string/mb_convert_case.md) | `(string $string, int $mode, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_convert_encoding()`](./builtins/string/mb_convert_encoding.md) | `(array|string $string, string $to_encoding, array|string|null $from_encoding = null): array|string|false` | `array|string|false` | ✓ | ✓ |
| [`mb_convert_kana()`](./builtins/string/mb_convert_kana.md) | `(string $string, string $mode = 'KV', ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_convert_variables()`](./builtins/string/mb_convert_variables.md) | `(string $to_encoding, array|string $from_encoding, mixed &$var, ...$vars): string|false` | `string|false` | ✓ | ✓ |
| [`mb_decode_mimeheader()`](./builtins/string/mb_decode_mimeheader.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`mb_decode_numericentity()`](./builtins/string/mb_decode_numericentity.md) | `(string $string, array $map, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_detect_encoding()`](./builtins/string/mb_detect_encoding.md) | `(string $string, array|string|null $encodings = null, bool $strict = false): string|false` | `string|false` | ✓ | ✓ |
| [`mb_detect_order()`](./builtins/string/mb_detect_order.md) | `(array|string|null $encoding = null): array|bool` | `array|bool` | ✓ | ✓ |
| [`mb_encode_mimeheader()`](./builtins/string/mb_encode_mimeheader.md) | `(string $string, ?string $charset = null, ?string $transfer_encoding = null, string $newline = "\r\n", int $indent = 0): string` | `string` | ✓ | ✓ |
| [`mb_encode_numericentity()`](./builtins/string/mb_encode_numericentity.md) | `(string $string, array $map, ?string $encoding = null, bool $hex = false): string` | `string` | ✓ | ✓ |
| [`mb_encoding_aliases()`](./builtins/string/mb_encoding_aliases.md) | `(string $encoding): array` | `array` | ✓ | ✓ |
| [`mb_ereg()`](./builtins/string/mb_ereg.md) | `(string $pattern, string $string, mixed &$matches = null): bool` | `bool` | ✓ | ✓ |
| [`mb_ereg_replace()`](./builtins/string/mb_ereg_replace.md) | `(string $pattern, string $replacement, string $string, ?string $options = null): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`mb_ereg_replace_callback()`](./builtins/string/mb_ereg_replace_callback.md) | `(string $pattern, callable $callback, string $string, ?string $options = null): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`mb_ereg_search()`](./builtins/string/mb_ereg_search.md) | `(?string $pattern = null, ?string $options = null): bool` | `bool` | ✓ | ✓ |
| [`mb_ereg_search_getpos()`](./builtins/string/mb_ereg_search_getpos.md) | `(): int` | `int` | ✓ | ✓ |
| [`mb_ereg_search_getregs()`](./builtins/string/mb_ereg_search_getregs.md) | `(): array|false` | `array|false` | ✓ | ✓ |
| [`mb_ereg_search_init()`](./builtins/string/mb_ereg_search_init.md) | `(string $string, ?string $pattern = null, ?string $options = null): bool` | `bool` | ✓ | ✓ |
| [`mb_ereg_search_pos()`](./builtins/string/mb_ereg_search_pos.md) | `(?string $pattern = null, ?string $options = null): array|false` | `array|false` | ✓ | ✓ |
| [`mb_ereg_search_regs()`](./builtins/string/mb_ereg_search_regs.md) | `(?string $pattern = null, ?string $options = null): array|false` | `array|false` | ✓ | ✓ |
| [`mb_ereg_search_setpos()`](./builtins/string/mb_ereg_search_setpos.md) | `(int $offset): bool` | `bool` | ✓ | ✓ |
| [`mb_eregi()`](./builtins/string/mb_eregi.md) | `(string $pattern, string $string, mixed &$matches = null): bool` | `bool` | ✓ | ✓ |
| [`mb_eregi_replace()`](./builtins/string/mb_eregi_replace.md) | `(string $pattern, string $replacement, string $string, ?string $options = null): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`mb_get_info()`](./builtins/string/mb_get_info.md) | `(string $type = 'all'): array|string|int|false|null` | `array|string|int|false|null` | ✓ | ✓ |
| [`mb_http_input()`](./builtins/string/mb_http_input.md) | `(?string $type = null): array|string|false` | `array|string|false` | ✓ | ✓ |
| [`mb_http_output()`](./builtins/string/mb_http_output.md) | `(?string $encoding = null): string|bool` | `string|bool` | ✓ | ✓ |
| [`mb_internal_encoding()`](./builtins/string/mb_internal_encoding.md) | `(?string $encoding = null): string|bool` | `string|bool` | ✓ | ✓ |
| [`mb_language()`](./builtins/string/mb_language.md) | `(?string $language = null): string|bool` | `string|bool` | ✓ | ✓ |
| [`mb_lcfirst()`](./builtins/string/mb_lcfirst.md) | `(string $string, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_list_encodings()`](./builtins/string/mb_list_encodings.md) | `(): array` | `array` | ✓ | ✓ |
| [`mb_ltrim()`](./builtins/string/mb_ltrim.md) | `(string $string, ?string $characters = null, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_ord()`](./builtins/string/mb_ord.md) | `(string $string, ?string $encoding = null): int|false` | `int|false` | ✓ | ✓ |
| [`mb_output_handler()`](./builtins/string/mb_output_handler.md) | `(string $string, int $status): string` | `string` | ✓ | ✓ |
| [`mb_parse_str()`](./builtins/string/mb_parse_str.md) | `(string $string, mixed &$result): bool` | `bool` | ✓ | ✓ |
| [`mb_preferred_mime_name()`](./builtins/string/mb_preferred_mime_name.md) | `(string $encoding): string|false` | `string|false` | ✓ | ✓ |
| [`mb_regex_encoding()`](./builtins/string/mb_regex_encoding.md) | `(?string $encoding = null): string|bool` | `string|bool` | ✓ | ✓ |
| [`mb_regex_set_options()`](./builtins/string/mb_regex_set_options.md) | `(?string $options = null): string` | `string` | ✓ | ✓ |
| [`mb_rtrim()`](./builtins/string/mb_rtrim.md) | `(string $string, ?string $characters = null, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_scrub()`](./builtins/string/mb_scrub.md) | `(string $string, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_send_mail()`](./builtins/string/mb_send_mail.md) | `(string $to, string $subject, string $message, array|string $additional_headers = [], ?string $additional_params = null): bool` | `bool` | ✓ | ✓ |
| [`mb_split()`](./builtins/string/mb_split.md) | `(string $pattern, string $string, int $limit = -1): array|false` | `array|false` | ✓ | ✓ |
| [`mb_str_pad()`](./builtins/string/mb_str_pad.md) | `(string $string, int $length, string $pad_string = ' ', int $pad_type = 1, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_str_split()`](./builtins/string/mb_str_split.md) | `(string $string, int $length = 1, ?string $encoding = null): array` | `array` | ✓ | ✓ |
| [`mb_strcut()`](./builtins/string/mb_strcut.md) | `(string $string, int $start, ?int $length = null, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_strimwidth()`](./builtins/string/mb_strimwidth.md) | `(string $string, int $start, int $width, string $trim_marker = '', ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_stripos()`](./builtins/string/mb_stripos.md) | `(string $haystack, string $needle, int $offset = 0, ?string $encoding = null): int|false` | `int|false` | ✓ | ✓ |
| [`mb_stristr()`](./builtins/string/mb_stristr.md) | `(string $haystack, string $needle, bool $before_needle = false, ?string $encoding = null): string|false` | `string|false` | ✓ | ✓ |
| [`mb_strlen()`](./builtins/string/mb_strlen.md) | `(string $string, ?string $encoding = null): int` | `int` | ✓ | ✓ |
| [`mb_strpos()`](./builtins/string/mb_strpos.md) | `(string $haystack, string $needle, int $offset = 0, ?string $encoding = null): int|false` | `int|false` | ✓ | ✓ |
| [`mb_strrchr()`](./builtins/string/mb_strrchr.md) | `(string $haystack, string $needle, bool $before_needle = false, ?string $encoding = null): string|false` | `string|false` | ✓ | ✓ |
| [`mb_strrichr()`](./builtins/string/mb_strrichr.md) | `(string $haystack, string $needle, bool $before_needle = false, ?string $encoding = null): string|false` | `string|false` | ✓ | ✓ |
| [`mb_strripos()`](./builtins/string/mb_strripos.md) | `(string $haystack, string $needle, int $offset = 0, ?string $encoding = null): int|false` | `int|false` | ✓ | ✓ |
| [`mb_strrpos()`](./builtins/string/mb_strrpos.md) | `(string $haystack, string $needle, int $offset = 0, ?string $encoding = null): int|false` | `int|false` | ✓ | ✓ |
| [`mb_strstr()`](./builtins/string/mb_strstr.md) | `(string $haystack, string $needle, bool $before_needle = false, ?string $encoding = null): string|false` | `string|false` | ✓ | ✓ |
| [`mb_strtolower()`](./builtins/string/mb_strtolower.md) | `(string $string, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_strtoupper()`](./builtins/string/mb_strtoupper.md) | `(string $string, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_strwidth()`](./builtins/string/mb_strwidth.md) | `(string $string, ?string $encoding = null): int` | `int` | ✓ | ✓ |
| [`mb_substitute_character()`](./builtins/string/mb_substitute_character.md) | `(string|int|null $substitute_character = null): string|int|bool` | `string|int|bool` | ✓ | ✓ |
| [`mb_substr()`](./builtins/string/mb_substr.md) | `(string $string, int $start, ?int $length = null, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_substr_count()`](./builtins/string/mb_substr_count.md) | `(string $haystack, string $needle, ?string $encoding = null): int` | `int` | ✓ | ✓ |
| [`mb_trim()`](./builtins/string/mb_trim.md) | `(string $string, ?string $characters = null, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`mb_ucfirst()`](./builtins/string/mb_ucfirst.md) | `(string $string, ?string $encoding = null): string` | `string` | ✓ | ✓ |
| [`md5()`](./builtins/string/md5.md) | `(string $string, bool $binary = false): string` | `string` | ✓ | ✓ |
| [`metaphone()`](./builtins/string/metaphone.md) | `(string $string, int $max_phonemes = 0): string` | `string` | ✓ | ✓ |
| [`mhash()`](./builtins/string/mhash.md) | `(int $algo, string $data, ?string $key = null): string|false` | `string|false` | ✓ | ✓ |
| [`mhash_count()`](./builtins/string/mhash_count.md) | `(): int` | `int` | ✓ | ✓ |
| [`mhash_get_block_size()`](./builtins/string/mhash_get_block_size.md) | `(int $algo): int|false` | `int|false` | ✓ | ✓ |
| [`mhash_get_hash_name()`](./builtins/string/mhash_get_hash_name.md) | `(int $algo): string|false` | `string|false` | ✓ | ✓ |
| [`mhash_keygen_s2k()`](./builtins/string/mhash_keygen_s2k.md) | `(int $algo, string $password, string $salt, int $length): string|false` | `string|false` | ✓ | ✓ |
| [`nl2br()`](./builtins/string/nl2br.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`nl_langinfo()`](./builtins/string/nl_langinfo.md) | `(int $item): string|false` | `string|false` | ✓ | ✓ |
| [`number_format()`](./builtins/string/number_format.md) | `(float $num, int $decimals = 0, string $decimal_separator = '.', string $thousands_separator = ','): string` | `string` | ✓ | ✓ |
| [`openssl_cipher_iv_length()`](./builtins/string/openssl_cipher_iv_length.md) | `(string $cipher_algo): mixed` | `mixed` | ✓ | ✓ |
| [`openssl_decrypt()`](./builtins/string/openssl_decrypt.md) | `(string $data, string $cipher_algo, string $passphrase, int $options = 0, string $iv = '', mixed $tag = null, string $aad = ''): mixed` | `mixed` | ✓ | ✓ |
| [`openssl_encrypt()`](./builtins/string/openssl_encrypt.md) | `(string $data, string $cipher_algo, string $passphrase, int $options = 0, string $iv = '', mixed &$tag = null, string $aad = '', int $tag_length = 16): mixed` | `mixed` | ✓ | ✓ |
| [`openssl_get_cipher_methods()`](./builtins/string/openssl_get_cipher_methods.md) | `(bool $aliases = false): array` | `array` | ✓ | ✓ |
| [`ord()`](./builtins/string/ord.md) | `(string $character): int` | `int` | ✓ | ✓ |
| [`pack()`](./builtins/string/pack.md) | `(string $format, ...$values): string` | `string` | ✓ | - |
| [`parse_str()`](./builtins/string/parse_str.md) | `(string $string, array &$result): void` | `void` | ✓ | - |
| [`parse_url()`](./builtins/string/parse_url.md) | `(string $url, int $component = -1): mixed` | `mixed` | ✓ | ✓ |
| [`printf()`](./builtins/string/printf.md) | `(string $format, ...$values): int` | `int` | ✓ | ✓ |
| [`quoted_printable_decode()`](./builtins/string/quoted_printable_decode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`quoted_printable_encode()`](./builtins/string/quoted_printable_encode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`quotemeta()`](./builtins/string/quotemeta.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`rawurldecode()`](./builtins/string/rawurldecode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`rawurlencode()`](./builtins/string/rawurlencode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`rtrim()`](./builtins/string/rtrim.md) | `(string $string, string $characters = " \n\r\t\x0B\x0C\x00"): string` | `string` | ✓ | ✓ |
| [`setlocale()`](./builtins/string/setlocale.md) | `(int $category, mixed $locales, ...$rest): string|false` | `string|false` | ✓ | ✓ |
| [`sha1()`](./builtins/string/sha1.md) | `(string $string, bool $binary = false): string` | `string` | ✓ | ✓ |
| [`similar_text()`](./builtins/string/similar_text.md) | `(string $string1, string $string2, &$percent = null): int` | `int` | ✓ | ✓ |
| [`soundex()`](./builtins/string/soundex.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`sprintf()`](./builtins/string/sprintf.md) | `(string $format, ...$values): string` | `string` | ✓ | ✓ |
| [`sscanf()`](./builtins/string/sscanf.md) | `(string $string, string $format, ...$vars): array` | `array` | ✓ | ✓ |
| [`str_contains()`](./builtins/string/str_contains.md) | `(string $haystack, string $needle): bool` | `bool` | ✓ | ✓ |
| [`str_decrement()`](./builtins/string/str_decrement.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`str_ends_with()`](./builtins/string/str_ends_with.md) | `(string $haystack, string $needle): bool` | `bool` | ✓ | ✓ |
| [`str_getcsv()`](./builtins/string/str_getcsv.md) | `(string $string, string $separator = ',', string $enclosure = '"', string $escape = '\\'): array` | `array` | ✓ | ✓ |
| [`str_increment()`](./builtins/string/str_increment.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`str_ireplace()`](./builtins/string/str_ireplace.md) | `(string $search, string $replace, string $subject, int $count = null): string` | `string` | ✓ | ✓ |
| [`str_pad()`](./builtins/string/str_pad.md) | `(string $string, int $length, string $pad_string = ' ', int $pad_type = 1): string` | `string` | ✓ | ✓ |
| [`str_repeat()`](./builtins/string/str_repeat.md) | `(string $string, int $times): string` | `string` | ✓ | ✓ |
| [`str_replace()`](./builtins/string/str_replace.md) | `(string $search, string $replace, string $subject, int $count = null): string` | `string` | ✓ | ✓ |
| [`str_shuffle()`](./builtins/string/str_shuffle.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`str_split()`](./builtins/string/str_split.md) | `(string $string, int $length = 1): array` | `array` | ✓ | ✓ |
| [`str_starts_with()`](./builtins/string/str_starts_with.md) | `(string $haystack, string $needle): bool` | `bool` | ✓ | ✓ |
| [`str_word_count()`](./builtins/string/str_word_count.md) | `(string $string, int $format = 0, ?string $characters = null): array|int` | `array|int` | ✓ | ✓ |
| [`strcasecmp()`](./builtins/string/strcasecmp.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`strchr()`](./builtins/string/strchr.md) | `(string $haystack, string $needle, bool $before_needle = false): mixed` | `mixed` | ✓ | ✓ |
| [`strcmp()`](./builtins/string/strcmp.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`strcoll()`](./builtins/string/strcoll.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`strcspn()`](./builtins/string/strcspn.md) | `(string $string, string $characters, int $offset = 0, ?int $length = null): int` | `int` | ✓ | ✓ |
| [`strip_tags()`](./builtins/string/strip_tags.md) | `(string $string, array|string|null $allowed_tags = null): string` | `string` | ✓ | ✓ |
| [`stripcslashes()`](./builtins/string/stripcslashes.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`stripos()`](./builtins/string/stripos.md) | `(string $haystack, string $needle, int $offset = 0): mixed` | `mixed` | ✓ | ✓ |
| [`stripslashes()`](./builtins/string/stripslashes.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`strlen()`](./builtins/string/strlen.md) | `(string $string): int` | `int` | ✓ | ✓ |
| [`strnatcasecmp()`](./builtins/string/strnatcasecmp.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`strnatcmp()`](./builtins/string/strnatcmp.md) | `(string $string1, string $string2): int` | `int` | ✓ | ✓ |
| [`strncasecmp()`](./builtins/string/strncasecmp.md) | `(string $string1, string $string2, int $length): int` | `int` | ✓ | ✓ |
| [`strncmp()`](./builtins/string/strncmp.md) | `(string $string1, string $string2, int $length): int` | `int` | ✓ | ✓ |
| [`strpos()`](./builtins/string/strpos.md) | `(string $haystack, string $needle, int $offset = 0): mixed` | `mixed` | ✓ | ✓ |
| [`strrchr()`](./builtins/string/strrchr.md) | `(string $haystack, string $needle, bool $before_needle = false): string|false` | `string|false` | ✓ | ✓ |
| [`strrev()`](./builtins/string/strrev.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`strripos()`](./builtins/string/strripos.md) | `(string $haystack, string $needle, int $offset = 0): mixed` | `mixed` | ✓ | ✓ |
| [`strrpos()`](./builtins/string/strrpos.md) | `(string $haystack, string $needle, int $offset = 0): mixed` | `mixed` | ✓ | ✓ |
| [`strspn()`](./builtins/string/strspn.md) | `(string $string, string $characters, int $offset = 0, ?int $length = null): int` | `int` | ✓ | ✓ |
| [`strstr()`](./builtins/string/strstr.md) | `(string $haystack, string $needle, bool $before_needle = false): mixed` | `mixed` | ✓ | ✓ |
| [`strtok()`](./builtins/string/strtok.md) | `(string $string, ?string $token = null): string|false` | `string|false` | ✓ | ✓ |
| [`strtolower()`](./builtins/string/strtolower.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`strtoupper()`](./builtins/string/strtoupper.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`strtr()`](./builtins/string/strtr.md) | `(string $string, array|string $from, ?string $to = null): string` | `string` | ✓ | ✓ |
| [`substr()`](./builtins/string/substr.md) | `(string $string, int $offset, ?int $length = null): string` | `string` | ✓ | ✓ |
| [`substr_compare()`](./builtins/string/substr_compare.md) | `(string $haystack, string $needle, int $offset, ?int $length = null, bool $case_insensitive = false): int` | `int` | ✓ | ✓ |
| [`substr_count()`](./builtins/string/substr_count.md) | `(string $haystack, string $needle, int $offset = 0, mixed $length = null): int` | `int` | ✓ | - |
| [`substr_replace()`](./builtins/string/substr_replace.md) | `(string $string, string $replace, int $offset, int $length = null): string` | `string` | ✓ | ✓ |
| [`token_get_all()`](./builtins/string/token_get_all.md) | `(string $code, int $flags = 0): array` | `array` | ✓ | ✓ |
| [`token_name()`](./builtins/string/token_name.md) | `(int $id): string` | `string` | ✓ | ✓ |
| [`trim()`](./builtins/string/trim.md) | `(string $string, string $characters = " \n\r\t\x0B\x0C\x00"): string` | `string` | ✓ | ✓ |
| [`ucfirst()`](./builtins/string/ucfirst.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`ucwords()`](./builtins/string/ucwords.md) | `(string $string, string $separators = " \t\r\n\x0C\x0B"): string` | `string` | ✓ | ✓ |
| [`unpack()`](./builtins/string/unpack.md) | `(string $format, string $string, int $offset = 0): array|false` | `array|false` | ✓ | ✓ |
| [`urldecode()`](./builtins/string/urldecode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`urlencode()`](./builtins/string/urlencode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`utf8_decode()`](./builtins/string/utf8_decode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`utf8_encode()`](./builtins/string/utf8_encode.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`version_compare()`](./builtins/string/version_compare.md) | `(string $version1, string $version2, ?string $operator = null): int|bool` | `int|bool` | ✓ | ✓ |
| [`vprintf()`](./builtins/string/vprintf.md) | `(string $format, array $values): int` | `int` | ✓ | ✓ |
| [`vsprintf()`](./builtins/string/vsprintf.md) | `(string $format, array $values): string` | `string` | ✓ | ✓ |
| [`wordwrap()`](./builtins/string/wordwrap.md) | `(string $string, int $width = 75, string $break = "\n", bool $cut_long_words = false): string` | `string` | ✓ | ✓ |
| [`tidy_access_count()`](./builtins/tidy/tidy_access_count.md) | `(mixed $tidy): int` | `int` | ✓ | ✓ |
| [`tidy_clean_repair()`](./builtins/tidy/tidy_clean_repair.md) | `(mixed $tidy): bool` | `bool` | ✓ | ✓ |
| [`tidy_config_count()`](./builtins/tidy/tidy_config_count.md) | `(mixed $tidy): int` | `int` | ✓ | ✓ |
| [`tidy_diagnose()`](./builtins/tidy/tidy_diagnose.md) | `(mixed $tidy): bool` | `bool` | ✓ | ✓ |
| [`tidy_error_count()`](./builtins/tidy/tidy_error_count.md) | `(mixed $tidy): int` | `int` | ✓ | ✓ |
| [`tidy_get_body()`](./builtins/tidy/tidy_get_body.md) | `(mixed $tidy): mixed` | `mixed` | ✓ | ✓ |
| [`tidy_get_config()`](./builtins/tidy/tidy_get_config.md) | `(mixed $tidy): array` | `array` | ✓ | ✓ |
| [`tidy_get_error_buffer()`](./builtins/tidy/tidy_get_error_buffer.md) | `(mixed $tidy): string|false` | `string|false` | ✓ | ✓ |
| [`tidy_get_head()`](./builtins/tidy/tidy_get_head.md) | `(mixed $tidy): mixed` | `mixed` | ✓ | ✓ |
| [`tidy_get_html()`](./builtins/tidy/tidy_get_html.md) | `(mixed $tidy): mixed` | `mixed` | ✓ | ✓ |
| [`tidy_get_html_ver()`](./builtins/tidy/tidy_get_html_ver.md) | `(mixed $tidy): int` | `int` | ✓ | ✓ |
| [`tidy_get_opt_doc()`](./builtins/tidy/tidy_get_opt_doc.md) | `(mixed $tidy, string $option): string|false` | `string|false` | ✓ | ✓ |
| [`tidy_get_output()`](./builtins/tidy/tidy_get_output.md) | `(mixed $tidy): string` | `string` | ✓ | ✓ |
| [`tidy_get_release()`](./builtins/tidy/tidy_get_release.md) | `(): string` | `string` | ✓ | ✓ |
| [`tidy_get_root()`](./builtins/tidy/tidy_get_root.md) | `(mixed $tidy): mixed` | `mixed` | ✓ | ✓ |
| [`tidy_get_status()`](./builtins/tidy/tidy_get_status.md) | `(mixed $tidy): int` | `int` | ✓ | ✓ |
| [`tidy_getopt()`](./builtins/tidy/tidy_getopt.md) | `(mixed $tidy, string $option): string|int|bool` | `string|int|bool` | ✓ | ✓ |
| [`tidy_is_xhtml()`](./builtins/tidy/tidy_is_xhtml.md) | `(mixed $tidy): bool` | `bool` | ✓ | ✓ |
| [`tidy_is_xml()`](./builtins/tidy/tidy_is_xml.md) | `(mixed $tidy): bool` | `bool` | ✓ | ✓ |
| [`tidy_parse_file()`](./builtins/tidy/tidy_parse_file.md) | `(string $filename, array|string|null $config = null, ?string $encoding = null, bool $useIncludePath = false): mixed` | `mixed` | ✓ | ✓ |
| [`tidy_parse_string()`](./builtins/tidy/tidy_parse_string.md) | `(string $string, array|string|null $config = null, ?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`tidy_repair_file()`](./builtins/tidy/tidy_repair_file.md) | `(string $filename, array|string|null $config = null, ?string $encoding = null, bool $useIncludePath = false): string|false` | `string|false` | ✓ | ✓ |
| [`tidy_repair_string()`](./builtins/tidy/tidy_repair_string.md) | `(string $string, array|string|null $config = null, ?string $encoding = null): string|false` | `string|false` | ✓ | ✓ |
| [`tidy_warning_count()`](./builtins/tidy/tidy_warning_count.md) | `(mixed $tidy): int` | `int` | ✓ | ✓ |
| [`boolval()`](./builtins/type/boolval.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`ctype_alnum()`](./builtins/type/ctype_alnum.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_alpha()`](./builtins/type/ctype_alpha.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_cntrl()`](./builtins/type/ctype_cntrl.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_digit()`](./builtins/type/ctype_digit.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_graph()`](./builtins/type/ctype_graph.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_lower()`](./builtins/type/ctype_lower.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_print()`](./builtins/type/ctype_print.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_punct()`](./builtins/type/ctype_punct.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_space()`](./builtins/type/ctype_space.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_upper()`](./builtins/type/ctype_upper.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`ctype_xdigit()`](./builtins/type/ctype_xdigit.md) | `(mixed $text): bool` | `bool` | ✓ | ✓ |
| [`doubleval()`](./builtins/type/doubleval.md) | `(mixed $value): float` | `float` | ✓ | ✓ |
| [`floatval()`](./builtins/type/floatval.md) | `(mixed $value): float` | `float` | ✓ | ✓ |
| [`get_debug_type()`](./builtins/type/get_debug_type.md) | `(mixed $value): string` | `string` | ✓ | ✓ |
| [`get_resource_id()`](./builtins/type/get_resource_id.md) | `(resource $resource): int` | `int` | ✓ | ✓ |
| [`get_resource_type()`](./builtins/type/get_resource_type.md) | `(resource $resource): string` | `string` | ✓ | ✓ |
| [`gettype()`](./builtins/type/gettype.md) | `(mixed $value): string` | `string` | ✓ | ✓ |
| [`intval()`](./builtins/type/intval.md) | `(mixed $value, int $base = 10): int` | `int` | ✓ | ✓ |
| [`is_array()`](./builtins/type/is_array.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_bool()`](./builtins/type/is_bool.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_callable()`](./builtins/type/is_callable.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_countable()`](./builtins/type/is_countable.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_double()`](./builtins/type/is_double.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_float()`](./builtins/type/is_float.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_int()`](./builtins/type/is_int.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_integer()`](./builtins/type/is_integer.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_iterable()`](./builtins/type/is_iterable.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_long()`](./builtins/type/is_long.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_null()`](./builtins/type/is_null.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_numeric()`](./builtins/type/is_numeric.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_object()`](./builtins/type/is_object.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_real()`](./builtins/type/is_real.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_resource()`](./builtins/type/is_resource.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_scalar()`](./builtins/type/is_scalar.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`is_string()`](./builtins/type/is_string.md) | `(mixed $value): bool` | `bool` | ✓ | ✓ |
| [`settype()`](./builtins/type/settype.md) | `(mixed &$var, string $type): bool` | `bool` | ✓ | ✓ |
| [`strval()`](./builtins/type/strval.md) | `(mixed $value): string` | `string` | ✓ | ✓ |
| [`var_export()`](./builtins/type/var_export.md) | `(mixed $value, bool $return = false): mixed` | `mixed` | ✓ | - |
| [`url_percent_encode()`](./builtins/uri/url_percent_encode.md) | `(string $input, mixed $mode): string` | `string` | ✓ | - |
| [`error_log()`](./builtins/web/error_log.md) | `(string $message, int $message_type = 0, ?string $destination = null, ?string $additional_headers = null): bool` | `bool` | ✓ | - |
| [`ini_get()`](./builtins/web/ini_get.md) | `(string $option): mixed` | `mixed` | ✓ | - |
| [`ini_get_all()`](./builtins/web/ini_get_all.md) | `(?string $extension = null, bool $details = true): array|false` | `array|false` | ✓ | - |
| [`ini_set()`](./builtins/web/ini_set.md) | `(string $option, string|int|float|bool|null $value): string|false` | `string|false` | ✓ | - |
| [`session_abort()`](./builtins/web/session_abort.md) | `(): bool` | `bool` | ✓ | - |
| [`session_cache_expire()`](./builtins/web/session_cache_expire.md) | `(?int $value = null): mixed` | `mixed` | ✓ | - |
| [`session_cache_limiter()`](./builtins/web/session_cache_limiter.md) | `(?string $value = null): mixed` | `mixed` | ✓ | - |
| [`session_commit()`](./builtins/web/session_commit.md) | `(): bool` | `bool` | ✓ | - |
| [`session_create_id()`](./builtins/web/session_create_id.md) | `(string $prefix = ''): mixed` | `mixed` | ✓ | - |
| [`session_decode()`](./builtins/web/session_decode.md) | `(string $data): bool` | `bool` | ✓ | - |
| [`session_destroy()`](./builtins/web/session_destroy.md) | `(): bool` | `bool` | ✓ | - |
| [`session_encode()`](./builtins/web/session_encode.md) | `(): mixed` | `mixed` | ✓ | - |
| [`session_gc()`](./builtins/web/session_gc.md) | `(): mixed` | `mixed` | ✓ | - |
| [`session_get_cookie_params()`](./builtins/web/session_get_cookie_params.md) | `(): array` | `array` | ✓ | - |
| [`session_id()`](./builtins/web/session_id.md) | `(?string $id = null): mixed` | `mixed` | ✓ | - |
| [`session_module_name()`](./builtins/web/session_module_name.md) | `(?string $module = null): mixed` | `mixed` | ✓ | - |
| [`session_name()`](./builtins/web/session_name.md) | `(?string $name = null): mixed` | `mixed` | ✓ | - |
| [`session_regenerate_id()`](./builtins/web/session_regenerate_id.md) | `(bool $delete_old = false): bool` | `bool` | ✓ | - |
| [`session_register_shutdown()`](./builtins/web/session_register_shutdown.md) | `(): void` | `void` | ✓ | - |
| [`session_reset()`](./builtins/web/session_reset.md) | `(): bool` | `bool` | ✓ | - |
| [`session_save_path()`](./builtins/web/session_save_path.md) | `(?string $path = null): mixed` | `mixed` | ✓ | - |
| [`session_set_cookie_params()`](./builtins/web/session_set_cookie_params.md) | `(...$args): bool` | `bool` | ✓ | - |
| [`session_set_save_handler()`](./builtins/web/session_set_save_handler.md) | `(mixed $handler_or_open = null, mixed $register_or_close = true, mixed $read = null, mixed $write = null, mixed $destroy = null, mixed $gc = null, mixed $create_sid = null, mixed $validate_id = null, mixed $update_timestamp = null): bool` | `bool` | ✓ | - |
| [`session_start()`](./builtins/web/session_start.md) | `(mixed $options = []): bool` | `bool` | ✓ | - |
| [`session_status()`](./builtins/web/session_status.md) | `(): int` | `int` | ✓ | - |
| [`session_unset()`](./builtins/web/session_unset.md) | `(): bool` | `bool` | ✓ | - |
| [`session_write_close()`](./builtins/web/session_write_close.md) | `(): bool` | `bool` | ✓ | - |
| [`setcookie()`](./builtins/web/setcookie.md) | `(mixed $name, mixed $value = '', mixed $expires = 0, mixed $path = '', mixed $domain = '', mixed $secure = false, mixed $httponly = false): mixed` | `mixed` | ✓ | - |
| [`setrawcookie()`](./builtins/web/setrawcookie.md) | `(mixed $name, mixed $value = '', mixed $expires = 0, mixed $path = '', mixed $domain = '', mixed $secure = false, mixed $httponly = false): mixed` | `mixed` | ✓ | - |
| [`simplexml_import_dom()`](./builtins/xml/simplexml_import_dom.md) | `(object $node, ?string $class_name = 'SimpleXMLElement'): ?SimpleXMLElement` | `?SimpleXMLElement` | ✓ | ✓ |
| [`simplexml_load_file()`](./builtins/xml/simplexml_load_file.md) | `(string $filename, ?string $class_name = 'SimpleXMLElement', int $options = 0, string $namespace_or_prefix = '', bool $is_prefix = false): SimpleXMLElement|false` | `SimpleXMLElement|false` | ✓ | ✓ |
| [`simplexml_load_string()`](./builtins/xml/simplexml_load_string.md) | `(string $data, ?string $class_name = 'SimpleXMLElement', int $options = 0, string $namespace_or_prefix = '', bool $is_prefix = false): SimpleXMLElement|false` | `SimpleXMLElement|false` | ✓ | ✓ |
| [`xml_error_string()`](./builtins/xml/xml_error_string.md) | `(int $error_code): ?string` | `?string` | ✓ | ✓ |
| [`xml_get_current_byte_index()`](./builtins/xml/xml_get_current_byte_index.md) | `(mixed $parser): int` | `int` | ✓ | ✓ |
| [`xml_get_current_column_number()`](./builtins/xml/xml_get_current_column_number.md) | `(mixed $parser): int` | `int` | ✓ | ✓ |
| [`xml_get_current_line_number()`](./builtins/xml/xml_get_current_line_number.md) | `(mixed $parser): int` | `int` | ✓ | ✓ |
| [`xml_get_error_code()`](./builtins/xml/xml_get_error_code.md) | `(mixed $parser): int` | `int` | ✓ | ✓ |
| [`xml_parse()`](./builtins/xml/xml_parse.md) | `(mixed $parser, string $data, bool $is_final = false): int` | `int` | ✓ | ✓ |
| [`xml_parse_into_struct()`](./builtins/xml/xml_parse_into_struct.md) | `(mixed $parser, string $data, mixed &$values, mixed &$index = null): int` | `int` | ✓ | ✓ |
| [`xml_parser_create()`](./builtins/xml/xml_parser_create.md) | `(?string $encoding = null): mixed` | `mixed` | ✓ | ✓ |
| [`xml_parser_create_ns()`](./builtins/xml/xml_parser_create_ns.md) | `(?string $encoding = null, string $separator = ':'): mixed` | `mixed` | ✓ | ✓ |
| [`xml_parser_free()`](./builtins/xml/xml_parser_free.md) | `(mixed $parser): bool` | `bool` | ✓ | ✓ |
| [`xml_parser_get_option()`](./builtins/xml/xml_parser_get_option.md) | `(mixed $parser, int $option): mixed` | `mixed` | ✓ | ✓ |
| [`xml_parser_set_option()`](./builtins/xml/xml_parser_set_option.md) | `(mixed $parser, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`xml_set_character_data_handler()`](./builtins/xml/xml_set_character_data_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_default_handler()`](./builtins/xml/xml_set_default_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_element_handler()`](./builtins/xml/xml_set_element_handler.md) | `(mixed $parser, mixed $start_handler, mixed $end_handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_end_namespace_decl_handler()`](./builtins/xml/xml_set_end_namespace_decl_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_external_entity_ref_handler()`](./builtins/xml/xml_set_external_entity_ref_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_notation_decl_handler()`](./builtins/xml/xml_set_notation_decl_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_object()`](./builtins/xml/xml_set_object.md) | `(mixed $parser, mixed $object): bool` | `bool` | ✓ | ✓ |
| [`xml_set_processing_instruction_handler()`](./builtins/xml/xml_set_processing_instruction_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_start_namespace_decl_handler()`](./builtins/xml/xml_set_start_namespace_decl_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xml_set_unparsed_entity_decl_handler()`](./builtins/xml/xml_set_unparsed_entity_decl_handler.md) | `(mixed $parser, mixed $handler): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_attribute()`](./builtins/xml/xmlwriter_end_attribute.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_cdata()`](./builtins/xml/xmlwriter_end_cdata.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_comment()`](./builtins/xml/xmlwriter_end_comment.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_document()`](./builtins/xml/xmlwriter_end_document.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_dtd()`](./builtins/xml/xmlwriter_end_dtd.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_dtd_attlist()`](./builtins/xml/xmlwriter_end_dtd_attlist.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_dtd_element()`](./builtins/xml/xmlwriter_end_dtd_element.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_dtd_entity()`](./builtins/xml/xmlwriter_end_dtd_entity.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_element()`](./builtins/xml/xmlwriter_end_element.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_end_pi()`](./builtins/xml/xmlwriter_end_pi.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_flush()`](./builtins/xml/xmlwriter_flush.md) | `(mixed $writer, bool $empty = true): mixed` | `mixed` | ✓ | ✓ |
| [`xmlwriter_full_end_element()`](./builtins/xml/xmlwriter_full_end_element.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_open_memory()`](./builtins/xml/xmlwriter_open_memory.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`xmlwriter_open_uri()`](./builtins/xml/xmlwriter_open_uri.md) | `(string $uri): mixed` | `mixed` | ✓ | ✓ |
| [`xmlwriter_output_memory()`](./builtins/xml/xmlwriter_output_memory.md) | `(mixed $writer, bool $flush = true): string` | `string` | ✓ | ✓ |
| [`xmlwriter_set_indent()`](./builtins/xml/xmlwriter_set_indent.md) | `(mixed $writer, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_set_indent_string()`](./builtins/xml/xmlwriter_set_indent_string.md) | `(mixed $writer, string $indentation): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_attribute()`](./builtins/xml/xmlwriter_start_attribute.md) | `(mixed $writer, string $name): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_attribute_ns()`](./builtins/xml/xmlwriter_start_attribute_ns.md) | `(mixed $writer, ?string $prefix, string $name, ?string $namespace): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_cdata()`](./builtins/xml/xmlwriter_start_cdata.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_comment()`](./builtins/xml/xmlwriter_start_comment.md) | `(mixed $writer): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_document()`](./builtins/xml/xmlwriter_start_document.md) | `(mixed $writer, ?string $version = '1.0', ?string $encoding = null, ?string $standalone = null): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_dtd()`](./builtins/xml/xmlwriter_start_dtd.md) | `(mixed $writer, string $qualifiedName, ?string $publicId = null, ?string $systemId = null): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_dtd_attlist()`](./builtins/xml/xmlwriter_start_dtd_attlist.md) | `(mixed $writer, string $name): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_dtd_element()`](./builtins/xml/xmlwriter_start_dtd_element.md) | `(mixed $writer, string $qualifiedName): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_dtd_entity()`](./builtins/xml/xmlwriter_start_dtd_entity.md) | `(mixed $writer, string $name, bool $isParam): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_element()`](./builtins/xml/xmlwriter_start_element.md) | `(mixed $writer, string $name): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_element_ns()`](./builtins/xml/xmlwriter_start_element_ns.md) | `(mixed $writer, ?string $prefix, string $name, ?string $namespace): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_start_pi()`](./builtins/xml/xmlwriter_start_pi.md) | `(mixed $writer, string $target): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_text()`](./builtins/xml/xmlwriter_text.md) | `(mixed $writer, string $content): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_attribute()`](./builtins/xml/xmlwriter_write_attribute.md) | `(mixed $writer, string $name, string $value): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_attribute_ns()`](./builtins/xml/xmlwriter_write_attribute_ns.md) | `(mixed $writer, ?string $prefix, string $name, ?string $namespace, string $value): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_cdata()`](./builtins/xml/xmlwriter_write_cdata.md) | `(mixed $writer, string $content): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_comment()`](./builtins/xml/xmlwriter_write_comment.md) | `(mixed $writer, string $content): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_dtd()`](./builtins/xml/xmlwriter_write_dtd.md) | `(mixed $writer, string $name, ?string $publicId = null, ?string $systemId = null, ?string $content = null): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_dtd_attlist()`](./builtins/xml/xmlwriter_write_dtd_attlist.md) | `(mixed $writer, string $name, string $content): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_dtd_element()`](./builtins/xml/xmlwriter_write_dtd_element.md) | `(mixed $writer, string $name, string $content): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_dtd_entity()`](./builtins/xml/xmlwriter_write_dtd_entity.md) | `(mixed $writer, string $name, string $content, bool $isParam = false, ?string $publicId = null, ?string $systemId = null, ?string $notationData = null): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_element()`](./builtins/xml/xmlwriter_write_element.md) | `(mixed $writer, string $name, ?string $content = null): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_element_ns()`](./builtins/xml/xmlwriter_write_element_ns.md) | `(mixed $writer, ?string $prefix, string $name, ?string $namespace, ?string $content = null): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_pi()`](./builtins/xml/xmlwriter_write_pi.md) | `(mixed $writer, string $target, string $content): bool` | `bool` | ✓ | ✓ |
| [`xmlwriter_write_raw()`](./builtins/xml/xmlwriter_write_raw.md) | `(mixed $writer, string $content): bool` | `bool` | ✓ | ✓ |
