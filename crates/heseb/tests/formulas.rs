//! Formulas calculated against values known from Excel.

use std::sync::Arc;

use heseb::addr::{CellRef, Range};
use heseb::formula::engine::{Engine, Outcome, TableInfo};
use heseb::formula::{ErrKind, Value, parse};

/// A small workbook: values and formulas by cell, then the results.
struct Book {
    eng: Engine,
}

impl Book {
    fn new() -> Self {
        let mut eng = Engine::new();
        eng.add_sheet("Sheet1");
        eng.add_sheet("Data");
        Self { eng }
    }

    fn cell(a1: &str) -> (u32, CellRef) {
        match a1.split_once('!') {
            Some(("Data", c)) => (1, CellRef::parse(c).unwrap()),
            Some((_, c)) => (0, CellRef::parse(c).unwrap()),
            None => (0, CellRef::parse(a1).unwrap()),
        }
    }

    fn num(&mut self, a1: &str, n: f64) -> &mut Self {
        let (s, c) = Self::cell(a1);
        self.eng.set_value(s, c, Value::Num(n));
        self
    }

    fn text(&mut self, a1: &str, t: &str) -> &mut Self {
        let (s, c) = Self::cell(a1);
        self.eng.set_value(s, c, Value::text(t));
        self
    }

    fn col(&mut self, a1: &str, nums: &[f64]) -> &mut Self {
        let (s, c) = Self::cell(a1);
        for (i, n) in nums.iter().enumerate() {
            self.eng
                .set_value(s, CellRef::new(c.row + i as u32, c.col), Value::Num(*n));
        }
        self
    }

    fn f(&mut self, a1: &str, formula: &str) -> &mut Self {
        let (s, c) = Self::cell(a1);
        let expr = parse(formula).unwrap_or_else(|e| panic!("{formula}: {e:?}"));
        let table = self.eng.table_at(s, c);
        self.eng.set_formula(s, c, Arc::new(expr), table);
        self
    }

    fn calc(&mut self) -> &mut Self {
        self.eng.calculate();
        self
    }

    fn get(&self, a1: &str) -> Value {
        let (s, c) = Self::cell(a1);
        self.eng.sheets[s as usize]
            .slot(c.row, c.col)
            .map_or(Value::Empty, |x| x.value.clone())
    }
}

/// Calculates one formula on an empty sheet, in cell Z100.
fn one(formula: &str) -> Value {
    let mut b = Book::new();
    b.f("Z100", formula).calc();
    b.get("Z100")
}

fn n(formula: &str) -> f64 {
    match one(formula) {
        Value::Num(n) => n,
        other => panic!("{formula} gave {other:?}"),
    }
}

fn t(formula: &str) -> String {
    match one(formula) {
        Value::Text(s) => s.to_string(),
        other => panic!("{formula} gave {other:?}"),
    }
}

fn b(formula: &str) -> bool {
    match one(formula) {
        Value::Bool(x) => x,
        other => panic!("{formula} gave {other:?}"),
    }
}

fn e(formula: &str) -> ErrKind {
    match one(formula) {
        Value::Err(x) => x,
        other => panic!("{formula} gave {other:?}"),
    }
}

fn close(formula: &str, want: f64) {
    let got = n(formula);
    assert!(
        (got - want).abs() <= want.abs().max(1.0) * 1e-9,
        "{formula}: got {got}, want {want}"
    );
}

#[test]
fn arithmetic() {
    assert_eq!(n("1+2*3"), 7.0);
    assert_eq!(n("(1+2)*3"), 9.0);
    assert_eq!(n("-2^2"), 4.0);
    assert_eq!(n("2^3^2"), 64.0);
    assert_eq!(n("10%*50"), 5.0);
    assert_eq!(n("0.1+0.2-0.3"), 0.0);
    assert_eq!(n("\"5\"+1"), 6.0);
    assert_eq!(n("TRUE+1"), 2.0);
    assert_eq!(e("1/0"), ErrKind::Div0);
    assert_eq!(e("\"a\"+1"), ErrKind::Value);
    assert_eq!(e("0^0"), ErrKind::Num);
    assert_eq!(e("(-8)^0.5"), ErrKind::Num);
    assert_eq!(t("\"a\"&1&TRUE"), "a1TRUE");
    assert_eq!(t("1/3&\"\""), "0.333333333333333");
    assert!(b("0.1+0.2=0.3"));
    assert!(b("\"abc\"=\"ABC\""));
    assert!(b("\"a\"<\"b\""));
    assert!(b("99<\"1\""));
    assert!(b("\"z\"<TRUE"));
    assert!(!b("1=\"1\""));
    assert!(b("A1=0"));
    assert!(b("A1=\"\""));
    assert_eq!(n("A1"), 0.0);
    assert_eq!(n("\"2026-12-18\"+0"), 46374.0);
}

