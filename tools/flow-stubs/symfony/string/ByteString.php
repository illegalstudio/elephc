<?php

declare(strict_types=1);

namespace Symfony\Component\String;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\String\ByteString from
 * symfony/string 8.2.3. Type-resolution stub; see functions.php for the
 * compliance contract.
 */
class ByteString extends AbstractString
{
    public function isUtf8(): bool
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }
}
