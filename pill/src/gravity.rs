//! Gravity from tilt, with the per-device formula of the stock firmware.
//!
//! The stock firmware stores the formula as a text expression (`expr` in NVS), in the
//! syntax of the tinyexpr library, with one variable: `angle` in degrees. The result is
//! SG × 1000. Example from the tested Pill:
//! `(3.11683E-06 * angle^5 - ... + 98.73244 * angle - 8.09818) * (-0.000362332 * angle + 1.0259)`.
//!
//! This module has its own small parser for that syntax: numbers (with exponent), `angle`,
//! `+ - * / ^`, unary minus and parentheses. `^` binds tighter than unary minus and is
//! evaluated from the left, as in tinyexpr by default.

/// Tilt between the long axis of the Pill (LIS3DH X) and vertical, in degrees, 0..=90.
/// Same definition as OpenPill (`hardware_tilt_degrees`): inferred, not found in the stock code.
/// GravityMon uses the same angle: `acos(|a_axis| / |a|)`.
pub fn tilt_degrees(xyz_mg: [f32; 3]) -> f32 {
    let [x, y, z] = xyz_mg;
    let angle = (y * y + z * z).sqrt().atan2(x.abs()).to_degrees();
    angle.min(90.0)
}

#[derive(Debug)]
pub enum Expr {
    Num(f32),
    Angle,
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
}

impl Expr {
    pub fn eval(&self, angle: f32) -> f32 {
        match self {
            Expr::Num(v) => *v,
            Expr::Angle => angle,
            Expr::Neg(e) => -e.eval(angle),
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.eval(angle), b.eval(angle));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    '/' => a / b,
                    _ => a.powf(b),
                }
            }
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    // sum := term (('+' | '-') term)*
    fn sum(&mut self) -> Result<Expr, String> {
        let mut e = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.i += 1;
            e = Expr::Bin(op as char, Box::new(e), Box::new(self.term()?));
        }
        Ok(e)
    }

    // term := unary (('*' | '/') unary)*
    fn term(&mut self) -> Result<Expr, String> {
        let mut e = self.unary()?;
        while let Some(op @ (b'*' | b'/')) = self.peek() {
            self.i += 1;
            e = Expr::Bin(op as char, Box::new(e), Box::new(self.unary()?));
        }
        Ok(e)
    }

    // unary := ('-' | '+')* power
    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat(b'-') {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat(b'+') {
            return self.unary();
        }
        self.power()
    }

    // power := atom ('^' atom)*   (from the left)
    fn power(&mut self) -> Result<Expr, String> {
        let mut e = self.atom()?;
        while self.eat(b'^') {
            let rhs = if self.eat(b'-') { Expr::Neg(Box::new(self.atom()?)) } else { self.atom()? };
            e = Expr::Bin('^', Box::new(e), Box::new(rhs));
        }
        Ok(e)
    }

    fn atom(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some(b'(') => {
                self.i += 1;
                let e = self.sum()?;
                if !self.eat(b')') {
                    return Err(format!("')' expected at {}", self.i));
                }
                Ok(e)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                    self.i += 1;
                }
                if self.s.get(self.i).is_some_and(|c| *c == b'e' || *c == b'E') {
                    self.i += 1;
                    if self.s.get(self.i).is_some_and(|c| *c == b'+' || *c == b'-') {
                        self.i += 1;
                    }
                    while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit()) {
                        self.i += 1;
                    }
                }
                let text = std::str::from_utf8(&self.s[start..self.i]).unwrap();
                text.parse().map(Expr::Num).map_err(|_| format!("bad number {text:?}"))
            }
            Some(_) if self.s[self.i..].starts_with(b"angle") => {
                self.i += 5;
                Ok(Expr::Angle)
            }
            other => Err(format!("unexpected {:?} at {}", other.map(|c| c as char), self.i)),
        }
    }
}

pub fn parse(text: &str) -> Result<Expr, String> {
    let mut p = Parser { s: text.as_bytes(), i: 0 };
    let e = p.sum()?;
    match p.peek() {
        None => Ok(e),
        Some(c) => Err(format!("unexpected {:?} at {}", c as char, p.i)),
    }
}

/// Specific gravity (for example 1.050) at a tilt, or None if the result is not plausible.
pub fn specific_gravity(formula: &Expr, angle: f32) -> Option<f32> {
    let sg = formula.eval(angle) / 1000.0;
    (sg.is_finite() && (0.95..=1.2).contains(&sg)).then_some(sg)
}
