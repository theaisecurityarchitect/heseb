//! Arithmetic, rounding, trigonometry, conditional sums and matrices.

use std::sync::Arc;

use super::criteria::Criteria;
use super::{ALL, EVEN, FuncDef, MANY, NONE, filled, func, func_a, func_e};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{MAX_ARRAY_CELLS, R, Stop};
use crate::formula::eval::{Cx, finite, power};
use crate::formula::value::{AreaRef, Array, Value, cut, whole};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

/// Excel gives no sine and the like of an angle of 2^27 and more.
fn angle(x: f64) -> Result<f64, ErrKind> {
    if x.abs() < 134_217_728.0 {
        Ok(x)
    } else {
        Err(ErrKind::Num)
    }
}

macro_rules! num1 {
    ($name:literal, |$x:ident| $body:expr) => {
        func($name, 1, 1, ALL, |cx, a| {
            let $x = cx.num(&a[0])?;
            let r: Result<f64, ErrKind> = $body;
            ok(r?)
        })
    };
}

/// Rounds half away from zero at fifteen digits, as Excel does: 1.005 to two
/// places gives 1.01 although the binary number is a little below.
pub fn round_half(x: f64, digits: i32) -> f64 {
    decimal(x, digits, |rest, half| rest >= half)
}

fn round_down(x: f64, digits: i32) -> f64 {
    decimal(half_up(x), digits, |_, _| false)
}

fn round_up(x: f64, digits: i32) -> f64 {
    decimal(half_up(x), digits, |rest, _| rest > 0)
}

/// Of a number with fifteen digits before its point and a half behind it, the
/// next one away from zero. `ROUND` alone takes the even one.
fn half_up(x: f64) -> f64 {
    if x.abs() >= 1e14 && x.fract().abs() == 0.5 {
        x + x.fract()
    } else {
        x
    }
}

/// Rounds a number to a place behind the point, or before it. Excel takes the
/// fifteen digits that it shows and rounds those, so that 1.005 is the number
/// it looks like. `up` tells from what is cut off, and the half of the last
/// place kept, whether that place grows.
fn decimal(x: f64, digits: i32, up: impl Fn(u64, u64) -> bool) -> f64 {
    if x == 0.0 || !x.is_finite() || digits >= 0 && x.fract() == 0.0 && x.abs() < 1e15 {
        return x;
    }
    let text = format!("{:.14e}", x.abs());
    let Some((figures, exp)) = text.split_once('e') else {
        return x;
    };
    let (Ok(m), Ok(exp)) = (figures.replace('.', "").parse::<u64>(), exp.parse::<i32>()) else {
        return x;
    };
    // The places of these digits that are cut off.
    let cut = 14 - exp - digits.clamp(-400, 400);
    let out = if cut <= 0 {
        text.parse().unwrap_or(x)
    } else {
        // Of fifteen digits nothing is left behind the sixteenth place.
        let place = 10u64.pow(cut.min(17) as u32);
        let kept = m / place + u64::from(up(m % place, place / 2));
        if kept == 0 {
            0.0
        } else {
            format!("{kept}e{}", cut + exp - 14).parse().unwrap_or(x)
        }
    };
    if x < 0.0 { -out } else { out }
}

/// The digits behind the point, for `ROUND` with those that nearly are more.
fn digits(cx: &Cx, v: Option<&Value>) -> R<i32> {
    match v {
        Some(v) => {
            let n = cx.num(v)?.trunc();
            if n == 2_147_483_648.0 {
                return Err(super::open_question("for this one number of digits"));
            }
            Ok(n.clamp(-400.0, 400.0) as i32)
        }
        None => Ok(0),
    }
}

/// A multiple of `sig`, towards the ceiling or the floor.
fn multiple(x: f64, sig: f64, up: bool) -> f64 {
    let q = sig15(x / sig);
    let q = if up { q.ceil() } else { q.floor() };
    sig15(q * sig)
}

/// A number cut to the fifteen digits Excel keeps, so that a multiple of
/// 0.1 is the decimal number it looks like.
pub fn sig15(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    format!("{x:.14e}").parse().unwrap_or(x)
}

fn fact(n: f64) -> Result<f64, ErrKind> {
    if n < 0.0 || n > 170.0 {
        return Err(ErrKind::Num);
    }
    Ok((1..=n as u64).fold(1.0, |acc, k| acc * k as f64))
}

/// A number of things, cut to a whole one. Excel counts no further than 32
/// bits go.
pub fn things(n: f64) -> Result<f64, ErrKind> {
    let n = n.trunc();
    if n >= 2_147_483_647.0 {
        return Err(ErrKind::Num);
    }
    Ok(n)
}

fn combin(n: f64, k: f64) -> Result<f64, ErrKind> {
    let (n, k) = (things(n)?, things(k)?);
    if n < 0.0 || k < 0.0 || k > n {
        return Err(ErrKind::Num);
    }
    let k = k.min(n - k);
    let mut r = 1.0;
    let mut i = 0.0;
    while i < k {
        let next = r * (n - i);
        r = if next.is_finite() {
            next / (i + 1.0)
        } else {
            r / (i + 1.0) * (n - i)
        };
        i += 1.0;
        // It only grows, and soon no number can hold it.
        if i > 1e6 || !r.is_finite() {
            return Err(ErrKind::Num);
        }
    }
    Ok(r.round())
}

