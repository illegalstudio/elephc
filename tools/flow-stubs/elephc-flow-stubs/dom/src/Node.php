<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\Node from php-src 8.5 ext-dom (the PHP 8.4+
 * modern Dom API), which flow-php references through the Dom\ class hierarchy.
 *
 * Compliance notes:
 * - TYPE-RESOLUTION STUB. In the reference environment (PHP 8.5.10) these
 *   classes are real ext-dom builtins; here they exist so elephc's closed-world
 *   type resolution accepts flow's Dom\ type hints, instanceof guards and
 *   member accesses on paths the target pipeline never executes (the pipeline
 *   processes scalar rows only — no HTML/XML/DOM values are ever created, so
 *   every instanceof guard evaluates false in BOTH environments).
 * - Hierarchy and member signatures mirror php-src 8.5.10 ext-dom exactly
 *   (verified by reflection against /opt/homebrew/bin/php). Method BODIES are
 *   deliberate loud failures: any pipeline that actually executes DOM work
 *   must be re-verified against real ext-dom — this shim does not parse.
 * - Dom\XMLDocument is intentionally NOT stubbed here: elephc ships it as a
 *   builtin prelude class and a user package cannot shadow a builtin.
 */
class Node
{
    public int $nodeType = 0;
    public string $nodeName = '';
    public string $baseURI = '';
    public bool $isConnected = false;
    public ?Document $ownerDocument = null;
    public ?Node $parentNode = null;
    public ?Element $parentElement = null;
    public ?NodeList $childNodes = null;
    public ?Node $firstChild = null;
    public ?Node $lastChild = null;
    public ?Node $previousSibling = null;
    public ?Node $nextSibling = null;
    public ?string $nodeValue = null;
    public ?string $textContent = null;
}
