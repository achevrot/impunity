"""The decorator converts compatible units: it is a warning, not an error."""

from typing import Annotated

from impunity import impunity

Meter = Annotated[float, "m"]
Foot = Annotated[float, "ft"]
Second = Annotated[float, "s"]


@impunity
def climb(altitude: Meter) -> Meter:
    return altitude + 100.0


def undecorated(altitude: Meter) -> Meter:
    return altitude


@impunity
def converted(height: Foot, altitude: Meter, duration: Second) -> Meter:
    result: Meter = height  # impunity: warning implicit conversion ft -> m
    result += height  # impunity: warning implicit conversion ft -> m
    climb(height)  # impunity: warning implicit conversion ft -> m
    climb(duration)  # impunity: error expected m got s
    return height + altitude  # impunity: warning implicit conversion


@impunity
def not_converted(height: Foot, altitude: Meter) -> Meter:
    if height > altitude:  # impunity: error not done by @impunity here
        undecorated(height)  # impunity: error not done by @impunity here
    return max(altitude, height)  # impunity: error not done by @impunity here


@impunity(rewrite=False)
def only_checked(height: Foot) -> Meter:
    return height  # impunity: error explicit conversion required ft -> m


def plain(height: Foot) -> Meter:
    return height  # impunity: error explicit conversion required ft -> m
