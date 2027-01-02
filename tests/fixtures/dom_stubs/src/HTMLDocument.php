<?php

namespace Dom;

/**
 * Resolution-only stub for flow-php/flow static-call references
 * (`HTMLDocument::createFromString(...)` in HtmlDocumentPhysical.php and
 * HtmlElementPhysical.php).
 *
 * Real HTML parsing is a separate deferred feature — this stub only makes
 * the class name and method signature resolve at compile time.
 */
class HTMLDocument
{
    public ?HTMLElement $body = null;

    public ?Element $documentElement = null;

    public static function createFromString(string $source, int $options = 0, ?string $overrideEncoding = null): static
    {
        return new static();
    }

    public static function createFromFile(string $filename, int $options = 0, ?string $overrideEncoding = null): static
    {
        return new static();
    }

    public function saveHtml(?Node $node = null): string|false
    {
        return '';
    }
}
