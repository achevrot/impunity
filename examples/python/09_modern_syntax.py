from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]


def walrus(values: list[Meter]) -> Meter:
    if (count := len(values)) > 0:
        total: Meter = sum(values)  # impunity: ok known builtin over list[m]
        assert count > 0
        return total
    return 0.0


def positional_only(distance: Meter, /, duration: Second, *, scale: float = 1.0) -> Annotated[float, "m/s"]:
    return distance / duration * scale  # impunity: unchecked `scale` has no unit annotation


def starred_unpacking() -> None:
    values: tuple[Meter, Meter, Meter] = (1.0, 2.0, 3.0)
    first, *rest = values  # impunity: ok rest list[m]
    second: Meter = rest[0]
    assert first == 1.0
    assert second == 2.0


if __name__ == "__main__":
    assert walrus([1.0, 2.0]) == 3.0
    assert positional_only(10.0, 2.0, scale=2.0) == 10.0
    starred_unpacking()
