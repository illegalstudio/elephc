<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\HTMLElement from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 *
 * Also resolves flow's `Dom\HTMlElement` typo spelling
 * (DOMElementAttributesCount.php) through elephc's case-insensitive PSR-4
 * fallback — PHP class names are case-insensitive, so both spellings denote
 * this one class, exactly as under php-src.
 */
class HTMLElement extends Element
{
}
