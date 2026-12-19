//! Number systems, complex numbers, Bessel functions and units.

use std::f64::consts::PI;

use super::{ALL, FuncDef, MANY, NONE, func};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite, to_num};
use crate::formula::value::{Value, general};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

fn num_err<T>() -> R<T> {
    Err(ErrKind::Num.into())
}

/// A number; unlike elsewhere, `TRUE` is none to these functions.
fn number(cx: &Cx, v: &Value) -> R<f64> {
    match cx.scalar(v)? {
        Value::Bool(_) => Err(ErrKind::Value.into()),
        other => Ok(to_num(&other)?),
    }
}

// ---- number systems

/// Reads up to ten digits of a base; the first of ten is the sign.
fn read_base(cx: &Cx, v: &Value, base: u32) -> R<i64> {
    let v = cx.scalar(v)?;
    if matches!(v, Value::Bool(_)) {
        return Err(ErrKind::Value.into());
    }
    let s = crate::formula::eval::to_text(&v)?;
    if s.len() > 10 {
        return num_err();
    }
    let mut n = 0i64;
    for c in s.chars() {
        let Some(d) = c.to_digit(base) else {
            return num_err();
        };
        n = n * i64::from(base) + i64::from(d);
    }
    let full = i64::from(base).pow(10);
    Ok(if n >= full / 2 { n - full } else { n })
}

fn write_base(cx: &Cx, n: i64, base: u32, places: Option<&Value>) -> R<Value> {
    let full = i64::from(base).pow(10);
    if n < -full / 2 || n >= full / 2 {
        return num_err();
    }
    let places = match places {
        Some(Value::Empty) | None => None,
        Some(v) => {
            let p = number(cx, v)?.trunc();
            if !(1.0..=10.0).contains(&p) {
                return num_err();
            }
            Some(p as usize)
        }
    };
    let mut rest = if n < 0 { n + full } else { n };
    let mut digits = Vec::new();
    loop {
        let d = (rest % i64::from(base)) as u32;
        digits.push(
            char::from_digit(d, base)
                .unwrap_or('0')
                .to_ascii_uppercase(),
        );
        rest /= i64::from(base);
        if rest == 0 {
            break;
        }
    }
    // A negative number always has all ten digits.
    if let (Some(p), true) = (places, n >= 0) {
        if digits.len() > p {
            return num_err();
        }
        digits.resize(p, '0');
    }
    Ok(Value::text(digits.iter().rev().collect::<String>()))
}

fn from_decimal(cx: &Cx, a: &[Value], base: u32) -> R<Value> {
    let n = number(cx, &a[0])?.trunc();
    if n.abs() > 1e12 {
        return num_err();
    }
    write_base(cx, n as i64, base, a.get(1))
}

fn to_decimal(cx: &Cx, a: &[Value], base: u32) -> R<Value> {
    ok(read_base(cx, &a[0], base)? as f64)
}

fn between(cx: &Cx, a: &[Value], from: u32, to: u32) -> R<Value> {
    let n = read_base(cx, &a[0], from)?;
    write_base(cx, n, to, a.get(1))
}

fn shift(cx: &Cx, a: &[Value], left: bool) -> R<Value> {
    const MAX: f64 = 281_474_976_710_655.0; // 2^48 - 1
    let (n, by) = (cx.num(&a[0])?, cx.num(&a[1])?.trunc());
    if !(0.0..=MAX).contains(&n) || n.fract() != 0.0 || by.abs() > 53.0 {
        return num_err();
    }
    let by = if left { by } else { -by };
    let r = (n * 2f64.powi(by as i32)).floor();
    if r > MAX {
        return num_err();
    }
    ok(r)
}

// ---- complex numbers

#[derive(Debug, Clone, Copy, PartialEq)]
struct Complex {
    re: f64,
    im: f64,
}

const fn complex(re: f64, im: f64) -> Complex {
    Complex { re, im }
}

