<?php

namespace Dom;

/**
 * Resolution-only stub for flow-php/flow type-hint references.
 *
 * Also resolves the `Dom\HTMlElement` typo spelling (flow's
 * DOMElementAttributesCount.php) via the case-insensitive PSR-4 fallback.
 *
 * Real HTML parsing is a separate deferred feature — this stub only makes
 * the class name resolve at compile time.
 */
class HTMLElement
{
    public ?Document $ownerDocument = null;

    public function tagName(): string
    {
        return 'div';
    }

    public function getAttribute(string $name): ?string
    {
        return null;
    }
}
