<?php

declare(strict_types=1);

namespace Symfony\Component\Uid;

use DateTimeInterface;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\Uid\UuidV7 from symfony/uid
 * 8.2.3, referenced by flow-php's Flow\ETL\Functions\Uuid
 * (`new UuidV7(UuidV7::generate($dateTime))`).
 *
 * Type-resolution stub with loud-failure bodies; see Uuid.php for the
 * compliance contract. Deviation (reflection-visible only): the real class
 * also implements TimeOrderedUidInterface, not mirrored here.
 */
class UuidV7 extends Uuid
{
    public function __construct(?string $uuid = null)
    {
    }

    public static function generate(?DateTimeInterface $time = null): string
    {
        throw new \LogicException('elephc AOT shim: symfony/uid is a type-resolution stub; install the real symfony/uid package to generate UUIDs.');
    }
}