impl Complex {
    const ONE: Self = complex(1.0, 0.0);

    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }

    const fn plus(self, o: Self) -> Self {
        complex(self.re + o.re, self.im + o.im)
    }

    fn times(self, o: Self) -> Self {
        complex(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }

    /// Smith's way, so that nothing overflows on the way.
    fn over(self, o: Self) -> Result<Self, ErrKind> {
        if o.re == 0.0 && o.im == 0.0 {
            return Err(ErrKind::Num);
        }
        Ok(if o.re.abs() >= o.im.abs() {
            let r = o.im / o.re;
            let d = o.re + o.im * r;
            complex((self.re + self.im * r) / d, (self.im - self.re * r) / d)
        } else {
            let r = o.re / o.im;
            let d = o.re * r + o.im;
            complex((self.re * r + self.im) / d, (self.im * r - self.re) / d)
        })
    }

    fn ln(self) -> Result<Self, ErrKind> {
        if self.re == 0.0 && self.im == 0.0 {
            return Err(ErrKind::Num);
        }
        Ok(complex(self.abs().ln(), self.arg()))
    }

    fn exp(self) -> Self {
        let r = self.re.exp();
        complex(r * self.im.cos(), r * self.im.sin())
    }

    fn sin(self) -> Self {
        complex(
            self.re.sin() * self.im.cosh(),
            self.re.cos() * self.im.sinh(),
        )
    }

    fn cos(self) -> Self {
        complex(
            self.re.cos() * self.im.cosh(),
            -self.re.sin() * self.im.sinh(),
        )
    }

    fn sinh(self) -> Self {
        complex(
            self.re.sinh() * self.im.cos(),
            self.re.cosh() * self.im.sin(),
        )
    }

    fn cosh(self) -> Self {
        complex(
            self.re.cosh() * self.im.cos(),
            self.re.sinh() * self.im.sin(),
        )
    }
}

/// Reads `3+4i`, `-j`, `2.5` and the like, and tells the letter.
fn read_complex(cx: &Cx, v: &Value) -> R<(Complex, Option<char>)> {
    let s = match cx.scalar(v)? {
        Value::Num(n) => return Ok((complex(n, 0.0), None)),
        Value::Empty => return Ok((complex(0.0, 0.0), None)),
        Value::Text(s) => s,
        Value::Err(e) => return Err(e.into()),
        _ => return Err(ErrKind::Value.into()),
    };
    let plain = |t: &str| -> R<f64> {
        // Only digits, a point, a sign and an exponent.
        if t.is_empty()
            || !t
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | 'e' | 'E'))
        {
            return num_err();
        }
        match t.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(n),
            _ => num_err(),
        }
    };
    let Some(letter) = s.chars().last().filter(|c| matches!(c, 'i' | 'j')) else {
        return Ok((complex(plain(&s)?, 0.0), None));
    };
    let body = &s[..s.len() - 1];
    // The sign that starts the second part: the last one that neither stands
    // in front nor belongs to an exponent.
    let bytes = body.as_bytes();
    let split = (1..bytes.len())
        .rev()
        .find(|&i| matches!(bytes[i], b'+' | b'-') && !matches!(bytes[i - 1], b'e' | b'E'));
    let (re, im) = match split {
        Some(i) => (plain(&body[..i])?, &body[i..]),
        None => (0.0, body),
    };
    let im = match im {
        "" | "+" => 1.0,
        "-" => -1.0,
        t => plain(t)?,
    };
    Ok((complex(re, im), Some(letter)))
}

fn write_complex(c: Complex, letter: char) -> R<Value> {
    let (re, im) = (finite(c.re)?, finite(c.im)?);
    let mut out = String::new();
    if re != 0.0 || im == 0.0 {
        out.push_str(&general(re));
    }
    if im != 0.0 {
        if im > 0.0 && !out.is_empty() {
            out.push('+');
        }
        match general(im).as_str() {
            "1" => {}
            "-1" => out.push('-'),
            s => out.push_str(s),
        }
        out.push(letter);
    }
    Ok(Value::text(out))
}

/// A function of one complex number that gives one.
fn complex_to_complex(
    cx: &Cx,
    a: &[Value],
    f: impl Fn(Complex) -> Result<Complex, ErrKind>,
) -> R<Value> {
    let (c, letter) = read_complex(cx, &a[0])?;
    write_complex(f(c)?, letter.unwrap_or('i'))
}

/// The letter two numbers share.
fn common(a: Option<char>, b: Option<char>) -> R<Option<char>> {
    match (a, b) {
        (Some(x), Some(y)) if x != y => Err(ErrKind::Value.into()),
        (x, y) => Ok(x.or(y)),
    }
}

