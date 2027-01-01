# Python AST support matrix for the Rust analyzer

The long-term goal is to account for every Python AST structure. A node may be:

- **Supported**: analyzed precisely enough for unit checking.
- **Conservative**: analyzed with safe loss of precision and a diagnostic when needed.
- **Unsupported**: emits an explicit unsupported-construct diagnostic.
- **Parser-only**: accepted syntactically but not meaningful for units.

This matrix is intentionally more ambitious than the current Python implementation.

## Module and definitions

| AST structure      | Target status | Notes                                                                                         |
| ------------------ | ------------: | --------------------------------------------------------------------------------------------- |
| `Module`           |     Supported | Analyze file-level imports, aliases, globals, functions, classes.                             |
| `FunctionDef`      |     Supported | Signature, body, returns, decorators.                                                         |
| `AsyncFunctionDef` |  Conservative | Same unit rules as functions; await/generator behavior needs special handling.                |
| `ClassDef`         |  Conservative | Track class attrs, instance attrs, methods. Dynamic metaclasses likely unsupported initially. |
| `Lambda`           |  Conservative | Infer parameter annotations where available; otherwise unknown.                               |
| decorators         |  Conservative | Known decorators modeled; unknown decorators may invalidate function semantics.               |

## Statements

| AST structure | Target status | Notes                                                                                 |
| ------------- | ------------: | ------------------------------------------------------------------------------------- |
| `Return`      |     Supported | Check against function return unit.                                                   |
| `Delete`      |   Parser-only | Affects environment; likely remove bindings.                                          |
| `Assign`      |     Supported | Infer RHS, bind/check LHS.                                                            |
| `AnnAssign`   |     Supported | Main annotation path.                                                                 |
| `AugAssign`   |     Supported | Must check operation-specific unit rules. Currently missing in Python implementation. |
| `For`         |  Conservative | Infer iterator element unit; fixed-point/body environment merge.                      |
| `AsyncFor`    |  Conservative | Same as `For` plus async semantics.                                                   |
| `While`       |  Conservative | Loop fixed-point or conservative merge.                                               |
| `If`          |     Supported | Branch environments must merge.                                                       |
| `With`        |  Conservative | Context manager return values may be unknown.                                         |
| `AsyncWith`   |  Conservative | Same as `With`.                                                                       |
| `Match`       |  Conservative | Pattern bindings and branch merge.                                                    |
| `Raise`       |   Parser-only | May terminate flow.                                                                   |
| `Try`         |  Conservative | Merge try/except/else/finally environments.                                           |
| `Assert`      |   Parser-only | May narrow values later; not initially.                                               |
| `Import`      |     Supported | Needed for name resolution.                                                           |
| `ImportFrom`  |     Supported | Needed for aliases and `Annotated`.                                                   |
| `Global`      |  Conservative | Must bind to module environment.                                                      |
| `Nonlocal`    |  Conservative | Closure environment needed.                                                           |
| `Expr`        |     Supported | Analyze calls for argument diagnostics.                                               |
| `Pass`        |     Supported | No effect.                                                                            |
| `Break`       |  Conservative | Loop flow.                                                                            |
| `Continue`    |  Conservative | Loop flow.                                                                            |

## Expressions

