from __future__ import annotations

import ast
import importlib.util
import inspect
import logging
import sys
import types
import typing
from functools import lru_cache
from math import isclose
from typing import (
    Any,
    Callable,
    ClassVar,
    Dict,
    Optional,
    Union,
    cast,
)

import pint
from typing_extensions import Annotated, Protocol, TypedDict, TypeGuard

from .converters import is_linear
from .quantityNode import QuantityNode, Unit

# annotation_node = Union[ast.Subscript, ast.Name, ast.Constant]

FunctionNode = Union[ast.FunctionDef, ast.AsyncFunctionDef]

# Their variables do not belong to the enclosing function
SCOPES = (
    ast.FunctionDef,
    ast.AsyncFunctionDef,
    ast.ClassDef,
    ast.Lambda,
    ast.ListComp,
    ast.SetComp,
    ast.DictComp,
    ast.GeneratorExp,
)


class HasMetadata(Protocol):
    __metadata__: tuple[str, ...]


def is_annotated(hint: Any) -> TypeGuard[HasMetadata]:
    """Determines whether the annotation is of type Annotated"""
    return isinstance(hint, type(Annotated[int, "spam"]))


_log = logging.getLogger(__name__)


def plain_functions(fun: Any) -> list[types.FunctionType]:
    """List the functions defined in the source of a function or a class."""
    if not isinstance(fun, type):
        # look for the function defined in the source behind other decorators
        candidates = [inspect.unwrap(fun)]
    else:
        candidates = []
        for attr in vars(fun).values():
            if isinstance(attr, property):
                accessors = (attr.fget, attr.fset, attr.fdel)
                candidates.extend(f for f in accessors if f is not None)
            elif isinstance(attr, (staticmethod, classmethod)):
                candidates.append(inspect.unwrap(attr.__func__))
            elif callable(attr) and not isinstance(attr, type):
                candidates.append(inspect.unwrap(attr))
    return [f for f in candidates if isinstance(f, types.FunctionType)]


def is_self(node: ast.AST) -> TypeGuard[ast.Attribute]:
    """Is the node self.x?"""
    return (
        isinstance(node, ast.Attribute)
        and isinstance(node.value, ast.Name)
        and node.value.id == "self"
    )


@lru_cache(maxsize=16)
def parse_file(source: str) -> ast.Module:
    tree = ast.parse(source)
    for node in ast.walk(tree):
        for child in ast.iter_child_nodes(node):
            child.parent = node  # type: ignore
    return tree


@lru_cache(maxsize=256)
def imported_names(source: str) -> list[tuple[str, str, str]]:
    """Names imported with `from module import name as other` at the top level
    of a module: list of (module, name, other). The relative modules start
    with dots."""
    names = []
    pending: list[ast.AST] = list(ast.parse(source).body)
    while pending:
        node = pending.pop()
        if isinstance(node, ast.ImportFrom):
            module = "." * node.level + (node.module or "")
            names.extend(
                (module, alias.name, alias.asname or alias.name)
                for alias in node.names
            )
        elif not isinstance(node, SCOPES):
            pending.extend(ast.iter_child_nodes(node))  # if, try...
    return names


def module_annotations(module: Any) -> Dict[str, Any]:
    """Annotations of the variables of a module"""
    try:
        return getattr(module, "__annotations__", {})
    except Exception:
        # Python 3.14 evaluates them now, and some names may be unknown
        return {}


def enclosing_class(fun: Any) -> Optional[ast.ClassDef]:
    """Source code of a class, or of the class where a method is defined."""
    scopes = fun.__qualname__.split(".")
    if not isinstance(fun, type):
        scopes.pop()
    if not scopes or scopes[-1] == "<locals>":
        return None
    try:
        lines, start = inspect.findsource(inspect.unwrap(fun))
        tree = parse_file("".join(lines))
    except (OSError, SyntaxError, TypeError):
        return None
    # the last one is the closest to the definition of the method
    found = None
    for node in ast.walk(tree):
        if isinstance(node, ast.ClassDef) and node.name == scopes[-1]:
            first = min([node.lineno, *(d.lineno for d in node.decorator_list)])
            if first <= start + 1 <= (node.end_lineno or first):
                found = node
    return found


def local_names(node: FunctionNode) -> set[str]:
    """Names of the variables which belong to a function, and not to the
    module or to the enclosing function."""
    names: set[str] = set()
    shared: set[str] = set()
    pending: list[ast.AST] = list(node.body)
    while pending:
        child = pending.pop()
        if isinstance(child, (ast.Global, ast.Nonlocal)):
            shared.update(child.names)
        elif isinstance(child, ast.Name) and isinstance(child.ctx, ast.Store):
            names.add(child.id)
        elif isinstance(child, SCOPES):
            continue
        pending.extend(ast.iter_child_nodes(child))
    return names - shared


class VarDict(Dict[str, Any]):
    def __missing__(self, key: str) -> None:
        msg = f"Variable {key} is not annotated. Fallback to dimensionless"
        _log.info(msg)
        return None


class PrefixSuffix(TypedDict):
    prefix: str
    suffix: str


def call_target(node: ast.Call) -> tuple[str, Optional[str]]:
    """Name and module of the called function, e.g. ("f", "a.b") for a.b.f().
    The name is empty if it is not static, e.g. for f()()"""
    if isinstance(node.func, ast.Name):
        return node.func.id, None
    if isinstance(node.func, ast.Attribute):
        res = split_attribute(node.func)
        return res["suffix"], res["prefix"]
    return "", None


def quotient(left: Optional[str], right: str) -> str:
    """Unit of a division, e.g. m/(s*kg) and not m/s*kg"""
    if any(op in right for op in "*/ "):
        right = f"({right})"
    return f"{left or 1}/{right}"


def split_attribute(node: ast.Attribute) -> PrefixSuffix:
    """Transform the AST of a.b.c in {'prefix': 'a.b', 'suffix': 'c'}."""

    assert isinstance(node, ast.Attribute)
    suffix = node.attr
    attr = node.value
    prefix = ""
    while isinstance(attr, ast.Attribute):
        prefix = "." + attr.attr + prefix
        attr = attr.value
    if isinstance(attr, ast.Name):
        prefix = attr.id + prefix

    return dict(prefix=prefix, suffix=suffix)


