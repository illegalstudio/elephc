<?php

declare(strict_types=1);

namespace Symfony\Component\String;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\String\TruncateMode from
 * symfony/string 8.2.3 (used in AbstractString::truncate()'s signature).
 * Enum cases mirror the real 8.2.3 API exactly (Char, WordBefore, WordAfter);
 * an enum declares no behavior.
 */
enum TruncateMode
{
    case Char;
    case WordBefore;
    case WordAfter;
}
