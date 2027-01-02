<?php

declare(strict_types=1);

namespace Symfony\Component\String\Slugger;

use Symfony\Component\String\AbstractUnicodeString;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\String\Slugger\AsciiSlugger
 * from symfony/string 8.2.3, which flow-php's Slug scalar function and
 * StringStyles instantiate (`new AsciiSlugger(symbolsMap: $symbolsMap)`).
 *
 * Type-resolution stub with loud-failure bodies; see ../functions.php for the
 * compliance contract. Real slugification is transliteration-based (intl) —
 * far outside this shim's scope; any pipeline executing slug() must swap in
 * the real symfony/string package. Deviation (reflection-visible only): the
 * real class also implements LocaleAwareInterface, not mirrored here.
 */
class AsciiSlugger implements SluggerInterface
{
    public function __construct(
        private ?string $defaultLocale = null,
        array|\Closure|null $symbolsMap = null,
    ) {
    }

    public function slug(string $string, string $separator = '-', ?string $locale = null): AbstractUnicodeString
    {
        throw new \LogicException('elephc AOT shim: symfony/string Slugger is a type-resolution stub; install the real symfony/string package to execute slugification.');
    }
}
