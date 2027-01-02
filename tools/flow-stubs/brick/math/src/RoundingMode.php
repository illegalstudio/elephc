<?php

declare(strict_types=1);

namespace Brick\Math;

/**
 * elephc AOT SHIM — mirrors \Brick\Math\RoundingMode from brick/math 1.0.0.
 * Enum cases mirror the real 1.0.0 API exactly (flow's Calculator maps its
 * own Rounding enum onto these cases). An enum declares no behavior, so this
 * stub carries no execution risk.
 */
enum RoundingMode
{
    case Unnecessary;
    case Up;
    case Down;
    case Ceiling;
    case Floor;
    case HalfUp;
    case HalfDown;
    case HalfCeiling;
    case HalfFloor;
    case HalfEven;
}