#[test]
fn rounding() {
    assert_eq!(n("ROUND(1.005,2)"), 1.01);
    assert_eq!(n("ROUND(2.5,0)"), 3.0);
    assert_eq!(n("ROUND(-2.5,0)"), -3.0);
    assert_eq!(n("ROUND(1234.5678,-2)"), 1200.0);
    assert_eq!(n("ROUNDUP(1.21,1)"), 1.3);
    assert_eq!(n("ROUNDDOWN(-1.29,1)"), -1.2);
    assert_eq!(n("ROUNDUP(2.3,1)"), 2.3);
    assert_eq!(n("TRUNC(-3.7)"), -3.0);
    assert_eq!(n("INT(-3.2)"), -4.0);
    assert_eq!(n("MOD(-3,2)"), 1.0);
    assert_eq!(n("MOD(3,-2)"), -1.0);
    assert_eq!(n("MOD(5.5,2)"), 1.5);
    assert_eq!(n("CEILING(2.1,0.5)"), 2.5);
    assert_eq!(n("FLOOR(2.9,0.5)"), 2.5);
    assert_eq!(n("CEILING(-2.5,-2)"), -4.0);
    assert_eq!(n("CEILING.MATH(-5.5)"), -5.0);
    assert_eq!(n("FLOOR.MATH(-5.5)"), -6.0);
    assert_eq!(n("MROUND(10,3)"), 9.0);
    assert_eq!(n("EVEN(3)"), 4.0);
    assert_eq!(n("ODD(-2)"), -3.0);
    assert_eq!(n("QUOTIENT(7,2)"), 3.0);
    assert_eq!(n("CEILING(0.3,0.1)"), 0.3);
    assert_eq!(n("FLOOR(0.7,0.1)"), 0.7);
}

#[test]
fn math() {
    assert_eq!(n("SUM(1,2,3)"), 6.0);
    assert_eq!(n("SUM(\"5\",TRUE)"), 6.0);
    assert_eq!(n("PRODUCT(2,3,4)"), 24.0);
    assert_eq!(n("ABS(-3)"), 3.0);
    assert_eq!(n("SQRT(16)"), 4.0);
    assert_eq!(e("SQRT(-1)"), ErrKind::Num);
    assert_eq!(n("POWER(2,10)"), 1024.0);
    close("EXP(1)", std::f64::consts::E);
    close("LN(10)", 10f64.ln());
    assert_eq!(n("LOG(8,2)"), 3.0);
    assert_eq!(n("LOG10(1000)"), 3.0);
    assert_eq!(n("FACT(5)"), 120.0);
    assert_eq!(n("COMBIN(5,2)"), 10.0);
    assert_eq!(n("PERMUT(5,2)"), 20.0);
    assert_eq!(n("GCD(12,18)"), 6.0);
    assert_eq!(n("LCM(4,6)"), 12.0);
    assert_eq!(n("SIGN(-4)"), -1.0);
    close("PI()", std::f64::consts::PI);
    close("SIN(PI()/2)", 1.0);
    close("ATAN2(1,1)", std::f64::consts::FRAC_PI_4);
    close("DEGREES(PI())", 180.0);
    assert_eq!(n("SUMSQ(3,4)"), 25.0);
    assert_eq!(t("ROMAN(1994)"), "MCMXCIV");
    assert_eq!(n("ARABIC(\"MCMXCIV\")"), 1994.0);
    assert_eq!(t("BASE(255,16)"), "FF");
    assert_eq!(n("DECIMAL(\"FF\",16)"), 255.0);
    assert_eq!(n("SUM(SEQUENCE(10))"), 55.0);
    assert_eq!(n("SUMPRODUCT({1,2,3},{4,5,6})"), 32.0);
    assert_eq!(n("MDETERM({1,2;3,4})"), -2.0);
    assert_eq!(n("SUM(MMULT({1,2;3,4},{5;6}))"), 56.0);
    close("INDEX(MINVERSE({4,7;2,6}),1,1)", 0.6);
}

