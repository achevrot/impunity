//! Experimental Rust core for a future strict `impunity` analyzer.
//!
//! This crate intentionally starts with the part that should be independent
//! from Python parsing: a small dimensional-analysis core.  Frontends for
//! Python ASTs, `ty`, mypy/pyright-style integrations, or code rewriting should
//! translate their own syntax into this core representation instead of putting
//! unit logic in the frontend.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// Rational exponent used in dimensional formulae.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rational {
    pub num: i32,
    pub den: i32,
}

impl Rational {
    pub const ZERO: Rational = Rational { num: 0, den: 1 };
    pub const ONE: Rational = Rational { num: 1, den: 1 };

    pub fn new(num: i32, den: i32) -> Result<Self, UnitError> {
        if den == 0 {
            return Err(UnitError::InvalidExponent("zero denominator".into()));
        }
        let sign = if den < 0 { -1 } else { 1 };
        let num = num * sign;
        let den = den.abs();
        let gcd = gcd_i32(num.abs(), den);
        Ok(Self {
            num: num / gcd,
            den: den / gcd,
        })
    }
}

impl std::ops::Add for Rational {
    type Output = Rational;

    fn add(self, rhs: Self) -> Self::Output {
        Rational::new(self.num * rhs.den + rhs.num * self.den, self.den * rhs.den)
            .expect("addition cannot create a zero denominator")
    }
}

impl std::ops::Neg for Rational {
    type Output = Rational;

    fn neg(self) -> Self::Output {
        Rational {
            num: -self.num,
            den: self.den,
        }
    }
}

impl std::ops::Sub for Rational {
    type Output = Rational;

    fn sub(self, rhs: Self) -> Self::Output {
        self + (-rhs)
    }
}

impl std::ops::Mul for Rational {
    type Output = Rational;

    fn mul(self, rhs: Self) -> Self::Output {
        Rational::new(self.num * rhs.num, self.den * rhs.den)
            .expect("multiplication cannot create a zero denominator")
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

/// Dimensional formula.  The map is keyed by base dimension names such as `L`,
/// `T`, `M`, `Theta`.  Values are rational powers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dimension(BTreeMap<&'static str, Rational>);

impl Dimension {
    pub fn dimensionless() -> Self {
        Self::default()
    }

    pub fn base(name: &'static str) -> Self {
        let mut map = BTreeMap::new();
        map.insert(name, Rational::ONE);
        Self(map)
    }

    pub fn mul(&self, rhs: &Self) -> Self {
        let mut map = self.0.clone();
        for (&k, &v) in &rhs.0 {
            let next = map.get(k).copied().unwrap_or(Rational::ZERO) + v;
            if next == Rational::ZERO {
                map.remove(k);
            } else {
                map.insert(k, next);
            }
        }
        Self(map)
    }

    pub fn div(&self, rhs: &Self) -> Self {
        self.mul(&rhs.pow(Rational { num: -1, den: 1 }))
    }

    pub fn pow(&self, exponent: Rational) -> Self {
        let mut map = BTreeMap::new();
        for (&k, &v) in &self.0 {
            let next = v * exponent;
            if next != Rational::ZERO {
                map.insert(k, next);
            }
        }
        Self(map)
    }

    pub fn is_dimensionless(&self) -> bool {
        self.0.is_empty()
    }
}

/// A known unit, including affine units such as degrees Celsius.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitDef {
    pub symbol: String,
    pub dimension: Dimension,
    /// Multiplicative factor to the canonical base unit for the dimension.
    pub scale: f64,
    /// Additive offset after scaling.  Canonical value = value * scale + offset.
    /// This is mainly for affine temperature units. Compound units must be
    /// purely multiplicative and therefore have zero offset.
    pub offset: f64,
}

impl UnitDef {
    pub fn compatible_with(&self, rhs: &Self) -> bool {
        self.dimension == rhs.dimension
    }

    pub fn conversion_to(&self, target: &Self) -> Result<Conversion, UnitError> {
        if !self.compatible_with(target) {
            return Err(UnitError::IncompatibleUnits {
                expected: target.symbol.clone(),
                actual: self.symbol.clone(),
            });
        }

        // canonical = value * source.scale + source.offset
        // target = (canonical - target.offset) / target.scale
        // target = value * (source.scale / target.scale)
        //          + (source.offset - target.offset) / target.scale
        Ok(Conversion {
            source_unit: self.symbol.clone(),
            target_unit: target.symbol.clone(),
            scale: self.scale / target.scale,
            offset: (self.offset - target.offset) / target.scale,
        })
    }

