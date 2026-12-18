//! The functions formulas can call.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::engine::R;
use super::eval::Cx;
use super::value::Value;

pub mod criteria;
mod datetime;
mod finance;
mod info;
mod lookup;
mod math;
mod shape;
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

/// Every argument takes one value.
pub const ALL: u32 = u32::MAX;
/// No argument is lifted: the function takes ranges and arrays itself.
pub const NONE: u32 = 0;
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
];

/// Functions Excel has and Heseb does not calculate. A formula may use them:
/// Excel calculates it when the file is opened, and Heseb says so.
const UNSUPPORTED: &[&str] = &[
    "ACCRINT",
    "ACCRINTM",
    "AMORDEGRC",
    "AMORLINC",
    "ARRAYTOTEXT",
    "ASC",
    "BAHTTEXT",
    "BESSELI",
    "BESSELJ",
    "BESSELK",
    "BESSELY",
    "BETA.DIST",
    "BETA.INV",
    "BETADIST",
    "BETAINV",
    "BIN2DEC",
    "BIN2HEX",
    "BIN2OCT",
    "BINOM.DIST.RANGE",
    "BINOM.INV",
    "BITAND",
    "BITLSHIFT",
    "BITOR",
    "BITRSHIFT",
    "BITXOR",
    "CELL",
    "CHIDIST",
    "CHIINV",
    "CHISQ.DIST",
    "CHISQ.DIST.RT",
    "CHISQ.INV",
    "CHISQ.INV.RT",
    "CHISQ.TEST",
    "CHITEST",
    "COMPLEX",
    "CONFIDENCE.T",
    "CONVERT",
    "COUPDAYBS",
    "COUPDAYS",
    "COUPDAYSNC",
    "COUPNCD",
    "COUPNUM",
    "COUPPCD",
    "CRITBINOM",
    "CUBEKPIMEMBER",
    "CUBEMEMBER",
    "CUBEMEMBERPROPERTY",
    "CUBERANKEDMEMBER",
    "CUBESET",
    "CUBESETCOUNT",
    "CUBEVALUE",
    "DAVERAGE",
    "DBCS",
    "DCOUNT",
    "DCOUNTA",
    "DEC2BIN",
    "DEC2HEX",
    "DEC2OCT",
    "DELTA",
    "DGET",
    "DISC",
    "DMAX",
    "DMIN",
    "DOLLARDE",
    "DOLLARFR",
    "DPRODUCT",
    "DSTDEV",
    "DSTDEVP",
    "DSUM",
    "DURATION",
    "DVAR",
    "DVARP",
    "ENCODEURL",
    "ERF",
    "ERF.PRECISE",
    "ERFC",
    "ERFC.PRECISE",
    "EUROCONVERT",
    "F.DIST",
    "F.DIST.RT",
    "F.INV",
    "F.INV.RT",
    "F.TEST",
    "FDIST",
    "FILTERXML",
    "FINV",
    "FORECAST.ETS",
    "FORECAST.ETS.CONFINT",
    "FORECAST.ETS.SEASONALITY",
    "FORECAST.ETS.STAT",
    "FTEST",
    "FVSCHEDULE",
    "GAMMA",
    "GAMMA.DIST",
    "GAMMA.INV",
    "GAMMADIST",
    "GAMMAINV",
    "GAMMALN",
    "GAMMALN.PRECISE",
    "GAUSS",
    "GESTEP",
    "GETPIVOTDATA",
    "GROUPBY",
    "GROWTH",
    "HEX2BIN",
    "HEX2DEC",
    "HEX2OCT",
    "HYPGEOM.DIST",
    "HYPGEOMDIST",
    "IMABS",
    "IMAGE",
    "IMAGINARY",
    "IMARGUMENT",
    "IMCONJUGATE",
    "IMCOS",
    "IMCOSH",
    "IMCOT",
    "IMCSC",
    "IMCSCH",
    "IMDIV",
    "IMEXP",
    "IMLN",
    "IMLOG10",
    "IMLOG2",
    "IMPOWER",
    "IMPRODUCT",
    "IMREAL",
    "IMSEC",
    "IMSECH",
    "IMSIN",
    "IMSINH",
    "IMSQRT",
    "IMSUB",
    "IMSUM",
    "IMTAN",
    "INFO",
    "INTRATE",
    "ISPMT",
    "JIS",
    "LINEST",
    "LOGEST",
    "LOGINV",
    "LOGNORM.DIST",
    "LOGNORM.INV",
    "LOGNORMDIST",
    "MDURATION",
    "NEGBINOM.DIST",
    "NEGBINOMDIST",
    "OCT2BIN",
    "OCT2DEC",
    "OCT2HEX",
    "ODDFPRICE",
    "ODDFYIELD",
    "ODDLPRICE",
    "ODDLYIELD",
    "PERCENTOF",
    "PHONETIC",
    "PIVOTBY",
    "PRICE",
    "PRICEDISC",
    "PRICEMAT",
    "PROB",
    "RANDARRAY",
    "RECEIVED",
    "REGEXEXTRACT",
    "REGEXREPLACE",
    "REGEXTEST",
    "RTD",
    "SKEW.P",
    "STOCKHISTORY",
    "T.DIST",
    "T.DIST.2T",
    "T.DIST.RT",
    "T.INV",
    "T.INV.2T",
    "T.TEST",
    "TBILLEQ",
    "TBILLPRICE",
    "TBILLYIELD",
    "TDIST",
    "TINV",
    "TRANSLATE",
    "TREND",
    "TRIMRANGE",
    "TTEST",
    "VDB",
    "WEBSERVICE",
    "WEIBULL",
    "WEIBULL.DIST",
    "YIELD",
    "YIELDDISC",
    "YIELDMAT",
    "Z.TEST",
    "ZTEST",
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
        ] {
            for def in group {
                m.insert(def.name, *def);
            }
        }
        m
    })
}

/// Finds a function by its name in upper case.
pub fn lookup(name: &str) -> Option<&'static FuncDef> {
    table().get(name)
}

/// The names of all functions, sorted.
pub fn names() -> Vec<&'static str> {
    let mut v: Vec<&str> = table().keys().copied().collect();
    v.sort_unstable();
    v
}

/// The prefix a function carries in a file. Functions newer than the file
/// format are stored as `_xlfn.NAME`, a few as `_xlfn._xlws.NAME`.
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
        "ISO.CEILING",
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
        "NETWORKDAYS.INTL",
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
        "WORKDAY.INTL",
        "WRAPCOLS",
        "WRAPROWS",
        "XLOOKUP",
        "XMATCH",
        "XOR",
        "Z.TEST",
        "ECMA.CEILING",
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
