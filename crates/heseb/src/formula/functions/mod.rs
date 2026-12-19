//! The functions formulas can call.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::engine::R;
use super::eval::Cx;
use super::value::Value;

mod bonds;
pub mod criteria;
mod database;
mod datetime;
mod dist;
mod engineering;
mod finance;
mod group;
mod info;
mod lookup;
mod math;
pub mod pivot;
mod regexp;
mod regression;
mod shape;
mod special;
mod stat;
mod text;

pub use math::round_half;
pub use text::MAX_TEXT;

/// A function: it gets its arguments calculated.
pub type Func = fn(&mut Cx, &[Value]) -> R<Value>;

/// How a function is calculated.
#[derive(Clone, Copy)]
pub enum Kind {
    /// By this code.
    Fn {
        /// The code.
        f: Func,
        /// Which arguments take one value each, as bits from the first. Given
        /// an array there, the function is calculated for each of its values.
        lift: u32,
        /// Whether errors in those arguments reach the function, rather
        /// than being the result at once.
        pass_errors: bool,
    },
    /// In the evaluator itself, because not all arguments are calculated.
    Special,
    /// Excel knows it, Heseb cannot calculate it.
    Unsupported,
}

/// A function as formulas see it.
#[derive(Clone, Copy)]
pub struct FuncDef {
    /// The name in upper case.
    pub name: &'static str,
    /// The fewest arguments.
    pub min: u8,
    /// The most arguments.
    pub max: u8,
    /// How it is calculated.
    pub kind: Kind,
    /// Whether its result can be an array even when no argument is lifted.
    pub array: bool,
}

/// An optional argument that is there but empty, where Excel's documentation
/// does not say whether it counts as 0 or as left out.
fn unclear() -> super::engine::Stop {
    super::engine::Stop::Unknown(
        "Heseb cannot tell what Excel takes for an empty argument here".into(),
    )
}

/// A case Excel's documentation leaves open.
pub fn open_question(what: &str) -> super::engine::Stop {
    super::engine::Stop::Unknown(format!("Heseb cannot tell what Excel gives {what}"))
}

/// Every argument takes one value.
pub const ALL: u32 = u32::MAX;
/// No argument is lifted: the function takes ranges and arrays itself.
pub const NONE: u32 = 0;
/// Every second argument takes one value, from the second on.
pub const ODD: u32 = 0xAAAA_AAAA;
/// Every second argument takes one value, from the third on.
pub const EVEN: u32 = 0x5555_5554;
/// As many arguments as Excel allows.
pub const MANY: u8 = 255;

/// A function.
pub const fn func(name: &'static str, min: u8, max: u8, lift: u32, f: Func) -> FuncDef {
    FuncDef {
        name,
        min,
        max,
        kind: Kind::Fn {
            f,
            lift,
            pass_errors: false,
        },
        array: false,
    }
}

/// A function that looks at errors itself.
pub const fn func_e(name: &'static str, min: u8, max: u8, lift: u32, f: Func) -> FuncDef {
    FuncDef {
        name,
        min,
        max,
        kind: Kind::Fn {
            f,
            lift,
            pass_errors: true,
        },
        array: false,
    }
}

/// A function whose result can be an array.
pub const fn func_a(name: &'static str, min: u8, max: u8, lift: u32, f: Func) -> FuncDef {
    FuncDef {
        name,
        min,
        max,
        kind: Kind::Fn {
            f,
            lift,
            pass_errors: false,
        },
        array: true,
    }
}

const fn special(name: &'static str, min: u8, max: u8) -> FuncDef {
    FuncDef {
        name,
        min,
        max,
        kind: Kind::Special,
        array: false,
    }
}

const SPECIAL: &[FuncDef] = &[
    special("IF", 1, 3),
    special("IFS", 2, MANY),
    special("IFERROR", 2, 2),
    special("IFNA", 2, 2),
    special("CHOOSE", 2, MANY),
    special("SWITCH", 3, MANY),
    special("LET", 3, MANY),
    special("LAMBDA", 1, MANY),
    special("ISOMITTED", 1, 1),
];

/// Functions Excel has and Heseb does not calculate: they ask a server, read
/// something outside the cells, depend on the language of the program, or
/// work in a way that is not written down. A formula may use them: Excel calculates it when the file is opened, and Heseb says so.
const UNSUPPORTED: &[&str] = &[
    "ASC",
    "BAHTTEXT",
    "CELL",
    "CUBEKPIMEMBER",
    "CUBEMEMBER",
    "CUBEMEMBERPROPERTY",
    "CUBERANKEDMEMBER",
    "CUBESET",
    "CUBESETCOUNT",
    "CUBEVALUE",
    "DBCS",
    "EUROCONVERT",
    "FILTERXML",
    "FORECAST.ETS",
    "FORECAST.ETS.CONFINT",
    "FORECAST.ETS.SEASONALITY",
    "FORECAST.ETS.STAT",
    "IMAGE",
    "INFO",
    "JIS",
    "PHONETIC",
    "RTD",
    "STOCKHISTORY",
    "TRANSLATE",
    "WEBSERVICE",
    "DETECTLANGUAGE",
    "COPILOT",
];