    pub fn convert_value_to(&self, value: f64, target: &Self) -> Result<f64, UnitError> {
        Ok(self.conversion_to(target)?.apply(value))
    }
}

/// Reusable affine conversion plan.  A no-rewrite analyzer can expose these
/// plans to code generators, diagnostics, or explicit runtime converter calls.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub source_unit: String,
    pub target_unit: String,
    pub scale: f64,
    pub offset: f64,
}

impl Conversion {
    pub fn apply(&self, value: f64) -> f64 {
        value * self.scale + self.offset
    }

    pub fn is_identity(&self) -> bool {
        (self.scale - 1.0).abs() < 1e-12 && self.offset.abs() < 1e-12
    }
}

/// High-level unit expression used by the checker.  `Unknown` is allowed in the
/// core so frontends can be explicit about unsupported/unknown Python syntax;
/// strict modes should normally turn it into an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnitExpr {
    Known(String),
    Dimensionless,
    Unknown,
    Product(Box<UnitExpr>, Box<UnitExpr>),
    Quotient(Box<UnitExpr>, Box<UnitExpr>),
    Power(Box<UnitExpr>, Rational),
}

#[derive(Debug, Clone, PartialEq)]
pub enum UnitError {
    UnknownUnit(String),
    InvalidUnitExpression(String),
    InvalidExponent(String),
    IncompatibleUnits { expected: String, actual: String },
    UnsupportedPythonAst { node: String, reason: String },
}

impl fmt::Display for UnitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnitError::UnknownUnit(unit) => write!(f, "unknown unit `{unit}`"),
            UnitError::InvalidUnitExpression(expr) => write!(f, "invalid unit expression `{expr}`"),
            UnitError::InvalidExponent(msg) => write!(f, "invalid exponent: {msg}"),
            UnitError::IncompatibleUnits { expected, actual } => {
                write!(f, "expected `{expected}`, got incompatible `{actual}`")
            }
            UnitError::UnsupportedPythonAst { node, reason } => {
                write!(f, "unsupported Python AST node `{node}`: {reason}")
            }
        }
    }
}

impl std::error::Error for UnitError {}

/// Minimal registry to replace the subset of Pint used by current impunity.
/// This is intentionally small for now.  The design supports adding aliases,
/// prefixes, compound parsing, and custom registries later.
#[derive(Debug, Clone)]
pub struct UnitRegistry {
    defs: BTreeMap<String, UnitDef>,
    prefixes: BTreeMap<&'static str, f64>,
}

