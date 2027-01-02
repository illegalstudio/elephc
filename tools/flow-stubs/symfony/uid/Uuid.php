<?php

declare(strict_types=1);

namespace Symfony\Component\Uid;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\Uid\Uuid from symfony/uid 8.2.3
 * (https://github.com/symfony/uid), which flow-php/types references as an
 * OPTIONAL integration (symfony/uid is a require-dev of flow-php/etl only and
 * is NOT installed in the reference vendor tree used for differential
 * verification).
 *
 * Compliance notes:
 * - Only the surface flow-php references is mirrored: the type itself and
 *   toRfc4122(), the single method flow-php calls on a Symfony Uid value
 *   (Flow\Types\Value\Uuid::__construct else-branch, reached only after
 *   is_a($value, 'Symfony\Component\Uid\Uuid') is true;
 *   Flow\Types\Type\Logical\UuidType::cast, same guard).
 * - In the target pipeline no Symfony\Component\Uid object can ever exist (the
 *   package is absent from the reference environment), so every
 *   instanceof/is_a guard evaluates false in BOTH environments and no method
 *   of this class executes. The stub exists purely to satisfy AOT closed-world
 *   type resolution of union types and is_a/instanceof checks.
 * - toRfc4122() throws instead of returning a string: the real
 *   implementation needs the full AbstractUid state machine, which this shim
 *   deliberately does not reproduce. A loud, documented failure on a
 *   never-executed path is preferred over a silently wrong value. Any pipeline
 *   that actually instantiates Symfony Uid objects must swap in the real
 *   symfony/uid package and re-verify differentially under php-cli.
 */
class Uuid
{
    /**
     * Mirrors symfony/uid 8.2.3 Uuid::toRfc4122() — never executed in the
     * target pipeline (see class docblock); throws loudly if ever reached.
     */
    public function toRfc4122(): string
    {
        throw new \LogicException('elephc AOT shim: Symfony\Component\Uid\Uuid is a type-resolution stub; install the real symfony/uid package to instantiate or use it.');
    }
}
