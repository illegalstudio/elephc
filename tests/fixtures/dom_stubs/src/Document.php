<?php

namespace Dom;

/**
 * Resolution-only stub for flow-php/flow's `$document instanceof Document`
 * check (DOMElementNamespaceValue.php line 146).
 *
 * In PHP 8.4, Dom\Document is the base interface/class for Dom\HTMLDocument
 * and Dom\XMLDocument.
 */
class Document extends Node
{
    public ?Element $documentElement = null;
}
