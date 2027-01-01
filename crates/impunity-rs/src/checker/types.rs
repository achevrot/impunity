//! What the checker knows about the value of an expression.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::units::UnitDef;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// The unit cannot be inferred, for the given reason.
    Unknown(Rc<str>),
    /// A number written in the code: it takes the unit of its context.
    Number,
    /// A number, or an array of numbers, with a unit.
    Quantity(Rc<UnitDef>),
    Tuple(Vec<Ty>),
    /// Any iterable, with the type of its elements.
    Seq(Box<Ty>),
    /// Any mapping, with the type of its values.
    Map(Box<Ty>),
    /// Something without a unit: text, booleans, None...
    Other,
    /// Different units depending on the branch: an error if it is used.
    Mixed(Rc<str>, Rc<str>),
    /// A name for an annotation, e.g. `Meter = Annotated[float, "m"]`.
    Alias(Box<Ty>),
    Class(usize),
    Instance(usize),
    Function(usize),
    /// A function with its first argument (self or cls) already bound.
    Method(usize),
    Module(usize),
    /// Something defined in a library, with its full name.
    External(Rc<str>),
}

impl Ty {
    pub fn unknown(reason: impl Into<Rc<str>>) -> Self {
        Ty::Unknown(reason.into())
    }

    /// Does it tell anything about units?
    pub fn is_informative(&self) -> bool {
        match self {
            Ty::Quantity(_) | Ty::Instance(_) | Ty::Mixed(..) => true,
            Ty::Tuple(items) => items.iter().any(Ty::is_informative),
            Ty::Seq(item) | Ty::Map(item) => item.is_informative(),
            _ => false,
        }
    }

    /// Type of the elements when iterating.
    pub fn element(&self) -> Ty {
        match self {
            Ty::Seq(item) => (**item).clone(),
            Ty::Tuple(items) => items.iter().cloned().reduce(merge).unwrap_or(Ty::Number),
            Ty::Quantity(_) | Ty::Number | Ty::Unknown(_) => self.clone(),
            Ty::Map(_) | Ty::Other => Ty::Other,
            _ => Ty::unknown("iteration on an object"),
        }
    }

    /// Nested lists of numbers are seen as arrays.
    pub fn scalar(&self) -> Ty {
        match self {
            Ty::Seq(_) | Ty::Tuple(_) => self.element().scalar(),
            _ => self.clone(),
        }
    }
}

pub fn same_unit(a: &UnitDef, b: &UnitDef) -> bool {
    a.conversion_to(b).is_ok_and(|c| c.is_identity())
}

/// Type of a value that may come from two branches.
pub fn merge(a: Ty, b: Ty) -> Ty {
    match (a, b) {
        (Ty::Quantity(a), Ty::Quantity(b)) => {
            if same_unit(&a, &b) {
                Ty::Quantity(a)
            } else {
                Ty::Mixed(a.symbol.as_str().into(), b.symbol.as_str().into())
            }
        }
        (Ty::Mixed(a, b), _) | (_, Ty::Mixed(a, b)) => Ty::Mixed(a, b),
        (Ty::Unknown(reason), _) | (_, Ty::Unknown(reason)) => Ty::Unknown(reason),
        // None and literals adapt to the other branch
        (Ty::Other | Ty::Number, other) | (other, Ty::Other | Ty::Number) => other,
        (Ty::Tuple(a), Ty::Tuple(b)) if a.len() == b.len() => {
            Ty::Tuple(a.into_iter().zip(b).map(|(a, b)| merge(a, b)).collect())
        }
        (a @ (Ty::Tuple(_) | Ty::Seq(_)), b @ (Ty::Tuple(_) | Ty::Seq(_))) => {
            Ty::Seq(Box::new(merge(a.element(), b.element())))
        }
        (Ty::Map(a), Ty::Map(b)) => Ty::Map(Box::new(merge(*a, *b))),
        (a, b) if a == b => a,
        _ => Ty::unknown("different types depending on the branch"),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Var {
    pub ty: Ty,
    /// The unit comes from an annotation: assignments are checked.
    pub declared: bool,
}

pub type Names = BTreeMap<String, Var>;

/// Names visible at some point of the code.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub locals: Names,
    pub outer: Rc<Names>,
}

impl Env {
    pub fn get(&self, name: &str) -> Option<&Var> {
        self.locals.get(name).or_else(|| self.outer.get(name))
    }

    pub fn set(&mut self, name: &str, ty: Ty, declared: bool) {
        self.locals.insert(name.to_string(), Var { ty, declared });
    }

    pub fn flatten(&self) -> Rc<Names> {
        if self.locals.is_empty() {
            return self.outer.clone();
        }
        let mut names = (*self.outer).clone();
        names.extend(self.locals.clone());
        Rc::new(names)
    }

    /// State after a branch: the names may come from both sides.
    pub fn merge(mut self, other: Env) -> Env {
        for (name, var) in other.locals {
            let merged = match self.locals.remove(&name) {
                Some(mine) => Var {
                    declared: mine.declared && var.declared,
                    ty: merge(mine.ty, var.ty),
                },
                None => var,
            };
            self.locals.insert(name, merged);
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    PositionalOnly,
    Regular,
    VarPositional,
    KeywordOnly,
    VarKeyword,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
    pub kind: ParamKind,
    /// The decorator converts the values of this parameter.
    pub converted: bool,
    pub annotated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    Plain,
    Method,
    ClassMethod,
    Property,
}
