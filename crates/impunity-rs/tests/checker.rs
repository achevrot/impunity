//! Small programs, with the diagnostics they must produce.

use std::path::{Path, PathBuf};
use std::{fs, process};

use impunity_rs::{CheckOptions, Severity, check_paths, check_source};

const HEADER: &str = "\
import math
import numpy as np
from typing import Annotated, Any
m = Annotated[float, 'm']
ft = Annotated[float, 'ft']
s = Annotated[float, 's']
K = Annotated[float, 'K']
degC = Annotated[float, 'degC']
deg = Annotated[float, 'deg']
ratio = Annotated[float, 'dimensionless']
";

fn messages(source: &str, severity: Severity) -> Vec<String> {
    let source = format!("{HEADER}{source}");
    let result = check_source(Path::new("test.py"), &source, &CheckOptions::default());
    result
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

#[track_caller]
fn ok(source: &str) {
    assert_eq!(messages(source, Severity::Error), Vec::<String>::new());
    assert_eq!(messages(source, Severity::Unchecked), Vec::<String>::new());
}

#[track_caller]
fn error(source: &str, expected: &str) {
    let found = messages(source, Severity::Error);
    assert!(
        found.len() == 1 && found[0].contains(expected),
        "expected one error with {expected:?}, got {found:?}"
    );
}

#[track_caller]
fn warning(source: &str, expected: &str) {
    assert_eq!(messages(source, Severity::Error), Vec::<String>::new());
    let found = messages(source, Severity::Warning);
    assert!(
        found.iter().any(|message| message.contains(expected)),
        "expected {expected:?}, got {found:?}"
    );
}

#[track_caller]
fn unchecked(source: &str, expected: &str) {
    assert_eq!(messages(source, Severity::Error), Vec::<String>::new());
    let found = messages(source, Severity::Unchecked);
    assert!(
        found.iter().any(|message| message.contains(expected)),
        "expected {expected:?}, got {found:?}"
    );
}

#[test]
fn quotients_keep_their_parentheses() {
    ok(
        "def f(d: m, t: s, k: Annotated[float, 'kg']) -> Annotated[float, 'm/(s*kg)']:
    return d / (t * k)",
    );
    ok("def f(t: s) -> Annotated[float, 'Hz']:\n    return 1 / t");
    error("def f(t: s) -> m:\n    return 1 / t", "expected m got 1/s");
}

#[test]
fn keyword_arguments() {
    let g = "def g(x, d: m, *, t: s = 1) -> m:\n    return d\n";
    ok(&format!("{g}def f(a: m, b: s):\n    g(0, d=a, t=b)"));
    error(
        &format!("{g}def f(a: s):\n    g(0, d=a)"),
        "argument `d` of `g`: expected m got s",
    );
    error(
        &format!("{g}def f(a: m):\n    g(0, a, t=a)"),
        "argument `t` of `g`: expected s got m",
    );
    error(
        "def f(d: m = None, *args: m): ...\ndef g(a: m, t: s):\n    f(a, a, t)",
        "expected m got s",
    );
    error(
        "def f(**kwargs: m): ...\ndef g(t: s):\n    f(a=t)",
        "expected m got s",
    );
}

#[test]
fn methods() {
    let class = "class A:
    def g(self, d: m) -> m:
        return d
    @staticmethod
    def h(d: m) -> m:
        return d
    @classmethod
    def k(cls, d: m) -> m:
        return d
    @property
    def p(self) -> m:
        return 1
class B(A):
    def f(self, t: s, d: m):
";
    for call in [
        "self.g",
        "self.h",
        "self.k",
        "A.h",
        "B.k",
        "super().g",
        "A().g",
    ] {
        ok(&format!("{class}        x: m = {call}(d)"));
        error(&format!("{class}        {call}(t)"), "expected m got s");
    }
    error(&format!("{class}        x: s = self.p"), "expected s got m");
}

#[test]
fn attributes() {
    let class = "class A:
    def __init__(self, h: m, t: s):
        self.h = h
        self.t: s = t
";
    ok(&format!(
        "{class}def f(a: A) -> Annotated[float, 'm/s']:\n    return a.h / a.t"
    ));
    error(
        &format!("{class}def f(a: A) -> s:\n    return a.h"),
        "expected s got m",
    );
    error(
        &format!("{class}def f(a: A, h: m):\n    a.t = h"),
        "expected s got m",
    );
    error(
        "from dataclasses import dataclass\n@dataclass\nclass P:\n    x: m\n    t: s\ndef f(a: m):\n    P(a, t=a)",
        "argument `t` of `P`: expected s got m",
    );
    unchecked(
        "class A: ...\ndef f(a: A) -> m:\n    return a.h",
        "`h` is not a known attribute of `A`",
    );
}

#[test]
fn augmented_assignments() {
    ok("def f(a: m, b: m):\n    a += b\n    a *= 2");
    error("def f(a: m, t: s):\n    a += t", "expected m got s");
    error("def f(a: m, t: s):\n    a *= t", "expected m got m*s");
    ok(
        "def f(values: list[m]) -> m:\n    total = 0\n    for v in values:\n        total += v\n    return total",
    );
}

#[test]
fn powers() {
    ok("def f(d: m) -> Annotated[float, 'm^2']:\n    return d ** 2");
    ok("def f(d: m, e: m) -> m:\n    return (d**2 + e**2) ** (1 / 2)");
    error("def f(d: m) -> s:\n    return d ** 2", "expected s got m^2");
    error(
        "def f(d: m):\n    return 2 ** d",
        "exponent must be dimensionless",
    );
    unchecked(
        "def f(d: m, n: int) -> m:\n    return d ** n",
        "exponent is not a simple constant",
    );
    ok("def f(x: ratio, n: int) -> ratio:\n    return x ** 4.256848");
}

#[test]
fn numpy_functions() {
    ok("def f(d: m, e: m) -> m:\n    return np.maximum(np.sqrt(d * e), np.hypot(d, e))");
    error(
        "def f(d: m) -> s:\n    return np.abs(d)",
        "expected s got m",
    );
    error(
        "def f(d: m, t: s):\n    return np.where(d > 0, d, t)",
        "expected m got s",
    );
    error(
        "def f(d: m):\n    np.exp(d)",
        "argument of `np.exp`: expected dimensionless got m",
    );
    unchecked(
        "def f(d: m) -> m:\n    return np.foo(d)",
        "call to `numpy.foo`",
    );
    ok("from math import hypot\ndef f(d: m) -> m:\n    return hypot(d, d)");
}

#[test]
fn the_decorator_converts() {
    let deco =
        "from impunity import impunity\n@impunity\ndef g(h: m) -> m:\n    return h\n@impunity\n";
    for body in [
        "(x: ft) -> m:\n    return 2 * x",
        "(x: ft):\n    y: m = x",
        "(x: ft, z: m) -> m:\n    return z - x",
        "(x: ft):\n    return g(h=x)",
        "(x: ft):\n    for i in range(3):\n        y: m = g(x)",
        "(x: ft, z: m):\n    z += x",
        // the annotation is trusted
        "(x: Any) -> ft:\n    y: m\n    y = x.v\n    return y",
        // x and z are converted to the same unit first
        "(x: ft, z: m) -> ratio:\n    return x / z",
        "(x: ft, z: m) -> m:\n    y = x * z\n    return y ** (1 / 2)",
    ] {
        warning(&format!("{deco}def f{body}"), "by @impunity");
    }
    warning(
        &format!("{deco}class A:\n    def f(self, x: ft) -> m:\n        return g(x)"),
        "implicit conversion ft -> m by @impunity",
    );
}

#[test]
fn the_decorator_knows_the_attributes() {
    let class = "from impunity import impunity\nclass A:\n    def __init__(self, k: m):\n        self.h: m = 1\n        self.k = k\n        self.n = len([k])\n    @impunity\n    def f(self, x: ft)";
    warning(
        &format!("{class} -> m:\n        return self.h + x"),
        "by @impunity",
    );
    warning(
        &format!("{class} -> m:\n        return self.k + x"),
        "by @impunity",
    );
    warning(&format!("{class}:\n        self.h = x"), "by @impunity");
    error(
        &format!("{class}:\n        other = self\n        other.h = x"),
        "not done by @impunity here",
    );
}

#[test]
fn the_decorator_does_not_convert_everywhere() {
    let deco = "from impunity import impunity\n@impunity\n";
    for body in [
        "(x: ft) -> 'm | None':\n    return -x",
        "(x: ft, z: m):\n    return x > z",
        "(x: ft, z: m):\n    return np.abs(z + x)",
        "(x: ft) -> tuple[m, m]:\n    return x, 1",
        "(x: ft) -> 'm | None':\n    return x",
        "(x: deg):\n    return np.sin(x)",
        "(x: ft, z: ft) -> m:\n    y = np.sqrt(x * z)\n    return y",
    ] {
        error(&format!("{deco}def f{body}"), "not done by @impunity here");
    }
    // incompatible units are always errors
    error(
        &format!("{deco}def f(t: s) -> m:\n    return t"),
        "expected m got s",
    );
}

#[test]
fn constants_take_the_unit_of_their_context() {
    ok("def f(a: Annotated[float, 'rad']) -> m:\n    return 5 * np.sin(a) + 1");
    error(
        "def f(d: m, t: s):\n    return 2 * d + t / 3",
        "expected m got s",
    );
    unchecked(
        "def f(d: m) -> tuple[m, m]:\n    return d, d, d",
        "expected 2 values, got 3",
    );
}

#[test]
fn degrees_and_radians() {
    error(
        "def f(a: deg):\n    np.sin(a)",
        "explicit conversion required deg -> rad",
    );
    ok("def f(a: deg) -> ratio:\n    return math.sin(math.radians(a))");
    error(
        "def f(a: deg):\n    np.radians(np.radians(a))",
        "explicit conversion required rad -> deg",
    );
    ok("def f(y: m, x: m) -> deg:\n    return np.degrees(np.arctan2(y, x))");
}

#[test]
fn temperatures() {
    error(
        "def f(t: degC) -> K:\n    return t",
        "explicit conversion required degC -> K",
    );
    ok("def f(t: degC, u: degC) -> K:\n    return t - u");
    ok("def f(t: degC, d: K) -> degC:\n    return t + d");
    error(
        "def f(t: degC, u: degC):\n    return t + u",
        "cannot be added",
    );
    error("def f(t: degC):\n    return 2 * t * t", "affine unit");
}

#[test]
fn explicit_conversions() {
    let import = "from impunity import convert\n";
    ok(&format!(
        "{import}def f(h: ft) -> m:\n    return convert(h, 'ft', 'm')"
    ));
    error(
        &format!("{import}def f(t: s) -> m:\n    return convert(t, 'ft', 'm')"),
        "converted value: expected ft got s",
    );
    error(
        &format!("{import}def f(t: s) -> m:\n    return convert(t, 's', 'm')"),
        "s cannot be converted to m",
    );
    error(
        &format!(
            "{import}def f(h: ft) -> ft:\n    return convert(value=h, source_unit='ft', target_unit='m')"
        ),
        "explicit conversion required m -> ft",
    );
}

#[test]
fn branches() {
    error(
        "def f(c, d: m, t: s):\n    if c:\n        x = d\n    else:\n        x = t\n    return x",
        "branch merge m vs s",
    );
    // the other branch never reaches the end
    ok(
        "def f(c, d: m, t: s) -> m:\n    if c:\n        x = t\n        return d\n    else:\n        x = d\n    return x",
    );
    error(
        "def f(c, d: m, t: s):\n    return d if c else t",
        "expected m got s",
    );
    error(
        "def f(d: m, t: s) -> m:\n    x = d\n    try:\n        x = t\n    except ValueError:\n        pass\n    return x",
        "branch merge",
    );
    error(
        "def f(d: m, t: s):\n    x = d\n    for i in range(3):\n        y: m = x\n        x = t",
        "branch merge",
    );
}

#[test]
fn scopes() {
    // the parameter hides the variable of the module
    unchecked(
        "d: m = 1\ndef f(d) -> s:\n    return d",
        "`d` has no unit annotation",
    );
    error("d: m = 1\ndef f() -> s:\n    return d", "expected s got m");
    ok("d: m = 1\ndef f(t: s):\n    d = t");
    error(
        "d: m = 1\ndef f(t: s):\n    global d\n    d = t",
        "expected m got s",
    );
    error(
        "def f(d: m):\n    def g() -> s:\n        return d\n    return g",
        "expected s got m",
    );
    error(
        "def f() -> s:\n    return LATER\nLATER: m = 1",
        "expected s got m",
    );
    ok("def f(x: m, values: list[s]) -> m:\n    y = [x for x in values]\n    return x");
}

#[test]
fn containers() {
    error(
        "def f(x: dict[str, m]) -> s:\n    return x['a']",
        "expected s got m",
    );
    error(
        "def f(x: dict[str, m]):\n    for k, v in x.items():\n        y: s = v",
        "expected s got m",
    );
    error(
        "def f(x: tuple[m, s]) -> m:\n    return x[-1]",
        "expected m got s",
    );
    error(
        "def f(d: m, t: s):\n    a, b = d, t\n    c: m = b",
        "expected m got s",
    );
    error(
        "def f(d: m, t: s):\n    v = []\n    v.append(d)\n    v.append(t)",
        "expected m got s",
    );
    error(
        "def f(d: m) -> tuple[m, s]:\n    return d, d",
        "expected s got m",
    );
    error(
        "def f(d: list[m], t: list[s]):\n    for a, b in zip(d, t):\n        a + b",
        "expected m got s",
    );
    error("def f(x: list[m], t: s):\n    x[0] = t", "expected m got s");
}

#[test]
fn modern_syntax() {
    error(
        "def f(x: tuple[m, s]) -> m:\n    match x:\n        case (a, b):\n            return b\n    return 0",
        "expected m got s",
    );
    error(
        "def f(d: m) -> s:\n    if (x := d) > 0:\n        return x\n    return 0",
        "expected s got m",
    );
    error(
        "type meter = Annotated[float, 'm']\ndef f[T](d: meter) -> s:\n    return d",
        "expected s got m",
    );
    error(
        "async def g() -> m:\n    return 1\nasync def f() -> s:\n    return await g()",
        "expected s got m",
    );
    error(
        "from collections.abc import Iterator\ndef f(t: s) -> Iterator[m]:\n    yield t",
        "yielded value: expected m got s",
    );
    error(
        "import typing\ndef f(t: typing.Annotated[float, 's']) -> m:\n    return t",
        "expected m got s",
    );
    error("def f(t: s | None) -> m:\n    return t", "expected m got s");
    error(
        "def f(d: m, t: s):\n    return f'{d + t}'",
        "expected m got s",
    );
}

#[test]
fn string_annotations() {
    error("def f(t: 's') -> 'm':\n    return t", "expected m got s");
    error(
        "def f(t: 'min') -> 's':\n    return t",
        "explicit conversion required min -> s",
    );
    error(
        "def f(t: 'Annotated[float, \"s\"]') -> 'm | None':\n    return t",
        "expected m got s",
    );
    ok("class Flight: ...\ndef f(d: 'Flight', x: 'int') -> 'Flight':\n    return d");
    error("def f(d: 'stadium'): ...", "unknown unit `stadium`");
    error(
        "def f(d: Annotated[float, 'stadium']): ...",
        "unknown unit `stadium`",
    );
}

#[test]
fn dynamic_code_is_reported() {
    unchecked("def f(x) -> m:\n    return x", "`x` has no unit annotation");
    unchecked(
        "def f(x, d: m):\n    return d + x",
        "operand: unit unknown, assumed in m",
    );
    unchecked(
        "def f(x, d: m):\n    return d > x",
        "comparison: unit unknown",
    );
    unchecked("def f(x) -> m:\n    return eval(x)", "call to `eval`");
}

#[test]
fn recursion_ends() {
    ok("def f(n, d: m):\n    return f(n - 1, d) if n else d");
    ok("class A(A): ...\nclass B:\n    def __init__(self):\n        self.x = self.x\nB().x");
    let nested = format!(
        "def f(d: m) -> m:\n    return {}d{}",
        "(".repeat(150),
        ")".repeat(150)
    );
    ok(&nested);
    // no exponential behaviour
    let chain = format!("def f(x):\n    return x{}", ".a().b(1)".repeat(200));
    ok(&chain);
    let mut loops = String::from("def f(d: m):\n");
    for i in 1..15 {
        loops += &format!("{}for i{i} in range(3):\n", "    ".repeat(i));
    }
    loops += &format!("{}d += 1", "    ".repeat(15));
    ok(&loops);
}

#[test]
fn comments_ignore_a_line() {
    ok("def f(t: s) -> m:\n    return t  # impunity: ignore");
}

#[test]
fn invalid_files_are_errors() {
    for source in ["def f(:", "try:\n    pass\nexcept A, B:\n    pass"] {
        error(source, "cannot parse the file, nothing is checked");
    }
}

#[test]
fn positions() {
    let source = "def f(t: 's') -> 'm':\n    é = 1; return t\n";
    let result = check_source(Path::new("a.py"), source, &CheckOptions::default());
    let diagnostic = &result.diagnostics[0];
    assert_eq!(
        diagnostic.to_string(),
        "a.py:2:19: error: return value: expected m got s"
    );
    assert!(diagnostic.colored().contains("\x1b[1;31merror\x1b[0m: "));
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("impunity-{name}-{}", process::id()));
        for (file, content) in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        Self(root)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn imported_annotations() {
    let units =
        "from typing import Annotated\nm = Annotated[float, 'm']\ns = Annotated[float, 's']\n";
    let main = "\
from . import constants
from .constants import HEIGHT, climb
from .units import *
import package.constants as c
import package.sub.deep

a: s = HEIGHT
b: s = constants.HEIGHT
d: s = climb(HEIGHT)
e: s = c.HEIGHT
f: s = package.sub.deep.DEPTH
g: m = HEIGHT
";
    let folder = Folder::new(
        "imports",
        &[
            ("package/__init__.py", ""),
            ("package/units.py", units),
            // circular import
            (
                "package/constants.py",
                "from . import main\nfrom .units import m\nHEIGHT: m = 1\ndef climb(h: m):\n    return h * 2\n",
            ),
            ("package/sub/__init__.py", ""),
            (
                "package/sub/deep.py",
                "from ..units import m\nDEPTH: m = 1\n",
            ),
            ("package/main.py", main),
            (".hidden/bad.py", "def"),
            ("venv/pyvenv.cfg", ""),
            ("venv/bad.py", "def"),
        ],
    );
    let result = check_paths(std::slice::from_ref(&folder.0), &CheckOptions::default()).unwrap();
    assert_eq!(result.files, 6);
    let lines: Vec<_> = result
        .diagnostics
        .iter()
        .map(|d| (d.path.file_name().unwrap().to_str().unwrap(), d.line))
        .collect();
    let expected: Vec<_> = (7..=11).map(|line| ("main.py", line)).collect();
    assert_eq!(lines, expected, "{:?}", result.diagnostics);
}
