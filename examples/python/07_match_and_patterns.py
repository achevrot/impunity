from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]


def classify(value: tuple[str, float]) -> Meter:
    match value:
        case ("meters", x):
            result: Meter = x  # impunity: ok pattern binding becomes m by annotation
            return result
        case ("seconds", x):
            bad: Meter = x  # impunity: error source branch semantically seconds
            return bad
        case _:
            return 0.0


def match_sequence(pair: tuple[Meter, Second]) -> Meter:
    match pair:
        case (distance, duration):
            speed: Annotated[float, "m/s"] = distance / duration
            assert speed >= 0
            return distance


if __name__ == "__main__":
    assert classify(("meters", 3.0)) == 3.0
    assert match_sequence((10.0, 2.0)) == 10.0
