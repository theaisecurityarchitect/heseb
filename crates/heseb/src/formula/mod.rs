//! Formulas: reading them, checking them and calculating them.

pub mod ast;
pub mod check;
pub mod empty;
pub mod engine;
pub mod eval;
pub mod functions;
mod letters;
pub mod order;
pub mod parse;
mod regex;
pub mod settle;
pub mod value;
mod written;

pub use ast::{ErrKind, Expr};
pub use engine::{Engine, Outcome};
pub use parse::{ParseError, parse};
pub use value::Value;
