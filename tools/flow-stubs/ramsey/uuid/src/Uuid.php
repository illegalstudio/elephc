<?php

declare(strict_types=1);

namespace Ramsey\Uuid;

use DateTimeInterface;

/**
 * elephc AOT SHIM — mirrors \Ramsey\Uuid\Uuid from ramsey/uuid 4.10.0, which
 * flow-php's Flow\ETL\Functions\Uuid references through
 * `class_exists(RamseyUuid::class)` guards and the static factories
 * `RamseyUuid::uuid4()` / `RamseyUuid::uuid7()`.
 *
 * Compliance notes:
 * - TYPE-RESOLUTION STUB with loud-failure bodies; see UuidInterface.php for
 *   the compliance contract. ramsey/uuid is NOT installed in the reference
 *   vendor tree, so no Ramsey object can exist there either.
 * - KNOWN DIVERGENCE (documented, not exercised by the target pipeline):
 *   providing this class makes `class_exists('Ramsey\Uuid\Uuid')` true in the
 *   compiled binary where the reference environment answers false. flow's
 *   Uuid.php file-level guard and generateV4()/generateV7() branch on it.
 *   Any pipeline that executes flow's uuid()/ulid() DSL functions diverges
 *   from a reference environment without ramsey/uuid + symfony/uid installed
 *   (reference: RuntimeException at file load; compiled: loud shim throw).
 *   The basic pipeline never loads that code path at runtime.
 */
class Uuid implements UuidInterface
{
    public function __toString(): string
    {
        throw new \LogicException('elephc AOT shim: ramsey/uuid is a type-resolution stub; install the real ramsey/uuid package to generate UUIDs.');
    }

    public function toString(): string
    {
        throw new \LogicException('elephc AOT shim: ramsey/uuid is a type-resolution stub; install the real ramsey/uuid package to generate UUIDs.');
    }

    public static function uuid4(): UuidInterface
    {
        throw new \LogicException('elephc AOT shim: ramsey/uuid is a type-resolution stub; install the real ramsey/uuid package to generate UUIDs.');
    }

    public static function uuid7(?DateTimeInterface $dateTime = null): UuidInterface
    {
        throw new \LogicException('elephc AOT shim: ramsey/uuid is a type-resolution stub; install the real ramsey/uuid package to generate UUIDs.');
    }
}
