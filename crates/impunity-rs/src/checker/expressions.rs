//! Units of expressions.

use std::rc::Rc;

use rustpython_parser::ast::{self, CmpOp, Constant, Expr, Operator, UnaryOp};

use super::decorator::target_names;
use super::types::{Ty, merge};
use super::{Checker, Place};
use crate::units::{Rational, UnitDef};

/// Methods and attributes of arrays and data frames which keep the unit.
const SAME_UNIT: [&str; 47] = [
    "T",
    "abs",
    "array",
    "astype",
    "at",
    "bfill",
    "clip",
    "copy",
    "cummax",
    "cummin",
    "cumsum",
    "drop_duplicates",
    "dropna",
    "ffill",
    "fillna",
    "flat",
    "flatten",
    "head",
    "iat",
    "iloc",
    "interpolate",
    "item",
    "loc",
    "max",
    "mean",
    "median",
    "min",
    "mode",
    "nlargest",
    "nsmallest",
    "quantile",
    "ravel",
    "real",
    "repeat",
    "reset_index",
    "reshape",
    "round",
    "shift",
    "sort_values",
    "squeeze",
    "sum",
    "tail",
    "to_list",
    "to_numpy",
    "tolist",
    "unique",
    "values",
];
/// Differences: 20°C - 10°C is not 10°C.
const DIFFERENCE: [&str; 3] = ["diff", "ptp", "std"];
const NOT_A_QUANTITY: [&str; 16] = [
    "all", "any", "argmax", "argmin", "argsort", "dtype", "empty", "flags", "index", "isna",
    "isnull", "name", "ndim", "notna", "notnull", "shape",
];

const BUILTINS: [&str; 69] = [
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "breakpoint",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "compile",
    "complex",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "eval",
    "exec",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "globals",
    "hasattr",
    "hash",
    "help",
    "hex",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "locals",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
    "__import__",
];

impl Checker {
    pub(super) fn builtin(&self, name: &str) -> Option<Ty> {
        BUILTINS
            .contains(&name)
            .then(|| Ty::External(format!("builtins.{name}").into()))
    }

    pub(super) fn optional(&mut self, node: Option<&Expr>) -> Option<Ty> {
        node.map(|node| self.expr(node))
    }