fn complex_pair(
    cx: &Cx,
    a: &[Value],
    f: impl Fn(Complex, Complex) -> Result<Complex, ErrKind>,
) -> R<Value> {
    let (x, l) = read_complex(cx, &a[0])?;
    let (y, m) = read_complex(cx, &a[1])?;
    write_complex(f(x, y)?, common(l, m)?.unwrap_or('i'))
}

/// Sums and products over any number of arguments and ranges.
fn complex_fold(
    cx: &Cx,
    a: &[Value],
    start: Complex,
    f: fn(Complex, Complex) -> Complex,
) -> R<Value> {
    let (mut acc, mut letter) = (start, None);
    for v in a {
        cx.each(v, &mut |v, from_range| {
            if from_range && matches!(v, Value::Empty) {
                return Ok(());
            }
            let (c, l) = read_complex(cx, v)?;
            letter = common(letter, l)?;
            acc = f(acc, c);
            Ok(())
        })?;
    }
    write_complex(acc, letter.unwrap_or('i'))
}

fn complex_power(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let p = cx.num(&a[1])?;
    complex_to_complex(cx, a, |c| {
        if c.re == 0.0 && c.im == 0.0 {
            return if p > 0.0 { Ok(c) } else { Err(ErrKind::Num) };
        }
        let (r, t) = (c.abs().powf(p), c.arg() * p);
        Ok(complex(r * t.cos(), r * t.sin()))
    })
}

// ---- Bessel functions

/// `J_0(x)` to `J_max(x)` for `x` above 0, downwards from far beyond, where
/// they vanish, and scaled by `1 = J_0 + 2 J_2 + 2 J_4 + ...`.
fn bessel_j(cx: &Cx, x: f64, top: usize) -> R<Vec<f64>> {
    if x > 100_000.0 || top > 100_000 {
        return Err(Stop::Unknown(
            "the numbers are too large for Heseb to calculate with".into(),
        ));
    }
    if x < 1e-5 {
        // The first two terms of the series are exact here, and the way
        // downwards would leave the range of numbers.
        let h = x / 2.0;
        let mut term = 1.0;
        return Ok((0..=top.max(3))
            .map(|k| {
                if k > 0 {
                    term *= h / k as f64;
                }
                term * (1.0 - h * h / (k as f64 + 1.0))
            })
            .collect());
    }
    let reach = (top as f64).max(x);
    let start = (reach + 30.0 + 12.0 * reach.cbrt()).ceil() as usize;
    cx.eng.tick(start as u64 / 4 + 1)?;
    let mut out = vec![0.0; start + 1];
    let (mut above, mut here) = (0.0, 1e-300);
    let mut sum = 0.0;
    let mut k = start;
    loop {
        out[k] = here;
        if k.is_multiple_of(2) {
            sum += if k == 0 { here } else { 2.0 * here };
        }
        if k == 0 {
            break;
        }
        let below = 2.0 * k as f64 / x * here - above;
        above = here;
        here = below;
        k -= 1;
        if here.abs() > 1e200 {
            // What is so small beside it counts as nothing.
            for v in &mut out[k + 1..] {
                if *v == 0.0 {
                    // So is all that lies further up.
                    break;
                }
                *v *= 1e-200;
            }
            above *= 1e-200;
            here *= 1e-200;
            sum *= 1e-200;
        }
    }
    for v in &mut out {
        *v /= sum;
    }
    Ok(out)
}

/// `Y_n(x)` for `x` above 0: `Y_0` and `Y_1` by their sums over `J`, the
/// others upwards from there.
fn bessel_y(cx: &Cx, x: f64, n: usize) -> R<f64> {
    let j = bessel_j(cx, x, 1)?;
    let l = (x / 2.0).ln() + std::f64::consts::EULER_GAMMA;
    let (mut s0, mut s1) = (0.0, 0.0);
    let mut sign = -1.0;
    for k in 1..j.len() / 2 {
        let f = k as f64;
        s0 += sign * j[2 * k] / f;
        if let Some(v) = j.get(2 * k + 1) {
            s1 += sign * (1.0 + 2.0 * f) / (f * (1.0 + f)) * v;
        }
        sign = -sign;
    }
    let y0 = 2.0 / PI * l * j[0] - 4.0 / PI * s0;
    let y1 = -2.0 / (PI * x) * j[0] + 2.0 / PI * (l - 1.0) * j[1] - 2.0 / PI * s1;
    if n == 0 {
        return Ok(y0);
    }
    cx.eng.tick(n as u64 / 4 + 1)?;
    let (mut below, mut here) = (y0, y1);
    for k in 1..n {
        let next = 2.0 * k as f64 / x * here - below;
        below = here;
        here = next;
        if !here.is_finite() {
            return num_err();
        }
    }
    Ok(here)
}