fn gcd(mut a: f64, mut b: f64) -> f64 {
    while b > 0.0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// The grids of several arguments, cut to one common window. All must have
/// the same size. Whole columns are cut down to the rows in use; the second
/// part of the result is how many cells of each argument lie outside, which
/// are empty.
pub fn aligned(cx: &Cx, args: &[&Value]) -> R<(Vec<Arc<Array>>, u64)> {
    let repeated = args.iter().map(|v| match v {
        Value::Array(a) if a.more > 0 => a.height().saturating_mul(a.cols),
        _ => 0,
    });
    cx.room(repeated.fold(0, usize::saturating_add))?;
    let mut whole = Vec::with_capacity(args.len());
    for v in args {
        whole.push(match v {
            Value::Array(a) => Value::Array(cx.whole(Arc::clone(a))?),
            v => (*v).clone(),
        });
    }
    let all: Vec<&Value> = whole.iter().collect();
    aligned_long(cx, &all).map(|(grids, outside, _)| (grids, outside))
}

/// The same, where the rows outside may also be like the last row of each
/// grid: so many of them, if this third part is not 0.
fn aligned_long(cx: &Cx, args: &[&Value]) -> R<(Vec<Arc<Array>>, u64, usize)> {
    let dims = |v: &Value| -> R<(u64, u64)> {
        Ok(match v {
            Value::Ref(a) => (u64::from(a.range.rows()), u64::from(a.range.cols())),
            Value::Array(a) => (a.height() as u64, a.cols as u64),
            Value::Refs(_) | Value::Lambda(_) => return Err(ErrKind::Value.into()),
            _ => (1, 1),
        })
    };
    let Some(first) = args.first() else {
        return Ok((Vec::new(), 0, 0));
    };
    let full = dims(first)?;
    let (mut rows, mut cols) = (1usize, 1usize);
    let mut repeats = false;
    for v in args {
        if dims(v)? != full {
            return Err(ErrKind::Value.into());
        }
        let (r, c) = match v {
            Value::Ref(a) => cx.eng.extent(*a),
            Value::Array(a) => (a.rows, a.cols),
            _ => (1, 1),
        };
        rows = rows.max(r);
        cols = cols.max(c);
        repeats |= matches!(v, Value::Array(a) if a.more > 0);
    }
    if repeats {
        rows = (rows + 1).min(full.0 as usize);
    }
    cx.room(rows.saturating_mul(cols).saturating_mul(args.len()))?;
    let mut out = Vec::with_capacity(args.len());
    for v in args {
        out.push(match v {
            Value::Ref(a) => Arc::new(cx.eng.dense(*a, rows, cols)?),
            Value::Array(a) if a.rows < rows => cx.stretch(a, rows)?,
            other => cx.long(other)?,
        });
    }
    let outside = (full.0 * full.1).saturating_sub((rows * cols) as u64);
    let like_last = if repeats { full.0 as usize - rows } else { 0 };
    Ok((out, outside, like_last))
}

/// The range of the same size as `like` that starts where `v` starts, as
/// `SUMIF` reads its third argument.
pub fn resized(v: &Value, like: &Value) -> Value {
    match (v, like) {
        (Value::Ref(a), Value::Ref(l)) => {
            let mut range = a.range;
            range.r2 = range
                .r1
                .saturating_add(l.range.rows() - 1)
                .min(crate::addr::MAX_ROWS - 1);
            range.c2 = range
                .c1
                .saturating_add(l.range.cols() - 1)
                .min(crate::addr::MAX_COLS - 1);
            Value::Ref(AreaRef {
                sheet: a.sheet,
                range,
            })
        }
        _ => v.clone(),
    }
}

/// The cells of `values` at the places where every condition holds, and how
/// many places hold in all, counting the empty cells beyond the used part.
pub fn matching(cx: &Cx, values: Option<&Value>, pairs: &[Value]) -> R<(Vec<Value>, u64)> {
    if pairs.len() % 2 != 0 {
        return Err(ErrKind::Value.into());
    }
    let mut ranges: Vec<&Value> = Vec::new();
    let mut crits = Vec::new();
    for v in pairs.iter().step_by(2).chain(values) {
        if let Value::Err(e) = v {
            return Err((*e).into());
        }
    }
    for pair in pairs.chunks(2) {
        ranges.push(&pair[0]);
        crits.push(Criteria::new(&cx.scalar(&pair[1])?));
    }
    if let Some(v) = values {
        ranges.push(v);
    }
    let (grids, outside) = aligned(cx, &ranges)?;
    let n = grids.first().map_or(0, |g| g.data.len());
    cx.eng.tick((n * crits.len()) as u64)?;
    let mut out = Vec::new();
    let mut count = 0u64;
    for i in 0..n {
        let mut work = 0;
        let fits = crits
            .iter()
            .enumerate()
            .all(|(k, c)| c.matches_counted(&grids[k].data[i], &mut work));
        cx.eng.tick(work)?;
        if fits {
            count += 1;
            if values.is_some() {
                out.push(grids[crits.len()].data[i].clone());
            }
        }
    }
    if outside > 0 && crits.iter().all(|c| c.matches(&Value::Empty)) {
        count += outside;
    }
    Ok((out, count))
}

fn sum_values(vals: &[Value]) -> R<f64> {
    let mut s = 0.0;
    for v in vals {
        match v {
            Value::Num(n) => s += n,
            Value::Err(e) => return Err((*e).into()),
            _ => {}
        }
    }
    Ok(s)
}

fn matrix(cx: &Cx, v: &Value) -> R<(usize, usize, Vec<f64>)> {
    let a = cx.array(v)?;
    let mut data = Vec::with_capacity(a.data.len());
    for x in &a.data {
        match x {
            Value::Num(n) => data.push(*n),
            Value::Err(e) => return Err((*e).into()),
            _ => return Err(ErrKind::Value.into()),
        }
    }
    Ok((a.rows, a.cols, data))
}

fn from_matrix(rows: usize, cols: usize, data: Vec<f64>) -> Value {
    Array {
        rows,
        cols,
        data: data
            .into_iter()
            .map(|n| {
                if n.is_finite() {
                    Value::Num(n)
                } else {
                    Value::Err(ErrKind::Num)
                }
            })
            .collect(),
        more: 0,
    }
    .into_value()
}

/// Solves by elimination. Gives the determinant and, if asked, the inverse.
fn eliminate(n: usize, mut m: Vec<f64>, want_inverse: bool) -> (f64, Option<Vec<f64>>) {
    let mut inv: Vec<f64> = (0..n * n)
        .map(|i| if i / n == i % n { 1.0 } else { 0.0 })
        .collect();
    let mut det = 1.0;
    for col in 0..n {
        let mut pivot = col;
        for r in col + 1..n {
            if m[r * n + col].abs() > m[pivot * n + col].abs() {
                pivot = r;
            }
        }
        if m[pivot * n + col].abs() < 1e-300 {
            return (0.0, None);
        }
        if pivot != col {
            for k in 0..n {
                m.swap(pivot * n + k, col * n + k);
                inv.swap(pivot * n + k, col * n + k);
            }
            det = -det;
        }
        let p = m[col * n + col];
        det *= p;
        for k in 0..n {
            m[col * n + k] /= p;
            inv[col * n + k] /= p;
        }
        for r in 0..n {
            if r != col {
                let factor = m[r * n + col];
                if factor != 0.0 {
                    for k in 0..n {
                        m[r * n + k] -= factor * m[col * n + k];
                        inv[r * n + k] -= factor * inv[col * n + k];
                    }
                }
            }
        }
    }
    (det, want_inverse.then_some(inv))
}

/// Whether a cell is itself a subtotal. Subtotals leave such cells out, so
/// that totals of totals do not count twice.
fn is_subtotal(
    eng: &crate::formula::engine::Engine,
    sheet: &crate::formula::engine::SheetData,
    row: u32,
    col: u32,
) -> bool {
    sheet
        .slot(row, col)
        .and_then(|s| s.formula)
        .is_some_and(|f| {
            matches!(
                eng.formulas[f as usize].expr.unparen(),
                crate::formula::ast::Expr::Call(n, _) if n == "SUBTOTAL" || n == "AGGREGATE"
            )
        })
}

/// What `SUBTOTAL` and `AGGREGATE` calculate, by number.
fn aggregate_by(code: i64, nums: &mut [f64]) -> Result<f64, ErrKind> {
    let n = nums.len() as f64;
    let mean = || nums.iter().sum::<f64>() / n;
    let ss = |m: f64| nums.iter().map(|x| (x - m).powi(2)).sum::<f64>();
    match code {
        1 => {
            if nums.is_empty() {
                Err(ErrKind::Div0)
            } else {
                Ok(mean())
            }
        }
        2 | 3 => Ok(n),
        4 => Ok(nums
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
            .max(if nums.is_empty() {
                0.0
            } else {
                f64::NEG_INFINITY
            })),
        5 => Ok(nums
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min)
            .min(if nums.is_empty() { 0.0 } else { f64::INFINITY })),
        6 => Ok(nums.iter().product()),
        7 | 10 => {
            if nums.len() < 2 {
                return Err(ErrKind::Div0);
            }
            let v = ss(mean()) / (n - 1.0);
            Ok(if code == 7 { v.sqrt() } else { v })
        }
        8 | 11 => {
            if nums.is_empty() {
                return Err(ErrKind::Div0);
            }
            let v = ss(mean()) / n;
            Ok(if code == 8 { v.sqrt() } else { v })
        }
        9 => Ok(nums.iter().sum()),
        12 => {
            if nums.is_empty() {
                return Err(ErrKind::Num);
            }
            nums.sort_by(f64::total_cmp);
            let mid = nums.len() / 2;
            Ok(if nums.len() % 2 == 1 {
                nums[mid]
            } else {
                (nums[mid - 1] + nums[mid]) / 2.0
            })
        }
        _ => Err(ErrKind::Value),
    }
}

