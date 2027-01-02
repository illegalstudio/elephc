<?php

declare(strict_types=1);

namespace Symfony\Component\String\Slugger;

use Symfony\Component\String\AbstractUnicodeString;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\String\Slugger\SluggerInterface
 * from symfony/string 8.2.3. Interface stub (no behavior of its own); see
 * ../functions.php for the compliance contract.
 */
interface SluggerInterface
{
    public function slug(string $string, string $separator = '-', ?string $locale = null): AbstractUnicodeString;
}
