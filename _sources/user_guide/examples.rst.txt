Examples
========

Each example shows the result of the code. They are all executed in the tests
of **Impunity**: what you read is what you get.

They share these definitions:

.. code-block:: python

    from typing import Annotated, Any

    import numpy as np

    from impunity import impunity

    m = Annotated[Any, "m"]
    ft = Annotated[Any, "ft"]
    s = Annotated[Any, "s"]
    K = Annotated[Any, "K"]
    degC = Annotated[Any, "degC"]

.. contents::
    :local:

Basic conversions
-----------------

Values are converted when they are assigned, returned, added, or given to
another decorated function.

.. code-block:: python

    @impunity
    def assigned(height: ft) -> Any:
        altitude: m = height
        return altitude

    @impunity
    def returned(height: ft) -> m:
        return height

    @impunity
    def added(altitude: m, height: ft) -> m:
        return altitude + height

    @impunity
    def called(height: ft) -> Any:
        return returned(added(1, height))

    print(assigned(1))  # 0.3048
    print(returned(1))  # 0.3048
    print(added(1, 1))  # 1.3048

A function without the decorator is not converted, and is not checked when it is
called.

In the last function, the result of ``added`` is in meters, but ``returned``
expects feet:

.. code-block:: python

    print(called(1))  # 1.3048

Products and quotients
----------------------

The unit of the result is computed, then converted if needed.

.. code-block:: python

    @impunity
    def speed(distance: m, duration: s) -> Annotated[Any, "km/h"]:
        return distance / duration

    @impunity
    def area(width: m, length: ft) -> Annotated[Any, "m^2"]:
        return width * length

    print(speed(10, 1))  # 36
    print(area(1, 1))  # 0.3048

Incompatible units
------------------

There is no way to convert meters to seconds. A warning is logged when the
function is defined, and the value is left as it is.

.. code-block:: python

    @impunity
    def wrong(distance: m) -> s:
        return distance

    # Warning: Expected unit s but received incompatible unit m.
    print(wrong(1))  # 1

Use ``ignore_warnings=True`` to hide the warnings of a function:

.. code-block:: python

    @impunity(ignore_warnings=True)
    def silent(distance: m) -> s:
        return distance

    print(silent(1))  # 1

Variables from other modules
----------------------------

Suppose that a module contains variables with a unit:

.. code-block:: python
    :caption: constants.py

    from typing import Annotated, Any

    HEIGHT: Annotated[Any, "ft"] = 1000
    THERMAL_VOLTAGE: Annotated[Any, "V"] = 0.025

Their units are known in the modules which import them, in any of these ways:

.. code-block:: python

    import constants
    from constants import HEIGHT, THERMAL_VOLTAGE
    from constants import HEIGHT as RENAMED

    @impunity
    def heights() -> Any:
        first: m = constants.HEIGHT
        second: m = HEIGHT
        third: m = RENAMED
        return first, second, third

    @impunity
    def diffusion(
        mobility: Annotated[Any, "m^2/V/s"],
    ) -> Annotated[Any, "m^2/s"]:
        return mobility * THERMAL_VOLTAGE

    print(heights())  # (304.8, 304.8, 304.8)
    print(diffusion(2))  # 0.05

The import must be at the top level of the module. Inside a function, the unit
is not found and **nothing is converted**:

.. code-block:: python

    @impunity
    def local_import() -> Any:
        from constants import HEIGHT as local

        altitude: m = local
        return altitude

    print(local_import())  # 1000

Classes and attributes
----------------------

Decorate a class to check all its methods. The units of ``self.x`` come from the
annotations in the class, or from the parameters assigned to it.

.. code-block:: python

    @impunity
    class Aircraft:
        altitude: m = 1000

        def __init__(self, ground: m = 100) -> None:
            self.ground = ground

        def climb(self, height: ft) -> None:
            self.altitude += height

        def above_ground(self) -> ft:
            return self.altitude - self.ground

        @impunity(ignore=True)
        def not_converted(self) -> ft:
            return self.altitude

    aircraft = Aircraft()
    print(aircraft.above_ground())  # 2952.7559
    print(aircraft.not_converted())  # 1000
    aircraft.climb(1000)
    print(aircraft.altitude)  # 1304.8

With ``ignore_methods=True``, the methods are not converted, except those which
have their own decorator:

.. code-block:: python

    @impunity(ignore_methods=True)
    class OnlyAttributes:
        distance: m = 1

        def ignored(self, height: ft) -> m:
            return height

        @impunity
        def decorated(self, height: ft) -> m:
            return height

    print(OnlyAttributes().ignored(1))  # 1
    print(OnlyAttributes().decorated(1))  # 0.3048