pub const FUNCS: &[FuncDef] = &[
    func("SUM", 1, MANY, NONE, |cx, a| {
        ok(cx.numbers(a)?.iter().sum())
    }),
    func("PRODUCT", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers(a)?;
        ok(if n.is_empty() {
            0.0
        } else {
            n.iter().product()
        })
    }),
    func("SUMSQ", 1, MANY, NONE, |cx, a| {
        ok(cx.numbers(a)?.iter().map(|x| x * x).sum())
    }),
    num1!("ABS", |x| Ok(x.abs())),
    num1!("SIGN", |x| Ok(if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    })),
    num1!("SQRT", |x| if x < 0.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.sqrt())
    }),
    num1!("SQRTPI", |x| if x < 0.0 {
        Err(ErrKind::Num)
    } else {
        Ok((x * std::f64::consts::PI).sqrt())
    }),
    num1!("EXP", |x| Ok(x.exp())),
    num1!("LN", |x| if x <= 0.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.ln())
    }),
    num1!("LOG10", |x| if x <= 0.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.log10())
    }),
    num1!("INT", |x| Ok(sig15(half_up(x)).floor())),
    num1!("SIN", |x| angle(x).map(f64::sin)),
    num1!("COS", |x| angle(x).map(f64::cos)),
    num1!("TAN", |x| angle(x).map(f64::tan)),
    num1!("ASIN", |x| if x.abs() > 1.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.asin())
    }),
    num1!("ACOS", |x| if x.abs() > 1.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.acos())
    }),
    num1!("ATAN", |x| Ok(x.atan())),
    num1!("SINH", |x| Ok(x.sinh())),
    num1!("COSH", |x| Ok(x.cosh())),
    num1!("TANH", |x| Ok(x.tanh())),
    num1!("ASINH", |x| Ok(x.asinh())),
    num1!("ACOSH", |x| if x < 1.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.acosh())
    }),
    num1!("ATANH", |x| if x.abs() >= 1.0 {
        Err(ErrKind::Num)
    } else {
        Ok(x.atanh())
    }),
    num1!("COT", |x| if angle(x)?.tan() == 0.0 {
        Err(ErrKind::Div0)
    } else {
        Ok(1.0 / x.tan())
    }),
    num1!("SEC", |x| Ok(1.0 / angle(x)?.cos())),
    num1!("CSC", |x| if angle(x)?.sin() == 0.0 {
        Err(ErrKind::Div0)
    } else {
        Ok(1.0 / x.sin())
    }),
    num1!("COTH", |x| if x == 0.0 {
        Err(ErrKind::Div0)
    } else {
        Ok(1.0 / x.tanh())
    }),
    num1!("SECH", |x| Ok(1.0 / x.cosh())),
    num1!("CSCH", |x| if x == 0.0 {
        Err(ErrKind::Div0)
    } else {
        Ok(1.0 / x.sinh())
    }),
    num1!("ACOTH", |x| if x.abs() <= 1.0 {
        Err(ErrKind::Num)
    } else {
        Ok((1.0 / x).atanh())
    }),
    num1!("ACOT", |x| Ok(std::f64::consts::FRAC_PI_2 - x.atan())),
    num1!("DEGREES", |x| Ok(x.to_degrees())),
    num1!("RADIANS", |x| Ok(x.to_radians())),
    num1!("FACT", |x| fact(if x < 0.0 { x } else { whole(x) })),
    num1!("FACTDOUBLE", |x| {
        let n = x.trunc();
        if n < -1.0 || n > 300.0 {
            Err(ErrKind::Num)
        } else {
            let mut r = 1.0;
            let mut k = n;
            while k > 1.0 {
                r *= k;
                k -= 2.0;
            }
            Ok(r)
        }
    }),
    num1!("EVEN", |x| Ok({
        let r = (x.abs() / 2.0).ceil() * 2.0;
        if x < 0.0 { -r } else { r }
    })),
    num1!("ODD", |x| Ok({
        let a = x.abs().ceil();
        let r = if a % 2.0 == 0.0 { a + 1.0 } else { a };
        if x < 0.0 { -r } else { r }
    })),
    func("PI", 0, 0, ALL, |_, _| Ok(Value::Num(std::f64::consts::PI))),
    func("POWER", 2, 2, ALL, |cx, a| {
        ok(power(cx.num(&a[0])?, cx.num(&a[1])?)?)
    }),
    func("ATAN2", 2, 2, ALL, |cx, a| {
        let (x, y) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if x == 0.0 && y == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(y.atan2(x))
    }),
    func("LOG", 1, 2, ALL, |cx, a| {
        let x = cx.num(&a[0])?;
        let base = match a.get(1) {
            Some(b) => cx.num(b)?,
            None => 10.0,
        };
        if x <= 0.0 || base <= 0.0 {
            return Err(ErrKind::Num.into());
        }
        if base == 1.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(x.ln() / base.ln())
    }),
    func("MOD", 2, 2, ALL, |cx, a| {
        let (x, y) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if y == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        // So far goes Excel.
        if (x / y).abs() >= 1.1259e12 {
            return Err(ErrKind::Num.into());
        }
        // What is really left, also where a tenth is not quite a tenth, with
        // the sign of the divisor.
        let r = x % y;
        ok(if r != 0.0 && (r < 0.0) != (y < 0.0) {
            r + y
        } else {
            r
        })
    }),
    func("QUOTIENT", 2, 2, ALL, |cx, a| {
        let (x, y) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if y == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        ok((x / y).trunc())
    }),
    func("ROUND", 2, 2, ALL, |cx, a| {
        if cx.num(&a[1])? >= 2_147_483_647.0 {
            return ok(0.0);
        }
        let d = Value::Num(cut(cx.num(&a[1])?));
        let (x, d) = (cx.num(&a[0])?, digits(cx, Some(&d))?);
        // So far before the point nothing is left.
        ok(if d < -308 { 0.0 } else { round_half(x, d) })
    }),
    func("ROUNDUP", 2, 2, ALL, |cx, a| {
        ok(round_up(cx.num(&a[0])?, digits(cx, a.get(1))?))
    }),
    func("ROUNDDOWN", 2, 2, ALL, |cx, a| {
        ok(round_down(cx.num(&a[0])?, digits(cx, a.get(1))?))
    }),
    func("TRUNC", 1, 2, ALL, |cx, a| {
        ok(round_down(cx.num(&a[0])?, digits(cx, a.get(1))?))
    }),
    func("MROUND", 2, 2, ALL, |cx, a| {
        let (x, m) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if m == 0.0 {
            return ok(0.0);
        }
        if (x < 0.0) != (m < 0.0) && x != 0.0 {
            return Err(ErrKind::Num.into());
        }
        let n = x / m;
        ok(m * if n.abs() > 1e12 {
            n.round()
        } else {
            round_half(n, 0)
        })
    }),
    func("CEILING", 2, 2, ALL, |cx, a| {
        let (x, s) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if s == 0.0 || x == 0.0 {
            return ok(0.0);
        }
        if x > 0.0 && s < 0.0 {
            return Err(ErrKind::Num.into());
        }
        ok(multiple(x, s, true))
    }),
    func("FLOOR", 2, 2, ALL, |cx, a| {
        let (x, s) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if x == 0.0 {
            return ok(0.0);
        }
        if s == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        if x > 0.0 && s < 0.0 {
            return Err(ErrKind::Num.into());
        }
        ok(multiple(x, s, false))
    }),
    func("CEILING.MATH", 1, 3, ALL, |cx, a| {
        let x = cx.num(&a[0])?;
        let s = match a.get(1) {
            Some(v) => cx.num(v)?.abs(),
            None => 1.0,
        };
        let mode = match a.get(2) {
            Some(v) => cx.num(v)? != 0.0,
            None => false,
        };
        if s == 0.0 {
            return ok(0.0);
        }
        ok(if x < 0.0 && mode {
            -multiple(-x, s, true)
        } else {
            multiple(x, s, true)
        })
    }),
    func("FLOOR.MATH", 1, 3, ALL, |cx, a| {
        let x = cx.num(&a[0])?;
        let s = match a.get(1) {
            Some(v) => cx.num(v)?.abs(),
            None => 1.0,
        };
        let mode = match a.get(2) {
            Some(v) => cx.num(v)? != 0.0,
            None => false,
        };
        if s == 0.0 {
            return ok(0.0);
        }
        ok(if x < 0.0 && mode {
            -multiple(-x, s, false)
        } else {
            multiple(x, s, false)
        })
    }),
    func("CEILING.PRECISE", 1, 2, ALL, ceiling_precise),
    func("ISO.CEILING", 1, 2, ALL, ceiling_precise),
    func("ECMA.CEILING", 2, 2, ALL, |cx, a| {
        cx.call_function("CEILING", a)
    }),
    func("FLOOR.PRECISE", 1, 2, ALL, |cx, a| {
        let x = cx.num(&a[0])?;
        let s = match a.get(1) {
            Some(v) => cx.num(v)?.abs(),
            None => 1.0,
        };
        ok(if s == 0.0 { 0.0 } else { multiple(x, s, false) })
    }),
    func("COMBIN", 2, 2, ALL, |cx, a| {
        ok(combin(cx.num(&a[0])?, cx.num(&a[1])?)?)
    }),
    func("COMBINA", 2, 2, ALL, |cx, a| {
        let (n, k) = (things(cx.num(&a[0])?)?, things(cx.num(&a[1])?)?);
        if n < 0.0 || k < 0.0 {
            return Err(ErrKind::Num.into());
        }
        if n == 0.0 && k == 0.0 {
            return ok(1.0);
        }
        ok(combin(n + k - 1.0, k)?)
    }),
    func("PERMUT", 2, 2, ALL, |cx, a| {
        let (n, k) = (things(cx.num(&a[0])?)?, things(cx.num(&a[1])?)?);
        if n < 0.0 || k < 0.0 || k > n {
            return Err(ErrKind::Num.into());
        }
        let mut r = 1.0;
        let mut i = 0.0;
        while i < k {
            r *= n - i;
            i += 1.0;
            if !f64::is_finite(r) {
                return Err(ErrKind::Num.into());
            }
        }
        ok(r)
    }),
    func("GCD", 1, MANY, NONE, |cx, a| {
        let mut g = 0.0;
        for n in counted(cx, a)? {
            let n = n.trunc();
            if n < 0.0 || n > 9_007_199_254_740_992.0 {
                return Err(ErrKind::Num.into());
            }
            g = gcd(g, n);
        }
        ok(g)
    }),
    func("LCM", 1, MANY, NONE, |cx, a| {
        let mut l = 1.0;
        for n in counted(cx, a)? {
            let n = n.trunc();
            if n < 0.0 || n > 9_007_199_254_740_992.0 {
                return Err(ErrKind::Num.into());
            }
            if n == 0.0 {
                return ok(0.0);
            }
            l = l / gcd(l, n) * n;
            if l > 9_007_199_254_740_992.0 {
                return Err(ErrKind::Num.into());
            }
        }
        ok(l)
    }),
    func("MULTINOMIAL", 1, MANY, NONE, |cx, a| {
        let nums = counted(cx, a)?;
        let mut total = 0.0;
        let mut r = 1.0;
        for n in nums {
            let n = n.trunc();
            total += n;
            // It is made of factorials.
            if n < 0.0 || total > 170.0 {
                return Err(ErrKind::Num.into());
            }
            r *= combin(total, n)?;
            if !f64::is_finite(r) {
                return Err(ErrKind::Num.into());
            }
        }
        ok(r)
    }),
    func("SUMPRODUCT", 1, MANY, NONE, |cx, a| {
        filled(cx, a)?;
        let refs: Vec<&Value> = a.iter().collect();
        let (grids, _, like_last) = aligned_long(cx, &refs)?;
        let n = grids.first().map_or(0, |g| g.rows * g.cols);
        let cols = grids.first().map_or(1, |g| g.cols);
        cx.eng.tick((n * grids.len()) as u64 / 2 + 1)?;
        let mut sum = 0.0;
        for i in 0..n {
            let mut p = 1.0;
            for g in &grids {
                match &g.data[i] {
                    Value::Num(x) => p *= x,
                    Value::Err(e) => return Err((*e).into()),
                    _ => p = 0.0,
                }
            }
            sum += p;
            if i + cols >= n {
                sum += p * like_last as f64;
            }
        }
        ok(sum)
    }),
    func("SUMX2MY2", 2, 2, NONE, |cx, a| {
        pairwise(cx, a, |x, y| x * x - y * y)
    }),
    func("SUMX2PY2", 2, 2, NONE, |cx, a| {
        pairwise(cx, a, |x, y| x * x + y * y)
    }),
    func("SUMXMY2", 2, 2, NONE, |cx, a| {
        pairwise(cx, a, |x, y| (x - y) * (x - y))
    }),
    func_e("SUMIF", 2, 3, 0b010, |cx, a| {
        let values = match a.get(2) {
            Some(v) if !matches!(v, Value::Empty) => resized(v, &a[0]),
            _ => a[0].clone(),
        };
        let (vals, _) = matching(cx, Some(&values), &a[..2])?;
        ok(sum_values(&vals)?)
    }),
    func_e("SUMIFS", 3, MANY, EVEN, |cx, a| {
        let (vals, _) = matching(cx, Some(&a[0]), &a[1..])?;
        ok(sum_values(&vals)?)
    }),
    func("SUBTOTAL", 2, MANY, NONE, |cx, a| {
        let code = cx.int(&a[0])?;
        // 101 to 111 also leave out rows hidden by hand. Rows hidden by a
        // filter are always left out.
        let (code, by_hand) = if (101..=111).contains(&code) {
            (code - 100, true)
        } else {
            (code, false)
        };
        if !(1..=11).contains(&code) {
            return Err(ErrKind::Value.into());
        }
        let mut nums = Vec::new();
        let mut counta = 0u64;
        let mut areas = Vec::with_capacity(a.len() - 1);
        for arg in &a[1..] {
            match arg {
                Value::Ref(area) => areas.push(area),
                Value::Refs(more) if more.windows(2).all(|w| w[0].sheet == w[1].sheet) => {
                    areas.extend(more.iter());
                }
                _ => return Err(ErrKind::Value.into()),
            }
        }
        for area in areas {
            let sheet = &cx.eng.sheets[area.sheet as usize];
            cx.eng.visit(*area, &mut |r, c, v| {
                if sheet.hidden_rows.get(&r).is_some_and(|f| *f || by_hand)
                    || is_subtotal(cx.eng, sheet, r, c)
                {
                    return Ok(());
                }
                match v {
                    Value::Num(n) => {
                        nums.push(*n);
                        counta += 1;
                    }
                    Value::Err(_) if code == 2 => {}
                    Value::Err(e) if code != 3 => return Err((*e).into()),
                    Value::Empty => {}
                    _ => counta += 1,
                }
                Ok(())
            })?;
        }
        if code == 3 {
            return ok(counta as f64);
        }
        ok(aggregate_by(code, &mut nums)?)
    }),
    func("AGGREGATE", 3, MANY, NONE, |cx, a| {
        let code = cx.int(&a[0])?;
        let option = cx.int(&a[1])?;
        if !(1..=19).contains(&code) || !(0..=7).contains(&option) {
            return Err(ErrKind::Value.into());
        }
        let ignore_errors = matches!(option, 2 | 3 | 6 | 7);
        let mut nums = Vec::new();
        let mut counta = 0u64;
        let skip_hidden = option % 2 == 1;
        let skip_nested = option <= 3;
        let data_args = if code >= 14 { &a[2..3] } else { &a[2..] };
        for arg in data_args {
            match arg {
                Value::Err(e) => return Err((*e).into()),
                Value::Ref(_) | Value::Refs(_) => {}
                Value::Empty => return Err(ErrKind::Value.into()),
                // The first numbers look at cells, as SUBTOTAL does.
                _ if code <= 13 => return Err(ErrKind::Value.into()),
                _ => {}
            }
            let mut take = |v: &Value| -> R<()> {
                match v {
                    Value::Num(n) => {
                        nums.push(*n);
                        counta += 1;
                    }
                    Value::Err(e) if !ignore_errors => return Err((*e).into()),
                    Value::Err(_) | Value::Empty => {}
                    _ => counta += 1,
                }
                Ok(())
            };
            let areas = match arg {
                Value::Ref(area) => std::slice::from_ref(area),
                Value::Refs(areas) => areas.as_slice(),
                _ => {
                    cx.each(arg, &mut |v, _| take(v))?;
                    continue;
                }
            };
            for area in areas {
                let sheet = &cx.eng.sheets[area.sheet as usize];
                cx.eng.visit(*area, &mut |r, c, v| {
                    match sheet.hidden_rows.get(&r) {
                        Some(_) if skip_hidden => return Ok(()),
                        Some(true) => {
                            return Err(Stop::Unknown(
                                "AGGREGATE counts rows that a filter hides".into(),
                            ));
                        }
                        _ => {}
                    }
                    if skip_nested && is_subtotal(cx.eng, sheet, r, c) {
                        return Ok(());
                    }
                    take(v)
                })?;
            }
        }
        match code {
            3 => ok(counta as f64),
            1..=12 => ok(aggregate_by(code, &mut nums)?),
            14 | 15 => {
                let k = cx.int(a.get(3).ok_or(Stop::Err(ErrKind::Value))?)?;
                nums.sort_by(f64::total_cmp);
                if k < 1 || k as usize > nums.len() {
                    return Err(ErrKind::Num.into());
                }
                let i = if code == 14 {
                    nums.len() - k as usize
                } else {
                    k as usize - 1
                };
                ok(nums[i])
            }
            _ => {
                let by = match code {
                    13 => "MODE.SNGL",
                    16 => "PERCENTILE.INC",
                    17 => "QUARTILE.INC",
                    18 => "PERCENTILE.EXC",
                    _ => "QUARTILE.EXC",
                };
                let nums = nums.into_iter().map(Value::Num).collect::<Vec<_>>();
                let mut given = vec![if nums.is_empty() {
                    Value::Empty
                } else {
                    Array::column(nums).into_value()
                }];
                if code != 13 {
                    let k = a.get(3).ok_or(Stop::Err(ErrKind::Value))?;
                    given.push(Value::Num(cx.num(k)?));
                }
                cx.call_function(by, &given)
            }
        }
    }),
    func("SERIESSUM", 4, 4, 0b0111, |cx, a| {
        let (x, n, m) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        match cx.first(&a[3])? {
            Value::Empty if matches!(a[3], Value::Empty) => return Err(ErrKind::NA.into()),
            Value::Text(_) | Value::Bool(_) if matches!(&a[3], Value::Ref(r) if r.range.area() == 1) =>
            {
                return Err(ErrKind::Value.into());
            }
            _ if matches!(a[3], Value::Bool(_)) => return Err(ErrKind::Value.into()),
            _ => {}
        }
        let coeffs = cx.numbers(&a[3..])?;
        if x == 0.0 && n == 0.0 {
            return Err(ErrKind::Num.into());
        }
        let mut s = 0.0;
        for (i, c) in coeffs.iter().enumerate() {
            s += c * x.powf(n + m * i as f64);
        }
        ok(s)
    }),
    func_a("SEQUENCE", 1, 4, ALL, |cx, a| {
        let opt = |i: usize, d: f64| -> R<f64> { a.get(i).map_or(Ok(d), |v| cx.num(v)) };
        let rows = whole(opt(0, 1.0)?);
        let cols = whole(opt(1, 1.0)?);
        let (start, step) = (opt(2, 1.0)?, opt(3, 1.0)?);
        if rows < 1.0 || cols < 1.0 {
            return Err(ErrKind::Calc.into());
        }
        if rows * cols > MAX_ARRAY_CELLS as f64 {
            return Err(Stop::Unknown(
                "SEQUENCE gives more cells than Heseb calculates with".into(),
            ));
        }
        let (rows, cols) = (rows as usize, cols as usize);
        cx.eng.tick((rows * cols) as u64)?;
        let last = start + step * (rows * cols - 1) as f64;
        if !last.is_finite() {
            return Err(ErrKind::Num.into());
        }
        let data = (0..rows * cols)
            .map(|i| Value::Num(start + step * i as f64))
            .collect();
        Ok(Array::new(rows, cols, data).into_value())
    }),
    func_a("MUNIT", 1, 1, ALL, |cx, a| {
        let n = cx.int_cut(&a[0])?;
        if n < 1 {
            return Err(ErrKind::Value.into());
        }
        if n > 1000 {
            return Err(Stop::Unknown(
                "MUNIT is larger than Heseb calculates with".into(),
            ));
        }
        let n = n as usize;
        cx.eng.tick((n * n) as u64)?;
        let data = (0..n * n)
            .map(|i| Value::Num(f64::from(u8::from(i / n == i % n))))
            .collect();
        Ok(Array {
            rows: n,
            cols: n,
            data,
            more: 0,
        }
        .into_value())
    }),
    func_a("MMULT", 2, 2, NONE, |cx, a| {
        let (r1, c1, m1) = matrix(cx, &a[0])?;
        let (r2, c2, m2) = matrix(cx, &a[1])?;
        if c1 != r2 {
            return Err(ErrKind::Value.into());
        }
        cx.eng.tick((r1 * c2 * c1) as u64)?;
        let mut out = vec![0.0; r1 * c2];
        for i in 0..r1 {
            for k in 0..c1 {
                let x = m1[i * c1 + k];
                for j in 0..c2 {
                    out[i * c2 + j] += x * m2[k * c2 + j];
                }
            }
        }
        Ok(from_matrix(r1, c2, out))
    }),
    func("MDETERM", 1, 1, NONE, |cx, a| {
        let (r, c, m) = matrix(cx, &a[0])?;
        if r != c {
            return Err(ErrKind::Value.into());
        }
        cx.eng.tick((r * r * r) as u64)?;
        ok(eliminate(r, m, false).0)
    }),
    func_a("MINVERSE", 1, 1, NONE, |cx, a| {
        let (r, c, m) = matrix(cx, &a[0])?;
        if r != c {
            return Err(ErrKind::Value.into());
        }
        cx.eng.tick((r * r * r) as u64)?;
        match eliminate(r, m, true).1 {
            Some(inv) => Ok(from_matrix(r, r, inv)),
            None => Err(ErrKind::Num.into()),
        }
    }),
    func("RAND", 0, 0, ALL, |_, _| {
        Err(Stop::Unknown("RAND gives a new number every time".into()))
    }),
    func_a("RANDARRAY", 0, 5, NONE, |_, _| {
        Err(Stop::Unknown(
            "RANDARRAY gives new numbers every time".into(),
        ))
    }),
    func("PERCENTOF", 2, 2, NONE, |cx, a| {
        let sum = |v: &[Value]| -> R<f64> { Ok(cx.numbers(v)?.iter().sum()) };
        let (part, all) = (sum(&a[..1])?, sum(&a[1..])?);
        if all == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(part / all)
    }),
    func("RANDBETWEEN", 2, 2, ALL, |_, _| {
        Err(Stop::Unknown(
            "RANDBETWEEN gives a new number every time".into(),
        ))
    }),
    func("ROMAN", 1, 2, ALL, |cx, a| {
        cx.eng.tick(20)?;
        let mut n = cx.int_cut(&a[0])?;
        let short = match a.get(1) {
            // A truth value asks for the longest or the shortest form.
            Some(Value::Bool(b)) => i64::from(!b) * 4,
            Some(v) => cx.int_cut(v)?,
            None => 0,
        };
        if !(0..=3999).contains(&n) || !(0..=4).contains(&short) {
            return Err(ErrKind::Value.into());
        }
        const LETTERS: [(i64, char); 7] = [
            (1000, 'M'),
            (500, 'D'),
            (100, 'C'),
            (50, 'L'),
            (10, 'X'),
            (5, 'V'),
            (1, 'I'),
        ];
        // What stands before a letter to be taken from it, by the form from
        // which on it may stand there.
        const BEFORE: [(i64, &[(usize, usize)]); 5] = [
            (0, &[(6, 5), (6, 4), (4, 3), (4, 2), (2, 1), (2, 0)]),
            (1, &[(5, 3), (5, 2), (3, 1), (3, 0)]),
            (2, &[(6, 3), (6, 2), (4, 1), (4, 0)]),
            (3, &[(5, 1), (5, 0)]),
            (4, &[(6, 1), (6, 0)]),
        ];
        let mut parts: Vec<(i64, String)> =
            LETTERS.iter().map(|&(v, c)| (v, c.to_string())).collect();
        for (form, pairs) in BEFORE {
            for &(small, big) in pairs.iter().filter(|_| form <= short) {
                let (small, big) = (LETTERS[small], LETTERS[big]);
                parts.push((big.0 - small.0, format!("{}{}", small.1, big.1)));
            }
        }
        parts.sort_by_key(|p| std::cmp::Reverse(p.0));
        let mut s = String::new();
        for (v, part) in &parts {
            while n >= *v {
                s.push_str(part);
                n -= v;
            }
        }
        Ok(Value::from(s))
    }),
    func("ARABIC", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?.trim().to_ascii_uppercase();
        cx.eng.tick(s.len() as u64)?;
        let (neg, body) = match s.strip_prefix('-') {
            Some(b) => (true, b),
            None => (false, s.as_str()),
        };
        let val = |c: char| match c {
            'I' => Some(1.0),
            'V' => Some(5.0),
            'X' => Some(10.0),
            'L' => Some(50.0),
            'C' => Some(100.0),
            'D' => Some(500.0),
            'M' => Some(1000.0),
            _ => None,
        };
        let digits: Option<Vec<f64>> = body.chars().take(256).map(val).collect();
        let digits = digits.ok_or(Stop::Err(ErrKind::Value))?;
        let mut total = 0.0;
        for (i, d) in digits.iter().enumerate() {
            if digits.get(i + 1).is_some_and(|n| n > d) {
                total -= d;
            } else {
                total += d;
            }
        }
        ok(if neg { -total } else { total })
    }),
    func("BASE", 2, 3, ALL, |cx, a| {
        let n = cx.num(&a[0])?.trunc();
        let radix = cx.int_cut(&a[1])?;
        let min_len = match a.get(2) {
            Some(v) => cx.int_cut(v)?,
            None => 0,
        };
        if !(0.0..9.0e15).contains(&n)
            || !(2..=36).contains(&radix)
            || !(0..=255).contains(&min_len)
        {
            return Err(ErrKind::Num.into());
        }
        let mut n = n as u64;
        let mut s = Vec::new();
        loop {
            s.push(
                char::from_digit((n % radix as u64) as u32, radix as u32)
                    .unwrap_or('0')
                    .to_ascii_uppercase(),
            );
            n /= radix as u64;
            if n == 0 {
                break;
            }
        }
        while (s.len() as i64) < min_len {
            s.push('0');
        }
        Ok(Value::from(s.into_iter().rev().collect::<String>()))
    }),
    func("DECIMAL", 2, 2, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let radix = cx.int_cut(&a[1])?;
        if !(2..=36).contains(&radix) || s.len() > 255 {
            return Err(ErrKind::Num.into());
        }
        let mut n = 0.0;
        // An x may mark a hexadecimal number.
        let s = match s.trim().as_bytes() {
            [b'x' | b'X', ..] if radix == 16 => s.trim()[1..].to_owned(),
            _ => s,
        };
        for c in s.trim().chars() {
            let d = c.to_digit(radix as u32).ok_or(Stop::Err(ErrKind::Num))?;
            n = n * radix as f64 + f64::from(d);
        }
        ok(n)
    }),
];