#[test]
fn ranges_and_aggregates() {
    let mut bk = Book::new();
    bk.col("A1", &[10.0, 20.0, 30.0, 40.0])
        .text("A5", "text")
        .text("B1", "x")
        .text("B2", "y")
        .text("B3", "x")
        .text("B4", "y")
        .f("C1", "SUM(A1:A5)")
        .f("C2", "AVERAGE(A:A)")
        .f("C3", "COUNT(A1:A5)")
        .f("C4", "COUNTA(A1:A5)")
        .f("C5", "MAX(A1:A4)-MIN(A1:A4)")
        .f("C6", "SUMIF(B1:B4,\"x\",A1:A4)")
        .f("C7", "COUNTIF(A1:A4,\">15\")")
        .f("C8", "SUMIFS(A:A,B:B,\"y\",A:A,\">=40\")")
        .f("C9", "AVERAGEIF(B1:B4,\"x\",A1:A4)")
        .f("C10", "COUNTBLANK(A1:A10)")
        .f("C11", "MEDIAN(A1:A4)")
        .f("C12", "LARGE(A1:A4,2)")
        .f("C13", "SUBTOTAL(9,A1:A4)")
        .f("C14", "COUNTIF(B:B,\"<>x\")")
        .f("C15", "SUM(A1:A2,A4)")
        .f("C16", "SUM((A1:A2,A4))")
        .f("C17", "SUM(A1:A4 A2:B3)")
        .f("C18", "MAXIFS(A1:A4,B1:B4,\"x\")")
        .f("C19", "COUNTIFS(B1:B4,\"x\",A1:A4,\"<25\")")
        .f("C20", "STDEV(A1:A4)")
        .f("C21", "RANK(30,A1:A4)")
        .f("C22", "PERCENTILE(A1:A4,0.5)")
        .f("C23", "SUMPRODUCT(A1:A4,A1:A4)")
        .f("C24", "AGGREGATE(9,6,A1:A5)")
        .f("C25", "SUMPRODUCT((B1:B4=\"x\")*A1:A4)")
        .calc();
    let want = [
        100.0,
        25.0,
        4.0,
        5.0,
        30.0,
        40.0,
        3.0,
        40.0,
        20.0,
        5.0,
        25.0,
        30.0,
        100.0,
        1_048_574.0,
        70.0,
        70.0,
        50.0,
        30.0,
        1.0,
    ];
    for (i, w) in want.iter().enumerate() {
        assert_eq!(bk.get(&format!("C{}", i + 1)), Value::Num(*w), "C{}", i + 1);
    }
    let Value::Num(sd) = bk.get("C20") else {
        panic!()
    };
    assert!((sd - 12.909944487358056).abs() < 1e-12);
    assert_eq!(bk.get("C21"), Value::Num(2.0));
    assert_eq!(bk.get("C22"), Value::Num(25.0));
    assert_eq!(bk.get("C23"), Value::Num(3000.0));
    assert_eq!(bk.get("C24"), Value::Num(100.0));
    assert_eq!(bk.get("C25"), Value::Num(40.0));
}

#[test]
fn logic() {
    assert_eq!(n("IF(1>0,10,20)"), 10.0);
    assert_eq!(n("IF(FALSE,1/0,5)"), 5.0);
    assert!(!b("IF(FALSE,1)"));
    assert_eq!(n("IF(TRUE,,5)"), 0.0);
    assert_eq!(t("IFS(1>2,\"a\",2>1,\"b\")"), "b");
    assert_eq!(e("IFS(1>2,\"a\")"), ErrKind::NA);
    assert_eq!(n("IFERROR(1/0,-1)"), -1.0);
    assert_eq!(e("IFNA(1/0,-1)"), ErrKind::Div0);
    assert_eq!(n("IFNA(NA(),-1)"), -1.0);
    assert!(b("AND(TRUE,1,2>1)"));
    assert!(b("OR(FALSE,0,3>1)"));
    assert!(b("XOR(TRUE,FALSE)"));
    assert!(b("NOT(FALSE)"));
    assert_eq!(t("CHOOSE(2,\"a\",\"b\",\"c\")"), "b");
    assert_eq!(t("SWITCH(3,1,\"a\",3,\"c\",\"z\")"), "c");
    assert_eq!(t("SWITCH(9,1,\"a\",\"z\")"), "z");
    assert_eq!(n("LET(x,5,y,x*2,x+y)"), 15.0);
    assert_eq!(n("LET(sq,LAMBDA(x,x*x),sq(3)+sq(4))"), 25.0);
    assert_eq!(n("REDUCE(0,{1,2,3,4},LAMBDA(a,v,a+v))"), 10.0);
    assert_eq!(n("SUM(MAP({1,2,3},LAMBDA(v,v*10)))"), 60.0);
    assert_eq!(n("SUM(BYROW({1,2;3,4},LAMBDA(r,MAX(r))))"), 6.0);
    assert_eq!(n("SUM(IF({1,2,3}>1,10,1))"), 21.0);
    assert!(b("ISERROR(1/0)"));
    assert!(b("ISNA(NA())"));
    assert!(b("ISNUMBER(1)"));
    assert!(b("ISTEXT(\"a\")"));
    assert!(b("ISBLANK(A1)"));
    assert_eq!(n("ERROR.TYPE(#N/A)"), 7.0);
    assert_eq!(n("N(TRUE)"), 1.0);
    assert_eq!(n("TYPE(\"a\")"), 2.0);
}

