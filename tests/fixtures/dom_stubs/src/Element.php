<?php

namespace Dom;

/**
 * Resolution-only stub for flow-php/flow `use Dom\Element` imports and
 * `instanceof` references (XmlElementPhysical.php, DOMElementNamespaceValue.php).
 */
class Element extends Node
{
    public function getAttribute(string $name): ?string
    {
        return null;
    }

    public function querySelector(string $selector): ?Element
    {
        return null;
    }

    public function querySelectorAll(string $selector): array
    {
        return [];
    }
}
