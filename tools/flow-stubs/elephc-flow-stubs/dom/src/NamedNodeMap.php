<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\NamedNodeMap from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 * flow reads `->attributes->length` and `->attributes->getNamedItem(...)`.
 */
class NamedNodeMap
{
    public int $length = 0;

    public function getNamedItem(string $qualifiedName): ?Attr
    {
        throw new \LogicException('elephc AOT shim: Dom\NamedNodeMap is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }
}