/// `I_n(x)` by its series, all of whose terms have one sign.
fn bessel_i(cx: &Cx, x: f64, n: f64) -> R<f64> {
    if x == 0.0 {
        return Ok(f64::from(u8::from(n == 0.0)));
    }
    if x.abs() > 750.0 {
        return num_err();
    }
    let h = x.abs() / 2.0;
    let mut term = (n * h.ln() - super::special::ln_gamma(n + 1.0)).exp();
    if n <= 20.0 {
        // Exact where the logarithms would lose digits.
        term = h.powi(n as i32) / super::special::gamma(n + 1.0);
    }
    let mut sum = term;
    let mut k = 0.0;
    while term > sum * 1e-17 && k < 5000.0 {
        k += 1.0;
        term *= h * h / (k * (n + k));
        sum += term;
    }
    cx.eng.tick(k as u64 / 4 + 1)?;
    Ok(if x < 0.0 && n % 2.0 == 1.0 { -sum } else { sum })
}

/// `K_n(x)` for `x` above 0: the integral of `e^(-x cosh t) cosh(n t)`, which
/// equal steps add up to the last digit. Upwards from `K_0` and `K_1`.
fn bessel_k(cx: &Cx, x: f64, n: usize) -> R<f64> {
    let integral = |n: f64| {
        let step = (0.5 / x.sqrt()).min(1.0 / 32.0);
        let mut sum = 0.5;
        let mut t = step;
        loop {
            // cosh t - 1 without cancelling; e^-x is put back at the end.
            let s = (t / 2.0).sinh();
            let v = (-2.0 * x * s * s).exp() * (n * t).cosh();
            sum += v;
            if v < sum * 1e-18 || t > 700.0 {
                break;
            }
            t += step;
        }
        sum * step * (-x).exp()
    };
    cx.eng.tick(2000 + n as u64 / 4)?;
    let (mut below, mut here) = (integral(0.0), integral(1.0));
    if n == 0 {
        return Ok(below);
    }
    for k in 1..n {
        let next = 2.0 * k as f64 / x * here + below;
        below = here;
        here = next;
        if !here.is_finite() {
            return num_err();
        }
    }
    Ok(here)
}

fn bessel(
    cx: &mut Cx,
    a: &[Value],
    f: fn(&Cx, f64, usize) -> R<f64>,
    above_zero: bool,
) -> R<Value> {
    let (x, n) = (number(cx, &a[0])?, number(cx, &a[1])?.trunc());
    if n < 0.0 || above_zero && x <= 0.0 {
        return num_err();
    }
    if n > 100_000.0 {
        return Err(Stop::Unknown(
            "the numbers are too large for Heseb to calculate with".into(),
        ));
    }
    ok(f(cx, x, n as usize)?)
}

// ---- units

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mass,
    Length,
    Time,
    Pressure,
    Force,
    Energy,
    Power,
    Magnetism,
    Temperature,
    Volume,
    Area,
    Information,
    Speed,
}

