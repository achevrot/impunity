from __future__ import annotations

import asyncio
from collections.abc import AsyncIterator, Iterator
from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]


async def fetch_distance() -> Meter:
    return 100.0  # impunity: ok


async def async_speed(duration: Second) -> Annotated[float, "m/s"]:
    distance = await fetch_distance()  # impunity: ok await preserves return unit
    return distance / duration


def meter_generator() -> Iterator[Meter]:
    yield 1.0  # impunity: ok
    yield 2.0  # impunity: ok


async def async_meter_generator() -> AsyncIterator[Meter]:
    yield 1.0  # impunity: ok


async def main() -> None:
    assert await async_speed(10.0) == 10.0
    assert list(meter_generator()) == [1.0, 2.0]
    async for value in async_meter_generator():
        assert value == 1.0


if __name__ == "__main__":
    asyncio.run(main())
