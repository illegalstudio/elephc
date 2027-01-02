<?php

namespace Psr\SimpleCache;

/**
 * elephc AOT SHIM — verbatim mirror of \Psr\SimpleCache\CacheException from
 * psr/simple-cache 3.0.0 (PSR-16, https://github.com/php-fig/simple-cache),
 * which flow-php/etl requires and which IS installed in the reference vendor
 * tree. Interface stub: declares no behavior of its own; implementations are
 * user-provided cache backends, exactly as under php-cli. Signature verified
 * against the real package source (vendor/psr/simple-cache/src/CacheException.php
 * in the reference project).
 *
 * Interface used for all types of exceptions thrown by the implementing library.
 */
interface CacheException extends \Throwable
{
}