fn ceiling_precise(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let x = cx.num(&a[0])?;
    let s = match a.get(1) {
        Some(v) => cx.num(v)?.abs(),
        None => 1.0,
    };
    ok(if s == 0.0 { 0.0 } else { multiple(x, s, true) })
}

/// Refuses texts in cells and truth values.
fn only_numbers(cx: &Cx, a: &[Value]) -> R<()> {
    for v in a {
        let cells = matches!(v, Value::Ref(_) | Value::Refs(_));
        cx.each(v, &mut |v, _| match v {
            Value::Bool(_) => Err(ErrKind::Value.into()),
            Value::Text(_) if cells => Err(ErrKind::Value.into()),
            _ => Ok(()),
        })?;
    }
    Ok(())
}

/// Those of the arguments, where a text in an array may say a number.
fn counted(cx: &Cx, a: &[Value]) -> R<Vec<f64>> {
    only_numbers(cx, a)?;
    let mut out = Vec::new();
    for v in a {
        match v {
            Value::Array(_) => cx.each(v, &mut |v, _| {
                out.push(crate::formula::eval::to_num(v)?);
                Ok(())
            })?,
            v => out.extend(cx.numbers(std::slice::from_ref(v))?),
        }
    }
    Ok(out)
}

fn pairwise(cx: &mut Cx, a: &[Value], f: fn(f64, f64) -> f64) -> R<Value> {
    filled(cx, a)?;
    let grids = [cx.array(&a[0])?, cx.array(&a[1])?];
    if grids[0].data.len() != grids[1].data.len() {
        return Err(ErrKind::NA.into());
    }
    cx.eng.tick(grids[0].data.len() as u64)?;
    let (mut sum, mut any) = (0.0, false);
    for (x, y) in grids[0].data.iter().zip(&grids[1].data) {
        match (x, y) {
            (Value::Err(e), _) | (_, Value::Err(e)) => return Err((*e).into()),
            (Value::Num(x), Value::Num(y)) => {
                sum += f(*x, *y);
                any = true;
            }
            _ => {}
        }
    }
    if !any {
        return Err(ErrKind::Div0.into());
    }
    ok(sum)
}
