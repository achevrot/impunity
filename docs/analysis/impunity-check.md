# The `impunity` checker

`impunity` checks the physical units in annotated Python code. It reads the code, and never executes nor modifies it.

```bash
cargo run --release --bin impunity -- examples/python
```

```text
examples/python/01_basic_assignments.py:26:29: error: explicit conversion required ft -> m
```

Errors are red, warnings are yellow. Use `--color always` or `--color never` to choose; the environment variable `NO_COLOR` is respected.

The exit status is 0 if the units are consistent or if there are only warnings, 1 if they are not, 2 if the arguments are not valid.

## Three kinds of diagnostics

- **error**: units do not match, a unit does not exist, or a file cannot be parsed.
- **warning**: units are different and compatible, and the decorator `@impunity` converts the value.
- **unchecked**: a unit is expected, but the checker does not know the unit of the value, so the annotation is trusted. The number of such values is always printed; `--strict` lists them and makes them failures.

This is the contract of the checker: what is not verified is never silent.

A diagnostic is ignored if its line contains the comment `# impunity: ignore`.

## Use with the decorator

The checker and the decorator are complementary: the decorator converts at runtime, the checker finds mistakes without running the code, and tells where the decorator does not help.

In a function decorated with `@impunity`, a difference between compatible units (`ft` and `m`) is a warning only if the decorator does convert the value, which is the case in:

- assignments to a variable with a unit, and `+=`, `-=`,
- the value of `return`, if the annotation is directly a unit,
- additions, subtractions, products and quotients,
- arguments of functions which are decorated too, and defined earlier.

It remains an error elsewhere, because the value would silently be in the wrong unit: comparisons, functions which are not decorated, methods, `np.sin`, `np.maximum`, attributes of other objects than `self`, lists, tuples. The checker follows the units as the decorator infers them, and only trusts a conversion if the decorator is right about the unit of the value.

Both tools are compared on several hundred programs in `tests/test_checker.py`, so that a change in one of them cannot be forgotten in the other.

Incompatible units (`m` and `s`) are always errors.

## Rules

- Units which are compatible but different need an explicit conversion, with `impunity.convert(value, "ft", "m")` or with a factor in `"m/ft"`.
- A number written in the code takes the unit of its context: `altitude + 100` is in the unit of `altitude`.
- As in Pint, angles are dimensionless, but degrees are not radians: `np.sin(x)` is an error if `x` is in degrees.
- A variable without annotation has the unit of its value, and may change. A variable with an annotation may not.
- If a function has no unit in its return annotation, the unit is inferred from its code.
- If a variable has different units depending on the branch, using it is an error.

## What is understood

- All the syntax of Python up to 3.11, `type` statements and generic functions.
- Functions, methods, properties, inheritance, dataclasses, attributes set in `__init__`.
- Lists, tuples, dictionaries, comprehensions, generators.
- The usual functions of `math` and `numpy`, and the methods of arrays and data frames which keep the unit.
- Annotations, aliases and functions imported from other files. Packages in other folders are found with `--search-path`.

## Limits

- Files which use the syntax of recent versions are reported as errors, because `rustpython-parser` does not support it: nested quotes in f-strings (3.12), template strings and `except A, B:` (3.14). See [parser-choice.md](parser-choice.md).
- Columns of data frames and values of dictionaries with different units are unknown: annotate the variable which receives them.