    pub(super) fn expr(&mut self, node: &Expr) -> Ty {
        match node {
            Expr::Name(name) => {
                let name = name.id.as_str();
                let ty = match self.ctx.env.get(name) {
                    Some(var) => var.ty.clone(),
                    None => match self.builtin(name) {
                        Some(ty) => ty,
                        None => Ty::unknown(format!("`{name}` is not defined here")),
                    },
                };
                self.resolve_mixed(ty, name, node)
            }
            Expr::Constant(constant) => match &constant.value {
                Constant::Int(_) | Constant::Float(_) | Constant::Complex { .. } => Ty::Number,
                _ => Ty::Other,
            },
            Expr::Attribute(attribute) => {
                let base = self.expr(&attribute.value);
                let name = attribute.attr.as_str();
                let ty = self.attribute(&base, name);
                self.resolve_mixed(ty, name, node)
            }
            Expr::Call(call) => self.call(node, call),
            Expr::BinOp(binop) => {
                let left = self.expr(&binop.left);
                let right = self.expr(&binop.right);
                self.binop(binop.op, left, right, &binop.left, &binop.right, node)
            }
            Expr::UnaryOp(unary) => {
                let ty = self.expr(&unary.operand);
                match unary.op {
                    UnaryOp::Not => Ty::Other,
                    _ => ty,
                }
            }
            Expr::BoolOp(boolop) => {
                let types: Vec<Ty> = boolop.values.iter().map(|value| self.expr(value)).collect();
                // the result is one of the values: x or default
                let mut result = Ty::Other;
                for (ty, value) in types.into_iter().zip(&boolop.values) {
                    result = self.join(result, ty, value);
                }
                result
            }
            Expr::Compare(compare) => {
                let mut left = self.expr(&compare.left);
                for (op, comparator) in compare.ops.iter().zip(&compare.comparators) {
                    let right = self.expr(comparator);
                    match op {
                        CmpOp::Is | CmpOp::IsNot => {}
                        CmpOp::In | CmpOp::NotIn => self.compare(&left, &right.scalar(), node),
                        _ => self.compare(&left, &right, node),
                    }
                    left = right;
                }
                Ty::Other
            }
            Expr::IfExp(ifexp) => {
                self.expr(&ifexp.test);
                let body = self.expr(&ifexp.body);
                let orelse = self.expr(&ifexp.orelse);
                self.join(body, orelse, node)
            }
            Expr::NamedExpr(named) => {
                let ty = self.expr(&named.value);
                self.assign(&named.target, &ty, &named.value);
                ty
            }

            Expr::Tuple(tuple) => match self.elements(&tuple.elts) {
                (types, false) => Ty::Tuple(types),
                (types, true) => sequence(types),
            },
            Expr::List(list) => {
                let (types, starred) = self.elements(&list.elts);
                let common = types.iter().cloned().reduce(merge);
                match common {
                    // values with different units at known positions
                    Some(Ty::Mixed(..) | Ty::Unknown(_)) if !starred => Ty::Tuple(types),
                    _ => sequence(types),
                }
            }
            Expr::Set(set) => sequence(self.elements(&set.elts).0),
            Expr::Dict(dict) => {
                let mut types = Vec::new();
                for (key, value) in dict.keys.iter().zip(&dict.values) {
                    self.optional(key.as_ref());
                    let ty = self.expr(value);
                    types.push(match (key, ty) {
                        (None, Ty::Map(value)) => *value, // **other
                        (None, _) => Ty::unknown("unpacked dictionary"),
                        (Some(_), ty) => ty,
                    });
                }
                let value = match types.into_iter().reduce(merge) {
                    Some(Ty::Mixed(a, b)) => {
                        Ty::unknown(format!("dictionary with values in {a} and {b}"))
                    }
                    Some(ty) => ty,
                    None => Ty::Number,
                };
                Ty::Map(Box::new(value))
            }

            Expr::ListComp(comp) => self.comprehension(&comp.generators, &comp.elt),
            Expr::SetComp(comp) => self.comprehension(&comp.generators, &comp.elt),
            Expr::GeneratorExp(comp) => self.comprehension(&comp.generators, &comp.elt),
            Expr::DictComp(comp) => {
                let env = self.ctx.env.clone();
                let decorator = self.ctx.decorator.clone();
                self.generators(&comp.generators);
                self.expr(&comp.key);
                let value = self.expr(&comp.value);
                self.restore_names(decorator);
                self.ctx.env = env;
                Ty::Map(Box::new(value))
            }
            Expr::Lambda(lambda) => {
                let env = self.ctx.env.clone();
                let decorator = self.ctx.decorator.clone();
                for param in self.parameters(&lambda.args) {
                    self.hide_names(std::slice::from_ref(&param.name));
                    self.ctx.env.set(&param.name, param.ty, false);
                }
                self.expr(&lambda.body);
                self.restore_names(decorator);
                self.ctx.env = env;
                Ty::unknown("lambda")
            }

            Expr::Subscript(subscript) => {
                let container = self.expr(&subscript.value);
                self.expr(&subscript.slice);
                index(&container, &subscript.slice)
            }
            Expr::Slice(slice) => {
                self.optional(slice.lower.as_deref());
                self.optional(slice.upper.as_deref());
                self.optional(slice.step.as_deref());
                Ty::Other
            }
            Expr::Starred(starred) => self.expr(&starred.value),
            // functions have the type of their result, even if they are async
            Expr::Await(node) => self.expr(&node.value),
            Expr::Yield(expr) => {
                let ty = match expr.value.as_deref() {
                    Some(value) => {
                        let ty = self.expr(value);
                        if let Some(expected) = self.ctx.expected_return.clone() {
                            self.check(&expected.element(), &ty, value, "yielded value: ");
                        }
                        ty
                    }
                    None => Ty::Other,
                };
                self.ctx.yields.push(ty);
                Ty::unknown("value sent to a generator")
            }
            Expr::YieldFrom(expr) => {
                let ty = self.expr(&expr.value).element();
                if let Some(expected) = self.ctx.expected_return.clone() {
                    self.check(&expected.element(), &ty, &expr.value, "yielded value: ");
                }
                self.ctx.yields.push(ty);
                Ty::unknown("result of a generator")
            }
            Expr::JoinedStr(text) => {
                for value in &text.values {
                    self.expr(value);
                }
                Ty::Other
            }
            Expr::FormattedValue(value) => {
                self.expr(&value.value);
                self.optional(value.format_spec.as_deref());
                Ty::Other
            }
        }
    }