fn table() -> &'static HashMap<&'static str, FuncDef> {
    static TABLE: OnceLock<HashMap<&'static str, FuncDef>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut m = HashMap::new();
        for name in UNSUPPORTED {
            m.insert(
                *name,
                FuncDef {
                    name,
                    min: 0,
                    max: MANY,
                    kind: Kind::Unsupported,
                    array: true,
                },
            );
        }
        for group in [
            SPECIAL,
            math::FUNCS,
            stat::FUNCS,
            text::FUNCS,
            info::FUNCS,
            lookup::FUNCS,
            shape::FUNCS,
            datetime::FUNCS,
            finance::FUNCS,
            bonds::FUNCS,
            database::FUNCS,
            dist::FUNCS,
            engineering::FUNCS,
            regression::FUNCS,
            regexp::FUNCS,
            group::FUNCS,
            pivot::FUNCS,
        ] {
            for def in group {
                m.insert(def.name, *def);
            }
        }
        m
    })
}

/// Functions that ask a server, or a program or a cube beside the workbook,
/// when Excel calculates them. What they are given leaves the workbook.
const OUTSIDE: &[&str] = &[
    "COPILOT",
    "CUBEKPIMEMBER",
    "CUBEMEMBER",
    "CUBEMEMBERPROPERTY",
    "CUBERANKEDMEMBER",
    "CUBESET",
    "CUBESETCOUNT",
    "CUBEVALUE",
    "DETECTLANGUAGE",
    "IMAGE",
    "RTD",
    "STOCKHISTORY",
    "TRANSLATE",
    "WEBSERVICE",
];

/// The name of a function that reaches out of the workbook by itself.
pub fn reaches_out(name: &str) -> Option<&'static str> {
    OUTSIDE.iter().find(|n| **n == name).copied()
}

/// Functions that run programs, read files or hide what they do. They belong
/// to workbooks with macros and their names, or to add-ins. Heseb takes none
/// of them in a new formula, but a template may hold them.
const RUNS: &[&str] = &[
    "CALL",
    "DDE",
    "EVALUATE",
    "EXEC",
    "EXECUTE",
    "FILES",
    "FOPEN",
    "GET.CELL",
    "GET.WORKBOOK",
    "IMPORTCSV",
    "IMPORTTEXT",
    "INITIATE",
    "PY",
    "REGISTER",
    "REGISTER.ID",
    "RUN",
    "SQL.REQUEST",
];

/// The name of a function that runs something, where a formula calls it.
pub fn runs(name: &str) -> Option<&'static str> {
    if name.starts_with("_XLL.") {
        return Some("functions of add-ins");
    }
    RUNS.iter().find(|n| **n == name).copied()
}

/// Finds a function by its name in upper case.
pub fn lookup(name: &str) -> Option<&'static FuncDef> {
    table().get(name)
}

/// Whether a function works on whole arrays even in a plain formula.
pub fn takes_arrays(name: &str) -> bool {
    matches!(
        name,
        "SUMPRODUCT" | "LOOKUP" | "INDEX" | "AGGREGATE" | "MMULT" | "MDETERM" | "MINVERSE"
    )
}

/// Whether a function asks what day a number is.
pub fn counts_days(name: &str) -> bool {
    datetime::FUNCS.iter().any(|f| f.name == name)
        && !matches!(
            name,
            "HOUR" | "MINUTE" | "SECOND" | "TIME" | "TIMEVALUE" | "DAYS"
        )
}

/// The names of all functions, sorted.
pub fn names() -> Vec<&'static str> {
    let mut v: Vec<&str> = table().keys().copied().collect();
    v.sort_unstable();
    v
}