class Visitor(ast.NodeTransformer):
    """Impunity AST visitor class checking for Annotations
    to transform the code if necessary

    Attributes:
        impunity_func : dict[tuple[str, str], Callable]
            Dictionnary of Callables to keep track of functions
            tracked by impunity
        ureg : pint.ApplicationRegistry
            Unit Registry from Pint to manage UoMs. It is the one used by
            pint.Unit: building another one is slow, and it would not know
            the units defined by the user.
    """

    # tuple[module_name, qualified_function_name]
    impunity_func: ClassVar[dict[tuple[str, str], Callable[..., Any]]] = {}
    ureg: ClassVar[pint.ApplicationRegistry] = pint.get_application_registry()
    current_module: str = ""

    def __init__(
        self,
        fun: Callable[..., Any],
        ignore_warnings: Union[bool, str],
        ignore_methods: Union[bool, str],
    ) -> None:
        """
        Constructs all the necessary attributes for the visitor using the
        attributes of the fun Callable.

        Parameters
        ----------
            fun : Callable[..., Any]
                Callable checked by impunity
        """
        self.ignore_methods = ignore_methods
        self.ignore_warnings = ignore_warnings
        # functions being visited, None if the object is not accessible
        self.functions: list[tuple[FunctionNode, Any]] = []
        # names of the functions defined in the current function
        self.nested: set[str] = set()
        self.fun = fun
        self.filename = inspect.getsourcefile(fun)
        self.fun_globals = sys.modules[self.fun.__module__].__dict__
        x: Dict[str, str] = {}
        self.vars = VarDict(x)
        Visitor.current_module = fun.__module__
        self.module_loading()
        self.module_vars = VarDict(self.vars)
        # units of self.x: from annotations, or from the values
        self.declared_attr: Dict[str, str] = {}
        self.class_attr: Dict[str, Unit] = {}
        self.attribute_loading()

    def fun_header(self, node: ast.AST) -> str:
        # line numbers are those of the original file
        lineno = getattr(node, "lineno", 0)
        fun: Any = self.fun
        return f"{self.filename}:{lineno} (in {fun.__name__}) "

    def get_annotation_unit(self, node: ast.expr) -> Optional[str]:
        """
        Return a UoM from an AST Node.
        Return None if the node is not compatible.

        :param node: Node with an annotation
        :type node: ast.expr with annotation
        :return: Optional str of the UoM
        :rtype: Optional[str]
        """

        unit = None

        if isinstance(node, ast.Constant):
            if isinstance(node.value, str):
                value = self.evaluate_annotation(node.value, self.fun_globals)
                if is_annotated(value):
                    unit = value.__metadata__[0]
                elif isinstance(value, str) and self.is_unit(value):
                    unit = value

        elif isinstance(node, ast.Attribute):
            res = split_attribute(node)
            module = self.fun_globals.get(res["prefix"], None)
            if module is not None:
                handle = getattr(module, res["suffix"], None)
                if is_annotated(handle):
                    unit = handle.__metadata__[0]
                if isinstance(handle, str):
                    unit = handle

        elif isinstance(node, ast.Subscript):
            # Annotated[float, "m"], but not list[...] or Optional[...]
            if self.is_annotated_type(node.value) and isinstance(
                node.slice, ast.Tuple
            ):
                unit_node = node.slice.elts[1]
                if isinstance(unit_node, ast.Constant):
                    unit = unit_node.value

        # case where node's parent is an AnnAssign
        elif isinstance(node, ast.Name):
            alias = self.fun_globals.get(node.id, None)
            if is_annotated(alias):
                unit = alias.__metadata__[0]
            elif isinstance(node.parent, ast.AnnAssign):  # type: ignore
                unit = self.get_node_unit(node).unit

        return unit  # type: ignore

    def is_annotated_type(self, node: ast.expr) -> bool:
        """Is it typing.Annotated, possibly imported with another name?"""
        if isinstance(node, ast.Attribute):
            return node.attr == "Annotated"
        if isinstance(node, ast.Name):
            return (
                node.id == "Annotated"
                or self.fun_globals.get(node.id, None) is Annotated
            )
        return False

    def visit(self, root: ast.AST) -> ast.AST:  # ty: ignore[lost-keyword-for-regular-parameter]
        """
        Initiate the visit of the root AST. Returns a checked ast.AST
        eventually modified to keep UoM coherence.

        Args:
            root : ast.AST
                root of the AST to visit
        """

        # Adding the "parent" attribute to every nodes of the AST
        for node in ast.walk(root):
            for child in ast.iter_child_nodes(node):
                child.parent = node  # type: ignore
        method = "visit_" + root.__class__.__name__
        visitor = getattr(self, method, self.generic_visit)
        new_node = visitor(root)
        return new_node

    @classmethod
    def add_func(cls, fun: Callable[..., Any]) -> None:
        """Add function to the impunity function dictionnary"""
        fun = inspect.unwrap(fun)
        cls.impunity_func[fun.__module__, fun.__qualname__] = fun

    def get_module(self, name: str) -> Optional[types.ModuleType]:
        """Module known as "a.b" in the code of the function."""
        first, *others = name.split(".")
        value = self.fun_globals.get(first, None)
        for other in others:
            value = getattr(value, other, None)
        return value if isinstance(value, types.ModuleType) else None

    def get_func(
        self, name: str, module: None | str = None
    ) -> None | Callable[..., Any]:
        """Function called in the code, if it is tracked by impunity."""
        if module is None:
            if name in self.nested:
                return None
            fun = self.fun_globals.get(name, None)
        else:
            owner = self.get_module(module)
            if owner is None:
                return self.impunity_func.get((module, name), None)
            fun = getattr(owner, name, None)
        if not callable(fun):
            return None
        fun = inspect.unwrap(fun)
        # the name is not enough: methods may have the same one
        key = (
            getattr(fun, "__module__", ""),
            getattr(fun, "__qualname__", ""),
        )
        return self.impunity_func.get(key, None)

    def node_convert(
        self,
        expected_unit: Optional[str],
        received_unit: Optional[str],
        received_node: ast.expr,
    ) -> ast.expr:
        """check if the expected and the received units are coherents with
        each other by using the Pint library. Modify the received node
        accordingly and returns it.

        Parameters:
            - expected_unit : str
                expected Unit of Measure string
            - received_unit : str
                received Unit of Measure string
            - received_node : QuantityNode
                received Quantity Node

        Returns:
            - QuantityNode: Input Quantity Node, eventually modified for unit
            coherence.

        """
        if not isinstance(expected_unit, str) or not isinstance(
            received_unit, str
        ):
            return received_node

        if received_unit != expected_unit and not self.is_convertible(
            received_unit, expected_unit
        ):
            if not self.ignore_warnings:
                _log.warning(
                    self.fun_header(received_node)
                    + f"The conversion from {received_unit} to {expected_unit} "
                    + "is not linear and is not done by impunity: use "
                    + "impunity.convert"
                )
            return received_node

        if received_unit != expected_unit and "dimensionless" not in (
            received_unit,
            expected_unit,
        ):
            received_pint_unit = pint.Unit(received_unit)
            expected_pint_unit = pint.Unit(expected_unit)
            if received_pint_unit.is_compatible_with(expected_pint_unit):
                Q_ = self.ureg.Quantity
                r0 = Q_(0, received_unit)
                r1 = Q_(1, received_unit)
                r10 = Q_(10, received_unit)

                e0 = r0.to(expected_unit)
                e1 = r1.to(expected_unit)
                e10 = r10.to(expected_unit)

                if r0.m == e0.m:
                    conv_value = expected_pint_unit.from_(received_pint_unit).m
                    if not isinstance(conv_value, int):
                        # Pint uses NumPy for logarithmic units
                        conv_value = float(conv_value)

                    if conv_value == 1:
                        new_node = received_node
                    else:
                        new_node = ast.BinOp(
                            received_node,
                            ast.Mult(),
                            ast.Constant(conv_value),
                        )

                elif (e1.m - e0.m) == 1:
                    conv_value = (
                        expected_pint_unit.from_(received_pint_unit).m
                    ) - 1

                    # if conv_value == 0:
                    #     new_node = received_node
                    # else:
                    new_node = ast.BinOp(
                        received_node,
                        ast.Add(),
                        ast.Constant(float(conv_value)),
                    )

                elif isclose(10 * (e1.m - e0.m) + e0.m, e10.m):
                    new_node = ast.BinOp(
                        ast.BinOp(
                            received_node,
                            ast.Mult(),
                            ast.Constant(float(e1.m - e0.m)),
                        ),
                        ast.Add(),
                        ast.Constant(float(e0.m)),
                    )
                else:
                    new_node = received_node

            else:
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(received_node)
                        + f"Expected unit {expected_unit} "
                        + f"but received incompatible unit {received_unit}."
                    )
                new_node = received_node
        else:
            new_node = received_node
        return new_node

    def module_loading(self) -> None:
        # Adding all annotations from own module
        module = sys.modules[self.fun.__module__]
        for name, anno in module_annotations(module).items():
            unit = self.annotation_unit(anno, module)
            if unit is not None:
                self.vars[name] = unit

        for name, unit in self.imported_units(module).items():
            self.vars.setdefault(name, unit)

        for var_name, val in self.fun_globals.items():
            if is_annotated(val):
                self.vars[var_name] = val.__metadata__[0]
            # from module import name, if the source is not available
            if isinstance(val, types.ModuleType):
                annotations = module_annotations(val)
                for name, anno in annotations.items():
                    value = getattr(val, name, None)
                    if name in self.vars or value is None:
                        continue
                    if self.fun_globals.get(name, None) is value:
                        self.vars[name] = self.annotation_unit(anno, val)

    def imported_units(
        self, module: types.ModuleType, visited: tuple[str, ...] = ()
    ) -> Dict[str, str]:
        """Units of the variables imported with `from module import name`.

        Nothing but the source code tells where they come from.
        """
        try:
            lines, _ = inspect.findsource(module)
            names = imported_names("".join(lines))
        except (OSError, SyntaxError, TypeError):
            return {}

        units: Dict[str, str] = {}
        others: Dict[str, Dict[str, str]] = {}
        visited = (*visited, module.__name__)
        package = getattr(module, "__package__", None)
        missing = object()
        for source, name, bound in names:
            try:
                source = importlib.util.resolve_name(source, package)
            except ImportError:
                continue
            origin = sys.modules.get(source, None)
            if origin is None or source in visited:
                continue
            annotations = module_annotations(origin)
            if name == "*":
                public = getattr(origin, "__all__", None)
                if public is None:
                    public = [n for n in vars(origin) if n[0] != "_"]
                pairs = [(n, n) for n in public]
            else:
                pairs = [(name, bound)]
            for name, bound in pairs:
                value = getattr(origin, name, missing)
                # not imported yet, or replaced since then
                if vars(module).get(bound, None) is not value:
                    continue
                if name in annotations:
                    unit = self.annotation_unit(annotations[name], origin)
                elif callable(value) or isinstance(value, types.ModuleType):
                    continue
                else:
                    # imported from yet another module
                    if source not in others:
                        others[source] = self.imported_units(origin, visited)
                    unit = others[source].get(name, None)
                if unit is not None:
                    units[bound] = unit
        return units

    def get_annotations(
        self, name: str, module: None | str = None
    ) -> Optional[Dict[str, Any]]:
        """Get annotations of a function found in the impunity_func class dict.
        Returns None if the function is not annotated.

        Parameters:
            - name : str
                name of the function for which annotations are required

        Returns:
            - Optional dict of annotations
        """

        fun = self.get_func(name, module)
        return None if fun is None else self.signature(fun)

    def signature(self, fun: Any) -> Optional[Dict[str, Any]]:
        """Evaluated annotations of a function"""
        annotations = getattr(fun, "__annotations__", None)
        if not annotations:
            return None
        return {
            k: self.evaluate_annotation(v, fun.__globals__)
            if isinstance(v, str)
            else v
            for k, v in annotations.items()
        }

    def evaluate_annotation(
        self, annotation: str, names: Dict[str, Any]
    ) -> Any:
        """Evaluate a string annotation: it is either the source code of the
        annotation (from __future__ import annotations) or directly a unit.

        Returns None if the annotation is neither.
        """
        try:
            value = eval(annotation, names)
        except Exception:
            value = None
        if is_annotated(value) or isinstance(value, str):
            return value
        if isinstance(value, type) and not self.is_unit(annotation):
            return value  # a class, but not the unit "m" if there is a class m
        if hasattr(value, "__args__"):  # Tuple[...]
            return value
        return annotation if self.is_unit(annotation) else None

    def is_unit(self, unit: str) -> bool:
        try:
            pint.Unit(unit)
        except Exception:
            return False
        return True

    def attribute_loading(self) -> None:
        """Find the units of the attributes in the source of the class.

        The class does not exist yet when one of its methods is decorated.
        """
        klass = enclosing_class(self.fun)
        if klass is None:
            return

        values: Dict[str, set[Optional[str]]] = {}
        for method in klass.body:
            if isinstance(method, ast.AnnAssign):  # h: Annotated[float, "m"]
                if isinstance(method.target, ast.Name):
                    unit = self.get_annotation_unit(method.annotation)
                    if unit is not None:
                        self.declared_attr[method.target.id] = unit
            if not isinstance(method, (ast.FunctionDef, ast.AsyncFunctionDef)):
                continue

            args = method.args
            params = {
                arg.arg: self.get_annotation_unit(arg.annotation)
                for arg in [*args.posonlyargs, *args.args, *args.kwonlyargs]
                if arg.annotation is not None
            }
            for name in local_names(method):
                params.pop(name, None)
            for node in ast.walk(method):
                if isinstance(node, ast.AnnAssign) and is_self(node.target):
                    # self.h: Annotated[float, "m"] = ...
                    unit = self.get_annotation_unit(node.annotation)
                    if unit is not None:
                        self.declared_attr[node.target.attr] = unit
                elif isinstance(node, ast.Assign):
                    # self.h = h
                    for target in node.targets:
                        if is_self(target):
                            name = getattr(node.value, "id", "")
                            units = values.setdefault(target.attr, set())
                            units.add(params.get(name, None))

        for name, units in values.items():
            if len(units) == 1:
                self.class_attr[name] = units.pop()

    def attribute_unit(self, node: ast.Attribute) -> Unit:
        """Unit of a.b: an attribute of the class or a variable of a module"""
        if is_self(node):
            if node.attr in self.declared_attr:
                return self.declared_attr[node.attr]
            return self.class_attr.get(node.attr, None)

        module = self.get_module(split_attribute(node)["prefix"])
        annotations = module_annotations(module)
        return self.annotation_unit(annotations.get(node.attr, None), module)

    def annotation_unit(self, annotation: Any, module: Any) -> Optional[str]:
        """Unit in the annotation of a variable of a module"""
        if isinstance(annotation, str):
            annotation = self.evaluate_annotation(annotation, vars(module))
        if is_annotated(annotation):
            annotation = annotation.__metadata__[0]
        return annotation if isinstance(annotation, str) else None

    def warn_attribute(self, node: ast.expr, unit: Unit) -> None:
        if is_self(node) and isinstance(unit, str) and not self.ignore_warnings:
            _log.warning(
                self.fun_header(node)
                + f"The unit of self.{node.attr} is unknown, assumed in {unit}"
            )

    def warn_list(self, node: ast.AST) -> None:
        if not self.ignore_warnings:
            _log.warning(
                self.fun_header(node)
                + "lists are not supported by impunity "
                + "(but numpy arrays are)"
            )

    def is_list_annotation(self, node: ast.expr) -> bool:
        """Is it a list of values with a unit, e.g. Annotated[list, "m"]?"""
        if not isinstance(node, ast.Subscript):
            return False
        if not self.is_annotated_type(node.value):
            return False
        if not isinstance(node.slice, ast.Tuple):
            return False
        kind = node.slice.elts[0]
        if isinstance(kind, ast.Subscript):
            kind = kind.value
        name = kind.attr if isinstance(kind, ast.Attribute) else ""
        if isinstance(kind, ast.Name):
            name = kind.id
        return name in ("list", "List")

    def visit_ClassDef(self, node: ast.ClassDef) -> ast.ClassDef:
        """Method called by the visitor if the visited node is
        a class defintion. Is can be the root node in impunity

        Args:
            node (ast.ClassDef): Visited Class Definition

        """
        return cast(ast.ClassDef, self.generic_visit(node))

    def visit_FunctionDef(self, node: FunctionNode) -> FunctionNode:
        """Method called by the visitor if the visited node is
        function defintion. Is usually the root node in impunity

        Args:
            node (ast.FunctionDef): Visited Function Definition

        """

        if self.ignore_methods:
            return node

        # check for impunity decorator:
        if node.decorator_list:
            for decorator in node.decorator_list:
                if isinstance(decorator, ast.Call) and isinstance(
                    decorator.func, ast.Name
                ):
                    if decorator.func.id == "impunity":
                        for kw in decorator.keywords:
                            if hasattr(kw, "value"):
                                if kw.arg == "ignore" and kw.value.value:  # type: ignore
                                    return node

        outer = (self.vars, self.nested, self.fun)

        fun: Any = None
        if self.functions:
            self.nested.add(node.name)
        elif isinstance(self.fun, type):
            fun = self.find_method(node)
        else:
            fun = self.fun
            self.add_func(fun)

        # the variables of a class are not visible in its methods
        self.vars = VarDict(self.vars if self.functions else self.module_vars)
        self.nested = set(self.nested)
        if fun is not None:
            self.fun = fun

        # local variables hide those of the module
        args = node.args
        positional = [*args.posonlyargs, *args.args, *args.kwonlyargs]
        others = [arg for arg in (args.vararg, args.kwarg) if arg is not None]
        for name in local_names(node) | {a.arg for a in positional + others}:
            self.vars.pop(name, None)

        # from function signature
        for arg in positional:
            if arg.annotation is not None:
                anno_unit = self.get_annotation_unit(arg.annotation)
                if anno_unit is not None and anno_unit in self.ureg:
                    self.vars[arg.arg] = anno_unit
                else:
                    self.vars[arg.arg] = None
                    # Removing this warning: not all parameters have to be
                    # physical quantities
                    # _log.warning(
                    #     self.fun_header(node)
                    #     + "Signature of annotated functions must be "
                    #     + "of type string or typing.Annotated"
                    # )

        # Check units in the return node
        self.functions.append((node, fun))
        self.generic_visit(node)
        self.functions.pop()
        self.vars, self.nested, self.fun = outer
        return node

    def visit_AsyncFunctionDef(
        self, node: ast.AsyncFunctionDef
    ) -> FunctionNode:
        return self.visit_FunctionDef(node)

    def find_method(self, node: FunctionNode) -> Optional[types.FunctionType]:
        """Method of the decorated class defined by this node."""
        lines = {node.lineno, *(d.lineno for d in node.decorator_list)}
        for fun in plain_functions(self.fun):
            code = fun.__code__
            if code.co_name == node.name and code.co_firstlineno in lines:
                return fun
        return None

    def get_node_unit(self, node: Optional[ast.expr]) -> QuantityNode:
        """Method to induce the unit of a node through recursive
        calls on children if any.

        Args:
            node (ast.AST): input node

        Returns:
            QuantityNode: QuantityNode(node, induced_unit)
        """

        new_node: Union[ast.BinOp, ast.IfExp, ast.Call]

        if isinstance(node, ast.Constant):
            return QuantityNode(node, None)  # self.vars[node.value])
        if isinstance(node, ast.Attribute):
            node.value = cast(ast.expr, self.visit(node.value))
            return QuantityNode(node, self.attribute_unit(node))
        if isinstance(node, ast.Subscript):
            value = self.get_node_unit(node.value)
            node.value = cast(ast.expr, value.node)
            return QuantityNode(node, value.unit)
        elif isinstance(node, ast.Tuple):
            elems = list(map(self.get_node_unit, node.elts))
            if len(elems) == 1:
                return QuantityNode(elems[0].node, elems[0].unit)
            else:
                # TODO Sequence[Unit] should we clean?
                return QuantityNode(
                    ast.Tuple(
                        [elem.node for elem in elems],  # type: ignore
                        ctx=node.ctx,
                    ),
                    [elem.unit for elem in elems],  # type: ignore
                )
        elif isinstance(node, ast.List):
            if node.elts:  # nothing to convert in an empty list
                self.warn_list(node)
            node = cast(ast.List, self.generic_visit(node))
            return QuantityNode(node, "dimensionless")

        elif isinstance(node, ast.Set):
            # TODO Sequence[Unit] should we clean?
            elems = list(map(self.get_node_unit, node.elts))
            return QuantityNode(
                ast.Set([elem.node for elem in elems]),  # type: ignore
                [elem.unit for elem in elems],  # type: ignore
            )

        elif isinstance(node, ast.Dict):
            # A mapping has no single unit. Convert its values without
            # unpacking singleton tuples such as dimension labels.
            def rewrite_value(value: ast.expr) -> ast.expr:
                if isinstance(value, ast.Tuple):
                    value.elts = [rewrite_value(item) for item in value.elts]
                    return value
                converted = self.get_node_unit(value).node
                assert converted is not None
                return converted

            node.values = [rewrite_value(value) for value in node.values]
            return QuantityNode(node, None)
        elif isinstance(node, ast.Name):
            return QuantityNode(node, self.vars[node.id])

        elif isinstance(node, ast.BinOp) and isinstance(
            node.op, (ast.Add, ast.Sub)
        ):
            left = self.get_node_unit(node.left)
            right = self.get_node_unit(node.right)

            if left.unit is None or right.unit is None:
                self.warn_attribute(node.left, right.unit)
                self.warn_attribute(node.right, left.unit)
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(
                    ast.copy_location(new_node, node),
                    left.unit if left.unit is not None else right.unit,
                )

            if self.is_absolute(left.unit) or self.is_absolute(right.unit):
                return self.temperatures(node, left, right)

            if pint.Unit(left.unit).is_compatible_with(pint.Unit(right.unit)):
                conv_value = pint.Unit(left.unit).from_(pint.Unit(right.unit)).m
                new_node = ast.BinOp(
                    left.node,  # type:ignore
                    node.op,
                    ast.BinOp(
                        right.node,  # type:ignore
                        ast.Mult(),
                        ast.Constant(conv_value),
                    ),
                )
                return QuantityNode(
                    ast.copy_location(new_node, node), left.unit
                )

            else:
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + f"Type {left.unit} and {right.unit} "
                        + "are not compatible. Fallback to dimensionless"
                    )
                return QuantityNode(node, "dimensionless")

        elif isinstance(node, ast.BinOp) and isinstance(
            node.op, (ast.Mult, ast.Div)
        ):
            left = self.get_node_unit(node.left)
            right = self.get_node_unit(node.right)

            if left.unit is None or right.unit is None:
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                unit = left.unit if left.unit is not None else right.unit
                if left.unit is None and isinstance(right.unit, str):
                    if isinstance(node.op, ast.Div):
                        unit = quotient(None, right.unit)
                return QuantityNode(ast.copy_location(new_node, node), unit)

            if is_annotated(left.unit):
                left.unit = left.unit.__metadata__[0]

            if is_annotated(right.unit):
                right.unit = right.unit.__metadata__[0]

            if self.is_absolute(left.unit) or self.is_absolute(right.unit):
                if not self.ignore_warnings:
                    advice = "kelvins"
                    if self.is_logarithmic(left.unit) or self.is_logarithmic(
                        right.unit
                    ):
                        advice = "a linear unit"
                    _log.warning(
                        self.fun_header(node)
                        + f"Values in {left.unit} and {right.unit} cannot be "
                        + f"multiplied or divided: convert them to {advice}"
                    )
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(ast.copy_location(new_node, node), None)

            if pint.Unit(left.unit).is_compatible_with(pint.Unit(right.unit)):
                conv_value = pint.Unit(left.unit).from_(pint.Unit(right.unit)).m
                new_node = ast.BinOp(
                    left.node,  # type: ignore
                    node.op,
                    ast.BinOp(
                        right.node,  # type: ignore
                        ast.Mult(),
                        ast.Constant(conv_value),
                    ),
                )
                unit = (
                    f"{left.unit}*{left.unit}"
                    if isinstance(node.op, ast.Mult)
                    else "dimensionless"
                )
                return QuantityNode(ast.copy_location(new_node, node), unit)

            else:
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                unit = (
                    f"{left.unit}*{right.unit}"
                    if isinstance(node.op, ast.Mult)
                    else quotient(left.unit, right.unit)
                )
                return QuantityNode(ast.copy_location(new_node, node), unit)

        elif isinstance(node, ast.BinOp) and isinstance(node.op, ast.Pow):
            left = self.get_node_unit(node.left)
            right = self.get_node_unit(node.right)

            if left.unit is None:
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(
                    ast.copy_location(new_node, node), left.unit
                )

            if is_annotated(left.unit):
                left.unit = left.unit.__metadata__[0]

            if is_annotated(right.unit):
                right.unit = right.unit.__metadata__[0]

            if left.unit == "dimensionless":
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(new_node, "dimensionless")

            if right.unit is not None:
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + "The exponent cannot be evaluated statically or is "
                        + "not dimensionless."
                    )

                return QuantityNode(node, None)

            elif isinstance(right.node, ast.Constant):
                unit = f"({left.unit})^({right.node.value!r})"
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(new_node, unit)

            elif isinstance(right.node, ast.BinOp):
                pow_right = right.node.right
                pow_left = right.node.left
                if isinstance(pow_left, ast.Constant) and isinstance(
                    pow_right, ast.Constant
                ):
                    if isinstance(right.node.op, ast.Mult):
                        unit = (
                            f"({left.unit})^({pow_left.value!r}"
                            + f"*{pow_right.value!r})"
                        )
                    elif isinstance(right.node.op, ast.Div):
                        unit = (
                            f"({left.unit})^({pow_left.value!r}"
                            + f"/{pow_right.value!r})"
                        )
                    elif isinstance(right.node.op, ast.Add):
                        unit = (
                            f"({left.unit})^({pow_left.value!r}"
                            + f"+{pow_right.value!r})"
                        )
                    elif isinstance(right.node.op, ast.Sub):
                        unit = (
                            f"({left.unit})^({pow_left.value!r}"
                            + f"-{pow_right.value!r})"
                        )
                    else:
                        if not self.ignore_warnings:
                            _log.warning(
                                self.fun_header(node)
                                + "The exponent cannot be "
                                + "statically evaluated or "
                                + "is not dimensionless."
                            )
                        new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                        return QuantityNode(new_node, None)
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(new_node, unit)

            else:
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + "The exponent cannot be statically evaluated or "
                        + "is not dimensionless."
                    )
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(new_node, None)

        elif isinstance(node, ast.BinOp) and isinstance(node.op, ast.Mod):
            left = self.get_node_unit(node.left)
            right = self.get_node_unit(node.right)

            if is_annotated(left.unit):
                left.unit = left.unit.__metadata__[0]

            if is_annotated(right.unit):
                right.unit = right.unit.__metadata__[0]

            if not (right.unit is None or right.unit == "dimensionless"):
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + "The modulo must be dimensionless"
                    )

            new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
            return QuantityNode(new_node, left.unit)

        elif isinstance(node, ast.BinOp):
            if not self.ignore_warnings:
                _log.warning(
                    self.fun_header(node)
                    + "Binary Operation not supported yet."
                )
            return QuantityNode(node, None)

        elif isinstance(node, ast.UnaryOp) and isinstance(
            node.op, (ast.USub, ast.UAdd)
        ):
            operand = self.get_node_unit(node.operand)
            unary = ast.UnaryOp(node.op, cast(ast.expr, operand.node))
            return QuantityNode(ast.copy_location(unary, node), operand.unit)

        elif isinstance(node, ast.IfExp):
            body = self.get_node_unit(node.body)
            orelse = self.get_node_unit(node.orelse)

            new_node = ast.IfExp(
                test=cast(ast.expr, self.visit(node.test)),
                body=body.node,  # type: ignore
                orelse=orelse.node,  # type: ignore
            )

            if body.unit != orelse.unit:
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + "Ternary operator with mixed units."
                    )
                return QuantityNode(ast.copy_location(new_node, node), None)
            else:
                return QuantityNode(
                    ast.copy_location(new_node, node), body.unit
                )

        elif isinstance(node, ast.Call):
            node = cast(ast.Call, self.generic_visit(node))
            id_, module = call_target(node)
            signature = self.get_annotations(id_, module)

            if not signature:
                return QuantityNode(node, None)

            new_node = self.convert_arguments(
                node, id_, module, signature, warn_unitless=True
            )

            return_unit = signature.get("return", None)
            if is_annotated(return_unit):
                return_unit = return_unit.__metadata__[0]
            elif not isinstance(return_unit, str) and not hasattr(
                return_unit, "__args__"
            ):
                return_unit = None  # regular type, without a unit

            return QuantityNode(new_node, return_unit)

        elif node is not None:
            # unknown unit, but there may be calls to check in there
            return QuantityNode(cast(ast.expr, self.visit(node)), None)

        else:
            return QuantityNode(node, None)

    def is_absolute(self, unit: Unit) -> bool:
        """Is zero not really zero, as for degC?"""
        if not isinstance(unit, str):
            return False
        try:
            return self.ureg.Quantity(0, unit).to_root_units().m != 0
        except pint.PintError:
            return False

    def is_logarithmic(self, unit: Unit) -> bool:
        """Is it a unit such as dB or dBm?"""
        if not isinstance(unit, str) or not self.is_absolute(unit):
            return False
        base = str(self.ureg.Quantity(1, unit).to_root_units().units)
        return not is_linear(unit, base, self.ureg.get())

    def is_convertible(self, received: str, expected: str) -> bool:
        """False between logarithmic and linear units, e.g. from dBm to mW."""
        if not (self.is_absolute(received) or self.is_absolute(expected)):
            return True
        if not pint.Unit(received).is_compatible_with(pint.Unit(expected)):
            return True  # there is another warning
        return is_linear(received, expected, self.ureg.get())

    def levels(
        self, operator: ast.operator, first: str, second: str
    ) -> tuple[Optional[str], str]:
        """Unit of a sum with logarithmic units, and expected unit of the
        second term. The unit is None if the sum has no meaning.

        - dB + dB is in dB, and dBm + dB in dBm;
        - dBm - dBm is a ratio, in dB;
        - dBm + dBm, or dBm + mW, are not sums of powers.
        """
        if not (self.is_logarithmic(first) and self.is_logarithmic(second)):
            return None, second
        level = not pint.Unit(first).dimensionless
        other_level = not pint.Unit(second).dimensionless
        if not other_level:
            return first, "dB" if level else first
        if isinstance(operator, ast.Add):
            return (None if level else second), second
        if level and pint.Unit(first).is_compatible_with(pint.Unit(second)):
            return "dB", first
        return None, second

    def temperatures(
        self, node: ast.BinOp, left: QuantityNode, right: QuantityNode
    ) -> QuantityNode:
        """Addition or subtraction with temperatures such as 20 degC.

        - degC - degC is a difference, in delta_degC;
        - degC + K and degC - K: the second one is a difference;
        - K + degC and K - degC: the second one is converted to K.

        Logarithmic units are not absolute values either: see `levels`.
        """
        assert left.node is not None and right.node is not None
        first, second = cast(str, left.unit), cast(str, right.unit)
        value, other = left.node, right.node
        unit: Optional[str] = first
        expected = first
        if self.is_logarithmic(first) or self.is_logarithmic(second):
            unit, expected = self.levels(node.op, first, second)
            if unit == second and expected == second:
                # dB + dBm
                value = self.node_convert("dB", first, value)
        elif not pint.Unit(first).is_compatible_with(pint.Unit(second)):
            unit = None
        elif self.is_absolute(first):
            delta = f"delta_{pint.Unit(first)}"
            if not self.is_absolute(second):
                expected = delta
            elif isinstance(node.op, ast.Sub):
                unit = delta
            else:
                unit = None
        elif isinstance(node.op, ast.Add) and str(pint.Unit(first)).startswith(
            "delta_"
        ):
            # 5 delta_degC + 20 degC
            unit = expected = second
            delta = f"delta_{pint.Unit(second)}"
            value = self.node_convert(delta, first, value)

        if unit is None:
            if not self.ignore_warnings:
                operation = (
                    "added" if isinstance(node.op, ast.Add) else "subtracted"
                )
                _log.warning(
                    self.fun_header(node)
                    + f"Values in {first} and {second} cannot be "
                    + operation
                )
        else:
            other = self.node_convert(expected, second, other)
        new_node = ast.BinOp(value, node.op, other)
        return QuantityNode(ast.copy_location(new_node, node), unit)

    def visit_Call(self, node: ast.Call) -> ast.Call:
        """Method called by the visitor if the visited node is a Call node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.Call): input node

        """

        # the arguments may contain other calls
        node = cast(ast.Call, self.generic_visit(node))
        name, module = call_target(node)
        signature = self.get_annotations(name, module)
        if not signature:
            return node
        return self.convert_arguments(node, name, module, signature)

    def convert_arguments(
        self,
        node: ast.Call,
        name: str,
        module: None | str,
        signature: Dict[str, Any],
        warn_unitless: bool = False,
    ) -> ast.Call:
        """Check the arguments of a call to a function known by impunity, and
        convert them to the units in its signature."""

        if getattr(node, "converted", False):
            # nested calls may be visited more than once
            return node

        def convert(param: str, arg: ast.expr) -> ast.expr:
            expected = signature.get(param, None)
            if is_annotated(expected):
                expected = expected.__metadata__[0]
            received = self.get_node_unit(arg)
            if is_annotated(received.unit):
                received.unit = received.unit.__metadata__[0]
            if (
                received.unit is None
                and isinstance(expected, str)
                and warn_unitless
                and not self.ignore_warnings
            ):
                _log.warning(
                    self.fun_header(node)
                    + f"Function {name} expected unit "
                    + f"{expected} but received unitless quantity"
                )
            assert received.node is not None
            return self.node_convert(expected, received.unit, received.node)

        fun = cast(Callable[..., Any], self.get_func(name, module))
        positional = [
            param.name
            for param in inspect.signature(fun).parameters.values()
            if param.kind
            in (param.POSITIONAL_ONLY, param.POSITIONAL_OR_KEYWORD)
        ]

        new_args = list(node.args)
        for i, (param, arg) in enumerate(zip(positional, node.args)):
            if isinstance(arg, ast.Starred):
                break  # the next positions are unknown
            new_args[i] = convert(param, arg)

        new_keywords = [
            ast.copy_location(
                ast.keyword(keyword.arg, convert(keyword.arg, keyword.value)),
                keyword,
            )
            if keyword.arg is not None
            else keyword
            for keyword in node.keywords
        ]

        new_node = ast.copy_location(
            ast.Call(func=node.func, args=new_args, keywords=new_keywords),
            node,
        )
        new_node.converted = True  # type: ignore
        return new_node

    def visit_AnnAssign(self, node: ast.AnnAssign) -> ast.AnnAssign:
        """Method called by the visitor if the visited node is an
        Annotated Assignement node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.AnnAssign): input node

        """

        is_list = isinstance(node.value, ast.List)
        if not is_list or not node.value.elts:
            # the other lists have their own warning
            if self.get_annotation_unit(node.annotation) is not None and (
                is_list or self.is_list_annotation(node.annotation)
            ):
                self.warn_list(node)

        value = self.get_node_unit(node.value)

        if value.node is None:
            expected_unit = self.get_annotation_unit(node.annotation)
            self.vars[node.target.id] = expected_unit  # type: ignore
            return node

        if value.node != node.value:
            new_node = ast.AnnAssign(
                target=node.target,
                annotation=node.annotation,
                value=value.node,
                simple=node.simple,
            )

            node = ast.copy_location(new_node, node)

        if value.unit is None:
            new_node = node

        else:
            expected_unit = self.get_annotation_unit(node.annotation)
            if is_annotated(value.unit):
                value.unit = value.unit.__metadata__[0]

            assert value.node is not None
            new_value = self.node_convert(expected_unit, value.unit, value.node)
            new_node = ast.AnnAssign(
                target=node.target,
                annotation=node.annotation,
                value=new_value,
                simple=node.simple,
            )

        if isinstance(node.target, ast.Attribute):
            if isinstance(node.target.value, ast.Name):
                if node.target.value.id == "self":
                    annotation = self.get_annotation_unit(node.annotation)
                    self.class_attr[node.target.attr] = annotation
        else:
            if isinstance(node.target, ast.Name):
                annotation = self.get_annotation_unit(node.annotation)
                self.vars[node.target.id] = annotation

        return ast.copy_location(new_node, node)

    def visit_For(self, node: ast.For) -> ast.For:
        """Method called by the visitor if the visited node is a for loop node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.For): input node

        """
        if isinstance(node.target, ast.Name):
            self.vars[node.target.id] = None
        self.generic_visit(node)
        return node

    def visit_scope(self, node: ast.AST) -> ast.AST:
        """Comprehensions and lambdas have their own variables, and hide
        those of the function with the same name."""
        outer = self.vars
        if not isinstance(node, ast.Lambda):
            # evaluated outside of the comprehension
            first = node.generators[0]  # type: ignore
            first.iter = self.visit(first.iter)
        self.vars = VarDict(outer)
        if isinstance(node, ast.Lambda):
            names = [arg for arg in ast.walk(node.args)]
            targets = [arg.arg for arg in names if isinstance(arg, ast.arg)]
        else:
            targets = [
                name.id
                for generator in node.generators  # type: ignore
                for name in ast.walk(generator.target)
                if isinstance(name, ast.Name)
            ]
        for name in targets:
            self.vars[name] = None
        self.generic_visit(node)
        self.vars = outer
        return node

    visit_ListComp = visit_scope
    visit_SetComp = visit_scope
    visit_DictComp = visit_scope
    visit_GeneratorExp = visit_scope
    visit_Lambda = visit_scope

    def visit_Assign(self, node: ast.Assign) -> ast.Assign:
        """Method called by the visitor if the visited node is an
        Assignement node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.Assign): input node

        """
        value = self.get_node_unit(node.value)

        if value.unit is None:
            if isinstance(node.value, ast.Dict):
                # A dictionary replaces the previous scalar and its unit.
                for target in node.targets:
                    if isinstance(target, ast.Name):
                        self.vars.pop(target.id, None)
            node.value = cast(ast.expr, value.node)
            return node
        if value.node != node.value:
            new_node = ast.Assign(
                targets=node.targets,
                value=value.node,  # type: ignore
            )
            node = ast.copy_location(new_node, node)

        new_node = ast.Assign(
            targets=node.targets,
            value=value.node,  # type: ignore
            type_comment=f"unit: {value.unit}",
        )

        for target in node.targets:
            if isinstance(target, ast.Tuple):
                received = (
                    [
                        arg.__metadata__[0] if is_annotated(arg) else arg
                        for arg in value.unit.__args__  # ty: ignore[not-iterable]
                    ]
                    if hasattr(value.unit, "__args__")
                    else value.unit
                )
                for i, elem in enumerate(target.elts):
                    if isinstance(elem, ast.Name):
                        if isinstance(received[i], typing.ForwardRef):
                            self.vars[elem.id] = received[i].__forward_arg__  # type: ignore
                        else:
                            self.vars[elem.id] = received[i]

            elif isinstance(target, ast.Name):
                if target.id in self.vars:
                    expected = self.vars[target.id]
                    assert value.node is not None
                    new_value = self.node_convert(
                        expected, value.unit, value.node
                    )
                    new_node = ast.Assign(
                        targets=node.targets,
                        value=new_value,
                    )
                else:
                    self.vars[target.id] = value.unit
            elif isinstance(target, ast.Attribute):
                if isinstance(target.value, ast.Name):
                    if target.attr in self.declared_attr and is_self(target):
                        assert value.node is not None
                        new_node = ast.Assign(
                            targets=node.targets,
                            value=self.node_convert(
                                self.declared_attr[target.attr],
                                value.unit,
                                value.node,
                            ),
                        )
                    elif is_self(target):
                        self.class_attr[target.attr] = value.unit

        return ast.copy_location(new_node, node)

    def visit_AugAssign(self, node: ast.AugAssign) -> ast.AugAssign:
        """Method called by the visitor if the visited node is an augmented
        assignment, e.g. a += b.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.AugAssign): input node

        """
        target = self.get_node_unit(node.target).unit
        value = self.get_node_unit(node.value)
        if is_annotated(value.unit):
            value.unit = value.unit.__metadata__[0]

        assert value.node is not None
        new_value: ast.expr = value.node
        if isinstance(node.op, (ast.Add, ast.Sub)):
            absolute = isinstance(target, str) and self.is_absolute(target)
            if (
                isinstance(target, str)
                and isinstance(value.unit, str)
                and (
                    self.is_logarithmic(target)
                    or self.is_logarithmic(value.unit)
                )
            ):
                unit, expected = self.levels(node.op, target, value.unit)
                if unit == target:
                    target = expected
                else:
                    if not self.ignore_warnings:
                        _log.warning(
                            self.fun_header(node)
                            + f"Values in {target} and {value.unit} cannot be "
                            + "added or subtracted in place"
                        )
                    target = None
            elif target and absolute and not self.is_absolute(value.unit):
                # the value is a difference of temperatures
                target = f"delta_{pint.Unit(target)}"
            elif absolute and not self.ignore_warnings:
                _log.warning(
                    self.fun_header(node)
                    + f"Values in {target} and {value.unit} cannot be added "
                    + "or subtracted in place"
                )
            new_value = self.node_convert(target, value.unit, value.node)
        elif isinstance(node.op, (ast.Mult, ast.Div)):
            if (
                isinstance(target, str)
                and isinstance(value.unit, str)
                and not pint.Unit(value.unit).dimensionless
                and not self.ignore_warnings
            ):
                _log.warning(
                    self.fun_header(node)
                    + f"Multiplying or dividing by {value.unit} in place "
                    + f"changes the unit of a variable in {target}."
                )

        new_node = ast.AugAssign(
            target=node.target, op=node.op, value=new_value
        )
        return ast.copy_location(new_node, node)

    def visit_Return(self, node: ast.Return) -> ast.Return:
        """Method called by the visitor if the visited node is a
        Return node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.Return): input node

        """

        received = self.get_node_unit(node.value)

        if received.node != node.value:
            new_node = ast.Return(value=received.node)
            node = ast.copy_location(new_node, node)

        definition, fun = self.functions[-1]
        expected: Any = None
        if fun is not None:
            expected = (self.signature(fun) or {}).get("return", None)
            if is_annotated(expected):
                expected = expected.__metadata__[0]
        elif definition.returns is not None:
            expected = self.get_annotation_unit(definition.returns)

        if expected is None and not self.ignore_warnings:
            _log.info(
                self.fun_header(node) + "Some return annotations are missing"
            )
        if not isinstance(expected, str):
            return node

        if is_annotated(received.unit):
            received.unit = received.unit.__metadata__[0]

        if isinstance(received.unit, list):
            if not self.ignore_warnings:
                _log.warning(
                    self.fun_header(node) + "Expected only one return value"
                )
            return node

        assert received.node is not None
        new_value = self.node_convert(expected, received.unit, received.node)
        new_node = ast.Return(value=new_value)
        return ast.copy_location(new_node, node)
