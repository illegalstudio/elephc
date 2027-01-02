<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\Attr from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 */
class Attr extends Node
{
    public ?string $namespaceURI = null;
    public ?string $prefix = null;
    public string $localName = '';
    public string $name = '';
    public string $value = '';
    public ?Element $ownerElement = null;
    public bool $specified = true;
}