    fn resolve_mixed(&mut self, ty: Ty, name: &str, node: &Expr) -> Ty {
        match ty {
            Ty::Mixed(a, b) => {
                self.error(
                    node,
                    format!("branch merge {a} vs {b}: the unit of `{name}` is ambiguous"),
                );
                // do not repeat the error for each use of the result
                Ty::Number
            }
            ty => ty,
        }
    }

    /// Types of the elements, and whether their number is unknown.
    fn elements(&mut self, nodes: &[Expr]) -> (Vec<Ty>, bool) {
        let mut types = Vec::new();
        let mut starred = false;
        for node in nodes {
            let ty = self.expr(node);
            match (node, ty) {
                (Expr::Starred(_), Ty::Tuple(items)) => types.extend(items),
                (Expr::Starred(_), ty) => {
                    starred = true;
                    types.push(ty.element());
                }
                (_, ty) => types.push(ty),
            }
        }
        (types, starred)
    }

    fn generators(&mut self, generators: &[ast::Comprehension]) {
        for (i, generator) in generators.iter().enumerate() {
            let element = self.expr(&generator.iter).element();
            if i == 0 {
                // the first iterable is evaluated outside
                let mut names = Vec::new();
                for generator in generators {
                    target_names(&generator.target, &mut names);
                }
                self.hide_names(&names);
            }
            // the targets are new variables
            self.forget(&generator.target);
            self.assign(&generator.target, &element, &generator.iter);
            for condition in &generator.ifs {
                self.expr(condition);
            }
        }
    }

