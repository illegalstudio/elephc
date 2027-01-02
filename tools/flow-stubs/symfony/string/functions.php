<?php

declare(strict_types=1);

namespace Symfony\Component\String;

/**
 * elephc AOT SHIM — mirrors the function helpers of symfony/string 8.2.3
 * (Resources/functions.php), which ~30 flow-php scalar function files import
 * (u(), s(), b()). symfony/string IS installed in the reference vendor tree.
 *
 * Compliance notes:
 * - TYPE-RESOLUTION STUB with loud-failure bodies. The target pipeline
 *   (from_array -> filter -> withColumn -> groupBy -> aggregate(sum) over
 *   int rows) never calls a string scalar function, so u()/s()/b() never
 *   execute; every body throws, so a byte-identical successful run vs php-cli
 *   demonstrates non-execution. Signatures mirror the real 8.2.3 API.
 * - Any pipeline that executes string scalar functions (to_lower, truncate,
 *   wordwrap, ...) MUST NOT use this shim: swap in the real symfony/string
 *   package (or differentially verify a functional reimplementation over
 *   elephc's mbstring bridge) before compiling.
 */
function u(?string $string = ''): UnicodeString
{
    throw new \LogicException('elephc AOT shim: Symfony\Component\String is a type-resolution stub; install the real symfony/string package to execute string operations.');
}

function b(?string $string = ''): ByteString
{
    throw new \LogicException('elephc AOT shim: Symfony\Component\String is a type-resolution stub; install the real symfony/string package to execute string operations.');
}

function s(?string $string = ''): AbstractString
{
    throw new \LogicException('elephc AOT shim: Symfony\Component\String is a type-resolution stub; install the real symfony/string package to execute string operations.');
}
