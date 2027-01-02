<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\Document from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 * flow references it in DOMElementNamespaceValue.php (`$document instanceof
 * Document`) and as the Dom\XPath constructor parameter type.
 */
class Document extends Node
{
    public ?Element $documentElement = null;
    public ?HTMLElement $body = null;
    public ?HTMLElement $head = null;
    public string $title = '';
}