impl Default for UnitRegistry {
    fn default() -> Self {
        let length = Dimension::base("L");
        let time = Dimension::base("T");
        let mass = Dimension::base("M");
        let current = Dimension::base("I");
        let temperature = Dimension::base("Theta");
        let amount = Dimension::base("N");
        let luminous_intensity = Dimension::base("J");
        let angle = Dimension::base("Angle");
        let information = Dimension::base("Information");

        let area = length.pow(Rational { num: 2, den: 1 });
        let volume = length.pow(Rational { num: 3, den: 1 });
        let frequency = time.pow(Rational { num: -1, den: 1 });
        let force = mass
            .mul(&length)
            .div(&time.pow(Rational { num: 2, den: 1 }));
        let pressure = force.div(&area);
        let energy = force.mul(&length);
        let power = energy.div(&time);
        let charge = current.mul(&time);
        let voltage = power.div(&current);
        let capacitance = charge.div(&voltage);
        let resistance = voltage.div(&current);
        let conductance = current.div(&voltage);
        let magnetic_flux = voltage.mul(&time);
        let magnetic_flux_density = magnetic_flux.div(&area);
        let inductance = magnetic_flux.div(&current);
        let luminous_flux = luminous_intensity.clone();
        let illuminance = luminous_flux.div(&area);
        let activity = frequency.clone();
        let absorbed_dose = energy.div(&mass);
        let catalytic_activity = amount.div(&time);

        let mut defs = BTreeMap::new();
        let mut insert = |symbol: &str, dimension: Dimension, scale: f64, offset: f64| {
            defs.insert(
                symbol.to_string(),
                UnitDef {
                    symbol: symbol.to_string(),
                    dimension,
                    scale,
                    offset,
                },
            );
        };

        insert("dimensionless", Dimension::dimensionless(), 1.0, 0.0);
        insert("", Dimension::dimensionless(), 1.0, 0.0);
        insert("percent", Dimension::dimensionless(), 0.01, 0.0);
        insert("ppm", Dimension::dimensionless(), 1e-6, 0.0);
        insert("radian", angle.clone(), 1.0, 0.0);
        insert("rad", angle.clone(), 1.0, 0.0);
        insert("degree", angle.clone(), std::f64::consts::PI / 180.0, 0.0);
        insert("deg", angle.clone(), std::f64::consts::PI / 180.0, 0.0);

        insert("m", length.clone(), 1.0, 0.0);
        insert("meter", length.clone(), 1.0, 0.0);
        insert("meters", length.clone(), 1.0, 0.0);
        insert("inch", length.clone(), 0.0254, 0.0);
        insert("in", length.clone(), 0.0254, 0.0);
        insert("ft", length.clone(), 0.3048, 0.0);
        insert("foot", length.clone(), 0.3048, 0.0);
        insert("feet", length.clone(), 0.3048, 0.0);
        insert("yard", length.clone(), 0.9144, 0.0);
        insert("yd", length.clone(), 0.9144, 0.0);
        insert("mile", length.clone(), 1609.344, 0.0);
        insert("mi", length.clone(), 1609.344, 0.0);
        insert("nautical_mile", length.clone(), 1852.0, 0.0);
        insert("nmi", length.clone(), 1852.0, 0.0);
        insert("angstrom", length.clone(), 1e-10, 0.0);
        insert("au", length.clone(), 149_597_870_700.0, 0.0);
        insert("light_year", length.clone(), 9.460_730_472_580_8e15, 0.0);
        insert("parsec", length.clone(), 3.085_677_581_491_367e16, 0.0);

        insert("s", time.clone(), 1.0, 0.0);
        insert("sec", time.clone(), 1.0, 0.0);
        insert("second", time.clone(), 1.0, 0.0);
        insert("min", time.clone(), 60.0, 0.0);
        insert("mn", time.clone(), 60.0, 0.0);
        insert("minute", time.clone(), 60.0, 0.0);
        insert("h", time.clone(), 3600.0, 0.0);
        insert("hr", time.clone(), 3600.0, 0.0);
        insert("hour", time.clone(), 3600.0, 0.0);
        insert("day", time.clone(), 86_400.0, 0.0);
        insert("week", time.clone(), 604_800.0, 0.0);
        insert("year", time.clone(), 31_557_600.0, 0.0);

        insert("g", mass.clone(), 0.001, 0.0);
        insert("gram", mass.clone(), 0.001, 0.0);
        insert("kg", mass.clone(), 1.0, 0.0);
        insert("kilogram", mass.clone(), 1.0, 0.0);
        insert("tonne", mass.clone(), 1000.0, 0.0);
        insert("metric_ton", mass.clone(), 1000.0, 0.0);
        insert("lb", mass.clone(), 0.453_592_37, 0.0);
        insert("pound", mass.clone(), 0.453_592_37, 0.0);
        insert("oz", mass.clone(), 0.028_349_523_125, 0.0);
        insert("ounce", mass.clone(), 0.028_349_523_125, 0.0);

        insert("A", current.clone(), 1.0, 0.0);
        insert("ampere", current.clone(), 1.0, 0.0);
        insert("mol", amount.clone(), 1.0, 0.0);
        insert("mole", amount.clone(), 1.0, 0.0);
        insert("cd", luminous_intensity.clone(), 1.0, 0.0);
        insert("candela", luminous_intensity.clone(), 1.0, 0.0);

        insert("K", temperature.clone(), 1.0, 0.0);
        insert("kelvin", temperature.clone(), 1.0, 0.0);
        insert("degC", temperature.clone(), 1.0, 273.15);
        insert("celsius", temperature.clone(), 1.0, 273.15);
        insert("degree_Celsius", temperature.clone(), 1.0, 273.15);
        insert(
            "degF",
            temperature.clone(),
            5.0 / 9.0,
            255.372_222_222_222_2,
        );
        insert(
            "fahrenheit",
            temperature.clone(),
            5.0 / 9.0,
            255.372_222_222_222_2,
        );
        insert("degR", temperature.clone(), 5.0 / 9.0, 0.0);
        insert("rankine", temperature.clone(), 5.0 / 9.0, 0.0);

        insert("Hz", frequency.clone(), 1.0, 0.0);
        insert("hertz", frequency.clone(), 1.0, 0.0);
        insert("N", force.clone(), 1.0, 0.0);
        insert("newton", force.clone(), 1.0, 0.0);
        insert("Pa", pressure.clone(), 1.0, 0.0);
        insert("pascal", pressure.clone(), 1.0, 0.0);
        insert("bar", pressure.clone(), 100_000.0, 0.0);
        insert("atm", pressure.clone(), 101_325.0, 0.0);
        insert("torr", pressure.clone(), 101_325.0 / 760.0, 0.0);
        insert("psi", pressure.clone(), 6_894.757_293_168, 0.0);
        insert("J", energy.clone(), 1.0, 0.0);
        insert("joule", energy.clone(), 1.0, 0.0);
        insert("cal", energy.clone(), 4.184, 0.0);
        insert("calorie", energy.clone(), 4.184, 0.0);
        insert("Wh", energy.clone(), 3600.0, 0.0);
        insert("eV", energy.clone(), 1.602_176_634e-19, 0.0);
        insert("W", power.clone(), 1.0, 0.0);
        insert("watt", power.clone(), 1.0, 0.0);
        insert("hp", power.clone(), 745.699_871_582_270_2, 0.0);
        insert("horsepower", power.clone(), 745.699_871_582_270_2, 0.0);
        insert("C", charge.clone(), 1.0, 0.0);
        insert("coulomb", charge.clone(), 1.0, 0.0);
        insert("V", voltage.clone(), 1.0, 0.0);
        insert("volt", voltage.clone(), 1.0, 0.0);
        insert("F", capacitance.clone(), 1.0, 0.0);
        insert("farad", capacitance.clone(), 1.0, 0.0);
        insert("ohm", resistance.clone(), 1.0, 0.0);
        insert("S", conductance.clone(), 1.0, 0.0);
        insert("siemens", conductance.clone(), 1.0, 0.0);
        insert("Wb", magnetic_flux.clone(), 1.0, 0.0);
        insert("weber", magnetic_flux.clone(), 1.0, 0.0);
        insert("T", magnetic_flux_density.clone(), 1.0, 0.0);
        insert("tesla", magnetic_flux_density.clone(), 1.0, 0.0);
        insert("H", inductance.clone(), 1.0, 0.0);
        insert("henry", inductance.clone(), 1.0, 0.0);
        insert("lm", luminous_flux.clone(), 1.0, 0.0);
        insert("lumen", luminous_flux.clone(), 1.0, 0.0);
        insert("lx", illuminance.clone(), 1.0, 0.0);
        insert("lux", illuminance.clone(), 1.0, 0.0);
        insert("Bq", activity.clone(), 1.0, 0.0);
        insert("becquerel", activity.clone(), 1.0, 0.0);
        insert("Gy", absorbed_dose.clone(), 1.0, 0.0);
        insert("gray", absorbed_dose.clone(), 1.0, 0.0);
        insert("Sv", absorbed_dose.clone(), 1.0, 0.0);
        insert("sievert", absorbed_dose.clone(), 1.0, 0.0);
        insert("kat", catalytic_activity.clone(), 1.0, 0.0);
        insert("katal", catalytic_activity.clone(), 1.0, 0.0);

        insert("L", volume.clone(), 0.001, 0.0);
        insert("liter", volume.clone(), 0.001, 0.0);
        insert("litre", volume.clone(), 0.001, 0.0);
        insert("gal", volume.clone(), 0.003_785_411_784, 0.0);
        insert("gallon", volume.clone(), 0.003_785_411_784, 0.0);
        insert("qt", volume.clone(), 0.000_946_352_946, 0.0);
        insert("pint", volume.clone(), 0.000_473_176_473, 0.0);
        insert("cup", volume.clone(), 0.000_236_588_236_5, 0.0);
        insert("floz", volume.clone(), 0.000_029_573_529_562_5, 0.0);

        insert("byte", information.clone(), 8.0, 0.0);
        insert("B", information.clone(), 8.0, 0.0);
        insert("bit", information.clone(), 1.0, 0.0);

        insert("kts", length.div(&time), 0.514_444_444_444_444_5, 0.0);
        insert("knot", length.div(&time), 0.514_444_444_444_444_5, 0.0);
        insert("mph", length.div(&time), 0.44704, 0.0);
        insert(
            "g0",
            length.div(&time.pow(Rational { num: 2, den: 1 })),
            9.80665,
            0.0,
        );

        let prefixes = BTreeMap::from([
            ("Y", 1e24),
            ("Z", 1e21),
            ("E", 1e18),
            ("P", 1e15),
            ("T", 1e12),
            ("G", 1e9),
            ("M", 1e6),
            ("k", 1e3),
            ("h", 1e2),
            ("da", 1e1),
            ("d", 1e-1),
            ("c", 1e-2),
            ("m", 1e-3),
            ("u", 1e-6),
            ("µ", 1e-6),
            ("n", 1e-9),
            ("p", 1e-12),
            ("f", 1e-15),
            ("a", 1e-18),
            ("z", 1e-21),
            ("y", 1e-24),
            ("Ki", 1024.0),
            ("Mi", 1024.0_f64.powi(2)),
            ("Gi", 1024.0_f64.powi(3)),
            ("Ti", 1024.0_f64.powi(4)),
        ]);

        Self { defs, prefixes }
    }
}

