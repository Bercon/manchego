//! Exact decimals for the literal folds. A value is sign * coef * 10^exp, always normalized (no
//! trailing zeros in coef; zero is 0e0), so == is numeric equality. Arithmetic rounds to `prec`
//! significant digits, half to even (the folds use 40).

use num_bigint::BigUint;
use num_integer::Integer;
use num_traits::{One, ToPrimitive, Zero};
use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Dec {
    neg: bool,
    coef: BigUint,
    exp: i64,
}

fn pow10(n: u64) -> BigUint {
    BigUint::from(10u32).pow(n as u32)
}

fn digit_count(x: &BigUint) -> u64 {
    if x.is_zero() {
        1
    } else {
        x.to_str_radix(10).len() as u64
    }
}

impl Dec {
    pub fn zero() -> Dec {
        Dec { neg: false, coef: BigUint::zero(), exp: 0 }
    }

    fn make(neg: bool, mut coef: BigUint, mut exp: i64) -> Dec {
        if coef.is_zero() {
            return Dec::zero();
        }
        let ten = BigUint::from(10u32);
        loop {
            let (q, r) = coef.div_rem(&ten);
            if !r.is_zero() {
                break;
            }
            coef = q;
            exp += 1;
        }
        Dec { neg, coef, exp }
    }

    pub fn from_i64(v: i64) -> Dec {
        Dec::make(v < 0, BigUint::from(v.unsigned_abs()), 0)
    }

    pub fn from_biguint(v: BigUint) -> Dec {
        Dec::make(false, v, 0)
    }

    /// A decimal from text: digits with an optional '.', an optional exponent (e / E, sign), an
    /// optional leading sign.
    pub fn parse(text: &str) -> Option<Dec> {
        let (neg, t) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (mant, exp) = match t.find(['e', 'E']) {
            Some(k) => (&t[..k], t[k + 1..].parse::<i64>().ok()?),
            None => (t, 0),
        };
        let (int, frac) = match mant.find('.') {
            Some(k) => (&mant[..k], &mant[k + 1..]),
            None => (mant, ""),
        };
        if int.is_empty() && frac.is_empty() || !int.bytes().chain(frac.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let digits = format!("{int}{frac}");
        let coef = BigUint::parse_bytes(digits.as_bytes(), 10)?;
        Some(Dec::make(neg, coef, exp - frac.len() as i64))
    }

    pub fn is_zero(&self) -> bool {
        self.coef.is_zero()
    }
    pub fn is_negative(&self) -> bool {
        self.neg
    }
    pub fn abs(&self) -> Dec {
        Dec { neg: false, ..self.clone() }
    }
    pub fn neg(&self) -> Dec {
        if self.is_zero() { self.clone() } else { Dec { neg: !self.neg, ..self.clone() } }
    }
    pub fn is_integer(&self) -> bool {
        self.exp >= 0
    }
    /// The coefficient's digits and the exponent of the normalized value (Decimal.normalize()'s
    /// as_tuple(), without the sign): value = digits * 10^exp. Zero is ("0", 0).
    pub fn digits_exp(&self) -> (String, i64) {
        (self.coef.to_str_radix(10), self.exp)
    }
    /// Significant digits: 0 for zero.
    pub fn significant_digits(&self) -> u64 {
        if self.is_zero() { 0 } else { digit_count(&self.coef) }
    }
    /// The integer value (truncated toward zero).
    pub fn to_i128(&self) -> Option<i128> {
        let mag = if self.exp >= 0 {
            &self.coef * pow10(self.exp as u64)
        } else {
            &self.coef / pow10((-self.exp) as u64)
        };
        let v = mag.to_i128()?;
        Some(if self.neg { -v } else { v })
    }
    /// The digits of an integer value.
    pub fn int_string(&self) -> String {
        let mag = if self.exp >= 0 {
            &self.coef * pow10(self.exp as u64)
        } else {
            &self.coef / pow10((-self.exp) as u64)
        };
        let s = mag.to_str_radix(10);
        if self.neg && !mag.is_zero() { format!("-{s}") } else { s }
    }
    /// Scientific text, exact: [-]digits e exp (round trips through parse).
    pub fn to_sci(&self) -> String {
        format!("{}{}e{}", if self.neg { "-" } else { "" }, self.coef, self.exp)
    }
    /// The nearest f64 (correctly rounded).
    pub fn to_f64(&self) -> f64 {
        self.to_sci().parse::<f64>().unwrap()
    }
    /// The value rounded to f32 (double rounding: to f64 first).
    pub fn to_f32(&self) -> f32 {
        self.to_f64() as f32
    }

    fn aligned(a: &Dec, b: &Dec) -> (BigUint, BigUint, i64) {
        let e = a.exp.min(b.exp);
        (&a.coef * pow10((a.exp - e) as u64), &b.coef * pow10((b.exp - e) as u64), e)
    }

    pub fn add(&self, other: &Dec, prec: u64) -> Dec {
        let (x, y, e) = Dec::aligned(self, other);
        let (neg, coef) = if self.neg == other.neg {
            (self.neg, x + y)
        } else if x >= y {
            (self.neg, x - y)
        } else {
            (other.neg, y - x)
        };
        Dec::round(neg, coef, e, prec, false)
    }
    pub fn sub(&self, other: &Dec, prec: u64) -> Dec {
        self.add(&other.neg(), prec)
    }
    pub fn mul(&self, other: &Dec, prec: u64) -> Dec {
        Dec::round(self.neg != other.neg, &self.coef * &other.coef, self.exp + other.exp, prec, false)
    }
    /// self / other rounded to prec significant digits (exact when it fits). other != 0.
    pub fn div(&self, other: &Dec, prec: u64) -> Dec {
        assert!(!other.is_zero(), "decimal division by zero");
        if self.is_zero() {
            return Dec::zero();
        }
        // scale the numerator so the integer quotient has at least prec + 1 digits
        let shift = (prec + 2 + digit_count(&other.coef)).saturating_sub(digit_count(&self.coef)) as i64;
        let num = &self.coef * pow10(shift as u64);
        let (q, r) = num.div_rem(&other.coef);
        Dec::round(self.neg != other.neg, q, self.exp - other.exp - shift, prec, !r.is_zero())
    }

    /// coef * 10^exp rounded to prec significant digits, half even; sticky: the true value is
    /// a little more than coef (a non-zero remainder below the last digit).
    fn round(neg: bool, coef: BigUint, exp: i64, prec: u64, sticky: bool) -> Dec {
        let n = digit_count(&coef);
        if n <= prec {
            debug_assert!(!sticky, "div keeps prec + 1 digits");
            return Dec::make(neg, coef, exp);
        }
        let drop = n - prec;
        let unit = pow10(drop);
        let (mut q, r) = coef.div_rem(&unit);
        let half = &unit / 2u32;
        let up = match r.cmp(&half) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => sticky || q.is_odd(),
        };
        if up {
            q += BigUint::one();
        }
        Dec::make(neg, q, exp + drop as i64)
    }
}

