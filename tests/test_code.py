import functools
import traceback
import unittest
from typing import Any

from typing_extensions import Annotated

from impunity import impunity

meter = Annotated[Any, "m"]
foot = Annotated[Any, "ft"]


@impunity
def raise_after_conversion() -> meter:
    a: foot = 1000

    b: meter = a

    # the comment and blank lines disappear in the rewritten source

    raise ValueError(b)  # RAISE


@impunity
def except_after_conversion() -> meter:
    a: foot = 1000
    try:
        b: meter = a + a + a
        raise ValueError(b)
    except ValueError as exc:
        return exc.args[0]


def double(fun):  # type: ignore
    @functools.wraps(fun)
    def wrapper(*args, **kwargs):  # type: ignore
        return 2 * fun(*args, **kwargs)

    return wrapper


@impunity
@double
def decorated_below() -> meter:
    a: foot = 1000
    b: meter = a
    return b


class Base:
    def value(self) -> meter:
        return 1


class Methods(Base):
    __private = 1

    @impunity
    def value(self) -> meter:
        a: foot = 1000
        b: meter = a
        return b + super().value() + self.__private

    @impunity
    def text(self) -> str:
        return """
    keep
        indentation"""


@impunity
class WithInit:
    def __init__(self, h: Annotated[Any, "ft"]) -> None:
        h_m: meter = h
        self.h = h_m


class Code(unittest.TestCase):
    def test_traceback_line(self) -> None:
        with open(__file__) as source:
            expected = next(
                i for i, line in enumerate(source, 1) if "# RAISE" in line
            )
        try:
            raise_after_conversion()
        except ValueError as exc:
            frame = traceback.extract_tb(exc.__traceback__)[-1]
        self.assertEqual(frame.lineno, expected)
        self.assertEqual(frame.filename, __file__)

    def test_try_except(self) -> None:
        self.assertAlmostEqual(except_after_conversion(), 914.4)

    def test_closure(self) -> None:
        offset = 1
        unused = 2

        @impunity
        def f() -> meter:
            a: foot = 1000
            b: meter = a
            return b + offset + unused

        self.assertAlmostEqual(f(), 307.8)

    def test_decorator_below(self) -> None:
        self.assertAlmostEqual(decorated_below(), 609.6)

    def test_methods(self) -> None:
        self.assertAlmostEqual(Methods().value(), 306.8)
        self.assertEqual(Methods().text(), "\n    keep\n        indentation")

    def test_init(self) -> None:
        self.assertAlmostEqual(WithInit(1000).h, 304.8)


if __name__ == "__main__":
    unittest.main()