#[test]
fn text() {
    assert_eq!(t("LEFT(\"Hello\",2)"), "He");
    assert_eq!(t("RIGHT(\"Hello\",3)"), "llo");
    assert_eq!(t("MID(\"Hello\",2,3)"), "ell");
    assert_eq!(n("LEN(\"Hello\")"), 5.0);
    assert_eq!(n("LEN(\"😀\")"), 2.0);
    assert_eq!(t("UPPER(\"straße\")"), "STRASSE");
    assert_eq!(t("PROPER(\"hello wORLD\")"), "Hello World");
    assert_eq!(t("TRIM(\"  a   b  \")"), "a b");
    assert_eq!(t("SUBSTITUTE(\"a-b-c\",\"-\",\"+\")"), "a+b+c");
    assert_eq!(t("SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)"), "a-b+c");
    assert_eq!(t("REPLACE(\"abcdef\",2,3,\"X\")"), "aXef");
    assert_eq!(n("FIND(\"l\",\"Hello\")"), 3.0);
    assert_eq!(e("FIND(\"L\",\"Hello\")"), ErrKind::Value);
    assert_eq!(n("SEARCH(\"L\",\"Hello\")"), 3.0);
    assert_eq!(n("SEARCH(\"l?o\",\"Hello\")"), 3.0);
    assert_eq!(t("REPT(\"ab\",3)"), "ababab");
    assert_eq!(t("CONCATENATE(\"a\",1,\"b\")"), "a1b");
    assert_eq!(t("CONCAT({\"a\",\"b\";\"c\",\"d\"})"), "abcd");
    assert_eq!(t("TEXTJOIN(\", \",TRUE,\"a\",\"\",\"b\")"), "a, b");
    assert_eq!(t("TEXT(1234.5,\"#,##0.00\")"), "1,234.50");
    assert_eq!(t("TEXT(0.256,\"0%\")"), "26%");
    assert_eq!(t("TEXT(DATE(2026,12,18),\"dd.mm.yyyy\")"), "18.12.2026");
    assert_eq!(n("VALUE(\"1,234.5\")"), 1234.5);
    assert_eq!(n("VALUE(\"12%\")"), 0.12);
    assert_eq!(e("VALUE(\"abc\")"), ErrKind::Value);
    assert_eq!(n("NUMBERVALUE(\"1.234,5\",\",\",\".\")"), 1234.5);
    assert!(b("EXACT(\"a\",\"a\")"));
    assert!(!b("EXACT(\"a\",\"A\")"));
    assert_eq!(t("CHAR(65)"), "A");
    assert_eq!(t("CHAR(128)"), "€");
    assert_eq!(n("CODE(\"A\")"), 65.0);
    assert_eq!(t("UNICHAR(8364)"), "€");
    assert_eq!(n("UNICODE(\"€\")"), 8364.0);
    assert_eq!(t("FIXED(1234.567,1)"), "1,234.6");
    assert_eq!(t("DOLLAR(-1234.567)"), "($1,234.57)");
    assert_eq!(t("TEXTBEFORE(\"a-b-c\",\"-\")"), "a");
    assert_eq!(t("TEXTAFTER(\"a-b-c\",\"-\",-1)"), "c");
    assert_eq!(t("INDEX(TEXTSPLIT(\"a,b;c,d\",\",\",\";\"),2,1)"), "c");
    assert_eq!(t("T(\"x\")"), "x");
    assert_eq!(t("LOWER(\"ABC\")"), "abc");
    assert_eq!(t("CLEAN(\"a\"&CHAR(7)&\"b\")"), "ab");
}

