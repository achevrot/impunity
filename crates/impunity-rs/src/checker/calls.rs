//! Calls to functions of the user, and to known functions of libraries.

use rustpython_parser::ast::{self, Expr, Operator};

use super::Checker;
use super::decorator::Known;
use super::expressions::{constant, difference};
use super::statements::string;
use super::types::{ParamKind, Ty};
use crate::units::Rational;

struct Argument<'a> {
    ty: Ty,
    node: &'a Expr,
    /// What the decorator knows about the value, if it may convert it.
    known: Option<Known>,
}

struct Arguments<'a> {
    positional: Vec<Argument<'a>>,
    /// An argument such as `*args`: the next ones are unknown.
    starred: bool,
    keywords: Vec<(&'a str, Argument<'a>)>,
}

impl<'a> Arguments<'a> {
    fn get(&self, position: usize, name: &str) -> Option<&Argument<'a>> {
        self.positional.get(position).or_else(|| {
            let keyword = self.keywords.iter().find(|(keyword, _)| *keyword == name);
            keyword.map(|(_, argument)| argument)
        })
    }

    fn ty(&self, position: usize) -> Ty {
        match self.positional.get(position) {
            Some(argument) => argument.ty.clone(),
            None => Ty::unknown("missing argument"),
        }
    }
}

impl Checker {
    pub(super) fn call(&mut self, node: &Expr, call: &ast::ExprCall) -> Ty {
        let function = if let Expr::Attribute(attribute) = call.func.as_ref() {
            let base = self.expr(&attribute.value);
            if let Some(ty) = self.data_method(&base, attribute, call, node) {
                return ty;
            }
            self.attribute(&base, attribute.attr.as_str())
        } else {
            self.expr(&call.func)
        };
        let registered = self.registered(&call.func).is_some();
        let args = self.arguments(call, registered);
        match function {
            Ty::Function(id) => self.call_function(id, 0, &args),
            Ty::Method(id) => self.call_function(id, 1, &args),
            Ty::Class(id) => self.call_class(id, &args),
            Ty::External(name) => self.call_library(&name, &args, node),
            _ => Ty::unknown(format!("call to `{}`", describe(&call.func))),
        }
    }

