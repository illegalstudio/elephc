<?php

declare(strict_types=1);

namespace Brick\Math\Exception;

use RuntimeException;

/**
 * elephc AOT SHIM — mirrors \Brick\Math\Exception\RoundingNecessaryException
 * from brick/math 1.0.0 (flow's Calculator catches it and re-throws as its own
 * RoundingNecessaryException). Signatures mirror the real 1.0.0 API; see
 * BigNumber.php for the compliance contract.
 */
final class RoundingNecessaryException extends RuntimeException implements MathException
{
    public function __construct(string $message)
    {
        parent::__construct($message);
    }
}
