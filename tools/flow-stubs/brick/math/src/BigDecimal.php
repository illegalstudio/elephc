<?php

declare(strict_types=1);

namespace Brick\Math;

/**
 * elephc AOT SHIM — mirrors \Brick\Math\BigDecimal from brick/math 1.0.0.
 * Type-resolution stub with loud-failure bodies; see BigNumber.php for the
 * full compliance contract. Signatures mirror the real 1.0.0 API.
 */
final readonly class BigDecimal extends BigNumber
{
    public function plus(BigNumber|int|string $that): BigDecimal
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function minus(BigNumber|int|string $that): BigDecimal
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function multipliedBy(BigNumber|int|string $that): BigDecimal
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function dividedBy(BigNumber|int|string $that, int $scale, RoundingMode $roundingMode = RoundingMode::Unnecessary): BigDecimal
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function power(int $exponent): BigDecimal
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function getScale(): int
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    /**
     * DIVERGENCE WARNING (documented, never executed in the target pipeline):
     * brick/math 1.0.0 — the version in the reference vendor tree and in
     * flow's own composer.lock — has NO hasNonZeroFractionalPart() method, so
     * the reference's `method_exists($result, 'hasNonZeroFractionalPart')`
     * guard in Flow\ETL\Foundation\Calculator\Calculator answers false and
     * takes the getFractionalPart()->isZero() fallback. elephc cannot compile
     * the guarded call unless the method exists on the type, so this stub
     * declares it — making method_exists() answer true in the compiled
     * binary. Both branches express the same predicate per flow's intent,
     * and the whole exact-arithmetic path never executes in the target
     * pipeline (exact=false sums use native arithmetic), but the divergence
     * is real: any pipeline executing exact arithmetic must swap in the real
     * brick/math package and re-verify.
     */
    public function hasNonZeroFractionalPart(): bool
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function getFractionalPart(): BigDecimal
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function getSign(): int
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function toInt(): int
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function toFloat(): float
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }

    public function toString(): string
    {
        throw new \LogicException('elephc AOT shim: Brick\Math is a type-resolution stub; install the real brick/math package to execute exact arithmetic.');
    }
}