#[test]
fn lookups() {
    let mut bk = Book::new();
    bk.text("A1", "apple")
        .text("A2", "banana")
        .text("A3", "cherry");
    bk.col("B1", &[1.5, 2.5, 3.5])
        .col("D1", &[10.0, 20.0, 30.0, 40.0]);
    bk.text("E1", "low")
        .text("E2", "mid")
        .text("E3", "high")
        .text("E4", "top");
    bk.f("G1", "VLOOKUP(\"banana\",A1:B3,2,FALSE)")
        .f("G2", "VLOOKUP(25,D1:E4,2)")
        .f("G3", "VLOOKUP(\"zzz\",A1:B3,2,FALSE)")
        .f("G4", "INDEX(B1:B3,MATCH(\"cherry\",A1:A3,0))")
        .f("G5", "MATCH(35,D1:D4)")
        .f("G6", "XLOOKUP(\"cherry\",A1:A3,B1:B3)")
        .f("G7", "XLOOKUP(\"kiwi\",A1:A3,B1:B3,\"none\")")
        .f("G8", "XLOOKUP(22,D1:D4,E1:E4,,-1)")
        .f("G9", "VLOOKUP(\"ban*\",A1:B3,2,FALSE)")
        .f("G10", "SUM(OFFSET(D1,1,0,2,1))")
        .f("G11", "SUM(INDIRECT(\"D1:D\"&2))")
        .f("G12", "ROW()+COLUMN()")
        .f("G13", "ROWS(A1:B3)*COLUMNS(A1:B3)")
        .f("G14", "SUM(D1:INDEX(D1:D4,3))")
        .f("G15", "HLOOKUP(2,{1,2,3;\"a\",\"b\",\"c\"},2,FALSE)")
        .f("G16", "LOOKUP(25,D1:D4,E1:E4)")
        .f("G17", "XMATCH(30,D1:D4)")
        .f("G18", "ADDRESS(2,3)")
        .f("G19", "SUM(Data!A1:A2)+Data!A1")
        .f("G20", "INDEX(A1:B3,2,2)")
        .f("G21", "FORMULATEXT(G20)")
        .f("G22", "VLOOKUP(\"apple\",A:B,3,FALSE)")
        .num("Data!A1", 7.0)
        .num("Data!A2", 8.0)
        .calc();
    assert_eq!(bk.get("G1"), Value::Num(2.5));
    assert_eq!(bk.get("G2"), Value::text("mid"));
    assert_eq!(bk.get("G3"), Value::Err(ErrKind::NA));
    assert_eq!(bk.get("G4"), Value::Num(3.5));
    assert_eq!(bk.get("G5"), Value::Num(3.0));
    assert_eq!(bk.get("G6"), Value::Num(3.5));
    assert_eq!(bk.get("G7"), Value::text("none"));
    assert_eq!(bk.get("G8"), Value::text("mid"));
    assert_eq!(bk.get("G9"), Value::Num(2.5));
    assert_eq!(bk.get("G10"), Value::Num(50.0));
    assert_eq!(bk.get("G11"), Value::Num(30.0));
    assert_eq!(bk.get("G12"), Value::Num(19.0));
    assert_eq!(bk.get("G13"), Value::Num(6.0));
    assert_eq!(bk.get("G14"), Value::Num(60.0));
    assert_eq!(bk.get("G15"), Value::text("b"));
    assert_eq!(bk.get("G16"), Value::text("mid"));
    assert_eq!(bk.get("G17"), Value::Num(3.0));
    assert_eq!(bk.get("G18"), Value::text("$C$2"));
    assert_eq!(bk.get("G19"), Value::Num(22.0));
    assert_eq!(bk.get("G20"), Value::Num(2.5));
    assert_eq!(bk.get("G21"), Value::text("=INDEX(A1:B3,2,2)"));
    assert_eq!(bk.get("G22"), Value::Err(ErrKind::Ref));
}

#[test]
fn dates() {
    assert_eq!(n("DATE(2026,12,18)"), 46374.0);
    assert_eq!(n("DATE(2026,14,1)"), n("DATE(2027,2,1)"));
    assert_eq!(n("YEAR(46374)"), 2026.0);
    assert_eq!(n("MONTH(46374)"), 12.0);
    assert_eq!(n("DAY(46374)"), 18.0);
    assert_eq!(n("WEEKDAY(46374)"), 6.0);
    assert_eq!(n("WEEKDAY(46374,2)"), 5.0);
    assert_eq!(n("TIME(12,0,0)"), 0.5);
    assert_eq!(n("HOUR(0.75)"), 18.0);
    assert_eq!(n("MINUTE(TIME(1,30,0))"), 30.0);
    assert_eq!(n("EDATE(DATE(2026,1,31),1)"), n("DATE(2026,2,28)"));
    assert_eq!(n("EOMONTH(DATE(2026,1,15),1)"), n("DATE(2026,2,28)"));
    assert_eq!(n("DATEDIF(DATE(2020,1,15),DATE(2026,12,18),\"Y\")"), 6.0);
    assert_eq!(n("DATEDIF(DATE(2020,1,15),DATE(2026,12,18),\"YM\")"), 11.0);
    assert_eq!(n("DATEDIF(DATE(2020,1,15),DATE(2026,12,18),\"MD\")"), 3.0);
    assert_eq!(n("DAYS(DATE(2026,12,18),DATE(2026,1,1))"), 351.0);
    assert_eq!(n("NETWORKDAYS(DATE(2026,12,14),DATE(2026,12,20))"), 5.0);
    assert_eq!(
        n("NETWORKDAYS(DATE(2026,12,1),DATE(2026,12,31),DATE(2026,12,25))"),
        22.0
    );
    assert_eq!(n("WORKDAY(DATE(2026,12,18),1)"), n("DATE(2026,12,21)"));
    assert_eq!(n("WORKDAY(DATE(2026,12,18),-5)"), n("DATE(2026,12,11)"));
    assert_eq!(n("ISOWEEKNUM(DATE(2026,12,18))"), 51.0);
    assert_eq!(n("ISOWEEKNUM(DATE(2027,1,1))"), 53.0);
    assert_eq!(n("WEEKNUM(DATE(2026,1,1))"), 1.0);
    assert_eq!(n("WEEKNUM(DATE(2026,12,18))"), 51.0);
    assert_eq!(n("DAYS360(DATE(2026,1,30),DATE(2026,3,31))"), 60.0);
    assert_eq!(n("YEARFRAC(DATE(2026,1,1),DATE(2026,7,1))"), 0.5);
    assert_eq!(n("DATEVALUE(\"2026-12-18\")"), 46374.0);
    assert_eq!(n("DATEVALUE(\"12/18/2026\")"), 46374.0);
    assert_eq!(n("YEAR(\"2026-12-18\")"), 2026.0);
}

