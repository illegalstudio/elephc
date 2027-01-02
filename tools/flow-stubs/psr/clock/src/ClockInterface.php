<?php

namespace Psr\Clock;

use DateTimeImmutable;

/**
 * elephc AOT SHIM — verbatim mirror of \Psr\Clock\ClockInterface from
 * psr/clock 1.0.0 (PSR-20, https://github.com/php-fig/clock), which flow-php
 * requires (flow-php/etl, flow-php/telemetry) and which IS installed in the
 * reference vendor tree.
 *
 * Compliance notes:
 * - Interface stub: declares no behavior of its own. All implementations
 *   (Flow\ETL\Foundation\Clock\SystemClock, FakeClock, user clocks) come from
 *   flow-php source compiled by elephc, exactly as under php-cli.
 * - The declaration below is byte-equivalent in signature to psr/clock 1.0.0:
 *   now(): DateTimeImmutable. Verified against the real package source at
 *   vendor/psr/clock/src/ClockInterface.php in the reference project.
 */
interface ClockInterface
{
    /**
     * Returns the current time as a DateTimeImmutable Object
     */
    public function now(): DateTimeImmutable;
}
