<?php

namespace Dom;

/**
 * Resolution-only stub for flow-php/flow's `new XPath($document)` instantiation
 * (DOMElementNamespaceValue.php line 146).
 *
 * Real XPath evaluation is a separate deferred feature.
 */
class XPath
{
    public function __construct(private Document $document)
    {
    }

    public function query(string $expression, ?Node $contextNode = null): array
    {
        return [];
    }

    public function evaluate(string $expression, ?Node $contextNode = null): mixed
    {
        return null;
    }
}