/// The units: name, what they measure, how many of the base unit one is, and
/// whether a prefix such as `k` may stand in front (the number is the power
/// the prefix is raised to; 0 for none).
const UNITS: &[(&str, Kind, f64, i32)] = &[
    ("g", Kind::Mass, 1.0, 1),
    ("sg", Kind::Mass, 14_593.902_937_206_4, 0),
    ("lbm", Kind::Mass, 453.592_37, 0),
    ("ozm", Kind::Mass, 28.349_523_125, 0),
    ("grain", Kind::Mass, 0.064_798_91, 0),
    ("cwt", Kind::Mass, 45_359.237, 0),
    ("shweight", Kind::Mass, 45_359.237, 0),
    ("uk_cwt", Kind::Mass, 50_802.345_44, 0),
    ("lcwt", Kind::Mass, 50_802.345_44, 0),
    ("hweight", Kind::Mass, 50_802.345_44, 0),
    ("stone", Kind::Mass, 6_350.293_18, 0),
    ("ton", Kind::Mass, 907_184.74, 0),
    ("uk_ton", Kind::Mass, 1_016_046.908_8, 0),
    ("LTON", Kind::Mass, 1_016_046.908_8, 0),
    ("brton", Kind::Mass, 1_016_046.908_8, 0),
    ("m", Kind::Length, 1.0, 1),
    ("mi", Kind::Length, 1_609.344, 0),
    ("Nmi", Kind::Length, 1_852.0, 0),
    ("in", Kind::Length, 0.0254, 0),
    ("ft", Kind::Length, 0.3048, 0),
    ("yd", Kind::Length, 0.9144, 0),
    ("ang", Kind::Length, 1e-10, 1),
    ("ell", Kind::Length, 1.143, 0),
    ("ly", Kind::Length, 9.460_730_472_580_8e15, 1),
    ("parsec", Kind::Length, 3.085_677_581_281_55e16, 1),
    ("pc", Kind::Length, 3.085_677_581_281_55e16, 1),
    ("Picapt", Kind::Length, 0.0254 / 72.0, 0),
    ("Pica", Kind::Length, 0.0254 / 72.0, 0),
    ("pica", Kind::Length, 0.0254 / 6.0, 0),
    ("survey_mi", Kind::Length, 6_336_000.0 / 3_937.0, 0),
    ("yr", Kind::Time, 31_557_600.0, 0),
    ("day", Kind::Time, 86_400.0, 0),
    ("d", Kind::Time, 86_400.0, 0),
    ("hr", Kind::Time, 3_600.0, 0),
    ("mn", Kind::Time, 60.0, 0),
    ("min", Kind::Time, 60.0, 0),
    ("sec", Kind::Time, 1.0, 1),
    ("s", Kind::Time, 1.0, 1),
    ("Pa", Kind::Pressure, 1.0, 1),
    ("p", Kind::Pressure, 1.0, 1),
    ("atm", Kind::Pressure, 101_325.0, 1),
    ("at", Kind::Pressure, 101_325.0, 1),
    ("mmHg", Kind::Pressure, 133.322, 1),
    ("psi", Kind::Pressure, 6_894.757_293_168_36, 0),
    ("Torr", Kind::Pressure, 101_325.0 / 760.0, 0),
    ("N", Kind::Force, 1.0, 1),
    ("dyn", Kind::Force, 1e-5, 1),
    ("dy", Kind::Force, 1e-5, 1),
    ("lbf", Kind::Force, 4.448_221_615_260_5, 0),
    ("pond", Kind::Force, 9.806_65e-3, 1),
    ("J", Kind::Energy, 1.0, 1),
    ("e", Kind::Energy, 1e-7, 1),
    ("c", Kind::Energy, 4.184, 1),
    ("cal", Kind::Energy, 4.1868, 1),
    ("HPh", Kind::Energy, 2_684_519.537_696_17, 0),
    ("hh", Kind::Energy, 2_684_519.537_696_17, 0),
    ("Wh", Kind::Energy, 3_600.0, 1),
    ("wh", Kind::Energy, 3_600.0, 1),
    ("flb", Kind::Energy, 1.355_817_948_331_4, 0),
    ("BTU", Kind::Energy, 1_055.055_852_62, 0),
    ("btu", Kind::Energy, 1_055.055_852_62, 0),
    ("HP", Kind::Power, 745.699_871_582_27, 0),
    ("h", Kind::Power, 745.699_871_582_27, 0),
    ("PS", Kind::Power, 735.498_75, 0),
    ("W", Kind::Power, 1.0, 1),
    ("w", Kind::Power, 1.0, 1),
    ("T", Kind::Magnetism, 1.0, 1),
    ("ga", Kind::Magnetism, 1e-4, 1),
    ("C", Kind::Temperature, 1.0, 0),
    ("cel", Kind::Temperature, 1.0, 0),
    ("F", Kind::Temperature, 1.0, 0),
    ("fah", Kind::Temperature, 1.0, 0),
    ("K", Kind::Temperature, 1.0, 1),
    ("kel", Kind::Temperature, 1.0, 1),
    ("Rank", Kind::Temperature, 1.0, 0),
    ("Reau", Kind::Temperature, 1.0, 0),
    ("tsp", Kind::Volume, 4.928_921_593_75e-6, 0),
    ("tspm", Kind::Volume, 5e-6, 0),
    ("tbs", Kind::Volume, 1.478_676_478_125e-5, 0),
    ("oz", Kind::Volume, 2.957_352_956_25e-5, 0),
    ("cup", Kind::Volume, 2.365_882_365e-4, 0),
    ("pt", Kind::Volume, 4.731_764_73e-4, 0),
    ("us_pt", Kind::Volume, 4.731_764_73e-4, 0),
    ("uk_pt", Kind::Volume, 5.682_612_5e-4, 0),
    ("qt", Kind::Volume, 9.463_529_46e-4, 0),
    ("uk_qt", Kind::Volume, 1.136_522_5e-3, 0),
    ("gal", Kind::Volume, 3.785_411_784e-3, 0),
    ("uk_gal", Kind::Volume, 4.546_09e-3, 0),
    ("l", Kind::Volume, 1e-3, 1),
    ("L", Kind::Volume, 1e-3, 1),
    ("lt", Kind::Volume, 1e-3, 1),
    ("barrel", Kind::Volume, 0.158_987_294_928, 0),
    ("bushel", Kind::Volume, 0.035_239_070_166_88, 0),
    ("GRT", Kind::Volume, 2.831_684_659_2, 0),
    ("regton", Kind::Volume, 2.831_684_659_2, 0),
    ("MTON", Kind::Volume, 1.132_673_863_68, 0),
    ("uk_acre", Kind::Area, 4_046.856_422_4, 0),
    ("us_acre", Kind::Area, 4_046.872_609_874_252, 0),
    ("ar", Kind::Area, 100.0, 1),
    ("ha", Kind::Area, 10_000.0, 0),
    ("Morgen", Kind::Area, 2_500.0, 0),
    ("bit", Kind::Information, 1.0, 1),
    ("byte", Kind::Information, 8.0, 1),
    ("admkn", Kind::Speed, 0.514_773_333_333_333, 0),
    ("kn", Kind::Speed, 1_852.0 / 3_600.0, 0),
    ("m/h", Kind::Speed, 1.0 / 3_600.0, 1),
    ("m/hr", Kind::Speed, 1.0 / 3_600.0, 1),
    ("m/s", Kind::Speed, 1.0, 1),
    ("m/sec", Kind::Speed, 1.0, 1),
    ("mph", Kind::Speed, 0.447_04, 0),
];

