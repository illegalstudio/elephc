<?php
function pg_fetch_object(PgSql\Result $result, ?int $row = null, string $class = "stdClass", array $constructor_args = []): object|false {
    $interface = "";
    $known = strtolower($class) === "stdclass";
    if (!$known) {
        foreach (get_declared_classes() as $name) {
            if (strcasecmp($name, $class) === 0) {
                $class = $name;
                $known = true;
                break;
            }
        }
    }
    if (!$known) {
        foreach (get_declared_interfaces() as $name) {
            if (strcasecmp($name, $class) === 0) {
                $interface = $name;
                $known = true;
                break;
            }
        }
    }
    if (!$known) {
        $runtime = __elephc_pg_runtime_fetch($result, $row, $class, $constructor_args);
        if ($runtime !== null) { return $runtime; }
        throw new TypeError("pg_fetch_object(): Argument #3 (\$class) must be a valid class name, " . $class . " given");
    }
    $fields = __elephc_pg_object_row($result, $row);
    if ($fields === false) {
        return false;
    }
    if ($interface !== "") {
        throw new Error("Cannot instantiate interface " . $interface);
    }
    if (strtolower($class) === "stdclass") {
        if (count($constructor_args)) {
            $message = "pg_fetch_object(): Argument #3 (\$class) must be empty when the specified class (stdClass) does not have a constructor";
            if (PHP_VERSION_ID < 80300) { throw new Exception($message); }
            throw new ValueError($message);
        }
        $object = new stdClass();
        foreach ($fields as $name => $value) {
            $object->{$name} = $value;
        }
        return $object;
    }
    $instance = __elephc_new_without_constructor($class);
    $direct = !method_exists($class, "__set");
    $hasConstructor = __elephc_class_has_constructor($class);
    try {
        foreach ($fields as $name => $value) {
            if (!__elephc_pg_hydrate_property($instance, (string)$name, $value, $direct)) {
                $instance->{$name} = $value;
            }
        }
    } catch (Throwable $fieldError) {
        if (PHP_VERSION_ID < 80200 && $hasConstructor) {
            throw new Exception("Could not execute " . $class . "::__construct()", 0, $fieldError);
        }
        throw $fieldError;
    }
    if ($hasConstructor) {
        call_user_func_array([$instance, "__construct"], $constructor_args);
    } elseif (count($constructor_args)) {
        $message = "pg_fetch_object(): Argument #3 (\$class) must be empty when the specified class (" . $class . ") does not have a constructor";
        if (PHP_VERSION_ID < 80300) { throw new Exception($message); }
        throw new ValueError($message);
    }
    return $instance;
}

function __elephc_pg_jump_warning(PgSql\Result $result, int $row, string $caller): void {
    $index = PHP_VERSION_ID < 80100
        ? get_resource_id(__elephc_pg_legacy_handle($result, 13))
        : spl_object_id($result);
    __elephc_builtin_warning($caller . "(): Unable to jump to row " . $row . " on PostgreSQL result index " . $index);
}

function __elephc_pg_object_row(mixed $result, ?int $row): array|false {
    if (PHP_VERSION_ID < 80100 && is_resource($result)) {
        $result = __elephc_pg_legacy_handle($result, 0);
    }
    if ($row !== null) {
        if ($row < 0) {
            throw new ValueError("pg_fetch_object(): Argument #2 (\$row) must be greater than or equal to 0");
        }
        if ($row >= pg_num_rows($result)) {
            __elephc_pg_jump_warning($result, $row, "pg_fetch_object");
            return false;
        }
    }
    return pg_fetch_assoc($result, $row);
}