#[test]
fn today_needs_a_clock() {
    let mut bk = Book::new();
    bk.f("A1", "TODAY()").f("A2", "A1+1").f("A3", "1+1").calc();
    assert!(matches!(bk.eng.formulas[0].outcome, Outcome::Unknown(_)));
    assert!(matches!(bk.eng.formulas[1].outcome, Outcome::Unknown(_)));
    assert_eq!(bk.get("A3"), Value::Num(2.0));
    let mut bk = Book::new();
    bk.eng.now = Some(46374.75);
    bk.f("A1", "TODAY()").f("A2", "NOW()-TODAY()").calc();
    assert_eq!(bk.get("A1"), Value::Num(46374.0));
    assert_eq!(bk.get("A2"), Value::Num(0.75));
}

#[test]
fn finance() {
    close("PMT(0.05/12,360,200000)", -1073.6432460242795);
    close("FV(0.06/12,120,-100)", 16387.934680245205);
    close("PV(0.08/12,240,-500)", 59777.14585118805);
    close("NPER(0.01,-100,1000)", 10.588644459423417);
    close("RATE(48,-200,8000)", 0.0077014724882014);
    close("NPV(0.1,-10000,3000,4200,6800)", 1188.4434123352207);
    close(
        "IRR({-70000,12000,15000,18000,21000,26000})",
        0.08663094803653162,
    );
    close("IPMT(0.1/12,1,36,8000)", -66.66666666666667);
    close("PPMT(0.1/12,1,36,8000)", -191.47083088403394);
    close("SLN(30000,7500,10)", 2250.0);
    close("SYD(30000,7500,10,1)", 4090.909090909091);
    close("DDB(2400,300,10,1)", 480.0);
    close("DB(1000000,100000,6,1,7)", 186083.33333333334);
    close("EFFECT(0.0525,4)", 0.05354266737075819);
    close("NOMINAL(0.053543,4)", 0.05250031986371371);
    close(
        "XNPV(0.09,{-10000,2750,4250,3250,2750},{39448,39508,39751,39859,39904})",
        2086.647602031535,
    );
    close(
        "XIRR({-10000,2750,4250,3250,2750},{39448,39508,39751,39859,39904})",
        0.37336253351882953,
    );
    close("CUMIPMT(0.09/12,360,125000,13,24,0)", -11135.232130750845);
    close(
        "MIRR({-120000,39000,30000,21000,37000,46000},0.1,0.12)",
        0.1260941303659051,
    );
}

#[test]
fn statistics() {
    close("STDEV.P(2,4,4,4,5,5,7,9)", 2.0);
    close("VAR.S(1,2,3,4)", 1.6666666666666667);
    close("CORREL({1,2,3,4},{2,4,6,9})", 0.9943767126843689);
    close("SLOPE({2,4,6,9},{1,2,3,4})", 2.3);
    close("INTERCEPT({2,4,6,9},{1,2,3,4})", -0.5);
    close("FORECAST(5,{2,4,6,9},{1,2,3,4})", 11.0);
    close("NORM.S.DIST(1.96,TRUE)", 0.9750021048517795);
    close("NORM.S.INV(0.975)", 1.959963984540054);
    close("NORM.DIST(42,40,1.5,TRUE)", 0.9087887802741321);
    close("NORM.INV(0.908789,40,1.5)", 42.000002008416);
    close("GEOMEAN(4,5,8,7,11,4,3)", 5.476986969656962);
    close("PERCENTILE.EXC({1,2,3,4},0.3)", 1.5);
    close("QUARTILE({1,2,4,7,8,9,10,12},1)", 3.5);
    close("BINOM.DIST(6,10,0.5,FALSE)", 0.205078125);
    close("POISSON.DIST(2,5,TRUE)", 0.12465201948308113);
    close("SKEW(3,4,5,2,3,4,5,6,4,7)", 0.3595430714067974);
    close("KURT(3,4,5,2,3,4,5,6,4,7)", -0.15179963720841627);
    assert_eq!(n("MODE(1,2,2,3,3)"), 2.0);
    assert_eq!(n("RANK.AVG(2,{1,2,2,3})"), 2.5);
    assert_eq!(n("SUM(FREQUENCY({1,2,3,4,5},{2,4}))"), 5.0);
    close("TRIMMEAN({4,5,6,7,2,3,4,5,1,2,3},0.2)", 3.7777777777777777);
    close("NORM.S.DIST(-6,TRUE)", 9.865876450376946e-10);
}

