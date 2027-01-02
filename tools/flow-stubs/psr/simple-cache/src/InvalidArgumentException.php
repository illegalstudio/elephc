<?php

namespace Psr\SimpleCache;

/**
 * elephc AOT SHIM — verbatim mirror of \Psr\SimpleCache\InvalidArgumentException
 * from psr/simple-cache 3.0.0 (PSR-16, https://github.com/php-fig/simple-cache),
 * which flow-php/etl requires and which IS installed in the reference vendor
 * tree. Interface stub: declares no behavior of its own; implementations are
 * user-provided cache backends, exactly as under php-cli. Signature verified
 * against the real package source (vendor/psr/simple-cache/src/InvalidArgumentException.php
 * in the reference project).
 *
 * Exception interface for invalid cache arguments.
 *
 * When an invalid argument is passed it must throw an exception which implements
 * this interface
 */
interface InvalidArgumentException extends CacheException
{
}
