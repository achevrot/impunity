from __future__ import annotations

import ast
import inspect
import logging
import sys
import types
import typing
from math import isclose
from typing import (
    Any,
    Callable,
    ClassVar,
    Dict,
    Optional,
    Union,
    cast,
    overload,
)

import pint
from pint import UnitRegistry
from typing_extensions import Annotated, Protocol, TypedDict, TypeGuard

from .quantityNode import QuantityNode, Unit

# annotation_node = Union[ast.Subscript, ast.Name, ast.Constant]


class HasMetadata(Protocol):
    __metadata__: tuple[str, ...]


def is_annotated(hint: Any) -> TypeGuard[HasMetadata]:
    """Determines whether the annotation is of type Annotated"""
    return isinstance(hint, type(Annotated[int, "spam"]))


_log = logging.getLogger(__name__)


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
        ureg : pint.UnitRegistry
            Unit Registry from Pint to manage UoMs.
    """

    # tuple[module_name, function_name]
    impunity_func: ClassVar[dict[tuple[str, str], Callable[..., Any]]] = {}
    impunity_funcdef: ClassVar[dict[str, ast.FunctionDef]] = {}
    ureg: ClassVar[UnitRegistry] = UnitRegistry()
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
        self.nested_flag = False
        self.fun = fun
        self.filename = inspect.getsourcefile(fun)
        self.fun_globals = sys.modules[self.fun.__module__].__dict__
        x: Dict[str, str] = {}
        self.vars = VarDict(x)
        Visitor.current_module = fun.__module__
        self.module_loading()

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
    def add_func(cls, fun: Callable[..., Any] | ast.FunctionDef) -> None:
        """Add function to the impunity function dictionnary"""
        if isinstance(fun, ast.FunctionDef):
            cls.impunity_funcdef[fun.name] = fun
        else:
            cls.impunity_func[fun.__module__, fun.__name__] = fun  # ty: ignore[missing-attribute]

    @overload
    def get_func(self, name: str, module: None) -> None | ast.FunctionDef: ...

    @overload
    def get_func(self, name: str, module: str) -> None | Callable[..., Any]: ...

    def get_func(
        self, name: str, module: None | str = None
    ) -> None | ast.FunctionDef | Callable[..., Any]:
        result: None | ast.FunctionDef | Callable[..., Any] = None

        if module is not None:
            result = self.impunity_func.get((module, name), None)
            if result is None:
                m = self.fun_globals.get(module, None)
                if m is not None:
                    result = self.impunity_func.get((m.__name__, name), None)
            return result
        result = self.impunity_funcdef.get(name, None)
        if result is None:
            # If not nested, check if in globals
            fun = self.fun_globals.get(name, None)
            if fun is not None:
                # if in globals, check if impunified
                result = self.impunity_func.get((fun.__module__, name), None)

        return result

        # result = self.impunity_func.get((module, name), None)
        # if result is None:
        #     m = self.fun_globals.get(module, None)
        #     if m is not None:
        #         result = self.impunity_func.get((m.__name__, name), None)
        # return result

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
                        ast.Constant(conv_value),
                    )

                elif isclose(10 * (e1.m - e0.m) + e0.m, e10.m):
                    new_node = ast.BinOp(
                        ast.BinOp(
                            received_node,
                            ast.Mult(),
                            ast.Constant((e1.m - e0.m)),
                        ),
                        ast.Add(),
                        ast.Constant(e0.m),
                    )
                else:
                    new_node = received_node  # log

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
        annotations = getattr(
            sys.modules[self.fun.__module__], "__annotations__", None
        )
        if annotations is not None:
            for name, anno in annotations.items():
                if is_annotated(anno):
                    self.vars[name] = anno.__metadata__[0]
                if isinstance(anno, str):
                    self.vars[name] = anno

        # Adding all annotations from imported modules
        for var_name, val in self.fun_globals.items():
            if is_annotated(val):
                self.vars[var_name] = val.__metadata__[0]
            if isinstance(val, types.ModuleType):
                annotations = getattr(val, "__annotations__", {})
                for name, anno in annotations.items():
                    if is_annotated(anno):
                        x = anno.__metadata__[0]
                        self.vars[name] = x
                    if isinstance(anno, str):
                        self.vars[name] = anno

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
        # TODO nested functions are registered as ast.FunctionDef
        if fun is None or isinstance(fun, ast.FunctionDef):
            return None

        annotations = getattr(fun, "__annotations__", None)
        if not annotations:
            return None
        return {
            k: self.evaluate_annotation(v, cast(Any, fun).__globals__)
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

    def visit_ClassDef(self, node: ast.ClassDef) -> ast.ClassDef:
        """Method called by the visitor if the visited node is
        a class defintion. Is can be the root node in impunity

        Args:
            node (ast.ClassDef): Visited Class Definition

        """
        if not self.ignore_methods:
            method_list = [
                getattr(self.fun, func)
                for func in dir(self.fun)
                if callable(getattr(self.fun, func))
                and not func.startswith("__")
            ]
            if (
                init := self.fun.__init__
            ).__class__.__name__ != "wrapper_descriptor":
                # meaning: does the class have a __init__
                # (otherwise, it's an empty slot)
                self.add_func(init)
            for function in method_list:
                self.add_func(function)

        self.class_attr: Dict[str, Unit] = {}
        node = cast(ast.ClassDef, self.generic_visit(node))
        return node

    def visit_FunctionDef(self, node: ast.FunctionDef) -> ast.FunctionDef:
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
                                    self.impunity_func.pop(
                                        (self.current_module, node.name), False
                                    )
                                    return node

        var_buffer = self.vars

        # is a function from a class
        if hasattr(self, "class_attr"):
            self.vars.update(self.class_attr)
            if not self.nested_flag:
                fun = getattr(self.fun, node.name)
                self.fun = fun
            else:
                self.add_func(node)

        else:
            self.add_func(self.fun)

        # from function signature
        for arg in node.args.args:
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
        self.nested_flag = True
        node = cast(ast.FunctionDef, self.generic_visit(node))
        self.vars = var_buffer
        return node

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
            return QuantityNode(node, self.vars[node.attr])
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
            if not self.ignore_warnings:
                _log.warning(
                    self.fun_header(node)
                    + "lists are not supported by impunity "
                    + "(but numpy arrays are)"
                )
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
                new_node = ast.BinOp(left.node, node.op, right.node)  # type: ignore
                return QuantityNode(
                    ast.copy_location(new_node, node),
                    left.unit if left.unit is not None else right.unit,
                )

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

        elif isinstance(node, ast.Attribute):
            if isinstance(node.value, ast.Name):
                if node.value.id == "self":
                    return QuantityNode(node, self.class_attr[node.attr])
            return QuantityNode(node, None)

        elif node is not None:
            # unknown unit, but there may be calls to check in there
            return QuantityNode(cast(ast.expr, self.visit(node)), None)

        else:
            return QuantityNode(node, None)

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
                    self.class_attr[node.target.attr] = value.unit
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

    def visit_ListComp(self, node: ast.ListComp) -> ast.ListComp:
        """Method called by the visitor if the visited node is a List
        Comprehension node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.ListComp): input node

        """

        # Calling the comprehension before the generic
        # visit to get indices into self.vars
        self.visit_comprehension(node.generators[0])
        self.generic_visit(node)
        return node

    def visit_comprehension(self, node: ast.comprehension) -> ast.comprehension:
        """Method called by the visitor if the visited node is a
        Comprehension node.
        Checks the units in the node and returns it eventually modified.

        Args:
            node (ast.comprehension): input node

        """

        if isinstance(node.target, ast.Name):
            self.vars[node.target.id] = None
        return node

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
                    if target.value.id == "self":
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

        for frameinfo in inspect.stack():
            if frameinfo.function == "visit_FunctionDef":
                fun = frameinfo.frame.f_locals["node"].name
                break

        return_annotation = self.get_annotations(fun, self.current_module)
        received = self.get_node_unit(node.value)

        if received.node != node.value:
            new_node = ast.Return(value=received.node)
            node = ast.copy_location(new_node, node)

        if isinstance(return_annotation, dict):
            ret = return_annotation.get("return", None)
            if ret is None:
                if not self.ignore_warnings:
                    _log.info(
                        self.fun_header(node)
                        + "Some return annotations are missing"
                    )
                new_node = node
                return ast.copy_location(new_node, node)

            if is_annotated(ret):
                # if len(ret.__args__) > 1:
                #    expected = [
                #        x.__metadata__[0] if is_annotated(x) else x
                #        for x in ret.__args__
                #    ]
                # else:
                expected = ret.__metadata__[0]

            # nested functions
            elif isinstance(ret, ast.Subscript):
                last_elt = ret.slice.elts[-1]
                if isinstance(last_elt, ast.Constant):
                    expected = last_elt.value

            elif not isinstance(expected := ret, str):
                # if string annotations, keep going, otherwise stop
                new_node = node
                return ast.copy_location(new_node, node)

        else:  # is None
            if not self.ignore_warnings:
                _log.info(
                    self.fun_header(node)
                    + "Some return annotations are missing"
                )
            new_node = node
            return ast.copy_location(new_node, node)

        if is_annotated(received.unit):
            received.unit = received.unit.__metadata__[0]

        if isinstance(expected, list):
            if isinstance(received.unit, list):
                new_node = node
            else:
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + "Expected more than one return value"
                    )
                new_node = node
        else:
            if isinstance(received.unit, list):
                if not self.ignore_warnings:
                    _log.warning(
                        self.fun_header(node)
                        + "Expected more than one return value"
                    )
                new_node = node
            else:
                assert received.node is not None
                new_value = self.node_convert(
                    expected, received.unit, received.node
                )
                new_node = ast.Return(value=new_value)

        return ast.copy_location(new_node, node)