/// The prefix a function carries in a file. Functions newer than the file
/// format are stored as `_xlfn.NAME`, a few as `_xlfn._xlws.NAME`. Four new
/// ones go without: `NETWORKDAYS.INTL`, `WORKDAY.INTL`, `ISO.CEILING` and
/// `ECMA.CEILING`.
pub fn file_prefix(name: &str) -> &'static str {
    const WS: &[&str] = &["FILTER", "SORT"];
    const FUTURE: &[&str] = &[
        "ACOT",
        "ACOTH",
        "AGGREGATE",
        "ANCHORARRAY",
        "ARABIC",
        "ARRAYTOTEXT",
        "BASE",
        "BETA.DIST",
        "BETA.INV",
        "BINOM.DIST",
        "BINOM.DIST.RANGE",
        "BINOM.INV",
        "BITAND",
        "BITLSHIFT",
        "BITOR",
        "BITRSHIFT",
        "BITXOR",
        "BYCOL",
        "BYROW",
        "CEILING.MATH",
        "CEILING.PRECISE",
        "CHISQ.DIST",
        "CHISQ.DIST.RT",
        "CHISQ.INV",
        "CHISQ.INV.RT",
        "CHISQ.TEST",
        "CHOOSECOLS",
        "CHOOSEROWS",
        "COMBINA",
        "CONCAT",
        "CONFIDENCE.NORM",
        "CONFIDENCE.T",
        "COT",
        "COTH",
        "COVARIANCE.P",
        "COVARIANCE.S",
        "CSC",
        "CSCH",
        "DAYS",
        "DECIMAL",
        "DROP",
        "ERF.PRECISE",
        "ERFC.PRECISE",
        "EXPAND",
        "EXPON.DIST",
        "F.DIST",
        "F.DIST.RT",
        "F.INV",
        "F.INV.RT",
        "F.TEST",
        "FIELDVALUE",
        "FILTERXML",
        "FLOOR.MATH",
        "FLOOR.PRECISE",
        "FORECAST.ETS",
        "FORECAST.ETS.CONFINT",
        "FORECAST.ETS.SEASONALITY",
        "FORECAST.ETS.STAT",
        "FORECAST.LINEAR",
        "FORMULATEXT",
        "GAMMA",
        "GAMMA.DIST",
        "GAMMA.INV",
        "GAMMALN.PRECISE",
        "GAUSS",
        "GROUPBY",
        "HSTACK",
        "HYPGEOM.DIST",
        "IFNA",
        "IFS",
        "IMAGE",
        "IMCOSH",
        "IMCOT",
        "IMCSC",
        "IMCSCH",
        "IMSEC",
        "IMSECH",
        "IMSINH",
        "IMTAN",
        "ISFORMULA",
        "ISOMITTED",
        "ISOWEEKNUM",
        "LAMBDA",
        "LET",
        "LOGNORM.DIST",
        "LOGNORM.INV",
        "MAKEARRAY",
        "MAP",
        "MAXIFS",
        "MINIFS",
        "MODE.MULT",
        "MODE.SNGL",
        "MUNIT",
        "NEGBINOM.DIST",
        "NORM.DIST",
        "NORM.INV",
        "NORM.S.DIST",
        "NORM.S.INV",
        "NUMBERVALUE",
        "PDURATION",
        "PERCENTILE.EXC",
        "PERCENTILE.INC",
        "PERCENTOF",
        "PERCENTRANK.EXC",
        "PERCENTRANK.INC",
        "PERMUTATIONA",
        "PHI",
        "PIVOTBY",
        "POISSON.DIST",
        "QUARTILE.EXC",
        "QUARTILE.INC",
        "QUERYSTRING",
        "RANDARRAY",
        "RANK.AVG",
        "RANK.EQ",
        "REDUCE",
        "REGEXEXTRACT",
        "REGEXREPLACE",
        "REGEXTEST",
        "RRI",
        "SCAN",
        "SEC",
        "SECH",
        "SEQUENCE",
        "SHEET",
        "SHEETS",
        "SINGLE",
        "SKEW.P",
        "SORTBY",
        "STDEV.P",
        "STDEV.S",
        "SWITCH",
        "T.DIST",
        "T.DIST.2T",
        "T.DIST.RT",
        "T.INV",
        "T.INV.2T",
        "T.TEST",
        "TAKE",
        "TEXTAFTER",
        "TEXTBEFORE",
        "TEXTJOIN",
        "TEXTSPLIT",
        "TOCOL",
        "TOROW",
        "TRIMRANGE",
        "UNICHAR",
        "UNICODE",
        "UNIQUE",
        "VALUETOTEXT",
        "VAR.P",
        "VAR.S",
        "VSTACK",
        "WEBSERVICE",
        "WEIBULL.DIST",
        "WRAPCOLS",
        "WRAPROWS",
        "XLOOKUP",
        "XMATCH",
        "XOR",
        "Z.TEST",
        "_TRO_ALL",
        "_TRO_LEADING",
        "_TRO_TRAILING",
        "TRANSLATE",
        "DETECTLANGUAGE",
    ];
    if WS.contains(&name) {
        "_xlfn._xlws."
    } else if FUTURE.contains(&name) {
        "_xlfn."
    } else {
        ""
    }
}
