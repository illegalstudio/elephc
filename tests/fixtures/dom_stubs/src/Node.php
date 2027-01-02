<?php

namespace Dom;

/**
 * Resolution-only stub. `Dom\Node` is the base class for the Dom\ hierarchy.
 *
 * Note: flow's src/core/etl/src does NOT reference Dom\Node directly (grep
 * confirms zero occurrences) — it is included here only because Element and
 * CharacterData extend it, mirroring the PHP 8.4 Dom\ hierarchy.
 */
class Node
{
    public ?Node $parentNode = null;

    public ?Node $nextSibling = null;

    public ?Node $previousSibling = null;

    public string $nodeName = '';

    public ?string $nodeValue = null;
}