| AST structure    | Target status | Notes                                                                                              |
| ---------------- | ------------: | -------------------------------------------------------------------------------------------------- |
| `BoolOp`         |     Supported | Result dimensionless/bool; operands checked as truthy expressions.                                 |
| `NamedExpr`      |     Supported | Bind target to inferred RHS unit.                                                                  |
| `BinOp`          |     Supported | Add/sub require compatible units; mul/div combine dimensions; pow requires dimensionless exponent. |
| `UnaryOp`        |     Supported | `+`, `-` preserve units; `not` dimensionless/bool; invert only dimensionless/integer-like.         |
| `Lambda`         |  Conservative | See definitions.                                                                                   |
| `IfExp`          |     Supported | Branch units must merge.                                                                           |
| `Dict`           |  Conservative | Track key/value unit shapes where homogeneous.                                                     |
| `Set`            |  Conservative | Track element unit if homogeneous.                                                                 |
| `ListComp`       |     Supported | With scoped generators.                                                                            |
| `SetComp`        |     Supported | With scoped generators.                                                                            |
| `DictComp`       |     Supported | With scoped generators.                                                                            |
| `GeneratorExp`   |  Conservative | Lazy element unit.                                                                                 |
| `Await`          |  Conservative | Awaited result unit from coroutine return if known.                                                |
| `Yield`          |  Conservative | Generator yield unit.                                                                              |
| `YieldFrom`      |  Conservative | Delegate yield unit.                                                                               |
| `Compare`        |     Supported | Comparisons require compatible units for ordering/equality. Result dimensionless/bool.             |
| `Call`           |     Supported | Known function signatures; unknown calls produce unknown result unless configured.                 |
| `FormattedValue` |   Parser-only | String formatting generally dimensionless/string.                                                  |
| `JoinedStr`      |   Parser-only | String result.                                                                                     |
| `Constant`       |     Supported | Numeric constants dimensionless unless annotation context gives unit.                              |
| `Attribute`      |  Conservative | `self.x`, class attrs and known module attrs first. General objects later.                         |
| `Subscript`      |  Conservative | Arrays/sequences preserve element unit; dict lookup depends on value unit.                         |
| `Starred`        |  Conservative | Tuple/list unpacking support.                                                                      |
| `Name`           |     Supported | Environment lookup.                                                                                |
| `List`           |  Conservative | Homogeneous lists can carry element unit; current Python implementation warns unsupported.         |
| `Tuple`          |     Supported | Heterogeneous tuple shape support.                                                                 |
| `Slice`          |     Supported | Index/slice expressions dimensionless; result preserves container element unit.                    |

## Operators

| AST structure | Target status | Notes                                                                                                    |
| ------------- | ------------: | -------------------------------------------------------------------------------------------------------- |
| `Add`, `Sub`  |     Supported | Compatible units only. Affine units require care.                                                        |
| `Mult`, `Div` |     Supported | Combine dimensions.                                                                                      |
| `FloorDiv`    |     Supported | Like division for units, but result numeric semantics differ.                                            |
| `Mod`         |  Conservative | Usually compatible operands; Python implementation currently requires RHS dimensionless, probably wrong. |
| `Pow`         |     Supported | Exponent must be statically dimensionless; rational exponents preferred.                                 |
| `MatMult`     |  Conservative | Array/matrix semantics; units multiply unless known library says otherwise.                              |
| bitwise ops   |  Conservative | Usually require dimensionless/integer-like values.                                                       |

## Comprehensions

| AST structure   | Target status | Notes                                                   |
| --------------- | ------------: | ------------------------------------------------------- |
| `comprehension` |     Supported | Scoped target binding, multiple generators, if clauses. |

## Pattern matching

| AST structure    | Target status | Notes                                     |
| ---------------- | ------------: | ----------------------------------------- |
| `MatchValue`     |  Conservative | Check compared values if numeric/unitful. |
| `MatchSingleton` |   Parser-only | None/True/False.                          |
| `MatchSequence`  |  Conservative | Bind sequence element units.              |
| `MatchMapping`   |  Conservative | Bind dict value units.                    |
| `MatchClass`     |  Conservative | Requires class model.                     |
| `MatchStar`      |  Conservative | Sequence rest unit.                       |
| `MatchAs`        |  Conservative | Binding support.                          |
| `MatchOr`        |  Conservative | Merge pattern environments.               |

## Type annotation forms

| Form                                        |         Target status | Notes                                |
| ------------------------------------------- | --------------------: | ------------------------------------ |
| `Annotated[T, "m"]`                         |             Supported | Preferred public syntax.             |
| string annotation `"m"`                     |             Supported | Compatibility with current impunity. |
| type alias `Meters = Annotated[float, "m"]` |             Supported | Needs name resolution.               |
| imported alias                              |             Supported | Needs import graph.                  |
| postponed annotations                       |             Supported | Parse as syntax, do not `eval`.      |
| custom metadata object                      | Unsupported initially | Prefer clear diagnostic.             |

## Current Rust crate status

All the nodes of `rustpython-parser` are visited by the analyzer. What it understands, and its limits, are described in [impunity-check.md](impunity-check.md).
