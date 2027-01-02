<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\Element from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 */
class Element extends Node
{
    public ?string $namespaceURI = null;
    public ?string $prefix = null;
    public string $localName = '';
    public string $tagName = '';
    public ?Element $firstElementChild = null;
    public ?Element $lastElementChild = null;
    public int $childElementCount = 0;
    public ?Element $previousElementSibling = null;
    public ?Element $nextElementSibling = null;
    public string $id = '';
    public string $className = '';
    public ?NamedNodeMap $attributes = null;
    public string $innerHTML = '';
    public string $outerHTML = '';

    public function getAttribute(string $qualifiedName): ?string
    {
        throw new \LogicException('elephc AOT shim: Dom\Element is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function hasAttribute(string $qualifiedName): bool
    {
        throw new \LogicException('elephc AOT shim: Dom\Element is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function querySelector(string $selectors): ?Element
    {
        throw new \LogicException('elephc AOT shim: Dom\Element is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function querySelectorAll(string $selectors): NodeList
    {
        throw new \LogicException('elephc AOT shim: Dom\Element is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }
}
