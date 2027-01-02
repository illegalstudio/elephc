<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\XPath from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 * flow instantiates it in DOMElementNamespaceValue.php (`new XPath($document)`).
 */
class XPath
{
    public function __construct(private Document $document, private bool $registerNodeNS = true)
    {
    }

    public function query(string $expression, ?Node $contextNode = null, bool $registerNodeNS = true): NodeList
    {
        throw new \LogicException('elephc AOT shim: Dom\XPath is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function evaluate(string $expression, ?Node $contextNode = null, bool $registerNodeNS = true): NodeList|string|float|bool|null
    {
        throw new \LogicException('elephc AOT shim: Dom\XPath is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function registerNamespace(string $prefix, string $namespace): bool
    {
        throw new \LogicException('elephc AOT shim: Dom\XPath is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function quote(string $str): string
    {
        throw new \LogicException('elephc AOT shim: Dom\XPath is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }
}