impl PartialOrd for Dec {
    fn partial_cmp(&self, other: &Dec) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Dec {
    fn cmp(&self, other: &Dec) -> Ordering {
        match (self.neg && !self.is_zero(), other.neg && !other.is_zero()) {
            (false, true) => return Ordering::Greater,
            (true, false) => return Ordering::Less,
            _ => {}
        }
        let (x, y, _) = Dec::aligned(self, other);
        if self.neg { y.cmp(&x) } else { x.cmp(&y) }
    }
}

/// The shortest decimal (1 to 9 significant digits) that reads back as the same
/// f32; v is the f32's value.
pub fn shortest_f32(v: f32) -> Dec {
    let v64 = v as f64;
    for digits in 1..10 {
        // "{:.*e}" rounds the exact binary value half-even, as C's %g does
        let s = format!("{:.*e}", digits - 1, v64);
        let d = Dec::parse(&s).unwrap();
        if d.to_f32() == v {
            return d;
        }
    }
    Dec::parse(&format!("{v64:e}")).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Dec {
        Dec::parse(s).unwrap()
    }

    #[test]
    fn parse_normalize() {
        assert_eq!(d("2.0"), d("2."));
        assert_eq!(d("2."), d("2"));
        assert_eq!(d(".50"), d("0.5"));
        assert_eq!(d("1e2"), d("100"));
        assert_eq!(d("0.000"), Dec::zero());
        assert_eq!(d("1.5e-3").digits_exp(), ("15".to_string(), -4));
        assert_eq!(d("100").digits_exp(), ("1".to_string(), 2));
    }

    #[test]
    fn arithmetic() {
        assert_eq!(d("3.5").mul(&d(".55"), 40), d("1.925"));
        assert_eq!(d("1").div(&d("3"), 40), d("0.3333333333333333333333333333333333333333"));
        assert_eq!(d("2").div(&d("3"), 40), d("0.6666666666666666666666666666666666666667"));
        assert_eq!(d("1").div(&d("8"), 40), d(".125"));
        assert_eq!(d("30").sub(&d("37"), 40), d("-7"));
        assert!(d("-1") < d("0.5"));
        assert!(d("-2") < d("-1"));
        assert_eq!(d("2").div(&d("1728"), 40).to_f32(), 2.0f32 / 1728.0);
    }

    #[test]
    fn shortest() {
        assert_eq!(shortest_f32(1.925f32), d("1.925"));
        assert_eq!(shortest_f32(0.1f32), d(".1"));
        assert_eq!(shortest_f32(2.0f32 / 1728.0), d(".0011574074"));
    }
}