#[test]
fn dynamic_arrays_spill() {
    let mut bk = Book::new();
    bk.col("A1", &[3.0, 1.0, 2.0, 1.0])
        .f("C1", "SORT(A1:A4)")
        .f("E1", "UNIQUE(A1:A4)")
        .f("G1", "A1:A4*2")
        .f("I1", "SUM(C1#)")
        .f("J1", "FILTER(A1:A4,A1:A4>1)")
        .f("L1", "TRANSPOSE(A1:A2)")
        .f("N1", "SEQUENCE(2,2)")
        .f("N2", "5")
        .f("P1", "C3+E3")
        .f("Q1", "SUM(G1:G4)")
        .f("R1", "COUNT(VSTACK(A1:A2,A3:A4))")
        .f("S1", "SUM(TAKE(SORT(A1:A4,1,-1),2))")
        .calc();
    assert_eq!(
        [bk.get("C1"), bk.get("C2"), bk.get("C3"), bk.get("C4")].map(|v| v),
        [1.0, 1.0, 2.0, 3.0].map(Value::Num)
    );
    assert_eq!(bk.get("E3"), Value::Num(2.0));
    assert_eq!(bk.get("E4"), Value::Empty);
    assert_eq!(bk.get("G4"), Value::Num(2.0));
    assert_eq!(bk.get("I1"), Value::Num(7.0));
    assert_eq!(bk.get("J2"), Value::Num(2.0));
    assert_eq!(bk.get("M1"), Value::Num(1.0));
    assert_eq!(bk.get("N1"), Value::Err(ErrKind::Spill));
    assert_eq!(bk.get("P1"), Value::Num(4.0));
    assert_eq!(bk.get("Q1"), Value::Num(14.0));
    assert_eq!(bk.get("R1"), Value::Num(4.0));
    assert_eq!(bk.get("S1"), Value::Num(5.0));
    let c1 = bk
        .eng
        .formulas
        .iter()
        .find(|f| f.cell == CellRef::parse("C1").unwrap())
        .unwrap();
    assert_eq!(c1.spill, Some(Range::parse("C1:C4").unwrap()));
}

#[test]
fn order_and_circles() {
    let mut bk = Book::new();
    // Written back to front, so that order must be worked out.
    bk.f("A1", "A2+1").f("A2", "A3+1").f("A3", "10").calc();
    assert_eq!(bk.get("A1"), Value::Num(12.0));
    let mut bk = Book::new();
    bk.f("A1", "B1+1")
        .f("B1", "C1+1")
        .f("C1", "A1+1")
        .f("D1", "D1")
        .f("E1", "5")
        .f("F1", "INDIRECT(\"F1\")")
        .calc();
    assert_eq!(bk.eng.circles.len(), 3);
    assert!(
        bk.eng.formulas[0].circular && bk.eng.formulas[1].circular && bk.eng.formulas[2].circular
    );
    assert!(bk.eng.formulas[3].circular);
    assert!(!bk.eng.formulas[4].circular);
    assert!(bk.eng.formulas[5].circular);
    assert_eq!(bk.get("E1"), Value::Num(5.0));
    // Asking where a cell is, is not a circle.
    let mut bk = Book::new();
    bk.f("B3", "ROW(B3)+COLUMN(B3)").calc();
    assert!(bk.eng.circles.is_empty());
    assert_eq!(bk.get("B3"), Value::Num(5.0));
}

#[test]
fn long_chains_do_not_overflow_the_stack() {
    let mut bk = Book::new();
    bk.num("A1", 1.0);
    for r in 2..=200_000 {
        bk.f(&format!("A{r}"), &format!("A{}+1", r - 1));
    }
    // Ask for the last one first.
    bk.f("B1", "A200000").calc();
    assert_eq!(bk.get("B1"), Value::Num(200_000.0));
    let long = format!("1{}", "+1".repeat(4000));
    assert_eq!(n(&long), 4001.0);
}

#[test]
fn budget_stops_runaway_work() {
    let mut bk = Book::new();
    bk.eng.max_steps = 50_000;
    bk.f("A1", "SUM(SEQUENCE(1000,1000))").f("A2", "1+1").calc();
    assert!(bk.eng.out_of_budget);
    assert!(matches!(bk.eng.formulas[0].outcome, Outcome::Unknown(_)));
}