/// Lengths that also measure areas and volumes, as in `ft2`, `ft^2`, `m3`.
const RAISED: &[&str] = &[
    "ang", "ft", "in", "ly", "m", "mi", "Nmi", "Picapt", "Pica", "yd",
];

const PREFIXES: &[(&str, f64)] = &[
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
    ("e", 1e1),
    ("d", 1e-1),
    ("c", 1e-2),
    ("m", 1e-3),
    ("u", 1e-6),
    ("n", 1e-9),
    ("p", 1e-12),
    ("f", 1e-15),
    ("a", 1e-18),
    ("z", 1e-21),
    ("y", 1e-24),
];

const BINARY: &[(&str, i32)] = &[
    ("ki", 10),
    ("Mi", 20),
    ("Gi", 30),
    ("Ti", 40),
    ("Pi", 50),
    ("Ei", 60),
    ("Zi", 70),
    ("Yi", 80),
];

fn plain_unit(s: &str) -> Option<(Kind, f64, i32, &'static str)> {
    if let Some((n, k, f, p)) = UNITS.iter().find(|u| u.0 == s) {
        return Some((*k, *f, *p, n));
    }
    let (body, power) = if let Some(b) = s.strip_suffix('2') {
        (b, 2)
    } else {
        (s.strip_suffix('3')?, 3)
    };
    let body = body.strip_suffix('^').unwrap_or(body);
    if !RAISED.contains(&body) {
        return None;
    }
    let (n, _, f, _) = UNITS.iter().find(|u| u.0 == body)?;
    let kind = if power == 2 { Kind::Area } else { Kind::Volume };
    let prefixed = if matches!(body, "m" | "ang") {
        power
    } else {
        0
    };
    Some((kind, f.powi(power), prefixed, n))
}

