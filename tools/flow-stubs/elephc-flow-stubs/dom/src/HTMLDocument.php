<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\HTMLDocument from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 *
 * Static factory signatures mirror php-src 8.5.10 exactly (verified by
 * reflection); bodies are loud failures — this shim does not parse HTML.
 */
class HTMLDocument extends Document
{
    public static function createEmpty(string $encoding = 'UTF-8'): HTMLDocument
    {
        throw new \LogicException('elephc AOT shim: Dom\HTMLDocument is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public static function createFromFile(string $path, int $options = 0, ?string $overrideEncoding = null): HTMLDocument
    {
        throw new \LogicException('elephc AOT shim: Dom\HTMLDocument is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public static function createFromString(string $source, int $options = 0, ?string $overrideEncoding = null): HTMLDocument
    {
        throw new \LogicException('elephc AOT shim: Dom\HTMLDocument is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }

    public function saveHtml(?Node $node = null): string|false
    {
        throw new \LogicException('elephc AOT shim: Dom\HTMLDocument is a type-resolution stub; real ext-dom is required to execute DOM operations.');
    }
}
