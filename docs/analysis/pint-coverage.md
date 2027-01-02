# Pint compatibility coverage for `impunity-rs`

This is not a vendored or copied Pint port. It is an independent Rust unit core that aims to cover the Pint features needed by impunity and grow toward broad compatibility.

## Implemented now

- Base dimensions:
  - length,
  - time,
  - mass,
  - electric current,
  - thermodynamic temperature,
  - amount of substance,
  - luminous intensity,
  - information.
- Rational dimension exponents.
- Unit compatibility checks.
- Reusable affine conversion plans.
- Linear conversions.
- Affine temperature conversions.
- Compound unit parser:
  - multiplication: `kg*m`, `kg * m`, implicit `kg m`,
  - division: `m/s`,
  - powers: `m^2`, `s^-2`, `m**2`, `m^0.5`, `m^(1/2)`,
  - parentheses: `(m/s)^2`.
- SI prefixes:
  - `Y`, `Z`, `E`, `P`, `T`, `G`, `M`, `k`, `h`, `da`, `d`, `c`, `m`, `u`, `µ`, `n`, `p`, `f`, `a`, `z`, `y`.
- Angles are dimensionless, as in Pint (1 rad = 1).
- Full names, with prefixes and plurals: `kilometers`, `seconds`.
- Binary prefixes:
  - `Ki`, `Mi`, `Gi`, `Ti`.
- Common units and aliases:
  - SI base units,
  - many SI derived units,
  - common imperial length/mass/volume units,
  - common pressure/energy/power units,
  - common speed units,
  - byte/bit units,
  - temperature units.

## Explicitly not complete yet

Pint is large. The Rust core still needs more work before claiming full compatibility:

- full Pint unit definition database,
- all contexts,
- logarithmic units such as dB,
- currency and custom dimensions,
- custom registry files,
- aliases with spelling variants and symbols beyond the current set,
- offset-unit arithmetic policies matching Pint exactly,
- uncertainty/measurement helpers,
- formatting options,
- localization/pluralization beyond current aliases.

## Policy

The Rust crate should fail closed: an unknown or unsupported unit should produce a diagnostic rather than silently becoming dimensionless.