/// What a unit measures, how many of the base unit it is, and its name
/// without a prefix.
fn unit(s: &str) -> Option<(Kind, f64, &'static str)> {
    if let Some((k, f, _, n)) = plain_unit(s) {
        return Some((k, f, n));
    }
    for (p, power) in BINARY {
        if let Some((Kind::Information, f, _, n)) = s.strip_prefix(p).and_then(plain_unit) {
            return Some((Kind::Information, f * 2f64.powi(*power), n));
        }
    }
    for (p, by) in PREFIXES {
        if let Some((k, f, power, n)) = s.strip_prefix(p).and_then(plain_unit) {
            if power > 0 {
                return Some((k, f * by.powi(power), n));
            }
        }
    }
    None
}

fn convert(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let x = number(cx, &a[0])?;
    let (from, to) = (cx.text(&a[1])?, cx.text(&a[2])?);
    // What these are worth was measured anew more than once, and which of
    // the values Excel uses is not known for sure.
    for s in [&from, &to] {
        let bare = PREFIXES
            .iter()
            .filter_map(|(p, _)| s.strip_prefix(p))
            .chain([s.as_str()])
            .any(|u| matches!(u, "u" | "eV" | "ev"));
        if bare && plain_unit(s).is_none() {
            return Err(Stop::Unknown(format!(
                "Heseb does not know the value Excel uses for the unit \"{s}\""
            )));
        }
    }
    let (Some((k1, f1, n1)), Some((k2, f2, n2))) = (unit(&from), unit(&to)) else {
        return Err(ErrKind::NA.into());
    };
    if k1 != k2 {
        return Err(ErrKind::NA.into());
    }
    if k1 != Kind::Temperature {
        return ok(if f1 == f2 { x } else { x * f1 / f2 });
    }
    if n1 == n2 {
        return ok(x * f1 / f2);
    }
    let kelvin = match n1 {
        "C" | "cel" => x + 273.15,
        "F" | "fah" => (x + 459.67) / 1.8,
        "Rank" => x / 1.8,
        "Reau" => x * 1.25 + 273.15,
        _ => x * f1,
    };
    ok(match n2 {
        "C" | "cel" => super::math::round_half(kelvin - 273.15, 10),
        "F" | "fah" => super::math::round_half(kelvin * 1.8 - 459.67, 10),
        "Rank" => kelvin * 1.8,
        "Reau" => (kelvin - 273.15) / 1.25,
        _ => kelvin / f2,
    })
}

macro_rules! im {
    ($name:literal, |$c:ident| $body:expr) => {
        func($name, 1, 1, ALL, |cx, a| {
            complex_to_complex(cx, a, |$c| $body)
        })
    };
}

macro_rules! im_num {
    ($name:literal, |$c:ident| $body:expr) => {
        func($name, 1, 1, ALL, |cx, a| {
            let ($c, _) = read_complex(cx, &a[0])?;
            let r: Result<f64, ErrKind> = $body;
            ok(r?)
        })
    };
}

