//! Plain formulas of a file in the sense of Excel before its results could
//! fill several cells: where a range stands and one value is expected, the
//! cell in the row or the column of the formula counts. Today's Excel shows
//! an `@` there. Here the `@` is put in, so that the calculation has nothing
//! to guess.

use std::sync::Arc;

use super::ast::{AreaKind, BinOp, Expr, SheetRef, UnOp};
use super::engine::Engine;
use super::eval::{asks_for_one_place, lifts, picks_one};
use super::functions::{self, Kind};

/// How deep the expressions may lie in each other.
const MAX_DEPTH: u32 = 200;

/// Nobody could tell what Excel does here.
struct Unclear;

struct Settling<'a> {
    eng: &'a Engine,
    sheet: u32,
    /// Whether an `@` was put in.
    put: bool,
    /// Whether a constant of several values was seen.
    constant: bool,
}

/// The formula with an `@` wherever Excel takes one of several values by its
/// place. `None` where that cannot be told for certain.
pub fn settled(eng: &Engine, e: &Arc<Expr>, sheet: u32) -> Option<Arc<Expr>> {
    if !eng.takes_one_of_many(e, sheet) {
        return Some(Arc::clone(e));
    }
    let mut out = (**e).clone();
    let mut s = Settling {
        eng,
        sheet,
        put: false,
        constant: false,
    };
    s.settle(&mut out, true, 0).ok()?;
    // What becomes of both together is not certain.
    let clear = !(s.put && s.constant) && !eng.takes_one_of_many(&out, sheet);
    clear.then(|| Arc::new(out))
}

impl Settling<'_> {
    fn put(&mut self, e: &mut Expr) {
        let inner = std::mem::replace(e, Expr::Missing);
        *e = Expr::Unary(UnOp::Implicit, Box::new(inner));
        self.put = true;
    }

    /// `single` says whether one value is expected here.
    fn settle(&mut self, mut e: &mut Expr, single: bool, depth: u32) -> Result<(), Unclear> {
        if depth > MAX_DEPTH {
            return Err(Unclear);
        }
        // Chains lean to the left; walk that side in a loop.
        while matches!(e, Expr::Binary(op, ..) if !reference_op(*op)) {
            let Expr::Binary(_, a, b) = e else { break };
            self.settle(b, true, depth + 1)?;
            if !matches!(**a, Expr::Binary(op, ..) if !reference_op(op)) {
                return self.settle(a, true, depth + 1);
            }
            e = a;
        }
        match e {
            Expr::Ref(r) => {
                let one = r.area.kind == AreaKind::Cell;
                match &r.sheet {
                    Some(SheetRef::Span(..)) if single => return Err(Unclear),
                    _ if single && !one => self.put(e),
                    _ => {}
                }
            }
            Expr::Table(t) => {
                if single && !t.is_one_cell() {
                    self.put(e);
                }
            }
            Expr::Name(n) => {
                if let Some(def) = self.eng.name(n, self.sheet).filter(|_| single) {
                    if !def.known {
                        return Err(Unclear);
                    }
                    if self
                        .eng
                        .may_spill(&def.expr, def.scope.unwrap_or(self.sheet))
                    {
                        self.put(e);
                    }
                }
            }
            Expr::Array(rows) => {
                self.constant |= rows.len() > 1 || rows.first().is_some_and(|r| r.len() > 1);
            }
            Expr::Paren(a) => return self.settle(a, single, depth + 1),
            Expr::Unary(UnOp::Implicit, _) => {}
            Expr::Unary(UnOp::Spill, _) => {
                if single {
                    return Err(Unclear);
                }
            }
            Expr::Unary(_, a) => return self.settle(a, true, depth + 1),
            Expr::Binary(op, ..) => match op {
                BinOp::Union if single => return Err(Unclear),
                _ if single => self.put(e),
                _ => {}
            },
            Expr::Call(name, args) => {
                let Some(def) = functions::lookup(name) else {
                    return if single { Err(Unclear) } else { Ok(()) };
                };
                let native = functions::takes_arrays(def.name);
                let first = usize::from(def.name == "INDEX");
                match def.kind {
                    _ if native => {
                        // Inside these even a plain formula works on arrays,
                        // but for functions that ask for one value.
                        let special = args.iter().take(if first == 1 { 1 } else { usize::MAX });
                        for a in special {
                            let call = Expr::Call(def.name.into(), vec![a.clone()]);
                            if self.eng.takes_one_of_many(&call, self.sheet) {
                                return Err(Unclear);
                            }
                        }
                        if first == 1 {
                            for a in args.iter_mut().skip(1) {
                                self.settle(a, true, depth + 1)?;
                            }
                        }
                    }
                    Kind::Unsupported => {}
                    Kind::Special => {
                        let name = def.name;
                        for (i, a) in args.iter_mut().enumerate() {
                            let one = match name {
                                "IF" | "CHOOSE" => single || i == 0,
                                "IFERROR" | "IFNA" => true,
                                _ => {
                                    if self.eng.gives_many(a, self.sheet) {
                                        return Err(Unclear);
                                    }
                                    continue;
                                }
                            };
                            self.settle(a, one, depth + 1)?;
                        }
                    }
                    Kind::Fn { lift, .. } => {
                        for (i, a) in args.iter_mut().enumerate() {
                            // Whether what is looked through here is one value
                            // or many is not known.
                            if def.name == "MATCH"
                                && i == 1
                                && matches!(a.unparen(), Expr::Unary(..) | Expr::Binary(..))
                                && self.eng.takes_one_of_many(a, self.sheet)
                            {
                                return Err(Unclear);
                            }
                            self.settle(a, lifts(lift, i), depth + 1)?;
                        }
                    }
                }
                // Older versions of Excel give one number here, not all.
                if !single
                    && matches!(def.name, "ROW" | "COLUMN")
                    && !asks_for_one_place(def.name, args)
                {
                    return Err(Unclear);
                }
                if single
                    && def.array
                    && !asks_for_one_place(def.name, args)
                    && !picks_one(def.name, args)
                {
                    self.put(e);
                }
            }
            Expr::Apply(..) => return Err(Unclear),
            Expr::Num(_)
            | Expr::Str(_)
            | Expr::Bool(_)
            | Expr::Error(_)
            | Expr::Optional(_)
            | Expr::Func(_)
            | Expr::Missing => {}
        }
        Ok(())
    }
}

const fn reference_op(op: BinOp) -> bool {
    matches!(op, BinOp::Range | BinOp::Union | BinOp::Intersect)
}