#[test]
fn tables_and_names() {
    let mut bk = Book::new();
    bk.text("A1", "Item")
        .text("B1", "Qty")
        .text("C1", "Price")
        .text("D1", "Total");
    bk.text("A2", "Pen").num("B2", 3.0).num("C2", 1.5);
    bk.text("A3", "Ink").num("B3", 2.0).num("C3", 4.0);
    bk.eng.add_table(TableInfo {
        name: "Sales".into(),
        sheet: 0,
        range: Range::parse("A1:D4").unwrap(),
        header: true,
        totals: true,
        columns: vec!["Item".into(), "Qty".into(), "Price".into(), "Total".into()],
    });
    bk.eng
        .define_name("Rate", None, Arc::new(parse("0.19").unwrap()));
    bk.eng
        .define_name("Qtys", None, Arc::new(parse("Sheet1!$B$2:$B$3").unwrap()));
    bk.f("D2", "[@Qty]*[@Price]")
        .f("D3", "Sales[@Qty]*Sales[@Price]")
        .f("D4", "SUBTOTAL(109,Sales[Total])")
        .f("F1", "SUM(Sales[Total])*(1+Rate)")
        .f("F2", "SUM(Qtys)")
        .f("F3", "Sales[[#Totals],[Total]]")
        .f("F4", "COUNTA(Sales[#Headers])")
        .f("F5", "ROWS(Sales[#All])")
        .f("F6", "SUM(Sales[[Qty]:[Price]])")
        .calc();
    assert_eq!(bk.get("D2"), Value::Num(4.5));
    assert_eq!(bk.get("D3"), Value::Num(8.0));
    assert_eq!(bk.get("D4"), Value::Num(12.5));
    assert_eq!(bk.get("F1"), Value::Num(12.5 * 1.19));
    assert_eq!(bk.get("F2"), Value::Num(5.0));
    assert_eq!(bk.get("F3"), Value::Num(12.5));
    assert_eq!(bk.get("F4"), Value::Num(4.0));
    assert_eq!(bk.get("F5"), Value::Num(4.0));
    assert_eq!(bk.get("F6"), Value::Num(10.5));
}

#[test]
fn three_d_references() {
    let mut bk = Book::new();
    bk.num("A1", 1.0)
        .num("Data!A1", 2.0)
        .f("B1", "SUM(Sheet1:Data!A1)")
        .calc();
    assert_eq!(bk.get("B1"), Value::Num(3.0));
}

#[test]
fn unknown_functions_are_said() {
    let mut bk = Book::new();
    bk.f("A1", "CONVERT(1,\"m\",\"ft\")")
        .f("A2", "NOSUCHFUNCTION(1)")
        .calc();
    assert!(
        matches!(&bk.eng.formulas[0].outcome, Outcome::Unknown(why) if why.contains("CONVERT"))
    );
    assert_eq!(bk.get("A2"), Value::Err(ErrKind::Name));
}

#[test]
fn circles_through_filled_cells() {
    // B1 reads a cell the array formula in A1 fills, and A1 reads B1.
    let mut bk = Book::new();
    let e = Arc::new(parse("B1:B3*2+1").expect("a formula"));
    let fills = Range::parse("A1:A3").expect("a range");
    bk.eng.set_array(0, CellRef::new(0, 0), e, None, fills);
    bk.f("B1", "A2").calc();
    assert!(!bk.eng.circles.is_empty());
    let mut bk = Book::new();
    bk.f("A1", "SEQUENCE(3)*B1").f("B1", "A2").calc();
    assert!(!bk.eng.circles.is_empty());
    // Cells that could have been filled but are not make no circle.
    let mut bk = Book::new();
    bk.f("A1", "SORT(C1:C3)")
        .f("C1", "B9+3")
        .num("C2", 1.0)
        .num("C3", 2.0)
        .calc();
    assert!(bk.eng.circles.is_empty());
    assert_eq!(bk.get("A3"), Value::Num(3.0));
}

#[test]
fn long_texts_and_several_ranges() {
    assert_eq!(e("REPT(\"x\",20000)&REPT(\"y\",20000)"), ErrKind::Value);
    assert_eq!(n("LEN(REPT(\"ä\",16000)&REPT(\"ö\",16000))"), 32_000.0);
    // AGGREGATE over several ranges leaves hidden rows out in each.
    let mut bk = Book::new();
    bk.col("A1", &[1.0, 2.0, 4.0]).col("C1", &[8.0, 16.0, 32.0]);
    bk.eng.sheets[0].hidden_rows.insert(1, false);
    bk.f("E1", "AGGREGATE(9,5,(A1:A3,C1:C3))").calc();
    assert_eq!(bk.get("E1"), Value::Num(45.0));
}

#[test]
fn texts_are_ordered_as_in_a_dictionary() {
    assert!(b("\"Ä\"<\"B\"") && b("\"Ärger\">\"Arger\"") && b("\"Ä\"<>\"A\""));
    assert!(b("\"straße\"<\"stratum\"") && b("\"_a\"<\"1\"") && b("\"9\"<\"a\""));
    assert!(b("\"ä\"=\"Ä\""));
    assert!(parse("A1##").is_err() && parse("A1#").is_ok());
}
