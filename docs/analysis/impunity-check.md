# The `impunity` checker

`impunity` checks the physical units in annotated Python code. It reads the code, and never executes nor modifies it.

```bash
cargo run --release --bin impunity -- examples/python
```

```text
examples/python/01_basic_assignments.py:26:29: error: explicit conversion required ft -> m
```

The exit status is 0 if the units are consistent, 1 if they are not, 2 if the arguments are not valid.

## Two kinds of diagnostics

- **error**: units do not match, a unit does not exist, or a file cannot be parsed.
- **unchecked**: a unit is expected, but the checker does not know the unit of the value, so the annotation is trusted. The number of such values is always printed; `--strict` lists them and makes them failures.

This is the contract of the checker: what is not verified is never silent.

A diagnostic is ignored if its line contains the comment `# impunity: ignore`.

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
- The decorator `@impunity` converts compatible units at runtime. The checker does not take it into account, and asks for explicit conversions.