pub const FUNCS: &[FuncDef] = &[
    func("BIN2DEC", 1, 1, ALL, |cx, a| to_decimal(cx, a, 2)),
    func("OCT2DEC", 1, 1, ALL, |cx, a| to_decimal(cx, a, 8)),
    func("HEX2DEC", 1, 1, ALL, |cx, a| to_decimal(cx, a, 16)),
    func("DEC2BIN", 1, 2, ALL, |cx, a| from_decimal(cx, a, 2)),
    func("DEC2OCT", 1, 2, ALL, |cx, a| from_decimal(cx, a, 8)),
    func("DEC2HEX", 1, 2, ALL, |cx, a| from_decimal(cx, a, 16)),
    func("BIN2OCT", 1, 2, ALL, |cx, a| between(cx, a, 2, 8)),
    func("BIN2HEX", 1, 2, ALL, |cx, a| between(cx, a, 2, 16)),
    func("OCT2BIN", 1, 2, ALL, |cx, a| between(cx, a, 8, 2)),
    func("OCT2HEX", 1, 2, ALL, |cx, a| between(cx, a, 8, 16)),
    func("HEX2BIN", 1, 2, ALL, |cx, a| between(cx, a, 16, 2)),
    func("HEX2OCT", 1, 2, ALL, |cx, a| between(cx, a, 16, 8)),
    func("BITLSHIFT", 2, 2, ALL, |cx, a| shift(cx, a, true)),
    func("BITRSHIFT", 2, 2, ALL, |cx, a| shift(cx, a, false)),
    func("COMPLEX", 2, 3, ALL, |cx, a| {
        let c = complex(number(cx, &a[0])?, number(cx, &a[1])?);
        let letter = match a.get(2) {
            Some(Value::Empty) | None => 'i',
            Some(v) => match cx.text(v)?.as_str() {
                "i" => 'i',
                "j" => 'j',
                _ => return Err(ErrKind::Value.into()),
            },
        };
        write_complex(c, letter)
    }),
    im_num!("IMREAL", |c| Ok(c.re)),
    im_num!("IMAGINARY", |c| Ok(c.im)),
    im_num!("IMABS", |c| Ok(c.abs())),
    im_num!("IMARGUMENT", |c| if c.re == 0.0 && c.im == 0.0 {
        Err(ErrKind::Div0)
    } else {
        Ok(c.arg())
    }),
    im!("IMCONJUGATE", |c| Ok(complex(c.re, -c.im))),
    im!("IMEXP", |c| Ok(c.exp())),
    im!("IMLN", |c| c.ln()),
    im!("IMLOG10", |c| {
        let l = c.ln()?;
        Ok(complex(
            l.re / std::f64::consts::LN_10,
            l.im / std::f64::consts::LN_10,
        ))
    }),
    im!("IMLOG2", |c| {
        let l = c.ln()?;
        Ok(complex(
            l.re / std::f64::consts::LN_2,
            l.im / std::f64::consts::LN_2,
        ))
    }),
    im!("IMSQRT", |c| {
        let (r, t) = (c.abs().sqrt(), c.arg() / 2.0);
        Ok(complex(r * t.cos(), r * t.sin()))
    }),
    im!("IMSIN", |c| Ok(c.sin())),
    im!("IMCOS", |c| Ok(c.cos())),
    im!("IMTAN", |c| c.sin().over(c.cos())),
    im!("IMCOT", |c| c.cos().over(c.sin())),
    im!("IMSEC", |c| Complex::ONE.over(c.cos())),
    im!("IMCSC", |c| Complex::ONE.over(c.sin())),
    im!("IMSINH", |c| Ok(c.sinh())),
    im!("IMCOSH", |c| Ok(c.cosh())),
    im!("IMSECH", |c| Complex::ONE.over(c.cosh())),
    im!("IMCSCH", |c| Complex::ONE.over(c.sinh())),
    func("IMDIV", 2, 2, ALL, |cx, a| {
        complex_pair(cx, a, Complex::over)
    }),
    func("IMSUB", 2, 2, ALL, |cx, a| {
        complex_pair(cx, a, |x, y| Ok(complex(x.re - y.re, x.im - y.im)))
    }),
    func("IMSUM", 1, MANY, NONE, |cx, a| {
        complex_fold(cx, a, complex(0.0, 0.0), Complex::plus)
    }),
    func("IMPRODUCT", 1, MANY, NONE, |cx, a| {
        complex_fold(cx, a, Complex::ONE, Complex::times)
    }),
    func("IMPOWER", 2, 2, ALL, complex_power),
    func("BESSELJ", 2, 2, ALL, |cx, a| {
        bessel(
            cx,
            a,
            |cx, x, n| {
                if x == 0.0 {
                    return Ok(f64::from(u8::from(n == 0)));
                }
                let j = bessel_j(cx, x.abs(), n)?[n];
                Ok(if x < 0.0 && n % 2 == 1 { -j } else { j })
            },
            false,
        )
    }),
    func("BESSELY", 2, 2, ALL, |cx, a| bessel(cx, a, bessel_y, true)),
    func("BESSELI", 2, 2, ALL, |cx, a| {
        bessel(cx, a, |cx, x, n| bessel_i(cx, x, n as f64), false)
    }),
    func("BESSELK", 2, 2, ALL, |cx, a| bessel(cx, a, bessel_k, true)),
    func("CONVERT", 3, 3, ALL, convert),
];