impl UnitRegistry {
    pub fn get(&self, symbol: &str) -> Result<UnitDef, UnitError> {
        self.simple_unit(symbol)
    }

    pub fn parse_unit(&self, input: &str) -> Result<UnitDef, UnitError> {
        let tokens = tokenize(input)?;
        let mut parser = UnitParser {
            registry: self,
            tokens,
            pos: 0,
            source: input,
        };
        let unit = parser.parse_expr()?;
        if parser.pos != parser.tokens.len() {
            return Err(UnitError::InvalidUnitExpression(input.into()));
        }
        Ok(unit)
    }

    pub fn compatible(&self, expected: &str, actual: &str) -> Result<bool, UnitError> {
        Ok(self
            .parse_unit(expected)?
            .compatible_with(&self.parse_unit(actual)?))
    }

    pub fn conversion(&self, actual: &str, expected: &str) -> Result<Conversion, UnitError> {
        self.parse_unit(actual)?
            .conversion_to(&self.parse_unit(expected)?)
    }

    pub fn convert_value(
        &self,
        value: f64,
        actual: &str,
        expected: &str,
    ) -> Result<f64, UnitError> {
        Ok(self.conversion(actual, expected)?.apply(value))
    }

    fn simple_unit(&self, symbol: &str) -> Result<UnitDef, UnitError> {
        if let Some(unit) = self.defs.get(symbol) {
            return Ok(unit.clone());
        }

        let mut prefixes: Vec<_> = self.prefixes.iter().collect();
        prefixes.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        for (prefix, factor) in prefixes {
            if let Some(rest) = symbol.strip_prefix(prefix) {
                if rest.is_empty() {
                    continue;
                }
                if let Some(base) = self.defs.get(rest) {
                    if base.offset != 0.0 {
                        continue;
                    }
                    return Ok(UnitDef {
                        symbol: symbol.to_string(),
                        dimension: base.dimension.clone(),
                        scale: base.scale * factor,
                        offset: 0.0,
                    });
                }
            }
        }

        Err(UnitError::UnknownUnit(symbol.into()))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    Int(i32),
    Star,
    Slash,
    Pow,
    LParen,
    RParen,
}

fn tokenize(input: &str) -> Result<Vec<Token>, UnitError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '*' {
            if chars.get(i + 1) == Some(&'*') {
                tokens.push(Token::Pow);
                i += 2;
            } else {
                tokens.push(Token::Star);
                i += 1;
            }
        } else if c == '/' {
            tokens.push(Token::Slash);
            i += 1;
        } else if c == '^' {
            tokens.push(Token::Pow);
            i += 1;
        } else if c == '(' {
            tokens.push(Token::LParen);
            i += 1;
        } else if c == ')' {
            tokens.push(Token::RParen);
            i += 1;
        } else if c == '-' || c.is_ascii_digit() {
            let start = i;
            if c == '-' {
                i += 1;
            }
            while chars.get(i).is_some_and(|ch| ch.is_ascii_digit()) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            tokens.push(Token::Int(
                raw.parse()
                    .map_err(|_| UnitError::InvalidExponent(raw.clone()))?,
            ));
        } else if is_unit_ident_char(c) {
            let start = i;
            while chars.get(i).is_some_and(|ch| is_unit_ident_char(*ch)) {
                i += 1;
            }
            tokens.push(Token::Ident(chars[start..i].iter().collect()));
        } else {
            return Err(UnitError::InvalidUnitExpression(input.into()));
        }
    }
    Ok(tokens)
}