    fn arguments<'a>(&mut self, call: &'a ast::ExprCall, registered: bool) -> Arguments<'a> {
        let mut args = Arguments {
            positional: Vec::new(),
            starred: false,
            keywords: Vec::new(),
        };
        for node in &call.args {
            let starred = args.starred || matches!(node, Expr::Starred(_));
            let known = match registered && !starred {
                true => self.decorated_value(node),
                false => None,
            };
            let ty = self.expr(node);
            match (node, ty) {
                (Expr::Starred(_), Ty::Tuple(items)) if !args.starred => {
                    let items = items.into_iter().map(|ty| Argument {
                        ty,
                        node,
                        known: None,
                    });
                    args.positional.extend(items);
                }
                (Expr::Starred(_), _) => args.starred = true,
                (_, ty) if !args.starred => args.positional.push(Argument { ty, node, known }),
                _ => {}
            }
        }
        for keyword in &call.keywords {
            let node = &keyword.value;
            let known = match registered && keyword.arg.is_some() {
                true => self.decorated_value(node),
                false => None,
            };
            let ty = self.expr(node);
            if let Some(name) = &keyword.arg {
                args.keywords
                    .push((name.as_str(), Argument { ty, node, known }));
            }
        }
        args
    }

    /// Check the arguments of a function. `bound` is the number of parameters
    /// which are not in the call, such as self.
    fn call_function(&mut self, id: usize, bound: usize, args: &Arguments) -> Ty {
        let function = &self.functions[id];
        let name = function.name.clone();
        let params = function.params.get(bound..).unwrap_or_default().to_vec();
        self.check_arguments(&name, &params, args);
        self.return_type(id)
    }

    fn check_arguments(&mut self, name: &str, params: &[super::Param], args: &Arguments) {
        let positional = params.iter().filter(|param| {
            matches!(
                param.kind,
                ParamKind::PositionalOnly | ParamKind::Regular | ParamKind::VarPositional
            )
        });
        let positional: Vec<_> = positional.collect();
        for (i, arg) in args.positional.iter().enumerate() {
            let param = match positional.get(i) {
                Some(param) => param,
                None => match positional.last() {
                    Some(param) if param.kind == ParamKind::VarPositional => param,
                    _ => break, // too many arguments: not about units
                },
            };
            let context = format!("argument `{}` of `{name}`: ", param.name);
            if param.converted && param.kind != ParamKind::VarPositional {
                self.expect_converted(arg.known.as_ref(), &param.ty, arg.node);
            }
            self.check(&param.ty, &arg.ty, arg.node, &context);
        }
        for (keyword, arg) in &args.keywords {
            let param = params
                .iter()
                .find(|param| {
                    param.name == *keyword
                        && matches!(param.kind, ParamKind::Regular | ParamKind::KeywordOnly)
                })
                .or_else(|| {
                    let mut params = params.iter();
                    params.find(|param| param.kind == ParamKind::VarKeyword)
                });
            if let Some(param) = param {
                let context = format!("argument `{keyword}` of `{name}`: ");
                if param.converted && param.kind != ParamKind::VarKeyword {
                    self.expect_converted(arg.known.as_ref(), &param.ty, arg.node);
                }
                self.check(&param.ty, &arg.ty, arg.node, &context);
            }
        }
    }

    fn call_class(&mut self, id: usize, args: &Arguments) -> Ty {
        let name = self.classes[id].name.clone();
        if let Some(var) = self.class_attribute(id, "__init__") {
            if let Ty::Function(init) = var.ty {
                self.call_function(init, 1, args);
            }
        } else {
            // dataclass, NamedTuple, TypedDict...
            let is_record = self.classes[id].is_dataclass
                || self.classes[id]
                    .bases
                    .iter()
                    .any(|base| matches!(base, Ty::External(_) | Ty::Class(_)));
            if is_record {
                let params: Vec<_> = self
                    .fields(id)
                    .into_iter()
                    .map(|(name, ty)| super::Param {
                        name,
                        ty,
                        kind: ParamKind::Regular,
                        converted: false,
                        annotated: true,
                    })
                    .collect();
                self.check_arguments(&name, &params, args);
            }
        }
        Ty::Instance(id)
    }

    /// Methods of lists, dictionaries and arrays.
    fn data_method(
        &mut self,
        base: &Ty,
        attribute: &ast::ExprAttribute,
        call: &ast::ExprCall,
        node: &Expr,
    ) -> Option<Ty> {
        let name = attribute.attr.as_str();
        match base {
            Ty::Seq(item) => {
                let args = self.arguments(call, false);
                let added = match name {
                    "append" | "add" | "appendleft" => args.ty(0),
                    "insert" => args.ty(1),
                    "extend" | "update" => args.ty(0).element(),
                    "pop" | "popleft" => return Some((**item).clone()),
                    "copy" | "union" | "intersection" | "difference" => return Some(base.clone()),
                    "index" | "count" => return Some(self.dimensionless()),
                    "sort" | "reverse" | "clear" | "remove" | "discard" => return Some(Ty::Other),
                    _ => return Some(Ty::unknown(format!("method `.{name}` of a list"))),
                };
                if args.positional.is_empty() {
                    return Some(Ty::Other);
                }
                if item.is_informative() {
                    self.check(item, &added, args.positional.last()?.node, "");
                } else if **item == Ty::Number {
                    // filled after its creation: values = []
                    if let Expr::Name(name) = attribute.value.as_ref() {
                        let ty = Ty::Seq(Box::new(added));
                        self.ctx.env.set(name.id.as_str(), ty, false);
                    }
                }
                Some(Ty::Other)
            }
            Ty::Map(value) => {
                let args = self.arguments(call, false);
                Some(match name {
                    "get" | "pop" | "setdefault" => match args.positional.get(1) {
                        Some(default) => self.join((**value).clone(), default.ty.clone(), node),
                        None => (**value).clone(),
                    },
                    "values" => Ty::Seq(value.clone()),
                    "items" => Ty::Seq(Box::new(Ty::Tuple(vec![Ty::Other, (**value).clone()]))),
                    "keys" => Ty::Seq(Box::new(Ty::Other)),
                    "copy" => base.clone(),
                    "clear" | "update" => Ty::Other,
                    _ => Ty::unknown(format!("method `.{name}` of a dictionary")),
                })
            }
            Ty::Quantity(unit) => {
                let args = self.arguments(call, false);
                Some(match name {
                    // values which replace or limit the others
                    "clip" | "fillna" => {
                        for arg in args
                            .positional
                            .iter()
                            .chain(args.keywords.iter().map(|k| &k.1))
                        {
                            self.compare(base, &arg.ty, arg.node);
                        }
                        base.clone()
                    }
                    "var" => self.unit_result(unit.pow(Rational { num: 2, den: 1 }), node),
                    "is_integer" | "sort" | "to_string" => Ty::Other,
                    _ => match self.attribute(base, name) {
                        Ty::Unknown(_) => Ty::unknown(format!("method `.{name}` of a quantity")),
                        ty => ty,
                    },
                })
            }
            Ty::Number if name == "fill" => {
                let args = self.arguments(call, false);
                if let Expr::Name(target) = attribute.value.as_ref() {
                    self.ctx.env.set(target.id.as_str(), args.ty(0), false);
                }
                Some(Ty::Other)
            }
            Ty::Other => {
                // "{}".format(x), text.split(",")
                self.arguments(call, false);
                Some(Ty::Other)
            }
            _ => None,
        }
    }

    fn call_library(&mut self, full: &str, args: &Arguments, node: &Expr) -> Ty {
        let (library, name) = full.rsplit_once('.').unwrap_or(("", full));
        let unknown = || {
            Ty::unknown(format!(
                "call to `{}`",
                full.trim_start_matches("builtins.")
            ))
        };
        let array = args.ty(0).scalar();

        if library.starts_with("impunity") {
            return match name {
                "convert" | "convert_value" => self.call_convert(args, node),
                _ => unknown(),
            };
        }
        if args.starred {
            return unknown();
        }
        if library == "builtins" {
            match name {
                "abs" | "float" | "int" | "round" | "complex" => {
                    return match array {
                        // float("3.5"), float(), float(x > 0)
                        Ty::Other => Ty::Number,
                        _ if args.positional.is_empty() => Ty::Number,
                        ty => ty,
                    };
                }
                "sum" => return args.ty(0).element(),
                "min" | "max" => {
                    let mut result = match args.positional.as_slice() {
                        [arg] => arg.ty.element(),
                        _ => self.join_all(args),
                    };
                    if let Some(default) = args.get(usize::MAX, "default") {
                        result = self.join(result, default.ty.clone(), default.node);
                    }
                    return result;
                }
                "pow" => return self.call_power(args, node),
                "divmod" => {
                    let (a, b) = (args.ty(0), args.ty(1));
                    let rest = self.add(Operator::Mod, a.scalar(), b.scalar(), node);
                    return Ty::Tuple(vec![self.divide(args, node), rest]);
                }
                "len" => return self.dimensionless(),
                "range" => return Ty::Seq(Box::new(Ty::Number)),
                "list" | "tuple" | "set" | "frozenset" | "iter" | "reversed" | "sorted" => {
                    return match args.positional.first() {
                        Some(arg) => Ty::Seq(Box::new(arg.ty.element())),
                        None => Ty::Seq(Box::new(Ty::Number)),
                    };
                }
                "next" => {
                    let item = args.ty(0).element();
                    return match args.positional.get(1) {
                        Some(default) => self.join(item, default.ty.clone(), node),
                        None => item,
                    };
                }
                "enumerate" => {
                    let item = Ty::Tuple(vec![Ty::Number, args.ty(0).element()]);
                    return Ty::Seq(Box::new(item));
                }
                "zip" => {
                    let items = args.positional.iter().map(|arg| arg.ty.element());
                    return Ty::Seq(Box::new(Ty::Tuple(items.collect())));
                }
                "filter" => return Ty::Seq(Box::new(args.ty(1).element())),
                "dict" => {
                    let values = args.keywords.iter().map(|(_, arg)| arg.ty.clone());
                    return match (args.positional.first(), values.reduce(super::merge)) {
                        (None, None) => Ty::Map(Box::new(Ty::Number)),
                        (None, Some(Ty::Mixed(..))) => unknown(),
                        (None, Some(ty)) => Ty::Map(Box::new(ty)),
                        (Some(arg), _) => match &arg.ty {
                            Ty::Map(_) => arg.ty.clone(),
                            _ => unknown(),
                        },
                    };
                }
                "super" => return self.call_super().unwrap_or_else(unknown),
                "eval" | "exec" | "getattr" | "map" | "vars" | "globals" | "locals"
                | "__import__" | "object" | "type" | "slice" | "memoryview" => return unknown(),
                _ => return Ty::Other,
            }
        }
        if !matches!(library, "numpy" | "math" | "statistics" | "numpy.linalg") {
            return unknown();
        }

        match name {
            // the result has the unit of the first argument
            "abs" | "absolute" | "fabs" | "floor" | "ceil" | "trunc" | "fix" | "rint" | "round"
            | "around" | "array" | "asarray" | "asanyarray" | "ascontiguousarray"
            | "atleast_1d" | "atleast_2d" | "ravel" | "squeeze" | "mean" | "fmean" | "median"
            | "average" | "nanmean" | "nanmedian" | "max" | "min" | "amax" | "amin" | "nanmax"
            | "nanmin" | "sum" | "fsum" | "nansum" | "cumsum" | "nancumsum" | "sort" | "unique"
            | "flip" | "fliplr" | "flipud" | "roll" | "repeat" | "tile" | "percentile"
            | "quantile" | "nanpercentile" | "nanquantile" | "concatenate" | "hstack"
            | "vstack" | "stack" | "column_stack" | "copy" | "copysign" | "nan_to_num"
            | "transpose" | "reshape" | "expand_dims" | "negative" | "positive" | "real"
            | "norm" | "unwrap" | "delete" | "take" | "compress" | "broadcast_to" | "diag" => array,
            "std" | "nanstd" | "stdev" | "pstdev" | "diff" | "ediff1d" | "ptp" => match &array {
                Ty::Quantity(unit) => Ty::Quantity(difference(unit)),
                _ => array,
            },
            "var" | "nanvar" | "variance" | "pvariance" | "square" => {
                self.raise(array, Rational { num: 2, den: 1 }, node)
            }
            "sqrt" => self.raise(array, Rational { num: 1, den: 2 }, node),
            "cbrt" => self.raise(array, Rational { num: 1, den: 3 }, node),
            "reciprocal" => self.raise(array, Rational { num: -1, den: 1 }, node),

            // the arguments have the same unit
            "maximum" | "minimum" | "fmax" | "fmin" | "hypot" | "append" | "arange" | "clip"
            | "dist" => self.join_all(args),
            "linspace" | "geomspace" => {
                let (start, stop) = (args.get(0, "start"), args.get(1, "stop"));
                match (start, stop) {
                    (Some(start), Some(stop)) => {
                        self.join(start.ty.scalar(), stop.ty.scalar(), node)
                    }
                    _ => unknown(),
                }
            }
            "add" => self.add(Operator::Add, array, args.ty(1).scalar(), node),
            "subtract" => self.add(Operator::Sub, array, args.ty(1).scalar(), node),
            "mod" | "fmod" | "remainder" => {
                self.add(Operator::Mod, array, args.ty(1).scalar(), node)
            }
            "where" => match args.positional.as_slice() {
                [_, a, b] => self.join(a.ty.scalar(), b.ty.scalar(), node),
                _ => Ty::Other,
            },
            "interp" => {
                self.compare(&array, &args.ty(1), node);
                args.ty(2).scalar()
            }
            "searchsorted" | "digitize" => {
                self.compare(&array, &args.ty(1), node);
                self.dimensionless()
            }
            "isclose" | "allclose" | "array_equal" | "equal" | "not_equal" | "less"
            | "less_equal" | "greater" | "greater_equal" => {
                self.compare(&array, &args.ty(1), node);
                Ty::Other
            }
            "full" | "full_like" => match args.get(1, "fill_value") {
                Some(value) => value.ty.scalar(),
                None => unknown(),
            },
            "zeros" | "ones" | "empty" | "zeros_like" | "ones_like" | "empty_like" | "eye"
            | "identity" => Ty::Number,

            // products
            "multiply" | "dot" | "matmul" | "outer" | "cross" | "inner" | "vdot" => {
                self.binop(Operator::Mult, array, args.ty(1).scalar(), node, node, node)
            }
            "divide" | "true_divide" | "floor_divide" => self.divide(args, node),
            "power" | "float_power" | "pow" => self.call_power(args, node),
            "gradient" => match args.positional.len() {
                1 => array,
                2 => self.divide(args, node),
                _ => unknown(),
            },
            "trapezoid" | "trapz" => match args.get(1, "x").or_else(|| args.get(2, "dx")) {
                Some(x) => {
                    let x = x.ty.scalar();
                    self.binop(Operator::Mult, array, x, node, node, node)
                }
                None => array,
            },

            // angles: degrees are often forgotten
            "sin" | "cos" | "tan" => {
                self.expect("rad", args, node);
                self.dimensionless()
            }
            "radians" | "deg2rad" => {
                self.expect("deg", args, node);
                self.unit("rad")
            }
            "degrees" | "rad2deg" => {
                self.expect("rad", args, node);
                self.unit("deg")
            }
            "asin" | "acos" | "atan" | "arcsin" | "arccos" | "arctan" => {
                self.expect("dimensionless", args, node);
                self.unit("rad")
            }
            "atan2" | "arctan2" => {
                self.join_all(args);
                self.unit("rad")
            }
            "exp" | "expm1" | "exp2" | "log" | "log10" | "log2" | "log1p" | "sinh" | "cosh"
            | "tanh" | "asinh" | "acosh" | "atanh" | "arcsinh" | "arccosh" | "arctanh" | "erf"
            | "erfc" | "gamma" | "lgamma" => {
                self.expect("dimensionless", args, node);
                self.dimensionless()
            }
            "sign" | "argmin" | "argmax" | "nanargmin" | "nanargmax" | "argsort"
            | "count_nonzero" | "size" => self.dimensionless(),
            "isnan" | "isfinite" | "isinf" | "logical_and" | "logical_or" | "logical_not"
            | "any" | "all" | "nonzero" | "flatnonzero" | "argwhere" | "isin" | "shape" => {
                Ty::Other
            }
            _ => unknown(),
        }
    }

    /// The first argument of a mathematical function.
    fn expect(&mut self, unit: &str, args: &Arguments, node: &Expr) {
        let expected = self.unit(unit);
        if let Some(arg) = args.positional.first() {
            let name = match node {
                Expr::Call(call) => describe(&call.func),
                _ => String::new(),
            };
            let context = format!("argument of `{name}`: ");
            self.check(&expected, &arg.ty.scalar(), arg.node, &context);
        }
    }

    fn join_all(&mut self, args: &Arguments) -> Ty {
        let mut result = Ty::Number;
        for arg in &args.positional {
            result = match (result, arg.ty.scalar()) {
                // the unit of the other arguments is still useful
                (Ty::Quantity(unit), Ty::Unknown(reason))
                | (Ty::Unknown(reason), Ty::Quantity(unit)) => {
                    let message = format!("unit unknown, assumed in {} ({reason})", unit.symbol);
                    self.unchecked(arg.node, message);
                    Ty::Quantity(unit)
                }
                (result, ty) => self.join(result, ty, arg.node),
            };
        }
        result
    }

    fn divide(&mut self, args: &Arguments, node: &Expr) -> Ty {
        let (left, right) = (args.ty(0).scalar(), args.ty(1).scalar());
        self.binop(Operator::Div, left, right, node, node, node)
    }

    fn raise(&mut self, base: Ty, exponent: Rational, node: &Expr) -> Ty {
        self.power(base, Ty::Number, Some(exponent), node, node)
    }

    fn call_power(&mut self, args: &Arguments, node: &Expr) -> Ty {
        let exponent = match args.positional.get(1) {
            Some(arg) => arg,
            None => return Ty::unknown("missing exponent"),
        };
        let value = constant(exponent.node);
        let (base, ty) = (args.ty(0).scalar(), exponent.ty.scalar());
        self.power(base, ty, value, exponent.node, node)
    }

    /// `convert(value, "ft", "m")`
    fn call_convert(&mut self, args: &Arguments, node: &Expr) -> Ty {
        let source = args.get(1, "source_unit").and_then(|arg| {
            let text = string(arg.node)?;
            Some(self.parse_unit(text, text_offset(arg.node)))
        });
        let target = args.get(2, "target_unit").and_then(|arg| {
            let text = string(arg.node)?;
            Some(self.parse_unit(text, text_offset(arg.node)))
        });
        if let (Some(source), Some(value)) = (&source, args.get(0, "value")) {
            self.check(source, &value.ty.scalar(), value.node, "converted value: ");
        }
        if let (Some(Ty::Quantity(source)), Some(Ty::Quantity(target))) = (&source, &target)
            && !source.compatible_with(target)
        {
            let (source, target) = (&source.symbol, &target.symbol);
            self.error(node, format!("{source} cannot be converted to {target}"));
        }
        target.unwrap_or_else(|| Ty::unknown("conversion to a unit which is not a constant"))
    }

    /// `super()` in a method: an instance of the first base.
    fn call_super(&mut self) -> Option<Ty> {
        let var = self.ctx.env.get("self").or(self.ctx.env.get("cls"))?;
        let (id, instance) = match var.ty {
            Ty::Instance(id) => (id, true),
            Ty::Class(id) => (id, false),
            _ => return None,
        };
        self.classes[id].bases.iter().find_map(|base| match base {
            Ty::Class(id) if instance => Some(Ty::Instance(*id)),
            Ty::Class(id) => Some(Ty::Class(*id)),
            _ => None,
        })
    }
}

fn text_offset(node: &Expr) -> usize {
    use rustpython_parser::ast::Ranged;
    node.start().to_usize()
}

fn describe(node: &Expr) -> String {
    match node {
        Expr::Name(name) => name.id.to_string(),
        Expr::Attribute(attribute) => match attribute.value.as_ref() {
            value @ (Expr::Name(_) | Expr::Attribute(_)) => {
                format!("{}.{}", describe(value), attribute.attr)
            }
            _ => format!(".{}", attribute.attr),
        },
        _ => "a computed function".to_string(),
    }
}
