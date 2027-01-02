<?php

declare(strict_types=1);

namespace Symfony\Component\Uid;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\Uid\UuidV4 from symfony/uid
 * 8.2.3, referenced by flow-php's Flow\ETL\Functions\Uuid
 * (`UuidV4::v4()` fallback when ramsey/uuid is absent).
 *
 * Type-resolution stub with loud-failure bodies; see Uuid.php for the
 * compliance contract. Deviation (reflection-visible only): the real library
 * declares v4() on the Uuid base class as final; this stub declares it
 * directly on UuidV4.
 */
class UuidV4 extends Uuid
{
    public function __construct(?string $uuid = null)
    {
    }

    public static function v4(): UuidV4
    {
        throw new \LogicException('elephc AOT shim: symfony/uid is a type-resolution stub; install the real symfony/uid package to generate UUIDs.');
    }
}