fn is_unit_ident_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '%' | 'µ' | '°')
}

struct UnitParser<'a> {
    registry: &'a UnitRegistry,
    tokens: Vec<Token>,
    pos: usize,
    source: &'a str,
}

impl UnitParser<'_> {
    fn parse_expr(&mut self) -> Result<UnitDef, UnitError> {
        let mut unit = self.parse_power()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.pos += 1;
                    let rhs = self.parse_power()?;
                    unit = combine_mul(unit, rhs, self.source)?;
                }
                Some(Token::Slash) => {
                    self.pos += 1;
                    let rhs = self.parse_power()?;
                    unit = combine_div(unit, rhs, self.source)?;
                }
                Some(Token::Ident(_)) | Some(Token::LParen) => {
                    let rhs = self.parse_power()?;
                    unit = combine_mul(unit, rhs, self.source)?;
                }
                _ => return Ok(unit),
            }
        }
    }

    fn parse_power(&mut self) -> Result<UnitDef, UnitError> {
        let mut unit = self.parse_atom()?;
        if matches!(self.peek(), Some(Token::Pow)) {
            self.pos += 1;
            let exponent = match self.next() {
                Some(Token::Int(value)) => Rational::new(value, 1)?,
                _ => return Err(UnitError::InvalidUnitExpression(self.source.into())),
            };
            unit = combine_pow(unit, exponent, self.source)?;
        }
        Ok(unit)
    }

    fn parse_atom(&mut self) -> Result<UnitDef, UnitError> {
        match self.next() {
            Some(Token::Ident(symbol)) => self.registry.simple_unit(&symbol),
            Some(Token::Int(1)) => Ok(UnitDef {
                symbol: "dimensionless".into(),
                dimension: Dimension::dimensionless(),
                scale: 1.0,
                offset: 0.0,
            }),
            Some(Token::LParen) => {
                let unit = self.parse_expr()?;
                match self.next() {
                    Some(Token::RParen) => Ok(unit),
                    _ => Err(UnitError::InvalidUnitExpression(self.source.into())),
                }
            }
            _ => Err(UnitError::InvalidUnitExpression(self.source.into())),
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }
}

