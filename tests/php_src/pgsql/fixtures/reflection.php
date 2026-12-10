<?php
function describe_pg_class(ReflectionClass $class): void {
    echo $class->getName(), ' ', $class->getExtensionName(), ' ', $class->isFinal() ? 'final' : 'open', ' ';
    echo $class->isInternal() ? 'internal' : 'user', ' ', count($class->getMethods()), ' ', count($class->getProperties()), ' ';
    echo $class->isInstantiable() ? 'instantiable' : 'abstract', ' ', $class->isCloneable() ? 'cloneable' : 'uncloneable', ' ';
    echo $class->getConstructor() === null ? 'no constructor' : 'constructor', "\n";
}

function describe_pg_function(ReflectionFunction $function): void {
    echo $function->getName(), ' ', $function->getExtensionName(), '(';
    foreach ($function->getParameters() as $parameter) {
        echo (string) $parameter->getType(), ' $', $parameter->getName();
        if ($parameter->isDefaultValueAvailable()) {
            echo '=', json_encode($parameter->getDefaultValue());
        }
        echo ',';
    }
    $returnType = (string) $function->getReturnType();
    echo ')', $returnType === '' ? '' : ' ' . $returnType, "\n";
}

var_dump(extension_loaded('pgsql'), function_exists('pg_service'), defined('PGSQL_CONNECTION_SSL_STARTUP'));
$alias = new ReflectionFunction('pg_numrows');
var_dump($alias->isDeprecated(), $alias->getAttributes()[0]->getName(), $alias->getAttributes()[0]->getArguments());
describe_pg_class(new ReflectionClass('PgSql\\Connection'));
describe_pg_class(new ReflectionClass('PgSql\\Result'));
describe_pg_class(new ReflectionClass('PgSql\\Lob'));
$constants = get_defined_constants(true)['pgsql'];
foreach ($constants as $name => $value) {
    if ($name === 'PGSQL_LIBPQ_VERSION' || $name === 'PGSQL_LIBPQ_VERSION_STR') {
        echo $name, ' ', gettype($value), "\n";
    } else {
        echo $name, ' ', $value, "\n";
    }
}
$functions = get_extension_funcs('pgsql');
echo implode(' ', $functions), "\n";
foreach ($functions as $name) {
    describe_pg_function(new ReflectionFunction($name));
}