    fn forget(&mut self, target: &Expr) {
        match target {
            Expr::Name(name) => {
                self.ctx.env.locals.remove(name.id.as_str());
            }
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| self.forget(elt)),
            Expr::List(list) => list.elts.iter().for_each(|elt| self.forget(elt)),
            Expr::Starred(starred) => self.forget(&starred.value),
            _ => {}
        }
    }

    fn comprehension(&mut self, generators: &[ast::Comprehension], element: &Expr) -> Ty {
        let env = self.ctx.env.clone();
        let decorator = self.ctx.decorator.clone();
        self.generators(generators);
        let ty = self.expr(element);
        self.restore_names(decorator);
        self.ctx.env = env;
        Ty::Seq(Box::new(ty))
    }

    pub(super) fn attribute(&mut self, base: &Ty, name: &str) -> Ty {
        match base {
            Ty::Module(id) => match self.modules[*id].globals.get(name) {
                Some(var) => var.ty.clone(),
                None => self.submodule(*id, name).unwrap_or_else(|| {
                    Ty::unknown(format!("`{name}` is not defined in its module"))
                }),
            },
            Ty::External(module) => match name {
                "pi" | "e" | "tau" | "inf" | "nan" | "euler_gamma" | "newaxis"
                    if matches!(module.as_ref(), "numpy" | "math") =>
                {
                    Ty::Number
                }
                _ => Ty::External(format!("{module}.{name}").into()),
            },
            Ty::Instance(id) | Ty::Class(id) => match self.class_attribute(*id, name) {
                Some(var) => match var.ty {
                    Ty::Function(function) => self.bind(base, function),
                    ty => ty,
                },
                None => Ty::unknown(format!(
                    "`{name}` is not a known attribute of `{}`",
                    self.classes[*id].name
                )),
            },
            Ty::Quantity(unit) => {
                if SAME_UNIT.contains(&name) {
                    base.clone()
                } else if DIFFERENCE.contains(&name) {
                    Ty::Quantity(difference(unit))
                } else if NOT_A_QUANTITY.contains(&name) {
                    Ty::Other
                } else if matches!(name, "size" | "count" | "nunique") {
                    self.dimensionless()
                } else {
                    Ty::unknown(format!("`.{name}` of a quantity"))
                }
            }
            Ty::Number if SAME_UNIT.contains(&name) => Ty::Number,
            Ty::Unknown(_) => Ty::unknown(format!("`.{name}` of an unknown object")),
            _ => Ty::unknown(format!("`.{name}`")),
        }
    }

    fn bind(&mut self, base: &Ty, function: usize) -> Ty {
        use super::types::FunctionKind::{ClassMethod, Method, Plain, Property};
        match (self.functions[function].kind, base) {
            (Property, Ty::Instance(_)) => self.return_type(function),
            (Method, Ty::Instance(_)) | (ClassMethod, _) => Ty::Method(function),
            (Plain | Method | Property, _) => Ty::Function(function),
        }
    }

    // --- operators

    pub(super) fn compare(&mut self, left: &Ty, right: &Ty, node: &Expr) {
        match (left.scalar(), right.scalar()) {
            (Ty::Quantity(left), Ty::Quantity(right)) => {
                self.compare_units(&left, &right, node, None, "comparison: ");
            }
            (Ty::Quantity(unit), Ty::Unknown(reason))
            | (Ty::Unknown(reason), Ty::Quantity(unit)) => {
                self.unchecked(
                    node,
                    format!(
                        "comparison: unit unknown, assumed in {} ({reason})",
                        unit.symbol
                    ),
                );
            }
            _ => {}
        }
    }

    pub(super) fn binop(
        &mut self,
        op: Operator,
        left: Ty,
        right: Ty,
        left_node: &Expr,
        right_node: &Expr,
        node: &Expr,
    ) -> Ty {
        // lists are not arrays: [0] * n, a + b
        let is_list = |ty: &Ty| matches!(ty, Ty::Seq(_) | Ty::Tuple(_));
        if (is_list(&left) || is_list(&right))
            && !matches!(left, Ty::Quantity(_))
            && !matches!(right, Ty::Quantity(_))
        {
            return match op {
                Operator::Add if is_list(&left) && is_list(&right) => {
                    Ty::Seq(Box::new(self.join(left.element(), right.element(), node)))
                }
                Operator::Mult if is_list(&left) => Ty::Seq(Box::new(left.element())),
                Operator::Mult => Ty::Seq(Box::new(right.element())),
                Operator::BitOr | Operator::BitAnd | Operator::Sub => left,
                _ => Ty::unknown("operation on a list"),
            };
        }
        let (left, right) = (left.scalar(), right.scalar());

        match op {
            Operator::Add | Operator::Sub | Operator::Mod => self.add(op, left, right, node),
            // 9.8 * sin(x): the constant may have any unit
            Operator::Mult | Operator::MatMult | Operator::Div
                if matches!((&left, &right), (Ty::Number, Ty::Quantity(unit)) | (Ty::Quantity(unit), Ty::Number)
                    if unit.is_dimensionless() && unit.scale == 1.0) =>
            {
                Ty::Number
            }
            Operator::Mult | Operator::MatMult => match (left, right) {
                (Ty::Quantity(a), Ty::Quantity(b)) => self.unit_result(a.mul(&b), node),
                // a mask, or a factor without unit
                (Ty::Quantity(a), Ty::Number | Ty::Other)
                | (Ty::Number | Ty::Other, Ty::Quantity(a)) => Ty::Quantity(a),
                (Ty::Unknown(reason), _) | (_, Ty::Unknown(reason)) => Ty::Unknown(reason),
                (Ty::Number, _) | (_, Ty::Number) => Ty::Number,
                _ => Ty::Other,
            },
            Operator::Div | Operator::FloorDiv => match (left, right) {
                (Ty::Quantity(a), Ty::Quantity(b)) => self.unit_result(a.div(&b), node),
                (Ty::Quantity(a), Ty::Number | Ty::Other) => Ty::Quantity(a),
                (Ty::Number | Ty::Other, Ty::Quantity(b)) => {
                    let one = self.registry.parse_unit("dimensionless");
                    self.unit_result(one.and_then(|one| one.div(&b)), node)
                }
                (Ty::Unknown(reason), _) | (_, Ty::Unknown(reason)) => Ty::Unknown(reason),
                (Ty::Number, _) | (_, Ty::Number) => Ty::Number,
                // path / name
                _ => Ty::Other,
            },
            Operator::Pow => self.power(left, right, constant(right_node), right_node, node),
            Operator::BitAnd
            | Operator::BitOr
            | Operator::BitXor
            | Operator::LShift
            | Operator::RShift => {
                for (ty, operand) in [(&left, left_node), (&right, right_node)] {
                    if let Ty::Quantity(unit) = ty
                        && !unit.is_dimensionless()
                    {
                        let symbol = &unit.symbol;
                        self.error(operand, format!("bitwise operation on a value in {symbol}"));
                    }
                }
                Ty::Other
            }
        }
    }

    /// Operations between values with the same unit.
    pub(super) fn add(&mut self, op: Operator, left: Ty, right: Ty, node: &Expr) -> Ty {
        match (left, right) {
            (Ty::Quantity(a), Ty::Quantity(b)) => {
                let absolute = |unit: &UnitDef| unit.offset != 0.0;
                if absolute(&a) && a.compatible_with(&b) {
                    let delta = difference(&a);
                    if absolute(&b) && super::same_unit(&a, &b) {
                        if op == Operator::Add {
                            let symbol = &a.symbol;
                            self.error(
                                node,
                                format!("two temperatures in {symbol} cannot be added"),
                            );
                        }
                        return Ty::Quantity(delta);
                    }
                    if super::same_unit(&delta, &b) {
                        return Ty::Quantity(a); // 20°C + 5 K
                    }
                    if absolute(&b) && op == Operator::Sub {
                        // 20°C - 50°F
                        self.compare_units(&a, &b, node, Some(Place::Operand), "");
                        return Ty::Quantity(delta);
                    }
                }
                let is_delta = a.symbol.starts_with("delta_");
                if absolute(&b) && is_delta && op == Operator::Add && a.compatible_with(&b) {
                    if !super::same_unit(&a, &difference(&b)) {
                        self.compare_units(&a, &b, node, Some(Place::Operand), "");
                    }
                    return Ty::Quantity(b); // 5 delta_degC + 20°C
                }
                // the modulo is not converted
                let place = (op != Operator::Mod).then_some(Place::Operand);
                self.compare_units(&a, &b, node, place, "");
                Ty::Quantity(a)
            }
            (Ty::Quantity(unit), Ty::Number | Ty::Other)
            | (Ty::Number | Ty::Other, Ty::Quantity(unit)) => Ty::Quantity(unit),
            (Ty::Quantity(unit), Ty::Unknown(reason))
            | (Ty::Unknown(reason), Ty::Quantity(unit)) => {
                self.unchecked(
                    node,
                    format!(
                        "operand: unit unknown, assumed in {} ({reason})",
                        unit.symbol
                    ),
                );
                Ty::Quantity(unit)
            }
            (Ty::Unknown(reason), _) | (_, Ty::Unknown(reason)) => Ty::Unknown(reason),
            (Ty::Number, Ty::Number) => Ty::Number,
            _ => Ty::Other,
        }
    }

    pub(super) fn power(
        &mut self,
        base: Ty,
        exponent: Ty,
        value: Option<Rational>,
        exponent_node: &Expr,
        node: &Expr,
    ) -> Ty {
        if let Ty::Quantity(unit) = &exponent
            && !unit.is_dimensionless()
        {
            let symbol = &unit.symbol;
            self.error(
                exponent_node,
                format!("exponent must be dimensionless, got {symbol}"),
            );
            return Ty::unknown("invalid exponent");
        }
        match base {
            Ty::Quantity(unit) => match value {
                Some(value) if value.in_range() => self.unit_result(unit.pow(value), node),
                // any power of a number without unit is a number
                _ if unit.is_dimensionless() && unit.scale == 1.0 => Ty::Quantity(unit),
                _ => Ty::unknown("the exponent is not a simple constant"),
            },
            Ty::Number | Ty::Other => match exponent {
                Ty::Quantity(_) => self.dimensionless(),
                Ty::Unknown(reason) => Ty::Unknown(reason),
                _ => Ty::Number,
            },
            Ty::Unknown(reason) => Ty::Unknown(reason),
            _ => Ty::unknown("power of an object"),
        }
    }

    pub(super) fn unit_result(
        &mut self,
        unit: Result<UnitDef, crate::units::UnitError>,
        node: &Expr,
    ) -> Ty {
        match unit {
            Ok(unit) => Ty::Quantity(Rc::new(unit)),
            Err(err) => {
                self.error(node, err.to_string());
                Ty::unknown(err.to_string())
            }
        }
    }
}

