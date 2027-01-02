<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\NodeList from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 * The real class implements IteratorAggregate + Countable (verified by
 * reflection on PHP 8.5.10); mirrored here so flow's `foreach` over a
 * NodeList compiles.
 */
class NodeList implements \IteratorAggregate, \Countable
{
    public int $length = 0;

    public function count(): int
    {
        throw new \LogicException('elephc AOT shim: Dom\NodeList is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function getIterator(): \Iterator
    {
        throw new \LogicException('elephc AOT shim: Dom\NodeList is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function item(int $index): ?Node
    {
        throw new \LogicException('elephc AOT shim: Dom\NodeList is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }
}