Lists and arrays
----------------

Use NumPy arrays, which are converted like any other value:

.. code-block:: python

    @impunity
    def arrays() -> Any:
        heights: ft = np.array([1000, 2000])
        altitudes: m = heights
        return altitudes.tolist()

    print(arrays())  # [304.8, 609.6]

Lists are not supported. A warning tells where a list may have a unit:

.. code-block:: python

    @impunity
    def lists(x: m) -> Any:
        a1: Annotated[list[float], "m"]
        # Warning: lists are not supported by impunity
        a2: Annotated[list[float], "m"] = []
        # Warning: lists are not supported by impunity
        a3 = []  # no warning
        a4 = [x]
        # Warning: lists are not supported by impunity
        y: ft = 0
        y, *_ = a4  # not converted
        return y

    print(lists(1))  # 1

Temperatures
------------

Zero degrees Celsius is not zero kelvin. The difference between two temperatures
is not a temperature, and is converted without the offset:

.. code-block:: python

    @impunity
    def temperature(celsius: degC) -> K:
        return celsius

    @impunity
    def difference(first: degC, second: degC) -> K:
        return first - second

    @impunity
    def warmer(celsius: degC, increase: K) -> degC:
        return celsius + increase

    print(temperature(20))  # 293.15
    print(difference(20, 15))  # 5
    print(warmer(20, 5))  # 25

The sum of two temperatures has no meaning, and products need kelvins. They are
not converted:

.. code-block:: python

    @impunity
    def meaningless(first: degC, second: degC) -> Any:
        return first + second

    # Warning: degC
    print(meaningless(20, 15))  # 35

Decibels
--------

Gains in dB can be added to a level in dBm, and the difference of two levels is in
dB:

.. code-block:: python

    dBm = Annotated[Any, "dBm"]
    dB = Annotated[Any, "dB"]

    @impunity
    def received_power(power: Annotated[Any, "dBW"], gain: dB) -> dBm:
        return power + gain

    @impunity
    def margin(level: dBm, sensitivity: dBm) -> dB:
        return level - sensitivity

    print(received_power(10, -60))  # -20
    print(margin(-90, -95))  # 5

From decibels to watts, or to a ratio, the conversion is not a factor. The
decorator does not do it, and logs a warning:

.. code-block:: python

    @impunity
    def not_linear(level: dBm) -> Annotated[Any, "mW"]:
        return level

    # Warning: The conversion from dBm to mW is not linear
    print(not_linear(20))  # 20

Use ``impunity.convert`` instead:

.. code-block:: python

    from impunity import convert

    print(convert(20, "dBm", "mW"))  # 100

The :doc:`checker` does not know these units yet, and reports them as unknown.

Nested functions and comprehensions
-----------------------------------

A nested function uses the variables of the function around it. Variables of
comprehensions and lambdas are separate, even if they have the same name:

.. code-block:: python

    @impunity
    def altitude(value: m) -> m:
        return value

    @impunity
    def nested(height: ft) -> Any:
        def inner() -> m:
            return height

        return inner()

    @impunity
    def comprehension(x: ft) -> Any:
        numbers = [x for x in (1, 2)]  # another x, without a unit
        return numbers, altitude(x)

    print(nested(1))  # 0.3048
    print(comprehension(1))  # ([1, 2], 0.3048)

Asynchronous functions
----------------------

.. code-block:: python

    import asyncio

    @impunity
    async def measure(height: ft) -> m:
        return height

    print(asyncio.run(measure(1)))  # 0.3048

What is not converted
---------------------

The decorator does not convert comparisons, tuples, calls to methods, calls to
functions without the decorator, nor calls to NumPy and ``math`` functions.
There is no warning, and **the result may be wrong**. The :doc:`checker` finds
these mistakes.

.. code-block:: python

    @impunity
    def compared(height: ft, altitude: m) -> Any:
        return height >= altitude  # 1 ft is not higher than 1 m

    @impunity
    def sine(angle: Annotated[Any, "deg"]) -> Any:
        return np.sin(angle)  # NumPy expects radians

    print(compared(1, 1))  # True
    print(sine(90))  # 0.893997

Assign the value to a variable with the expected unit first:

.. code-block:: python

    @impunity
    def compared_in_meters(height: ft, altitude: m) -> Any:
        height_m: m = height
        return height_m >= altitude

    @impunity
    def sine_in_radians(angle: Annotated[Any, "deg"]) -> Any:
        radians: Annotated[Any, "rad"] = angle
        return np.sin(radians)

    print(compared_in_meters(1, 1))  # False
    print(sine_in_radians(90))  # 1