/// Unit of a difference: the offset of temperatures disappears.
pub(super) fn difference(unit: &Rc<UnitDef>) -> Rc<UnitDef> {
    if unit.offset == 0.0 {
        return unit.clone();
    }
    let mut unit = (**unit).clone();
    unit.offset = 0.0;
    unit.symbol = match unit.symbol.as_str() {
        "degC" | "°C" | "celsius" | "degree_Celsius" => "delta_degC".to_string(),
        _ => "delta_degF".to_string(),
    };
    Rc::new(unit)
}

fn sequence(types: Vec<Ty>) -> Ty {
    // the numbers of an empty list may have any unit
    Ty::Seq(Box::new(
        types.into_iter().reduce(merge).unwrap_or(Ty::Number),
    ))
}

fn index(container: &Ty, slice: &Expr) -> Ty {
    match container {
        Ty::Tuple(items) => match slice {
            Expr::Slice(_) => Ty::Seq(Box::new(container.element())),
            _ => {
                let position = constant(slice).filter(|value| value.den == 1);
                let item = position.and_then(|value| {
                    let value = value.num as isize;
                    let length = items.len() as isize;
                    let value = if value < 0 { value + length } else { value };
                    usize::try_from(value).ok().and_then(|i| items.get(i))
                });
                match item {
                    Some(item) => item.clone(),
                    None => container.element(),
                }
            }
        },
        Ty::Seq(item) => match slice {
            Expr::Slice(_) => container.clone(),
            _ => (**item).clone(),
        },
        Ty::Map(value) => (**value).clone(),
        Ty::Quantity(_) | Ty::Number | Ty::Other => container.clone(),
        Ty::Unknown(_) => Ty::unknown("element of an unknown object"),
        _ => Ty::unknown("element of an object"),
    }
}

/// Value of a constant expression, e.g. an exponent.
pub(super) fn constant(node: &Expr) -> Option<Rational> {
    match node {
        Expr::Constant(constant) => match &constant.value {
            Constant::Int(value) => Rational::from_f64(value.to_string().parse().ok()?),
            Constant::Float(value) => Rational::from_f64(*value),
            _ => None,
        },
        Expr::UnaryOp(unary) => {
            let value = constant(&unary.operand)?;
            match unary.op {
                UnaryOp::USub => Some(-value),
                UnaryOp::UAdd => Some(value),
                _ => None,
            }
        }
        Expr::BinOp(binop) => {
            let (left, right) = (constant(&binop.left)?, constant(&binop.right)?);
            let value = match binop.op {
                Operator::Add => left + right,
                Operator::Sub => left - right,
                Operator::Mult => left * right,
                Operator::Div => left * Rational::new(right.den, right.num).ok()?,
                _ => return None,
            };
            value.in_range().then_some(value)
        }
        _ => None,
    }
}