fn reject_affine_compound(unit: &UnitDef, source: &str) -> Result<(), UnitError> {
    if unit.offset != 0.0 {
        Err(UnitError::InvalidUnitExpression(format!(
            "affine unit `{}` cannot be used in compound unit `{}`",
            unit.symbol, source
        )))
    } else {
        Ok(())
    }
}

fn combine_mul(lhs: UnitDef, rhs: UnitDef, source: &str) -> Result<UnitDef, UnitError> {
    reject_affine_compound(&lhs, source)?;
    reject_affine_compound(&rhs, source)?;
    Ok(UnitDef {
        symbol: format!("{}*{}", lhs.symbol, rhs.symbol),
        dimension: lhs.dimension.mul(&rhs.dimension),
        scale: lhs.scale * rhs.scale,
        offset: 0.0,
    })
}

fn combine_div(lhs: UnitDef, rhs: UnitDef, source: &str) -> Result<UnitDef, UnitError> {
    reject_affine_compound(&lhs, source)?;
    reject_affine_compound(&rhs, source)?;
    Ok(UnitDef {
        symbol: format!("{}/{}", lhs.symbol, rhs.symbol),
        dimension: lhs.dimension.div(&rhs.dimension),
        scale: lhs.scale / rhs.scale,
        offset: 0.0,
    })
}

fn combine_pow(unit: UnitDef, exponent: Rational, source: &str) -> Result<UnitDef, UnitError> {
    reject_affine_compound(&unit, source)?;
    Ok(UnitDef {
        symbol: format!("{}^{}", unit.symbol, exponent),
        dimension: unit.dimension.pow(exponent),
        scale: unit.scale.powf(exponent.num as f64 / exponent.den as f64),
        offset: 0.0,
    })
}

