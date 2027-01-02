# Python analyzer fixtures

These files are plain Python programs, checked by the Rust analyzer in its tests (`cargo test`). Only `14_decorator.py` uses the `@impunity` decorator.

The comments tell what the analyzer must find on each line:

- `# impunity: ok`: nothing;
- `# impunity: error <text>`: an error, with this text in the message;
- `# impunity: warning <text>`: the units are different, and the decorator converts them;
- `# impunity: unchecked <text>`: the unit of a value is unknown and the annotation is trusted.

The test fails if a diagnostic is missing, and if there is one on a line without such a comment.

The analyzer does not rewrite the code: conversions are explicit, with `impunity.convert(value, source, target)` (see `11_explicit_converters.py`) or with a factor (see `13_conversion_factors.py`).