/// Checks a plain assignment/call boundary.  This deliberately does not insert
/// conversions; rewrite frontends can call `convert_value` or build an AST
/// conversion expression only after this succeeds.
pub fn check_compatible(
    registry: &UnitRegistry,
    expected: &str,
    actual: &str,
) -> Result<(), UnitError> {
    if registry.compatible(expected, actual)? {
        Ok(())
    } else {
        Err(UnitError::IncompatibleUnits {
            expected: expected.into(),
            actual: actual.into(),
        })
    }
}

impl FromStr for Rational {
    type Err = UnitError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if let Some((num, den)) = input.split_once('/') {
            Rational::new(
                num.trim()
                    .parse()
                    .map_err(|_| UnitError::InvalidExponent(input.into()))?,
                den.trim()
                    .parse()
                    .map_err(|_| UnitError::InvalidExponent(input.into()))?,
            )
        } else {
            Rational::new(
                input
                    .trim()
                    .parse()
                    .map_err(|_| UnitError::InvalidExponent(input.into()))?,
                1,
            )
        }
    }
}

fn gcd_i32(mut a: i32, mut b: i32) -> i32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_normalizes() {
        assert_eq!(Rational::new(2, 4).unwrap(), Rational { num: 1, den: 2 });
        assert_eq!(Rational::new(1, -2).unwrap(), Rational { num: -1, den: 2 });
    }

    #[test]
    fn length_units_are_compatible() {
        let registry = UnitRegistry::default();
        check_compatible(&registry, "m", "ft").unwrap();
        assert!(!registry.compatible("m", "s").unwrap());
    }

    #[test]
    fn converts_linear_units() {
        let registry = UnitRegistry::default();
        let meters = registry.convert_value(1000.0, "ft", "m").unwrap();
        assert!((meters - 304.8).abs() < 1e-9);
    }

    #[test]
    fn converts_affine_temperature_units() {
        let registry = UnitRegistry::default();
        let kelvin = registry.convert_value(0.0, "degC", "K").unwrap();
        assert!((kelvin - 273.15).abs() < 1e-9);
        let fahrenheit = registry.convert_value(100.0, "degC", "degF").unwrap();
        assert!((fahrenheit - 212.0).abs() < 1e-9);
    }

    #[test]
    fn exposes_reusable_conversion_plan() {
        let registry = UnitRegistry::default();
        let conversion = registry.conversion("ft", "m").unwrap();
        assert_eq!(conversion.source_unit, "ft");
        assert_eq!(conversion.target_unit, "m");
        assert!(!conversion.is_identity());
        assert!((conversion.apply(1000.0) - 304.8).abs() < 1e-9);
    }

    #[test]
    fn parses_compound_units() {
        let registry = UnitRegistry::default();
        assert!(registry.compatible("m/s", "ft/min").unwrap());
        assert!(registry.compatible("kg * m^-3", "g/cm^3").unwrap());
        assert!(registry.compatible("N", "kg*m/s^2").unwrap());
        assert!(registry.compatible("Pa", "N/m^2").unwrap());
    }

    #[test]
    fn supports_si_and_binary_prefixes() {
        let registry = UnitRegistry::default();
        assert!((registry.convert_value(1.0, "km", "m").unwrap() - 1000.0).abs() < 1e-9);
        assert!((registry.convert_value(1.0, "ms", "s").unwrap() - 0.001).abs() < 1e-12);
        assert!((registry.convert_value(1.0, "MiB", "byte").unwrap() - 1_048_576.0).abs() < 1e-9);
    }

    #[test]
    fn converts_compound_units() {
        let registry = UnitRegistry::default();
        let mph = registry.convert_value(1.0, "m/s", "mph").unwrap();
        assert!((mph - 2.236_936_292_054_4).abs() < 1e-9);
    }

    #[test]
    fn rejects_affine_compound_units() {
        let registry = UnitRegistry::default();
        let err = registry.parse_unit("degC/m").unwrap_err();
        assert!(matches!(err, UnitError::InvalidUnitExpression(_)));
    }

    #[test]
    fn rejects_incompatible_units() {
        let registry = UnitRegistry::default();
        let err = check_compatible(&registry, "m", "K").unwrap_err();
        assert!(matches!(err, UnitError::IncompatibleUnits { .. }));
    }
}
